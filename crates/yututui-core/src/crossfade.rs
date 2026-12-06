//! Owner-independent preconditions for starting a local crossfade.

/// Conditions checked on every progress report before an owner looks at the overlap window.
///
/// Both owners fill every field, so a condition added here cannot be forgotten on one side.
#[derive(Debug, Clone, Copy)]
pub struct OverlapPreGate {
    pub paused: bool,
    /// The local crossfade setting is off.
    pub setting_off: bool,
    /// An A-B loop wraps the position back before the track can end.
    pub ab_loop_active: bool,
    /// A video window is attached. Only the App opens one; the daemon passes `false`.
    pub video_overlay: bool,
}

impl OverlapPreGate {
    /// Whether the owner may go on to check the overlap window.
    pub fn open(self) -> bool {
        !(self.paused || self.setting_off || self.ab_loop_active || self.video_overlay)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OPEN: OverlapPreGate = OverlapPreGate {
        paused: false,
        setting_off: false,
        ab_loop_active: false,
        video_overlay: false,
    };

    #[test]
    fn the_gate_is_open_only_when_no_condition_is_set() {
        assert!(OPEN.open());
        let one_set = [
            OverlapPreGate {
                paused: true,
                ..OPEN
            },
            OverlapPreGate {
                setting_off: true,
                ..OPEN
            },
            OverlapPreGate {
                ab_loop_active: true,
                ..OPEN
            },
            OverlapPreGate {
                video_overlay: true,
                ..OPEN
            },
        ];
        for gate in one_set {
            assert!(!gate.open(), "{gate:?}");
        }
    }
}
