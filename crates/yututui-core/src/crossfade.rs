#[derive(Debug, Clone, Copy)]
pub struct OverlapPreGate {
    pub paused: bool,
    pub setting_off: bool,
    pub ab_loop_active: bool,
    pub video_overlay: bool,
}

impl OverlapPreGate {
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
