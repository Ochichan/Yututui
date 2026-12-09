use std::time::Duration;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ServiceKind {
    Lastfm,
    ListenBrainz,
}

impl ServiceKind {
    pub fn label(self) -> &'static str {
        match self {
            ServiceKind::Lastfm => "Last.fm",
            ServiceKind::ListenBrainz => "ListenBrainz",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScrobbleTrack {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_subsonic_item: Option<crate::open_subsonic::OpenSubsonicItemRef>,
    pub artist: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_secs: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin_url: Option<String>,
    /// UTC unix timestamp when the listen started (required by Last.fm/ListenBrainz).
    pub started_unix: i64,
}

#[derive(Debug, Clone)]
pub enum ScrobbleError {
    Auth(String),
    RateLimited(Option<Duration>),
    Network(String),
    /// Content rejection (Last.fm ignored / ListenBrainz 400); treated as delivered without retry.
    Invalid(String),
}

impl std::fmt::Display for ScrobbleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScrobbleError::Auth(m) => write!(f, "auth: {m}"),
            ScrobbleError::RateLimited(Some(d)) => write!(f, "rate limited ({}s)", d.as_secs()),
            ScrobbleError::RateLimited(None) => write!(f, "rate limited"),
            ScrobbleError::Network(m) => write!(f, "network: {m}"),
            ScrobbleError::Invalid(m) => write!(f, "rejected: {m}"),
        }
    }
}

impl std::error::Error for ScrobbleError {}

#[allow(async_fn_in_trait)]
pub trait ScrobbleService {
    fn kind(&self) -> ServiceKind;
    async fn now_playing(&self, track: &ScrobbleTrack) -> Result<(), ScrobbleError>;
    async fn scrobble_batch(&self, tracks: &[ScrobbleTrack]) -> Result<(), ScrobbleError>;
    async fn love(&self, artist: &str, title: &str, love: bool) -> Result<(), ScrobbleError>;
}
