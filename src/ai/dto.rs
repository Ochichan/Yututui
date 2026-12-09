use crate::search_source::SearchConfig;

#[derive(Debug, Clone)]
pub struct PlaylistInfo {
    pub id: String,
    pub name: String,
    pub count: usize,
}

#[derive(Debug, Clone)]
pub struct AiContext {
    pub current_track: Option<String>,
    pub current_radio_station: Option<String>,
    pub current_radio_now_playing: Option<String>,
    pub queue_upcoming: Vec<String>,
    pub queue_len: usize,
    pub queue_remaining: usize,
    pub recent_history: Vec<String>,
    pub favorites: Vec<String>,
    pub playlists: Vec<PlaylistInfo>,
    pub search: SearchConfig,
    pub authenticated: bool,
    pub autoplay_streaming: bool,
    pub repeat_on: bool,
}

#[derive(Debug, Clone)]
pub struct AiPick {
    pub cid: String,
    pub role: Option<String>,
    pub reasons: Vec<String>,
}
