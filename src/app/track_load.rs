use super::track_transition::{PreparedTrackLoad, SkippedCandidate, SkippedReason};
use super::*;

impl App {
    pub(in crate::app) fn prepare_track_load(
        &self,
        song: Song,
    ) -> Result<PreparedTrackLoad, SkippedReason> {
        if let Some(reason) = song.unplayable_youtube_ref_reason() {
            return Err(SkippedReason::UnplayableYoutube(reason.to_owned()));
        }
        let playback_destination = song
            .playback_destination_checked()
            .map_err(|error| SkippedReason::InvalidUrl(error.to_string()))?;
        let mut invalid_prefetch = None;
        let (destination, prefetched_url) = match (
            playback_destination,
            self.prefetch.resolved.peek_fresh_url(&song.video_id),
        ) {
            (
                crate::playback_target::PlaybackDestination::Direct(playback_target),
                Some(prefetched),
            ) => match crate::api::validate_playable_url(song.source, &prefetched) {
                Ok(url) => (
                    crate::playback_target::PlaybackDestination::Direct(url),
                    Some(prefetched),
                ),
                Err(error) => {
                    invalid_prefetch = Some((song.video_id.clone(), error.to_string()));
                    (
                        crate::playback_target::PlaybackDestination::Direct(playback_target),
                        None,
                    )
                }
            },
            (destination, _) => (destination, None),
        };
        Ok(PreparedTrackLoad {
            song,
            destination,
            prefetched_url,
            invalid_prefetch,
        })
    }

    pub(in crate::app) fn track_audio_filter(&self) -> Option<String> {
        match self.settings.as_deref() {
            Some(st) => eq::build_af_string(&st.draft.eq_bands, st.draft.normalize),
            None => self.current_af(),
        }
    }

    pub(in crate::app) fn commit_prepared_track_load(
        &mut self,
        load: PreparedTrackLoad,
        listening_reason: crate::listening::ListeningLoadReason,
        is_internal_retry: bool,
        start_paused: bool,
    ) -> Vec<Cmd> {
        self.playback.loaded = Some(load.as_playback_load());
        self.playback.ab_loop = yututui_core::ab_loop::AbLoopState::Off;
        let PreparedTrackLoad {
            song,
            destination: _,
            prefetched_url,
            invalid_prefetch,
        } = load;
        let mut effects = Vec::new();

        if let Some((video_id, error)) = invalid_prefetch {
            tracing::warn!(%video_id, %error, "dropping invalid prefetched stream URL");
            self.prefetch.resolved.remove(&video_id);
        }
        if let Some(prefetched) = prefetched_url.as_deref() {
            self.prefetch
                .resolved
                .claim_loaded_url(&song.video_id, prefetched);
        }
        self.prefetch.last_load_prefetched = prefetched_url.is_some();
        tracing::info!(
            video_id = %song.video_id,
            source = song.source.id_prefix(),
            prefetched = self.prefetch.last_load_prefetched,
            "load track"
        );

        self.begin_source_logical_item();
        if is_internal_retry {
            self.playback
                .request_quality
                .record_internal_retry(false, start_paused);
        } else {
            self.playback.request_quality.begin_request(start_paused);
        }
        self.reset_progress();
        if let Some(warning) = self.recorder.health_warning.as_ref() {
            // Keep persistent recorder recovery/backpressure error across ordinary status refreshes.
            self.status.kind = StatusKind::Error;
            self.status.text.clone_from(warning);
        } else {
            self.status.text.clear();
        }
        self.begin_listening_track(&song, listening_reason);
        self.library_mut().record_play(&song);
        if !song.is_radio_station() {
            self.note_session_activity();
        }
        self.associate_lyrics_with_track(&song.video_id);
        effects.extend(self.sponsorblock_on_load(&song));
        self.prefetch.loaded_video_id = Some(song.video_id.clone());
        self.clear_artwork();

        effects.push(Cmd::Persist(PersistCmd::Library));
        if self.lyrics.visible {
            self.lyrics.loading = true;
            effects.push(fetch_lyrics_cmd(&song));
        }
        if let Some(source) = self.artwork_source(&song) {
            self.art.loading = true;
            effects.push(Cmd::FetchArtwork {
                video_id: song.video_id.clone(),
                source,
            });
        }
        if self.prefetch.enabled()
            && let Some(next) = self.queue.peek_next()
            && let Some(watch_url) = next.prefetch_target()
        {
            let video_id = next.video_id.clone();
            if !self.prefetch.resolved.contains_fresh(&video_id) {
                effects.push(Cmd::Resolve {
                    video_id,
                    watch_url,
                });
                if next.resolves_through_youtube() {
                    self.heal.cookie_check_pending = false;
                }
            }
        }
        if self.heal.cookie_check_pending
            && song.resolves_through_youtube()
            && let Some(watch_url) = song.prefetch_target()
        {
            self.heal.cookie_check_pending = false;
            effects.push(Cmd::Resolve {
                video_id: song.video_id.clone(),
                watch_url,
            });
        }
        effects.extend(self.maybe_autoplay_extend());
        effects.extend(self.request_romanization_for_songs(std::slice::from_ref(&song)));
        self.dirty = true;
        effects
    }

    /// Ensures the first YouTube load validates cookies even without a next track to prefetch.
    pub fn arm_cookie_check(&mut self) {
        self.heal.cookie_check_pending = true;
    }

    pub(in crate::app) fn commit_playback_cleared(&mut self) -> Vec<Cmd> {
        let effects = self.snapshot_listening_progress();
        self.clear_listening_track();
        self.supersede_source_recovery();
        self.heal.pending_video_id = None;
        self.heal.pending_is_load_retry = false;
        self.playback.request_quality.record_user_cancel();
        self.playback
            .clock
            .jump(Discontinuity::PlaybackCleared, None, None);
        self.playback.duration = None;
        self.playback.paused = true;
        self.playback.stream_now_playing = None;
        self.playback.loaded = None;
        self.playback.ab_loop = yututui_core::ab_loop::AbLoopState::Off;
        self.playback.cache_time = None;
        self.playback.cache_time_at = None;
        self.anim.last_shown_sec = -1;
        self.anim.last_shown_cache_sec = -1;
        self.radio_resync_at = None;
        self.prefetch.loaded_video_id = None;
        self.clear_artwork();
        self.dirty = true;
        effects
    }

    pub(in crate::app) fn log_skipped_candidates(&mut self, skipped: &[SkippedCandidate]) {
        for candidate in skipped {
            match &candidate.reason {
                SkippedReason::UnplayableYoutube(reason) => tracing::warn!(
                    video_id = %candidate.song.video_id,
                    title = %candidate.song.title,
                    artist = %candidate.song.artist,
                    %reason,
                    "skipping non-playable YouTube entry"
                ),
                SkippedReason::InvalidUrl(error) => tracing::warn!(
                    video_id = %candidate.song.video_id,
                    title = %candidate.song.title,
                    artist = %candidate.song.artist,
                    %error,
                    "skipping track with invalid playback URL"
                ),
            }
        }
    }

    #[cfg(test)]
    pub(in crate::app) fn load_song(&mut self, song: Option<Song>) -> Vec<Cmd> {
        let Some(song) = song else {
            return Vec::new();
        };
        debug_assert_eq!(
            self.queue
                .current()
                .map(|current| current.video_id.as_str()),
            Some(song.video_id.as_str()),
            "load_song test adapter expects the current queue entry"
        );
        self.stay_on_current_track()
    }
}
