//! Full-config `settings` snapshot; every accepted mutation must emit a snapshot so client pending state clears.

use serde::{Deserialize, Serialize};

use crate::queue::Repeat;
use crate::search_source::SearchSource;

use super::model_player::EqModel;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LongFormSeekEffective {
    NoMedia,
    RamOnly,
    Probing,
    EnablePending,
    DiskActive,
    DisablePending,
    LatchedUntilClose,
    EmergencyClosePending,
    Overridden,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LongFormSeekReason {
    RequestedOff,
    NoMedia,
    AwaitingMediaFacts,
    ShortMedia,
    SequentialPlayback,
    SeekBelowThreshold,
    SeekWithinCachedRange,
    LocalSource,
    LiveSource,
    UnseekableSource,
    PartiallySeekableUnproven,
    ReadOnlyInstance,
    UnsupportedMpv,
    CustomMpvOverride,
    CacheRootUnavailable,
    InsufficientFreeSpace,
    UnsafeRateBound,
    InvalidRangeState,
    ProbeFailed,
    AutoUncachedSeek,
    OnEligibleMedia,
    UserRequestedOff,
    SoftCapReached,
    FreeSpaceFloor,
    WriteBudgetExhausted,
    PropertyRejected,
    PropertyTimeout,
    PropertyVerificationFailed,
    DisableFailed,
    MediaClosed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsModelV8 {
    pub rev: u64,
    pub playback: PlaybackSettingsModel,
    pub eq: EqModel,
    pub streaming: StreamingSettingsModel,
    pub search: SearchSettingsModel,
    pub ui: UiSettingsModel,
    pub storage: StorageSettingsModel,
    pub audio: AudioSettingsModel,
    pub animations: AnimationsModel,
    pub theme: ThemeSettingsModel,
    pub keymap: KeymapSettingsModel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlaybackSettingsModel {
    /// Speed in tenths (`10` = 1.0x).
    pub speed_tenths: u16,
    pub seek_seconds: u16,
    pub gapless: bool,
    pub enqueue_next: bool,
    pub autoplay_on_start: bool,
    pub mouse_wheel_volume: bool,
    pub media_controls: bool,
    pub volume: i64,
    pub shuffle: bool,
    pub repeat: Repeat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamingSettingsModel {
    pub ai_enabled: bool,
    pub gemini_model: String,
    pub autoplay: bool,
    pub mode: String,
    pub has_gemini_key: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchSettingsModel {
    pub default_source: SearchSource,
    pub soundcloud_enabled: bool,
    pub audius_enabled: bool,
    pub jamendo_enabled: bool,
    pub internet_archive_enabled: bool,
    pub radio_browser_enabled: bool,
    pub audius_app_name: Option<String>,
    pub jamendo_client_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UiSettingsModel {
    pub language: String,
    pub mouse: bool,
    pub album_art: bool,
    pub romanized_titles: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StorageSettingsModel {
    pub download_dir: Option<String>,
    pub cookies_file: Option<String>,
    pub download_concurrency: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioSettingsModel {
    pub backend: String,
    pub mpv_output: Option<String>,
    pub mpv_device: Option<String>,
    pub mpv_cache_forward: String,
    pub mpv_cache_back: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_form_seek_optimization: Option<crate::config::LongFormSeekOptimization>,
    // Capability `long-form-seek-optimization-v1` requires all three long-form fields when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_form_seek_effective: Option<LongFormSeekEffective>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub long_form_seek_reason: Option<LongFormSeekReason>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnimationsModel {
    pub master: bool,
    pub pause_unfocused: bool,
    pub fps: u16,
    pub title: bool,
    pub heart: bool,
    pub seekbar: bool,
    pub spinner: bool,
    pub eq_bars: bool,
    pub controls: bool,
    pub border: bool,
    pub track_intro: bool,
    pub lyrics: bool,
    pub toast: bool,
    pub volume_flash: bool,
    pub like_burst: bool,
    pub seek_flash: bool,
    pub selection: bool,
    pub stagger: bool,
    pub caret: bool,
    pub tabs: bool,
    pub popup_fade: bool,
    pub activity: bool,
    pub about_fx: bool,
    pub time_glow: bool,
    pub progress_sparkle: bool,
    pub border_chase: bool,
    pub pause_flash: bool,
    pub error_shake: bool,
    pub visualizer: bool,
    pub rain: bool,
    pub donut: bool,
    pub starfield: bool,
    pub bounce: bool,
    pub comets: bool,
    pub snow: bool,
    pub fireflies: bool,
    pub cube: bool,
    pub aquarium: bool,
    pub waves: bool,
    pub fireworks: bool,
    pub life: bool,
    pub pipes: bool,
    pub plasma: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemeSettingsModel {
    pub preset: String,
    pub roles: std::collections::BTreeMap<String, String>,
    pub overrides: std::collections::BTreeMap<String, String>,
    pub background_none: bool,
    pub retro: bool,
    pub presets: Vec<ThemePresetModel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThemePresetModel {
    pub name: String,
    pub label: String,
    pub swatch: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeymapSettingsModel {
    pub bindings: std::collections::BTreeMap<String, String>,
    pub actions: Vec<ActionInfoModel>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ActionInfoModel {
    pub context: String,
    pub id: String,
    pub label: String,
    pub default_chord: String,
}
