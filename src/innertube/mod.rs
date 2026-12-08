//! Direct YouTube InnerTube HTTP client for low-latency anonymous search and audio stream
//! resolution, with bounded in-memory caching and clean fallback to `yt-dlp`.
//!
//! This module stays neutral (no dependency on `crate::api`, `crate::app`, `crate::player`, or
//! `crate::recorder`) so both the search layer and the player IPC boundary can share its HTTP
//! connection pool, `visitorData` token, and resolved stream cache.

mod player;
mod search;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::playback_target::{
    DirectStreamFuture, DirectStreamResolver, DirectStreamResolverHandle, validate_playable_url,
};
use crate::search_source::SearchSource;

pub use player::extract_youtube_watch_id;
pub use search::{InnerTubeVideo, search_videos};

const SW_JS_DATA_URL: &str = "https://www.youtube.com/sw.js_data";
const VISITOR_DATA_TTL: Duration = Duration::from_secs(6 * 60 * 60);
const VISITOR_DATA_FAILURE_BACKOFF: Duration = Duration::from_secs(30);
const VISITOR_DATA_TIMEOUT: Duration = Duration::from_secs(3);
const STREAM_CACHE_CAP: usize = 128;
const STREAM_CACHE_TTL: Duration = Duration::from_secs(25 * 60);
const FAILURE_COOLDOWN: Duration = Duration::from_secs(60);

pub(crate) const CHROME_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) \
    AppleWebKit/537.36 (KHTML, like Gecko) Chrome/134.0.0.0 Safari/537.36";

pub(crate) fn is_youtube_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(crate) fn http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(8))
            .pool_idle_timeout(Duration::from_secs(90))
            .pool_max_idle_per_host(8)
            .tcp_nodelay(true)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new())
    })
}

#[derive(Clone)]
enum VisitorCacheEntry {
    Valid { value: String, fetched_at: Instant },
    Failed { retry_after: Instant },
}

#[derive(Debug, PartialEq, Eq)]
enum VisitorCacheLookup {
    Hit(String),
    Backoff,
    Miss,
}

fn visitor_cache() -> &'static Mutex<Option<VisitorCacheEntry>> {
    static CACHE: OnceLock<Mutex<Option<VisitorCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn visitor_refresh_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn lookup_visitor_cache(
    entry: Option<&VisitorCacheEntry>,
    now: Instant,
    force_refresh: bool,
) -> VisitorCacheLookup {
    match entry {
        Some(VisitorCacheEntry::Valid { value, fetched_at })
            if !force_refresh && now.saturating_duration_since(*fetched_at) < VISITOR_DATA_TTL =>
        {
            VisitorCacheLookup::Hit(value.clone())
        }
        Some(VisitorCacheEntry::Failed { retry_after }) if now < *retry_after => {
            VisitorCacheLookup::Backoff
        }
        _ => VisitorCacheLookup::Miss,
    }
}

fn check_visitor_cache(now: Instant, force_refresh: bool) -> VisitorCacheLookup {
    let guard = visitor_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    lookup_visitor_cache(guard.as_ref(), now, force_refresh)
}

pub(crate) async fn get_visitor_data(force_refresh: bool) -> Option<String> {
    match check_visitor_cache(Instant::now(), force_refresh) {
        VisitorCacheLookup::Hit(cached) => return Some(cached),
        VisitorCacheLookup::Backoff => return None,
        VisitorCacheLookup::Miss => {}
    }
    let _refresh_guard = visitor_refresh_lock().lock().await;
    match check_visitor_cache(Instant::now(), force_refresh) {
        VisitorCacheLookup::Hit(cached) => return Some(cached),
        VisitorCacheLookup::Backoff => return None,
        VisitorCacheLookup::Miss => {}
    }
    let fetched = fetch_visitor_data().await;
    let now = Instant::now();
    let mut guard = visitor_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match fetched {
        Some(value) => {
            *guard = Some(VisitorCacheEntry::Valid {
                value: value.clone(),
                fetched_at: now,
            });
            Some(value)
        }
        None => {
            *guard = Some(VisitorCacheEntry::Failed {
                retry_after: now + VISITOR_DATA_FAILURE_BACKOFF,
            });
            None
        }
    }
}

async fn fetch_visitor_data() -> Option<String> {
    let resp = http_client()
        .get(SW_JS_DATA_URL)
        .timeout(VISITOR_DATA_TIMEOUT)
        .header(reqwest::header::USER_AGENT, CHROME_USER_AGENT)
        .header(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body = resp.text().await.ok()?;
    parse_visitor_data_from_sw_js_data(&body)
}

pub(crate) fn parse_visitor_data_from_sw_js_data(body: &str) -> Option<String> {
    let trimmed = body.trim_start();
    let json_text = trimmed.strip_prefix(")]}'").unwrap_or(trimmed).trim_start();
    let parsed: Value = serde_json::from_str(json_text).ok()?;
    let candidate = parsed
        .get(0)?
        .get(2)?
        .get(0)?
        .get(0)?
        .get(13)?
        .as_str()?
        .trim();
    if (8..=2048).contains(&candidate.len())
        && candidate
            .bytes()
            .all(|b| b.is_ascii_graphic() && !b.is_ascii_whitespace())
    {
        Some(candidate.to_owned())
    } else {
        None
    }
}

/// Warm the shared HTTP connection pool and `visitorData` token once in the background so the
/// first interactive search or track play avoids a cold TLS + visitorData round-trip.
pub fn prewarm() {
    static PREWARMED: AtomicBool = AtomicBool::new(false);
    if PREWARMED.swap(true, Ordering::AcqRel) {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        PREWARMED.store(false, Ordering::Release);
        return;
    };
    handle.spawn(async {
        let _ = http_client();
        let _ = get_visitor_data(false).await;
    });
}

#[derive(Clone)]
struct CachedStreamEntry {
    url: String,
    inserted_at: Instant,
    last_used: Instant,
}

#[derive(Default)]
struct StreamUrlCache {
    entries: HashMap<String, CachedStreamEntry>,
    failed_until: HashMap<String, Instant>,
}

impl StreamUrlCache {
    fn peek(&mut self, video_id: &str, now: Instant) -> Option<String> {
        if self.is_on_cooldown(video_id, now) {
            return None;
        }
        let fresh = self
            .entries
            .get(video_id)
            .is_some_and(|e| now.saturating_duration_since(e.inserted_at) < STREAM_CACHE_TTL);
        if !fresh {
            self.entries.remove(video_id);
            return None;
        }
        let entry = self.entries.get_mut(video_id)?;
        entry.last_used = now;
        Some(entry.url.clone())
    }

    fn is_on_cooldown(&mut self, video_id: &str, now: Instant) -> bool {
        match self.failed_until.get(video_id).copied() {
            Some(until) if now < until => true,
            Some(_) => {
                self.failed_until.remove(video_id);
                false
            }
            None => false,
        }
    }

    fn insert(&mut self, video_id: String, url: String, now: Instant) -> bool {
        if self.is_on_cooldown(&video_id, now) {
            return false;
        }
        self.entries
            .retain(|_, entry| now.saturating_duration_since(entry.inserted_at) < STREAM_CACHE_TTL);
        if !self.entries.contains_key(&video_id)
            && self.entries.len() >= STREAM_CACHE_CAP
            && let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone())
        {
            self.entries.remove(&oldest_key);
        }
        self.entries.insert(
            video_id,
            CachedStreamEntry {
                url,
                inserted_at: now,
                last_used: now,
            },
        );
        true
    }

    fn record_failure(&mut self, video_id: &str, _failed_url: &str, now: Instant) {
        self.entries.remove(video_id);
        self.failed_until.retain(|_, until| now < *until);
        if self.failed_until.len() >= STREAM_CACHE_CAP
            && let Some(oldest_key) = self
                .failed_until
                .iter()
                .min_by_key(|(_, until)| **until)
                .map(|(key, _)| key.clone())
        {
            self.failed_until.remove(&oldest_key);
        }
        self.failed_until
            .insert(video_id.to_owned(), now + FAILURE_COOLDOWN);
    }

    fn record_failure_by_url(&mut self, failed_url: &str, now: Instant) -> bool {
        let Some(video_id) = self
            .entries
            .iter()
            .find(|(_, entry)| entry.url == failed_url)
            .map(|(video_id, _)| video_id.clone())
        else {
            return false;
        };
        self.record_failure(&video_id, failed_url, now);
        true
    }
}

fn stream_cache() -> &'static Mutex<StreamUrlCache> {
    static CACHE: OnceLock<Mutex<StreamUrlCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(StreamUrlCache::default()))
}

pub fn peek_cached_watch_url(watch_url: &str) -> Option<String> {
    let video_id = extract_youtube_watch_id(watch_url)?;
    let mut cache = stream_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache.peek(&video_id, Instant::now())
}

pub fn can_resolve_watch_url(watch_url: &str) -> bool {
    let Some(video_id) = extract_youtube_watch_id(watch_url) else {
        return false;
    };
    let mut cache = stream_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    !cache.is_on_cooldown(&video_id, Instant::now())
}

pub async fn resolve_watch_url(watch_url: &str) -> Option<String> {
    let video_id = extract_youtube_watch_id(watch_url)?;
    {
        let mut cache = stream_cache()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let now = Instant::now();
        if cache.is_on_cooldown(&video_id, now) {
            return None;
        }
        if let Some(hit) = cache.peek(&video_id, now) {
            return Some(hit);
        }
    }
    let resolved = player::resolve_audio_stream(&video_id).await?;
    let clean = match validate_playable_url(SearchSource::Youtube, &resolved) {
        Ok(url) => url,
        Err(error) => {
            tracing::warn!(%video_id, %error, "rejected InnerTube resolved audio URL");
            return None;
        }
    };
    let mut cache = stream_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !cache.insert(video_id, clean.clone(), Instant::now()) {
        return None;
    }
    Some(clean)
}

pub fn report_playback_failure(watch_url: &str, resolved_url: &str) {
    let mut cache = stream_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = Instant::now();
    if let Some(video_id) = extract_youtube_watch_id(watch_url) {
        cache.record_failure(&video_id, resolved_url, now);
    } else if !resolved_url.is_empty() {
        let _ = cache.record_failure_by_url(resolved_url, now);
    }
}

struct InnerTubeStreamResolver;

impl DirectStreamResolver for InnerTubeStreamResolver {
    fn can_resolve_watch_url(&self, watch_url: &str) -> bool {
        can_resolve_watch_url(watch_url)
    }

    fn peek_cached_watch_url(&self, watch_url: &str) -> Option<String> {
        peek_cached_watch_url(watch_url)
    }

    fn resolve_watch_url(&self, watch_url: String) -> DirectStreamFuture {
        Box::pin(async move { resolve_watch_url(&watch_url).await })
    }

    fn report_playback_failure(&self, watch_url: &str, resolved_url: &str) {
        report_playback_failure(watch_url, resolved_url);
    }
}

pub fn stream_resolver_handle() -> DirectStreamResolverHandle {
    DirectStreamResolverHandle::new(Arc::new(InnerTubeStreamResolver))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_visitor_data_from_xssi_guarded_sw_js_data() {
        let long_vd = format!("CgtyMlkt{}", "A".repeat(440));
        let body = format!(
            ")]}}'\n[[null,null,[[[null,null,null,null,null,null,null,null,null,null,null,null,null,\"{long_vd}\"]]]]]"
        );
        assert_eq!(
            parse_visitor_data_from_sw_js_data(&body).as_deref(),
            Some(long_vd.as_str())
        );
        assert_eq!(parse_visitor_data_from_sw_js_data("not json"), None);
    }

    #[test]
    fn stream_cache_honors_ttl_lru_and_failure_cooldown() {
        let mut cache = StreamUrlCache::default();
        let t0 = Instant::now();
        cache.insert("aaaaaaaaaaa".to_owned(), "https://cdn/a".to_owned(), t0);
        assert_eq!(
            cache.peek("aaaaaaaaaaa", t0 + Duration::from_secs(10)),
            Some("https://cdn/a".to_owned())
        );
        assert_eq!(
            cache.peek(
                "aaaaaaaaaaa",
                t0 + STREAM_CACHE_TTL + Duration::from_secs(1)
            ),
            None
        );

        let t1 = t0 + Duration::from_secs(1);
        assert!(cache.insert("bbbbbbbbbbb".to_owned(), "https://cdn/b".to_owned(), t1));
        cache.record_failure("bbbbbbbbbbb", "https://cdn/b", t1);
        assert_eq!(cache.peek("bbbbbbbbbbb", t1), None);
        assert!(
            !cache.insert(
                "bbbbbbbbbbb".to_owned(),
                "https://cdn/b-stale".to_owned(),
                t1 + Duration::from_secs(5),
            ),
            "in-flight resolve must not repopulate cache during failure cooldown"
        );
        assert!(cache.is_on_cooldown("bbbbbbbbbbb", t1 + Duration::from_secs(30)));
        assert!(!cache.is_on_cooldown(
            "bbbbbbbbbbb",
            t1 + FAILURE_COOLDOWN + Duration::from_secs(1)
        ));
        assert_eq!(
            cache.peek(
                "bbbbbbbbbbb",
                t1 + FAILURE_COOLDOWN + Duration::from_secs(1)
            ),
            None,
            "failed URL must stay absent even after cooldown expires"
        );

        let t2 = t1 + Duration::from_secs(2);
        assert!(cache.insert("ccccccccccc".to_owned(), "https://cdn/c".to_owned(), t2));
        assert!(cache.record_failure_by_url("https://cdn/c", t2));
        assert!(!cache.record_failure_by_url("https://cdn/unknown", t2));
        assert_eq!(cache.peek("ccccccccccc", t2), None);
        assert!(cache.is_on_cooldown("ccccccccccc", t2 + Duration::from_secs(10)));
    }

    #[test]
    fn visitor_cache_shares_failure_backoff_until_expiry() {
        let t0 = Instant::now();
        let failed = VisitorCacheEntry::Failed {
            retry_after: t0 + VISITOR_DATA_FAILURE_BACKOFF,
        };
        assert_eq!(
            lookup_visitor_cache(Some(&failed), t0 + Duration::from_secs(5), false),
            VisitorCacheLookup::Backoff
        );
        assert_eq!(
            lookup_visitor_cache(Some(&failed), t0 + Duration::from_secs(5), true),
            VisitorCacheLookup::Backoff
        );
        assert_eq!(
            lookup_visitor_cache(
                Some(&failed),
                t0 + VISITOR_DATA_FAILURE_BACKOFF + Duration::from_secs(1),
                false,
            ),
            VisitorCacheLookup::Miss
        );

        let valid = VisitorCacheEntry::Valid {
            value: "token123".to_owned(),
            fetched_at: t0,
        };
        assert_eq!(
            lookup_visitor_cache(Some(&valid), t0 + Duration::from_secs(10), false),
            VisitorCacheLookup::Hit("token123".to_owned())
        );
        assert_eq!(
            lookup_visitor_cache(Some(&valid), t0 + Duration::from_secs(10), true),
            VisitorCacheLookup::Miss
        );
    }
}
