use super::*;
use crate::remote::proto::{
    ArtworkRef, BanTarget, InstanceMode, QueueItemSnapshot, RemoteCommand, RemoteResponse,
    RemoteSettingChange, SettingsSnapshot, StatusSnapshot, ToggleState,
};

impl App {
    pub(in crate::app) fn remote_reply_plan(cmd: &RemoteCommand) -> Option<RemoteReplyPlan> {
        match cmd {
            RemoteCommand::Next | RemoteCommand::Prev => Some(RemoteReplyPlan::Transport),
            RemoteCommand::TogglePause => Some(RemoteReplyPlan::Pause),
            RemoteCommand::VolumeUp
            | RemoteCommand::VolumeDown
            | RemoteCommand::SetVolume { .. } => Some(RemoteReplyPlan::Volume),
            RemoteCommand::SeekBack | RemoteCommand::SeekForward => {
                Some(RemoteReplyPlan::NowPlaying)
            }
            RemoteCommand::SeekTo { .. }
            | RemoteCommand::Chapter { .. }
            | RemoteCommand::AbLoop { .. }
            | RemoteCommand::QueuePlay { .. }
            | RemoteCommand::QueuePlayIfRevision { .. }
            | RemoteCommand::QueueRemove { .. }
            | RemoteCommand::QueueRemoveIfRevision { .. }
            | RemoteCommand::ResumeSession
            | RemoteCommand::SetSetting { .. } => Some(RemoteReplyPlan::Status),
            _ => None,
        }
    }

    pub(crate) fn resolve_remote_reply(&self, plan: RemoteReplyPlan) -> RemoteResponse {
        match plan {
            RemoteReplyPlan::Fixed(response) => *response,
            RemoteReplyPlan::Pause => RemoteResponse::ok(self.pause_line()),
            RemoteReplyPlan::Volume => RemoteResponse::ok(self.vol_line()),
            RemoteReplyPlan::Status => RemoteResponse::status(self.status_snapshot()),
            RemoteReplyPlan::Transport => self.transport_resp(),
            RemoteReplyPlan::NowPlaying => RemoteResponse::ok(self.now_playing_line()),
        }
    }

    #[cfg(test)]
    pub(in crate::app) fn apply_remote(
        &mut self,
        cmd: RemoteCommand,
    ) -> (RemoteResponse, Vec<Cmd>) {
        self.apply_remote_inner(cmd, true)
    }

    pub(in crate::app) fn apply_remote_inner(
        &mut self,
        cmd: RemoteCommand,
        build_status: bool,
    ) -> (RemoteResponse, Vec<Cmd>) {
        let ok_status = |app: &Self| {
            if build_status {
                RemoteResponse::status(app.status_snapshot())
            } else {
                RemoteResponse::ok(String::new())
            }
        };
        if cmd
            .expected_queue_rev()
            .is_some_and(|rev| rev != self.queue.rev())
        {
            return (RemoteResponse::err("stale_rev"), Vec::new());
        }
        match cmd {
            RemoteCommand::Next => {
                let cmds = self.on_player_action(Action::NextTrack);
                (self.transport_resp(), cmds)
            }
            RemoteCommand::Prev => {
                let cmds = self.on_player_action(Action::PrevTrack);
                (self.transport_resp(), cmds)
            }
            RemoteCommand::TogglePause => {
                let cmds = self.on_player_action(Action::TogglePause);
                (RemoteResponse::ok(self.pause_line()), cmds)
            }
            RemoteCommand::Play { .. } | RemoteCommand::Enqueue { .. } => {
                (RemoteResponse::err("daemon_required"), Vec::new())
            }
            // Handled in the top-level reducer so the reply stays open until the blocking writer completes.
            RemoteCommand::ExportPersonalData { .. } => {
                (RemoteResponse::err("invalid_export_dispatch"), Vec::new())
            }
            RemoteCommand::SyncNow | RemoteCommand::SyncRevokeDevice { .. } => (
                RemoteResponse::err("invalid_personal_sync_dispatch"),
                Vec::new(),
            ),
            RemoteCommand::VolumeUp => {
                let cmds = self.on_player_action(Action::VolUp);
                (RemoteResponse::ok(self.vol_line()), cmds)
            }
            RemoteCommand::VolumeDown => {
                let cmds = self.on_player_action(Action::VolDown);
                (RemoteResponse::ok(self.vol_line()), cmds)
            }
            RemoteCommand::SetVolume { percent } => {
                let volume = percent.clamp(0, crate::playback_policy::VOLUME_MAX);
                (
                    RemoteResponse::ok(format!("volume: {volume}%")),
                    self.player_intent(
                        "set_volume",
                        PlayerCmd::SetVolume(volume),
                        PlayerCommit::Volume {
                            volume,
                            pre_mute_volume: None,
                        },
                    ),
                )
            }
            RemoteCommand::Sleep { minutes } => {
                let (response, cmds) = match minutes {
                    Some(0) => {
                        let cmds = self.cancel_sleep_timer();
                        (
                            RemoteResponse::ok(
                                t!(
                                    "sleep timer off",
                                    "수면 타이머 꺼짐",
                                    "スリープタイマーをオフにしました"
                                )
                                .to_owned(),
                            ),
                            cmds,
                        )
                    }
                    Some(minutes) => {
                        let cmds = self.arm_sleep_timer(minutes);
                        (self.sleep_timer_resp(), cmds)
                    }
                    None => {
                        let preset = self.config.sleep_timer.effective_default_minutes();
                        let cmds = self.arm_sleep_timer(preset);
                        (self.sleep_timer_resp(), cmds)
                    }
                };
                (response, cmds)
            }
            RemoteCommand::Ban { target } => self.remote_ban(target),
            RemoteCommand::SeekTo { ms } => {
                if self.queue.current().is_none() {
                    return (RemoteResponse::err("queue_empty"), Vec::new());
                }
                // Remote API clamps out-of-range seeks (unlike MPRIS, which ignores them) and caps unknown-duration seeks.
                let secs = crate::playback_policy::clamp_seek_target(
                    ms as f64 / 1000.0,
                    self.playback.duration,
                );
                let cmds = self.apply_media(crate::media::MediaCommand::SeekTo(secs));
                (ok_status(self), cmds)
            }
            RemoteCommand::Chapter { direction } => {
                // Matches daemon loaded_video_id guard for parity.
                if self.queue.current().is_none() || self.prefetch.loaded_video_id.is_none() {
                    return (RemoteResponse::err("nothing_playing"), Vec::new());
                }
                match self.try_jump_chapter(direction) {
                    Ok(cmds) => (ok_status(self), cmds),
                    Err(refusal) => (RemoteResponse::err(refusal.reason()), Vec::new()),
                }
            }
            RemoteCommand::AbLoop { action } => match self.try_ab_loop(action, false) {
                Ok(cmds) => (ok_status(self), cmds),
                Err(refusal) => (RemoteResponse::err(refusal.reason()), Vec::new()),
            },
            RemoteCommand::SeekBack => {
                let cmds = self.on_player_action(Action::SeekBack);
                (RemoteResponse::ok(self.now_playing_line()), cmds)
            }
            RemoteCommand::SeekForward => {
                let cmds = self.on_player_action(Action::SeekForward);
                (RemoteResponse::ok(self.now_playing_line()), cmds)
            }
            RemoteCommand::ToggleShuffle => {
                self.queue.toggle_shuffle();
                self.dirty = true;
                (
                    RemoteResponse::status(self.status_snapshot()),
                    vec![self.save_playback_modes_cmd()],
                )
            }
            RemoteCommand::CycleRepeat => {
                if self
                    .apply_playback_mode(PlaybackModeAction::CycleRepeat)
                    .is_none()
                {
                    return (
                        RemoteResponse::err("incompatible_playback_modes"),
                        Vec::new(),
                    );
                }
                self.dirty = true;
                (
                    RemoteResponse::status(self.status_snapshot()),
                    vec![self.save_playback_modes_cmd()],
                )
            }
            RemoteCommand::QueuePlay { position }
            | RemoteCommand::QueuePlayIfRevision { position, .. } => {
                self.remote_queue_play(position, build_status)
            }
            RemoteCommand::QueueRemove { position }
            | RemoteCommand::QueueRemoveIfRevision { position, .. } => {
                self.remote_queue_remove(position)
            }
            // Queue reorder only (no player commands or epoch bump); mirrors daemon arm for parity.
            RemoteCommand::QueueMove { from, to, .. } => {
                if self.queue.move_item(from, to).is_none() {
                    (RemoteResponse::err("queue_index"), Vec::new())
                } else {
                    self.commit_queue_removal_ui(self.queue_popup.cursor);
                    self.dirty = true;
                    (RemoteResponse::status(self.status_snapshot()), Vec::new())
                }
            }
            RemoteCommand::QueueClearUpcoming { .. } => {
                if self.queue.clear_upcoming() > 0 {
                    self.commit_queue_removal_ui(self.queue_popup.cursor);
                    self.dirty = true;
                }
                (RemoteResponse::status(self.status_snapshot()), Vec::new())
            }
            RemoteCommand::Streaming { state } => self.remote_set_streaming(state),
            RemoteCommand::SetSetting { change } => self.remote_set_setting(change),
            RemoteCommand::ResumeSession => self.remote_resume_session(),
            RemoteCommand::Status => (RemoteResponse::status(self.status_snapshot()), Vec::new()),
            RemoteCommand::Quit => {
                let cmds = self.quit_app();
                (RemoteResponse::ok("quitting ytt".to_string()), cmds)
            }
            RemoteCommand::Listening { action } => self.remote_listening(action),
        }
    }

    fn remote_queue_play(
        &mut self,
        position: usize,
        build_status: bool,
    ) -> (RemoteResponse, Vec<Cmd>) {
        if position >= self.queue.len() {
            return (RemoteResponse::err("queue_index"), Vec::new());
        }
        let cmds = self.queue_popup_play(position);
        let resp = if build_status {
            RemoteResponse::status(self.status_snapshot())
        } else {
            RemoteResponse::ok(String::new())
        };
        (resp, cmds)
    }

    fn remote_ban(&mut self, target: BanTarget) -> (RemoteResponse, Vec<Cmd>) {
        if !self.streaming_active() {
            return (RemoteResponse::err("not_streaming"), Vec::new());
        }
        let Some(song) = self.queue.current() else {
            return (RemoteResponse::err("no_current_track"), Vec::new());
        };
        if target == BanTarget::Track && crate::streaming::TasteEdit::ban_track(song).is_err() {
            return (RemoteResponse::err("no_track_id"), Vec::new());
        }
        if target == BanTarget::Artist && crate::streaming::TasteEdit::ban_artist(song).is_err() {
            return (RemoteResponse::err("no_artist"), Vec::new());
        }
        let commands = match target {
            BanTarget::Track => self.ban_current_track(),
            BanTarget::Artist => self.ban_current_artist(),
        };
        (RemoteResponse::ok("ban applied".to_owned()), commands)
    }

    fn remote_queue_remove(&mut self, position: usize) -> (RemoteResponse, Vec<Cmd>) {
        if position >= self.queue.len() {
            return (RemoteResponse::err("queue_index"), Vec::new());
        }
        let mut cmds = self.remove_queue_range(position, position);
        // Current-inclusive removals refill on Track commit; non-current removals refill synchronously here.
        let waits_for_player = cmds
            .iter()
            .any(|cmd| matches!(cmd, Cmd::PlayerControl(PlayerControl::Intent(_))));
        if !waits_for_player {
            cmds.extend(self.maybe_autoplay_extend());
        }
        (RemoteResponse::status(self.status_snapshot()), cmds)
    }

    fn remote_resume_session(&mut self) -> (RemoteResponse, Vec<Cmd>) {
        if self.queue.current().is_none() {
            let Some(song) = self.library.history.front().cloned() else {
                return (RemoteResponse::err("session_empty"), Vec::new());
            };
            let cmds = self.replace_queue_and_load(
                vec![song],
                0,
                None,
                QueueReplacementOptions {
                    force_autoplay_extend: self.autoplay_streaming,
                    ..QueueReplacementOptions::default()
                },
            );
            return (RemoteResponse::status(self.status_snapshot()), cmds);
        }
        let cmds = self.resume_current_track();
        (RemoteResponse::status(self.status_snapshot()), cmds)
    }

    fn remote_set_streaming(&mut self, state: ToggleState) -> (RemoteResponse, Vec<Cmd>) {
        if self.local_dedicated_mode {
            self.status.text = t!(
                "Autoplay stays off in Local Deck",
                "로컬 덱에서는 자동재생이 꺼져 있어요",
                "ローカルデッキでは自動再生はオフのままです"
            )
            .to_owned();
            self.dirty = true;
            return (
                RemoteResponse::err("streaming_unavailable_in_local_mode"),
                Vec::new(),
            );
        }
        let on = state.resolve(self.autoplay_streaming);
        if self
            .apply_playback_mode(PlaybackModeAction::SetStreaming(on))
            .is_none()
        {
            return (
                RemoteResponse::err("incompatible_playback_modes"),
                Vec::new(),
            );
        }
        self.status.text = format!(
            "{}: {}",
            t!("Autoplay", "자동재생", "自動再生"),
            if on { "✓" } else { "✗" }
        );
        self.dirty = true;
        let mut cmds = vec![self.save_playback_modes_cmd()];
        if on {
            cmds.extend(self.force_autoplay_extend());
        }
        (
            RemoteResponse::ok(format!("streaming {}", if on { "on" } else { "off" })),
            cmds,
        )
    }

    fn remote_set_setting(&mut self, change: RemoteSettingChange) -> (RemoteResponse, Vec<Cmd>) {
        match change {
            RemoteSettingChange::AutoplayStreaming { value } => {
                self.remote_set_streaming(if value {
                    ToggleState::On
                } else {
                    ToggleState::Off
                })
            }
            RemoteSettingChange::StreamingMode { value } => {
                if self.config.streaming.mode != value {
                    self.cancel_pending_streaming_recommendation();
                }
                self.config.streaming.mode = value;
                self.status.text = format!("Curating style: {}", value.label());
                self.dirty = true;
                let mut cmds = vec![Cmd::Persist(PersistCmd::Config(Box::new(
                    self.config.clone(),
                )))];
                if self.autoplay_streaming {
                    cmds.extend(self.force_autoplay_extend());
                }
                (RemoteResponse::status(self.status_snapshot()), cmds)
            }
            RemoteSettingChange::StreamingSource { value } => {
                let search = self.config.effective_search();
                let source = search.normalized_streaming_source(value);
                if self.config.search.streaming_source != source {
                    self.cancel_pending_streaming_recommendation();
                }
                self.config.search.streaming_source = source;
                self.status.text = format!("Streaming source: {}", source.label());
                self.dirty = true;
                let mut cmds = vec![Cmd::Persist(PersistCmd::Config(Box::new(
                    self.config.clone(),
                )))];
                if self.autoplay_streaming {
                    cmds.extend(self.force_autoplay_extend());
                }
                (RemoteResponse::status(self.status_snapshot()), cmds)
            }
            RemoteSettingChange::Speed { tenths } => {
                let speed = settings::clamp_speed(f64::from(tenths) / 10.0);
                (
                    RemoteResponse::status(self.status_snapshot()),
                    self.player_intent(
                        "set_speed",
                        PlayerCmd::SetProperty {
                            name: "speed".to_owned(),
                            value: serde_json::Value::from(speed),
                        },
                        PlayerCommit::Speed {
                            speed,
                            announce: true,
                            persist: true,
                        },
                    ),
                )
            }
            RemoteSettingChange::SeekSeconds { seconds } => {
                let seek_seconds = settings::clamp_seek_seconds(f64::from(seconds));
                self.audio.seek_seconds = seek_seconds;
                self.config.seek_seconds = Some(seek_seconds);
                self.status.text = format!("Seek step: {:.0}s", seek_seconds);
                self.dirty = true;
                (
                    RemoteResponse::status(self.status_snapshot()),
                    vec![Cmd::Persist(PersistCmd::Config(Box::new(
                        self.config.clone(),
                    )))],
                )
            }
            RemoteSettingChange::Normalize { value } => (
                RemoteResponse::status(self.status_snapshot()),
                self.normalize_intent(value, true),
            ),
            RemoteSettingChange::Gapless { value } => {
                self.config.gapless = Some(value);
                self.status.text = format!("Gapless: {}", if value { "on" } else { "off" });
                self.dirty = true;
                (
                    RemoteResponse::status(self.status_snapshot()),
                    vec![Cmd::Persist(PersistCmd::Config(Box::new(
                        self.config.clone(),
                    )))],
                )
            }
            RemoteSettingChange::LocalCrossfade { tenths } => {
                let Some(next) = crate::crossfade::LocalCrossfade::from_remote_tenths(tenths)
                else {
                    return (RemoteResponse::err("crossfade_range"), Vec::new());
                };
                let cmds = self.set_local_crossfade(next);
                (RemoteResponse::status(self.status_snapshot()), cmds)
            }
            RemoteSettingChange::AiEnabled { value } => {
                let old_ai_enabled = self.config.effective_ai_enabled();
                self.config.ai_enabled = Some(value);
                if !value {
                    self.ai.available = false;
                    self.cancel_pending_streaming_recommendation();
                    self.streaming.ai_cache.clear();
                }
                self.status.text = format!("DJ Gem: {}", if value { "on" } else { "off" });
                self.dirty = true;
                let mut cmds = vec![Cmd::Persist(PersistCmd::Config(Box::new(
                    self.config.clone(),
                )))];
                if self.config.effective_ai_enabled() != old_ai_enabled {
                    cmds.push(Cmd::ReloadAi {
                        key: self.config.effective_ai_service_key(),
                        model: self.ai.model,
                        assistant_enabled: self.config.effective_ai_enabled(),
                    });
                }
                (RemoteResponse::status(self.status_snapshot()), cmds)
            }
            RemoteSettingChange::RadioMode { state } => {
                let next = state.resolve(self.radio_dedicated_mode);
                let cmds = if next == self.radio_dedicated_mode {
                    Vec::new()
                } else if next {
                    self.apply_radio_mode_confirm(RadioModeConfirm::Enter)
                } else {
                    self.apply_radio_mode_confirm(RadioModeConfirm::Exit)
                };
                (RemoteResponse::status(self.status_snapshot()), cmds)
            }
        }
    }

    fn transport_resp(&self) -> RemoteResponse {
        if self.prefetch.loaded_video_id.is_some() && self.queue.current().is_some() {
            RemoteResponse::ok(self.now_playing_line())
        } else if self.queue.is_empty() {
            RemoteResponse::err("queue_empty")
        } else {
            RemoteResponse::err("queue_end")
        }
    }

    fn now_playing_line(&self) -> String {
        match self.queue.current() {
            Some(s) => self.display_song_label(s),
            None => "nothing playing".to_string(),
        }
    }

    fn pause_line(&self) -> String {
        let state = if self.playback.paused {
            "paused"
        } else {
            "playing"
        };
        match self.queue.current() {
            Some(s) => format!("{state}: {}", self.display_song_label(s)),
            None => state.to_string(),
        }
    }

    fn vol_line(&self) -> String {
        format!("volume {}%", self.playback.volume)
    }

    fn status_snapshot(&self) -> StatusSnapshot {
        let cur = self.queue.current();
        let (position, total) = self.queue.position();
        let mut settings = SettingsSnapshot::from_config(&self.config, self.radio_dedicated_mode);
        settings.autoplay_streaming = self.autoplay_streaming;
        settings.speed_tenths = (self.playback.speed * 10.0).round() as u16;
        settings.seek_seconds = self.audio.seek_seconds.round() as u16;
        settings.normalize = self.audio.normalize;
        settings.long_form_seek = self.playback.long_form_seek_runtime.map(|synced| {
            let runtime = synced.runtime;
            crate::remote::proto::LongFormSeekRuntimeSnapshot {
                effective: crate::remote::publish::long_form_seek_effective(
                    runtime.status.effective,
                ),
                reason: crate::remote::publish::long_form_seek_reason(runtime.status.reason),
                last_failure: runtime
                    .last_failure
                    .map(crate::remote::publish::long_form_seek_reason),
                last_cleanup_ms: runtime.last_cleanup_ms,
            }
        });
        StatusSnapshot {
            title: cur.map(|s| crate::api::sanitize_title(self.display_title(s).as_ref())),
            artist: cur.map(|s| crate::api::sanitize_artist(self.display_artist(s).as_ref())),
            paused: self.playback.paused,
            volume: self.playback.volume,
            position: if total == 0 { 0 } else { position },
            total,
            streaming: self.streaming_active(),
            owner_mode: InstanceMode::StandaloneTui,
            settings,
            queue: self
                .queue
                .ordered_iter()
                .enumerate()
                .map(|(index, song)| QueueItemSnapshot {
                    title: crate::api::sanitize_title(self.display_title(song).as_ref()),
                    artist: crate::api::sanitize_artist(self.display_artist(song).as_ref()),
                    duration: crate::api::sanitize_duration(&song.duration),
                    current: index == self.queue.cursor_pos(),
                })
                .collect(),
            shuffle: self.queue.shuffle,
            repeat: self.queue.repeat,
            elapsed_ms: cur.and(self.playback.time_pos()).map(|pos| {
                let mut pos = pos;
                if !self.playback.paused
                    && let Some(at) = self.playback.time_pos_at()
                {
                    pos += at.elapsed().as_secs_f64() * self.playback.speed;
                }
                if let Some(duration) = self.playback.duration {
                    pos = pos.min(duration);
                }
                (pos.max(0.0) * 1000.0) as u64
            }),
            duration_ms: cur
                .and(self.playback.duration)
                .map(|duration| (duration.max(0.0) * 1000.0) as u64),
            is_live: cur.is_some_and(|song| song.is_radio_station()),
            queue_rev: Some(self.queue.rev()),
            track_id: cur.map(|song| crate::api::sanitize_provider_id(&song.video_id)),
            position_epoch: self.playback.position_epoch(),
            sleep_remaining_secs: self
                .sleep
                .timer
                .and_then(|timer| timer.remaining_secs(std::time::Instant::now())),
            banned_tracks: self.streaming.taste.banned_track_count(),
            banned_artists: self.streaming.taste.banned_artist_count(),
            seed_terms: self.streaming.taste.seed_term_count(),
            ab_loop: crate::remote::proto::AbLoopModel::from_state(self.playback.ab_loop),
            artwork: cur.and_then(|song| {
                self.media_art
                    .as_ref()
                    .filter(|art| art.key == song.video_id)
                    .map(|art| ArtworkRef {
                        key: art.key.clone(),
                        path: Some(art.path.to_string_lossy().into_owned()),
                        mime: None,
                    })
            }),
            personal_sync: Some(crate::sync::service::read_current_status(
                self.personal_state.sync.in_progress,
            )),
        }
    }

    pub fn core_view(&self) -> crate::remote::publish::CoreView<'_> {
        let cur = self.queue.current();
        crate::remote::publish::CoreView {
            queue: &self.queue,
            paused: self.playback.paused,
            volume: self.playback.volume,
            speed_tenths: (self.playback.speed * 10.0).round() as u16,
            elapsed_ms: cur.and(self.playback.time_pos()).map(|mut pos| {
                if !self.playback.paused
                    && let Some(at) = self.playback.time_pos_at()
                {
                    pos += at.elapsed().as_secs_f64() * self.playback.speed;
                }
                if let Some(duration) = self.playback.duration {
                    pos = pos.min(duration);
                }
                (pos.max(0.0) * 1000.0) as u64
            }),
            duration_ms: cur
                .and(self.playback.duration)
                .map(|duration| (duration.max(0.0) * 1000.0) as u64),
            seek_landed: self.playback.clock.seek_landed(),
            position_epoch: self.playback.position_epoch(),
            streaming: self.streaming_active(),
            radio_mode: self.radio_dedicated_mode,
            stream_now_playing: self
                .playback
                .stream_now_playing
                .as_ref()
                .map(|now| std::borrow::Cow::Owned(now.label())),
            chapter: cur.and_then(|_| {
                crate::remote::publish::CoreChapter::at(
                    self.loaded_chapters(),
                    self.playback.time_pos(),
                )
            }),
            ab_loop: crate::remote::proto::AbLoopModel::from_state(self.playback.ab_loop),
            owner_mode: InstanceMode::StandaloneTui,
            eq_preset: self.audio.preset.label(),
            eq_bands: self.audio.bands,
            eq_normalize: self.audio.normalize,
            config: &self.config,
            long_form_seek_status: self
                .playback
                .long_form_seek_runtime
                .map(|synced| synced.projected),
            library: &self.library,
            signals: &self.signals,
            artwork: cur.and_then(|song| {
                self.media_art
                    .as_ref()
                    .filter(|art| art.key == song.video_id)
                    .map(|art| crate::remote::publish::CoreArtwork {
                        key: &art.key,
                        path: Some(art.path.as_path()),
                        mime: None,
                    })
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Song;

    fn two_track_app() -> App {
        let mut app = App::new(50);
        app.queue.set(
            vec![
                Song::remote("id0", "Zero", "A", "3:00"),
                Song::remote("id1", "One", "B", "3:00"),
            ],
            0,
        );
        app
    }

    fn six_track_app() -> App {
        let mut app = App::new(50);
        app.queue.set(
            (0..6)
                .map(|i| Song::remote(format!("id{i}"), format!("Track {i}"), "A", "3:00"))
                .collect(),
            0,
        );
        app
    }

    #[test]
    fn streaming_source_change_forces_refill_while_streaming_is_on() {
        let mut app = six_track_app();
        app.autoplay_streaming = true;
        app.streaming.last_extend = Some(Instant::now());

        let (resp, cmds) = app.apply_remote(RemoteCommand::SetSetting {
            change: RemoteSettingChange::StreamingSource {
                value: SearchSource::Jamendo,
            },
        });

        assert!(resp.ok);
        assert!(app.streaming.pending);
        assert!(
            cmds.iter()
                .any(|cmd| matches!(cmd, Cmd::StreamingFallback { .. }))
        );
    }

    #[test]
    fn disabling_dj_gem_forces_streaming_results_to_local_path() {
        let mut app = two_track_app();
        app.autoplay_streaming = true;
        app.ai.available = true;
        let pending = app.force_autoplay_extend();
        assert!(
            pending
                .iter()
                .any(|cmd| matches!(cmd, Cmd::StreamingFallback { .. }))
        );

        let (resp, _) = app.apply_remote(RemoteCommand::SetSetting {
            change: RemoteSettingChange::AiEnabled { value: false },
        });
        assert!(resp.ok);
        assert!(!app.ai.available);
        assert!(!app.streaming.pending);
        assert!(app.streaming.pending_pool_request_id.is_none());
        assert!(app.streaming.pending_queue_revision.is_none());

        app.streaming.pending = true;
        app.streaming.pending_pool_request_id = Some(2);
        app.streaming.pending_queue_revision = Some(app.queue.rev());
        let cmds = app.update(StreamingMsg::Results {
            request_id: 2,
            seed_video_id: "id0".to_owned(),
            candidates: vec![(
                Song::remote("cand1", "Candidate", "C", "3:00"),
                CandidateSource::YtdlpStreaming,
            )],
        });

        assert!(cmds.iter().all(|cmd| !matches!(cmd, Cmd::AiRerank { .. })));
        assert!(app.streaming.pending_rerank.is_none());
        assert!(!app.ai.thinking);
    }

    #[test]
    fn setting_command_can_toggle_radio_mode_for_tui_owner() {
        let mut app = App::new(50);

        let (resp, cmds) = app.apply_remote(RemoteCommand::SetSetting {
            change: RemoteSettingChange::RadioMode {
                state: ToggleState::On,
            },
        });
        assert!(resp.ok);
        assert!(!app.radio_dedicated_mode);
        app.admit_player_intents_with_followups_for_test(&cmds);
        assert!(app.radio_dedicated_mode);

        let (_, cmds) = app.apply_remote(RemoteCommand::SetSetting {
            change: RemoteSettingChange::RadioMode {
                state: ToggleState::Off,
            },
        });
        assert!(app.radio_dedicated_mode);
        app.admit_player_intents_with_followups_for_test(&cmds);
        assert!(!app.radio_dedicated_mode);
    }

    #[test]
    fn resume_session_commits_last_history_track_only_after_admission() {
        let mut app = App::new(50);
        app.library_mut()
            .record_play(&Song::remote("id0", "Zero", "A", "3:00"));
        let rev_before = app.queue.rev();

        let (resp, cmds) = app.apply_remote(RemoteCommand::ResumeSession);

        assert!(resp.ok);
        assert!(app.queue.is_empty());
        assert!(cmds.iter().any(|cmd| {
            matches!(
                cmd.player_command(),
                Some(crate::player::PlayerCmd::Load(url)) if url.contains("id0")
            )
        }));

        let follow_ups = app.admit_player_intents_with_followups_for_test(&cmds);
        assert_eq!(
            app.queue.current().map(|song| song.video_id.as_str()),
            Some("id0")
        );
        assert_ne!(app.queue.rev(), rev_before);
        assert_eq!(app.prefetch.loaded_video_id.as_deref(), Some("id0"));
        assert!(!follow_ups.is_empty());
    }

    #[test]
    fn resume_session_uses_already_restored_queue_before_history() {
        let mut app = App::new(50);
        app.library_mut()
            .record_play(&Song::remote("history", "Old History", "A", "3:00"));
        app.queue.set(
            vec![
                Song::remote("restored0", "Restored Zero", "B", "3:00"),
                Song::remote("restored1", "Restored One", "C", "3:00"),
            ],
            1,
        );

        let (resp, cmds) = app.apply_remote(RemoteCommand::ResumeSession);

        assert!(resp.ok);
        assert_eq!(app.queue.current().unwrap().video_id, "restored1");
        assert!(app.prefetch.loaded_video_id.is_none());
        assert!(cmds.iter().any(|cmd| {
            matches!(
                cmd.player_command(),
                Some(crate::player::PlayerCmd::Load(url))
                    if url.contains("restored1") && !url.contains("history")
            )
        }));
        app.admit_player_intents_with_followups_for_test(&cmds);
        assert_eq!(app.prefetch.loaded_video_id.as_deref(), Some("restored1"));
    }

    #[test]
    fn quit_sets_should_quit() {
        let mut app = App::new(50);
        assert!(!app.should_quit);
        let (resp, _) = app.apply_remote(RemoteCommand::Quit);
        assert!(resp.ok);
        assert!(app.should_quit);
    }

    #[test]
    fn seek_to_requires_a_track_and_seeks_absolutely() {
        let mut app = App::new(50);
        let (resp, cmds) = app.apply_remote(RemoteCommand::SeekTo { ms: 5_000 });
        assert!(!resp.ok);
        assert_eq!(resp.reason.as_deref(), Some("queue_empty"));
        assert!(cmds.is_empty());

        let mut app = two_track_app();
        app.prefetch.loaded_video_id = Some("id0".to_string());
        app.playback.seed_time_pos(Some(1.0));
        app.playback.duration = Some(180.0);
        let epoch = app.playback.position_epoch();
        let (_pre_admission_resp, cmds) = app.apply_remote(RemoteCommand::SeekTo { ms: 90_000 });
        assert!(cmds.iter().any(|cmd| matches!(
            cmd.player_command(),
            Some(PlayerCmd::SeekAbsolute {
                seconds: pos,
                precision: crate::player::SeekPrecision::InteractiveFast, .. }) if (*pos - 90.0).abs() < 1e-9
        )));
        assert_eq!(app.playback.time_pos(), Some(1.0));
        assert_eq!(app.playback.position_epoch(), epoch);
        app.admit_player_intents_for_test(&cmds);
        assert_eq!(app.playback.time_pos(), Some(90.0));
        assert_eq!(app.playback.position_epoch(), epoch + 1);
        let resp = app.resolve_remote_reply(RemoteReplyPlan::Status);
        let snapshot = resp.status.expect("post-admission status snapshot");
        assert_eq!(snapshot.duration_ms, Some(180_000));
        assert!(snapshot.elapsed_ms.is_some_and(|elapsed| elapsed >= 90_000));

        let (_pre_admission_resp, cmds) = app.apply_remote(RemoteCommand::SeekTo { ms: 999_000 });
        assert!(cmds.iter().any(|cmd| matches!(
            cmd.player_command(),
            Some(PlayerCmd::SeekAbsolute {
                seconds: pos,
                precision: crate::player::SeekPrecision::InteractiveFast, .. }) if (*pos - 180.0).abs() < 1e-9
        )));
        assert_eq!(app.playback.time_pos(), Some(90.0));
        assert_eq!(app.playback.position_epoch(), epoch + 1);
        app.admit_player_intents_for_test(&cmds);
        assert_eq!(app.playback.time_pos(), Some(180.0));
        assert_eq!(app.playback.position_epoch(), epoch + 2);
        let resp = app.resolve_remote_reply(RemoteReplyPlan::Status);
        assert_eq!(
            resp.status.and_then(|snapshot| snapshot.elapsed_ms),
            Some(180_000)
        );
    }

    #[test]
    fn status_artwork_only_matches_current_track() {
        let mut app = two_track_app();
        app.media_art = Some(crate::media::artwork::MediaArtworkReady {
            key: "id1".to_owned(),
            path: std::path::PathBuf::from("/tmp/id1.jpg"),
        });
        let (resp, _) = app.apply_remote(RemoteCommand::Status);
        assert!(resp.status.expect("status").artwork.is_none());

        app.media_art = Some(crate::media::artwork::MediaArtworkReady {
            key: "id0".to_owned(),
            path: std::path::PathBuf::from("/tmp/id0.jpg"),
        });
        let (resp, _) = app.apply_remote(RemoteCommand::Status);
        let art = resp.status.expect("status").artwork.expect("artwork");
        assert_eq!(art.key, "id0");
        assert_eq!(art.path.as_deref(), Some("/tmp/id0.jpg"));
        assert_eq!(art.mime, None);
    }

    #[test]
    fn status_reports_standalone_long_form_seek_runtime_snapshot() {
        use crate::config::LongFormSeekOptimization;
        use crate::player::long_form_seek::{CacheEffectiveState, CacheReason, CacheStatus};
        use crate::player::{LongFormSeekRuntimeStatus, SyncedLongFormSeekStatus};
        use crate::remote::proto::{LongFormSeekEffective, LongFormSeekReason};

        let mut app = two_track_app();
        let runtime_status = CacheStatus {
            requested: LongFormSeekOptimization::Auto,
            effective: CacheEffectiveState::DiskActive,
            reason: CacheReason::AutoUncachedSeek,
            file_generation: Some(2),
            policy_revision: 3,
            file_cache_bytes: 1024,
            peak_file_cache_bytes: 2048,
        };
        let projected_status = CacheStatus {
            effective: CacheEffectiveState::Probing,
            reason: CacheReason::AwaitingMediaFacts,
            file_generation: Some(3),
            file_cache_bytes: 0,
            peak_file_cache_bytes: 0,
            ..runtime_status
        };
        app.playback.long_form_seek_runtime = Some(SyncedLongFormSeekStatus {
            projected: projected_status,
            runtime: LongFormSeekRuntimeStatus {
                status: runtime_status,
                last_failure: Some(CacheReason::ProbeFailed),
                last_cleanup_ms: Some(120),
            },
        });

        let (resp, _) = app.apply_remote(RemoteCommand::Status);
        let runtime = resp
            .status
            .expect("status")
            .settings
            .long_form_seek
            .expect("standalone TUI status should expose long_form_seek");
        assert_eq!(runtime.effective, LongFormSeekEffective::DiskActive);
        assert_eq!(runtime.reason, LongFormSeekReason::AutoUncachedSeek);
        assert_eq!(runtime.last_failure, Some(LongFormSeekReason::ProbeFailed));
        assert_eq!(runtime.last_cleanup_ms, Some(120));
        // `core_view()` exposes generation-projected status, matching DaemonEngine.
        assert_eq!(
            app.core_view().long_form_seek_status.map(|s| s.effective),
            Some(CacheEffectiveState::Probing)
        );
    }
}
