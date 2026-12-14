use std::time::Instant;

use super::*;

impl App {
    pub fn update(&mut self, msg: impl Into<Msg>) -> Vec<Cmd> {
        let msg = msg.into();
        if matches!(&msg, Msg::AnimTick) {
            self.update_animation_tick();
            return Vec::new();
        }
        // Apply render-bridged UI tier before dispatch so zoom-triggered Mini mode cannot route
        // keys to hidden inputs.
        self.sync_ui_tier();
        let beginner_before = self.onboarding_observation();
        let admitted_seek = matches!(
            &msg,
            Msg::Player(PlayerMsg::IntentAdmitted(commit)) if commit.is_seek()
        );
        let mut status_before = std::mem::take(&mut self.status_text_prev);
        status_before.clear();
        status_before.push_str(&self.status.text);
        let kind_before = self.status.kind;
        let quitting_before = self.should_quit;
        let paused_before = self.playback.paused;
        let animations_were_on = self.animations().master;
        // Default status to Error each turn so plain error writes never inherit a prior Info style.
        self.status.kind = StatusKind::Error;
        let mut cmds = self.dispatch(msg);
        if !quitting_before && self.should_quit {
            cmds.extend(self.snapshot_listening_progress());
        }
        if self.radio_mode.atlas.follow_uuid.is_some() {
            self.atlas_follow_playing_now();
        }
        cmds.extend(self.start_pending_sync_ui_refresh());
        self.reconcile_pending_streaming_recommendation();
        if self.local_dedicated_mode
            && self.mode == Mode::Search
            && self.active_search_surface() == ActiveSearchSurface::Local
            && !self.local_find_corpus_is_current()
        {
            cmds.extend(self.ensure_local_find_corpus());
        }
        cmds.extend(self.observe_beginner_tutorial(beginner_before));
        if self.status.text.is_empty()
            && let Some(warning) = self.recorder.health_warning.as_ref()
        {
            self.status.kind = StatusKind::Error;
            self.status.text.clone_from(warning);
        }
        let status_changed = self.status.text != status_before;
        if status_changed {
            let persistent_recorder_health =
                self.recorder.health_warning.as_deref() == Some(self.status.text.as_str());
            self.status.set_at = if self.status.text.is_empty() || persistent_recorder_health {
                None
            } else {
                Some(Instant::now())
            };
        } else {
            self.status.kind = kind_before;
        }
        // Rebase interpolation clock on pause/resume so paused time does not count as elapsed.
        if self.playback.paused != paused_before {
            self.playback.clock.rebase(Instant::now());
        }
        // Reconcile tier and lyrics before detect_fx so rendered row and lyric flash stay aligned.
        self.sync_ui_tier();
        if self.reconcile_lyrics_surface_at(Instant::now()) {
            self.dirty = true;
        }
        self.detect_fx(status_changed, admitted_seek);
        if animations_were_on && !self.animations().master {
            self.fx.cancel();
        }
        self.cancel_stale_seekbar_scrub();
        self.reconcile_why_gem();
        self.refresh_listening_dialog();
        self.sync_art_overlay_state();
        self.sync_art_geometry();
        self.status_text_prev = status_before;
        cmds
    }

    fn update_animation_tick(&mut self) {
        self.sync_ui_tier();
        self.advance_animation();
        self.atlas_tick();
        if self.reconcile_lyrics_surface_at(Instant::now()) {
            self.dirty = true;
        }
        self.detect_lyrics_fx();
    }

    fn handle_remote(
        &mut self,
        cmd: crate::remote::proto::RemoteCommand,
        reply: crate::remote::server::RemoteReply,
    ) -> Vec<Cmd> {
        if let crate::remote::proto::RemoteCommand::ExportPersonalData { directory, schema } = cmd {
            return self.start_personal_export(
                PathBuf::from(directory),
                schema.unwrap_or(crate::remote::proto::DEFAULT_EXPORT_SCHEMA),
                Some(reply),
            );
        }
        match cmd {
            crate::remote::proto::RemoteCommand::SyncNow => {
                return self.start_personal_sync(PersonalSyncAction::SyncNow, reply);
            }
            crate::remote::proto::RemoteCommand::SyncRevokeDevice { device_id } => {
                let device_id = match crate::personal_state::DeviceId::new(device_id) {
                    Ok(device_id) => device_id,
                    Err(_) => {
                        let _ =
                            reply.send(crate::remote::proto::RemoteResponse::err("bad_device_id"));
                        return Vec::new();
                    }
                };
                return self.start_personal_sync(PersonalSyncAction::Revoke(device_id), reply);
            }
            _ => {}
        }
        let deferred = Self::remote_reply_plan(&cmd);
        let skip_immediate_status = matches!(deferred, Some(RemoteReplyPlan::Status));
        let (resp, mut cmds) = self.apply_remote_inner(cmd, !skip_immediate_status);
        // Only defer replies on ok responses so validation errors are not replaced by status snapshots.
        let response = if resp.ok {
            deferred.unwrap_or(RemoteReplyPlan::Fixed(Box::new(resp)))
        } else {
            RemoteReplyPlan::Fixed(Box::new(resp))
        };
        if let Err((reply, response)) = Self::attach_remote_reply(&mut cmds, reply, response) {
            let _ = reply.send(self.resolve_remote_reply(response));
        }
        cmds
    }

    fn handle_api_mode_resolved(&mut self, mode: ApiMode, had_cookie: bool) -> Vec<Cmd> {
        self.authenticated = mode == ApiMode::Authenticated;
        if mode == ApiMode::Anonymous && had_cookie {
            self.status.text = crate::t!(
                "Cookie rejected — anonymous mode (search & play only)",
                "쿠키가 거부됨 — 익명 모드 (검색·재생만 가능)",
                "Cookieが拒否されました — 匿名モード (検索·再生のみ)"
            )
            .to_owned();
        }
        self.dirty = true;
        let results = self.search.results.clone();
        self.request_romanization_for_songs(&results)
    }

    fn handle_status_tick(&mut self) -> Vec<Cmd> {
        // Expire transient status back to any persistent recorder health warning rather than clearing it.
        if matches!(self.status.set_at, Some(t) if t.elapsed() >= STATUS_TTL) {
            if let Some(warning) = self.recorder.health_warning.as_ref() {
                if self.status.text != *warning {
                    self.status.kind = StatusKind::Error;
                    self.status.text.clone_from(warning);
                    self.dirty = true;
                } else {
                    self.status.set_at = None;
                }
            } else {
                self.status.text.clear();
                self.dirty = true;
            }
        }
        if self.expire_lyrics_delay_osd(Instant::now()) {
            self.dirty = true;
        }
        self.poll_sync_ui_if_due()
    }

    fn handle_player(&mut self, pm: PlayerMsg) -> Vec<Cmd> {
        match pm {
            PlayerMsg::SeekLanded {
                prior_epoch,
                seconds,
            } => {
                if self
                    .playback
                    .clock
                    .confirm_seek(prior_epoch, seconds, Instant::now())
                {
                    self.dirty = true;
                    self.playback
                        .request_quality
                        .record_paused_restore_confirmed(seconds, self.playback.paused);
                }
            }
            PlayerMsg::TimePos(t) => {
                let t = crate::playback_policy::norm_position(t);
                self.playback
                    .clock
                    .observe_progress(t, Instant::now(), self.playback.ab_loop);
                self.playback
                    .request_quality
                    .record_progress(t, self.playback.paused);
                if t > 0.0 {
                    self.consecutive_play_errors = 0;
                    if !self.heal.load_retry_attempted.is_empty()
                        && let Some(song) = self.queue.current()
                    {
                        self.heal.load_retry_attempted.remove(&song.video_id);
                    }
                }
                let sec = t as i64;
                if sec != self.anim.last_shown_sec {
                    self.anim.last_shown_sec = sec;
                    if matches!(self.mode, Mode::Player) {
                        self.dirty = true;
                    }
                    tracing::debug!(time_pos = t, "progress");
                }
                let mut commands = self.observe_listening_position(t);
                commands.extend(self.observe_sponsorblock_position(t));
                commands.extend(self.begin_crossfade_if_due());
                return commands;
            }
            PlayerMsg::Duration(d) => {
                self.playback.duration = d.map(crate::playback_policy::norm_duration);
                self.dirty = true;
                return self.observe_listening_duration(self.playback.duration);
            }
            PlayerMsg::CacheTime(t) => {
                let t = t.map(crate::playback_policy::norm_position);
                let had = self.playback.cache_time.is_some();
                self.playback.cache_time = t;
                self.playback.cache_time_at = t.map(|_| Instant::now());
                let sec = t.map_or(-1, |v| v as i64);
                if sec != self.anim.last_shown_cache_sec || had != t.is_some() {
                    self.anim.last_shown_cache_sec = sec;
                    if matches!(self.mode, Mode::Player) {
                        self.dirty = true;
                    }
                }
            }
            PlayerMsg::AudioCodec(codec) => {
                self.playback.audio_codec = codec;
            }
            PlayerMsg::FileFormat(format) => {
                self.playback.file_format = format;
            }
            PlayerMsg::Chapters(chapters) => {
                self.playback.chapters = chapters;
                self.playback.chapters_track = self.prefetch.loaded_video_id.clone();
                self.dirty = true;
            }
            PlayerMsg::FileLoaded => {
                self.playback
                    .request_quality
                    .record_file_loaded(self.playback.paused);
            }
            PlayerMsg::SponsorBlock(event) => return self.handle_sponsorblock_event(event),
            PlayerMsg::AudioDeviceList(devices) => {
                return self.on_audio_device_list(devices);
            }
            PlayerMsg::AudioDeviceRefreshFailed(error) => {
                return self.on_audio_device_refresh_failed(error);
            }
            PlayerMsg::AudioDeviceChanged(device) => {
                return self.on_audio_device_changed(device);
            }
            PlayerMsg::CurrentAudioOutput(output) => {
                return self.on_current_audio_output(output);
            }
            PlayerMsg::AudioDeviceSelectionResult {
                correlation_id,
                device,
                result,
            } => {
                return self.finish_audio_device_selection(correlation_id, device, result);
            }
            PlayerMsg::Paused(p) => {
                self.playback.paused = p;
                self.playback.request_quality.set_start_paused(p);
                self.dirty = true;
                return self.observe_listening_paused(p);
            }
            PlayerMsg::Seekable(seekable) => {
                return self.observe_listening_seekable(seekable);
            }
            PlayerMsg::Buffering(buffering) => {
                self.observe_listening_buffering(buffering);
            }
            PlayerMsg::Volume(v) => {
                if let Some(volume) = crate::playback_policy::norm_volume_event(v) {
                    self.playback.volume = volume;
                    self.dirty = true;
                    tracing::info!(volume = self.playback.volume, "volume");
                }
            }
            PlayerMsg::Metadata(metadata) => {
                let parsed = self.queue.current().cloned().and_then(|song| {
                    if !song.is_radio_station() {
                        return None;
                    }
                    let station_label = self.display_song_label(&song);
                    stream_metadata::parse_stream_now_playing(
                        &metadata,
                        &[song.title.as_str(), station_label.as_str()],
                    )
                });
                if self.playback.stream_now_playing != parsed {
                    self.playback.stream_now_playing = parsed.clone();
                    self.dirty = true;
                    // Rotate recorder segments before refreshing the stream-title overlay.
                    let mut cmds = self.recorder_on_title(parsed.as_ref());
                    cmds.extend(self.on_stream_title_changed());
                    return cmds;
                }
            }
            PlayerMsg::Eof => {
                tracing::info!("track ended (eof)");
                self.playback
                    .request_quality
                    .record_normal_eof(self.queue.peek_next().is_some());
                let mut commands = self.complete_listening_track();
                commands.extend(self.advance_with_outgoing(true, true));
                return commands;
            }
            PlayerMsg::VideoOverlay { generation, event } => {
                return self.on_video_overlay_event(generation, event);
            }
            PlayerMsg::Error(e) => return self.on_player_error(e),
            PlayerMsg::TransportClosed(reason) => {
                self.audio_output_transport_closed(&reason);
                return self.recover_player_transport(reason);
            }
            PlayerMsg::CacheEmergency {
                position_secs,
                paused,
                reason,
            } => {
                return self.recover_cache_emergency(position_secs, paused, reason);
            }
            PlayerMsg::CacheReplacementEmergency { reason } => {
                return self.recover_cache_replacement_emergency(reason);
            }
            PlayerMsg::OverlapUnavailable(blocker) => {
                self.audio.overlap_support = crate::crossfade::OverlapSupport::Unavailable(blocker);
                self.dirty = true;
            }
            PlayerMsg::IntentAdmitted(commit) => {
                return self.commit_player_intent(commit);
            }
        }
        Vec::new()
    }

    fn handle_ytdlp_heal_result(&mut self, video_id: String, updated: bool) -> Vec<Cmd> {
        if self.heal.pending_video_id.as_deref() != Some(video_id.as_str()) {
            return Vec::new();
        }
        let still_current = self.queue.current().is_some_and(|s| s.video_id == video_id);
        if updated && still_current {
            let watch_url = self.queue.current().and_then(Song::prefetch_target);
            if let Some(watch_url) = watch_url {
                return vec![Cmd::ResolveForSelfHeal {
                    video_id,
                    watch_url,
                }];
            }
        }
        self.heal.pending_video_id = None;
        if !still_current {
            return Vec::new();
        }
        self.consecutive_play_errors = self.consecutive_play_errors.saturating_add(1);
        let mut cmds = if self.queue.peek_next().is_some() {
            self.advance_after_error()
        } else {
            self.playback.request_quality.record_explicit_failure();
            Vec::new()
        };
        self.status.kind = StatusKind::Error;
        self.status.text = t!(
            "⚠ Couldn't resolve the stream (yt-dlp may be outdated) — skipped",
            "⚠ 스트림 해석 실패 (yt-dlp가 오래됐을 수 있음) — 건너뜀",
            "⚠ ストリーム解決に失敗 (yt-dlpが古い可能性) — スキップ"
        )
        .to_owned();
        Self::attach_track_commit_status(&mut cmds, StatusKind::Error, self.status.text.clone());
        self.dirty = true;
        cmds
    }

    fn handle_resolve_failed(&mut self, video_id: String) -> Vec<Cmd> {
        if self.heal.pending_video_id.as_deref() != Some(video_id.as_str()) {
            return Vec::new();
        }
        self.heal.pending_video_id = None;
        let load_retry = std::mem::take(&mut self.heal.pending_is_load_retry);
        if self.queue.current().is_none_or(|s| s.video_id != video_id) {
            return Vec::new();
        }
        self.consecutive_play_errors = self.consecutive_play_errors.saturating_add(1);
        self.status.kind = StatusKind::Error;
        self.dirty = true;
        if self.consecutive_play_errors > MAX_CONSECUTIVE_PLAY_ERRORS {
            self.playback.request_quality.record_explicit_failure();
            self.status.text = playback_error::breaker_status_for_failure(if load_retry {
                crate::tools::PlaybackFailureClass::Unknown
            } else {
                crate::tools::PlaybackFailureClass::Extraction
            });
            return Vec::new();
        }
        let mut cmds = if self.queue.peek_next().is_some() {
            self.advance_after_error()
        } else {
            self.playback.request_quality.record_explicit_failure();
            Vec::new()
        };
        self.status.text = if std::mem::take(&mut self.heal.cookies_rejected_unshown) {
            Self::cookies_rejected_status()
        } else if load_retry {
            t!(
                "⚠ Couldn't load the stream — skipped",
                "⚠ 스트림을 불러오지 못함 — 건너뜀",
                "⚠ ストリームを読み込めませんでした — スキップ"
            )
        } else {
            t!(
                "⚠ Couldn't resolve the stream (yt-dlp may be outdated) — skipped",
                "⚠ 스트림 해석 실패 (yt-dlp가 오래됐을 수 있음) — 건너뜀",
                "⚠ ストリーム解決に失敗 (yt-dlpが古い可能性) — スキップ"
            )
        }
        .to_owned();
        Self::attach_track_commit_status(&mut cmds, StatusKind::Error, self.status.text.clone());
        cmds
    }

    fn cookies_rejected_status() -> &'static str {
        t!(
            "⚠ YouTube cookies have expired — export fresh cookies from your browser",
            "⚠ YouTube 쿠키가 만료됨 — 브라우저에서 쿠키를 다시 내보내세요",
            "⚠ YouTubeのCookieが期限切れ — ブラウザから再エクスポートしてください"
        )
    }

    fn handle_search_results(
        &mut self,
        request_id: u64,
        query: String,
        songs: Vec<Song>,
        timed_out: bool,
    ) -> Vec<Cmd> {
        if request_id != self.search.request_id {
            return Vec::new();
        }
        self.search.searching = false;
        self.search.failed = false;
        self.search_filter.close();
        if songs.is_empty() {
            self.status.text = match crate::i18n::current() {
                crate::i18n::Language::Korean => format!("\"{query}\" 검색 결과 없음"),
                crate::i18n::Language::Japanese => format!("「{query}」の検索結果なし"),
                _ => format!("No results for \"{query}\""),
            };
            self.search.results.clear();
            self.search.selected = 0;
            self.collapse_search_selection();
        } else {
            self.status.text = if timed_out {
                t!(
                    "Some sources timed out",
                    "일부 소스 시간 초과",
                    "一部ソースがタイムアウト"
                )
                .to_string()
            } else {
                String::new()
            };
            self.search.results = songs;
            self.search.selected = 0;
            self.collapse_search_selection();
            self.bridges.search_scroll.reset();
            self.search.focus = SearchFocus::Results;
        }
        let mut cmds = Vec::new();
        if self.prefetch.enabled()
            && let Some(first) = self.search.results.first()
            && let Some(watch_url) = first.prefetch_target()
            && !self.prefetch.resolved.contains_fresh(&first.video_id)
        {
            cmds.push(Cmd::Resolve {
                video_id: first.video_id.clone(),
                watch_url,
            });
        }
        self.dirty = true;
        cmds
    }

    fn handle_search_error(&mut self, request_id: u64, error: String) -> Vec<Cmd> {
        if request_id != self.search.request_id {
            return Vec::new();
        }
        self.search.searching = false;
        self.search.failed = true;
        self.status.text = format!("{}: {error}", t!("Search error", "검색 오류", "検索エラー"));
        self.dirty = true;
        Vec::new()
    }

    fn handle_downloads_scanned(&mut self, scan: crate::library::DownloadScan) -> Vec<Cmd> {
        self.library_ui.downloaded_rev = self.library_ui.downloaded_rev.wrapping_add(1);
        let truncated = scan.truncated;
        let limit = scan.limit;
        let downloaded = self.enrich_downloads(scan.songs);
        let romanize_cmds = self.request_romanization_for_songs(&downloaded);
        self.library_ui.downloaded = downloaded;
        let len = self.library_len();
        if self.library_ui.selected >= len {
            self.library_ui.selected = len.saturating_sub(1);
        }
        if truncated {
            self.status.text = format!(
                "{} {limit} {}",
                t!("Showing first", "처음", "最初の"),
                t!(
                    "download files; more are hidden",
                    "개 다운로드 파일만 표시됨; 일부는 숨김",
                    "件のダウンロードファイルのみ表示; 残りは非表示"
                )
            );
        }
        self.dirty = true;
        romanize_cmds
    }

    fn handle_lyrics_result(
        &mut self,
        video_id: String,
        lines: std::sync::Arc<[LyricLine]>,
    ) -> Vec<Cmd> {
        if self.queue.current().is_some_and(|s| s.video_id == video_id) {
            self.lyrics.loading = false;
            self.lyrics.initial_osd_pending = !lines.is_empty();
            if lines.is_empty() {
                self.lyrics.delay_osd_until = None;
            }
            self.lyrics.track = Some(TrackLyrics {
                video_id: video_id.into(),
                lines,
            });
            self.dirty = true;
        }
        Vec::new()
    }

    fn handle_artwork_result(
        &mut self,
        video_id: String,
        quality: Option<crate::config::AlbumArtQuality>,
        image: Option<DynamicImage>,
    ) -> Vec<Cmd> {
        let current = self.queue.current().is_some_and(|s| s.video_id == video_id);
        let current_quality = quality.is_none_or(|q| q == self.config.album_art_quality);
        if current && current_quality {
            self.art.loading = false;
            self.set_artwork(video_id, image);
            self.dirty = true;
        }
        Vec::new()
    }

    fn handle_download(&mut self, message: DownloadMsg) -> Vec<Cmd> {
        match message {
            DownloadMsg::Progress { video_id, percent } => {
                self.apply_download_progress(video_id, percent);
            }
            DownloadMsg::ImportProgress { context, percent } => {
                self.apply_download_progress(context.tracking_key(), percent);
            }
            DownloadMsg::Done { video_id, path } => {
                return self.apply_download_done(video_id, path);
            }
            DownloadMsg::ImportDone { context, path } => {
                return self.apply_download_done(context.tracking_key(), path);
            }
            DownloadMsg::Error { video_id, error } => {
                return self.apply_download_error(video_id, error);
            }
            DownloadMsg::ImportError { context, error } => {
                return self.apply_download_error(context.tracking_key(), error);
            }
            DownloadMsg::Rejected {
                tracking_key,
                error,
            } => return self.apply_download_error(tracking_key, error),
            DownloadMsg::DirError { error } => {
                self.status.kind = StatusKind::Error;
                self.status.text = format!(
                    "{}: {error}",
                    t!(
                        "Download directory update failed",
                        "다운로드 폴더 변경 실패",
                        "ダウンロードフォルダーの変更に失敗"
                    )
                );
                self.dirty = true;
            }
        }
        Vec::new()
    }

    fn handle_persist_failed(
        &mut self,
        store: crate::persist::StoreKind,
        error: String,
    ) -> Vec<Cmd> {
        self.status.kind = StatusKind::Error;
        self.status.text = match crate::i18n::current() {
            crate::i18n::Language::Korean => {
                format!("저장 실패 ({}): {error}", store.label())
            }
            crate::i18n::Language::Japanese => {
                format!("保存に失敗 ({}): {error}", store.label())
            }
            _ => format!("Save failed ({}): {error}", store.label()),
        };
        self.dirty = true;
        Vec::new()
    }

    fn handle_streaming(&mut self, sm: StreamingMsg) -> Vec<Cmd> {
        match sm {
            StreamingMsg::CookiesRejected => {
                self.heal.cookies_rejected_unshown = true;
                self.status.kind = StatusKind::Error;
                self.status.text = Self::cookies_rejected_status().to_owned();
                self.dirty = true;
            }
            StreamingMsg::Resolved {
                video_id,
                stream_url,
                self_heal,
            } => {
                let healing =
                    self_heal && self.heal.pending_video_id.as_deref() == Some(video_id.as_str());
                if !healing && !self.prefetch.enabled() {
                    tracing::debug!(
                        video_id = %video_id,
                        "dropping resolved stream while prefetch is paused"
                    );
                    return Vec::new();
                }
                self.prefetch.resolved.insert(video_id.clone(), stream_url);
                if healing {
                    if self.queue.current().is_some_and(|s| s.video_id == video_id) {
                        let mut cmds = self.reload_healed_track(video_id);
                        // Pin the cookie-expiry notice onto the reload commit because admission
                        // clears status text; keep the flag set until admitted.
                        if self.heal.cookies_rejected_unshown {
                            Self::attach_track_commit_status(
                                &mut cmds,
                                StatusKind::Error,
                                Self::cookies_rejected_status().to_owned(),
                            );
                        }
                        return cmds;
                    }
                    self.heal.pending_video_id = None;
                }
            }
            StreamingMsg::Results {
                request_id,
                seed_video_id,
                candidates,
            } => {
                if !self.streaming.pending
                    || self.streaming.pending_pool_request_id != Some(request_id)
                    || self.streaming.pending_rerank.is_some()
                    || self.streaming.pending_why_gem.is_some()
                {
                    return Vec::new();
                }
                self.streaming.pending = false;
                self.streaming.pending_pool_request_id = None;
                if self.streaming_active() && self.streaming_seed_is_current(&seed_video_id) {
                    if self.ai.available && self.config.streaming.ai.enabled {
                        return self.start_ai_rerank(request_id, &seed_video_id, candidates);
                    }
                    let picks = self.plan_local_streaming(&seed_video_id, candidates);
                    return self.extend_sanitized_streaming(request_id, &seed_video_id, picks, &[]);
                } else {
                    self.cancel_pending_streaming_recommendation();
                    self.dirty = true;
                }
            }
            StreamingMsg::Preflighted {
                request_id,
                seed_video_id,
                songs,
            } => {
                let matches_pending =
                    self.streaming
                        .pending_why_gem
                        .as_ref()
                        .is_some_and(|pending| {
                            pending.request_id == request_id
                                && pending.seed_video_id == seed_video_id
                        });
                if !matches_pending {
                    return Vec::new();
                }
                let why_gem = self
                    .streaming
                    .pending_why_gem
                    .take()
                    .expect("matching preflight provenance");
                self.streaming.pending = false;
                if self.streaming_active() && self.streaming_seed_is_current(&seed_video_id) {
                    let origin = super::why_gem::streaming_origin_model(why_gem.mode);
                    let models =
                        super::why_gem::models_for_songs(&songs, &why_gem.detailed, &origin);
                    return self.extend_queue_with_preflight_why_gem(songs, models);
                }
                self.cancel_pending_streaming_recommendation();
                self.dirty = true;
            }
            StreamingMsg::PreflightError {
                request_id,
                seed_video_id,
                error,
            } => {
                let matches_pending =
                    self.streaming
                        .pending_why_gem
                        .as_ref()
                        .is_some_and(|pending| {
                            pending.request_id == request_id
                                && pending.seed_video_id == seed_video_id
                        });
                if !matches_pending {
                    return Vec::new();
                }
                let seed_is_current = self.streaming_seed_is_current(&seed_video_id);
                self.cancel_pending_streaming_recommendation();
                if self.streaming_active() && seed_is_current {
                    return self.note_streaming_failure(format!(
                        "{}: {error}",
                        t!("Autoplay failed", "자동재생 실패", "自動再生に失敗")
                    ));
                }
                self.dirty = true;
            }
            StreamingMsg::AiPicks {
                request_id,
                seed_video_id,
                picks,
                conf,
            } => return self.on_streaming_ai_picks(request_id, seed_video_id, picks, conf),
            StreamingMsg::Error {
                request_id,
                seed_video_id,
                error,
            } => {
                if !self.streaming.pending
                    || self.streaming.pending_pool_request_id != Some(request_id)
                    || self.streaming.pending_rerank.is_some()
                    || self.streaming.pending_why_gem.is_some()
                {
                    return Vec::new();
                }
                let seed_is_current = self.streaming_seed_is_current(&seed_video_id);
                self.cancel_pending_streaming_recommendation();
                if self.streaming_active() && seed_is_current {
                    return self.note_streaming_failure(format!(
                        "{}: {error}",
                        t!("Autoplay failed", "자동재생 실패", "自動再生に失敗")
                    ));
                } else {
                    self.dirty = true;
                }
            }
        }
        Vec::new()
    }

    fn handle_ai(&mut self, am: AiMsg) -> Vec<Cmd> {
        match am {
            AiMsg::Thinking(on) => {
                // Ignore a canceled rerank's trailing Thinking(false) if a newer rerank owns the slot.
                if !on && self.streaming.pending_rerank.is_some() {
                    return Vec::new();
                }
                self.ai.thinking = on;
                self.bridges.ai_transcript_scroll.scroll_to_end();
                self.dirty = true;
            }
            AiMsg::Chat(text) => {
                if !text.trim().is_empty() {
                    self.push_ai_message(AiRole::Ai, text);
                    self.dirty = true;
                }
            }
            AiMsg::Error(text) => {
                self.ai.thinking = false;
                self.push_ai_message(AiRole::Error, text);
                self.dirty = true;
            }
            AiMsg::PlayTracks(songs) => {
                if !songs.is_empty() {
                    let origin = super::why_gem::dj_gem_origin_model();
                    let why_gem = super::why_gem::models_for_songs(&songs, &[], &origin);
                    return self.replace_queue_and_load(
                        songs,
                        0,
                        None,
                        QueueReplacementOptions {
                            romanize_all: true,
                            why_gem: Some(why_gem),
                            ..QueueReplacementOptions::default()
                        },
                    );
                }
            }
            AiMsg::Enqueue(songs) => {
                return self.extend_queue_from_dj_gem(songs);
            }
            AiMsg::Suggestions(songs) => {
                let cmds = self.request_romanization_for_songs(&songs);
                self.ai.suggestions = songs;
                self.ai.suggestions_selected = 0;
                self.bridges.ai_scroll.reset();
                self.dirty = true;
                return cmds;
            }
            AiMsg::SetAutoplay(on) => {
                if self.local_dedicated_mode {
                    self.status.text = t!(
                        "Autoplay stays off in Local Deck",
                        "로컬 덱에서는 자동재생이 꺼져 있어요",
                        "ローカルデッキでは自動再生はオフのままです"
                    )
                    .to_owned();
                    self.dirty = true;
                    return Vec::new();
                }
                // Revalidate on the owner lane because repeat may have changed while the AI tool ran.
                let Some(transition) =
                    self.apply_playback_mode(PlaybackModeAction::SetStreaming(on))
                else {
                    return Vec::new();
                };
                let on = transition.state.autoplay_streaming;
                self.dirty = true;
                let mut cmds = vec![self.save_playback_modes_cmd()];
                if on {
                    cmds.extend(self.maybe_autoplay_extend());
                }
                return cmds;
            }
            AiMsg::SetStationProfile {
                query,
                explore,
                avoid_artists,
            } => {
                let profile = crate::station::StationProfile::from_intent(
                    &query,
                    explore.as_deref(),
                    &avoid_artists,
                );
                if self.config.streaming.mode != profile.explore.to_mode() {
                    self.cancel_pending_streaming_recommendation();
                }
                self.config.streaming.mode = profile.explore.to_mode();
                self.station.active = Some(profile);
                self.dirty = true;
                return vec![
                    Cmd::Persist(PersistCmd::StationProfile),
                    Cmd::Persist(PersistCmd::Config(Box::new(self.config.clone()))),
                ];
            }
            AiMsg::CreatePlaylist(name) => {
                if self.playlists_mut().create(&name).is_some() {
                    self.dirty = true;
                    return vec![Cmd::Persist(PersistCmd::Playlists)];
                }
            }
            AiMsg::AddToPlaylist { playlist, songs } => {
                let mut any = false;
                for song in songs {
                    if matches!(
                        self.playlists_mut().add(&playlist, song),
                        crate::playlists::AddResult::Added
                    ) {
                        any = true;
                    }
                }
                if any {
                    self.dirty = true;
                    return vec![Cmd::Persist(PersistCmd::Playlists)];
                }
            }
            AiMsg::PlayPlaylist(key) => {
                if let Some(songs) = self.playlists.find(&key).map(|p| p.songs.clone())
                    && !songs.is_empty()
                {
                    return self.replace_queue_and_load(
                        songs,
                        0,
                        None,
                        QueueReplacementOptions {
                            romanize_all: true,
                            ..QueueReplacementOptions::default()
                        },
                    );
                }
            }
            AiMsg::StationPatch {
                down_artists,
                boost_artists,
            } => {
                self.streaming.feedback_in_flight = false;
                if let Some(profile) = self.station.active.as_mut()
                    && profile.apply_feedback(&down_artists, &boost_artists)
                {
                    self.dirty = true;
                    return vec![Cmd::Persist(PersistCmd::StationProfile)];
                }
            }
            AiMsg::RomanizedTitles {
                request_id,
                keys,
                entries,
            } => {
                return self.apply_romanized_titles(request_id, keys, entries);
            }
        }
        Vec::new()
    }

    fn handle_update_checked(&mut self, status: crate::update::UpdateStatus) -> Vec<Cmd> {
        let mut cmds = Vec::new();
        if status.available && status.first_seen {
            self.status.kind = StatusKind::Info;
            self.status.text = match crate::i18n::current() {
                crate::i18n::Language::Korean => {
                    format!("새 버전 v{} 사용 가능 — About(F1)", status.latest_display())
                }
                crate::i18n::Language::Japanese => {
                    format!(
                        "新バージョン v{} が利用可能 — About(F1)",
                        status.latest_display()
                    )
                }
                _ => format!(
                    "Update available: v{} — see About (F1)",
                    status.latest_display()
                ),
            };
            self.dirty = true;
            let instructions = crate::update::update_instructions(status.method);
            let action = instructions.command.unwrap_or(instructions.note);
            cmds.push(Cmd::DesktopNotify {
                title: format!("YuTuTui! v{} available", status.latest_display()),
                body: format!(
                    "Latest: v{} (current: v{}). {action}",
                    status.latest_display(),
                    status.current
                ),
            });
            cmds.push(Cmd::UpdateSeen {
                tag: status.latest.clone(),
            });
        }
        self.overlays.update_status = Some(status);
        cmds
    }

    fn handle_tools(&mut self, event: crate::tools::ToolsEvent) -> Vec<Cmd> {
        match event {
            crate::tools::ToolsEvent::Progress { channel, percent } => {
                self.status.kind = StatusKind::Info;
                let label = channel.label();
                let head = t!(
                    "Downloading yt-dlp",
                    "yt-dlp 다운로드 중",
                    "yt-dlpをダウンロード中"
                );
                self.status.text = match percent {
                    Some(p) => format!("{head} ({label})… {p}%"),
                    None => format!("{head} ({label})…"),
                };
                self.dirty = true;
            }
            crate::tools::ToolsEvent::Installed { version } => {
                self.status.kind = StatusKind::Info;
                self.status.text = match crate::i18n::current() {
                    crate::i18n::Language::Korean => format!("yt-dlp {version} 준비 완료"),
                    crate::i18n::Language::Japanese => format!("yt-dlp {version} 準備完了"),
                    _ => format!("yt-dlp {version} ready"),
                };
                self.dirty = true;
            }
            crate::tools::ToolsEvent::Failed { error } => {
                if crate::tools::ytdlp_selection().is_none() {
                    tracing::warn!(%error, "yt-dlp setup requires attention");
                    self.show_tool_setup(ToolSetupContext::Startup, vec!["yt-dlp"]);
                }
            }
        }
        Vec::new()
    }

    fn dispatch(&mut self, msg: Msg) -> Vec<Cmd> {
        if self.tool_setup.is_some()
            && matches!(
                &msg,
                Msg::MouseDoubleClick { .. }
                    | Msg::MouseRightClick { .. }
                    | Msg::MouseRightDoubleClick { .. }
                    | Msg::MouseDrag { .. }
                    | Msg::MouseMove { .. }
                    | Msg::MouseLeftUp
                    | Msg::MouseScroll { .. }
            )
        {
            return Vec::new();
        }
        if self.personal_state.sync_ui.modal_open() {
            match &msg {
                Msg::MouseDoubleClick { .. }
                | Msg::MouseRightClick { .. }
                | Msg::MouseRightDoubleClick { .. }
                | Msg::MouseDrag { .. }
                | Msg::MouseMove { .. }
                | Msg::MouseScroll { .. } => return Vec::new(),
                _ => {}
            }
        }
        if self.server.settings.modal_open() {
            match &msg {
                Msg::MouseDoubleClick { .. }
                | Msg::MouseRightClick { .. }
                | Msg::MouseRightDoubleClick { .. }
                | Msg::MouseDrag { .. }
                | Msg::MouseMove { .. }
                | Msg::MouseScroll { .. } => return Vec::new(),
                _ => {}
            }
        }
        // Swallow the swatch double-click before modal routing so the second press does not hit the new popup.
        if let Msg::MouseDoubleClick { col, row } = &msg
            && self.interaction.color_picker_click.take() == Some((*col, *row))
        {
            self.dirty = true;
            return Vec::new();
        }
        if self.settings_color_picker_is_open() {
            match &msg {
                Msg::MouseClick { col, row, .. } | Msg::MouseDoubleClick { col, row } => {
                    return self.settings_color_picker_mouse_click(*col, *row);
                }
                Msg::MouseScroll { up, .. } => {
                    self.settings_color_picker_scroll(*up, MOUSE_SCROLL_LINES);
                    return Vec::new();
                }
                Msg::MouseRightClick { .. }
                | Msg::MouseRightDoubleClick { .. }
                | Msg::MouseDrag { .. }
                | Msg::MouseMove { .. }
                | Msg::MouseLeftUp => return Vec::new(),
                _ => {}
            }
        }
        match msg {
            Msg::Noop => return Vec::new(),
            Msg::Key(k) => return self.on_key(k),
            Msg::MouseClick { col, row, multi } => return self.on_mouse_click(col, row, multi),
            Msg::MouseDoubleClick { col, row } => return self.on_mouse_double_click(col, row),
            Msg::MouseRightClick { col, row } => return self.on_mouse_right_click(col, row),
            Msg::MouseRightDoubleClick { col, row } => {
                return self.on_mouse_right_double_click(col, row);
            }
            Msg::MouseDrag { col, row } => return self.on_mouse_drag(col, row),
            Msg::MouseMove { col, row } => return self.on_mouse_move(col, row),
            Msg::MouseLeftUp => return self.on_mouse_left_up(),
            Msg::MouseScroll { up, col, row, ctrl } => {
                return self.on_mouse_scroll(up, col, row, ctrl);
            }
            Msg::Resize => {
                if self.native_art_active() {
                    self.request_native_image_clear();
                }
                self.dirty = true;
            }
            Msg::TerminalResize { width, height } => {
                self.bridges
                    .ui_tier
                    .set(crate::ui::layout::tier(ratatui::layout::Rect::new(
                        0, 0, width, height,
                    )));
                if self.native_art_active() {
                    self.request_native_image_clear();
                }
                self.dirty = true;
            }
            Msg::Quit => self.should_quit = true,
            Msg::Remote(cmd, reply) => return self.handle_remote(cmd, reply),
            Msg::Data(DataMsg::PersonalDataExport(PersonalDataExportMsg::Finished {
                result,
                reply,
            })) => {
                return self.finish_personal_export(result, reply);
            }
            Msg::Data(DataMsg::PersonalSyncPrepared(prepared)) => {
                return self.finish_personal_sync(*prepared);
            }
            Msg::Data(DataMsg::PersonalSyncPersisted(persisted)) => {
                return self.finish_personal_sync_persistence(*persisted);
            }
            Msg::Data(DataMsg::SyncActivationPersisted(persisted)) => {
                return self.finish_sync_activation_persistence(*persisted);
            }
            Msg::Data(DataMsg::SyncUi(event)) => {
                return self.finish_sync_ui_event(event);
            }
            Msg::Server(ServerEvent::Settings(event)) => {
                return self.finish_music_server_event(event);
            }
            Msg::Server(ServerEvent::Library(event)) => {
                return self.finish_server_library_event(event);
            }
            Msg::Media(cmd) => return self.apply_media(cmd),
            Msg::MediaArtworkReady(ready) => {
                self.media_art = Some(ready);
            }
            Msg::Autoplay => return self.autoplay_on_start_cmds(),
            Msg::ApiModeResolved { mode, had_cookie } => {
                return self.handle_api_mode_resolved(mode, had_cookie);
            }
            Msg::StatusTick => return self.handle_status_tick(),
            Msg::AutomaticSyncTick => return self.poll_automatic_sync(),
            Msg::LyricsTick => {
                if self.lyrics_tick_at(Instant::now()) {
                    self.dirty = true;
                }
            }
            Msg::AnimTick => unreachable!("animation ticks use the dedicated reducer fast path"),
            Msg::Focus(f) => {
                self.focused = f;
                if !f {
                    self.atlas_focus_lost();
                }
                self.dirty = true;
            }
            Msg::Player(pm) => return self.handle_player(pm),
            Msg::RecordingTick => {
                return self.recorder_on_tick();
            }
            Msg::SleepTick => {
                return self.handle_sleep_tick();
            }
            Msg::Recorder(event) => {
                return self.on_recorder_event(event);
            }
            Msg::TrackResolved { seq, result } => {
                return self.on_track_resolved(seq, result);
            }
            Msg::Search(SearchMsg::PlaylistTracks {
                title,
                intent,
                songs,
            }) => {
                return self.on_playlist_tracks(title, intent, songs);
            }
            Msg::Search(SearchMsg::PlaylistTracksError { title, error }) => {
                self.status.kind = StatusKind::Error;
                self.status.text = format!("{title}: {error}");
                self.dirty = true;
            }
            Msg::Search(SearchMsg::ArtistPage { page }) => {
                return self.on_artist_page(page);
            }
            Msg::Search(SearchMsg::ArtistPageError { title, error }) => {
                self.status.kind = StatusKind::Error;
                self.status.text = format!("{title}: {error}");
                self.dirty = true;
            }
            Msg::YtdlpHealResult { video_id, updated } => {
                return self.handle_ytdlp_heal_result(video_id, updated);
            }
            Msg::ResolveFailed { video_id } => return self.handle_resolve_failed(video_id),
            Msg::Search(SearchMsg::Results {
                request_id,
                query,
                songs,
                timed_out,
                ..
            }) => return self.handle_search_results(request_id, query, songs, timed_out),
            Msg::Search(SearchMsg::Error {
                request_id, error, ..
            }) => return self.handle_search_error(request_id, error),
            Msg::Data(DataMsg::DownloadsScanned(scan)) => {
                return self.handle_downloads_scanned(scan);
            }
            Msg::Local(msg) => return self.apply_local_msg(msg),
            Msg::LyricsResult { video_id, lines } => {
                return self.handle_lyrics_result(video_id, lines);
            }
            Msg::ArtworkResult {
                video_id,
                quality,
                image,
            } => return self.handle_artwork_result(video_id, quality, image),
            Msg::ArtworkResized(response) => self.apply_artwork_resize(response),
            Msg::Download(message) => return self.handle_download(message),
            Msg::DownloadsDeleted {
                root,
                deleted,
                failed,
            } => return self.apply_deleted_downloads(root, deleted, failed),
            Msg::PersistFailed { store, error } => {
                return self.handle_persist_failed(store, error);
            }
            Msg::PersonalStatePersisted {
                revision,
                state_identity,
            } => {
                return if self.personal_state.ledger.revision == revision
                    && self
                        .personal_state
                        .ledger
                        .identity()
                        .is_ok_and(|identity| identity == state_identity)
                {
                    self.note_personal_state_mutation()
                } else {
                    Vec::new()
                };
            }
            Msg::Streaming(sm) => return self.handle_streaming(sm),
            Msg::Ai(am) => return self.handle_ai(am),
            Msg::Scrobble(event) => return self.on_scrobble_event(event),
            Msg::UpdateChecked(status) => return self.handle_update_checked(status),
            Msg::Tools(event) => return self.handle_tools(event),
            Msg::Transfer(event) => return self.on_transfer_event(event),
            Msg::Atlas(msg) => return self.on_atlas_msg(msg),
            Msg::Data(DataMsg::TransferPlaylistPersisted(result)) => {
                let TransferPlaylistPersistence {
                    commit,
                    persistence,
                    personal_state,
                } = *result;
                return self.on_transfer_playlist_persisted_with_personal_state(
                    *commit,
                    persistence,
                    personal_state,
                );
            }
        }
        Vec::new()
    }
}
