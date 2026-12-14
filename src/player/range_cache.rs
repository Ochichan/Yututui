//! Bounded in-memory HTTP Range block cache proxy for seekable on-demand streams.
//!
//! Caches fixed-size byte blocks (default 64 KiB, bounded to 32 MiB LRU per active route,
//! capped at 64 concurrent routes) behind a loopback-only sealed route lease. Coalesces
//! contiguous uncached reads into bounded upstream Range fetches, validates HTTP validators
//! (`ETag` / `Last-Modified` and `Content-Range` total length) on every refill, fails open
//! to passthrough when upstream ignores Range, compresses responses, or uses weak validators,
//! and drops cached bytes immediately on route revocation.

use std::collections::{HashMap, VecDeque};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;

use reqwest::header::{CONTENT_RANGE, ETAG, HeaderMap, LAST_MODIFIED};

use super::MediaSourceContext;

pub(crate) mod server;
#[cfg(test)]
mod tests;
mod upstream;
mod wire;

pub(crate) use server::{RangeCacheGuard, RangeCacheHandle, start};

pub const DEFAULT_BLOCK_SIZE: usize = 64 * 1024;
/// Per-route LRU byte cap (at most `MAX_ACTIVE_ROUTES` concurrent routes exist at once).
pub const DEFAULT_MAX_BYTES: usize = 32 * 1024 * 1024;
pub const DEFAULT_MAX_COALESCE_BLOCKS: usize = 8;

const MAX_SAFE_HEADER_BYTES: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RangeCacheConfig {
    pub block_size: usize,
    pub max_bytes: usize,
    pub max_coalesce_blocks: usize,
    pub upstream_timeout: Duration,
    pub body_idle_timeout: Duration,
    pub unused_route_ttl: Duration,
    pub allow_loopback_upstream: bool,
}

impl Default for RangeCacheConfig {
    fn default() -> Self {
        Self {
            block_size: DEFAULT_BLOCK_SIZE,
            max_bytes: DEFAULT_MAX_BYTES,
            max_coalesce_blocks: DEFAULT_MAX_COALESCE_BLOCKS,
            upstream_timeout: Duration::from_secs(15),
            body_idle_timeout: Duration::from_secs(30),
            unused_route_ttl: Duration::from_secs(60),
            allow_loopback_upstream: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RangeCacheStatsSnapshot {
    pub origin_bytes: u64,
    pub served_bytes: u64,
    pub cache_hit_bytes: u64,
    pub upstream_requests: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub evictions: u64,
    pub validator_invalidations: u64,
    pub passthrough_routes: u64,
}

#[derive(Default)]
pub struct RangeCacheStats {
    origin_bytes: AtomicU64,
    served_bytes: AtomicU64,
    cache_hit_bytes: AtomicU64,
    upstream_requests: AtomicU64,
    cache_hits: AtomicU64,
    cache_misses: AtomicU64,
    evictions: AtomicU64,
    validator_invalidations: AtomicU64,
    passthrough_routes: AtomicU64,
}

impl RangeCacheStats {
    pub fn snapshot(&self) -> RangeCacheStatsSnapshot {
        RangeCacheStatsSnapshot {
            origin_bytes: self.origin_bytes.load(Ordering::Relaxed),
            served_bytes: self.served_bytes.load(Ordering::Relaxed),
            cache_hit_bytes: self.cache_hit_bytes.load(Ordering::Relaxed),
            upstream_requests: self.upstream_requests.load(Ordering::Relaxed),
            cache_hits: self.cache_hits.load(Ordering::Relaxed),
            cache_misses: self.cache_misses.load(Ordering::Relaxed),
            evictions: self.evictions.load(Ordering::Relaxed),
            validator_invalidations: self.validator_invalidations.load(Ordering::Relaxed),
            passthrough_routes: self.passthrough_routes.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn add_origin_bytes(&self, n: u64) {
        self.origin_bytes.fetch_add(n, Ordering::Relaxed);
    }

    pub(crate) fn add_served_bytes(&self, n: u64) {
        self.served_bytes.fetch_add(n, Ordering::Relaxed);
    }

    pub(crate) fn add_cache_hit_bytes(&self, n: u64) {
        self.cache_hit_bytes.fetch_add(n, Ordering::Relaxed);
    }

    pub(crate) fn inc_upstream_requests(&self) {
        self.upstream_requests.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn inc_cache_hits(&self) {
        self.cache_hits.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn inc_cache_misses(&self) {
        self.cache_misses.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn add_evictions(&self, n: u64) {
        if n > 0 {
            self.evictions.fetch_add(n, Ordering::Relaxed);
        }
    }

    pub(crate) fn inc_validator_invalidations(&self) {
        self.validator_invalidations.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn inc_passthrough_routes(&self) {
        self.passthrough_routes.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct HttpByteRange {
    pub(crate) start: Option<u64>,
    pub(crate) end: Option<u64>,
}

impl HttpByteRange {
    pub(crate) fn to_header_value(self) -> String {
        match (self.start, self.end) {
            (Some(start), Some(end)) => format!("bytes={start}-{end}"),
            (Some(start), None) => format!("bytes={start}-"),
            (None, Some(suffix)) => format!("bytes=-{suffix}"),
            (None, None) => unreachable!("validated range has at least one bound"),
        }
    }

    pub(crate) fn resolve(self, total_len: u64) -> Option<(u64, u64)> {
        if total_len == 0 {
            return None;
        }
        match (self.start, self.end) {
            (Some(start), Some(end)) => {
                if start >= total_len || start > end {
                    None
                } else {
                    Some((start, end.min(total_len - 1)))
                }
            }
            (Some(start), None) => {
                if start >= total_len {
                    None
                } else {
                    Some((start, total_len - 1))
                }
            }
            (None, Some(suffix)) => {
                if suffix == 0 {
                    None
                } else {
                    Some((total_len.saturating_sub(suffix), total_len - 1))
                }
            }
            (None, None) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ParsedContentRange {
    pub(crate) start: u64,
    pub(crate) end: u64,
    pub(crate) total: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ParsedRangeHeader {
    ByteRange(HttpByteRange),
    MultiRange,
    UnsupportedUnit,
}

pub(crate) fn parse_http_range_header(
    value: &str,
) -> Result<ParsedRangeHeader, (u16, &'static str)> {
    let trimmed = value.trim();
    let Some((unit, spec)) = trimmed.split_once('=') else {
        return Ok(ParsedRangeHeader::UnsupportedUnit);
    };
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        // RFC 9110 §14.2: unknown range units are ignored rather than rejected.
        return Ok(ParsedRangeHeader::UnsupportedUnit);
    }
    let spec = spec.trim();
    if spec.contains(',') {
        return Ok(ParsedRangeHeader::MultiRange);
    }
    let (start, end) = spec.split_once('-').ok_or((416, "Range Not Satisfiable"))?;
    let start = (!start.is_empty())
        .then(|| start.parse::<u64>())
        .transpose()
        .map_err(|_| (416, "Range Not Satisfiable"))?;
    let end = (!end.is_empty())
        .then(|| end.parse::<u64>())
        .transpose()
        .map_err(|_| (416, "Range Not Satisfiable"))?;
    if (start.is_none() && end.is_none())
        || matches!((start, end), (Some(s), Some(e)) if s > e)
        || matches!((start, end), (None, Some(0)))
    {
        return Err((416, "Range Not Satisfiable"));
    }
    Ok(ParsedRangeHeader::ByteRange(HttpByteRange { start, end }))
}

#[cfg(test)]
pub(crate) fn parse_http_range(value: &str) -> Result<HttpByteRange, (u16, &'static str)> {
    match parse_http_range_header(value)? {
        ParsedRangeHeader::ByteRange(range) => Ok(range),
        ParsedRangeHeader::MultiRange | ParsedRangeHeader::UnsupportedUnit => {
            Err((416, "Range Not Satisfiable"))
        }
    }
}

pub(crate) fn parse_content_range_header(headers: &HeaderMap) -> Option<ParsedContentRange> {
    let raw = headers.get(CONTENT_RANGE)?.to_str().ok()?.trim();
    parse_content_range_str(raw)
}

pub(crate) fn parse_content_range_str(raw: &str) -> Option<ParsedContentRange> {
    let rest = raw.strip_prefix("bytes ")?;
    let (bounds, total_str) = rest.split_once('/')?;
    let total = total_str.parse::<u64>().ok()?;
    let (start_str, end_str) = bounds.split_once('-')?;
    let start = start_str.parse::<u64>().ok()?;
    let end = end_str.parse::<u64>().ok()?;
    (start <= end && end < total).then_some(ParsedContentRange { start, end, total })
}

pub(crate) fn is_valid_content_range_header(raw: &str) -> bool {
    let trimmed = raw.trim();
    if parse_content_range_str(trimmed).is_some() {
        return true;
    }
    if let Some(rest) = trimmed.strip_prefix("bytes */") {
        return rest.parse::<u64>().is_ok();
    }
    if let Some(bounds) = trimmed
        .strip_prefix("bytes ")
        .and_then(|rest| rest.strip_suffix("/*"))
        && let Some((start_str, end_str)) = bounds.split_once('-')
        && let (Ok(start), Ok(end)) = (start_str.parse::<u64>(), end_str.parse::<u64>())
    {
        return start <= end;
    }
    false
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum StreamValidator {
    StrongEtag(String),
    LastModified(String),
    LengthOnly,
}

impl StreamValidator {
    /// Rejects weak or unquoted ETags because RFC 9110 forbids byte-range splicing across weak validators.
    pub(crate) fn from_headers(headers: &HeaderMap) -> Result<Self, ()> {
        if let Some(etag) = headers.get(ETAG) {
            let raw = etag.to_str().map_err(|_| ())?.trim();
            if raw.len() < 2
                || raw.len() > MAX_SAFE_HEADER_BYTES
                || raw.bytes().any(|b| b.is_ascii_control())
                || raw.starts_with("W/")
                || raw.starts_with("w/")
                || !raw.starts_with('"')
                || !raw.ends_with('"')
            {
                return Err(());
            }
            return Ok(Self::StrongEtag(raw.to_owned()));
        }
        if let Some(lm) = headers.get(LAST_MODIFIED) {
            let raw = lm.to_str().map_err(|_| ())?.trim();
            if !raw.is_empty()
                && raw.len() <= MAX_SAFE_HEADER_BYTES
                && !raw.bytes().any(|b| b.is_ascii_control())
            {
                return Ok(Self::LastModified(raw.to_owned()));
            }
        }
        Ok(Self::LengthOnly)
    }

    pub(crate) fn if_range_value(&self) -> Option<&str> {
        match self {
            Self::StrongEtag(val) | Self::LastModified(val) => Some(val.as_str()),
            Self::LengthOnly => None,
        }
    }
}

/// Pure bounded LRU block store keyed by `block_index = byte_offset / block_size`.
pub(crate) struct BlockLruCache {
    block_size: usize,
    max_bytes: usize,
    blocks: HashMap<u64, (Arc<[u8]>, u64)>,
    lru_order: VecDeque<(u64, u64)>,
    seq: u64,
    cached_bytes: usize,
}

impl BlockLruCache {
    pub(crate) fn new(block_size: usize, max_bytes: usize) -> Self {
        assert!(block_size > 0, "block_size must be non-zero");
        Self {
            block_size,
            max_bytes,
            blocks: HashMap::new(),
            lru_order: VecDeque::new(),
            seq: 0,
            cached_bytes: 0,
        }
    }

    pub(crate) fn block_size(&self) -> usize {
        self.block_size
    }

    #[cfg(test)]
    pub(crate) fn cached_bytes(&self) -> usize {
        self.cached_bytes
    }

    pub(crate) fn get(&mut self, block_index: u64) -> Option<Arc<[u8]>> {
        let entry = self.blocks.get_mut(&block_index)?;
        self.seq = self.seq.wrapping_add(1);
        entry.1 = self.seq;
        let data = Arc::clone(&entry.0);
        self.lru_order.push_back((block_index, self.seq));
        self.compact_if_needed();
        Some(data)
    }

    pub(crate) fn insert(&mut self, block_index: u64, data: Arc<[u8]>) -> u64 {
        let len = data.len();
        if len == 0 || len > self.max_bytes {
            return 0;
        }
        if let Some((old, _)) = self.blocks.remove(&block_index) {
            self.cached_bytes = self.cached_bytes.saturating_sub(old.len());
        }
        let mut evictions = 0u64;
        while self.cached_bytes.saturating_add(len) > self.max_bytes {
            let Some((candidate_idx, candidate_seq)) = self.lru_order.pop_front() else {
                // Fallback if queue was empty (should not occur while cached_bytes > 0).
                if let Some(&any_key) = self.blocks.keys().next()
                    && let Some((old, _)) = self.blocks.remove(&any_key)
                {
                    self.cached_bytes = self.cached_bytes.saturating_sub(old.len());
                    evictions += 1;
                    continue;
                }
                break;
            };
            let is_live = self
                .blocks
                .get(&candidate_idx)
                .is_some_and(|(_, current_seq)| *current_seq == candidate_seq);
            if is_live && let Some((old, _)) = self.blocks.remove(&candidate_idx) {
                self.cached_bytes = self.cached_bytes.saturating_sub(old.len());
                evictions += 1;
            }
        }
        self.seq = self.seq.wrapping_add(1);
        self.blocks.insert(block_index, (data, self.seq));
        self.lru_order.push_back((block_index, self.seq));
        self.cached_bytes = self.cached_bytes.saturating_add(len);
        self.compact_if_needed();
        evictions
    }

    pub(crate) fn clear(&mut self) {
        self.blocks.clear();
        self.lru_order.clear();
        self.cached_bytes = 0;
    }

    /// Plans a coalesced byte range `[start, end_inclusive]` starting at `start_block`,
    /// stopping at EOF, `max_coalesce_blocks`, or the first already-cached block.
    pub(crate) fn plan_coalesced_window(
        &self,
        start_block: u64,
        total_len: u64,
        max_coalesce_blocks: usize,
    ) -> Option<(u64, u64, usize)> {
        let bs = self.block_size as u64;
        let start_byte = start_block.checked_mul(bs)?;
        if start_byte >= total_len {
            return None;
        }
        let max_blocks = max_coalesce_blocks.max(1);
        let mut blocks = 1usize;
        while blocks < max_blocks {
            let next_block = start_block + blocks as u64;
            let Some(next_start) = next_block.checked_mul(bs) else {
                break;
            };
            if next_start >= total_len || self.blocks.contains_key(&next_block) {
                break;
            }
            blocks += 1;
        }
        let end_exclusive = start_byte
            .saturating_add((blocks as u64).saturating_mul(bs))
            .min(total_len);
        Some((start_byte, end_exclusive - 1, blocks))
    }

    fn compact_if_needed(&mut self) {
        let threshold = self.blocks.len().saturating_mul(4).max(64);
        if self.lru_order.len() <= threshold {
            return;
        }
        let mut live: Vec<(u64, u64)> = self
            .blocks
            .iter()
            .map(|(&idx, &(_, seq))| (idx, seq))
            .collect();
        live.sort_unstable_by_key(|&(_, seq)| seq);
        self.lru_order = VecDeque::from(live);
    }
}

/// Only on-demand direct HTTP(S) media streams qualify; live radio, local files, unresolved
/// webpage targets handed to `ytdl_hook` (YouTube/SoundCloud), HLS/DASH manifests, and
/// already-proxied loopback routes are skipped.
pub(crate) fn is_eligible_for_range_cache(
    url: &str,
    source_context: MediaSourceContext,
    enabled: bool,
) -> bool {
    if !enabled || source_context != MediaSourceContext::OnDemand {
        return false;
    }
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let normalized = host.trim_end_matches('.').to_ascii_lowercase();
    if normalized == "youtu.be"
        || normalized == "youtube.com"
        || normalized.ends_with(".youtube.com")
        || normalized == "soundcloud.com"
        || normalized.ends_with(".soundcloud.com")
        || normalized == "manifest.googlevideo.com"
        || normalized.ends_with(".manifest.googlevideo.com")
    {
        return false;
    }
    let path_lower = parsed.path().to_ascii_lowercase();
    if path_lower.contains("/api/manifest/")
        || path_lower.ends_with(".m3u8")
        || path_lower.ends_with(".mpd")
        || path_lower.ends_with(".m3u")
        || path_lower.ends_with(".pls")
        || path_lower.ends_with(".f4m")
        || path_lower.ends_with(".ism")
        || path_lower.ends_with(".ism/manifest")
    {
        return false;
    }
    if let Some(query) = parsed.query() {
        let query_lower = query.to_ascii_lowercase();
        if query_lower.contains("mpegurl") || query_lower.contains("dash+xml") {
            return false;
        }
    }
    if matches!(normalized.as_str(), "127.0.0.1" | "::1" | "[::1]")
        && parsed.path().starts_with("/stream/")
    {
        return false;
    }
    true
}
