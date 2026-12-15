use super::*;
use crate::lyrics::LyricDelay;

impl App {
    pub fn library_mut(&mut self) -> &mut Library {
        Arc::make_mut(&mut self.library)
    }

    pub fn playlists_mut(&mut self) -> &mut Playlists {
        Arc::make_mut(&mut self.playlists)
    }

    pub fn signals_mut(&mut self) -> &mut Signals {
        Arc::make_mut(&mut self.signals)
    }

    pub(crate) fn reconcile_personal_state(
        &self,
        playlists: &Playlists,
    ) -> Result<crate::personal_state::PersonalStateV2, crate::personal_state::PersonalStateError>
    {
        match &self.personal_state.device_id {
            Some(device_id) => crate::personal_state::reconcile_runtime_as(
                &self.personal_state.ledger,
                device_id,
                &self.library,
                playlists,
                &self.signals,
                &self.station,
            ),
            None => crate::personal_state::reconcile_runtime(
                &self.personal_state.ledger,
                &self.library,
                playlists,
                &self.signals,
                &self.station,
            ),
        }
    }
}

pub struct AudioEq {
    pub preset: EqPreset,
    pub bands: [f64; eq::BANDS],
    pub normalize: bool,
    pub seek_seconds: f64,
    pub local_crossfade: crate::crossfade::LocalCrossfade,
    pub overlap_support: crate::crossfade::OverlapSupport,
}

impl Default for AudioEq {
    fn default() -> Self {
        Self {
            preset: EqPreset::default(),
            bands: [0.0; eq::BANDS],
            normalize: false,
            seek_seconds: crate::config::SEEK_SECONDS_DEFAULT,
            local_crossfade: crate::crossfade::LocalCrossfade::Off,
            overlap_support: crate::crossfade::OverlapSupport::Untried,
        }
    }
}

#[derive(Default)]
pub struct RenderBridges {
    pub list_viewport_rows: Cell<u16>,
    /// Bridged from render because text zoom rescales the virtual grid without a resize event.
    pub ui_tier: Cell<crate::ui::layout::UiTier>,
    pub library_scroll: crate::ui::scroll::ScrollState,
    pub search_scroll: crate::ui::scroll::ScrollState,
    pub local_find_scroll: crate::ui::scroll::ScrollState,
    pub ai_transcript_scroll: crate::ui::scroll::ScrollState,
    pub ai_transcript_copy_lines: RefCell<Arc<[Arc<str>]>>,
    pub ai_scroll: crate::ui::scroll::ScrollState,
    pub settings_scroll: crate::ui::scroll::ScrollState,
    pub settings_list_len: Cell<Option<usize>>,
    /// Rendered `(first_selectable, focused, expanded_detail_end)` display rows.
    pub settings_focus: Cell<Option<(usize, usize, usize)>>,
    pub settings_keys_scroll: [crate::ui::scroll::ScrollState; 2],
    pub help_scroll: crate::ui::scroll::ScrollState,
    pub marquee_key: Cell<Option<(ScrollSurface, usize)>>,
    pub marquee_origin: Cell<u64>,
    /// Reset at top of render; keeps animation clock ticking independently of animation toggles.
    pub marquee_ran: Cell<bool>,
    pub marquee_cache: RefCell<crate::ui::marquee::MarqueeCache>,
    pub canvas_active: Cell<bool>,
    pub canvas_heavy_active: Cell<bool>,
    pub atlas_globe: Cell<Option<crate::atlas::raster::CellRect>>,
    pub atlas_panel: Cell<Option<crate::atlas::raster::CellRect>>,
    pub atlas_raster: RefCell<Option<crate::ui::views::atlas::RasterCache>>,
}

impl RenderBridges {
    pub fn reset_settings_scroll(&self) {
        self.settings_scroll.reset();
        self.settings_list_len.set(None);
        self.settings_focus.set(None);
        self.settings_keys_scroll[0].reset();
        self.settings_keys_scroll[1].reset();
    }
}

pub struct FxState {
    pub(in crate::app) until: u64,
    pub toast: Option<u64>,
    pub track_intro: Option<u64>,
    pub volume: Option<u64>,
    pub like: Option<u64>,
    pub seek: Option<u64>,
    pub switch: Option<(u64, Mode)>,
    pub tabbar: Option<u64>,
    pub list: Option<(u64, Mode)>,
    pub popup: Option<u64>,
    pub lyric: Option<u64>,
    pub pause: Option<u64>,

    pub(in crate::app) last_track_id: Option<String>,
    pub(in crate::app) last_volume: i64,
    pub(in crate::app) last_liked: bool,
    pub(in crate::app) last_mode: Mode,
    pub(in crate::app) last_ui_tier: crate::ui::layout::UiTier,
    pub(in crate::app) last_library_tab: LibraryTab,
    pub(in crate::app) last_settings_tab: Option<SettingsTab>,
    pub(in crate::app) last_open_playlist: Option<String>,
    pub(in crate::app) last_searching: bool,
    pub(in crate::app) last_popup_mask: u32,
    pub(in crate::app) last_lyric_index: Option<usize>,
    pub(in crate::app) last_paused: bool,
}

impl FxState {
    pub(in crate::app) fn new(volume: i64) -> Self {
        Self {
            until: 0,
            toast: None,
            track_intro: None,
            volume: None,
            like: None,
            seek: None,
            switch: None,
            tabbar: None,
            list: None,
            popup: None,
            lyric: None,
            pause: None,
            last_track_id: None,
            last_volume: volume,
            last_liked: false,
            last_mode: Mode::Player,
            last_ui_tier: crate::ui::layout::UiTier::default(),
            last_library_tab: LibraryTab::default(),
            last_settings_tab: None,
            last_open_playlist: None,
            last_searching: false,
            last_popup_mask: 0,
            last_lyric_index: None,
            last_paused: false,
        }
    }

    pub(in crate::app) fn cancel(&mut self) {
        self.until = 0;
        self.toast = None;
        self.track_intro = None;
        self.volume = None;
        self.like = None;
        self.seek = None;
        self.switch = None;
        self.tabbar = None;
        self.list = None;
        self.popup = None;
        self.lyric = None;
        self.pause = None;
    }
}

#[derive(Default)]
pub struct Status {
    pub text: String,
    pub(in crate::app) set_at: Option<Instant>,
    pub kind: StatusKind,
}

#[derive(Default)]
pub struct Dropdowns {
    pub eq_open: bool,
    pub streaming_open: bool,
    pub search_source_open: bool,
}

#[derive(Default)]
pub struct Session {
    pub plays: u32,
    pub last_activity_at: Option<i64>,
}

#[derive(Default)]
pub struct Video {
    pub proc: Option<crate::util::process_tree::OwnedProcessTree>,
    pub paused_audio: bool,
    pub generation: u64,
    pub ipc_path: Option<String>,
}

#[derive(Default)]
pub struct Playback {
    pub(crate) clock: yututui_core::clock::PositionClock,
    pub duration: Option<f64>,
    pub paused: bool,
    pub volume: i64,
    /// Cleared on direct volume changes so unmute never restores a stale level.
    pub pre_mute_volume: Option<i64>,
    pub speed: f64,
    pub(in crate::app) skip_policy: yututui_core::sponsorblock::SkipPolicy,
    pub(in crate::app) ab_loop: yututui_core::ab_loop::AbLoopState,
    pub stream_now_playing: Option<StreamNowPlaying>,
    pub audio_codec: Option<String>,
    pub file_format: Option<String>,
    pub cache_time: Option<f64>,
    /// mpv stops updating `demuxer-cache-time` when the buffer saturates, so old timestamps mean unknown.
    pub cache_time_at: Option<Instant>,
    pub chapters: Vec<crate::player::Chapter>,
    /// Read chapters via `App::loaded_chapters` to hide stale chapters from prior tracks.
    pub chapters_track: Option<String>,
    pub loaded: Option<crate::player::PlaybackLoad>,
    pub overlap_fired: bool,
    pub(crate) long_form_seek_runtime: Option<crate::player::SyncedLongFormSeekStatus>,
    pub(crate) request_quality: crate::player::diagnostics::request_quality::RequestQualityMonitor,
}

impl Playback {
    #[cfg(test)]
    pub(crate) fn playback_quality_counters(
        &self,
    ) -> yututui_core::playback_outcome::PlaybackQualityCounters {
        self.request_quality.counters()
    }

    #[cfg(test)]
    pub(crate) fn check_playback_quality_invariants(&self) -> bool {
        self.request_quality.check_invariants()
    }

    pub fn time_pos(&self) -> Option<f64> {
        self.clock.time_pos()
    }

    pub fn time_pos_at(&self) -> Option<Instant> {
        self.clock.time_pos_at()
    }

    pub fn position_epoch(&self) -> u64 {
        self.clock.epoch()
    }

    #[doc(hidden)]
    pub fn seed_time_pos(&mut self, time_pos: Option<f64>) {
        let clock = self.clock;
        self.clock
            .set_raw(time_pos, clock.time_pos_at(), clock.epoch());
    }

    #[doc(hidden)]
    pub fn seed_time_pos_at(&mut self, time_pos_at: Option<Instant>) {
        let clock = self.clock;
        self.clock
            .set_raw(clock.time_pos(), time_pos_at, clock.epoch());
    }
}

#[derive(Default)]
pub struct Prefetch {
    pub resolved: super::prefetch::PrefetchCache,
    pub last_load_prefetched: bool,
    pub loaded_video_id: Option<String>,
    pub watch_retry_attempted: HashSet<String>,
    pub recent_failures: VecDeque<Instant>,
    pub disabled_until: Option<Instant>,
    /// Logical generation advances on admitted loads; replacements advance file generation only.
    pub source_recovery: crate::player::recovery::RecoveryPlanner,
    pub source_logical_generation: u64,
    pub source_file_generation: u64,
}

/// Session mpv keeps its spawn-time `ytdl_path`, so post-update retries must use a resolved direct URL.
#[derive(Default)]
pub struct YtdlpHeal {
    pub pending_video_id: Option<String>,
    pub pending_is_load_retry: bool,
    pub cookies_rejected_unshown: bool,
    /// yt-dlp reports rejected cookies only during resolution, so the first YouTube load resolves once.
    pub cookie_check_pending: bool,
    pub attempted: HashSet<String>,
    pub load_retry_attempted: HashSet<String>,
    pub last_check: Option<Instant>,
}

#[derive(Default)]
pub struct Downloads {
    pub active: HashMap<String, DownloadState>,
    pub(in crate::app) sources: HashMap<String, Song>,
    pub(in crate::app) pending: std::collections::VecDeque<Song>,
    pub(in crate::app) dispatched: usize,
    pub(in crate::app) auto_organize_rows: HashMap<String, HashSet<u32>>,
}

pub struct SpotifyPicker {
    pub items: Vec<crate::transfer::actor::PickerPlaylist>,
    pub selected: usize,
}

#[derive(Default)]
pub struct RecordingSettingsPopup {
    pub row: usize,
    pub editing_dir: bool,
    pub dir_cursor: TextCursor,
    pub rect: Cell<Option<Rect>>,
}

#[derive(Default)]
pub struct RecordingsBrowser {
    pub selected: usize,
    pub rect: Cell<Option<Rect>>,
}

pub const RECORDING_POPUP_ROWS: usize = 7;

#[derive(Default)]
pub struct Lyrics {
    pub visible: bool,
    pub loading: bool,
    pub track: Option<TrackLyrics>,
    pub delay: LyricDelay,
    pub delay_video_id: Option<String>,
    pub active_index: Option<usize>,
    /// Defers the 3s OSD deadline until the first visible full-Player frame.
    pub initial_osd_pending: bool,
    pub delay_osd_until: Option<Instant>,
}

#[derive(Default)]
pub struct SearchState {
    pub input: String,
    pub input_cursor: TextCursor,
    pub source: SearchSource,
    pub select_all: bool,
    pub focus: SearchFocus,
    pub results: Vec<Song>,
    pub selected: usize,
    pub anchor: usize,
    /// When non-empty, overrides `anchor..=selected`; consumers clamp stale indices.
    pub picked: BTreeSet<usize>,
    pub searching: bool,
    pub failed: bool,
    pub request_id: u64,
    pub kind: SearchKind,
    pub artist: Option<ArtistPageState>,
}

#[derive(Default)]
pub struct AiState {
    pub available: bool,
    pub model: GeminiModel,
    pub messages: Vec<AiMessage>,
    pub(crate) transcript_revision: u64,
    /// Prevents a thread-local render cache from being shared across distinct `App` instances.
    pub(crate) transcript_cache_token: Arc<()>,
    pub input: String,
    pub input_cursor: TextCursor,
    pub select_all: bool,
    pub thinking: bool,
    pub suggestions: Vec<Song>,
    pub suggestions_selected: usize,
    pub focus: AiFocus,
}

#[derive(Default)]
pub struct RomanizationRuntime {
    pub cache: crate::romanize::RomanizeCache,
    pub pending: HashSet<String>,
    pub next_request_id: u64,
    pub min_valid_request_id: u64,
}

#[derive(Default)]
pub struct ArtState {
    pub picker: Option<Picker>,
    pub protocol: RefCell<Option<ThreadProtocol>>,
    pub rect: Cell<Option<Rect>>,
    pub(in crate::app) resize_tx: Option<tokio::sync::mpsc::Sender<ResizeRequest>>,
    pub(in crate::app) source: Option<Arc<DynamicImage>>,
    pub dims: (u32, u32),
    pub(in crate::app) video_id: Option<String>,
    pub loading: bool,
    /// Triggers `Terminal::clear()` on change so native graphics leave no popup residue.
    pub(in crate::app) overlay_mask: u32,
    pub(in crate::app) force_clear_next_frame: bool,
    /// Windows Terminal can composite graphics one frame after text overlays; reinforce clears briefly.
    pub(in crate::app) overlay_refresh_clear_frames: u8,
    pub(in crate::app) geometry_key: Option<(
        crate::config::PlayerBarPosition,
        bool,
        crate::ui::layout::UiTier,
    )>,
}

#[derive(Default)]
pub struct StreamingRuntime {
    pub last_extend: Option<Instant>,
    pub pending: bool,
    pub(crate) pending_pool_request_id: Option<u64>,
    /// Any admitted queue mutation invalidates the in-flight refill chain.
    pub(crate) pending_queue_revision: Option<u64>,
    pub(crate) pending_detached_seed: Option<String>,
    pub pending_rerank: Option<PendingRerank>,
    pub consecutive_failures: u8,
    pub(crate) pending_why_gem: Option<super::why_gem::PendingWhyGemBatch>,
    pub(crate) next_request_id: u64,
    pub session_events: std::collections::VecDeque<SessionEvent>,
    pub(crate) ai_cache: HashMap<u64, (Vec<super::why_gem::WhyGemPick>, Instant)>,
    pub cooc_cache: Option<(u64, Cooc)>,
    pub taste: crate::streaming::SessionTaste,
    pub feedback_in_flight: bool,
    pub last_feedback_at: Option<Instant>,
}

#[derive(Default)]
pub struct LibraryView {
    pub tab: LibraryTab,
    pub selected: usize,
    pub anchor: usize,
    pub picked: BTreeSet<usize>,
    pub downloaded: Vec<Song>,
    /// Rescans can swap same-length lists with different contents, so caches key on revision.
    pub downloaded_rev: u64,
    pub confirm_delete: Option<Vec<PathBuf>>,
    pub filter_query: String,
    pub filter_cursor: TextCursor,
    pub filter_editing: bool,
    pub open_playlist: Option<String>,
    pub create_input: Option<String>,
    pub create_cursor: TextCursor,
    pub confirm_playlist_delete: Option<String>,
    pub confirm_download: Option<Vec<Song>>,
}

pub struct PlaylistPicker {
    pub songs: Vec<Song>,
    /// `0..len` are playlists; `len` is "New playlist".
    pub cursor: usize,
    pub naming: Option<String>,
    pub naming_cursor: TextCursor,
}

#[derive(Default)]
pub struct SearchFilterPopup {
    pub open: bool,
    pub query: String,
    pub input_cursor: TextCursor,
    pub cursor: usize,
    pub(in crate::app) matches: Vec<usize>,
    pub rect: Cell<Option<Rect>>,
    pub scroll: crate::ui::scroll::ScrollState,
}

impl SearchFilterPopup {
    pub(in crate::app) fn open_fresh(&mut self) {
        self.open = true;
        self.query.clear();
        self.input_cursor = TextCursor::default();
        self.cursor = 0;
        self.matches.clear();
        self.scroll.reset();
    }

    pub(in crate::app) fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.input_cursor = TextCursor::default();
        self.cursor = 0;
        self.matches.clear();
        self.rect.set(None);
        self.scroll.reset();
    }
}

#[derive(Default)]
pub struct QueuePopup {
    pub open: bool,
    pub cursor: usize,
    pub anchor: usize,
    pub rect: Cell<Option<Rect>>,
    pub scroll: crate::ui::scroll::ScrollState,
}

pub(in crate::app) fn effective_selection_indices(
    picked: &std::collections::BTreeSet<usize>,
    selected: usize,
    anchor: usize,
    len: usize,
) -> Vec<usize> {
    if len == 0 {
        return Vec::new();
    }
    if !picked.is_empty() {
        return picked.iter().copied().filter(|&i| i < len).collect();
    }
    let lo = selected.min(anchor);
    if lo >= len {
        return Vec::new();
    }
    let hi = selected.max(anchor).min(len - 1);
    (lo..=hi).collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DragSurface {
    Queue,
    Library,
    Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DragSelection {
    pub surface: DragSurface,
    pub anchor: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PendingDoubleClickSelection {
    pub surface: DragSurface,
    pub row: usize,
    pub indices: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AiTranscriptDrag {
    pub anchor: usize,
    pub cursor: usize,
    pub moved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScrollbarDrag {
    pub surface: ScrollSurface,
    pub rect: Rect,
    pub content_len: usize,
    pub viewport: usize,
    pub grab: u16,
    /// Set only for Local Find, whose row set can swap asynchronously during a drag.
    pub local_find_stamp: Option<LocalFindPointerStamp>,
}

#[derive(Default)]
pub struct Interaction {
    pub(in crate::app) context_menu_press: bool,
    pub(in crate::app) context_menu_click: Option<(u16, u16)>,
    pub(in crate::app) color_picker_click: Option<(u16, u16)>,
    pub(in crate::app) why_gem_click: Option<(u16, u16)>,
    pub(in crate::app) pending_double_click_selection: Option<PendingDoubleClickSelection>,
    pub(in crate::app) drag_selection: Option<DragSelection>,
    pub(in crate::app) drag_scrollbar: Option<ScrollbarDrag>,
    pub(crate) ai_transcript_drag: Option<AiTranscriptDrag>,
    pub(in crate::app) seekbar_scrub: Option<SeekbarScrub>,
    pub(in crate::app) recording_drag: Option<(usize, Rect)>,
    pub(in crate::app) nav_repeat: NavRepeat,
    pub(in crate::app) pointer_motion: bool,
}

#[derive(Clone)]
pub(in crate::app) struct SeekbarScrub {
    pub(in crate::app) queue_revision: u64,
    pub(in crate::app) track_id: Option<String>,
    pub(in crate::app) position_epoch: u64,
    pub(in crate::app) duration: f64,
    pub(in crate::app) area: Rect,
    pub(in crate::app) column: u16,
    pub(in crate::app) target: f64,
    pub(in crate::app) awaiting_admission: bool,
}

#[derive(Default)]
pub struct RadioMode {
    pub(in crate::app) normal_mode_theme: Option<ThemeConfig>,
    pub(in crate::app) radio_mode_theme: Option<ThemeConfig>,
    pub(in crate::app) normal_mode_queue: Option<QueueSnapshot>,
    pub(in crate::app) radio_mode_queue: Option<QueueSnapshot>,
    pub pending_radio_mode_confirm: Option<RadioModeConfirm>,
    pub atlas: crate::app::atlas::AtlasState,
}

#[derive(Default)]
pub struct LocalUi {
    pub section: LocalSection,
    pub pane: LocalPane,
    pub selected: usize,
    pub anchor: usize,
    pub drill: Vec<LocalDrill>,
    pub filter_query: String,
    pub filter_cursor: TextCursor,
    pub filter_editing: bool,
}

#[derive(Default)]
pub struct LocalIndexRuntime {
    pub index: Arc<crate::local::LocalIndex>,
    pub revision: u64,
    pub index_path: Option<PathBuf>,
    pub loaded: bool,
    pub loading: bool,
    pub scanning: bool,
    /// `Some(true)` upgrades a queued rescan to a full rebuild; `Some(false)` runs incremental.
    pub(in crate::app) pending_rescan: Option<bool>,
    pub progress: Option<crate::local::LocalScanProgress>,
    pub last_summary: Option<crate::local::LocalScanSummary>,
    pub load_errors: Vec<crate::local::ScanError>,
    pub errors: Vec<crate::local::ScanError>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum LocalFindFocus {
    #[default]
    Input,
    Results,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFindDrill {
    pub title: String,
    pub source: crate::local::find::LocalFindHitId,
    pub track_ids: Vec<crate::local::LocalTrackId>,
    pub corpus_revision: crate::local::find::LocalFindCorpusRevision,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalFindBulkAction {
    Play,
    Enqueue,
    ShufflePlay,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFindBulkConfirm {
    pub action: LocalFindBulkAction,
    pub track_ids: Vec<crate::local::LocalTrackId>,
    pub accepted_count: usize,
    pub result_generation: u64,
    pub corpus_revision: crate::local::find::LocalFindCorpusRevision,
    pub queue_revision: u64,
    pub capacity_recalculated: bool,
}

pub struct LocalFindRefine {
    pub open: bool,
    pub row: usize,
    pub draft_scope: crate::local::find::LocalFindScope,
    pub draft_sort: crate::local::find::LocalFindSort,
    pub rect: Cell<Option<Rect>>,
    pub help_scroll: crate::ui::scroll::ScrollState,
}

impl Default for LocalFindRefine {
    fn default() -> Self {
        Self {
            open: false,
            row: 0,
            draft_scope: crate::local::find::LocalFindScope::All,
            draft_sort: crate::local::find::LocalFindSort::Relevance,
            rect: Cell::new(None),
            help_scroll: crate::ui::scroll::ScrollState::default(),
        }
    }
}

pub struct LocalFindState {
    pub query: String,
    pub input_cursor: TextCursor,
    pub select_all: bool,
    pub focus: LocalFindFocus,
    pub scope: crate::local::find::LocalFindScope,
    pub sort: crate::local::find::LocalFindSort,
    pub selected: usize,
    pub return_section: LocalSection,
    pub parse_error: Option<String>,
    pub searching: bool,
    pub reset_selection_on_result: bool,
    pub request_id: u64,
    pub corpus_generation: u64,
    pub(in crate::app) building_revision: Option<crate::local::find::LocalFindCorpusRevision>,
    pub(in crate::app) corpus: Option<Arc<crate::local::find::LocalFindCorpus>>,
    pub snapshot: Option<crate::local::find::LocalFindSnapshot>,
    pub drill: Option<LocalFindDrill>,
    pub refine_popup: LocalFindRefine,
    pub pending_bulk_confirm: Option<LocalFindBulkConfirm>,
    pub pending_rebuild_confirm: bool,
}

impl Default for LocalFindState {
    fn default() -> Self {
        Self {
            query: String::new(),
            input_cursor: TextCursor::default(),
            select_all: false,
            focus: LocalFindFocus::Input,
            scope: crate::local::find::LocalFindScope::All,
            sort: crate::local::find::LocalFindSort::Relevance,
            selected: 0,
            return_section: LocalSection::Home,
            parse_error: None,
            searching: false,
            reset_selection_on_result: false,
            request_id: 0,
            corpus_generation: 0,
            building_revision: None,
            corpus: None,
            snapshot: None,
            drill: None,
            refine_popup: LocalFindRefine::default(),
            pending_bulk_confirm: None,
            pending_rebuild_confirm: false,
        }
    }
}

impl LocalFindState {
    /// Retains the reusable corpus while advancing tokens to invalidate in-flight worker results.
    pub(in crate::app) fn clear_transient_for_exit(&mut self) {
        let corpus = self.corpus.take();
        let request_id = self.request_id.wrapping_add(1).max(1);
        let corpus_generation = self.corpus_generation.wrapping_add(1).max(1);
        *self = Self::default();
        self.request_id = request_id;
        self.corpus_generation = corpus_generation;
        self.corpus = corpus;
    }
}

#[derive(Clone)]
pub(crate) struct LocalRowsSnapshot {
    pub(in crate::app) data: std::rc::Rc<super::local::LocalRowsData>,
    pub(in crate::app) total_len: usize,
}

impl LocalRowsSnapshot {
    pub(crate) fn rows(&self) -> &[crate::local::LocalRowId] {
        self.data.rows.as_ref()
    }

    pub(crate) fn total_len(&self) -> usize {
        self.total_len
    }
}

#[derive(Default)]
pub struct LocalMode {
    pub ui: LocalUi,
    pub index: LocalIndexRuntime,
    pub find: LocalFindState,
    pub(in crate::app) normal_mode_theme: Option<ThemeConfig>,
    pub(in crate::app) local_mode_theme: Option<ThemeConfig>,
    pub(in crate::app) rows_revision: Cell<u64>,
    pub(in crate::app) rows_cache: RefCell<Option<super::local::LocalRowsCache>>,
    pub(in crate::app) import_files_fingerprint_cache:
        RefCell<super::local::LocalImportFilesFingerprintCache>,
    pub(in crate::app) normal_mode_queue: Option<QueueSnapshot>,
    pub(in crate::app) local_mode_queue: Option<QueueSnapshot>,
    pub pending_confirm: Option<LocalModeConfirm>,
    /// Shared token namespace prevents deferred-admission ABA across cancelled confirmations.
    pub(in crate::app) next_transition_token: u64,
    pub(in crate::app) pending_confirm_token: Option<u64>,
    /// Single-flight claim so a second Enter cannot steal the first intent's continuation.
    pub(in crate::app) pending_intent_token: Option<u64>,
    pub pending_organize_confirm: Option<LocalOrganizeConfirm>,
    pub pending_accept_all_confirm: Option<LocalImportAcceptAllConfirm>,
    pub pending_import_record_delete: Option<String>,
    pub(in crate::app) pending_import_reviews: HashMap<String, u64>,
    pub(in crate::app) next_import_review_op_id: u64,
    pub(in crate::app) pending_import_search: Option<LocalImportSearchContinuation>,
}

pub struct Animation {
    pub(in crate::app) anim_frame: u64,
    pub(in crate::app) anim_draw_credit: u16,
    pub(in crate::app) anim_last_draw_fps: u16,
    pub(in crate::app) last_shown_sec: i64,
    pub(in crate::app) last_shown_cache_sec: i64,
}

impl Default for Animation {
    fn default() -> Self {
        Self {
            anim_frame: 0,
            anim_draw_credit: 0,
            anim_last_draw_fps: 0,
            last_shown_sec: -1,
            last_shown_cache_sec: -1,
        }
    }
}

#[derive(Default)]
pub struct Overlays {
    pub context_menu: Option<ContextMenuState>,
    pub command_palette: Option<crate::app::command_palette::CommandPaletteState>,
    pub help_visible: bool,
    pub mouse_help_visible: bool,
    pub key_conflict: Option<Conflict>,
    pub pending_settings_confirm: Option<SettingsConfirm>,
    pub spotify_picker: Option<SpotifyPicker>,
    pub audio_output_picker: Option<AudioOutputPicker>,
    pub recording_settings: Option<RecordingSettingsPopup>,
    pub recordings_browser: Option<RecordingsBrowser>,
    pub about_visible: bool,
    pub about_icon: RefCell<
        Option<(
            ratatui::style::Color,
            Option<ProtocolType>,
            StatefulProtocol,
        )>,
    >,
    pub update_status: Option<crate::update::UpdateStatus>,
    pub why_gem_video_id: Option<String>,
    pub(crate) why_gem_queue_index: Option<usize>,
    /// Any queue membership/order mutation closes the card rather than retargeting duplicate rows.
    pub(crate) why_gem_queue_revision: Option<u64>,
    pub station_card: Option<StationCard>,
    pub listening: Option<ListeningDialog>,
    pub now_playing_overlay: Option<NowPlayingOverlay>,
    pub(in crate::app) now_playing_cache: super::now_playing::NowPlayingCache,
    pub(in crate::app) now_playing_seq: u64,
}

#[derive(Default)]
pub struct StationCard {
    pub input: String,
    pub cursor: TextCursor,
    pub selected: usize,
}
