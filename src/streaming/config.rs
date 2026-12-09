use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum StreamingMode {
    Focused,
    #[default]
    Balanced,
    Discovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum CuratingMode {
    YtNative,
    #[default]
    DjGem,
}

impl CuratingMode {
    pub const CYCLE: [CuratingMode; 2] = [CuratingMode::YtNative, CuratingMode::DjGem];

    pub fn label(self) -> &'static str {
        match self {
            CuratingMode::YtNative => crate::t!("YT Native", "YT 기본", "YT標準"),
            CuratingMode::DjGem => crate::t!("DJ Gem", "DJ Gem", "DJ Gem"),
        }
    }

    pub fn cycled(self, forward: bool) -> Self {
        let i = Self::CYCLE.iter().position(|&m| m == self).unwrap_or(1);
        let n = Self::CYCLE.len();
        let j = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        Self::CYCLE[j]
    }

    pub fn uses_ai(self) -> bool {
        matches!(self, CuratingMode::DjGem)
    }

    pub fn from_ai(enabled: bool) -> Self {
        if enabled {
            CuratingMode::DjGem
        } else {
            CuratingMode::YtNative
        }
    }
}

impl StreamingMode {
    pub const CYCLE: [StreamingMode; 3] = [
        StreamingMode::Focused,
        StreamingMode::Balanced,
        StreamingMode::Discovery,
    ];

    pub fn label(self) -> &'static str {
        match self {
            StreamingMode::Focused => crate::t!("Focused", "집중", "集中"),
            StreamingMode::Balanced => crate::t!("Balanced", "균형", "バランス"),
            StreamingMode::Discovery => crate::t!("Discovery", "발견", "発見"),
        }
    }

    pub fn cycled(self, forward: bool) -> Self {
        let i = Self::CYCLE.iter().position(|&m| m == self).unwrap_or(1);
        let n = Self::CYCLE.len();
        let j = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        Self::CYCLE[j]
    }

    pub fn mmr_lambda(self) -> f32 {
        match self {
            StreamingMode::Focused => 0.70,
            StreamingMode::Balanced => 0.60,
            StreamingMode::Discovery => 0.50,
        }
    }

    pub fn temperature(self) -> f32 {
        match self {
            StreamingMode::Focused => 0.35,
            StreamingMode::Balanced => 0.50,
            StreamingMode::Discovery => 0.65,
        }
    }

    pub fn artist_gap(self) -> usize {
        match self {
            StreamingMode::Focused => 7,
            StreamingMode::Balanced => 8,
            StreamingMode::Discovery => 10,
        }
    }

    pub fn profile(self, base: &StreamingConfig) -> ModeProfile {
        match self {
            StreamingMode::Focused => ModeProfile {
                weights: ScoreWeights {
                    cooccurrence: 0.50,
                    seed_affinity: 0.32,
                    novelty: 0.04,
                    ytm_continuation: 0.22,
                    completion: 0.08,
                    music_tier: 0.18,
                    dislike_penalty: 0.55,
                },
                mmr_lambda: 0.78,
                temperature: 0.25,
                artist_gap: 4,
                album_gap: 4,
                sample_top_k: 20,
                history_block_horizon: 40,
                allow_old_liked_repeats: true,
                source_mix: SourceMix::focused(),
                version_policy: VersionPolicy::StrictCanonical,
                gate_min_pool: 3,
                ai_recipe: AiSlotRecipe {
                    familiar_min: 6,
                    bridge_min: 1,
                    discovery_min: 0,
                    familiar_max: 8,
                    discovery_max: 1,
                    max_same_artist: 2,
                },
                ai_always_call: false,
                profile_version: 1,
            },
            StreamingMode::Balanced => ModeProfile {
                weights: base.weights.clone(),
                mmr_lambda: self.mmr_lambda(),
                temperature: self.temperature(),
                artist_gap: self.artist_gap(),
                album_gap: base.album_gap,
                sample_top_k: base.sample_top_k,
                history_block_horizon: 140,
                allow_old_liked_repeats: false,
                source_mix: SourceMix::balanced(),
                version_policy: VersionPolicy::Normal,
                gate_min_pool: 6,
                ai_recipe: AiSlotRecipe {
                    familiar_min: 2,
                    bridge_min: 3,
                    discovery_min: 2,
                    familiar_max: 5,
                    discovery_max: 4,
                    max_same_artist: 1,
                },
                ai_always_call: false,
                profile_version: 1,
            },
            StreamingMode::Discovery => ModeProfile {
                weights: ScoreWeights {
                    cooccurrence: 0.22,
                    seed_affinity: 0.12,
                    novelty: 0.38,
                    ytm_continuation: 0.07,
                    completion: 0.04,
                    music_tier: 0.08,
                    dislike_penalty: 0.35,
                },
                mmr_lambda: 0.42,
                temperature: 0.90,
                artist_gap: 11,
                album_gap: 7,
                sample_top_k: 70,
                history_block_horizon: 320,
                allow_old_liked_repeats: false,
                source_mix: SourceMix::discovery(),
                version_policy: VersionPolicy::AllowDeepCuts,
                gate_min_pool: 10,
                ai_recipe: AiSlotRecipe {
                    familiar_min: 0,
                    bridge_min: 2,
                    discovery_min: 5,
                    familiar_max: 1,
                    discovery_max: 8,
                    max_same_artist: 1,
                },
                ai_always_call: true,
                profile_version: 1,
            },
        }
    }
}

#[derive(Debug, Clone)]
pub struct ModeProfile {
    pub weights: ScoreWeights,
    pub mmr_lambda: f32,
    pub temperature: f32,
    pub artist_gap: usize,
    pub album_gap: usize,
    pub sample_top_k: usize,
    pub history_block_horizon: usize,
    pub allow_old_liked_repeats: bool,
    pub source_mix: SourceMix,
    pub version_policy: VersionPolicy,
    pub gate_min_pool: usize,
    pub ai_recipe: AiSlotRecipe,
    pub ai_always_call: bool,
    pub profile_version: u32,
}

#[derive(Debug, Clone, Copy)]
pub struct SourceMix {
    pub watch_playlist: f32,
    pub artist_top: f32,
    pub mood_playlist: f32,
    pub ytdlp_streaming: f32,
    pub history_cooc: f32,
    pub liked_neighbor: f32,
}

impl SourceMix {
    pub fn focused() -> Self {
        Self {
            watch_playlist: 1.20,
            artist_top: 1.15,
            mood_playlist: 0.80,
            ytdlp_streaming: 0.85,
            history_cooc: 1.05,
            liked_neighbor: 1.10,
        }
    }

    pub fn balanced() -> Self {
        Self {
            watch_playlist: 1.0,
            artist_top: 1.0,
            mood_playlist: 1.0,
            ytdlp_streaming: 1.0,
            history_cooc: 1.0,
            liked_neighbor: 1.0,
        }
    }

    pub fn discovery() -> Self {
        Self {
            watch_playlist: 0.85,
            artist_top: 0.80,
            mood_playlist: 1.20,
            ytdlp_streaming: 1.15,
            history_cooc: 1.10,
            liked_neighbor: 0.95,
        }
    }

    pub fn prior(self, source: super::candidate::CandidateSource) -> f32 {
        match source {
            super::candidate::CandidateSource::WatchPlaylist => self.watch_playlist,
            super::candidate::CandidateSource::ArtistTop => self.artist_top,
            super::candidate::CandidateSource::MoodPlaylist => self.mood_playlist,
            super::candidate::CandidateSource::YtdlpStreaming => self.ytdlp_streaming,
            super::candidate::CandidateSource::HistoryCooc => self.history_cooc,
            super::candidate::CandidateSource::LikedNeighbor => self.liked_neighbor,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionPolicy {
    StrictCanonical,
    Normal,
    AllowDeepCuts,
}

#[derive(Debug, Clone, Copy)]
pub struct AiSlotRecipe {
    pub familiar_min: usize,
    pub bridge_min: usize,
    pub discovery_min: usize,
    pub familiar_max: usize,
    pub discovery_max: usize,
    pub max_same_artist: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ScoreWeights {
    pub cooccurrence: f32,
    pub seed_affinity: f32,
    pub novelty: f32,
    pub ytm_continuation: f32,
    pub completion: f32,
    /// Applied to raw [0, 1] tier rather than batch-normalized.
    pub music_tier: f32,
    pub dislike_penalty: f32,
}

impl Default for ScoreWeights {
    fn default() -> Self {
        Self {
            cooccurrence: 0.40,
            seed_affinity: 0.25,
            novelty: 0.15,
            ytm_continuation: 0.15,
            completion: 0.05,
            music_tier: 0.15,
            dislike_penalty: 0.40,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SimWeights {
    pub cooc: f32,
    pub artist: f32,
    pub album: f32,
}

impl Default for SimWeights {
    fn default() -> Self {
        Self {
            cooc: 0.60,
            artist: 0.30,
            album: 0.10,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CoocConfig {
    pub window: usize,
    /// SPPMI shift `k`: subtracts `ln(k)` from PMI (`1.0` = plain PPMI).
    pub sppmi_k: f32,
    pub reverse: f32,
    pub session_gap_min: i64,
    pub session_max: usize,
}

impl Default for CoocConfig {
    fn default() -> Self {
        Self {
            window: 8,
            sppmi_k: 1.0,
            reverse: 0.6,
            session_gap_min: 20,
            session_max: 10,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiRerankConfig {
    pub enabled: bool,
    pub shortlist: usize,
    pub picks: usize,
    pub smart_gate: bool,
    pub ambiguity_gap: f32,
}

impl Default for AiRerankConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            shortlist: 12,
            picks: 8,
            smart_gate: true,
            ambiguity_gap: 0.15,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MusicGateConfig {
    pub enabled: bool,
    pub gate_watch_playlist: bool,
    pub block_altered_versions: bool,
}

impl Default for MusicGateConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            gate_watch_playlist: true,
            block_altered_versions: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamingConfig {
    pub mode: StreamingMode,
    pub weights: ScoreWeights,
    pub sim_weights: SimWeights,
    pub album_gap: usize,
    pub sample_top_k: usize,
    pub recency_half_life_days: f32,
    pub min_duration_secs: u32,
    pub max_duration_secs: u32,
    pub cooc: CoocConfig,
    pub ai: AiRerankConfig,
    pub gate: MusicGateConfig,
    pub skip_non_music: Option<bool>,
}

impl StreamingConfig {
    pub fn effective_skip_non_music(&self) -> bool {
        self.skip_non_music.unwrap_or(false)
    }

    pub fn duration_out_of_bounds(&self, secs: u32) -> bool {
        secs < self.min_duration_secs || secs > self.max_duration_secs
    }
}

impl Default for StreamingConfig {
    fn default() -> Self {
        Self {
            mode: StreamingMode::Balanced,
            weights: ScoreWeights::default(),
            sim_weights: SimWeights::default(),
            album_gap: 5,
            sample_top_k: 40,
            recency_half_life_days: 46.0,
            min_duration_secs: 30,
            max_duration_secs: 15 * 60,
            cooc: CoocConfig::default(),
            ai: AiRerankConfig::default(),
            gate: MusicGateConfig::default(),
            skip_non_music: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curating_mode_bridges_the_ai_flag() {
        assert_eq!(CuratingMode::default(), CuratingMode::DjGem);
        assert!(AiRerankConfig::default().enabled);
        assert!(CuratingMode::DjGem.uses_ai());
        assert!(!CuratingMode::YtNative.uses_ai());
        assert_eq!(CuratingMode::from_ai(true), CuratingMode::DjGem);
        assert_eq!(CuratingMode::from_ai(false), CuratingMode::YtNative);
        for m in CuratingMode::CYCLE {
            assert_eq!(CuratingMode::from_ai(m.uses_ai()), m);
        }
        assert_eq!(CuratingMode::YtNative.cycled(true), CuratingMode::DjGem);
        assert_eq!(CuratingMode::DjGem.cycled(true), CuratingMode::YtNative);
        assert_eq!(CuratingMode::YtNative.cycled(false), CuratingMode::DjGem);
    }

    #[test]
    fn mode_params_are_ordered_by_adventurousness() {
        assert!(StreamingMode::Focused.mmr_lambda() > StreamingMode::Discovery.mmr_lambda());
        assert!(StreamingMode::Focused.temperature() < StreamingMode::Discovery.temperature());
        assert!(StreamingMode::Focused.artist_gap() < StreamingMode::Discovery.artist_gap());
    }
}
