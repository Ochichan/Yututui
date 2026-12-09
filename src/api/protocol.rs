use tokio::sync::mpsc::{Sender, error::TrySendError};

use crate::search_source::{SearchConfig, SearchSource};
use crate::streaming::{CandidateSource, StreamingConfig, StreamingMode};

use super::Song;
use super::domain::ArtistPage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiMode {
    Authenticated,
    Anonymous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistIntent {
    Play,
    Enqueue,
    Import,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtistIntent {
    Open,
    Enqueue,
    Import,
}

pub enum ApiCmd {
    Search {
        request_id: u64,
        query: String,
        source: SearchSource,
        config: SearchConfig,
    },
    Streaming {
        request_id: u64,
        seed: String,
        seed_video_id: String,
        exclude_ids: Vec<String>,
        limit: usize,
        mode: StreamingMode,
        config: SearchConfig,
    },
    StreamingPreflight {
        request_id: u64,
        seed_video_id: String,
        picks: Vec<Song>,
        fallback: Vec<Song>,
        mode: StreamingMode,
        config: StreamingConfig,
    },
    ResolveTrack {
        seq: u64,
        query: String,
        config: SearchConfig,
    },
    SearchPlaylists {
        request_id: u64,
        query: String,
    },
    SearchArtists {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiCommandKind {
    Search,
    Streaming,
    StreamingPreflight,
    ResolveTrack,
    SearchPlaylists,
    SearchArtists,
    PlaylistTracks,
    ArtistPage,
}

impl ApiCommandKind {
    fn label(self) -> &'static str {
        match self {
            ApiCommandKind::Search => "search",
            ApiCommandKind::Streaming => "streaming",
            ApiCommandKind::StreamingPreflight => "streaming preflight",
            ApiCommandKind::ResolveTrack => "track resolve",
            ApiCommandKind::SearchPlaylists => "playlist search",
            ApiCommandKind::SearchArtists => "artist search",
            ApiCommandKind::PlaylistTracks => "playlist tracks",
            ApiCommandKind::ArtistPage => "artist page",
        }
    }

    pub(super) fn lane(self) -> ApiLane {
        match self {
            ApiCommandKind::Search
            | ApiCommandKind::ResolveTrack
            | ApiCommandKind::SearchPlaylists
            | ApiCommandKind::SearchArtists => ApiLane::Interactive,
            ApiCommandKind::Streaming
            | ApiCommandKind::StreamingPreflight
            | ApiCommandKind::PlaylistTracks
            | ApiCommandKind::ArtistPage => ApiLane::Bulk,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ApiLane {
    Interactive,
    Bulk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiEnqueueError {
    Full { kind: ApiCommandKind },
    Closed { kind: ApiCommandKind },
}

impl ApiEnqueueError {
    pub fn kind(self) -> ApiCommandKind {
        match self {
            ApiEnqueueError::Full { kind } | ApiEnqueueError::Closed { kind } => kind,
        }
    }
}

impl std::fmt::Display for ApiEnqueueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            ApiEnqueueError::Full { kind } => {
                write!(
                    f,
                    "API {} queue is full; try again in a moment.",
                    kind.label()
                )
            }
            ApiEnqueueError::Closed { kind } => {
                write!(f, "API {} worker is not running.", kind.label())
            }
        }
    }
}

impl std::error::Error for ApiEnqueueError {}

impl ApiCmd {
    pub(super) fn kind(&self) -> ApiCommandKind {
        match self {
            ApiCmd::Search { .. } => ApiCommandKind::Search,
            ApiCmd::Streaming { .. } => ApiCommandKind::Streaming,
            ApiCmd::StreamingPreflight { .. } => ApiCommandKind::StreamingPreflight,
            ApiCmd::ResolveTrack { .. } => ApiCommandKind::ResolveTrack,
            ApiCmd::SearchPlaylists { .. } => ApiCommandKind::SearchPlaylists,
            ApiCmd::SearchArtists { .. } => ApiCommandKind::SearchArtists,
            ApiCmd::PlaylistTracks { .. } => ApiCommandKind::PlaylistTracks,
            ApiCmd::ArtistPage { .. } => ApiCommandKind::ArtistPage,
        }
    }
}

pub enum ApiEvent {
    ModeResolved {
        mode: ApiMode,
        had_cookie: bool,
    },
    SearchResults {
        request_id: u64,
        query: String,
        source: SearchSource,
        songs: Vec<Song>,
        timed_out: bool,
    },
    SearchError {
        request_id: u64,
        source: SearchSource,
        error: String,
    },
    StreamingResults {
        request_id: u64,
        seed_video_id: String,
        candidates: Vec<(Song, CandidateSource)>,
    },
    StreamingPreflighted {
        request_id: u64,
        seed_video_id: String,
        songs: Vec<Song>,
    },
    StreamingError {
        request_id: u64,
        seed_video_id: String,
        error: String,
    },
    TrackResolved {
        seq: u64,
        result: Result<Vec<Song>, String>,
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

pub struct ApiHandle {
    pub(super) interactive_tx: Sender<ApiCmd>,
    pub(super) bulk_tx: Sender<ApiCmd>,
}

impl ApiHandle {
    fn enqueue(&self, cmd: ApiCmd) -> Result<(), ApiEnqueueError> {
        let tx = match cmd.kind().lane() {
            ApiLane::Interactive => &self.interactive_tx,
            ApiLane::Bulk => &self.bulk_tx,
        };
        tx.try_send(cmd).map_err(|err| match err {
            TrySendError::Full(cmd) => ApiEnqueueError::Full { kind: cmd.kind() },
            TrySendError::Closed(cmd) => ApiEnqueueError::Closed { kind: cmd.kind() },
        })
    }

    pub fn search(
        &self,
        request_id: u64,
        query: impl Into<String>,
        source: SearchSource,
        config: SearchConfig,
    ) -> Result<(), ApiEnqueueError> {
        self.enqueue(ApiCmd::Search {
            request_id,
            query: query.into(),
            source,
            config,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn streaming(
        &self,
        request_id: u64,
        seed: impl Into<String>,
        seed_video_id: impl Into<String>,
        exclude_ids: Vec<String>,
        limit: usize,
        mode: StreamingMode,
        config: SearchConfig,
    ) -> Result<(), ApiEnqueueError> {
        self.enqueue(ApiCmd::Streaming {
            request_id,
            seed: seed.into(),
            seed_video_id: seed_video_id.into(),
            exclude_ids,
            limit,
            mode,
            config,
        })
    }

    pub fn streaming_preflight(
        &self,
        request_id: u64,
        seed_video_id: impl Into<String>,
        picks: Vec<Song>,
        fallback: Vec<Song>,
        mode: StreamingMode,
        config: StreamingConfig,
    ) -> Result<(), ApiEnqueueError> {
        self.enqueue(ApiCmd::StreamingPreflight {
            request_id,
            seed_video_id: seed_video_id.into(),
            picks,
            fallback,
            mode,
            config,
        })
    }

    pub fn resolve_track(
        &self,
        seq: u64,
        query: impl Into<String>,
        config: SearchConfig,
    ) -> Result<(), ApiEnqueueError> {
        self.enqueue(ApiCmd::ResolveTrack {
            seq,
            query: query.into(),
            config,
        })
    }

    pub fn search_playlists(
        &self,
        request_id: u64,
        query: impl Into<String>,
    ) -> Result<(), ApiEnqueueError> {
        self.enqueue(ApiCmd::SearchPlaylists {
            request_id,
            query: query.into(),
        })
    }

    pub fn playlist_tracks(
        &self,
        playlist_id: impl Into<String>,
        title: impl Into<String>,
        intent: PlaylistIntent,
    ) -> Result<(), ApiEnqueueError> {
        self.enqueue(ApiCmd::PlaylistTracks {
            playlist_id: playlist_id.into(),
            title: title.into(),
            intent,
        })
    }

    pub fn search_artists(
        &self,
        request_id: u64,
        query: impl Into<String>,
    ) -> Result<(), ApiEnqueueError> {
        self.enqueue(ApiCmd::SearchArtists {
            request_id,
            query: query.into(),
        })
    }

    pub fn artist_page(
        &self,
        channel_id: impl Into<String>,
        title: impl Into<String>,
        intent: ArtistIntent,
    ) -> Result<(), ApiEnqueueError> {
        self.enqueue(ApiCmd::ArtistPage {
            channel_id: channel_id.into(),
            title: title.into(),
            intent,
        })
    }
}
