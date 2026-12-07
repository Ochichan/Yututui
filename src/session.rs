//! Small last-session cache: UI mode and queue snapshots restored on the next launch.
//!
//! Track/station history still lives in the library. This cache stores the session-shaped
//! state that history cannot reconstruct: the active mode plus the queue order/cursor for
//! normal and dedicated Radio mode. Because it is transient playback state, an app/schema
//! version mismatch discards it instead of trying to reinterpret stale queue entries.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::queue::QueueSnapshot;
use crate::util::safe_fs;

const SESSION_CACHE_FILE: &str = "session.json";
const SESSION_SCHEMA_VERSION: u32 = 2;
const SESSION_CACHE_MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LastMode {
    #[default]
    Normal,
    Radio,
    Local,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionCache {
    pub schema_version: u32,
    pub app_version: String,
    pub last_mode: LastMode,
    pub normal_queue: Option<QueueSnapshot>,
    pub radio_queue: Option<QueueSnapshot>,
    pub local_queue: Option<QueueSnapshot>,
}

impl Default for SessionCache {
    fn default() -> Self {
        Self {
            schema_version: SESSION_SCHEMA_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            last_mode: LastMode::Normal,
            normal_queue: None,
            radio_queue: None,
            local_queue: None,
        }
    }
}

impl SessionCache {
    pub(crate) fn preflight_persistence_recovery()
    -> Result<(), crate::persist::StartupRecoveryError> {
        let Some(path) = session_cache_path() else {
            return Ok(());
        };
        crate::persist::preflight_journal_recovery::<Self>(
            crate::persist::StoreKind::Session,
            &path,
            SESSION_CACHE_MAX_BYTES,
        )
    }

    pub fn from_last_mode(last_mode: LastMode) -> Self {
        Self {
            last_mode,
            ..Self::default()
        }
    }

    pub fn from_radio_mode(radio_mode: bool) -> Self {
        Self::from_last_mode(if radio_mode {
            LastMode::Radio
        } else {
            LastMode::Normal
        })
    }

    pub fn was_radio_mode(&self) -> bool {
        self.last_mode == LastMode::Radio
    }

    pub fn was_local_mode(&self) -> bool {
        self.last_mode == LastMode::Local
    }

    pub fn active_queue(&self) -> Option<&QueueSnapshot> {
        match self.last_mode {
            LastMode::Normal => self.normal_queue.as_ref(),
            LastMode::Radio => self.radio_queue.as_ref(),
            LastMode::Local => self.local_queue.as_ref(),
        }
        .filter(|snapshot| !snapshot.is_empty())
    }

    pub fn load() -> Self {
        let Some(path) = session_cache_path() else {
            return Self::default();
        };
        Self::load_from_path(&path)
    }

    pub fn save(&self) -> std::io::Result<()> {
        crate::persist::ensure_persistence_writes_allowed()?;
        let Some(path) = session_cache_path() else {
            return Ok(());
        };
        self.save_to_path(&path)
    }

    pub fn clear() -> std::io::Result<bool> {
        crate::persist::ensure_persistence_writes_allowed()?;
        let Some(path) = session_cache_path() else {
            return Ok(false);
        };
        crate::persist::remove_store_file(&path)
    }

    fn load_from_path(path: &Path) -> Self {
        // A corrupt/duplicated/synced multi-GB session.json is set aside (never slurped into
        // memory at startup), mirroring the size-capped config load; the queue snapshot it
        // holds is itself capped on restore.
        let cache = crate::persist::load_with_journal_recovery(
            crate::persist::StoreKind::Session,
            path,
            SESSION_CACHE_MAX_BYTES,
            || safe_fs::load_json_or_default_limited::<SessionCache>(path, SESSION_CACHE_MAX_BYTES),
        );
        if cache.schema_version != SESSION_SCHEMA_VERSION
            || cache.app_version != env!("CARGO_PKG_VERSION")
        {
            tracing::info!(
                schema = cache.schema_version,
                app_version = %cache.app_version,
                "discarding stale session cache"
            );
            return Self::default();
        }
        cache
    }

    fn save_to_path(&self, path: &Path) -> std::io::Result<()> {
        crate::persist::write_store_json(path, self)
    }
}

/// Whether starting the daemon with `--resume` can restore a playable row.
///
/// The desktop companion needs this while the core is offline, so it cannot ask the remote
/// owner. Keep the predicate in lockstep with `DaemonEngine::restore_last_session`: prefer the
/// active queue snapshot, then use the persisted history for the last normal/radio mode. Local
/// mode has no history fallback.
pub fn resume_available() -> bool {
    let cache = SessionCache::load();
    if cache.active_queue().is_some() {
        return true;
    }
    resume_available_from(&cache, &crate::library::Library::load())
}

fn resume_available_from(cache: &SessionCache, library: &crate::library::Library) -> bool {
    if cache.active_queue().is_some() {
        return true;
    }
    match cache.last_mode {
        LastMode::Normal => !library.history.is_empty(),
        LastMode::Radio => !library.radios.is_empty(),
        LastMode::Local => false,
    }
}

pub(crate) fn session_cache_path() -> Option<PathBuf> {
    crate::paths::cache_dir().map(|d| d.join(SESSION_CACHE_FILE))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Song;

    fn snapshot(id: &str) -> QueueSnapshot {
        QueueSnapshot {
            songs: vec![Song::remote(id, format!("title-{id}"), "artist", "3:00")],
            order: vec![0],
            cursor: 0,
            shuffle: false,
            repeat: crate::queue::Repeat::Off,
        }
    }

    #[test]
    fn from_radio_mode_records_last_mode() {
        assert_eq!(
            SessionCache::from_radio_mode(false).last_mode,
            LastMode::Normal
        );
        assert_eq!(
            SessionCache::from_radio_mode(true).last_mode,
            LastMode::Radio
        );
        assert!(SessionCache::from_radio_mode(true).was_radio_mode());
    }

    #[test]
    fn resume_availability_matches_daemon_restore_sources() {
        let mut library = crate::library::Library::default();
        let normal = SessionCache::from_last_mode(LastMode::Normal);
        assert!(!resume_available_from(&normal, &library));

        library
            .history
            .push_back(Song::remote("history", "History", "Artist", "3:00"));
        assert!(resume_available_from(&normal, &library));

        let mut radio = SessionCache::from_last_mode(LastMode::Radio);
        assert!(!resume_available_from(&radio, &library));
        library
            .radios
            .push_back(Song::remote("radio", "Station", "Country", "LIVE"));
        assert!(resume_available_from(&radio, &library));

        let local = SessionCache::from_last_mode(LastMode::Local);
        assert!(!resume_available_from(&local, &library));

        radio.radio_queue = Some(snapshot("queued"));
        assert!(resume_available_from(
            &radio,
            &crate::library::Library::default()
        ));
    }

    #[test]
    fn stale_schema_or_app_version_discards_transient_cache() {
        let path =
            std::env::temp_dir().join(format!("yututui-session-stale-{}", std::process::id()));
        std::fs::write(
            &path,
            r#"{"schema_version":1,"app_version":"0.0.0","last_mode":"radio"}"#,
        )
        .unwrap();

        assert_eq!(
            SessionCache::load_from_path(&path).last_mode,
            LastMode::Normal
        );
        let _ = std::fs::remove_file(&path);
    }
}
