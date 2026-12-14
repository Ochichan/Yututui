use super::*;
use crate::tools::PlaybackFailureClass;
use yututui_core::chapters::{self, ChapterDirection, ChapterJumpRefusal};

pub enum PlayerMsg {
    TimePos(f64),
    SeekLanded {
        prior_epoch: u64,
        seconds: f64,
    },
    Duration(Option<f64>),
    Paused(bool),
    Seekable(Option<bool>),
    Buffering(bool),
    Volume(f64),
    Metadata(serde_json::Value),
    CacheTime(Option<f64>),
    AudioCodec(Option<String>),
    FileFormat(Option<String>),
    Chapters(Vec<crate::player::Chapter>),
    FileLoaded,
    SponsorBlock(crate::sponsorblock::SponsorBlockEvent),
    AudioDeviceList(Vec<crate::player::AudioDevice>),
    AudioDeviceRefreshFailed(String),
    AudioDeviceChanged(Option<String>),
    CurrentAudioOutput(Option<String>),
    AudioDeviceSelectionResult {
        correlation_id: u64,
        device: Option<String>,
        result: Result<(), String>,
    },
    Eof,
    Error(String),
    /// mpv IPC transport died; recovery must not advance the queue or record skip/play signals.
    TransportClosed(String),
    CacheEmergency {
        position_secs: f64,
        paused: bool,
        reason: crate::player::long_form_seek::CacheReason,
    },
    CacheReplacementEmergency {
        reason: crate::player::long_form_seek::CacheReason,
    },
    /// Sticky: once dual-deck overlap is refused, later transitions stay Cut.
    OverlapUnavailable(crate::crossfade::OverlapBlocker),
    IntentAdmitted(PlayerCommit),
    VideoOverlay {
        generation: u64,
        event: crate::player::video::VideoEvent,
    },
}

impl From<PlayerMsg> for Msg {
    fn from(msg: PlayerMsg) -> Self {
        Msg::Player(msg)
    }
}

/// At-edge radio streams can lag ~17s behind mpv `demuxer-cache-time`; 20s covers buffer jitter.
pub(in crate::app) const LIVE_SYNC_THRESHOLD_SECS: f64 = 20.0;
/// Margin short of `demuxer-cache-time` so re-sync never seeks into the undemuxed tail.
pub(in crate::app) const LIVE_EDGE_SEEK_MARGIN_SECS: f64 = 2.0;
/// mpv stops updating `demuxer-cache-time` once the forward buffer saturates.
pub(in crate::app) const CACHE_TIME_STALE_SECS: f64 = 5.0;
/// Second re-sync within this window while still behind escalates to reconnect.
pub(in crate::app) const RESYNC_RETRY_WINDOW_SECS: f64 = 10.0;

pub(in crate::app) struct YidMemo {
    pub(in crate::app) video_id: String,
    pub(in crate::app) state_key: (u64, u64, usize, usize, usize),
    pub(in crate::app) result: Option<String>,
}

impl App {
    pub(in crate::app) fn jump_chapter(&mut self, next: bool) -> Vec<Cmd> {
        let direction = if next {
            ChapterDirection::Next
        } else {
            ChapterDirection::Prev
        };
        self.try_jump_chapter(direction).unwrap_or_default()
    }

    pub(in crate::app) fn try_jump_chapter(
        &mut self,
        direction: ChapterDirection,
    ) -> Result<Vec<Cmd>, ChapterJumpRefusal> {
        let position = self.playback.time_pos().unwrap_or(0.0);
        let starts = self
            .loaded_chapters()
            .iter()
            .map(|chapter| chapter.start_secs);
        match chapters::jump_target(starts, position, direction) {
            Ok(seconds) => Ok(self.player_intent(
                "seek_chapter",
                PlayerCmd::SeekAbsolute {
                    seconds,
                    precision: crate::player::SeekPrecision::InteractiveFast,
                    prior_epoch: None,
                },
                PlayerCommit::Seek {
                    optimistic_position: Some(seconds),
                },
            )),
            Err(refusal) => {
                self.status.text = match refusal {
                    ChapterJumpRefusal::NoChapters => t!(
                        "No chapters on this track",
                        "이 트랙에는 챕터가 없어요",
                        "このトラックにはチャプターがありません"
                    ),
                    ChapterJumpRefusal::AtBoundary => t!(
                        "Already at the first/last chapter",
                        "이미 첫/마지막 챕터에 있어요",
                        "すでに最初/最後のチャプターです"
                    ),
                }
                .to_owned();
                self.status.kind = StatusKind::Info;
                self.dirty = true;
                Err(refusal)
            }
        }
    }

    pub(crate) fn loaded_chapters(&self) -> &[crate::player::Chapter] {
        crate::player::chapters_for_track(
            &self.playback.chapters,
            self.playback.chapters_track.as_deref(),
            self.prefetch.loaded_video_id.as_deref(),
        )
    }

    pub(crate) fn current_chapter(&self) -> Option<(usize, &crate::player::Chapter)> {
        let position = self.playback.time_pos()?;
        let list = self.loaded_chapters();
        let index =
            chapters::current_index(list.iter().map(|chapter| chapter.start_secs), position)?;
        Some((index, &list[index]))
    }

    pub fn current_chapter_name(&self) -> Option<&str> {
        let title = self.current_chapter()?.1.title.trim();
        (!title.is_empty()).then_some(title)
    }

    pub(crate) fn chapter_name_at(&self, position: f64) -> Option<&str> {
        let list = self.loaded_chapters();
        let index =
            chapters::current_index(list.iter().map(|chapter| chapter.start_secs), position)?;
        let title = list[index].title.trim();
        (!title.is_empty()).then_some(title)
    }

    pub(in crate::app) fn apply_playback_mode(
        &mut self,
        action: PlaybackModeAction,
    ) -> Option<PlaybackModeTransition> {
        let Ok(transition) =
            PlaybackModeState::new(self.queue.repeat, self.autoplay_streaming).transition(action)
        else {
            match action {
                PlaybackModeAction::SetStreaming(_) => self.show_streaming_repeat_conflict(),
                PlaybackModeAction::CycleRepeat | PlaybackModeAction::SetRepeat(_) => {
                    self.show_repeat_streaming_conflict();
                }
            }
            return None;
        };
        match action {
            // Unconditional: turning autoplay off also cancels a pending recommendation.
            PlaybackModeAction::SetStreaming(_) => {
                self.set_autoplay_streaming(transition.state.autoplay_streaming);
            }
            PlaybackModeAction::CycleRepeat | PlaybackModeAction::SetRepeat(_) => {
                if transition.changed {
                    self.queue.repeat = transition.state.repeat;
                }
            }
        }
        Some(transition)
    }

    pub(in crate::app) fn show_repeat_streaming_conflict(&mut self) {
        self.status.text = t!(
            "Can't use repeat while autoplay is on",
            "자동재생 중에는 반복을 켤 수 없어요",
            "自動再生中はリピートをオンにできません"
        )
        .to_owned();
        self.dirty = true;
    }

    pub(in crate::app) fn show_streaming_repeat_conflict(&mut self) {
        self.status.text = t!(
            "Can't use autoplay while repeat is on",
            "반복 재생 중에는 자동재생을 켤 수 없어요",
            "リピート再生中は自動再生をオンにできません"
        )
        .to_owned();
        self.dirty = true;
    }

    pub(in crate::app) fn on_player_error(&mut self, e: String) -> Vec<Cmd> {
        let recoverable_source = crate::player::recovery::classify_source_failure(&e);
        let midtrack_recoverable = recoverable_source.is_some()
            && self
                .playback
                .time_pos()
                .is_some_and(|position| position.is_finite() && position > 0.0);
        let failed = self
            .queue
            .current()
            .map(|s| format!("{} — {}", s.title, s.artist));
        if let Some(failure) = recoverable_source {
            // Log only the typed failure family so signed source URLs are not leaked.
            tracing::warn!(
                ?failure,
                track = failed.as_deref().unwrap_or("?"),
                prefetched = self.prefetch.last_load_prefetched,
                "playback source error"
            );
        } else {
            tracing::warn!(
                error = %crate::util::sanitize::sanitize_error_text(&e),
                track = failed.as_deref().unwrap_or("?"),
                prefetched = self.prefetch.last_load_prefetched,
                "playback error"
            );
        }
        if midtrack_recoverable && let Some(commands) = self.source_recovery_intent(&e) {
            return commands;
        }
        let failure_class = crate::tools::classify_playback_failure(&e);
        let extraction = failure_class == PlaybackFailureClass::Extraction;
        if !midtrack_recoverable
            && self.prefetch.last_load_prefetched
            && let Some(song) = self.queue.current()
            && let Some(watch_url) = song.prefetch_target()
            && !self.prefetch.watch_retry_attempted.contains(&song.video_id)
        {
            let video_id = song.video_id.clone();
            return self.prefetch_watch_retry_intent(video_id, watch_url);
        }
        // Retry mpv generic loading failures once via resolver direct URL; shares the heal latch
        // so this retry and an update-heal cannot overlap.
        if !midtrack_recoverable
            && !self.prefetch.last_load_prefetched
            && recoverable_source
                == Some(crate::player::recovery::RecoverableSourceFailure::GenericLoadingFailure)
            && self.heal.pending_video_id.is_none()
            && let Some(song) = self.queue.current()
            && let Some(watch_url) = song.prefetch_target()
            && !self.heal.load_retry_attempted.contains(&song.video_id)
        {
            let video_id = song.video_id.clone();
            if self.heal.load_retry_attempted.len() >= crate::playback_policy::HEAL_ATTEMPTED_MAX {
                self.heal.load_retry_attempted.clear();
            }
            self.heal.load_retry_attempted.insert(video_id.clone());
            self.heal.pending_video_id = Some(video_id.clone());
            self.heal.pending_is_load_retry = true;
            self.prefetch.resolved.remove(&video_id);
            self.status.kind = StatusKind::Info;
            self.status.text = t!(
                "Stream failed to load — retrying this track",
                "스트림 로드 실패 — 같은 곡을 다시 시도",
                "ストリームの読み込みに失敗 — 同じ曲を再試行"
            )
            .to_owned();
            self.dirty = true;
            return vec![Cmd::ResolveForSelfHeal {
                video_id,
                watch_url,
            }];
        }
        // Update yt-dlp and retry once via resolver direct URL because the running mpv keeps its
        // spawn-time ytdl_path.
        if extraction
            && self.heal.pending_video_id.is_none()
            && let Some(song) = self.queue.current()
            && song.prefetch_target().is_some()
            && !self.heal.attempted.contains(&song.video_id)
            && self
                .heal
                .last_check
                .is_none_or(|at| at.elapsed() >= crate::tools::HEAL_COOLDOWN)
        {
            let video_id = song.video_id.clone();
            if self.heal.attempted.len() >= crate::playback_policy::HEAL_ATTEMPTED_MAX {
                self.heal.attempted.clear();
            }
            self.heal.attempted.insert(video_id.clone());
            self.heal.last_check = Some(Instant::now());
            self.heal.pending_video_id = Some(video_id.clone());
            self.heal.pending_is_load_retry = false;
            self.prefetch.resolved.remove(&video_id);
            self.status.kind = StatusKind::Info;
            self.status.text = t!(
                "Stream resolution failed — updating yt-dlp…",
                "스트림 해석 실패 — yt-dlp 업데이트 중…",
                "ストリーム解決に失敗 — yt-dlp 更新中…"
            )
            .to_owned();
            self.dirty = true;
            return vec![Cmd::YtdlpSelfHeal {
                video_id,
                tools: self.config.tools.clone(),
            }];
        }
        self.consecutive_play_errors = self.consecutive_play_errors.saturating_add(1);
        if self.consecutive_play_errors <= MAX_CONSECUTIVE_PLAY_ERRORS
            && self.queue.peek_next().is_some()
        {
            self.playback.request_quality.record_unexpected_skip();
            let mut cmds = self.advance(false);
            self.status.text = playback_error::skipped_status_for_failure(failure_class);
            Self::attach_track_commit_status(
                &mut cmds,
                StatusKind::Error,
                self.status.text.clone(),
            );
            self.dirty = true;
            return cmds;
        }
        self.playback.request_quality.record_explicit_failure();
        self.status.text = if self.consecutive_play_errors > MAX_CONSECUTIVE_PLAY_ERRORS {
            playback_error::breaker_status_for_failure(failure_class)
        } else {
            playback_error::playback_error_status_for_failure(failure_class, &e)
        };
        self.dirty = true;
        Vec::new()
    }

    pub(in crate::app) fn current_af(&self) -> Option<String> {
        eq::build_af_string(&self.audio.bands, self.audio.normalize)
    }

    pub(in crate::app) fn video_open(&mut self) -> bool {
        match self.video.proc.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(Some(_)) => {
                    self.video.proc = None;
                    false
                }
                _ => true,
            },
            None => false,
        }
    }

    pub fn close_video(&mut self) {
        if let Some(mut child) = self.video.proc.take() {
            child.terminate_and_wait();
        }
        #[cfg(unix)]
        if let Some(path) = self.video.ipc_path.take() {
            let _ = std::fs::remove_file(path);
        }
        #[cfg(not(unix))]
        {
            self.video.ipc_path = None;
        }
    }

    pub(in crate::app) fn recover_youtube_id(&self, song: &Song) -> Option<String> {
        if let Some(id) = song.youtube_id() {
            return Some(id.to_owned());
        }
        if let Some(stem) = song
            .local_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            && let Some((_, id)) = Song::parse_embedded_id(stem)
        {
            return Some(id.to_owned());
        }
        let memo_key = (
            self.library.rev,
            self.library_ui.downloaded_rev,
            self.library.favorites.len(),
            self.library.history.len(),
            self.library_ui.downloaded.len(),
        );
        if let Some(memo) = self.yid_scan_memo.borrow().as_ref()
            && memo.video_id == song.video_id
            && memo.state_key == memo_key
        {
            return memo.result.clone();
        }
        let key = song.title.trim().to_lowercase();
        let result = self
            .library
            .favorites
            .iter()
            .chain(self.library.history.iter())
            .chain(self.library_ui.downloaded.iter())
            .find(|e| e.youtube_id().is_some() && e.title.trim().to_lowercase() == key)
            .and_then(|e| e.youtube_id().map(str::to_owned));
        *self.yid_scan_memo.borrow_mut() = Some(YidMemo {
            video_id: song.video_id.clone(),
            state_key: memo_key,
            result: result.clone(),
        });
        result
    }

    pub(in crate::app) fn video_overlay_bindings(
        &self,
    ) -> Vec<crate::player::video::VideoKeyBinding> {
        use crate::keymap::{Action, KeyContext};
        use crate::player::video::{VideoKeyAction, VideoKeyBinding};

        [
            (Action::VideoTogglePause, VideoKeyAction::TogglePause),
            (Action::VideoNext, VideoKeyAction::Next),
            (Action::VideoPrev, VideoKeyAction::Prev),
            (Action::VideoClose, VideoKeyAction::Close),
            (
                Action::VideoToggleFullscreen,
                VideoKeyAction::ToggleFullscreen,
            ),
            (Action::VideoToggleMute, VideoKeyAction::ToggleMute),
        ]
        .into_iter()
        .filter_map(|(action, video_action)| {
            let chord = self.keymap.chord(KeyContext::MpvOverlay, action)?;
            match crate::keymap::chord_to_mpv_input(chord) {
                Some(key) => Some(VideoKeyBinding::new(key, video_action)),
                None => {
                    tracing::warn!(
                        action = ?action,
                        chord = %crate::keymap::chord_to_config(chord),
                        "skipping unsupported mpv overlay keybinding"
                    );
                    None
                }
            }
        })
        .collect()
    }

    pub(in crate::app) fn on_video_overlay_event(
        &mut self,
        generation: u64,
        event: crate::player::video::VideoEvent,
    ) -> Vec<Cmd> {
        use crate::player::video::VideoEvent;
        if generation != self.video.generation || self.video.proc.is_none() {
            return Vec::new();
        }
        match event {
            VideoEvent::Eof => {
                if self.config.effective_auto_continue_videos() {
                    self.video_continue_next()
                } else {
                    self.finish_video_overlay(
                        t!("Video ended", "영상이 끝났어요", "動画が終了しました"),
                        StatusKind::Info,
                    )
                }
            }
            VideoEvent::Failed(detail) => {
                let msg = if detail.is_empty() {
                    t!(
                        "Video playback failed",
                        "영상 재생에 실패했어요",
                        "動画の再生に失敗しました"
                    )
                    .to_owned()
                } else {
                    format!(
                        "{} ({detail})",
                        t!(
                            "Video playback failed",
                            "영상 재생에 실패했어요",
                            "動画の再生に失敗しました"
                        )
                    )
                };
                self.finish_video_overlay(&msg, StatusKind::Error)
            }
            VideoEvent::Quit => self.finish_video_overlay(
                t!("Video closed", "영상 닫음", "動画を閉じました"),
                StatusKind::Info,
            ),
            VideoEvent::Next => self.video_skip(true),
            VideoEvent::Prev => self.video_skip(false),
            VideoEvent::TogglePause => vec![Cmd::VideoTogglePause],
            VideoEvent::Paused(paused) => {
                self.status.kind = StatusKind::Info;
                self.status.text = if paused {
                    t!("Video paused", "영상 일시정지", "動画を一時停止").to_owned()
                } else {
                    t!("Video playing", "영상 재생 중", "動画を再生中").to_owned()
                };
                self.dirty = true;
                Vec::new()
            }
            VideoEvent::Close => self.finish_video_overlay(
                t!("Video closed", "영상 닫음", "動画を閉じました"),
                StatusKind::Info,
            ),
            VideoEvent::ToggleFullscreen => {
                self.status.kind = StatusKind::Info;
                self.status.text = t!(
                    "Toggling video fullscreen",
                    "영상 전체 화면 전환",
                    "動画の全画面切り替え"
                )
                .to_owned();
                self.dirty = true;
                vec![Cmd::VideoToggleFullscreen]
            }
            VideoEvent::ToggleMute => {
                self.status.kind = StatusKind::Info;
                self.status.text = t!(
                    "Toggling video mute",
                    "영상 음소거 전환",
                    "動画のミュート切り替え"
                )
                .to_owned();
                self.dirty = true;
                vec![Cmd::VideoToggleMute]
            }
            VideoEvent::Closed => {
                // Ignore transient IPC disconnects while the overlay process is still alive.
                if self.video_open() {
                    return Vec::new();
                }
                self.finish_video_overlay(
                    t!("Video closed", "영상 닫음", "動画を閉じました"),
                    StatusKind::Info,
                )
            }
        }
    }

    pub(in crate::app) fn video_continue_next(&mut self) -> Vec<Cmd> {
        let cmds = self.advance_with_outgoing(true, true);
        self.video_follow_queue(cmds, t!("Next video…", "다음 영상…", "次の動画…"))
    }

    pub(in crate::app) fn video_skip(&mut self, forward: bool) -> Vec<Cmd> {
        let (cmds, status) = if forward {
            (
                self.advance_with_outgoing(false, false),
                t!("Next video…", "다음 영상…", "次の動画…"),
            )
        } else {
            (
                self.previous_track(),
                t!("Previous video…", "이전 영상…", "前の動画…"),
            )
        };
        self.video_follow_queue(cmds, status)
    }

    fn video_follow_queue(&mut self, mut cmds: Vec<Cmd>, status: &str) -> Vec<Cmd> {
        if self.attach_video_track_follow_up(&mut cmds, status) {
            return cmds;
        }
        tracing::error!("video queue move did not produce a Track intent");
        cmds.extend(self.finish_video_overlay(
            t!(
                "Video queue transition failed",
                "영상 대기열 전환에 실패했습니다",
                "動画キューの切り替えに失敗しました"
            ),
            StatusKind::Error,
        ));
        cmds
    }

    pub(in crate::app) fn select_eq_preset(&mut self, preset: EqPreset) -> Vec<Cmd> {
        self.eq_preset_intent(preset, false)
    }

    pub(in crate::app) fn select_streaming_mode(&mut self, mode: StreamingMode) -> Vec<Cmd> {
        if self.config.streaming.mode != mode {
            self.cancel_pending_streaming_recommendation();
        }
        self.config.streaming.mode = mode;
        self.dropdowns.streaming_open = false;
        self.dropdowns.search_source_open = false;
        self.status.text = format!(
            "{}: {}",
            t!("Streaming", "스트리밍", "ストリーミング"),
            mode.label()
        );
        self.dirty = true;
        vec![Cmd::Persist(PersistCmd::Config(Box::new(
            self.config.clone(),
        )))]
    }

    pub(in crate::app) fn on_key_player(&mut self, k: KeyEvent) -> Vec<Cmd> {
        if self.atlas_active() {
            return self.on_key_atlas(k);
        }
        match self.keymap.action(KeyContext::Player, k.into()) {
            Some(action) => self.on_player_action(action),
            None => Vec::new(),
        }
    }

    pub(in crate::app) fn on_player_action(&mut self, action: Action) -> Vec<Cmd> {
        match action {
            Action::Quit => {
                self.should_quit = true;
                Vec::new()
            }
            Action::Back | Action::Home => self.go_home(),
            Action::ToggleRadioMode => self.request_radio_mode_switch(),
            Action::ToggleAtlas => self.toggle_atlas(),
            Action::TogglePause => {
                if self.current_needs_load() {
                    return self.stay_on_current_track();
                }
                let paused = !self.playback.paused;
                // Use absolute pause rather than toggle so coalesced or retried inputs stay idempotent.
                self.player_intent(
                    "set_pause",
                    PlayerCmd::SetProperty {
                        name: "pause".to_owned(),
                        value: serde_json::Value::Bool(paused),
                    },
                    PlayerCommit::Pause {
                        paused,
                        clear_video_pause: true,
                    },
                )
            }
            Action::SeekBack | Action::SeekForward => {
                let delta = if matches!(action, Action::SeekBack) {
                    -self.audio.seek_seconds
                } else {
                    self.audio.seek_seconds
                };
                self.player_intent(
                    "seek_relative",
                    PlayerCmd::SeekRelative(delta, None),
                    PlayerCommit::Seek {
                        optimistic_position: None,
                    },
                )
            }
            Action::VolUp | Action::VolDown => {
                let volume = match action {
                    Action::VolUp => (self.playback.volume + VOLUME_STEP).min(VOLUME_MAX),
                    Action::VolDown => (self.playback.volume - VOLUME_STEP).max(0),
                    _ => unreachable!(),
                };
                self.player_intent(
                    "set_volume",
                    PlayerCmd::SetVolume(volume),
                    PlayerCommit::Volume {
                        volume,
                        pre_mute_volume: None,
                    },
                )
            }
            Action::ToggleMute => {
                let (volume, pre_mute_volume) = match self.playback.pre_mute_volume {
                    Some(previous) => (previous, None),
                    None => (0, Some(self.playback.volume)),
                };
                self.player_intent(
                    "set_volume",
                    PlayerCmd::SetVolume(volume),
                    PlayerCommit::Volume {
                        volume,
                        pre_mute_volume,
                    },
                )
            }
            Action::NextTrack => self.advance_with_outgoing(false, false),
            Action::PrevTrack => self.previous_track(),
            Action::CycleRating => {
                if let Some(song) = self.queue.current().cloned() {
                    if song.is_radio_station() {
                        let change = crate::rating::toggle_liked(
                            Arc::make_mut(&mut self.library),
                            Arc::make_mut(&mut self.signals),
                            &song,
                            signals::unix_now(),
                        );
                        self.record_rating_session_event(&song, change);
                        self.dirty = true;
                        return vec![Cmd::Persist(PersistCmd::Library)];
                    }
                    let now = signals::unix_now();
                    let change = crate::rating::cycle(
                        Arc::make_mut(&mut self.library),
                        Arc::make_mut(&mut self.signals),
                        &song,
                        now,
                    );
                    self.record_rating_session_event(&song, change);
                    self.dirty = true;
                    let mut persist = Vec::with_capacity(2);
                    if change.library_changed {
                        persist.push(Cmd::Persist(PersistCmd::Library));
                    }
                    if change.signals_changed {
                        persist.push(Cmd::Persist(PersistCmd::Signals));
                    }
                    return persist;
                }
                Vec::new()
            }
            Action::OpenLibrary => {
                self.mode = Mode::Library;
                if !self.library_tab_available(self.library_ui.tab) {
                    self.library_ui.tab = self.library_tabs()[0];
                }
                self.reset_playlist_ui_state();
                self.clear_library_filter();
                if self.effective_library_tab() == LibraryTab::Playlists {
                    self.hint_playlist_create();
                }
                self.dropdowns.eq_open = false;
                self.dropdowns.streaming_open = false;
                self.dropdowns.search_source_open = false;
                self.dirty = true;
                Vec::new()
            }
            Action::OpenQueue => {
                self.open_queue_popup();
                Vec::new()
            }
            Action::QueueRemove => {
                if self.queue.is_empty() {
                    Vec::new()
                } else {
                    self.remove_queue_range(self.queue.cursor_pos(), self.queue.cursor_pos())
                }
            }
            Action::LyricsDelayEarlier => {
                if self.adjust_lyrics_delay(LyricsDelayDirection::Earlier, Instant::now()) {
                    self.dirty = true;
                }
                Vec::new()
            }
            Action::LyricsDelayLater => {
                if self.adjust_lyrics_delay(LyricsDelayDirection::Later, Instant::now()) {
                    self.dirty = true;
                }
                Vec::new()
            }
            Action::ToggleLyrics => {
                self.lyrics.visible = !self.lyrics.visible;
                self.dirty = true;
                if self.lyrics.visible
                    && self.lyrics_stale()
                    && let Some(song) = self.queue.current().cloned()
                {
                    self.lyrics.loading = true;
                    return vec![fetch_lyrics_cmd(&song)];
                }
                Vec::new()
            }
            Action::Download => match self.queue.current().cloned() {
                Some(song) => self.start_download(song),
                None => Vec::new(),
            },
            Action::ToggleShuffle if self.current_is_radio_stream() => {
                self.radio_sync_status_note()
            }
            Action::CycleRepeat if self.current_is_radio_stream() => self.resync_radio_to_live(),
            Action::ToggleShuffle => {
                self.queue.toggle_shuffle();
                self.dirty = true;
                vec![self.save_playback_modes_cmd()]
            }
            Action::CycleRepeat => {
                if self
                    .apply_playback_mode(PlaybackModeAction::CycleRepeat)
                    .is_none()
                {
                    return Vec::new();
                }
                self.dirty = true;
                vec![self.save_playback_modes_cmd()]
            }
            Action::CycleEq => self.eq_preset_intent(self.audio.preset.cycled(), true),
            Action::ToggleNormalize => self.normalize_intent(!self.audio.normalize, false),
            Action::SpeedUp => self.adjust_speed(SPEED_STEP),
            Action::SpeedDown => self.adjust_speed(-SPEED_STEP),
            Action::SleepTimer => {
                self.open_sleep_popup();
                Vec::new()
            }
            Action::ChapterPrev => self.jump_chapter(false),
            Action::ChapterNext => self.jump_chapter(true),
            Action::AbLoopCycle => {
                self.handle_ab_loop_action(yututui_core::ab_loop::AbLoopAction::Cycle)
            }
            Action::AbLoopClear => {
                self.handle_ab_loop_action(yututui_core::ab_loop::AbLoopAction::Clear)
            }
            Action::OpenSettings => {
                self.open_settings();
                Vec::new()
            }
            Action::OpenAi => {
                self.enter_ai();
                Vec::new()
            }
            Action::IdentifyNowPlaying => self.open_now_playing_overlay(),
            Action::ToggleRecordings => {
                if self.overlays.recordings_browser.is_some() {
                    self.overlays.recordings_browser = None;
                } else if self.current_is_radio_stream() || !self.recorder.history.is_empty() {
                    self.overlays.recordings_browser = Some(RecordingsBrowser::default());
                } else {
                    self.status.kind = StatusKind::Info;
                    self.status.text = t!(
                        "Radio recordings appear here while a station plays",
                        "라디오 방송 중에 녹음 목록이 여기에 표시돼요",
                        "ラジオ再生中に録音一覧がここに表示されます"
                    )
                    .to_owned();
                }
                self.dirty = true;
                Vec::new()
            }
            Action::OpenSearch => {
                if self.active_search_surface() == ActiveSearchSurface::Local {
                    return self.open_local_find();
                }
                self.mode = Mode::Search;
                self.search.focus = SearchFocus::Input;
                self.search.input_cursor = TextCursor::at_end(&self.search.input);
                let search = self.search_config_for_mode();
                self.search.source = search.normalized_source(self.search.source);
                self.dropdowns.eq_open = false;
                self.dropdowns.streaming_open = false;
                self.dropdowns.search_source_open = false;
                self.dirty = true;
                Vec::new()
            }
            Action::AddToPlaylist => {
                if let Some(song) = self.queue.current().cloned() {
                    self.open_playlist_picker(vec![song]);
                }
                Vec::new()
            }
            Action::CopyLink => {
                let had_track = self.queue.current().is_some();
                let url = self.queue.current().and_then(|s| {
                    s.share_url().or_else(|| {
                        self.recover_youtube_id(s)
                            .map(|id| format!("https://www.youtube.com/watch?v={id}"))
                    })
                });
                match url {
                    Some(url) => {
                        copy_to_clipboard(&url);
                        self.status.kind = StatusKind::Info;
                        self.status.text = t!(
                            "✓ Link copied to clipboard",
                            "✓ 링크가 클립보드에 복사됐어요",
                            "✓ リンクをクリップボードにコピーしました"
                        )
                        .to_owned();
                        self.dirty = true;
                    }
                    None if had_track => {
                        self.status.text = t!(
                            "This track is local-only — no YouTube link",
                            "로컬 전용 트랙이라 유튜브 링크가 없어요",
                            "ローカル専用の曲のため YouTube リンクがありません"
                        )
                        .to_owned();
                        self.dirty = true;
                    }
                    None => {}
                }
                Vec::new()
            }
            Action::PlayVideo => self.toggle_video_overlay(),
            Action::ToggleVideoLayout => self.toggle_video_layout(),
            _ => Vec::new(),
        }
    }

    pub(in crate::app) fn play_now(&mut self, song: Song) -> Vec<Cmd> {
        let requested_song = song.clone();
        let (plan, outcome) = self.queue.prepare_play_now_many(vec![song]);
        debug_assert_eq!(outcome.requested(), 1);
        if outcome.added() == 0 {
            self.status.kind = StatusKind::Error;
            self.status.text =
                t!("Queue is full", "큐가 가득 찼어요", "キューがいっぱいです").to_string();
            self.dirty = true;
            return Vec::new();
        }
        debug_assert_eq!(outcome.selected_cursor(), Some(plan.cursor_pos()));
        self.load_prepared_queue_mutation(plan, vec![requested_song], outcome.added())
    }

    pub(in crate::app) fn play_now_many(&mut self, songs: Vec<Song>) -> Vec<Cmd> {
        if songs.is_empty() {
            return Vec::new();
        }
        let requested_songs = songs.clone();
        let (plan, outcome) = self.queue.prepare_play_now_many(songs);
        debug_assert_eq!(outcome.requested(), requested_songs.len());
        if outcome.added() == 0 {
            self.status.kind = StatusKind::Error;
            self.status.text =
                t!("Queue is full", "큐가 가득 찼어요", "キューがいっぱいです").to_string();
            self.dirty = true;
            return Vec::new();
        }
        debug_assert_eq!(outcome.selected_cursor(), Some(plan.cursor_pos()));
        self.load_prepared_queue_mutation(plan, requested_songs, outcome.added())
    }

    pub(in crate::app) fn enqueue(&mut self, song: Song) -> Vec<Cmd> {
        self.enqueue_many(vec![song])
    }

    pub(in crate::app) fn enqueue_many(&mut self, songs: Vec<Song>) -> Vec<Cmd> {
        if songs.is_empty() {
            return Vec::new();
        }
        let queued_songs = songs.clone();
        let requested = songs.len();
        let was_idle = self.prefetch.loaded_video_id.is_none();
        if was_idle {
            let (plan, outcome) = self.queue.prepare_idle_enqueue(songs);
            debug_assert_eq!(outcome.requested(), requested);
            if outcome.added() == 0 {
                self.status.kind = StatusKind::Error;
                self.status.text =
                    t!("Queue is full", "큐가 가득 찼어요", "キューがいっぱいです").to_string();
                self.dirty = true;
                return Vec::new();
            }
            debug_assert_eq!(outcome.selected_cursor(), Some(plan.cursor_pos()));
            return self.load_prepared_queue_mutation(plan, queued_songs, outcome.added());
        }

        let enqueue_next = self.config.effective_enqueue_next();
        let added = if enqueue_next {
            self.queue.insert_next_many(songs)
        } else {
            self.queue.extend(songs)
        };
        if added == 0 {
            self.status.kind = StatusKind::Error;
            self.status.text =
                t!("Queue is full", "큐가 가득 찼어요", "キューがいっぱいです").to_string();
            self.dirty = true;
            return Vec::new();
        }
        self.forget_why_gem_ids(
            queued_songs
                .iter()
                .take(added)
                .map(|song| song.video_id.as_str()),
        );
        let cmds = self.request_romanization_for_songs(&queued_songs);
        let first_title = self.display_title(&queued_songs[0]).into_owned();
        self.status.kind = StatusKind::Info;
        self.status.text = if requested == 1 && added == 1 {
            let prefix = if enqueue_next {
                t!("Added next:", "다음 곡으로 추가:", "次の曲に追加:")
            } else {
                t!("Added to queue:", "큐에 추가:", "キューに追加:")
            };
            format!("{prefix} {first_title}")
        } else if enqueue_next {
            format!(
                "{} {}",
                added,
                t!(
                    "tracks added next",
                    "곡을 다음 곡으로 추가",
                    "曲を次の曲に追加"
                )
            )
        } else {
            format!(
                "{} {}",
                added,
                t!(
                    "tracks added to queue",
                    "곡을 큐에 추가",
                    "曲をキューに追加"
                )
            )
        };
        self.dirty = true;
        cmds
    }

    /// Call before `advance` (reads `queue.current()`); do not call on playback errors.
    pub(in crate::app) fn record_outgoing(&mut self, full: bool) -> Vec<Cmd> {
        let Some(song) = self.queue.current().cloned() else {
            return Vec::new();
        };
        let mut cmds = Vec::new();
        if song.is_radio_station() {
            return cmds;
        }
        let artist_key = signals::normalize_artist(&song.artist);
        let now = signals::unix_now();
        if full {
            self.signals_mut()
                .record_play(&song.video_id, &artist_key, 1.0, now);
            self.record_session_event(&artist_key, Outcome::FullPlay, 1.0);
        } else {
            let completion = self.playback_completion();
            let scale = self.skip_feedback_scale();
            self.signals_mut()
                .record_skip(&song.video_id, &artist_key, completion, now, scale);
            let outcome = if completion < signals::STRONG_SKIP_FRAC {
                Outcome::QuickSkip
            } else {
                Outcome::Skip
            };
            self.record_session_event(&artist_key, outcome, completion);
        }
        cmds.push(Cmd::Persist(PersistCmd::Signals));
        if let Some(feedback) = self.maybe_summarize_feedback() {
            cmds.push(feedback);
        }
        cmds
    }

    /// Returns 0.5 when position is unknown so pre-start skips do not register as strong dislikes.
    pub(in crate::app) fn playback_completion(&self) -> f32 {
        match (self.playback.time_pos(), self.playback.duration) {
            (Some(t), Some(d)) if d > 0.0 => (t / d).clamp(0.0, 1.0) as f32,
            _ => 0.5,
        }
    }

    pub(in crate::app) fn record_session_event(
        &mut self,
        artist_key: &str,
        outcome: Outcome,
        completion: f32,
    ) {
        let buf = &mut self.streaming.session_events;
        buf.push_back(SessionEvent {
            artist_key: artist_key.to_owned(),
            outcome,
            completion,
        });
        while buf.len() > SESSION_EVENTS_CAP {
            buf.pop_front();
        }
    }

    pub(in crate::app) fn record_rating_session_event(
        &mut self,
        song: &Song,
        change: crate::rating::RatingChange,
    ) {
        let Some(signal) = crate::rating::session_signal(song, change) else {
            return;
        };
        let outcome = match signal {
            crate::rating::SessionRatingSignal::Like => Outcome::Like,
            crate::rating::SessionRatingSignal::Dislike => Outcome::Dislike,
        };
        self.record_session_event(
            &signals::normalize_artist(&song.artist),
            outcome,
            self.playback_completion(),
        );
    }

    /// Scales learned artist skip penalty by session length so early sampling carries less weight.
    pub(in crate::app) fn skip_feedback_scale(&self) -> f32 {
        match self.session.plays {
            0..=4 => 0.3,
            5..=10 => 0.6,
            _ => 1.0,
        }
    }

    pub(in crate::app) fn note_session_activity(&mut self) {
        let now = signals::unix_now();
        if self
            .session
            .last_activity_at
            .is_some_and(|prev| now - prev > SESSION_GAP_SECS)
        {
            self.session.plays = 0;
        }
        self.session.plays = self.session.plays.saturating_add(1);
        self.session.last_activity_at = Some(now);
    }

    pub(in crate::app) fn current_needs_load(&self) -> bool {
        self.queue.current().is_some_and(|song| {
            self.prefetch.loaded_video_id.as_deref() != Some(song.video_id.as_str())
        })
    }

    pub fn current_is_radio_stream(&self) -> bool {
        self.queue.current().is_some_and(Song::is_radio_station)
    }

    pub fn streaming_active(&self) -> bool {
        self.autoplay_streaming
            && !self.radio_dedicated_mode
            && !self.local_dedicated_mode
            && !self.current_is_radio_stream()
    }

    /// A stale `cache_time` is still a lower bound, so a clearly behind verdict survives staleness
    /// while an at-edge verdict degrades to `None`.
    pub fn radio_behind_secs(&self) -> Option<f64> {
        if !self.current_is_radio_stream() {
            return None;
        }
        let edge = self.playback.cache_time?;
        let at = self.playback.cache_time_at?;
        let behind = (edge - self.playback.time_pos()?).max(0.0);
        let stale = !self.playback.paused && at.elapsed().as_secs_f64() > CACHE_TIME_STALE_SECS;
        if stale && behind <= LIVE_SYNC_THRESHOLD_SECS {
            return None;
        }
        Some(behind)
    }

    pub fn radio_live_synced(&self) -> Option<bool> {
        self.radio_behind_secs()
            .map(|behind| behind <= LIVE_SYNC_THRESHOLD_SECS)
    }

    pub(in crate::app) fn radio_sync_status_note(&mut self) -> Vec<Cmd> {
        self.status.kind = StatusKind::Info;
        self.status.text = match self.radio_behind_secs() {
            Some(b) if b <= LIVE_SYNC_THRESHOLD_SECS => t!(
                "Live: at the live edge",
                "라이브: 실시간 재생 중",
                "ライブ: リアルタイム再生中"
            )
            .to_owned(),
            Some(b) => {
                let key = self.keymap.label_for_display(
                    crate::keymap::KeyContext::Player,
                    Action::CycleRepeat,
                    self.retro_mode(),
                );
                match crate::i18n::current() {
                    crate::i18n::Language::Korean => {
                        format!("라이브: {}초 뒤처짐 — {key} 키로 다시 맞추기", b as i64)
                    }
                    crate::i18n::Language::Japanese => {
                        format!("ライブ: {}秒遅れ — {key} キーで再同期", b as i64)
                    }
                    _ => format!("Live: {}s behind — press {key} to re-sync", b as i64),
                }
            }
            None => t!(
                "Live: sync state unknown",
                "라이브: 동기화 상태를 알 수 없어요",
                "ライブ: 同期状態が不明です"
            )
            .to_owned(),
        };
        self.dirty = true;
        Vec::new()
    }

    pub(in crate::app) fn resync_radio_to_live(&mut self) -> Vec<Cmd> {
        if self.queue.current().is_none() {
            return Vec::new();
        }
        let behind = self.radio_behind_secs();
        if let Some(b) = behind
            && b <= LIVE_SYNC_THRESHOLD_SECS
            && !self.playback.paused
        {
            self.status.kind = StatusKind::Info;
            self.status.text = t!(
                "Live: at the live edge",
                "라이브: 실시간 재생 중",
                "ライブ: リアルタイム再生中"
            )
            .to_owned();
            self.dirty = true;
            return Vec::new();
        }
        let seek_failed_recently = self
            .radio_resync_at
            .is_some_and(|at| at.elapsed().as_secs_f64() < RESYNC_RETRY_WINDOW_SECS);
        if let Some(edge) = self.playback.cache_time
            && behind.is_some()
            && !seek_failed_recently
        {
            return self.radio_live_seek_intent((edge - LIVE_EDGE_SEEK_MARGIN_SECS).max(0.0));
        }
        self.reconnect_radio_to_live()
    }

    pub(in crate::app) fn lyrics_stale(&self) -> bool {
        match (&self.lyrics.track, self.queue.current()) {
            (Some(l), Some(cur)) => l.video_id.as_ref() != cur.video_id.as_str(),
            (None, Some(_)) => true,
            _ => false,
        }
    }

    pub(in crate::app) fn reset_progress(&mut self) {
        self.playback
            .clock
            .jump(Discontinuity::TrackRestart, None, None);
        self.playback.duration = None;
        self.playback.paused = false;
        self.playback.stream_now_playing = None;
        self.playback.cache_time = None;
        self.playback.cache_time_at = None;
        self.anim.last_shown_sec = -1;
        self.anim.last_shown_cache_sec = -1;
        self.radio_resync_at = None;
    }
}
