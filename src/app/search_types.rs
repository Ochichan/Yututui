use crate::api::{ArtistIntent, ArtistPage, PlaylistIntent, Song};
use crate::search_source::{SearchConfig, SearchSource};

pub enum SearchMsg {
    Results {
        request_id: u64,
        query: String,
        source: SearchSource,
        songs: Vec<Song>,
        timed_out: bool,
    },
    Error {
        request_id: u64,
        source: SearchSource,
        error: String,
    },
    PlaylistTracks {
        title: String,
        intent: PlaylistIntent,
        songs: Vec<Song>,
    },
    PlaylistTracksError {
        title: String,
        error: String,
    },
    ArtistPage {
        page: ArtistPage,
    },
    ArtistPageError {
        title: String,
        error: String,
    },
}

pub enum SearchCmd {
    Query {
        request_id: u64,
        query: String,
        source: SearchSource,
        config: SearchConfig,
    },
    Playlists {
        request_id: u64,
        query: String,
    },
    Artists {
        request_id: u64,
        query: String,
    },
    PlaylistTracks {
        playlist_id: String,
        title: String,
        intent: PlaylistIntent,
    },
    ArtistPage {
        channel_id: String,
        title: String,
        intent: ArtistIntent,
    },
}
