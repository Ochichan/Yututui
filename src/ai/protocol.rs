use std::sync::Arc;

use crate::api::Song;
use crate::romanize::{RomanizeItem, RomanizedResult};

use super::dto::{AiContext, AiPick};
use super::model::GeminiModel;

pub enum AiCmd {
    Ask {
        prompt: String,
        context: Box<AiContext>,
    },
    Rerank {
        request_id: u64,
        seed_video_id: String,
        prompt: String,
    },
    SummarizeFeedback {
        digest: String,
    },
    Romanize {
        request_id: u64,
        items: Vec<RomanizeItem>,
    },
    SetModel(GeminiModel),
}

pub enum AiEvent {
    Thinking(bool),
    Chat(String),
    Error(String),
    PlayTracks(Vec<Song>),
    Enqueue(Vec<Song>),
    Suggestions(Vec<Song>),
    SetAutoplay(bool),
    SetStationProfile {
        query: String,
        explore: Option<String>,
        avoid_artists: Vec<String>,
    },
    CreatePlaylist(String),
    AddToPlaylist {
        playlist: String,
        songs: Vec<Song>,
    },
    PlayPlaylist(String),
    StreamingPicks {
        request_id: u64,
        seed_video_id: String,
        picks: Vec<AiPick>,
        conf: Option<f32>,
    },
    StationPatch {
        down_artists: Vec<String>,
        boost_artists: Vec<String>,
    },
    RomanizedTitles {
        request_id: u64,
        keys: Vec<String>,
        entries: Vec<RomanizedResult>,
    },
}

pub(crate) type EventSink = Arc<dyn Fn(AiEvent) + Send + Sync>;
