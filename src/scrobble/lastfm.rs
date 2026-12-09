use std::collections::BTreeMap;
use std::time::Duration;

use md5::{Digest, Md5};

use super::service::{ScrobbleError, ScrobbleService, ScrobbleTrack, ServiceKind};
use crate::util::http::json_limited;
use crate::util::sanitize::sanitize_error_text;

const API_URL: &str = "https://ws.audioscrobbler.com/2.0/";
const BODY_MAX: usize = 512 * 1024;
/// Last.fm caps `track.scrobble` at 50 tracks per request.
pub const SCROBBLE_BATCH_MAX: usize = 50;

/// Default Last.fm app credentials; overridable via `config.scrobble.lastfm.api_key`/`api_secret`.
const EMBEDDED_API_KEY: &str = "1a3d611fb758ebb5e2aafb8116edb1b8";
const EMBEDDED_API_SECRET: &str = "d59da78c05b8636c71895820bbd14a8d";

pub fn app_credentials(
    key_override: Option<&str>,
    secret_override: Option<&str>,
) -> (String, String) {
    let key = key_override
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .unwrap_or(EMBEDDED_API_KEY);
    let secret = secret_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(EMBEDDED_API_SECRET);
    (key.to_owned(), secret.to_owned())
}

fn api_sig(params: &BTreeMap<String, String>, secret: &str) -> String {
    let mut src = String::new();
    for (k, v) in params {
        src.push_str(k);
        src.push_str(v);
    }
    src.push_str(secret);
    let digest = Md5::digest(src.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub enum SessionPoll {
    Pending,
    Granted { key: String, username: String },
}

// Omit Debug: holds the shared secret and session key.
#[derive(Clone)]
pub struct LastfmClient {
    http: reqwest::Client,
    api_key: String,
    api_secret: String,
    session_key: Option<String>,
}

impl LastfmClient {
    pub fn new(
        http: reqwest::Client,
        api_key: String,
        api_secret: String,
        session_key: Option<String>,
    ) -> Self {
        Self {
            http,
            api_key,
            api_secret,
            session_key: session_key.filter(|k| !k.is_empty()),
        }
    }

    fn params(&self, method: &str) -> BTreeMap<String, String> {
        let mut p = BTreeMap::new();
        p.insert("method".to_owned(), method.to_owned());
        p.insert("api_key".to_owned(), self.api_key.clone());
        if let Some(sk) = &self.session_key {
            p.insert("sk".to_owned(), sk.clone());
        }
        p
    }

    async fn call(
        &self,
        mut params: BTreeMap<String, String>,
    ) -> Result<serde_json::Value, ScrobbleError> {
        params.insert("api_sig".to_owned(), api_sig(&params, &self.api_secret));
        params.insert("format".to_owned(), "json".to_owned()); // excluded from api_sig
        let resp = self
            .http
            .post(API_URL)
            .form(&params)
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .map_err(|e| ScrobbleError::Network(sanitize_error_text(format!("{e}"))))?;
        let retry_after = resp
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .map(Duration::from_secs);
        let status = resp.status();
        let body: serde_json::Value = json_limited(resp, BODY_MAX)
            .await
            .map_err(|e| ScrobbleError::Network(sanitize_error_text(format!("{e:#}"))))?;
        if let Some(code) = body.get("error").and_then(|e| e.as_u64()) {
            let message = body
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("unknown")
                .to_owned();
            return Err(classify(code, message, retry_after));
        }
        if !status.is_success() {
            return Err(ScrobbleError::Network(format!("HTTP {status}")));
        }
        Ok(body)
    }

    pub async fn get_token(&self) -> Result<String, ScrobbleError> {
        let body = self.call(self.unauthed_params("auth.getToken")).await?;
        body.get("token")
            .and_then(|t| t.as_str())
            .map(str::to_owned)
            .ok_or_else(|| ScrobbleError::Invalid("auth.getToken: no token".to_owned()))
    }

    pub fn auth_url(&self, token: &str) -> String {
        format!(
            "https://www.last.fm/api/auth/?api_key={}&token={token}",
            self.api_key
        )
    }

    /// Last.fm error 14 means the token is not yet authorized.
    pub async fn get_session(&self, token: &str) -> Result<SessionPoll, ScrobbleError> {
        let mut params = self.unauthed_params("auth.getSession");
        params.insert("token".to_owned(), token.to_owned());
        match self.call(params).await {
            Ok(body) => {
                let session = body
                    .get("session")
                    .ok_or_else(|| ScrobbleError::Invalid("auth.getSession: no session".into()))?;
                let key = session
                    .get("key")
                    .and_then(|k| k.as_str())
                    .unwrap_or_default()
                    .to_owned();
                if key.is_empty() {
                    return Err(ScrobbleError::Invalid("auth.getSession: empty key".into()));
                }
                let username = session
                    .get("name")
                    .and_then(|n| n.as_str())
                    .unwrap_or_default()
                    .to_owned();
                Ok(SessionPoll::Granted { key, username })
            }
            Err(ScrobbleError::Invalid(m)) if m.starts_with("lastfm 14:") => {
                Ok(SessionPoll::Pending)
            }
            Err(e) => Err(e),
        }
    }

    /// Auth-flow calls must not send a stale `sk`.
    fn unauthed_params(&self, method: &str) -> BTreeMap<String, String> {
        let mut p = BTreeMap::new();
        p.insert("method".to_owned(), method.to_owned());
        p.insert("api_key".to_owned(), self.api_key.clone());
        p
    }
}

/// Last.fm error codes: 4/9/10/26 = auth, 29 = rate limit, 8/11/16 = transient server error.
fn classify(code: u64, message: String, retry_after: Option<Duration>) -> ScrobbleError {
    let text = format!("lastfm {code}: {message}");
    match code {
        4 | 9 | 10 | 26 => ScrobbleError::Auth(text),
        29 => ScrobbleError::RateLimited(retry_after),
        8 | 11 | 16 => ScrobbleError::Network(text),
        _ => ScrobbleError::Invalid(text),
    }
}

impl ScrobbleService for LastfmClient {
    fn kind(&self) -> ServiceKind {
        ServiceKind::Lastfm
    }

    async fn now_playing(&self, track: &ScrobbleTrack) -> Result<(), ScrobbleError> {
        let mut p = self.params("track.updateNowPlaying");
        p.insert("artist".to_owned(), track.artist.clone());
        p.insert("track".to_owned(), track.title.clone());
        if let Some(album) = &track.album {
            p.insert("album".to_owned(), album.clone());
        }
        if let Some(d) = track.duration_secs {
            p.insert("duration".to_owned(), d.to_string());
        }
        self.call(p).await.map(|_| ())
    }

    async fn scrobble_batch(&self, tracks: &[ScrobbleTrack]) -> Result<(), ScrobbleError> {
        if tracks.is_empty() {
            return Ok(());
        }
        let mut p = self.params("track.scrobble");
        for (i, t) in tracks.iter().take(SCROBBLE_BATCH_MAX).enumerate() {
            p.insert(format!("artist[{i}]"), t.artist.clone());
            p.insert(format!("track[{i}]"), t.title.clone());
            p.insert(format!("timestamp[{i}]"), t.started_unix.to_string());
            if let Some(album) = &t.album {
                p.insert(format!("album[{i}]"), album.clone());
            }
            if let Some(d) = t.duration_secs {
                p.insert(format!("duration[{i}]"), d.to_string());
            }
            p.insert(format!("chosenByUser[{i}]"), "1".to_owned());
        }
        let body = self.call(p).await?;
        if let Some(ignored) = body
            .pointer("/scrobbles/@attr/ignored")
            .and_then(|v| v.as_u64())
            .filter(|n| *n > 0)
        {
            tracing::info!(ignored, "last.fm ignored some scrobbles (content rules)");
        }
        Ok(())
    }

    async fn love(&self, artist: &str, title: &str, love: bool) -> Result<(), ScrobbleError> {
        let mut p = self.params(if love { "track.love" } else { "track.unlove" });
        p.insert("artist".to_owned(), artist.to_owned());
        p.insert("track".to_owned(), title.to_owned());
        self.call(p).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_sig_matches_known_digests() {
        let mut p = BTreeMap::new();
        p.insert("method".to_owned(), "auth.getToken".to_owned());
        p.insert("api_key".to_owned(), "abc123".to_owned());
        assert_eq!(api_sig(&p, "mysecret"), "bbf45b6c683f3b074ed7e9052b099645");

        let mut p = BTreeMap::new();
        p.insert("method".to_owned(), "track.love".to_owned());
        p.insert("api_key".to_owned(), "k".to_owned());
        p.insert("sk".to_owned(), "sess".to_owned());
        p.insert("artist".to_owned(), "아이유".to_owned());
        p.insert("track".to_owned(), "Love wins all".to_owned());
        assert_eq!(api_sig(&p, "s"), "b65cafbccf11e2d236341fbe9dff65da");
    }

    #[test]
    fn error_codes_classify_into_retry_classes() {
        assert!(matches!(
            classify(9, "Invalid session key".into(), None),
            ScrobbleError::Auth(_)
        ));
        assert!(matches!(
            classify(
                29,
                "Rate limit exceeded".into(),
                Some(Duration::from_secs(5))
            ),
            ScrobbleError::RateLimited(Some(_))
        ));
        assert!(matches!(
            classify(16, "temporarily unavailable".into(), None),
            ScrobbleError::Network(_)
        ));
        assert!(matches!(
            classify(6, "Invalid parameters".into(), None),
            ScrobbleError::Invalid(_)
        ));
    }
}
