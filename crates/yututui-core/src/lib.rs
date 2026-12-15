#![forbid(unsafe_code)]
//! Pure, I/O-free playback state machines shared by the interactive and daemon owners.

use serde::{Deserialize, Serialize};

pub mod ab_loop;
pub mod chapters;
pub mod clock;
pub mod crossfade;
pub mod playback;
pub mod playback_outcome;
pub mod sleep_timer;
pub mod sponsorblock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    #[default]
    Off,
    All,
    One,
}

impl Repeat {
    pub fn cycled(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    pub fn is_on(self) -> bool {
        self != Self::Off
    }

    pub fn set_blocked_by_streaming(self, streaming: bool) -> bool {
        playback::PlaybackModeState::new(self, streaming)
            .transition(playback::PlaybackModeAction::SetRepeat(self))
            .is_err()
    }

    pub fn cycle_blocked_by_streaming(self, streaming: bool) -> bool {
        playback::PlaybackModeState::new(self, streaming)
            .transition(playback::PlaybackModeAction::CycleRepeat)
            .is_err()
    }
}
