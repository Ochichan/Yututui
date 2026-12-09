pub mod artwork;
pub mod identity;

#[cfg(any(target_os = "linux", windows, test))]
mod delivery;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "linux")]
mod mpris;
// Named `smtc` (not `windows`) so paths inside do not shadow the `windows` crate.
#[cfg(windows)]
mod smtc;
#[cfg(any(windows, test))]
mod smtc_lifecycle;

#[cfg(target_os = "macos")]
use macos as platform_backend;
#[cfg(target_os = "linux")]
use mpris as platform_backend;
#[cfg(windows)]
use smtc as platform_backend;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::queue::Repeat;
use crate::util::delivery::{CallbackCancellation, DeliveryResult};

// Platform backends construct disjoint variant subsets.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq)]
pub enum MediaCommand {
    Play,
    Pause,
    Toggle,
    Stop,
    Next,
    Previous,
    SeekBy(f64),
    SeekTo(f64),
    SetShuffle(bool),
    SetRepeat(Repeat),
    SetVolume(f64),
    SetRate(f64),
    OpenUri(String),
    Like,
    Dislike,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaPlaybackStatus {
    Playing,
    Paused,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MediaCaps {
    pub can_next: bool,
    pub can_previous: bool,
    pub can_seek: bool,
    pub can_play: bool,
    pub can_pause: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MediaTrack {
    pub key: String,
    pub open_subsonic_item: Option<crate::open_subsonic::OpenSubsonicItemRef>,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub duration: Option<f64>,
    pub is_live: bool,
    pub url: Option<String>,
    pub art_remote_url: Option<String>,
    pub art_file: Option<PathBuf>,
    pub art_query: Option<artwork::ArtQuery>,
    pub liked: bool,
    pub disliked: bool,
}

#[derive(Debug, Clone)]
pub struct MediaSnapshot {
    pub track: Option<MediaTrack>,
    pub status: MediaPlaybackStatus,
    pub position: f64,
    pub captured_at: Instant,
    pub rate: f64,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub volume: f64,
    pub caps: MediaCaps,
    /// Incremented on position discontinuities (seek, track start) so steady playback skips OS updates.
    pub position_epoch: u64,
}

impl MediaSnapshot {
    #[allow(dead_code)]
    pub fn idle() -> Self {
        Self {
            track: None,
            status: MediaPlaybackStatus::Stopped,
            position: 0.0,
            captured_at: Instant::now(),
            rate: 1.0,
            shuffle: false,
            repeat: Repeat::Off,
            volume: 1.0,
            caps: MediaCaps::default(),
            position_epoch: 0,
        }
    }

    pub fn position_now(&self) -> f64 {
        let mut pos = self.position;
        if self.status == MediaPlaybackStatus::Playing {
            pos += self.captured_at.elapsed().as_secs_f64() * self.rate;
        }
        if let Some(len) = self.track.as_ref().and_then(|t| t.duration) {
            pos = pos.min(len);
        }
        pos.max(0.0)
    }

    #[cfg(any(target_os = "linux", windows, test))]
    pub(super) fn copy_delivery_clock_from_core(&mut self, core_position_epoch: u64) {
        self.position_epoch = core_position_epoch;
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MediaChanges {
    pub track: bool,
    pub artwork: bool,
    pub status: bool,
    pub position: bool,
    pub options: bool,
    pub caps: bool,
    pub feedback: bool,
}

impl MediaChanges {
    fn all() -> Self {
        Self {
            track: true,
            artwork: true,
            status: true,
            position: true,
            options: true,
            caps: true,
            feedback: true,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn merge(&mut self, newer: Self) {
        self.track |= newer.track;
        self.artwork |= newer.artwork;
        self.status |= newer.status;
        self.position |= newer.position;
        self.options |= newer.options;
        self.caps |= newer.caps;
        self.feedback |= newer.feedback;
    }
}

/// Ignores raw position values; only `position_epoch` bumps trigger position updates.
pub fn diff(old: &MediaSnapshot, new: &MediaSnapshot) -> MediaChanges {
    let track = match (&old.track, &new.track) {
        (None, None) => false,
        (Some(a), Some(b)) => {
            a.key != b.key
                || a.title != b.title
                || a.artist != b.artist
                || a.album != b.album
                || a.duration != b.duration
                || a.is_live != b.is_live
                || a.url != b.url
        }
        _ => true,
    };
    let artwork = track
        || match (&old.track, &new.track) {
            (Some(a), Some(b)) => a.art_file != b.art_file || a.art_remote_url != b.art_remote_url,
            _ => false,
        };
    let feedback = match (&old.track, &new.track) {
        (Some(a), Some(b)) => a.liked != b.liked || a.disliked != b.disliked,
        (None, None) => false,
        _ => true,
    };
    MediaChanges {
        track,
        artwork,
        status: old.status != new.status,
        position: old.position_epoch != new.position_epoch || track,
        options: old.shuffle != new.shuffle
            || old.repeat != new.repeat
            || (old.rate - new.rate).abs() > 1e-3
            || (old.volume - new.volume).abs() > 5e-3,
        caps: old.caps != new.caps,
        feedback,
    }
}

pub type CommandSink = Arc<dyn Fn(MediaCommand) -> DeliveryResult + Send + Sync>;
type CancellableCommandSink =
    Arc<dyn Fn(MediaCommand, &CallbackCancellation) -> DeliveryResult + Send + Sync>;

/// Extracts a YouTube video id from watch, short, embed, live, or youtu.be URLs.
pub fn parse_youtube_video_id(uri: &str) -> Option<String> {
    let uri = uri.trim();
    let rest = strip_prefix_ci(uri, "https://").or_else(|| strip_prefix_ci(uri, "http://"))?;
    let id = if let Some(after_host) = rest.strip_prefix("youtu.be/") {
        after_host
    } else {
        let (host, path) = rest.split_once('/')?;
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        match host.as_str() {
            "music.youtube.com" | "www.youtube.com" | "youtube.com" | "m.youtube.com" => {
                if let Some(query) = path.strip_prefix("watch?") {
                    query
                        .split('&')
                        .find_map(|param| param.strip_prefix("v="))?
                } else {
                    path.strip_prefix("shorts/")
                        .or_else(|| path.strip_prefix("embed/"))
                        .or_else(|| path.strip_prefix("live/"))?
                }
            }
            "www.youtube-nocookie.com" | "youtube-nocookie.com" => path.strip_prefix("embed/")?,
            _ => return None,
        }
    };
    leading_id(id, 8, 16)
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

/// Take leading id chars and require a URL delimiter (`?`, `&`, `#`, `/`, or EOF) to reject concatenated pastes.
fn leading_id(raw: &str, min: usize, max: usize) -> Option<String> {
    let end = raw
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '-' || *c == '_'))
        .map_or(raw.len(), |(i, _)| i);
    let (id, rest) = raw.split_at(end);
    if !matches!(rest.chars().next(), None | Some('?' | '&' | '#' | '/')) {
        return None;
    }
    (id.len() >= min && id.len() <= max).then(|| id.to_owned())
}

/// Matches `/playlist?list=` URLs only; watch URLs carrying `list=` resolve as videos.
pub fn parse_youtube_playlist_id(uri: &str) -> Option<String> {
    let uri = uri.trim();
    let rest = uri
        .strip_prefix("https://")
        .or_else(|| uri.strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    if !matches!(
        host,
        "music.youtube.com" | "www.youtube.com" | "youtube.com" | "m.youtube.com"
    ) {
        return None;
    }
    let id = path
        .strip_prefix("playlist?")?
        .split('&')
        .find_map(|param| param.strip_prefix("list="))?;
    leading_id(id, 8, 64)
}

const BACKEND_RETRY_DELAY: Duration = Duration::from_millis(250);

pub struct MediaSession {
    enabled: bool,
    failed: bool,
    activated: bool,
    backend: Option<platform_backend::Backend>,
    last: Option<MediaSnapshot>,
    cmd_sink: CancellableCommandSink,
    callback_cancellation: CallbackCancellation,
    backend_retry_after: Option<Instant>,
    artwork: artwork::ArtworkCache,
    art_requested: Option<String>,
}

impl MediaSession {
    pub fn new(
        enabled: bool,
        cmd_sink: impl Fn(MediaCommand) -> DeliveryResult + Send + Sync + 'static,
        art_sink: impl Fn(artwork::MediaArtworkReady) + Send + Sync + 'static,
    ) -> Self {
        Self::new_cancellable(
            enabled,
            move |command, _cancellation| cmd_sink(command),
            art_sink,
        )
    }

    pub(crate) fn new_cancellable(
        enabled: bool,
        cmd_sink: impl Fn(MediaCommand, &CallbackCancellation) -> DeliveryResult + Send + Sync + 'static,
        art_sink: impl Fn(artwork::MediaArtworkReady) + Send + Sync + 'static,
    ) -> Self {
        let cmd_sink: CancellableCommandSink = Arc::new(cmd_sink);
        Self {
            enabled,
            failed: false,
            activated: false,
            backend: None,
            last: None,
            cmd_sink,
            callback_cancellation: CallbackCancellation::new(),
            backend_retry_after: None,
            artwork: artwork::ArtworkCache::spawn(art_sink),
            art_requested: None,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool) -> bool {
        if enabled == self.enabled {
            return false;
        }
        self.enabled = enabled;
        self.activated = false;
        self.last = None;
        self.backend_retry_after = None;
        self.failed = false;
        if !enabled {
            // Cancel pending callbacks before the backend destructor joins its worker thread.
            self.callback_cancellation.cancel();
            self.backend = None;
        } else {
            // Fresh token so a retiring producer cannot cancel the next enabled generation.
            self.callback_cancellation = CallbackCancellation::new();
        }
        true
    }

    pub fn wants_pump(&self) -> bool {
        cfg!(target_os = "macos") && self.backend.is_some()
    }

    pub(crate) fn retry_due(&self) -> bool {
        self.retry_deadline()
            .is_some_and(|retry_after| Instant::now() >= retry_after)
    }

    pub(crate) fn retry_deadline(&self) -> Option<Instant> {
        if self.enabled && !self.failed {
            self.backend_retry_after
        } else {
            None
        }
    }

    pub fn pump(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(backend) = self.backend.as_mut() {
            backend.pump();
        }
    }

    pub fn publish(&mut self, snapshot: MediaSnapshot) {
        // Resolve artwork ahead of platform gates because remote snapshots also read the cache.
        self.request_artwork(&snapshot);
        if !self.enabled || self.failed {
            return;
        }
        if let Some(retry_after) = self.backend_retry_after {
            if Instant::now() < retry_after {
                return;
            }
            self.backend_retry_after = None;
        }

        if !self.activated {
            if snapshot.status != MediaPlaybackStatus::Playing && !platform_backend::EAGER {
                return;
            }
            self.activated = true;
            if self.backend.is_none() {
                let cmd_sink = Arc::clone(&self.cmd_sink);
                let cancellation = self.callback_cancellation.clone();
                let backend_sink: CommandSink =
                    Arc::new(move |command| cmd_sink(command, &cancellation));
                match platform_backend::Backend::new(backend_sink) {
                    Ok(backend) => {
                        self.backend_retry_after = None;
                        self.backend = Some(backend);
                    }
                    Err(e) => {
                        if retryable_backend_init_error(&e) {
                            self.defer_backend_init_retry();
                            tracing::debug!(
                                error = %e,
                                retry_ms = BACKEND_RETRY_DELAY.as_millis(),
                                "media backend is still retiring; initialization will retry"
                            );
                            return;
                        }
                        // Fence any late callback from a timed-out constructor before future retries.
                        self.callback_cancellation.cancel();
                        tracing::warn!(error = %e, "media controls disabled: platform session init failed");
                        self.failed = true;
                        return;
                    }
                }
            }
        }

        let changes = match &self.last {
            Some(last) => diff(last, &snapshot),
            None => MediaChanges::all(),
        };
        if let Some(backend) = self.backend.as_mut() {
            match backend.apply(&snapshot, changes) {
                Ok(receipt) => {
                    tracing::trace!(?receipt, "media snapshot accepted");
                    self.backend_retry_after = None;
                    self.last = Some(snapshot);
                }
                Err(error) => {
                    tracing::warn!(%error, "media snapshot was not accepted");
                    if error == crate::util::delivery::DeliveryError::Closed {
                        self.callback_cancellation.cancel();
                        self.backend = None;
                        self.failed = true;
                    } else {
                        self.arm_backend_retry();
                    }
                }
            }
        } else {
            self.last = Some(snapshot);
        }
    }

    fn arm_backend_retry(&mut self) {
        self.backend_retry_after = Some(Instant::now() + BACKEND_RETRY_DELAY);
    }

    fn defer_backend_init_retry(&mut self) {
        self.activated = false;
        self.arm_backend_retry();
    }

    /// Updates the scalar clock without rebuilding metadata; returns `true` if lazy activation is still pending.
    pub fn rebase_position(&mut self, position: f64, captured_at: Instant) -> bool {
        if !self.enabled || self.failed {
            return false;
        }
        if !self.activated {
            return true;
        }
        let Some(snapshot) = self.last.as_mut() else {
            return true;
        };
        snapshot.position = position;
        snapshot.captured_at = captured_at;
        if let Some(backend) = self.backend.as_mut() {
            match backend.apply(snapshot, MediaChanges::default()) {
                Ok(receipt) => tracing::trace!(?receipt, "media position rebase accepted"),
                Err(crate::util::delivery::DeliveryError::Closed) => {
                    self.callback_cancellation.cancel();
                    self.backend = None;
                    self.failed = true;
                }
                Err(error) => {
                    tracing::trace!(%error, "media position rebase was not accepted");
                }
            }
        }
        false
    }

    fn request_artwork(&mut self, snapshot: &MediaSnapshot) {
        let Some(track) = &snapshot.track else {
            self.art_requested = None;
            return;
        };
        if track.art_file.is_some() || self.art_requested.as_deref() == Some(track.key.as_str()) {
            return;
        }
        if let Some(query) = &track.art_query {
            match self.artwork.request(track.key.clone(), query.clone()) {
                Ok(receipt) => {
                    tracing::trace!(?receipt, key = %track.key, "media artwork request accepted");
                    self.art_requested = Some(track.key.clone());
                }
                Err(error) => {
                    // Leave `art_requested` untouched so the next publish retries.
                    tracing::warn!(%error, key = %track.key, "media artwork request was not accepted");
                }
            }
        }
    }
}

fn retryable_backend_init_error(error: &anyhow::Error) -> bool {
    #[cfg(windows)]
    {
        platform_backend::is_worker_retiring(error)
    }
    #[cfg(not(windows))]
    {
        let _ = error;
        false
    }
}

impl Drop for MediaSession {
    fn drop(&mut self) {
        // Drop backend explicitly after cancel so cancellation is visible before synchronous worker join.
        self.callback_cancellation.cancel();
        self.backend.take();
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
mod fallback {
    use super::{CommandSink, MediaChanges, MediaSnapshot};
    use crate::util::delivery::{DeliveryReceipt, DeliveryResult};

    pub const EAGER: bool = false;

    pub struct Backend;

    impl Backend {
        pub fn new(_sink: CommandSink) -> anyhow::Result<Self> {
            anyhow::bail!("no media-session backend for this platform")
        }

        pub fn apply(
            &mut self,
            _snapshot: &MediaSnapshot,
            _changes: MediaChanges,
        ) -> DeliveryResult {
            Ok(DeliveryReceipt::Enqueued)
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
use fallback as platform_backend;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reenabled_media_uses_a_fresh_callback_generation() {
        let mut media = MediaSession::new_cancellable(
            true,
            |_command, _cancellation| Ok(crate::util::delivery::DeliveryReceipt::Enqueued),
            |_| {},
        );
        let retired = media.callback_cancellation.clone();

        assert!(media.set_enabled(false));
        assert!(retired.is_cancelled());
        assert!(media.set_enabled(true));
        assert!(!media.callback_cancellation.is_cancelled());
    }

    #[cfg(target_os = "macos")]
    fn art_snapshot(key: &str) -> MediaSnapshot {
        MediaSnapshot {
            track: Some(MediaTrack {
                key: key.to_owned(),
                open_subsonic_item: None,
                title: "t".to_owned(),
                artist: "a".to_owned(),
                album: None,
                duration: Some(180.0),
                is_live: false,
                url: None,
                art_remote_url: None,
                art_file: None,
                art_query: Some(artwork::ArtQuery::LocalFile(PathBuf::from(
                    "/nonexistent/never-created.mp3",
                ))),
                liked: false,
                disliked: false,
            }),
            status: MediaPlaybackStatus::Paused,
            position: 0.0,
            captured_at: Instant::now(),
            rate: 1.0,
            shuffle: false,
            repeat: Repeat::Off,
            volume: 0.5,
            caps: MediaCaps {
                can_next: false,
                can_previous: false,
                can_seek: true,
                can_play: true,
                can_pause: true,
            },
            position_epoch: 0,
        }
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn not_yet_activated_session_still_requests_artwork() {
        let mut media = MediaSession::new_cancellable(
            true,
            |_command, _cancellation| Ok(crate::util::delivery::DeliveryReceipt::Enqueued),
            |_| {},
        );
        media.publish(art_snapshot("vid-paused"));
        assert!(!media.activated, "a paused snapshot must not activate");
        assert!(media.backend.is_none(), "activation hold-back preserved");
        assert_eq!(
            media.art_requested.as_deref(),
            Some("vid-paused"),
            "the activation hold-back must not stop artwork requests"
        );
    }

    #[tokio::test]
    async fn retiring_backend_defers_without_latching_the_fresh_generation() {
        let mut media = MediaSession::new_cancellable(
            true,
            |_command, _cancellation| Ok(crate::util::delivery::DeliveryReceipt::Enqueued),
            |_| {},
        );
        media.activated = true;
        media.defer_backend_init_retry();

        assert!(!media.failed);
        assert!(!media.activated);
        assert!(!media.callback_cancellation.is_cancelled());
        assert!(media.backend_retry_after.is_some());
        assert!(!media.retry_due());
        media.backend_retry_after = Some(Instant::now());
        assert!(media.retry_due());
        assert!(media.retry_deadline().is_some());
    }

    fn track(key: &str) -> MediaTrack {
        MediaTrack {
            key: key.to_owned(),
            open_subsonic_item: None,
            title: format!("title-{key}"),
            artist: "artist".to_owned(),
            album: None,
            duration: Some(180.0),
            is_live: false,
            url: None,
            art_remote_url: None,
            art_file: None,
            art_query: None,
            liked: false,
            disliked: false,
        }
    }

    fn snap(key: Option<&str>) -> MediaSnapshot {
        MediaSnapshot {
            track: key.map(track),
            status: MediaPlaybackStatus::Playing,
            position: 10.0,
            captured_at: Instant::now(),
            rate: 1.0,
            shuffle: false,
            repeat: Repeat::Off,
            volume: 0.5,
            caps: MediaCaps::default(),
            position_epoch: 1,
        }
    }

    #[test]
    fn delivery_clock_copies_core_epoch_without_bumping_again() {
        let mut delivered = snap(Some("a"));
        delivered.copy_delivery_clock_from_core(7);
        assert_eq!(delivered.position_epoch, 7);
    }

    #[test]
    fn coalesced_media_changes_preserve_every_intermediate_facet() {
        let mut accumulated = MediaChanges {
            status: true,
            position: true,
            ..MediaChanges::default()
        };
        accumulated.merge(MediaChanges {
            artwork: true,
            options: true,
            ..MediaChanges::default()
        });

        assert!(accumulated.status);
        assert!(accumulated.position);
        assert!(accumulated.artwork);
        assert!(accumulated.options);
        assert!(!accumulated.track);
    }

    #[test]
    fn like_state_marks_feedback() {
        let a = snap(Some("a"));
        let mut b = a.clone();
        b.track.as_mut().unwrap().liked = true;
        let d = diff(&a, &b);
        assert!(d.feedback);
        assert!(!d.track);
    }

    #[test]
    fn queue_end_marks_track_change() {
        let a = snap(Some("a"));
        let b = snap(None);
        assert!(diff(&a, &b).track);
    }

    #[tokio::test]
    async fn scalar_rebase_updates_retained_clock_without_rebuilding_metadata() {
        let mut session = MediaSession::new(
            false,
            |_| Ok(crate::util::delivery::DeliveryReceipt::Enqueued),
            |_| {},
        );
        session.enabled = true;
        session.activated = true;
        session.last = Some(snap(Some("same-track")));
        let track_before = session.last.as_ref().unwrap().track.clone();
        let captured_at = Instant::now();

        assert!(!session.rebase_position(47.5, captured_at));

        let retained = session.last.as_ref().unwrap();
        assert_eq!(retained.position, 47.5);
        assert_eq!(retained.captured_at, captured_at);
        assert_eq!(retained.track, track_before);
        assert_eq!(retained.position_epoch, 1);
    }
}
