use serde::{Deserialize, Serialize};

use crate::search_source::SearchSource;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackModel {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    pub source: SearchSource,
    #[serde(default)]
    pub is_local: bool,
    #[serde(default)]
    pub downloaded: bool,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub disliked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artwork: Option<ArtworkRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_url: Option<String>,
    /// Authoritative live-stream flag (do not infer from missing `duration_ms`); omitted when false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_live: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtworkRef {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLineModel {
    pub ms: Option<u64>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhyGemModel {
    pub slot: String,
    pub reasons: Vec<String>,
    // `serde_json::Number` preserves `Eq` on the wire struct.
    pub confidence: Option<serde_json::Number>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_track_parses_with_defaults() {
        let line = r#"{"video_id":"v","title":"T","artist":"A","source":"youtube"}"#;
        let track: TrackModel = serde_json::from_str(line).unwrap();
        assert!(!track.favorite);
        assert!(!track.disliked);
        assert_eq!(track.duration_ms, None);
        assert_eq!(track.artwork, None);
    }

    #[test]
    fn track_omits_absent_options() {
        let track = TrackModel {
            video_id: "v".to_string(),
            title: "T".to_string(),
            artist: "A".to_string(),
            album: None,
            duration_ms: None,
            source: SearchSource::Audius,
            is_local: false,
            downloaded: false,
            favorite: false,
            disliked: false,
            display_title: None,
            display_artist: None,
            artwork: None,
            watch_url: None,
            is_live: false,
        };
        let line = serde_json::to_string(&track).unwrap();
        assert_eq!(
            line,
            r#"{"video_id":"v","title":"T","artist":"A","source":"audius","is_local":false,"downloaded":false,"favorite":false,"disliked":false}"#
        );
    }

    #[test]
    fn artwork_ref_round_trips() {
        let art = ArtworkRef {
            key: "vid".to_string(),
            path: Some("/tmp/media-art/vid.jpg".to_string()),
            mime: Some("image/jpeg".to_string()),
        };
        let line = serde_json::to_string(&art).unwrap();
        let back: ArtworkRef = serde_json::from_str(&line).unwrap();
        assert_eq!(back, art);
        let pending = ArtworkRef {
            key: "vid".to_string(),
            path: None,
            mime: None,
        };
        assert_eq!(serde_json::to_string(&pending).unwrap(), r#"{"key":"vid"}"#);
    }
}
