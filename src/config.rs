use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::util::safe_fs;

use crate::ai::GeminiModel;
use crate::eq::{self, EqPreset};
use crate::i18n::{DjGemLanguage, Language};
use crate::queue::Repeat;
use crate::search_source::SearchConfig;
use crate::streaming::StreamingConfig;
use crate::theme::ThemeConfig;

mod animation;
mod atlas;
mod audio;
mod recovery;
mod sleep_timer;
mod spotify;
mod storage;
mod visual;
pub use animation::{AnimationsConfig, FPS_DEFAULT, FPS_MAX, FPS_MIN};
pub use atlas::{AtlasConfig, AtlasPanel, AtlasRenderer};
pub use audio::{
    AudioBackend, AudioConfig, AudioRuntimeConfig, LongFormSeekOptimization,
    MPV_CACHE_BACK_DEFAULT, MPV_CACHE_BACK_LEGACY_DEFAULT, MPV_CACHE_DEFAULTS_REVISION,
    MPV_CACHE_FORWARD_DEFAULT, MPV_CACHE_FORWARD_LEGACY_DEFAULT, MpvAudioConfig,
    MpvAudioRuntimeConfig,
};
pub use sleep_timer::SleepTimerConfig;
pub use spotify::SpotifyImportMode;
pub use storage::{
    default_cookies_file, default_download_dir, default_recording_dir, peek_saved_language,
};
pub use visual::{AlbumArtQuality, PlayerBarPosition, VideoOverlay};

pub(crate) use storage::config_path;
#[cfg(test)]
use storage::{config_for_missing_profile, import_old_from};
use storage::{
    external_cookies_warning, import_external_cookies_file, normalize_user_dir,
    parse_netscape_cookies, validate_external_cookies_file,
};

pub const SPEED_MIN: f64 = 0.5;
pub const SPEED_MAX: f64 = 2.0;

/// Bump only when step order or completion contracts change, not for copy edits.
pub const BEGINNER_TUTORIAL_VERSION: u16 = 3;

/// Kept as a string so unknown future-version steps survive settings saves unmodified.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct BeginnerTutorialProgress {
    pub content_version: u16,
    pub next_step: String,
}

impl BeginnerTutorialProgress {
    pub fn start() -> Self {
        Self::default()
    }
}

impl Default for BeginnerTutorialProgress {
    fn default() -> Self {
        Self {
            content_version: BEGINNER_TUTORIAL_VERSION,
            next_step: "language".to_owned(),
        }
    }
}

const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
const MAX_COOKIE_BYTES: u64 = 4 * 1024 * 1024;
pub(crate) const EXTERNAL_COOKIES_COPY: &str = "cookies.external.txt";

pub const SEEK_SECONDS_MIN: f64 = 1.0;
pub const SEEK_SECONDS_MAX: f64 = 60.0;
pub const SEEK_SECONDS_DEFAULT: f64 = 10.0;

pub fn clamp_speed(s: f64) -> f64 {
    // Coalesce NaN/inf before clamping because `NaN.clamp(..)` stays NaN.
    let s = crate::util::finite_or(s, 1.0);
    ((s * 10.0).round() / 10.0).clamp(SPEED_MIN, SPEED_MAX)
}

pub fn clamp_seek_seconds(s: f64) -> f64 {
    crate::util::finite_or(s, SEEK_SECONDS_DEFAULT)
        .round()
        .clamp(SEEK_SECONDS_MIN, SEEK_SECONDS_MAX)
}

pub const DOWNLOAD_CONCURRENCY_MIN: usize = 1;
pub const DOWNLOAD_CONCURRENCY_MAX: usize = 3;
pub const DOWNLOAD_CONCURRENCY_DEFAULT: usize = 2;

pub const RECORDING_MIN_SECONDS_MIN: u32 = 5;
pub const RECORDING_MIN_SECONDS_MAX: u32 = 600;
pub const RECORDING_MIN_SECONDS_DEFAULT: u32 = 30;
pub const RECORDING_MAX_SECONDS_MIN: u32 = 60;
pub const RECORDING_MAX_SECONDS_MAX: u32 = 3600;
pub const RECORDING_MAX_SECONDS_DEFAULT: u32 = 900;
pub const RECORDING_PAST_TRACKS_MIN: usize = 1;
pub const RECORDING_PAST_TRACKS_MAX: usize = 50;
pub const RECORDING_PAST_TRACKS_DEFAULT: usize = 10;

// No `Debug`: holds Last.fm session key and ListenBrainz token.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ScrobbleConfig {
    pub lastfm: LastfmConfig,
    pub listenbrainz: ListenBrainzConfig,
    pub local_files: Option<bool>,
}

// No `Debug`: holds `session_key` and `api_secret`.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LastfmConfig {
    pub enabled: Option<bool>,
    pub session_key: Option<String>,
    pub username: Option<String>,
    pub love_sync: Option<bool>,
    pub api_key: Option<String>,
    pub api_secret: Option<String>,
}

impl LastfmConfig {
    pub fn is_active(&self) -> bool {
        self.session_key.as_deref().is_some_and(|k| !k.is_empty()) && self.enabled.unwrap_or(true)
    }
}

// No `Debug`: holds `token`.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ListenBrainzConfig {
    pub enabled: Option<bool>,
    pub token: Option<String>,
    pub api_url: Option<String>,
}

impl ListenBrainzConfig {
    pub fn is_active(&self) -> bool {
        self.token.as_deref().is_some_and(|t| !t.is_empty()) && self.enabled.unwrap_or(true)
    }
}

/// OAuth tokens live in `spotify_token.json` to avoid write races during refresh rotation.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SpotifyConfig {
    pub client_id: Option<String>,
    pub redirect_port: Option<u16>,
    pub market: Option<String>,
    pub import_mode: SpotifyImportMode,
}

pub const SPOTIFY_REDIRECT_PORT_DEFAULT: u16 = 9271;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ToolsConfig {
    pub ytdlp_managed: Option<bool>,
    pub ytdlp_channel: Option<crate::tools::YtdlpChannel>,
    pub ytdlp_path: Option<PathBuf>,
    pub mpv_path: Option<PathBuf>,
}

impl ToolsConfig {
    pub fn managed_enabled(&self) -> bool {
        self.ytdlp_managed.unwrap_or(true)
    }

    pub fn channel(&self) -> crate::tools::YtdlpChannel {
        self.ytdlp_channel.unwrap_or_default()
    }

    pub fn ytdlp_override(&self) -> Option<PathBuf> {
        if let Ok(env) = std::env::var("YTM_YTDLP")
            && !env.trim().is_empty()
        {
            return Some(PathBuf::from(env.trim()));
        }
        self.ytdlp_path.clone()
    }

    pub fn mpv_override(&self) -> Option<PathBuf> {
        if let Ok(env) = std::env::var("YTM_MPV")
            && !env.trim().is_empty()
        {
            return Some(PathBuf::from(env.trim()));
        }
        self.mpv_path.clone()
    }

    pub fn mpv_program(&self) -> String {
        match self.mpv_override() {
            Some(p) => p.to_string_lossy().into_owned(),
            None => "mpv".to_owned(),
        }
    }
}

// No `Debug`: holds secrets (`cookie`, `gemini_api_key`, scrobble credentials).
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Defaults to false; only [`Self::fresh_install`] enables onboarding.
    pub beginner_mode: bool,
    pub beginner_tutorial: BeginnerTutorialProgress,
    pub cookie: Option<String>,
    pub cookies_file: Option<PathBuf>,
    pub volume: i64,
    pub download_dir: Option<PathBuf>,
    pub local: LocalConfig,
    pub download_concurrency: Option<usize>,
    pub mouse: Option<bool>,
    pub album_art: Option<bool>,
    pub album_art_quality: AlbumArtQuality,
    pub player_bar_position: Option<PlayerBarPosition>,
    pub control_box_collapsed: Option<bool>,

    pub eq_preset: EqPreset,
    pub eq_bands: Option<[f64; eq::BANDS]>,
    pub normalize: Option<bool>,
    pub speed: Option<f64>,
    pub seek_seconds: Option<f64>,
    pub local_crossfade_secs: Option<f64>,
    pub mouse_wheel_volume: Option<bool>,
    pub text_zoom: Option<u16>,
    pub zoom_wheel_lock: Option<bool>,
    pub gapless: Option<bool>,
    pub shuffle: Option<bool>,
    pub repeat: Repeat,
    pub enqueue_next: Option<bool>,
    #[serde(alias = "autoplay_radio")]
    pub autoplay_streaming: Option<bool>,
    pub autoplay_on_start: Option<bool>,
    pub listening_resume: Option<bool>,
    pub listening_records_enabled: Option<bool>,
    pub listening_local_scope: Option<String>,
    pub auto_continue_videos: Option<bool>,
    pub search: SearchConfig,
    #[serde(alias = "radio")]
    pub streaming: StreamingConfig,

    pub animations: AnimationsConfig,

    pub gemini_api_key: Option<String>,
    pub gemini_model: GeminiModel,
    pub ai_enabled: Option<bool>,
    pub romanized_titles: Option<bool>,
    pub dj_gem_language: DjGemLanguage,

    pub theme: ThemeConfig,
    pub radio_theme: Option<ThemeConfig>,
    pub local_theme: Option<ThemeConfig>,
    pub retro_mode: bool,

    pub language: Language,

    pub keybindings: std::collections::BTreeMap<String, String>,

    pub mouse_bindings: std::collections::BTreeMap<String, String>,

    pub video_layout: VideoOverlay,

    pub media_controls: Option<bool>,

    pub scrobble: ScrobbleConfig,

    pub spotify: SpotifyConfig,

    pub tools: ToolsConfig,

    pub audio: AudioConfig,

    pub recording: RecordingConfig,

    pub update_check_enabled: bool,

    pub sleep_timer: SleepTimerConfig,

    pub atlas: AtlasConfig,
}

pub const LOCAL_IMPORT_PATH_TEMPLATE_DEFAULT: &str =
    "{album_artist}/{year} - {album}/{disc_track} - {title} [{youtube_id}]";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LocalConfig {
    pub include_download_dir: Option<bool>,
    pub roots: Vec<LocalRootConfig>,
    pub import_path_template: Option<String>,
}

impl LocalConfig {
    pub fn include_download_dir(&self) -> bool {
        self.include_download_dir.unwrap_or(true)
    }

    pub fn first_root(&self) -> Option<&LocalRootConfig> {
        self.roots.first()
    }

    pub fn import_path_template(&self) -> &str {
        self.import_path_template
            .as_deref()
            .map(str::trim)
            .filter(|template| !template.is_empty())
            .unwrap_or(LOCAL_IMPORT_PATH_TEMPLATE_DEFAULT)
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct LocalRootConfig {
    pub path: PathBuf,
    pub enabled: Option<bool>,
    pub recursive: Option<bool>,
}

impl LocalRootConfig {
    pub fn enabled(&self) -> bool {
        self.enabled.unwrap_or(true)
    }

    pub fn recursive(&self) -> bool {
        self.recursive.unwrap_or(true)
    }

    pub fn normalized_path(&self) -> Option<PathBuf> {
        normalize_user_dir(&self.path.to_string_lossy())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordingConfig {
    pub mode: crate::recorder::RecordingMode,
    pub min_duration_secs: u32,
    pub max_duration_secs: u32,
    pub track_directory: Option<PathBuf>,
    pub past_tracks_count: usize,
    pub notify: bool,
}

impl Default for RecordingConfig {
    fn default() -> Self {
        Self {
            mode: crate::recorder::RecordingMode::Nothing,
            min_duration_secs: RECORDING_MIN_SECONDS_DEFAULT,
            max_duration_secs: RECORDING_MAX_SECONDS_DEFAULT,
            track_directory: None,
            past_tracks_count: RECORDING_PAST_TRACKS_DEFAULT,
            notify: true,
        }
    }
}

#[derive(Clone)]
pub struct PlayerRuntimeConfig {
    pub volume: i64,
    pub cookies_file: Option<PathBuf>,
    pub gapless: bool,
    pub overlap_enabled: bool,
    pub audio: AudioRuntimeConfig,
}

#[derive(Clone)]
pub struct DownloadRuntimeConfig {
    pub dir: PathBuf,
    pub cookies_file: Option<PathBuf>,
    pub max_concurrent: usize,
}

#[derive(Clone)]
pub struct AiRuntimeConfig {
    pub key: Option<String>,
    pub model: GeminiModel,
    pub assistant_enabled: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            beginner_mode: false,
            beginner_tutorial: BeginnerTutorialProgress::default(),
            cookie: None,
            cookies_file: None,
            volume: 100,
            download_dir: None,
            local: LocalConfig::default(),
            download_concurrency: None,
            mouse: None,
            album_art: None,
            album_art_quality: AlbumArtQuality::default(),
            player_bar_position: None,
            control_box_collapsed: None,
            eq_preset: EqPreset::default(),
            eq_bands: None,
            normalize: None,
            speed: None,
            seek_seconds: None,
            local_crossfade_secs: None,
            mouse_wheel_volume: None,
            text_zoom: None,
            zoom_wheel_lock: None,
            gapless: None,
            shuffle: None,
            repeat: Repeat::default(),
            enqueue_next: None,
            autoplay_streaming: None,
            autoplay_on_start: None,
            listening_resume: None,
            listening_records_enabled: None,
            listening_local_scope: None,
            auto_continue_videos: None,
            search: SearchConfig::default(),
            streaming: StreamingConfig::default(),
            animations: AnimationsConfig::default(),
            gemini_api_key: None,
            gemini_model: GeminiModel::default(),
            ai_enabled: None,
            romanized_titles: None,
            dj_gem_language: DjGemLanguage::default(),
            theme: ThemeConfig::default(),
            radio_theme: None,
            local_theme: None,
            retro_mode: false,
            language: Language::default(),
            keybindings: std::collections::BTreeMap::new(),
            mouse_bindings: std::collections::BTreeMap::new(),
            video_layout: VideoOverlay::default(),
            media_controls: None,
            scrobble: ScrobbleConfig::default(),
            spotify: SpotifyConfig::default(),
            tools: ToolsConfig::default(),
            audio: AudioConfig::default(),
            recording: RecordingConfig::default(),
            update_check_enabled: true,
            sleep_timer: SleepTimerConfig::default(),
            atlas: AtlasConfig::default(),
        }
    }
}

impl Config {
    pub fn effective_listening_resume(&self) -> bool {
        self.listening_resume.unwrap_or(true)
    }

    pub fn effective_listening_records_enabled(&self) -> bool {
        self.listening_records_enabled.unwrap_or(false) && self.listening_local_scope.is_some()
    }

    pub fn player_runtime(&self, cookies_file: Option<PathBuf>) -> PlayerRuntimeConfig {
        PlayerRuntimeConfig {
            volume: self.volume,
            cookies_file,
            gapless: self.effective_gapless(),
            overlap_enabled: !self.effective_local_crossfade().is_off(),
            audio: self.audio.runtime(),
        }
    }

    pub fn download_runtime(&self, cookies_file: Option<PathBuf>) -> DownloadRuntimeConfig {
        DownloadRuntimeConfig {
            dir: self.effective_download_dir(),
            cookies_file,
            max_concurrent: self.effective_download_concurrency(),
        }
    }

    pub fn ai_runtime(&self) -> AiRuntimeConfig {
        AiRuntimeConfig {
            key: self.effective_ai_service_key(),
            model: self.effective_gemini_model(),
            assistant_enabled: self.effective_ai_enabled(),
        }
    }

    pub fn effective_cookie(&self) -> Option<String> {
        if let Some(c) = &self.cookie
            && !c.trim().is_empty()
        {
            return Some(c.clone());
        }
        if let Some(file) = self.effective_cookies_file()
            && let Ok(bytes) =
                crate::util::safe_fs::read_no_symlink_limited(&file, MAX_COOKIE_BYTES)
            && let Ok(content) = String::from_utf8(bytes)
        {
            let header = parse_netscape_cookies(&content);
            if !header.is_empty() {
                return Some(header);
            }
        }
        None
    }

    pub fn effective_cookies_file(&self) -> Option<PathBuf> {
        self.cookies_file.clone().or_else(default_cookies_file)
    }

    /// Validated cookies file for mpv/yt-dlp; passing a missing default path makes yt-dlp fail
    /// instead of falling back to anonymous playback.
    pub fn existing_cookies_file(&self) -> Option<PathBuf> {
        self.effective_cookies_file()
            .filter(|path| validate_external_cookies_file(path).is_ok())
    }

    /// Copies a validated cookie jar into app data so mpv/yt-dlp never read an arbitrary path.
    pub fn cookies_file_for_external_tools(&self, data_dir: Option<&Path>) -> Option<PathBuf> {
        let (path, warning) = self.cookies_file_for_external_tools_with_warning(data_dir);
        if let Some(warning) = warning {
            tracing::warn!(reason = %warning, "cookies file unavailable for external tools");
        }
        path
    }

    /// Returns a status warning without echoing the cookies path.
    pub fn cookies_file_for_external_tools_with_warning(
        &self,
        data_dir: Option<&Path>,
    ) -> (Option<PathBuf>, Option<String>) {
        let Some(source) = self.effective_cookies_file() else {
            return (None, None);
        };
        if let Err(e) = validate_external_cookies_file(&source) {
            if self.cookies_file.is_none() && e.kind() == std::io::ErrorKind::NotFound {
                return (None, None);
            }
            return (None, Some(external_cookies_warning(&e)));
        }
        let Some(data_dir) = data_dir else {
            return (Some(source), None);
        };
        match import_external_cookies_file(&source, data_dir) {
            Ok(path) => (Some(path), None),
            Err(e) => (None, Some(external_cookies_warning(&e))),
        }
    }

    pub fn effective_download_dir(&self) -> PathBuf {
        if let Ok(env) = std::env::var("YTM_DOWNLOAD_DIR")
            && let Some(dir) = normalize_user_dir(&env)
        {
            return dir;
        }
        if let Some(dir) = self
            .download_dir
            .as_ref()
            .and_then(|d| normalize_user_dir(&d.to_string_lossy()))
        {
            return dir;
        }
        default_download_dir()
    }

    pub fn effective_recording_dir(&self) -> PathBuf {
        if let Ok(env) = std::env::var("YTM_RECORDING_DIR")
            && let Some(dir) = normalize_user_dir(&env)
        {
            return dir;
        }
        if let Some(dir) = self
            .recording
            .track_directory
            .as_ref()
            .and_then(|d| normalize_user_dir(&d.to_string_lossy()))
        {
            return dir;
        }
        default_recording_dir()
    }

    pub fn effective_recording_min(&self) -> u32 {
        self.recording
            .min_duration_secs
            .clamp(RECORDING_MIN_SECONDS_MIN, RECORDING_MIN_SECONDS_MAX)
    }

    pub fn effective_recording_max(&self) -> u32 {
        let min = self.effective_recording_min();
        self.recording
            .max_duration_secs
            .clamp(RECORDING_MAX_SECONDS_MIN, RECORDING_MAX_SECONDS_MAX)
            .max(min + 1)
    }

    pub fn effective_recording_past_tracks(&self) -> usize {
        self.recording
            .past_tracks_count
            .clamp(RECORDING_PAST_TRACKS_MIN, RECORDING_PAST_TRACKS_MAX)
    }

    pub fn effective_download_concurrency(&self) -> usize {
        if let Ok(env) = std::env::var("YTM_DOWNLOAD_CONCURRENCY")
            && let Ok(n) = env.trim().parse::<usize>()
        {
            return n.clamp(DOWNLOAD_CONCURRENCY_MIN, DOWNLOAD_CONCURRENCY_MAX);
        }
        self.download_concurrency
            .unwrap_or(DOWNLOAD_CONCURRENCY_DEFAULT)
            .clamp(DOWNLOAD_CONCURRENCY_MIN, DOWNLOAD_CONCURRENCY_MAX)
    }

    pub fn effective_mouse(&self) -> bool {
        self.mouse.unwrap_or(true)
    }

    pub fn effective_album_art(&self) -> bool {
        self.album_art.unwrap_or(false)
    }

    pub fn effective_player_bar_position(&self) -> PlayerBarPosition {
        self.player_bar_position.unwrap_or_default()
    }

    pub fn control_box_collapsed(&self) -> bool {
        self.control_box_collapsed.unwrap_or(false)
    }

    pub fn effective_media_controls(&self) -> bool {
        self.media_controls.unwrap_or(true)
    }

    pub fn effective_scrobble_local_files(&self) -> bool {
        self.scrobble.local_files.unwrap_or(true)
    }

    pub fn effective_spotify_port(&self) -> u16 {
        self.spotify
            .redirect_port
            .unwrap_or(SPOTIFY_REDIRECT_PORT_DEFAULT)
    }

    pub fn scrobble_settings(&self) -> crate::scrobble::ScrobbleSettings {
        let lastfm = &self.scrobble.lastfm;
        let (api_key, api_secret) = crate::scrobble::lastfm::app_credentials(
            lastfm.api_key.as_deref(),
            lastfm.api_secret.as_deref(),
        );
        let lastfm_app =
            (!api_key.is_empty() && !api_secret.is_empty()).then_some(crate::scrobble::LastfmApp {
                api_key,
                api_secret,
            });
        crate::scrobble::ScrobbleSettings {
            lastfm: (lastfm_app.is_some() && lastfm.is_active()).then(|| {
                crate::scrobble::LastfmSession {
                    session_key: lastfm.session_key.clone().unwrap_or_default(),
                    love_sync: lastfm.love_sync.unwrap_or(true),
                }
            }),
            lastfm_app,
            listenbrainz: self.scrobble.listenbrainz.is_active().then(|| {
                crate::scrobble::ListenBrainzSession {
                    token: self.scrobble.listenbrainz.token.clone().unwrap_or_default(),
                    api_url: self
                        .scrobble
                        .listenbrainz
                        .api_url
                        .clone()
                        .filter(|u| !u.trim().is_empty())
                        .unwrap_or_else(|| {
                            crate::scrobble::listenbrainz::DEFAULT_API_URL.to_owned()
                        }),
                }
            }),
            local_files: self.effective_scrobble_local_files(),
        }
    }

    pub fn effective_eq_bands(&self) -> [f64; eq::BANDS] {
        // Clamp to finite gains so corrupt configs cannot emit `g=NaN` to mpv or break JSON.
        let bands = self.eq_bands.unwrap_or_else(|| self.eq_preset.gains());
        std::array::from_fn(|i| eq::clamp_band(bands[i]))
    }

    pub fn effective_normalize(&self) -> bool {
        self.normalize.unwrap_or(false)
    }

    pub fn effective_speed(&self) -> f64 {
        clamp_speed(self.speed.unwrap_or(1.0))
    }

    pub fn effective_seek_seconds(&self) -> f64 {
        clamp_seek_seconds(self.seek_seconds.unwrap_or(SEEK_SECONDS_DEFAULT))
    }

    pub fn effective_local_crossfade(&self) -> crate::crossfade::LocalCrossfade {
        crate::crossfade::LocalCrossfade::from_secs(self.local_crossfade_secs.unwrap_or(0.0))
    }

    pub fn effective_mouse_wheel_volume(&self) -> bool {
        self.mouse_wheel_volume.unwrap_or(true)
    }

    pub fn effective_text_zoom(&self) -> u16 {
        crate::zoom::snap(self.text_zoom.unwrap_or(100))
    }

    pub fn effective_zoom_wheel_lock(&self) -> bool {
        self.zoom_wheel_lock.unwrap_or(false)
    }

    pub fn effective_gapless(&self) -> bool {
        self.gapless.unwrap_or(true)
    }

    pub fn effective_shuffle(&self) -> bool {
        self.shuffle.unwrap_or(false)
    }

    pub fn effective_repeat(&self) -> Repeat {
        self.repeat
    }

    pub fn effective_enqueue_next(&self) -> bool {
        self.enqueue_next.unwrap_or(false)
    }

    pub fn effective_autoplay_streaming(&self) -> bool {
        self.autoplay_streaming.unwrap_or(false)
    }

    pub fn effective_autoplay_on_start(&self) -> bool {
        self.autoplay_on_start.unwrap_or(false)
    }

    pub fn effective_auto_continue_videos(&self) -> bool {
        self.auto_continue_videos.unwrap_or(false)
    }

    pub fn effective_search(&self) -> SearchConfig {
        self.search.clone().normalized()
    }

    pub fn effective_gemini_api_key(&self) -> Option<String> {
        if let Ok(env) = std::env::var("GEMINI_API_KEY") {
            let trimmed = env.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
        self.gemini_api_key
            .as_ref()
            .map(|k| k.trim().to_owned())
            .filter(|k| !k.is_empty())
    }

    pub fn effective_gemini_model(&self) -> GeminiModel {
        self.gemini_model
    }

    pub fn effective_ai_enabled(&self) -> bool {
        self.ai_enabled.unwrap_or(true)
    }

    pub fn effective_ai_key(&self) -> Option<String> {
        if self.effective_ai_enabled() {
            self.effective_gemini_api_key()
        } else {
            None
        }
    }

    pub fn effective_romanized_titles(&self) -> bool {
        self.romanized_titles.unwrap_or(false)
    }

    pub fn effective_ai_service_key(&self) -> Option<String> {
        if self.effective_ai_enabled() || self.effective_romanized_titles() {
            self.effective_gemini_api_key()
        } else {
            None
        }
    }

    pub fn effective_theme(&self) -> ThemeConfig {
        self.theme.normalized()
    }

    pub fn effective_radio_theme(&self) -> Option<ThemeConfig> {
        self.radio_theme.as_ref().map(ThemeConfig::normalized)
    }

    pub fn effective_local_theme(&self) -> ThemeConfig {
        self.local_theme
            .as_ref()
            .map(ThemeConfig::normalized)
            .unwrap_or_else(ThemeConfig::local_launch)
    }

    pub fn effective_language(&self) -> Language {
        if self.retro_mode {
            Language::English
        } else {
            self.language
        }
    }

    pub fn effective_retro_mode(&self) -> bool {
        self.retro_mode
    }

    pub fn effective_dj_gem_language(&self) -> DjGemLanguage {
        if self.retro_mode {
            return DjGemLanguage::English;
        }
        match self.dj_gem_language {
            DjGemLanguage::Auto if self.effective_language() == Language::Korean => {
                DjGemLanguage::Korean
            }
            other => other,
        }
    }
}

#[cfg(test)]
mod hardening_tests;

#[cfg(test)]
mod tests;
