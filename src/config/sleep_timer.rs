use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SleepTimerConfig {
    pub default_minutes: u32,
    /// Fade-out seconds (`0` pauses immediately).
    pub fade_secs: u32,
}

impl Default for SleepTimerConfig {
    fn default() -> Self {
        Self {
            default_minutes: yututui_core::sleep_timer::SLEEP_DEFAULT_MINUTES,
            fade_secs: yututui_core::sleep_timer::SLEEP_DEFAULT_FADE_SECS,
        }
    }
}

impl SleepTimerConfig {
    pub fn effective_default_minutes(&self) -> u32 {
        self.default_minutes
            .clamp(1, yututui_core::sleep_timer::SLEEP_MAX_MINUTES)
    }

    pub fn effective_fade_secs(&self) -> u32 {
        self.fade_secs.min(600)
    }
}
