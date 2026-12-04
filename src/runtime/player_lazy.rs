//! Lazy mpv startup and idle-after-stop retirement helpers for [`RuntimeHandles`].

use crate::app::{App, PlayerIntent};
use crate::player::PlayerCmd;

use super::RuntimeHandles;
use super::player_delivery::RuntimePlayerLifecycle;

/// Intents whose commands only mirror persistent/session audio state that `handle_player_ready`
/// already reapplies whenever mpv starts (or a redundant `Stop` when no player process exists).
pub(super) fn is_dormant_state_only_intent(intent: &PlayerIntent) -> bool {
    !intent.commands.is_empty()
        && intent.commands.iter().all(|cmd| {
            matches!(
                cmd,
                PlayerCmd::SetVolume(_)
                    | PlayerCmd::SetAudioFilter(_)
                    | PlayerCmd::Stop
                    | PlayerCmd::SetLongFormSeekOptimization(_)
                    | PlayerCmd::SetOverlap(_)
            ) || matches!(cmd, PlayerCmd::SetProperty { name, .. } if name == "speed")
        })
}

impl<H, G> RuntimePlayerLifecycle<H, G> {
    pub(super) fn is_live(&self) -> bool {
        matches!(self, Self::LiveInitial(_) | Self::LiveReplacement(_))
    }

    pub(super) fn retire_for_idle(&mut self) -> bool {
        let state = std::mem::replace(self, Self::Shutdown);
        match state {
            Self::LiveInitial(player) | Self::LiveReplacement(player) => {
                player.retire();
                *self = Self::StartingInitial;
                true
            }
            state => {
                *self = state;
                false
            }
        }
    }
}

impl RuntimeHandles {
    pub fn enable_lazy_player(&mut self) {
        self.player_dormant = true;
    }

    pub fn mark_lazy_player_starting(&mut self) {
        self.player_dormant = false;
    }

    pub fn needs_lazy_player_start(&self) -> bool {
        self.player_dormant && !self.pending_player_intents.is_empty()
    }

    pub fn player_is_live(&self) -> bool {
        self.player.is_live()
    }

    pub fn has_pending_player_intents(&self) -> bool {
        !self.pending_player_intents.is_empty()
    }

    /// Cleanly stop an idle mpv process and return the lifecycle to dormant initial state so the
    /// next playback or audio-device intent starts a fresh player on demand.
    pub fn retire_idle_player(&mut self, app: &App) -> bool {
        let _ = app;
        if self.player.retire_for_idle() {
            self.player_dormant = true;
            crate::util::process::trim_allocator_memory();
            true
        } else {
            false
        }
    }
}

pub(super) fn reconcile_cache_safety_event(
    event: &mut crate::player::PlayerEvent,
    current_generation: Option<u64>,
) {
    let crate::player::PlayerEvent::CacheEmergency {
        file_generation,
        reason,
        ..
    } = event
    else {
        return;
    };
    if current_generation != Some(*file_generation) {
        *event = crate::player::PlayerEvent::CacheReplacementEmergency { reason: *reason };
    }
}
