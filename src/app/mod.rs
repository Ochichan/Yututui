use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use image::DynamicImage;
use ratatui::layout::Rect;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::StatefulProtocol;
use ratatui_image::thread::{ResizeRequest, ResizeResponse, ThreadProtocol};

use crate::ai::GeminiModel;
pub use crate::ai::{AiContext, AiPick, PlaylistInfo};
use crate::api::{ApiMode, Song};
use crate::artwork::ArtSource;
use crate::config::{Config, SPEED_MAX, SPEED_MIN};
use crate::downloads::DownloadStore;
use crate::eq::{self, EqPreset};
use crate::keymap::{Action, Chord, Conflict, KeyContext, KeyMap};
use crate::library::Library;
use crate::lyrics::LyricLine;
use crate::mousemap::MouseMap;
use crate::player::PlayerCmd;
use crate::playlists::Playlists;
use crate::queue::{Queue, QueueSnapshot};
use crate::romanize::{RomanizeItem, RomanizedResult};
use crate::search_source::{SearchConfig, SearchSource};
use crate::settings::{
    self, Field, FieldKind, PersonalDataExportStatus, SettingsConfirm, SettingsDraft,
    SettingsState, SettingsTab,
};
use crate::signals::{self, Signals};
use crate::station::StationStore;
use crate::streaming::{self, CandidateSource, Cooc, StationState, StreamingMode};
use crate::t;
use crate::theme::{ThemeConfig, ThemeRole};
use crate::util::text_edit::TextCursor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TextEditResult {
    CursorMoved(bool),
    BufferChanged(bool),
}

fn apply_text_edit_action(
    action: Action,
    cursor: &mut TextCursor,
    buffer: &mut String,
) -> Option<TextEditResult> {
    match action {
        Action::DeleteChar => Some(TextEditResult::BufferChanged(
            cursor.delete_previous_grapheme(buffer),
        )),
        Action::DeleteWord => Some(TextEditResult::BufferChanged(
            cursor.delete_previous_word(buffer),
        )),
        Action::MoveCursorLeft => Some(TextEditResult::CursorMoved(cursor.move_left(buffer))),
        Action::MoveCursorRight => Some(TextEditResult::CursorMoved(cursor.move_right(buffer))),
        Action::MoveCursorWordLeft => {
            Some(TextEditResult::CursorMoved(cursor.move_word_left(buffer)))
        }
        Action::MoveCursorWordRight => {
            Some(TextEditResult::CursorMoved(cursor.move_word_right(buffer)))
        }
        _ => None,
    }
}

mod search_types;
pub use search_types::*;
mod types;
pub use types::*;
mod server_library;
pub use server_library::{
    LibrarySource, SERVER_LIBRARY_PAGE_LIMIT, ServerLibraryCommand, ServerLibraryDetailTarget,
    ServerLibraryEvent, ServerLibraryFailure, ServerLibraryState, ServerPlaylistCreateModal,
    ServerPlaylistCreateStage, ServerPlaylistPreviewKind, ServerPlaylistPreviewModal,
    ServerPlaylistPreviewStage, ServerPlaylistRecoveryAction, ServerPlaylistRecoveryModal,
    ServerPlaylistRecoveryStage,
};
mod server_history_settings;
mod server_settings;
pub use server_settings::{
    MusicServerBusy, MusicServerCommand, MusicServerCredentialMode, MusicServerEvent,
    MusicServerFailure, MusicServerHealth, MusicServerHistoryHealth, MusicServerIdentityIntent,
    MusicServerRefreshOutcome, MusicServerSettingsState, MusicServerSetupField,
    MusicServerSetupForm, MusicServerSetupInput, MusicServerSummary, MusicServerWizard, SyncArea,
    TrackPublishOutcome, TrackPublishReport,
};
mod server;
pub use server::{ServerEvent, ServerUiState};

mod ab_loop;
mod automatic_sync;
mod bootstrap;
mod data_export;
mod feedback;
mod helpers;
mod open_subsonic_bridge;
mod personal_sync;
mod rating_action;
pub(crate) use helpers::open_in_browser;
pub(in crate::app) use helpers::{
    fetch_lyrics_cmd, rect_contains, song_label, spawn_video_overlay,
};
pub(crate) use personal_sync::PersonalStateRuntime;
pub use personal_sync::{
    PersonalSyncAction, PersonalSyncCommit, PersonalSyncPersisted, PersonalSyncPrepared,
    PersonalSyncReply,
};
pub(crate) use personal_sync::{PersonalSyncCommitStage, PersonalSyncPersistOutcome};
mod mode_switch;
mod navigation;
mod onboarding;
pub use onboarding::{BeginnerStep, OnboardingState};
mod reducer;
mod scrub;
mod session_restore;

mod sleep_timer;
pub use sleep_timer::{SleepPopup, SleepState};
mod sponsorblock;

mod state;
pub use state::*;

mod ai_reducer;
pub use ai_reducer::AiMsg;
mod audio_output;
mod audio_output_picker;
pub use audio_output_picker::*;
mod artist;
mod artwork;
pub mod atlas;
pub use atlas::{AtlasFocus, AtlasMsg, AtlasState, AtlasTarget, PanelRows, PanelTab};
mod clipboard;
mod command_palette;
pub use command_palette::{CommandPaletteState, PaletteCategory, PaletteEntry};
mod context_menu;
pub use context_menu::*;
mod crossfade;
mod download;
mod keys;
mod library;
mod library_reducer;
pub(crate) mod listening_map;
mod listening_ui;
pub use listening_ui::{
    ListeningAction, ListeningControl, ListeningDialog, ListeningEdit, ListeningRow, ListeningTab,
};
mod listening_playback;
mod local;
mod local_find;
mod local_format;
mod local_import;
mod local_import_helpers;
mod local_import_search;
mod lyrics_control;
pub(in crate::app) use lyrics_control::LyricsDelayDirection;
mod lyrics_mouse;
mod media_reducer;
mod mode_transition;
mod mouse;
mod mouse_routing;
pub use mouse::HitMap;
mod now_playing;
mod now_playing_reducer;
mod playback_error;
mod player;
mod player_intent;
pub use player_intent::{
    PendingRemoteReply, PlayerCommit, PlayerControl, PlayerIntent, RemoteReplyPlan,
};
mod player_recovery;
mod player_transport;
mod tool_setup;
mod track_load;
mod track_transition;
pub use tool_setup::{ToolSetupContext, ToolSetupPrompt};
pub(in crate::app) use track_transition::QueueReplacementOptions;
pub use track_transition::TrackTransitionPlan;
mod video_transition;
pub use video_transition::{VideoFinishPlan, VideoOpenPlan};
pub(in crate::app) mod prefetch;
mod why_gem;
pub use player::PlayerMsg;
mod playlists_reducer;
mod queue;
mod recorder_reducer;
mod remote_reducer;
mod romanize;
mod scrobble_reducer;
mod search;
mod settings_audio;
mod settings_color_picker;
mod settings_mouse;
mod settings_reducer;
mod spotify_import_reducer;
mod station_taste;
mod stream_metadata;
mod streaming_reducer;
mod sync_activation;
mod sync_ui;
pub(in crate::app) use clipboard::{copy_to_clipboard, spotify_auth_url_status};
pub use streaming_reducer::StreamingMsg;
pub use sync_activation::{SyncActivationCommit, SyncActivationPersisted};
pub(crate) use sync_activation::{
    SyncActivationCommitStage, SyncActivationKind, SyncActivationPersistOutcome,
};
pub(crate) use sync_ui::{
    ConnectionField as SyncConnectionField, FormError as SyncFormError, SyncConnectionForm,
    SyncJoinRequest, SyncRecoveryForm, SyncUiCommand, SyncUiEvent, SyncUiState, SyncWizard,
};

pub(crate) use crate::playback_policy::{
    AUTOPLAY_MAX_FAILURES, MAX_CONSECUTIVE_PLAY_ERRORS, PlaybackModeAction, PlaybackModeState,
    PlaybackModeTransition, STREAMING_FALLBACK_COUNT,
};

pub(in crate::app) use yututui_core::clock::Discontinuity;
const SESSION_EVENTS_CAP: usize = 20;
const AI_CACHE_TTL: Duration = Duration::from_secs(600);
const FEEDBACK_STREAK: usize = 3;
const FEEDBACK_COOLDOWN: Duration = Duration::from_secs(120);
const STATUS_TTL: Duration = Duration::from_secs(3);
const AI_HISTORY_MAX: usize = 999;

const MOUSE_SCROLL_LINES: usize = 3;
const DEFAULT_PAGE_ROWS: usize = 10;

pub(crate) use crate::playback_policy::{VOLUME_MAX, VOLUME_STEP};
const DOWNLOADED_TRACKS_MAX: usize = 999;
const SPEED_STEP: f64 = 0.1;
const SESSION_GAP_SECS: i64 = 20 * 60;
// Wider than key-repeat interval, shorter than OS initial-repeat delay.
const NAV_REPEAT_GAP: Duration = Duration::from_millis(180);

fn nav_step_for_hold(held: Duration) -> usize {
    match held.as_millis() {
        0..=399 => 1,
        400..=999 => 2,
        1000..=1999 => 4,
        _ => 8,
    }
}

#[derive(Debug, Default)]
struct NavRepeat {
    action: Option<Action>,
    started: Option<Instant>,
    last: Option<Instant>,
}

// Eight 80 ms ticks (640 ms) outlast terminal IME preedit repaints without idle wakeups.
pub(crate) const IME_SCRUB_BURST_TICKS: u8 = 8;

pub struct App {
    pub should_quit: bool,
    pub dirty: bool,
    ime_scrub_burst: u8,
    pub mode: Mode,
    pub authenticated: bool,
    pub keymap: KeyMap,
    pub terminal_keyboard_mode: crate::terminal_keyboard::KeyboardInputMode,
    pub mousemap: MouseMap,
    pub theme: ThemeConfig,
    pub radio_dedicated_mode: bool,
    pub radio_mode: RadioMode,
    pub local_dedicated_mode: bool,
    pub local_mode: LocalMode,
    pub overlays: Overlays,
    pub transfer_running: bool,
    pub(crate) personal_export: PersonalDataExportState,
    pub(crate) personal_state: PersonalStateRuntime,

    pub playback: Playback,
    pub sleep: SleepState,
    pub recorder: crate::recorder::RecorderState,
    pub(crate) media_art: Option<crate::media::artwork::MediaArtworkReady>,
    pub queue: Queue,
    pub status: Status,
    status_text_prev: String,
    video: Video,

    pub audio: AudioEq,
    pub audio_devices: AudioDeviceRuntime,
    pub autoplay_streaming: bool,
    pub dropdowns: Dropdowns,
    pub queue_popup: QueuePopup,
    pub search_filter: SearchFilterPopup,
    pub config: Config,
    pub onboarding: OnboardingState,
    pub tool_setup: Option<ToolSetupPrompt>,
    pub(crate) runtime_tool_checks: bool,
    pub settings: Option<Box<SettingsState>>,

    pub ai: AiState,
    pub romanization: RomanizationRuntime,

    pub streaming: StreamingRuntime,
    pub(crate) why_gem: crate::why_gem::WhyGemLedger<crate::remote::proto::WhyGemModel>,
    consecutive_play_errors: u8,
    pub playlists: Arc<Playlists>,
    pub station: StationStore,

    pub search: SearchState,

    pub library: Arc<Library>,
    pub signals: Arc<Signals>,
    session: Session,
    pub library_ui: LibraryView,
    pub server: ServerUiState,
    library_rows_cache: RefCell<Option<library_reducer::LibraryRowsCache>>,
    favorite_index: RefCell<Option<library_reducer::FavoriteIndex>>,
    playlist_rows_cache: RefCell<Option<library_reducer::PlaylistRowsCache>>,
    all_count_cache: Cell<Option<(library_reducer::AllCountKey, usize)>>,
    yid_scan_memo: RefCell<Option<player::YidMemo>>,
    pub playlist_picker: Option<PlaylistPicker>,
    pub interaction: Interaction,

    pub lyrics: Lyrics,

    pub art: ArtState,

    pub downloads: Downloads,
    pub download_store: DownloadStore,

    prefetch: Prefetch,
    heal: YtdlpHeal,
    pub bridges: RenderBridges,

    pub hits: HitMap,

    pub(in crate::app) radio_resync_at: Option<Instant>,

    pub anim: Animation,
    pub fx: FxState,

    // DECSET ?1004 terminal focus; defaults to true so non-reporting terminals animate normally.
    pub focused: bool,

    pub zoom: crate::zoom::ZoomHandle,
}

#[cfg(test)]
mod hardening_tests;
#[cfg(test)]
mod tests;
