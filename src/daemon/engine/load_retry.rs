use super::*;

#[derive(Default)]
pub(super) struct LoadRetry {
    /// In-flight resolve; cleared on any load so late results cannot restart a replaced track.
    pub(super) pending: Option<String>,
    pub(super) attempted: HashSet<String>,
    pub(super) direct: Option<(String, String)>,
    /// yt-dlp reports rejected cookies only while resolving, so the first played YouTube
    /// track triggers one cookie-check resolve even without a load retry.
    pub(super) cookies_checked: bool,
}

impl DaemonEngine {
    /// Retry a bare `loading failed` watch-URL load via fresh extraction; excluded while an update heal is in flight.
    pub(super) fn begin_load_retry(&mut self, error: &str) -> Option<EngineEffect> {
        let initial_load = self
            .playback
            .time_pos()
            .is_none_or(|position| !position.is_finite() || position <= 0.0);
        if !initial_load
            || crate::player::recovery::classify_source_failure(error)
                != Some(crate::player::recovery::RecoverableSourceFailure::GenericLoadingFailure)
            || self.heal_pending.is_some()
            || self.load_retry.pending.is_some()
        {
            return None;
        }
        let song = self.queue.current()?;
        if song.is_radio_station() || self.load_retry.attempted.contains(&song.video_id) {
            return None;
        }
        let watch_url = song.prefetch_target()?;
        let video_id = song.video_id.clone();
        let checks_cookies = song.resolves_through_youtube();
        if self.load_retry.attempted.len() >= crate::playback_policy::HEAL_ATTEMPTED_MAX {
            self.load_retry.attempted.clear();
        }
        self.load_retry.attempted.insert(video_id.clone());
        self.load_retry.pending = Some(video_id.clone());
        self.load_retry.cookies_checked |= checks_cookies;
        Some(EngineEffect::ResolveRetry {
            video_id,
            watch_url,
            cookies: self
                .config
                .cookies_file_for_external_tools(data_dir().as_deref()),
        })
    }

    pub(super) fn begin_cookie_check(&mut self) -> Option<EngineEffect> {
        if self.load_retry.cookies_checked {
            return None;
        }
        let song = self.queue.current()?;
        if !song.resolves_through_youtube() {
            return None;
        }
        let watch_url = song.prefetch_target()?;
        let video_id = song.video_id.clone();
        self.load_retry.cookies_checked = true;
        let cookies = self
            .config
            .cookies_file_for_external_tools(data_dir().as_deref())?;
        Some(EngineEffect::ResolveRetry {
            video_id,
            watch_url,
            cookies: Some(cookies),
        })
    }

    /// Report rejected cookies even on success because yt-dlp can still resolve via anonymous clients.
    pub async fn handle_resolve_retry(
        &mut self,
        video_id: String,
        stream_url: Option<String>,
        cookies_rejected: bool,
    ) -> Vec<EngineEffect> {
        let (effects, load_failed) = self.finish_resolve_retry(video_id, stream_url).await;
        if cookies_rejected && !load_failed {
            tracing::warn!("yt-dlp reports the YouTube cookies are no longer valid");
            self.last_error = Some(crate::resolver::REJECTED_COOKIES_NOTICE.to_owned());
        }
        effects
    }

    async fn finish_resolve_retry(
        &mut self,
        video_id: String,
        stream_url: Option<String>,
    ) -> (Vec<EngineEffect>, bool) {
        if self.load_retry.pending.as_deref() != Some(video_id.as_str()) {
            return (Vec::new(), false);
        }
        self.load_retry.pending = None;
        if self.queue.current().is_none_or(|s| s.video_id != video_id) {
            return (Vec::new(), false);
        }
        let Some(stream_url) = stream_url else {
            let effects = self
                .handle_playback_error("mpv could not load this stream".to_owned())
                .await;
            return (effects, false);
        };
        self.load_retry.direct = Some((video_id, stream_url));
        let loaded = self.load_current_internal_retry().await;
        self.load_retry.direct = None;
        if let Err(e) = loaded {
            self.playback.request_quality.record_explicit_failure();
            self.last_error = Some(e.to_string());
            self.stop_playback();
            return (Vec::new(), true);
        }
        (Vec::new(), false)
    }

    pub(super) fn load_retry_target(
        &mut self,
        video_id: &str,
        target: crate::playback_target::PlaybackDestination,
    ) -> crate::playback_target::PlaybackDestination {
        self.load_retry.pending = None;
        self.heal_pending = None;
        match self.load_retry.direct.take() {
            Some((retry_id, url)) if retry_id == video_id => {
                crate::playback_target::PlaybackDestination::direct(url)
            }
            _ => target,
        }
    }
}
