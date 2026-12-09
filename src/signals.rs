use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::util::safe_fs;

const TRACKS_MAX: usize = 5000;
const SIGNALS_MAX_BYTES: u64 = 32 * 1024 * 1024;
const PLAY_LOG_MAX: usize = 4000;
const ARTIST_WEIGHT_ENTRIES_MAX: usize = 5000;
const COMPLETE_FRAC: f32 = 0.90;

pub const STRONG_SKIP_FRAC: f32 = 0.10;
const MODERATE_SKIP_FRAC: f32 = 0.40;
const WEAK_SKIP_FRAC: f32 = 0.75;

const ARTIST_WEIGHT_MIN: f32 = -2.0;
const ARTIST_WEIGHT_MAX: f32 = 2.0;

const LIKE_DELTA: f32 = 0.30;
const FULL_PLAY_DELTA: f32 = 0.05;
const DISLIKE_DELTA: f32 = 0.60;
const SKIP_STRONG_DELTA: f32 = 0.30;
const SKIP_MODERATE_DELTA: f32 = 0.15;
const SKIP_WEAK_DELTA: f32 = 0.05;

#[derive(Debug, Default, Serialize, Deserialize, Clone)]
#[serde(default)]
struct TrackSignals {
    play_count: u32,
    completed_count: u32,
    skip_count: u32,
    last_played_at: i64,
    last_completion: f32,
    disliked: bool,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Signals {
    tracks: HashMap<String, TrackSignals>,
    artist_weight: HashMap<String, f32>,
    /// Play sequence with repeats for co-occurrence; excludes insta-skips.
    play_log: VecDeque<(String, i64)>,
    #[serde(skip)]
    play_log_generation: u64,
}

impl Signals {
    pub(crate) fn preflight_persistence_recovery()
    -> Result<(), crate::persist::StartupRecoveryError> {
        let Some(path) = signals_path() else {
            return Ok(());
        };
        crate::persist::preflight_journal_recovery::<Self>(
            crate::persist::StoreKind::Signals,
            &path,
            SIGNALS_MAX_BYTES,
        )
    }

    pub fn load() -> Self {
        let Some(path) = signals_path() else {
            return Signals::default();
        };
        let mut sig = crate::persist::load_with_journal_recovery(
            crate::persist::StoreKind::Signals,
            &path,
            SIGNALS_MAX_BYTES,
            || safe_fs::load_json_or_default_limited::<Signals>(&path, SIGNALS_MAX_BYTES),
        );
        sig.enforce_caps();
        sig
    }

    pub fn save(&self) -> std::io::Result<()> {
        crate::persist::ensure_persistence_writes_allowed()?;
        let Some(path) = signals_path() else {
            return Ok(());
        };
        crate::persist::write_store_json(&path, self)
    }

    pub fn is_disliked(&self, video_id: &str) -> bool {
        self.tracks.get(video_id).is_some_and(|t| t.disliked)
    }

    pub fn play_log(&self) -> &VecDeque<(String, i64)> {
        &self.play_log
    }

    pub fn play_log_generation(&self) -> u64 {
        self.play_log_generation
    }

    pub fn artist_weight(&self, artist_key: &str) -> f32 {
        self.artist_weight.get(artist_key).copied().unwrap_or(0.0)
    }

    pub fn play_count(&self, video_id: &str) -> u32 {
        self.tracks.get(video_id).map_or(0, |t| t.play_count)
    }

    pub fn last_played_at(&self, video_id: &str) -> Option<i64> {
        self.tracks.get(video_id).map(|t| t.last_played_at)
    }

    pub fn completion_rate(&self, video_id: &str) -> f32 {
        match self.tracks.get(video_id) {
            Some(t) if t.play_count > 0 => t.completed_count as f32 / t.play_count as f32,
            _ => 0.0,
        }
    }

    pub fn record_play(&mut self, video_id: &str, artist_key: &str, completion: f32, now: i64) {
        let completion = completion.clamp(0.0, 1.0);
        let entry = self.tracks.entry(video_id.to_owned()).or_default();
        entry.play_count = entry.play_count.saturating_add(1);
        entry.last_played_at = now;
        entry.last_completion = completion;
        if completion >= COMPLETE_FRAC {
            entry.completed_count = entry.completed_count.saturating_add(1);
            self.bump_artist(artist_key, FULL_PLAY_DELTA);
        }
        self.push_play_log(video_id, now);
        self.enforce_caps();
    }

    pub fn record_skip(
        &mut self,
        video_id: &str,
        artist_key: &str,
        completion: f32,
        now: i64,
        feedback_scale: f32,
    ) {
        let completion = completion.clamp(0.0, 1.0);
        let entry = self.tracks.entry(video_id.to_owned()).or_default();
        entry.play_count = entry.play_count.saturating_add(1);
        entry.skip_count = entry.skip_count.saturating_add(1);
        entry.last_played_at = now;
        entry.last_completion = completion;
        if completion >= STRONG_SKIP_FRAC {
            self.push_play_log(video_id, now);
        }
        let penalty = skip_penalty(completion);
        if penalty > 0.0 {
            self.bump_artist(artist_key, -penalty * feedback_scale.clamp(0.0, 1.0));
        }
        self.enforce_caps();
    }

    pub fn record_like(&mut self, video_id: &str, artist_key: &str, liked: bool, now: i64) {
        let entry = self.tracks.entry(video_id.to_owned()).or_default();
        entry.last_played_at = now;
        self.bump_artist(artist_key, if liked { LIKE_DELTA } else { -LIKE_DELTA });
        self.enforce_caps();
    }

    pub fn toggle_dislike(&mut self, video_id: &str, artist_key: &str, now: i64) -> bool {
        let entry = self.tracks.entry(video_id.to_owned()).or_default();
        entry.disliked = !entry.disliked;
        entry.last_played_at = now;
        let disliked = entry.disliked;
        self.bump_artist(
            artist_key,
            if disliked {
                -DISLIKE_DELTA
            } else {
                DISLIKE_DELTA
            },
        );
        self.enforce_caps();
        disliked
    }

    fn push_play_log(&mut self, video_id: &str, now: i64) {
        self.play_log.push_back((video_id.to_owned(), now));
        while self.play_log.len() > PLAY_LOG_MAX {
            self.play_log.pop_front();
        }
        self.play_log_generation = self.play_log_generation.wrapping_add(1);
    }

    fn bump_artist(&mut self, artist_key: &str, delta: f32) {
        if artist_key.is_empty() {
            return;
        }
        let next = (self.artist_weight.get(artist_key).copied().unwrap_or(0.0) + delta)
            .clamp(ARTIST_WEIGHT_MIN, ARTIST_WEIGHT_MAX);
        if next == 0.0 {
            self.artist_weight.remove(artist_key);
        } else {
            self.artist_weight.insert(artist_key.to_owned(), next);
        }
    }

    fn enforce_caps(&mut self) {
        self.artist_weight.retain(|_, weight| *weight != 0.0);
        while self.play_log.len() > PLAY_LOG_MAX {
            self.play_log.pop_front();
        }
        if self.artist_weight.len() > ARTIST_WEIGHT_ENTRIES_MAX {
            let mut by_strength: Vec<(f32, String)> = self
                .artist_weight
                .iter()
                .map(|(k, w)| (w.abs(), k.clone()))
                .collect();
            by_strength.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
            let remove = self.artist_weight.len() - ARTIST_WEIGHT_ENTRIES_MAX;
            for (_, k) in by_strength.into_iter().take(remove) {
                self.artist_weight.remove(&k);
            }
        }
        if self.tracks.len() <= TRACKS_MAX {
            return;
        }
        let mut by_age: Vec<(bool, i64, String)> = self
            .tracks
            .iter()
            .map(|(k, v)| (v.disliked, v.last_played_at, k.clone()))
            .collect();
        // Sort (false, older) first so non-disliked oldest tracks evict before dislikes.
        by_age.sort_unstable_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
        let remove = self.tracks.len() - TRACKS_MAX;
        for (_, _, k) in by_age.into_iter().take(remove) {
            self.tracks.remove(&k);
        }
    }

    pub(crate) fn personal_state_legacy_signals(
        &self,
        catalog: &HashMap<String, crate::personal_state::PortableTrack>,
    ) -> crate::personal_state::legacy::LegacySignals {
        use crate::personal_state::legacy::{
            LegacyPlayEvent, LegacySignals, LegacyTrackSignal, stable_hash,
        };
        use crate::personal_state::{PortableTrack, PortableTrackKey};
        use std::collections::BTreeMap;

        let fallback = |video_id: &str| PortableTrack {
            key: PortableTrackKey::Catalog {
                provider: "youtube".to_owned(),
                exact_catalog_id: video_id.to_owned(),
            },
            title: String::new(),
            artist: String::new(),
            album: None,
            duration_secs: None,
            isrc: None,
        };
        let tracks = self
            .tracks
            .iter()
            .map(|(video_id, signal)| {
                let track = catalog
                    .get(video_id)
                    .cloned()
                    .unwrap_or_else(|| fallback(video_id));
                (
                    track.key.clone(),
                    LegacyTrackSignal {
                        track,
                        play_count: signal.play_count,
                        completed_count: signal.completed_count,
                        skip_count: signal.skip_count,
                        last_played_at: signal.last_played_at,
                        last_completion: signal.last_completion.clamp(0.0, 1.0),
                        disliked: signal.disliked,
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
        let mut occurrences = HashMap::<(String, i64), u32>::new();
        let play_log = self
            .play_log
            .iter()
            .map(|(video_id, played_at)| {
                let occurrence = occurrences
                    .entry((video_id.clone(), *played_at))
                    .or_default();
                *occurrence = occurrence.saturating_add(1);
                let track = catalog
                    .get(video_id)
                    .cloned()
                    .unwrap_or_else(|| fallback(video_id));
                LegacyPlayEvent {
                    event_id: format!(
                        "legacy-play-{}",
                        stable_hash(&format!("{video_id}\u{0}{played_at}\u{0}{occurrence}"))
                    ),
                    track,
                    played_at: *played_at,
                }
            })
            .collect();
        LegacySignals {
            tracks,
            artist_affinity: self
                .artist_weight
                .iter()
                .filter(|(_, weight)| **weight != 0.0)
                .map(|(key, weight)| (key.clone(), *weight))
                .collect(),
            play_log,
        }
    }

    pub(crate) fn from_personal_state_legacy(
        projection: crate::personal_state::legacy::LegacySignals,
    ) -> Self {
        let mut signals = Self {
            tracks: projection
                .tracks
                .into_values()
                .map(|signal| {
                    (
                        crate::personal_state::legacy::portable_track_to_song(signal.track)
                            .video_id,
                        TrackSignals {
                            play_count: signal.play_count,
                            completed_count: signal.completed_count.min(signal.play_count),
                            skip_count: signal.skip_count.min(signal.play_count),
                            last_played_at: signal.last_played_at,
                            last_completion: signal.last_completion.clamp(0.0, 1.0),
                            disliked: signal.disliked,
                        },
                    )
                })
                .collect(),
            artist_weight: projection
                .artist_affinity
                .into_iter()
                .filter(|(_, weight)| weight.is_finite() && *weight != 0.0)
                .map(|(key, weight)| (key, weight.clamp(ARTIST_WEIGHT_MIN, ARTIST_WEIGHT_MAX)))
                .collect(),
            play_log: projection
                .play_log
                .into_iter()
                .map(|event| {
                    (
                        crate::personal_state::legacy::portable_track_to_song(event.track).video_id,
                        event.played_at,
                    )
                })
                .collect(),
            play_log_generation: 0,
        };
        signals.enforce_caps();
        signals.play_log_generation = signals.play_log.len() as u64;
        signals
    }
}

fn skip_penalty(completion: f32) -> f32 {
    if completion < STRONG_SKIP_FRAC {
        SKIP_STRONG_DELTA
    } else if completion < MODERATE_SKIP_FRAC {
        SKIP_MODERATE_DELTA
    } else if completion < WEAK_SKIP_FRAC {
        SKIP_WEAK_DELTA
    } else {
        0.0
    }
}

pub fn normalize_artist(artist: &str) -> String {
    artist
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub(crate) fn signals_path() -> Option<PathBuf> {
    crate::paths::data_dir().map(|d| d.join("signals.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_are_capped_keeping_disliked() {
        let mut s = Signals::default();
        s.toggle_dislike("keep-disliked", "z", 1);
        for i in 0..(TRACKS_MAX + 10) {
            s.record_play(&format!("t{i}"), "x", 1.0, 1000 + i as i64);
        }
        assert_eq!(s.tracks.len(), TRACKS_MAX);
        assert!(s.is_disliked("keep-disliked"));
    }
}
