use std::path::{Path, PathBuf};

use crate::ai::GeminiModel;
use crate::config::{
    AlbumArtQuality, AnimationsConfig, BeginnerTutorialProgress, Config, LocalRootConfig,
    LongFormSeekOptimization, MPV_CACHE_BACK_DEFAULT, MPV_CACHE_FORWARD_DEFAULT, SpotifyImportMode,
    default_cookies_file, default_download_dir,
};
use crate::eq::{self, EqPreset};
use crate::i18n::Language;
use crate::keymap::{Action, KeyContext, KeyMap};
use crate::mousemap::MouseMap;
use crate::search_source::SearchConfig;
use crate::streaming::{CuratingMode, StreamingMode};
use crate::t;
use crate::theme::{ThemeConfig, ThemeRole};
use crate::util::text_edit::TextCursor;

mod actions;
mod atlas;
pub use atlas::AtlasField;
mod color_picker;
mod display;
mod field_help;
mod field_meta;
mod sections;
pub use field_help::anim_cost;
use sections::{
    accounts_sections, ai_sections, general_sections, graphics_sections, playback_sections,
};
pub mod sync;
pub use actions::{FieldKind, PersonalDataExportStatus};
pub use color_picker::{
    COLOR_PICKER_CHOICE_COUNT, ColorPickerChoice, ColorPickerSelection, ColorPickerState,
    color_picker_choice,
};

pub const BAND_GAIN_STEP: f64 = 1.0;
pub const SPEED_STEP: f64 = 0.1;
pub const SEEK_SECONDS_STEP: f64 = 1.0;
pub const ANIM_FPS_STEP: u16 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsTab {
    General,
    Playback,
    Keys,
    Graphics,
    Ai,
    Accounts,
    Sync,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 7] = [
        SettingsTab::General,
        SettingsTab::Playback,
        SettingsTab::Keys,
        SettingsTab::Graphics,
        SettingsTab::Ai,
        SettingsTab::Accounts,
        SettingsTab::Sync,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsTab::General => t!("General", "일반", "全般"),
            SettingsTab::Playback => t!("Playback", "재생", "再生"),
            SettingsTab::Keys => t!("Hotkeys", "핫키", "ホットキー"),
            SettingsTab::Graphics => t!("Graphics", "그래픽", "グラフィック"),
            SettingsTab::Ai => t!("DJ Gem", "DJ Gem", "DJ Gem"),
            SettingsTab::Accounts => t!("Accounts", "계정", "アカウント"),
            SettingsTab::Sync => t!("Sync", "동기화", "同期"),
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&t| t == self).unwrap_or(0)
    }

    pub fn stepped(self, forward: bool) -> Self {
        let n = Self::ALL.len();
        let i = self.index();
        let j = if forward {
            (i + 1) % n
        } else {
            (i + n - 1) % n
        };
        Self::ALL[j]
    }

    pub fn fields(self) -> Vec<Field> {
        match self {
            SettingsTab::General => vec![
                Field::BeginnerMode,
                Field::Language,
                Field::SearchSource,
                Field::StreamingSource,
                Field::SearchYoutube,
                Field::SearchSoundCloud,
                Field::SearchAudius,
                Field::AudiusAppName,
                Field::SearchJamendo,
                Field::JamendoClientId,
                Field::SearchInternetArchive,
                Field::SearchRadioBrowser,
                Field::CookiesFile,
                Field::DownloadDir,
                Field::LocalIncludeDownloadDir,
                Field::LocalMusicRoot,
                Field::LocalMusicRootRecursive,
                Field::Mouse,
                Field::AlbumArt,
                Field::PlayerBarPosition,
                Field::BigText,
                Field::AutoplayOnStart,
                Field::EnqueueNext,
                Field::UpdateCheck,
                Field::ExportPersonalData,
                Field::ResetKeybindings,
                Field::ResetAll,
            ],
            SettingsTab::Playback => {
                let mut f = vec![
                    Field::Speed,
                    Field::SeekInterval,
                    Field::MouseWheelVolume,
                    Field::Gapless,
                    Field::MediaControls,
                    Field::AutoContinueVideos,
                    Field::SkipNonMusic,
                    Field::VideoLayout,
                    Field::AlbumArtQuality,
                    Field::LocalCrossfade,
                    // Keep last in "Now Playing" so section partition counts match.
                    Field::RadioRecording,
                ];
                f.extend(AtlasField::ALL.map(Field::Atlas));
                f.extend([
                    Field::AudioBackend,
                    Field::AudioOutput,
                    Field::LongFormSeekOptimization,
                    Field::EqPreset,
                ]);
                f.extend((0..eq::BANDS).map(Field::Band));
                f.push(Field::Normalize);
                f
            }
            SettingsTab::Graphics => {
                let mut f = vec![Field::RetroMode, Field::ThemePreset, Field::BackgroundNone];
                f.extend(ThemeRole::ALL.iter().copied().map(Field::ThemeColor));
                f.extend([
                    Field::AnimMaster,
                    Field::AnimPauseUnfocused,
                    Field::AnimFps,
                    Field::AnimErrorShake,
                    Field::AnimLikeBurst,
                    Field::AnimTrackIntro,
                    Field::AnimSeekFlash,
                    Field::AnimPauseFlash,
                    Field::AnimVolumeFlash,
                    Field::AnimToast,
                    Field::AnimAboutFx,
                    Field::AnimPopupFade,
                    Field::AnimTabs,
                    Field::AnimStagger,
                    Field::AnimActivity,
                    Field::AnimCaret,
                    Field::AnimSelection,
                    Field::AnimTimeGlow,
                    Field::AnimHeart,
                    Field::AnimSpinner,
                    Field::AnimControls,
                    Field::AnimEqBars,
                    Field::AnimSeekbar,
                    Field::AnimProgressSparkle,
                    Field::AnimTitle,
                    Field::AnimLyrics,
                    Field::AnimBorderChase,
                    Field::AnimBorder,
                    Field::AnimBounce,
                    Field::AnimComets,
                    Field::AnimSnow,
                    Field::AnimStarfield,
                    Field::AnimFireflies,
                    Field::AnimCube,
                    Field::AnimAquarium,
                    Field::AnimWaves,
                    Field::AnimVisualizer,
                    Field::AnimFireworks,
                    Field::AnimRain,
                    Field::AnimLife,
                    Field::AnimPipes,
                    Field::AnimDonut,
                    Field::AnimPlasma,
                ]);
                f
            }
            SettingsTab::Ai => vec![
                Field::AiEnabled,
                Field::GeminiModel,
                Field::ApiKey,
                Field::DjGemLanguage,
                Field::RomanizedTitles,
                Field::ClearRomanizedTitleCache,
                Field::AutoplayStreaming,
                Field::CuratingMode,
                Field::StreamingMode,
            ],
            SettingsTab::Accounts => vec![
                Field::LastfmEnabled,
                Field::LastfmConnect,
                Field::LastfmLoveSync,
                Field::ListenBrainzEnabled,
                Field::ListenBrainzToken,
                Field::SpotifyClientId,
                Field::SpotifyRedirectPort,
                Field::SpotifyConnect,
                Field::SpotifyImportMode,
                Field::SpotifyImport,
                Field::ScrobbleLocalFiles,
            ],
            SettingsTab::Keys | SettingsTab::Sync => Vec::new(),
        }
    }

    pub fn sections(self) -> Vec<(&'static str, usize)> {
        match self {
            SettingsTab::General => general_sections(),
            SettingsTab::Playback => playback_sections(),
            SettingsTab::Graphics => graphics_sections(),
            SettingsTab::Accounts => accounts_sections(),
            SettingsTab::Ai => ai_sections(),
            SettingsTab::Keys | SettingsTab::Sync => Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Atlas(AtlasField),
    BeginnerMode,
    Language,
    SearchSource,
    StreamingSource,
    SearchYoutube,
    SearchSoundCloud,
    SearchAudius,
    AudiusAppName,
    SearchJamendo,
    JamendoClientId,
    SearchInternetArchive,
    SearchRadioBrowser,
    CookiesFile,
    DownloadDir,
    LocalIncludeDownloadDir,
    LocalMusicRoot,
    LocalMusicRootRecursive,
    Mouse,
    AlbumArt,
    PlayerBarPosition,
    AutoplayOnStart,
    EnqueueNext,
    UpdateCheck,
    ExportPersonalData,
    ResetKeybindings,
    ResetAll,
    BigText,
    Speed,
    SeekInterval,
    MouseWheelVolume,
    Gapless,
    MediaControls,
    AutoContinueVideos,
    SkipNonMusic,
    VideoLayout,
    AlbumArtQuality,
    LocalCrossfade,
    RadioRecording,
    AudioBackend,
    AudioOutput,
    // Hidden compatibility fields; not rendered as rows.
    AudioMpvOutput,
    AudioMpvDevice,
    LongFormSeekOptimization,
    // Hidden legacy config/remote compatibility fields.
    AudioMpvCacheForward,
    AudioMpvCacheBack,
    EqPreset,
    Band(usize),
    Normalize,
    AiEnabled,
    GeminiModel,
    ApiKey,
    DjGemLanguage,
    RomanizedTitles,
    ClearRomanizedTitleCache,
    AutoplayStreaming,
    CuratingMode,
    StreamingMode,
    RetroMode,
    ThemePreset,
    BackgroundNone,
    ThemeColor(ThemeRole),
    AnimMaster,
    AnimFps,
    AnimPauseUnfocused,
    AnimTitle,
    AnimHeart,
    AnimSeekbar,
    AnimSpinner,
    AnimEqBars,
    AnimControls,
    AnimBorder,
    AnimTrackIntro,
    AnimLyrics,
    AnimToast,
    AnimVolumeFlash,
    AnimLikeBurst,
    AnimSeekFlash,
    AnimPauseFlash,
    AnimErrorShake,
    AnimSelection,
    AnimStagger,
    AnimCaret,
    AnimTabs,
    AnimPopupFade,
    AnimActivity,
    AnimAboutFx,
    AnimTimeGlow,
    AnimProgressSparkle,
    AnimBorderChase,
    AnimRain,
    AnimDonut,
    AnimVisualizer,
    AnimStarfield,
    AnimBounce,
    AnimComets,
    AnimSnow,
    AnimFireflies,
    AnimCube,
    AnimAquarium,
    AnimWaves,
    AnimFireworks,
    AnimLife,
    AnimPipes,
    AnimPlasma,
    LastfmEnabled,
    LastfmConnect,
    LastfmLoveSync,
    ListenBrainzEnabled,
    ListenBrainzToken,
    ScrobbleLocalFiles,
    SpotifyClientId,
    SpotifyRedirectPort,
    SpotifyConnect,
    SpotifyImportMode,
    SpotifyImport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsConfirm {
    RetroMode,
    ResetKeybindings,
    ResetAll,
    ClearRomanizedTitleCache,
    LastfmDisconnect,
    SpotifyDisconnect,
    /// Activating the row clears the buffer for a new key, so confirm before editing.
    EditApiKey,
}

impl SettingsConfirm {
    pub fn title(self) -> &'static str {
        match self {
            SettingsConfirm::RetroMode => {
                t!(
                    " Confirm retro mode ",
                    " 레트로 모드 확인 ",
                    " レトロモードの確認 "
                )
            }
            SettingsConfirm::ResetKeybindings => {
                t!(
                    " Confirm reset keybindings ",
                    " 단축키 초기화 확인 ",
                    " ショートカット初期化の確認 "
                )
            }
            SettingsConfirm::ResetAll => {
                t!(
                    " Confirm reset all settings ",
                    " 모든 설정 초기화 확인 ",
                    " 全設定初期化の確認 "
                )
            }
            SettingsConfirm::ClearRomanizedTitleCache => {
                t!(
                    " Confirm clear title cache ",
                    " 제목 캐시 삭제 확인 ",
                    " キャッシュ削除の確認 "
                )
            }
            SettingsConfirm::LastfmDisconnect => {
                t!(
                    " Confirm Last.fm disconnect ",
                    " Last.fm 연결 해제 확인 ",
                    " Last.fm 連携解除の確認 "
                )
            }
            SettingsConfirm::SpotifyDisconnect => {
                t!(
                    " Confirm Spotify disconnect ",
                    " Spotify 연결 해제 확인 ",
                    " Spotify 連携解除の確認 "
                )
            }
            SettingsConfirm::EditApiKey => {
                t!(
                    " Edit API key ",
                    " API 키 수정 확인 ",
                    " APIキー編集の確認 "
                )
            }
        }
    }

    pub fn prompt(self, enabling: bool) -> &'static str {
        match self {
            SettingsConfirm::RetroMode if enabling => {
                t!(
                    "Enable Retro mode?",
                    "레트로 모드를 켤까요?",
                    "レトロモードをオンにしますか?"
                )
            }
            SettingsConfirm::RetroMode => t!(
                "Disable Retro mode?",
                "레트로 모드를 끌까요?",
                "レトロモードをオフにしますか?"
            ),
            SettingsConfirm::ResetKeybindings => {
                t!(
                    "Reset every keybinding to default?",
                    "모든 단축키를 기본값으로 되돌릴까요?",
                    "すべてのショートカットを初期化しますか?"
                )
            }
            SettingsConfirm::ResetAll => {
                t!(
                    "Restore every setting to its default?",
                    "모든 설정을 기본값으로 되돌릴까요?",
                    "すべての設定を初期化しますか?"
                )
            }
            SettingsConfirm::ClearRomanizedTitleCache => {
                t!(
                    "Clear the romanized title cache?",
                    "로마자 제목 캐시를 삭제할까요?",
                    "ローマ字タイトルキャッシュを削除しますか?"
                )
            }
            SettingsConfirm::LastfmDisconnect => {
                t!(
                    "Disconnect Last.fm?",
                    "Last.fm 연결을 해제할까요?",
                    "Last.fmの連携を解除しますか?"
                )
            }
            SettingsConfirm::SpotifyDisconnect => {
                t!(
                    "Disconnect Spotify?",
                    "Spotify 연결을 해제할까요?",
                    "Spotifyの連携を解除しますか?"
                )
            }
            SettingsConfirm::EditApiKey => {
                t!(
                    "Edit the Gemini API key?",
                    "Gemini API 키를 수정할까요?",
                    "Gemini APIキーを編集しますか?"
                )
            }
        }
    }

    pub fn detail(self, enabling: bool) -> &'static str {
        match self {
            SettingsConfirm::RetroMode if enabling => t!(
                "This switches the UI to English and the Retro theme.",
                "UI가 영어와 레트로 테마로 전환됩니다.",
                "UIが英語とレトロテーマに切り替わります。"
            ),
            SettingsConfirm::RetroMode => t!(
                "Theme and language stay as they are until changed.",
                "테마와 언어는 직접 바꾸기 전까지 유지됩니다.",
                "テーマと言語は変更するまでそのまま維持されます。"
            ),
            SettingsConfirm::ResetKeybindings => t!(
                "The edited keymap will be replaced in this settings draft.",
                "현재 설정 초안의 단축키가 모두 교체됩니다.",
                "編集中のショートカットがすべて置き換わります。"
            ),
            SettingsConfirm::ResetAll => t!(
                "Keybindings, theme, language, and API key included.",
                "단축키, 테마, 언어, API 키 포함.",
                "ショートカット、テーマ、言語、APIキーを含みます。"
            ),
            SettingsConfirm::ClearRomanizedTitleCache => t!(
                "Only generated title/artist overlays are removed.",
                "생성된 제목/아티스트 표시 캐시만 삭제됩니다.",
                "生成されたタイトル/アーティスト表示のキャッシュのみ削除されます。"
            ),
            SettingsConfirm::LastfmDisconnect => t!(
                "Scrobbling stops; queued scrobbles are kept until you reconnect.",
                "스크로블이 중단됩니다. 대기 중 스크로블은 재연결까지 보관돼요.",
                "スクロブルが停止します。待機中のスクロブルは再連携まで保持されます。"
            ),
            SettingsConfirm::SpotifyDisconnect => t!(
                "Removes the saved token; the Client ID stays configured.",
                "저장된 토큰이 삭제됩니다. 클라이언트 ID는 유지돼요.",
                "保存されたトークンが削除されます。クライアントIDは維持されます。"
            ),
            SettingsConfirm::EditApiKey => t!(
                "The field clears for a fresh key; leave it empty to keep the current one.",
                "새 키 입력을 위해 칸이 비워져요. 비워두면 기존 키가 유지돼요.",
                "新しいキー入力のため欄が空になります。空のままなら現在のキーが維持されます。"
            ),
        }
    }
}

pub fn freq_label(i: usize) -> String {
    let hz = eq::BAND_FREQS.get(i).copied().unwrap_or(0);
    if hz >= 1000 {
        format!("{} kHz", hz / 1000)
    } else {
        format!("{hz} Hz")
    }
}

// No Debug: holds plaintext gemini_api_key.
#[derive(Clone)]
pub struct SettingsDraft {
    pub beginner_mode: bool,
    pub restart_beginner_tutorial: bool,
    pub cookies_file: String,
    pub download_dir: String,
    pub local_include_download_dir: bool,
    pub local_music_root: String,
    pub local_music_root_recursive: bool,
    pub search: SearchConfig,
    pub mouse: bool,
    pub album_art: bool,
    pub album_art_quality: AlbumArtQuality,
    pub player_bar_position: crate::config::PlayerBarPosition,
    pub autoplay_on_start: bool,
    pub enqueue_next: bool,
    pub update_check_enabled: bool,
    pub atlas: crate::config::AtlasConfig,
    pub speed: f64,
    pub seek_seconds: f64,
    pub local_crossfade: crate::crossfade::LocalCrossfade,
    pub big_text: bool,
    pub big_text_percent: u16,
    pub mouse_wheel_volume: bool,
    pub gapless: bool,
    pub media_controls: bool,
    pub auto_continue_videos: bool,
    pub skip_non_music: bool,
    pub video_layout: crate::config::VideoOverlay,
    pub audio_backend: crate::config::AudioBackend,
    pub audio_mpv_output: String,
    pub audio_mpv_device: String,
    pub long_form_seek_optimization: LongFormSeekOptimization,
    pub audio_mpv_cache_forward: String,
    pub audio_mpv_cache_back: String,
    pub autoplay_streaming: bool,
    pub curating_mode: CuratingMode,
    pub streaming_mode: StreamingMode,
    pub eq_preset: EqPreset,
    pub eq_bands: [f64; eq::BANDS],
    pub normalize: bool,
    pub gemini_model: GeminiModel,
    pub gemini_api_key: String,
    pub ai_enabled: bool,
    pub romanized_titles: bool,
    pub dj_gem_language: crate::i18n::DjGemLanguage,
    pub theme: ThemeConfig,
    pub retro_mode: bool,
    pub language: Language,
    pub animations: AnimationsConfig,
    pub lastfm_enabled: bool,
    pub lastfm_love_sync: bool,
    pub lastfm_session_key: String,
    pub lastfm_username: String,
    pub listenbrainz_enabled: bool,
    pub listenbrainz_token: String,
    pub scrobble_local_files: bool,
    pub spotify_client_id: String,
    pub spotify_redirect_port: String,
    pub spotify_import_mode: SpotifyImportMode,
    pub spotify_connected: bool,
    /// Saved token exists, but Client ID is missing or mismatched.
    pub spotify_stale: bool,
    pub spotify_username: String,
    pub recording_mode: crate::recorder::RecordingMode,
    pub recording_min_seconds: u32,
    pub recording_max_seconds: u32,
    pub recording_dir: String,
    pub recording_past_tracks: usize,
    pub recording_notify: bool,
}

impl SettingsDraft {
    pub fn text_value(&self, field: Field) -> Option<&str> {
        match field {
            Field::CookiesFile => Some(&self.cookies_file),
            Field::DownloadDir => Some(&self.download_dir),
            Field::LocalMusicRoot => Some(&self.local_music_root),
            Field::AudioMpvOutput => Some(&self.audio_mpv_output),
            Field::AudioMpvDevice => Some(&self.audio_mpv_device),
            Field::AudioMpvCacheForward => Some(&self.audio_mpv_cache_forward),
            Field::AudioMpvCacheBack => Some(&self.audio_mpv_cache_back),
            Field::AudiusAppName => self.search.audius_app_name.as_deref(),
            Field::JamendoClientId => self.search.jamendo_client_id.as_deref(),
            Field::ApiKey => Some(&self.gemini_api_key),
            Field::ListenBrainzToken => Some(&self.listenbrainz_token),
            Field::SpotifyClientId => Some(&self.spotify_client_id),
            Field::SpotifyRedirectPort => Some(&self.spotify_redirect_port),
            Field::ThemeColor(role) => self
                .theme
                .active_overrides()
                .get(role.id())
                .map(String::as_str),
            _ => None,
        }
    }

    pub fn apply_to(&self, cfg: &mut Config) {
        cfg.beginner_mode = self.beginner_mode;
        if self.beginner_mode && self.restart_beginner_tutorial {
            cfg.beginner_tutorial = BeginnerTutorialProgress::start();
        }
        cfg.cookies_file = blank_to_none(&self.cookies_file).map(PathBuf::from);
        cfg.download_dir = blank_to_none(&self.download_dir).map(PathBuf::from);
        cfg.local.include_download_dir = Some(self.local_include_download_dir);
        set_first_local_root(cfg, &self.local_music_root, self.local_music_root_recursive);
        cfg.search = self.search.clone().normalized();
        cfg.mouse = Some(self.mouse);
        cfg.album_art = Some(self.album_art);
        cfg.album_art_quality = self.album_art_quality;
        cfg.player_bar_position = Some(self.player_bar_position);
        cfg.atlas = self.atlas.clone();
        cfg.autoplay_on_start = Some(self.autoplay_on_start);
        cfg.enqueue_next = Some(self.enqueue_next);
        cfg.speed = Some(self.speed);
        cfg.seek_seconds = Some(self.seek_seconds);
        cfg.local_crossfade_secs = Some(self.local_crossfade.as_secs_f64());
        // ON preserves an existing custom zoom (>100%); OFF resets to 100%.
        cfg.text_zoom = Some(if self.big_text {
            cfg.text_zoom
                .filter(|&p| p > 100)
                .unwrap_or(self.big_text_percent)
        } else {
            100
        });
        cfg.mouse_wheel_volume = Some(self.mouse_wheel_volume);
        cfg.gapless = Some(self.gapless);
        cfg.update_check_enabled = self.update_check_enabled;
        cfg.media_controls = Some(self.media_controls);
        cfg.auto_continue_videos = Some(self.auto_continue_videos);
        cfg.streaming.skip_non_music = Some(self.skip_non_music);
        cfg.video_layout = self.video_layout;
        cfg.audio.backend = self.audio_backend;
        cfg.audio.mpv.output = blank_to_none(&self.audio_mpv_output);
        cfg.audio.mpv.device = blank_to_none(&self.audio_mpv_device);
        cfg.audio.mpv.long_form_seek_optimization = self.long_form_seek_optimization;
        cfg.audio.mpv.cache_forward = blank_to_none(&self.audio_mpv_cache_forward)
            .unwrap_or_else(|| MPV_CACHE_FORWARD_DEFAULT.to_owned());
        cfg.audio.mpv.cache_back = blank_to_none(&self.audio_mpv_cache_back)
            .unwrap_or_else(|| MPV_CACHE_BACK_DEFAULT.to_owned());
        cfg.audio.mpv.mark_cache_defaults_current();
        cfg.recording.mode = self.recording_mode;
        cfg.recording.min_duration_secs = self.recording_min_seconds;
        cfg.recording.max_duration_secs = self
            .recording_max_seconds
            .max(self.recording_min_seconds + 1);
        cfg.recording.track_directory =
            blank_to_none(&self.recording_dir).map(std::path::PathBuf::from);
        cfg.recording.past_tracks_count = self.recording_past_tracks;
        cfg.recording.notify = self.recording_notify;
        cfg.autoplay_streaming = Some(self.autoplay_streaming);
        cfg.streaming.mode = self.streaming_mode;
        cfg.streaming.ai.enabled = self.curating_mode.uses_ai();
        cfg.eq_preset = self.eq_preset;
        cfg.eq_bands = if self.eq_bands == self.eq_preset.gains() {
            None
        } else {
            Some(self.eq_bands)
        };
        cfg.normalize = Some(self.normalize);
        cfg.gemini_model = self.gemini_model;
        cfg.gemini_api_key = blank_to_none(&self.gemini_api_key);
        cfg.ai_enabled = Some(self.ai_enabled);
        cfg.romanized_titles = Some(self.romanized_titles);
        // Persist raw choice; retro mode overrides to English at read time.
        cfg.dj_gem_language = self.dj_gem_language;
        cfg.retro_mode = self.retro_mode;
        // Retro mode forces English UI for basic TTY fonts while keeping the edited theme.
        cfg.theme = self.theme.normalized();
        cfg.language = if self.retro_mode {
            Language::English
        } else {
            self.language
        };
        cfg.animations = self.animations;
        cfg.scrobble.lastfm.enabled = Some(self.lastfm_enabled);
        cfg.scrobble.lastfm.love_sync = Some(self.lastfm_love_sync);
        cfg.scrobble.lastfm.session_key = blank_to_none(&self.lastfm_session_key);
        cfg.scrobble.lastfm.username = blank_to_none(&self.lastfm_username);
        cfg.scrobble.listenbrainz.enabled = Some(self.listenbrainz_enabled);
        cfg.scrobble.listenbrainz.token = blank_to_none(&self.listenbrainz_token);
        cfg.scrobble.local_files = Some(self.scrobble_local_files);
        cfg.spotify.client_id = blank_to_none(&self.spotify_client_id);
        cfg.spotify.redirect_port = self.spotify_redirect_port.trim().parse::<u16>().ok();
        cfg.spotify.import_mode = self.spotify_import_mode;
    }
}

fn display_path(path: &Path) -> String {
    if let Some(user_dirs) = directories::UserDirs::new()
        && let Ok(stripped) = path.strip_prefix(user_dirs.home_dir())
    {
        let mut shortened = PathBuf::from("~");
        shortened.push(stripped);
        return shortened.display().to_string();
    }
    path.display().to_string()
}

// No Debug: holds secret_restore and draft.
#[derive(Clone)]
pub struct SettingsState {
    pub tab: SettingsTab,
    pub row: usize,
    pub draft: SettingsDraft,
    pub editing_text: bool,
    pub text_cursor: TextCursor,
    /// Owned here rather than in the overlay mask so closing Settings drops it without using a mask bit.
    pub color_picker: Option<ColorPickerState>,
    /// Prior secret captured on edit start so committing an empty buffer restores it.
    pub secret_restore: Option<String>,
    pub keymap: KeyMap,
    pub mousemap: MouseMap,
    pub capturing: Option<(KeyContext, Action)>,
    pub spotify_import_mode_dropdown: Option<usize>,
    pub personal_data_export: PersonalDataExportStatus,
    pub radio_mode: bool,
}

impl SettingsState {
    pub fn fields(&self) -> Vec<Field> {
        let mut fields = self.tab.fields();
        if self.tab == SettingsTab::Ai && self.draft.retro_mode {
            fields.retain(|field| *field != Field::ClearRomanizedTitleCache);
        }
        if self.tab == SettingsTab::Playback && !self.radio_mode {
            fields.retain(|field| !matches!(field, Field::RadioRecording | Field::Atlas(_)));
        }
        fields
    }

    /// Use instead of `self.tab.sections()` so hidden fields stay aligned with `fields()`.
    pub fn sections(&self) -> Vec<(&'static str, usize)> {
        let mut sections = self.tab.sections();
        match self.tab {
            // RadioRecording and Atlas rows are in section 0.
            SettingsTab::Playback if !self.radio_mode => {
                if let Some((_, n)) = sections.first_mut() {
                    *n = n.saturating_sub(1 + AtlasField::ALL.len());
                }
            }
            // ClearRomanizedTitleCache is in section 0.
            SettingsTab::Ai if self.draft.retro_mode => {
                if let Some((_, n)) = sections.first_mut() {
                    *n = n.saturating_sub(1);
                }
            }
            SettingsTab::General
            | SettingsTab::Playback
            | SettingsTab::Keys
            | SettingsTab::Graphics
            | SettingsTab::Ai
            | SettingsTab::Accounts
            | SettingsTab::Sync => {}
        }
        sections
    }

    pub fn current_field(&self) -> Option<Field> {
        let fields = self.fields();
        fields
            .get(self.row.min(fields.len().saturating_sub(1)))
            .copied()
    }
}

pub(crate) fn toggle_str(on: bool) -> String {
    if on {
        "[x]".to_owned()
    } else {
        "[ ]".to_owned()
    }
}

fn audio_optional_display(value: &str) -> String {
    blank_to_none(value).unwrap_or_else(|| "auto".to_owned())
}

fn cache_display(value: &str, fallback: &str) -> String {
    blank_to_none(value).unwrap_or_else(|| fallback.to_owned())
}

pub(crate) fn blank_to_none(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_owned())
    }
}

pub(crate) fn set_first_local_root(cfg: &mut Config, path: &str, recursive: bool) {
    let next = blank_to_none(path).map(|path| LocalRootConfig {
        path: PathBuf::from(path),
        enabled: Some(true),
        recursive: Some(recursive),
    });
    match (next, cfg.local.roots.is_empty()) {
        (Some(root), true) => cfg.local.roots.push(root),
        (Some(root), false) => cfg.local.roots[0] = root,
        (None, false) => {
            cfg.local.roots.remove(0);
        }
        (None, true) => {}
    }
}

pub use crate::config::{clamp_seek_seconds, clamp_speed};
pub use crate::eq::{BAND_GAIN_MAX, BAND_GAIN_MIN, clamp_band};

#[cfg(test)]
mod tests;
