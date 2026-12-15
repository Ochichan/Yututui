use serde::{Deserialize, Serialize};

use crate::queue::Repeat;

use super::InstanceMode;
use super::model::TrackModel;

/// Pushed on discontinuities only (never 1 Hz ticks); rebase on `position_epoch` change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayerModel {
    pub track: Option<TrackModel>,
    pub paused: bool,
    pub volume: i64,
    /// Speed in tenths (`10` = 1.0x).
    pub speed_tenths: u16,
    pub elapsed_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub position_epoch: u64,
    /// mpv confirmed this epoch's seek and supplied a post-seek position.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub seek_landed: bool,
    pub shuffle: bool,
    pub repeat: Repeat,
    pub streaming: bool,
    pub radio_mode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_now_playing: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapter: Option<ChapterModel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ab_loop: Option<AbLoopModel>,
    pub owner_mode: InstanceMode,
    pub eq: EqModel,
    pub queue_pos: usize,
    pub queue_len: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChapterModel {
    pub title: String,
    /// 1-based chapter index.
    pub index: u32,
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AbLoopModel {
    pub a_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b_ms: Option<u64>,
}

impl AbLoopModel {
    pub fn from_state(state: yututui_core::ab_loop::AbLoopState) -> Option<Self> {
        let (a_ms, b_ms) = state.to_ms()?;
        Some(Self { a_ms, b_ms })
    }
}

/// Monotonic non-persisted `rev` bumps on every membership/order mutation, including queue swaps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueModel {
    pub rev: u64,
    pub items: Vec<TrackModel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqModel {
    pub preset: String,
    pub bands: [f64; 10],
    pub normalize: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search_source::SearchSource;

    fn track(id: &str) -> TrackModel {
        TrackModel {
            video_id: id.to_string(),
            title: "T".to_string(),
            artist: "A".to_string(),
            album: None,
            duration_ms: Some(1_000),
            source: SearchSource::Youtube,
            is_local: false,
            downloaded: false,
            favorite: false,
            disliked: false,
            display_title: None,
            display_artist: None,
            artwork: None,
            watch_url: None,
            is_live: false,
        }
    }

    #[test]
    fn player_model_round_trips() {
        let model = PlayerModel {
            track: Some(track("v1")),
            paused: true,
            volume: 80,
            speed_tenths: 15,
            elapsed_ms: None,
            duration_ms: None,
            position_epoch: 9,
            seek_landed: false,
            shuffle: false,
            repeat: Repeat::One,
            streaming: true,
            radio_mode: false,
            stream_now_playing: Some("ICY Title".to_string()),
            chapter: None,
            ab_loop: None,
            owner_mode: InstanceMode::Daemon,
            eq: EqModel {
                preset: "Rock".to_string(),
                bands: [1.5, 0.0, -2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 3.0],
                normalize: true,
            },
            queue_pos: 0,
            queue_len: 0,
        };
        let line = serde_json::to_string(&model).unwrap();
        let back: PlayerModel = serde_json::from_str(&line).unwrap();
        assert_eq!(back, model);
        assert!(line.contains("\"queue_pos\":0"), "got {line}");
    }

    #[test]
    fn queue_model_round_trips_and_has_no_current_flag() {
        let model = QueueModel {
            rev: 41,
            items: vec![track("v1"), track("v2")],
        };
        let line = serde_json::to_string(&model).unwrap();
        assert!(
            !line.contains("current"),
            "cursor rides PlayerModel: {line}"
        );
        let back: QueueModel = serde_json::from_str(&line).unwrap();
        assert_eq!(back, model);
    }

    #[test]
    fn eq_model_carries_ten_bands() {
        let eq = EqModel {
            preset: "Flat".to_string(),
            bands: [0.25; 10],
            normalize: false,
        };
        let line = serde_json::to_string(&eq).unwrap();
        let back: EqModel = serde_json::from_str(&line).unwrap();
        assert_eq!(back.bands.len(), 10);
        assert_eq!(back, eq);
    }
}
