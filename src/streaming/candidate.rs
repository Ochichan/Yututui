use crate::api::Song;
use crate::signals;
use crate::streaming::canonical;

#[allow(dead_code, reason = "ArtistTop/MoodPlaylist not yet sourced")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CandidateSource {
    WatchPlaylist,
    ArtistTop,
    MoodPlaylist,
    YtdlpStreaming,
    HistoryCooc,
    LikedNeighbor,
}

impl CandidateSource {
    pub fn provenance_weight(self) -> f32 {
        match self {
            CandidateSource::WatchPlaylist => 1.00,
            CandidateSource::ArtistTop => 0.80,
            CandidateSource::MoodPlaylist => 0.65,
            CandidateSource::LikedNeighbor => 0.60,
            CandidateSource::HistoryCooc => 0.55,
            CandidateSource::YtdlpStreaming => 0.45,
        }
    }
}

/// Per-feature [0, 1] scores; `music_tier` is raw, the rest are batch min-max normalized.
#[derive(Debug, Clone, Default)]
pub struct FeatureScores {
    pub cooc: f32,
    pub seed_affinity: f32,
    pub novelty: f32,
    pub continuation: f32,
    pub completion: f32,
    pub music_tier: f32,
    /// Seed-to-candidate affinity only; excluded from `base_score`.
    pub transition: f32,
}

#[derive(Debug, Clone)]
pub struct Candidate {
    pub song: Song,
    pub source: CandidateSource,
    pub source_rank: usize,
    pub artist_key: String,
    pub canonical_key: String,
    pub album: Option<String>,
    pub duration_secs: Option<u32>,
    pub base_score: f32,
    pub novelty: f32,
    pub features: FeatureScores,
}

impl Candidate {
    pub fn from_song(song: Song, source: CandidateSource, source_rank: usize) -> Self {
        let artist_key = signals::normalize_artist(&song.artist);
        let canonical_key = canonical::canonical_key(&song.title, &song.artist);
        let duration_secs = parse_duration_secs(&song.duration);
        Self {
            song,
            source,
            source_rank,
            artist_key,
            canonical_key,
            album: None,
            duration_secs,
            base_score: 0.0,
            novelty: 0.0,
            features: FeatureScores::default(),
        }
    }

    pub fn video_id(&self) -> &str {
        &self.song.video_id
    }
}

pub fn parse_duration_secs(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let mut total: u32 = 0;
    for part in s.split(':') {
        let n: u32 = part.trim().parse().ok()?;
        total = total.checked_mul(60)?.checked_add(n)?;
    }
    Some(total)
}
