use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::streaming::StreamingMode;
use crate::util::safe_fs;

const STATION_MAX_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Explore {
    Tight,
    #[default]
    Balanced,
    Wide,
}

impl Explore {
    pub fn to_mode(self) -> StreamingMode {
        match self {
            Explore::Tight => StreamingMode::Focused,
            Explore::Balanced => StreamingMode::Balanced,
            Explore::Wide => StreamingMode::Discovery,
        }
    }

    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "tight" | "focused" | "narrow" | "close" | "similar" => Explore::Tight,
            "wide" | "discovery" | "adventurous" | "explore" | "broad" | "diverse" => Explore::Wide,
            _ => Explore::Balanced,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StationProfile {
    pub query: String,
    pub explore: Explore,
    #[serde(default)]
    pub avoid_artist_keys: Vec<String>,
}

impl StationProfile {
    pub fn from_intent(query: &str, explore: Option<&str>, avoid_artists: &[String]) -> Self {
        Self {
            query: query.trim().to_owned(),
            explore: explore.map(Explore::parse).unwrap_or_default(),
            avoid_artist_keys: normalize_keys(avoid_artists),
        }
    }

    /// Updates `avoid_artist_keys` only; does not alter `explore`.
    pub fn apply_feedback(&mut self, down_artists: &[String], boost_artists: &[String]) -> bool {
        let before = self.avoid_artist_keys.clone();
        for k in normalize_keys(down_artists) {
            if !self.avoid_artist_keys.contains(&k) {
                self.avoid_artist_keys.push(k);
            }
        }
        let boosted = normalize_keys(boost_artists);
        self.avoid_artist_keys.retain(|k| !boosted.contains(k));
        const AVOID_ARTIST_KEYS_MAX: usize = 200;
        if self.avoid_artist_keys.len() > AVOID_ARTIST_KEYS_MAX {
            let excess = self.avoid_artist_keys.len() - AVOID_ARTIST_KEYS_MAX;
            self.avoid_artist_keys.drain(..excess);
        }
        self.avoid_artist_keys != before
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StationStore {
    pub active: Option<StationProfile>,
}

impl StationStore {
    pub(crate) fn preflight_persistence_recovery()
    -> Result<(), crate::persist::StartupRecoveryError> {
        let Some(path) = station_path() else {
            return Ok(());
        };
        crate::persist::preflight_journal_recovery::<Self>(
            crate::persist::StoreKind::Station,
            &path,
            STATION_MAX_BYTES,
        )
    }

    pub fn load() -> Self {
        let Some(path) = station_path() else {
            return StationStore::default();
        };
        crate::persist::load_with_journal_recovery(
            crate::persist::StoreKind::Station,
            &path,
            STATION_MAX_BYTES,
            || safe_fs::load_json_or_default_limited::<StationStore>(&path, STATION_MAX_BYTES),
        )
    }

    pub fn save(&self) -> std::io::Result<()> {
        crate::persist::ensure_persistence_writes_allowed()?;
        let Some(path) = station_path() else {
            return Ok(());
        };
        crate::persist::write_store_json(&path, self)
    }

    pub fn avoid_artist_keys(&self) -> Vec<String> {
        self.active
            .as_ref()
            .map(|p| p.avoid_artist_keys.clone())
            .unwrap_or_default()
    }
}

fn normalize_keys(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for n in names {
        let key = crate::signals::normalize_artist(n);
        if !key.is_empty() && !out.contains(&key) {
            out.push(key);
        }
    }
    out
}

pub(crate) fn station_path() -> Option<PathBuf> {
    crate::paths::data_dir().map(|d| d.join("station.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explore_maps_to_engine_modes() {
        assert_eq!(Explore::Tight.to_mode(), StreamingMode::Focused);
        assert_eq!(Explore::Balanced.to_mode(), StreamingMode::Balanced);
        assert_eq!(Explore::Wide.to_mode(), StreamingMode::Discovery);
    }
}
