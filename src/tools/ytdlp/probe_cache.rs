//! Disk-backed probe cache for `yt-dlp --version` and `--js-runtimes` support.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::{UpdateLock, file_stamp, load_state, save_state, tools_dir};

fn try_lock_state() -> Option<UpdateLock> {
    let dir = tools_dir()?;
    let _ = crate::util::safe_fs::ensure_private_dir(&dir);
    UpdateLock::try_acquire(&dir)
}

/// Upper bound on probe-cache entries (override + managed + system is 3; a few
/// spares for paths that moved).
const PROBE_CACHE_MAX: usize = 8;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProbeEntry {
    pub path: String,
    pub mtime_unix: u64,
    pub len: u64,
    pub version: String,
    #[serde(default)]
    pub supports_js_runtimes: Option<bool>,
}

/// Probe `<path> --version` and `--help` (for `--js-runtimes`) in parallel on cache miss,
/// reusing the `(path, mtime, len)` cache in `ytdlp.json` with a single atomic write.
pub(crate) async fn cached_probe_full(path: &Path) -> Option<(String, Option<bool>)> {
    let path_str = path.to_string_lossy().into_owned();
    let stamp = file_stamp(path);

    if let Some((mtime, len)) = stamp {
        let state = load_state();
        if let Some(hit) = state
            .probe_cache
            .iter()
            .find(|e| e.path == path_str && e.mtime_unix == mtime && e.len == len)
        {
            if hit.supports_js_runtimes.is_some() {
                return Some((hit.version.clone(), hit.supports_js_runtimes));
            }
            let js = super::super::probe_js_runtimes_option(&path_str).await;
            if let Some(supported) = js {
                store_probe_entry(&path_str, mtime, len, &hit.version, Some(supported));
            }
            return Some((hit.version.clone(), js));
        }
    }

    let (version, supports_js_runtimes) = tokio::join!(
        super::super::probe_version(&path_str),
        super::super::probe_js_runtimes_option(&path_str),
    );
    let version = version?;

    if let Some((mtime, len)) = stamp {
        store_probe_entry(&path_str, mtime, len, &version, supports_js_runtimes);
    }
    Some((version, supports_js_runtimes))
}

fn store_probe_entry(
    path_str: &str,
    mtime: u64,
    len: u64,
    version: &str,
    supports_js_runtimes: Option<bool>,
) {
    if crate::persist::persistence_access().is_read_only() {
        return;
    }
    let Some(_lock) = try_lock_state() else {
        return;
    };
    let mut state = load_state();
    let existing_js = state
        .probe_cache
        .iter()
        .find(|e| e.path == path_str && e.mtime_unix == mtime && e.len == len)
        .and_then(|e| e.supports_js_runtimes);
    state.probe_cache.retain(|e| e.path != path_str);
    state.probe_cache.push(ProbeEntry {
        path: path_str.to_owned(),
        mtime_unix: mtime,
        len,
        version: version.to_owned(),
        supports_js_runtimes: supports_js_runtimes.or(existing_js),
    });
    if state.probe_cache.len() > PROBE_CACHE_MAX {
        let excess = state.probe_cache.len() - PROBE_CACHE_MAX;
        state.probe_cache.drain(..excess);
    }
    save_state(&state);
}

/// Synchronously read a cached `(version, supports_js_runtimes)` probe entry from `ytdlp.json`
/// without spawning any subprocesses. Returns `None` on cache miss or binary metadata mismatch.
pub(crate) fn lookup_cached_probe(path: &Path) -> Option<(String, Option<bool>)> {
    let (mtime, len) = file_stamp(path)?;
    let path_str = path.to_string_lossy();
    let state = load_state();
    state
        .probe_cache
        .iter()
        .find(|e| e.path == path_str && e.mtime_unix == mtime && e.len == len)
        .map(|hit| (hit.version.clone(), hit.supports_js_runtimes))
}

/// Probe `<path> --version`, reusing the `(path, mtime, len)` cache in `ytdlp.json`.
pub(crate) async fn cached_probe(path: &Path) -> Option<String> {
    cached_probe_full(path).await.map(|(version, _)| version)
}

/// Probe `<path> --help` for `--js-runtimes`, reusing the `(path, mtime, len)` probe cache so
/// warm startups spawn zero yt-dlp subprocesses. Failed/timed-out probes are treated as
/// unsupported for this run without persisting a negative cache entry.
pub(crate) async fn cached_js_runtimes_support(path: &Path) -> bool {
    let path_str = path.to_string_lossy().into_owned();
    let stamp = file_stamp(path);

    if let Some((mtime, len)) = stamp {
        let state = load_state();
        if let Some(supported) = state
            .probe_cache
            .iter()
            .find(|e| e.path == path_str && e.mtime_unix == mtime && e.len == len)
            .and_then(|e| e.supports_js_runtimes)
        {
            return supported;
        }
    }

    let Some(supported) = super::super::probe_js_runtimes_option(&path_str).await else {
        return false;
    };

    if let Some((mtime, len)) = stamp
        && !crate::persist::persistence_access().is_read_only()
        && let Some(_lock) = try_lock_state()
    {
        let mut state = load_state();
        if let Some(entry) = state
            .probe_cache
            .iter_mut()
            .find(|e| e.path == path_str && e.mtime_unix == mtime && e.len == len)
            && entry.supports_js_runtimes != Some(supported)
        {
            entry.supports_js_runtimes = Some(supported);
            save_state(&state);
        }
    }
    supported
}
