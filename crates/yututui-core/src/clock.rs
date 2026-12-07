//! Playback position clock shared by the interactive and headless playback owners.
//!
//! `epoch` is the media-session discontinuity token: OS sessions re-announce the position
//! whenever it changes (MPRIS `Seeked`, SMTC timeline reset, macOS elapsed update). The fields
//! are private so an owner cannot move the playhead without choosing between a discontinuity
//! (bumps) and a plain progress or anchor update (does not bump).

use std::time::Instant;

use crate::ab_loop::AbLoopState;

/// Why the playhead moved discontinuously. Carried for call-site intent; every variant bumps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Discontinuity {
    Seek,
    LoopWrap,
    TrackRestart,
    SourceRecovery,
    TransportRecovery,
    RestoreSession,
    PlaybackCleared,
    Stop,
    IdleReset,
}

/// Last reported playhead, its interpolation anchor, and the discontinuity epoch.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PositionClock {
    time_pos: Option<f64>,
    /// When `time_pos` was last (re)based, so the OS media session can interpolate the live
    /// position between reports (`time_pos + elapsed × speed` while playing).
    time_pos_at: Option<Instant>,
    epoch: u64,
}

impl PositionClock {
    pub fn time_pos(&self) -> Option<f64> {
        self.time_pos
    }

    pub fn time_pos_at(&self) -> Option<Instant> {
        self.time_pos_at
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// A normalized progress report from the player. mpv wraps an active A–B loop from B back
    /// to A without either owner sending a seek, so a report that wraps is a discontinuity.
    /// Returns whether it bumped.
    pub fn observe_progress(&mut self, pos: f64, now: Instant, ab_loop: AbLoopState) -> bool {
        let wrapped = ab_loop.is_loop_wrap(self.time_pos, pos);
        self.time_pos = Some(pos);
        self.time_pos_at = Some(now);
        if wrapped {
            self.bump(Discontinuity::LoopWrap);
        }
        wrapped
    }

    /// Move the playhead to `time_pos` anchored at `anchor` and announce the discontinuity.
    pub fn jump(&mut self, reason: Discontinuity, time_pos: Option<f64>, anchor: Option<Instant>) {
        self.time_pos = time_pos;
        self.time_pos_at = anchor;
        self.bump(reason);
    }

    /// Announce a discontinuity whose landing position is not known yet (a relative seek or a
    /// live-edge resync). The last reported playhead stays until the player reports again.
    pub fn mark_discontinuity(&mut self, reason: Discontinuity) {
        self.bump(reason);
    }

    /// Re-anchor interpolation without moving the playhead (pause/resume flips), so a long
    /// pause never reads as elapsed progress.
    pub fn rebase(&mut self, now: Instant) {
        self.time_pos_at = Some(now);
    }

    /// Restate the playhead for a reload whose discontinuity was already announced (transport
    /// recovery bumps once when the transport drops; each reload attempt must not bump again).
    pub fn reposition_quietly(&mut self, time_pos: Option<f64>) {
        self.time_pos = time_pos;
        self.time_pos_at = None;
    }

    /// Fixture seam for owner tests. The owners wrap it in `seed_*` methods (`#[cfg(test)]` on
    /// the daemon; `#[doc(hidden)] pub` on the App because `examples/tui_render_perf.rs` seeds
    /// positions), and `scripts/check-app-boundaries.sh` rejects every non-test caller in `src/`.
    #[doc(hidden)]
    pub fn set_raw(&mut self, time_pos: Option<f64>, time_pos_at: Option<Instant>, epoch: u64) {
        self.time_pos = time_pos;
        self.time_pos_at = time_pos_at;
        self.epoch = epoch;
    }

    // INVARIANT(PLAY-EPOCH-001): every position discontinuity bumps through this method.
    fn bump(&mut self, _reason: Discontinuity) {
        self.epoch = self.epoch.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn active_loop() -> AbLoopState {
        AbLoopState::Active {
            a_secs: 10.0,
            b_secs: 20.0,
        }
    }

    #[test]
    fn progress_moves_the_playhead_without_bumping() {
        let now = Instant::now();
        let mut clock = PositionClock::default();
        assert!(!clock.observe_progress(5.0, now, AbLoopState::Off));
        assert!(!clock.observe_progress(6.0, now, active_loop()));
        assert_eq!(clock.time_pos(), Some(6.0));
        assert_eq!(clock.time_pos_at(), Some(now));
        assert_eq!(clock.epoch(), 0);
    }

    #[test]
    fn a_loop_wrap_report_bumps_once() {
        let now = Instant::now();
        let mut clock = PositionClock::default();
        clock.observe_progress(19.8, now, active_loop());
        assert!(clock.observe_progress(10.1, now, active_loop()));
        assert_eq!(clock.time_pos(), Some(10.1));
        assert_eq!(clock.epoch(), 1);
        assert!(!clock.observe_progress(10.4, now, active_loop()));
        assert_eq!(clock.epoch(), 1);
    }

    #[test]
    fn every_discontinuity_bumps_exactly_once() {
        let now = Instant::now();
        let mut clock = PositionClock::default();
        clock.jump(Discontinuity::Seek, Some(42.0), Some(now));
        assert_eq!(
            (clock.time_pos(), clock.time_pos_at(), clock.epoch()),
            (Some(42.0), Some(now), 1)
        );
        clock.jump(Discontinuity::TransportRecovery, Some(42.0), None);
        assert_eq!(
            (clock.time_pos(), clock.time_pos_at(), clock.epoch()),
            (Some(42.0), None, 2)
        );
        clock.mark_discontinuity(Discontinuity::Seek);
        assert_eq!((clock.time_pos(), clock.epoch()), (Some(42.0), 3));
    }

    #[test]
    fn anchor_and_quiet_reposition_never_bump() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(3);
        let mut clock = PositionClock::default();
        clock.observe_progress(7.0, t0, AbLoopState::Off);
        clock.rebase(t1);
        assert_eq!(
            (clock.time_pos(), clock.time_pos_at(), clock.epoch()),
            (Some(7.0), Some(t1), 0)
        );
        clock.reposition_quietly(Some(30.0));
        assert_eq!(
            (clock.time_pos(), clock.time_pos_at(), clock.epoch()),
            (Some(30.0), None, 0)
        );
    }

    #[test]
    fn epoch_wraps_instead_of_overflowing() {
        let mut clock = PositionClock::default();
        clock.set_raw(None, None, u64::MAX);
        clock.mark_discontinuity(Discontinuity::Stop);
        assert_eq!(clock.epoch(), 0);
    }
}
