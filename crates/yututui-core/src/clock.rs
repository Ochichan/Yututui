//! Playhead clock with private fields so every position update explicitly chooses between
//! bumping the media-session discontinuity `epoch` or updating progress/anchor quietly.

use std::time::Instant;

use crate::ab_loop::AbLoopState;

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

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PositionClock {
    time_pos: Option<f64>,
    time_pos_at: Option<Instant>,
    epoch: u64,
    seek: SeekState,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum SeekState {
    #[default]
    Idle,
    Pending,
    Landed,
}

impl PositionClock {
    pub fn seek_landed(&self) -> bool {
        self.seek == SeekState::Landed
    }

    /// A correction belongs to the seek admitted immediately after the captured epoch.
    pub fn confirm_seek(&mut self, prior_epoch: u64, seconds: f64, now: Instant) -> bool {
        if self.seek != SeekState::Pending
            || self.epoch != prior_epoch.wrapping_add(1)
            || !seconds.is_finite()
            || seconds < 0.0
        {
            return false;
        }
        self.seek = SeekState::Landed;
        self.time_pos = Some(seconds);
        self.time_pos_at = Some(now);
        true
    }

    pub fn time_pos(&self) -> Option<f64> {
        self.time_pos
    }

    pub fn time_pos_at(&self) -> Option<Instant> {
        self.time_pos_at
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Bumps `epoch` if mpv automatically wrapped an active A-B loop from B back to A.
    pub fn observe_progress(&mut self, pos: f64, now: Instant, ab_loop: AbLoopState) -> bool {
        let wrapped = ab_loop.is_loop_wrap(self.time_pos, pos);
        self.time_pos = Some(pos);
        self.time_pos_at = Some(now);
        if wrapped {
            self.bump(Discontinuity::LoopWrap);
        }
        wrapped
    }

    pub fn jump(&mut self, reason: Discontinuity, time_pos: Option<f64>, anchor: Option<Instant>) {
        self.time_pos = time_pos;
        self.time_pos_at = anchor;
        self.bump(reason);
    }

    /// Bump `epoch` when the landing position is not yet known (relative seek, live resync).
    pub fn mark_discontinuity(&mut self, reason: Discontinuity) {
        self.bump(reason);
    }

    /// Re-anchor interpolation on pause/resume without bumping `epoch`.
    pub fn rebase(&mut self, now: Instant) {
        self.time_pos_at = Some(now);
    }

    /// Update playhead during transport recovery without repeating the already-announced bump.
    pub fn reposition_quietly(&mut self, time_pos: Option<f64>) {
        self.time_pos = time_pos;
        self.time_pos_at = None;
    }

    /// Test/perf fixture seam; `scripts/check-app-boundaries.sh` rejects non-test callers in `src/`.
    #[doc(hidden)]
    pub fn set_raw(&mut self, time_pos: Option<f64>, time_pos_at: Option<Instant>, epoch: u64) {
        self.time_pos = time_pos;
        self.time_pos_at = time_pos_at;
        self.epoch = epoch;
        self.seek = SeekState::Idle;
    }

    // Sole `epoch` increment; every position discontinuity goes through this method.
    fn bump(&mut self, reason: Discontinuity) {
        self.seek = if reason == Discontinuity::Seek {
            SeekState::Pending
        } else {
            SeekState::Idle
        };
        self.epoch = self.epoch.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn seek_correction_is_single_use_and_never_creates_a_second_epoch() {
        let mut clock = PositionClock::default();
        let now = Instant::now();
        clock.set_raw(Some(1.0), None, u64::MAX);
        clock.mark_discontinuity(Discontinuity::Seek);
        assert!(!clock.confirm_seek(u64::MAX, f64::NAN, now));
        assert!(clock.confirm_seek(u64::MAX, 1.25, now));
        assert_eq!((clock.time_pos(), clock.epoch()), (Some(1.25), 0));
        assert!(!clock.confirm_seek(u64::MAX, 2.0, now));
        clock.mark_discontinuity(Discontinuity::Seek);
        clock.mark_discontinuity(Discontinuity::Seek);
        assert!(!clock.seek_landed());
        assert!(!clock.confirm_seek(0, 4.0, now));
        assert!(clock.confirm_seek(1, 3.0, now));
        clock.mark_discontinuity(Discontinuity::Stop);
        assert!(!clock.confirm_seek(2, 7.0, now));
        assert!(!clock.seek_landed());
    }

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
