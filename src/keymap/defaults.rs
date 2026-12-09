use crossterm::event::{KeyCode, KeyModifiers};

use super::{Action, Chord, KeyContext, chord_to_config};

/// Built-in bindings ordered by context; this order drives the Keys editor and help sheet.
pub fn default_bindings() -> Vec<(KeyContext, Action, Chord)> {
    use Action as A;
    use KeyContext as C;
    let key = |code| Chord::new(code, KeyModifiers::empty());
    let ch = |c| Chord::new(KeyCode::Char(c), KeyModifiers::empty());
    let ctrl = |c| Chord::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    let alt_shift = |c| Chord::new(KeyCode::Char(c), KeyModifiers::ALT | KeyModifiers::SHIFT);
    let shift = |code| Chord::new(code, KeyModifiers::SHIFT);
    vec![
        (C::Player, A::TogglePause, ch(' ')),
        (C::Player, A::ToggleRadioMode, alt_shift('r')),
        (C::Player, A::ToggleRecordings, alt_shift('e')),
        (C::Player, A::ToggleAtlas, ch('a')),
        (C::Player, A::SeekBack, key(KeyCode::Left)),
        (C::Player, A::SeekForward, key(KeyCode::Right)),
        (C::Player, A::VolUp, key(KeyCode::Up)),
        (C::Player, A::VolDown, key(KeyCode::Down)),
        (C::Player, A::ToggleMute, ch('m')),
        (C::Player, A::PrevTrack, ch(',')),
        (C::Player, A::NextTrack, ch('.')),
        (C::Player, A::CycleRating, ch('f')),
        (C::Player, A::OpenLibrary, ch('l')),
        (C::Player, A::OpenQueue, ch('c')),
        (C::Player, A::QueueRemove, key(KeyCode::Delete)),
        (C::Player, A::ToggleLyrics, ch('L')),
        (C::Player, A::LyricsDelayEarlier, ch('z')),
        (C::Player, A::LyricsDelayLater, ch('Z')),
        (C::Player, A::Download, ch('d')),
        (C::Player, A::ToggleShuffle, ch('x')),
        (C::Player, A::CycleRepeat, ch('r')),
        (C::Player, A::IdentifyNowPlaying, ch('i')),
        (C::Player, A::CycleEq, ch('e')),
        (C::Player, A::ToggleNormalize, ch('N')),
        (C::Player, A::SpeedUp, ch(']')),
        (C::Player, A::SpeedDown, ch('[')),
        (C::Player, A::ChapterPrev, ch('!')),
        (C::Player, A::ChapterNext, ch('@')),
        (C::Player, A::AbLoopCycle, ch('b')),
        (C::Player, A::AbLoopClear, alt_shift('b')),
        (C::Player, A::SleepTimer, ch('S')),
        (C::Player, A::OpenSettings, ch('o')),
        (C::Player, A::OpenAi, ch('g')),
        (C::Player, A::OpenSearch, ch('s')),
        (C::Player, A::AddToPlaylist, ch('P')),
        (C::Player, A::CopyLink, ch('y')),
        (C::Player, A::PlayVideo, ch('v')),
        (C::Player, A::ToggleVideoLayout, ch('V')),
        (C::Player, A::Back, ch('q')),
        (C::NowPlaying, A::NowPlayingFavorite, ch('f')),
        (C::NowPlaying, A::NowPlayingAskAi, ch('g')),
        // Arrows rotate the globe; h/l/k/j, =, Esc, and Shift+arrows are fixed aliases in the handler.
        (C::Atlas, A::AtlasRotateLeft, key(KeyCode::Left)),
        (C::Atlas, A::AtlasRotateRight, key(KeyCode::Right)),
        (C::Atlas, A::AtlasRotateUp, key(KeyCode::Up)),
        (C::Atlas, A::AtlasRotateDown, key(KeyCode::Down)),
        (C::Atlas, A::AtlasZoomIn, ch('+')),
        (C::Atlas, A::AtlasZoomOut, ch('-')),
        (C::Atlas, A::AtlasResetView, ch('0')),
        (C::Atlas, A::AtlasNextSignal, ch('n')),
        (C::Atlas, A::AtlasPrevSignal, ch('p')),
        (C::Atlas, A::AtlasActivate, key(KeyCode::Enter)),
        (C::Atlas, A::AtlasBrowseCountry, ch('c')),
        (C::Atlas, A::AtlasRandom, ch('r')),
        (C::Atlas, A::AtlasFavorite, ch('f')),
        (C::Atlas, A::AtlasGoToPlaying, ch('g')),
        (C::Atlas, A::AtlasSearch, ch('/')),
        (C::Atlas, A::AtlasFocusNext, key(KeyCode::Tab)),
        (C::Atlas, A::AtlasFocusPrev, key(KeyCode::BackTab)),
        (C::Atlas, A::AtlasToggleGrid, ch('G')),
        (C::Atlas, A::AtlasToggleAutorotate, ch('R')),
        (C::Atlas, A::VolUp, key(KeyCode::PageUp)),
        (C::Atlas, A::VolDown, key(KeyCode::PageDown)),
        (C::Atlas, A::AtlasClose, ch('q')),
        (C::Atlas, A::OpenPassport, ch('P')),
        // Installed into mpv on next overlay open; `<`, `>`, and `p` stay fixed aliases in video.rs.
        (C::MpvOverlay, A::VideoTogglePause, ch(' ')),
        (C::MpvOverlay, A::VideoNext, ch('.')),
        (C::MpvOverlay, A::VideoPrev, ch(',')),
        (C::MpvOverlay, A::VideoClose, ch('q')),
        (C::MpvOverlay, A::VideoToggleFullscreen, ch('f')),
        (C::MpvOverlay, A::VideoToggleMute, ch('m')),
        (C::Common, A::MoveUp, key(KeyCode::Up)),
        (C::Common, A::MoveDown, key(KeyCode::Down)),
        (C::Common, A::PageUp, key(KeyCode::PageUp)),
        (C::Common, A::PageDown, key(KeyCode::PageDown)),
        (C::Common, A::JumpTop, key(KeyCode::Home)),
        (C::Common, A::JumpBottom, key(KeyCode::End)),
        (C::Common, A::SelectUp, shift(KeyCode::Up)),
        (C::Common, A::SelectDown, shift(KeyCode::Down)),
        (C::Common, A::SelectPageUp, shift(KeyCode::PageUp)),
        (C::Common, A::SelectPageDown, shift(KeyCode::PageDown)),
        (C::Common, A::SelectToTop, shift(KeyCode::Home)),
        (C::Common, A::SelectToBottom, shift(KeyCode::End)),
        (C::Common, A::Confirm, key(KeyCode::Enter)),
        (C::Common, A::FocusPrev, key(KeyCode::BackTab)),
        (C::Common, A::FocusNext, key(KeyCode::Tab)),
        (C::Common, A::DeleteChar, key(KeyCode::Backspace)),
        (
            C::Common,
            A::DeleteWord,
            Chord::new(KeyCode::Backspace, KeyModifiers::CONTROL),
        ),
        (C::Common, A::MoveCursorLeft, key(KeyCode::Left)),
        (C::Common, A::MoveCursorRight, key(KeyCode::Right)),
        (
            C::Common,
            A::MoveCursorWordLeft,
            Chord::new(KeyCode::Left, KeyModifiers::CONTROL),
        ),
        (
            C::Common,
            A::MoveCursorWordRight,
            Chord::new(KeyCode::Right, KeyModifiers::CONTROL),
        ),
        (C::Common, A::Back, ch('q')),
        (C::Global, A::Home, ctrl('h')),
        (C::Global, A::ToggleStreaming, ctrl('r')),
        (C::Global, A::ToggleHelp, ch('?')),
        (C::Global, A::OpenCommandPalette, ctrl('k')),
        (C::Global, A::OpenContextMenu, shift(KeyCode::F(10))),
        (C::Global, A::ToggleAbout, key(KeyCode::F(1))),
        (C::Global, A::ToggleAnimations, ch('A')),
        (C::Global, A::ToggleControlBox, ch('B')),
        (C::Global, A::WhyAi, ch('w')),
        (C::Global, A::TextZoomIn, ctrl('=')),
        (C::Global, A::TextZoomOut, ctrl('-')),
        (C::Global, A::ToggleZoomWheelLock, ctrl('l')),
        (C::Global, A::Quit, ctrl('q')),
        (C::Global, A::OpenBookmarks, ctrl('b')),
        (C::Global, A::OpenDjPresets, alt_shift('p')),
        (C::Station, A::BanTrack, ch('B')),
        (C::Station, A::BanArtist, ch('A')),
        (C::Station, A::OpenStationCard, ch('e')),
        (C::StationCard, A::StationForget, key(KeyCode::Delete)),
        (C::Listening, A::ListeningAdd, ch('n')),
        (C::Listening, A::ListeningEdit, ch('e')),
        (C::Listening, A::ListeningDetails, ch('i')),
        (C::Listening, A::ListeningOverwrite, ch('s')),
        (C::Listening, A::ListeningDelete, key(KeyCode::Delete)),
        (C::Listening, A::ListeningRestart, ch('r')),
        (C::Listening, A::ListeningToggleResume, ch('a')),
        (C::Listening, A::ListeningClearPassport, ch('C')),
        (C::Library, A::Confirm, key(KeyCode::Enter)),
        (C::Library, A::ToggleLocalMode, alt_shift('l')),
        (C::Library, A::Enqueue, ch('\\')),
        (C::Library, A::PlayAll, ch('a')),
        (C::Library, A::Favorite, ch('f')),
        (C::Library, A::Download, ch('d')),
        (C::Library, A::DownloadAll, ch('D')),
        (C::Library, A::OpenAi, ch('g')),
        (C::Library, A::AddToPlaylist, ch('p')),
        (C::Library, A::LibraryRemove, key(KeyCode::Delete)),
        (C::Library, A::LibraryFilter, ch('/')),
        (C::Library, A::Back, ch('q')),
        (C::LocalDeck, A::AcceptAllImportReview, ch('A')),
        (C::LocalDeck, A::OpenLocalFind, ctrl('f')),
        (C::LocalDeck, A::LocalCrossfadeDown, ch('[')),
        (C::LocalDeck, A::LocalCrossfadeUp, ch(']')),
        (C::Playlists, A::Confirm, key(KeyCode::Enter)),
        (C::Playlists, A::PlayAll, ch('a')),
        (C::Playlists, A::Enqueue, ch('\\')),
        (C::Playlists, A::PlaylistCreate, ch('n')),
        (C::Playlists, A::Favorite, ch('f')),
        (C::Playlists, A::Download, ch('d')),
        (C::Playlists, A::DownloadAll, ch('D')),
        (C::Playlists, A::OpenAi, ch('g')),
        (C::Playlists, A::AddToPlaylist, ch('p')),
        (C::Playlists, A::LibraryRemove, key(KeyCode::Delete)),
        (C::Playlists, A::LibraryFilter, ch('/')),
        (C::Playlists, A::Back, ch('q')),
        (C::Queue, A::Confirm, key(KeyCode::Enter)),
        (C::Queue, A::QueueRemove, key(KeyCode::Delete)),
        (C::Queue, A::Back, ch('q')),
        (C::SearchInput, A::SelectAll, ctrl('a')),
        (C::SearchInput, A::ToggleSearchSourceMenu, key(KeyCode::Tab)),
        (C::SearchInput, A::ToggleSearchKind, ctrl('p')),
        (C::SearchInput, A::FocusPrev, key(KeyCode::BackTab)),
        // Enter is fixed in the key handler and listed separately in the help sheet.
        (C::SearchResults, A::FocusPrev, key(KeyCode::BackTab)),
        (
            C::SearchResults,
            A::ToggleSearchSourceMenu,
            key(KeyCode::Tab),
        ),
        (C::SearchResults, A::ToggleSearchKind, ctrl('p')),
        (C::SearchResults, A::Enqueue, ch('\\')),
        (C::SearchResults, A::Favorite, ch('f')),
        (C::SearchResults, A::Download, ch('d')),
        (C::SearchResults, A::AddToPlaylist, ch('p')),
        (C::SearchResults, A::SearchFilter, ch('/')),
        (C::SearchResults, A::Back, ch('q')),
        (C::AiInput, A::SelectAll, ctrl('a')),
        (C::Settings, A::ChangeDecrease, key(KeyCode::Left)),
        (C::Settings, A::ChangeIncrease, key(KeyCode::Right)),
        (C::Settings, A::SettingsCancel, ch('q')),
    ]
}

pub(super) fn default_chord(ctx: KeyContext, action: Action) -> Option<Chord> {
    default_bindings()
        .into_iter()
        .find(|(c, a, _)| *c == ctx && *a == action)
        .map(|(.., ch)| ch)
}

pub fn groups() -> Vec<(KeyContext, Vec<Action>)> {
    let mut out: Vec<(KeyContext, Vec<Action>)> = Vec::new();
    for (ctx, action, _) in default_bindings() {
        match out.last_mut() {
            Some((c, v)) if *c == ctx => v.push(action),
            _ => out.push((ctx, vec![action])),
        }
    }
    out
}

pub struct WireAction {
    pub context: &'static str,
    pub id: &'static str,
    pub label: String,
    pub default_chord: String,
}

pub fn wire_actions() -> Vec<WireAction> {
    default_bindings()
        .into_iter()
        .map(|(ctx, action, def)| WireAction {
            context: ctx.id(),
            id: action.id(),
            label: action.human_label_for(ctx).to_string(),
            default_chord: chord_to_config(def),
        })
        .collect()
}

pub fn editable_entries() -> Vec<(KeyContext, Action)> {
    default_bindings()
        .into_iter()
        .map(|(c, a, _)| (c, a))
        .collect()
}
