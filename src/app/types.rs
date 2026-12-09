use super::*;

#[path = "types/library.rs"]
mod library;
pub use library::LibraryTab;
#[path = "types/scroll_surface.rs"]
mod scroll_surface;
pub use scroll_surface::ScrollSurface;
#[path = "types/mouse_target.rs"]
mod mouse_target;
pub use mouse_target::{MouseButtonRegion, MouseTarget};

/// Candidate is not installed into live playlists until this persistence generation confirms.
pub struct TransferPlaylistCommit {
    pub(crate) request: crate::transfer::actor::LocalPlaylistRequest,
    pub(crate) owner_base_revision: u64,
    pub(crate) candidate: crate::playlists::Playlists,
    pub(crate) kind: TransferPlaylistCommitKind,
}

pub(crate) enum TransferPlaylistCommitKind {
    Apply {
        patch: crate::transfer::local_playlist::LocalPlaylistPatch,
        outcome: crate::transfer::local_playlist::LocalPlaylistWriteOutcome,
    },
    /// Reasserts the live snapshot after a stale write; replies with `error` only after exact restore.
    RestoreThenFail {
        error: crate::transfer::local_playlist::LocalPlaylistStoreError,
        retry_attempt: u8,
    },
}

pub struct TransferPlaylistPersistence {
    pub(crate) commit: Box<TransferPlaylistCommit>,
    pub(crate) persistence: crate::persist::TargetFlushOutcome,
    pub(crate) personal_state: crate::personal_state::PersonalStateV2,
}

pub enum DownloadMsg {
    Progress {
        video_id: String,
        percent: f64,
    },
    ImportProgress {
        context: crate::download::ImportDownloadContext,
        percent: f64,
    },
    Done {
        video_id: String,
        path: String,
    },
    ImportDone {
        context: crate::download::ImportDownloadContext,
        path: String,
    },
    Error {
        video_id: String,
        error: String,
    },
    ImportError {
        context: crate::download::ImportDownloadContext,
        error: String,
    },
    Rejected {
        tracking_key: String,
        error: String,
    },
    DirError {
        error: String,
    },
}

pub enum DownloadCmd {
    Start(Box<Song>),
    Scan(PathBuf),
    SetDir(PathBuf),
    Delete { paths: Vec<PathBuf>, root: PathBuf },
}

pub enum Msg {
    Noop,
    Key(KeyEvent),
    MouseClick {
        col: u16,
        row: u16,
        multi: bool,
    },
    MouseDoubleClick {
        col: u16,
        row: u16,
    },
    MouseRightClick {
        col: u16,
        row: u16,
    },
    MouseRightDoubleClick {
        col: u16,
        row: u16,
    },
    MouseDrag {
        col: u16,
        row: u16,
    },
    MouseMove {
        col: u16,
        row: u16,
    },
    MouseLeftUp,
    MouseScroll {
        up: bool,
        col: u16,
        row: u16,
        ctrl: bool,
    },
    Resize,
    /// Zoom-adjusted logical grid; unlike `Resize`, lets the reducer leave Mini immediately.
    TerminalResize {
        width: u16,
        height: u16,
    },
    Focus(bool),
    Quit,
    Autoplay,
    ApiModeResolved {
        mode: crate::api::ApiMode,
        had_cookie: bool,
    },
    StatusTick,
    AutomaticSyncTick,
    LyricsTick,
    AnimTick,
    Player(PlayerMsg),
    RecordingTick,
    SleepTick,
    Recorder(crate::recorder::job::RecorderEvent),
    Search(SearchMsg),
    Server(ServerEvent),
    Data(DataMsg),
    Local(LocalMsg),
    LyricsResult {
        video_id: String,
        lines: std::sync::Arc<[LyricLine]>,
    },
    ArtworkResult {
        video_id: String,
        quality: Option<crate::config::AlbumArtQuality>,
        image: Option<DynamicImage>,
    },
    ArtworkResized(ResizeResponse),
    Download(DownloadMsg),
    DownloadsDeleted {
        root: PathBuf,
        deleted: Vec<PathBuf>,
        failed: usize,
    },
    PersistFailed {
        store: crate::persist::StoreKind,
        error: String,
    },
    #[rustfmt::skip]
    PersonalStatePersisted { revision: u64, state_identity: String },
    Streaming(StreamingMsg),
    Ai(AiMsg),
    /// For v8 sessions, sending this reply enqueues it before the run loop's same-turn observation.
    Remote(
        crate::remote::proto::RemoteCommand,
        crate::remote::server::RemoteReply,
    ),
    Media(crate::media::MediaCommand),
    MediaArtworkReady(crate::media::artwork::MediaArtworkReady),
    TrackResolved {
        seq: u64,
        result: Result<Vec<Song>, String>,
    },
    Scrobble(crate::scrobble::ScrobbleEvent),
    Tools(crate::tools::ToolsEvent),
    UpdateChecked(crate::update::UpdateStatus),
    YtdlpHealResult {
        video_id: String,
        updated: bool,
    },
    ResolveFailed {
        video_id: String,
    },
    Transfer(crate::transfer::actor::TransferEvent),
    Atlas(crate::app::atlas::AtlasMsg),
}

pub enum DataMsg {
    DownloadsScanned(crate::library::DownloadScan),
    PersonalDataExport(PersonalDataExportMsg),
    TransferPlaylistPersisted(Box<TransferPlaylistPersistence>),
    PersonalSyncPrepared(Box<PersonalSyncPrepared>),
    PersonalSyncPersisted(Box<PersonalSyncPersisted>),
    SyncActivationPersisted(Box<SyncActivationPersisted>),
    SyncUi(SyncUiEvent),
}

pub enum PersonalDataExportMsg {
    Finished {
        result: Result<PathBuf, String>,
        /// Kept on owner completion so busy state clears before a remote client can retry.
        reply: Option<crate::remote::RemoteReply>,
    },
}

#[derive(Debug, Default)]
pub(crate) struct PersonalDataExportState {
    pub(crate) in_progress: bool,
}

/// Projected to allowlisted `ExportSnapshot` on the blocking worker before any disk write.
pub struct PersonalDataExportSources {
    pub(crate) personal_state: crate::personal_state::PersonalStateV2,
    pub(crate) personal_state_device_id: Option<crate::personal_state::DeviceId>,
    pub(crate) config: Config,
    pub(crate) library: Library,
    pub(crate) playlists: Playlists,
    pub(crate) signals: Signals,
    pub(crate) station: StationStore,
}

pub enum FetchCmd {
    Lyrics(crate::lyrics::LyricsRequest),
    SponsorBlock(crate::sponsorblock::SponsorBlockRequest),
}

pub enum DataCmd {
    ScanDownloads(PathBuf),
    PersonalDataExport(PersonalDataExportCmd),
    PersonalSync {
        action: PersonalSyncAction,
        attempt: u8,
        personal_state: Box<crate::personal_state::PersonalStateV2>,
        revision_guard: crate::sync::OwnerRevisionGuard,
        reply: PersonalSyncReply,
    },
    SyncUi(SyncUiCommand),
}

pub enum PersonalDataExportCmd {
    Export {
        directory: PathBuf,
        schema: u32,
        sources: Box<PersonalDataExportSources>,
        reply: Option<crate::remote::RemoteReply>,
    },
}

pub enum Cmd {
    /// Intents commit projected UI state only after the runtime admits the whole batch.
    PlayerControl(PlayerControl),
    Recorder(crate::recorder::job::RecorderJob),
    VideoConnect {
        ipc_path: String,
        generation: u64,
        bindings: Vec<crate::player::video::VideoKeyBinding>,
    },
    VideoLoad(String),
    VideoTogglePause,
    VideoToggleFullscreen,
    VideoToggleMute,
    UpdateSeen {
        tag: String,
    },
    Search(SearchCmd),
    MusicServer(MusicServerCommand),
    ServerLibrary(ServerLibraryCommand),
    Persist(PersistCmd),
    Data(DataCmd),
    Download(DownloadCmd),
    Local(LocalCmd),
    Fetch(FetchCmd),
    FetchArtwork {
        video_id: String,
        source: ArtSource,
    },
    Resolve {
        video_id: String,
        watch_url: String,
    },
    /// Must start a fresh resolve; an identical in-flight prefetch must not satisfy it.
    ResolveForSelfHeal {
        video_id: String,
        watch_url: String,
    },
    YtdlpSelfHeal {
        video_id: String,
        tools: crate::config::ToolsConfig,
    },
    DesktopNotify {
        title: String,
        body: String,
    },
    SummarizeFeedback {
        digest: String,
    },
    RomanizeTitles {
        request_id: u64,
        items: Vec<RomanizeItem>,
    },
    AskAi {
        prompt: String,
        context: Box<AiContext>,
    },
    ResolveTrack {
        seq: u64,
        query: String,
        config: SearchConfig,
    },
    StreamingFallback {
        request_id: u64,
        seed: String,
        seed_video_id: String,
        exclude_ids: Vec<String>,
        mode: StreamingMode,
        config: SearchConfig,
    },
    StreamingPreflight {
        request_id: u64,
        seed_video_id: String,
        picks: Vec<Song>,
        fallback: Vec<Song>,
        mode: StreamingMode,
        config: streaming::StreamingConfig,
    },
    AiRerank {
        request_id: u64,
        seed_video_id: String,
        prompt: String,
    },
    SetAiModel(GeminiModel),
    ReloadAi {
        key: Option<String>,
        model: GeminiModel,
        assistant_enabled: bool,
    },
    Scrobble(ScrobbleCmd),
    Transfer(crate::transfer::actor::TransferCmd),
    Atlas(crate::atlas::fetch::AtlasCmd),
}

pub enum ScrobbleCmd {
    AuthStart,
    Reconfigure(Box<crate::scrobble::ScrobbleSettings>),
}

pub enum PersistCmd {
    Library,
    Downloads,
    Signals,
    RomanizedTitles,
    ClearRomanizedTitles,
    Config(Box<Config>),
    Playlists,
    StationProfile,
    TransferPlaylistCommit(Box<TransferPlaylistCommit>),
    PersonalSyncCommit(Box<PersonalSyncCommit>),
    SyncActivationCommit(Box<SyncActivationCommit>),
}

#[derive(Debug, Clone)]
pub enum LocalCmd {
    LoadIndex {
        index_path: Option<PathBuf>,
    },
    ScanRoots {
        roots: Vec<crate::local::LocalScanRoot>,
        index_path: Option<PathBuf>,
        previous: crate::local::LocalIndex,
    },
    ReviewImport {
        op_id: u64,
        session_id: String,
        source_order: u32,
        action: ImportReviewAction,
    },
    ReviewImportAcceptAll {
        op_id: u64,
        session_id: String,
    },
    BuildFindCorpus {
        generation: u64,
        tracks: Vec<crate::local::LocalTrack>,
        playlists: Vec<crate::local::find::LocalFindPlaylistInput>,
        revision: crate::local::find::LocalFindCorpusRevision,
        options: crate::local::find::LocalFindCorpusOptions,
    },
    EvaluateFind {
        request_id: u64,
        generation: u64,
        corpus: Arc<crate::local::find::LocalFindCorpus>,
        query: crate::local::find::LocalFindQuery,
        scope: crate::local::find::LocalFindScope,
        sort: crate::local::find::LocalFindSort,
    },
    CancelFindEvaluations,
}

#[derive(Debug, Clone)]
pub enum LocalMsg {
    IndexLoaded {
        index_path: Option<PathBuf>,
        index: crate::local::LocalIndex,
        warnings: Vec<crate::local::ScanError>,
    },
    ScanFinished {
        index_path: Option<PathBuf>,
        result: crate::local::LocalScanResult,
    },
    ScanProgress(crate::local::LocalScanProgress),
    ScanFailed {
        error: String,
    },
    ImportReviewFinished {
        op_id: u64,
        session_id: String,
        source_order: u32,
        action: ImportReviewAction,
        result: Result<crate::transfer::review_action::ReviewActionSummary, String>,
        elapsed_ms: u128,
    },
    ImportReviewAcceptAllFinished {
        op_id: u64,
        session_id: String,
        result: Result<crate::transfer::review_action::ReviewBatchSummary, String>,
        elapsed_ms: u128,
    },
    FindCorpusReady {
        generation: u64,
        corpus: Arc<crate::local::find::LocalFindCorpus>,
    },
    FindResultsReady {
        request_id: u64,
        generation: u64,
        snapshot: crate::local::find::LocalFindSnapshot,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportReviewAction {
    AcceptFirst,
    ChooseNext,
    Reject,
    Skip,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnboardingAction {
    Noop,
    Primary,
    Back,
    Skip,
    ConfirmSkip,
    CancelSkip,
    ChooseLanguage(crate::i18n::Language),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalFindPointerView {
    Launchpad,
    Recovery,
    Results,
    Drill(crate::local::find::LocalFindHitId),
}

/// Both generations and `rows_len` are required because corpus, query, and drill lengths vary independently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFindPointerStamp {
    pub corpus_generation: u64,
    pub result_generation: u64,
    pub view: LocalFindPointerView,
    pub rows_len: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiRole {
    User,
    Ai,
    Error,
}

pub struct AiMessage {
    pub role: AiRole,
    pub text: String,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, Default)]
pub enum AiFocus {
    #[default]
    Input,
    Suggestions,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamNowPlaying {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub raw: String,
}

impl StreamNowPlaying {
    pub fn label(&self) -> String {
        match (&self.title, &self.artist) {
            (Some(title), Some(artist)) => format!("{title} — {artist}"),
            (Some(title), None) => title.clone(),
            _ => self.raw.clone(),
        }
    }
}

/// `shortlist` validates returned ids against hallucination; `local_pick` fills missing slots.
pub struct PendingRerank {
    pub(crate) request_id: u64,
    pub(crate) seed_video_id: String,
    pub(crate) mode: StreamingMode,
    pub(crate) shortlist: Vec<Song>,
    pub(crate) local_pick: Vec<Song>,
    pub(crate) cid_map: Vec<crate::streaming::PackedCand>,
    pub(crate) cache_key: u64,
}

#[derive(Debug, Clone)]
pub struct SessionEvent {
    pub(crate) artist_key: String,
    pub(crate) outcome: Outcome,
    pub(crate) completion: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    FullPlay,
    Skip,
    QuickSkip,
    Like,
    Dislike,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DownloadState {
    Running(u8),
    Done,
    Failed,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Mode {
    Player,
    Search,
    Library,
    Settings,
    Ai,
    Artist,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum ActiveSearchSurface {
    Normal,
    Radio,
    Local,
}

pub struct TrackLyrics {
    pub video_id: Arc<str>,
    pub lines: std::sync::Arc<[LyricLine]>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadioModeConfirm {
    Enter,
    Exit,
}

impl RadioModeConfirm {
    pub fn title(self) -> &'static str {
        match self {
            RadioModeConfirm::Enter => {
                t!(
                    " Confirm radio mode ",
                    " 라디오 모드 확인 ",
                    " ラジオモード確認 "
                )
            }
            RadioModeConfirm::Exit => {
                t!(
                    " Confirm normal mode ",
                    " 일반 모드 확인 ",
                    " 通常モード確認 "
                )
            }
        }
    }

    pub fn prompt(self) -> &'static str {
        match self {
            RadioModeConfirm::Enter => {
                t!(
                    "Switch to dedicated Radio mode?",
                    "라디오 전용 모드로 전환할까요?",
                    "ラジオ専用モードに切り替えますか?"
                )
            }
            RadioModeConfirm::Exit => t!(
                "Leave Radio mode?",
                "라디오 모드에서 나갈까요?",
                "ラジオモードを終了しますか?"
            ),
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            RadioModeConfirm::Enter => t!(
                "Search becomes Radio Browser only; Library shows radio favorites and history.",
                "검색은 Radio Browser만, 라이브러리는 라디오 좋아요와 히스토리만 표시됩니다.",
                "検索はRadio Browserのみ、ライブラリはラジオの高評価と履歴のみ表示します。"
            ),
            RadioModeConfirm::Exit => t!(
                "Your normal theme, Search sources, Library tabs, and queue return.",
                "일반 테마, 검색 소스, 라이브러리 탭, 큐가 돌아옵니다.",
                "通常のテーマ、検索ソース、ライブラリタブ、キューが元に戻ります。"
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalModeConfirm {
    Enter,
    Exit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalImportSearchContinuation {
    pub confirmation_token: u64,
    pub query: String,
    pub session_id: String,
    pub row_id: String,
    pub source_order: u32,
    pub source_revision: u64,
}

impl LocalModeConfirm {
    pub fn title(self) -> &'static str {
        match self {
            LocalModeConfirm::Enter => t!(
                " Confirm local player ",
                " 로컬 플레이어 확인 ",
                " ローカルプレイヤー確認 "
            ),
            LocalModeConfirm::Exit => t!(
                " Confirm library mode ",
                " 라이브러리 모드 확인 ",
                " ライブラリモード確認 "
            ),
        }
    }

    pub fn prompt(self) -> &'static str {
        match self {
            LocalModeConfirm::Enter => t!(
                "Switch to Local Player mode?",
                "로컬 플레이어 모드로 전환할까요?",
                "ローカルプレイヤーモードに切り替えますか?"
            ),
            LocalModeConfirm::Exit => {
                t!(
                    "Leave Local Player mode?",
                    "로컬 플레이어 모드에서 나갈까요?",
                    "ローカルプレイヤーモードを終了しますか?"
                )
            }
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            LocalModeConfirm::Enter => t!(
                "Browse downloaded local audio in an immersive Library shell.",
                "라이브러리 안에서 다운로드된 로컬 오디오를 전용 화면으로 탐색합니다.",
                "ライブラリ内でダウンロード済みのローカル音声を専用画面で閲覧します。"
            ),
            LocalModeConfirm::Exit => t!(
                "Return to the normal Library tabs.",
                "일반 라이브러리 탭으로 돌아갑니다.",
                "通常のライブラリタブに戻ります。"
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalOrganizeConfirm {
    pub session_id: String,
    pub root: PathBuf,
    pub move_count: u32,
    pub already_count: u32,
    pub skipped_count: u32,
}

impl LocalOrganizeConfirm {
    pub fn title(&self) -> &'static str {
        t!(
            " Commit import files ",
            " 임포트 파일 커밋 ",
            " インポートファイルのコミット "
        )
    }

    pub fn prompt(&self) -> String {
        match crate::i18n::current() {
            crate::i18n::Language::Korean => {
                format!("{}개 파일을 로컬 라이브러리로 이동할까요?", self.move_count)
            }
            crate::i18n::Language::Japanese => format!(
                "{}件のファイルをローカルライブラリに移動しますか?",
                self.move_count
            ),
            _ => format!(
                "Move {} import file{} into the local library?",
                self.move_count,
                if self.move_count == 1 { "" } else { "s" }
            ),
        }
    }

    pub fn detail(&self) -> String {
        match crate::i18n::current() {
            crate::i18n::Language::Korean => format!(
                "{} -> {}  (이미 정리됨 {}, 건너뜀 {})",
                self.session_id,
                self.root.display(),
                self.already_count,
                self.skipped_count
            ),
            crate::i18n::Language::Japanese => format!(
                "{} -> {}  (整理済み {}, スキップ {})",
                self.session_id,
                self.root.display(),
                self.already_count,
                self.skipped_count
            ),
            _ => format!(
                "{} -> {}  ({} already, {} skipped)",
                self.session_id,
                self.root.display(),
                self.already_count,
                self.skipped_count
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalImportAcceptAllConfirm {
    pub session_id: String,
    pub candidate_count: u32,
    pub ready_count: u32,
    pub total_count: u32,
    pub local_count: u32,
    pub review_left: u32,
    pub missing_left: u32,
}

impl LocalImportAcceptAllConfirm {
    pub fn title(&self) -> &'static str {
        t!(
            " Mark all Ready ",
            " 전체 준비 완료 표시 ",
            " 全件を準備完了にマーク "
        )
    }

    pub fn prompt(&self) -> String {
        match crate::i18n::current() {
            crate::i18n::Language::Korean => format!(
                "안전한 후보 {}개를 준비 완료로 표시할까요?",
                self.candidate_count
            ),
            crate::i18n::Language::Japanese => {
                format!("安全な候補{}件を準備完了にしますか?", self.candidate_count)
            }
            _ => format!(
                "Mark {} safe candidate{} Ready for this playlist?",
                self.candidate_count,
                if self.candidate_count == 1 { "" } else { "s" },
            ),
        }
    }

    pub fn detail(&self) -> String {
        match crate::i18n::current() {
            crate::i18n::Language::Korean => format!(
                "준비 {}/{} · 로컬 {}/{} · 남을 검토 {} · 누락 {}",
                self.ready_count,
                self.total_count,
                self.local_count,
                self.total_count,
                self.review_left,
                self.missing_left
            ),
            crate::i18n::Language::Japanese => format!(
                "準備 {}/{} · ローカル {}/{} · 確認残り {} · 欠落 {}",
                self.ready_count,
                self.total_count,
                self.local_count,
                self.total_count,
                self.review_left,
                self.missing_left
            ),
            _ => format!(
                "Ready {}/{} · Local {}/{} · review left {} · missing {}",
                self.ready_count,
                self.total_count,
                self.local_count,
                self.total_count,
                self.review_left,
                self.missing_left
            ),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum LocalSection {
    #[default]
    Home,
    Tracks,
    Albums,
    Artists,
    Genres,
    Folders,
    SmartLists,
    ScanErrors,
    ImportSessions,
    Inbox,
}

impl LocalSection {
    pub const ALL: [Self; 10] = [
        Self::Home,
        Self::Tracks,
        Self::Albums,
        Self::Artists,
        Self::Genres,
        Self::Folders,
        Self::SmartLists,
        Self::ScanErrors,
        Self::ImportSessions,
        Self::Inbox,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Home => t!("Home", "홈", "ホーム"),
            Self::Tracks => t!("Tracks", "곡", "曲"),
            Self::Albums => t!("Albums", "앨범", "アルバム"),
            Self::Artists => t!("Artists", "아티스트", "アーティスト"),
            Self::Genres => t!("Genres", "장르", "ジャンル"),
            Self::Folders => t!("Folders", "폴더", "フォルダー"),
            Self::SmartLists => t!("Smart Lists", "스마트 목록", "スマートリスト"),
            Self::ScanErrors => t!("Scan Errors", "스캔 오류", "スキャンエラー"),
            Self::ImportSessions => t!("Import Sessions", "임포트 세션", "インポートセッション"),
            Self::Inbox => t!("Inbox", "인박스", "インボックス"),
        }
    }

    pub fn from_digit(ch: char) -> Option<Self> {
        let digit = ch.to_digit(10)?;
        let index = if digit == 0 {
            9
        } else {
            digit.checked_sub(1)? as usize
        };
        Self::ALL.get(index).copied()
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum LocalPane {
    Sidebar,
    #[default]
    List,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalDrill {
    Album(crate::local::LocalAlbumId),
    Artist(crate::local::LocalArtistId),
    Genre(String),
    Folder(PathBuf),
    Smart(crate::local::LocalSmartList),
    ImportSession(String),
}

/// Stream ICY fields are untrusted external text and must remain data-only downstream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NowPlayingOverlayState {
    Playing {
        artist: Option<String>,
        title: String,
    },
    StationContent,
    NoMetadata,
}

#[derive(Debug, Clone)]
pub struct NowPlayingOverlay {
    pub station_id: String,
    pub station_label: String,
    pub raw_title: String,
    pub state: NowPlayingOverlayState,
    pub resolved: Option<Song>,
    pub resolving: bool,
    pub resolve_seq: u64,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, Default)]
pub enum SearchFocus {
    #[default]
    Input,
    Results,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArtistSection {
    #[default]
    Songs,
    Albums,
}

pub struct ArtistPageState {
    pub page: crate::api::ArtistPage,
    pub section: ArtistSection,
    pub songs_selected: usize,
    pub albums_selected: usize,
    pub songs_scroll: crate::ui::scroll::ScrollState,
    pub albums_scroll: crate::ui::scroll::ScrollState,
}

impl ArtistPageState {
    pub fn new(page: crate::api::ArtistPage) -> Self {
        let section = if page.songs.is_empty() && !page.albums.is_empty() {
            ArtistSection::Albums
        } else {
            ArtistSection::Songs
        };
        Self {
            page,
            section,
            songs_selected: 0,
            albums_selected: 0,
            songs_scroll: crate::ui::scroll::ScrollState::default(),
            albums_scroll: crate::ui::scroll::ScrollState::default(),
        }
    }

    pub fn section_rows(&self) -> &[Song] {
        match self.section {
            ArtistSection::Songs => &self.page.songs,
            ArtistSection::Albums => &self.page.albums,
        }
    }

    pub fn section_selected(&self) -> usize {
        let (sel, len) = match self.section {
            ArtistSection::Songs => (self.songs_selected, self.page.songs.len()),
            ArtistSection::Albums => (self.albums_selected, self.page.albums.len()),
        };
        sel.min(len.saturating_sub(1))
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy, Default)]
pub enum SearchKind {
    #[default]
    Songs,
    Playlists,
    Artists,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StatusKind {
    #[default]
    Error,
    Info,
}
