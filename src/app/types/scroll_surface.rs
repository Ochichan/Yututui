#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollSurface {
    Library,
    Search,
    LocalFind,
    SearchFilter,
    ArtistSongs,
    ArtistAlbums,
    AiTranscript,
    AiSuggestions,
    Settings,
    Queue,
    /// Marquee-only; no scrollbar.
    NowPlaying,
    /// Marquee-only; no scrollbar.
    PlayerTitle,
}
