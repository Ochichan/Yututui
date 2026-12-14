//! Request-level playback quality and recovery outcome tracking.
//!
//! Enforces the request conservation law (PB-01):
//! `user_requests == confirmed_progress + paused_restore + explicit_failure + unexpected_skip + user_cancelled + active_request_count`
//! and the mid-track recovery conservation law:
//! `midtrack_recoveries == midtrack_recoveries_confirmed + midtrack_recoveries_failed + midtrack_recoveries_cancelled + active_recovery_count`.

/// Window after a confirmed recovery during which a subsequent error or repeat recovery counts as a relapse.
pub const RECOVERY_RELAPSE_WINDOW_MS: u64 = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackRequestOutcome {
    ConfirmedProgress {
        time_to_first_progress_ms: u64,
        attempts: u32,
    },
    PausedRestore {
        confirmation_ms: u64,
        attempts: u32,
    },
    ExplicitFailure {
        attempts: u32,
        had_file_loaded: bool,
        recovery_relapse: bool,
    },
    UnexpectedSkip {
        attempts: u32,
        had_file_loaded: bool,
        recovery_relapse: bool,
    },
    UserCancelled {
        attempts: u32,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlaybackQualityCounters {
    pub user_requests: u64,
    pub total_attempts: u64,
    pub confirmed_progress: u64,
    pub paused_restore: u64,
    pub explicit_failure: u64,
    pub unexpected_skip: u64,
    pub user_cancelled: u64,
    pub false_success: u64,
    pub midtrack_recoveries: u64,
    pub midtrack_recoveries_confirmed: u64,
    pub midtrack_recoveries_failed: u64,
    pub midtrack_recoveries_cancelled: u64,
    pub recovery_relapse: u64,
    /// Cumulative latency until first positive `TimePos` (includes mpv's ~1s integer-second floor).
    pub first_progress_total_ms: u64,
    /// Maximum single-request latency until first positive `TimePos` (includes mpv's ~1s integer-second floor).
    pub first_progress_max_ms: u64,
}

impl PlaybackQualityCounters {
    pub const fn settled_requests(self) -> u64 {
        self.confirmed_progress
            .saturating_add(self.paused_restore)
            .saturating_add(self.explicit_failure)
            .saturating_add(self.unexpected_skip)
            .saturating_add(self.user_cancelled)
    }

    pub const fn settled_midtrack_recoveries(self) -> u64 {
        self.midtrack_recoveries_confirmed
            .saturating_add(self.midtrack_recoveries_failed)
            .saturating_add(self.midtrack_recoveries_cancelled)
    }

    pub fn merge_delta(&mut self, before: Self, after: Self) {
        let add = |target: &mut u64, prev: u64, next: u64| {
            *target = target.saturating_add(next.saturating_sub(prev));
        };
        add(
            &mut self.user_requests,
            before.user_requests,
            after.user_requests,
        );
        add(
            &mut self.total_attempts,
            before.total_attempts,
            after.total_attempts,
        );
        add(
            &mut self.confirmed_progress,
            before.confirmed_progress,
            after.confirmed_progress,
        );
        add(
            &mut self.paused_restore,
            before.paused_restore,
            after.paused_restore,
        );
        add(
            &mut self.explicit_failure,
            before.explicit_failure,
            after.explicit_failure,
        );
        add(
            &mut self.unexpected_skip,
            before.unexpected_skip,
            after.unexpected_skip,
        );
        add(
            &mut self.user_cancelled,
            before.user_cancelled,
            after.user_cancelled,
        );
        add(
            &mut self.false_success,
            before.false_success,
            after.false_success,
        );
        add(
            &mut self.midtrack_recoveries,
            before.midtrack_recoveries,
            after.midtrack_recoveries,
        );
        add(
            &mut self.midtrack_recoveries_confirmed,
            before.midtrack_recoveries_confirmed,
            after.midtrack_recoveries_confirmed,
        );
        add(
            &mut self.midtrack_recoveries_failed,
            before.midtrack_recoveries_failed,
            after.midtrack_recoveries_failed,
        );
        add(
            &mut self.midtrack_recoveries_cancelled,
            before.midtrack_recoveries_cancelled,
            after.midtrack_recoveries_cancelled,
        );
        add(
            &mut self.recovery_relapse,
            before.recovery_relapse,
            after.recovery_relapse,
        );
        let progress_delta = after
            .confirmed_progress
            .saturating_sub(before.confirmed_progress);
        let latency_delta = after
            .first_progress_total_ms
            .saturating_sub(before.first_progress_total_ms);
        self.first_progress_total_ms = self.first_progress_total_ms.saturating_add(latency_delta);
        if progress_delta == 1 {
            self.first_progress_max_ms = self.first_progress_max_ms.max(latency_delta);
        } else if progress_delta > 1 {
            let candidate = if after.first_progress_max_ms > before.first_progress_max_ms {
                after.first_progress_max_ms
            } else {
                latency_delta
            };
            self.first_progress_max_ms = self
                .first_progress_max_ms
                .max(candidate)
                .min(self.first_progress_total_ms);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ActiveRequest {
    started_at_ms: u64,
    attempts: u32,
    start_paused: bool,
    file_loaded: bool,
    saw_zero_pos: bool,
    from_recovery: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ActiveMidtrackRecovery {
    attempts: u32,
    start_paused: bool,
    file_loaded: bool,
    saw_zero_pos: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlaybackRequestTracker {
    active_request: Option<ActiveRequest>,
    active_recovery: Option<ActiveMidtrackRecovery>,
    last_recovery_confirmed_at_ms: Option<u64>,
    counters: PlaybackQualityCounters,
}

impl PlaybackRequestTracker {
    pub const fn counters(&self) -> PlaybackQualityCounters {
        self.counters
    }

    pub const fn active_request_count(&self) -> u64 {
        if self.active_request.is_some() { 1 } else { 0 }
    }

    pub const fn active_recovery_count(&self) -> u64 {
        if self.active_recovery.is_some() { 1 } else { 0 }
    }

    pub const fn active_request_attempts(&self) -> Option<u32> {
        match self.active_request {
            Some(request) => Some(request.attempts),
            None => None,
        }
    }

    pub const fn check_invariants(&self) -> bool {
        let c = self.counters;
        let pb01 = c.user_requests
            == c.settled_requests()
                .saturating_add(self.active_request_count());
        let pb01b = c.midtrack_recoveries
            == c.settled_midtrack_recoveries()
                .saturating_add(self.active_recovery_count());
        let attempts_ok = c.total_attempts >= c.user_requests.saturating_add(c.midtrack_recoveries);
        let false_success_ok = c.false_success
            <= c.explicit_failure
                .saturating_add(c.unexpected_skip)
                .saturating_add(c.midtrack_recoveries_failed);
        let latency_ok = if c.confirmed_progress == 0 {
            c.first_progress_total_ms == 0 && c.first_progress_max_ms == 0
        } else {
            c.first_progress_max_ms <= c.first_progress_total_ms
        };
        pb01 && pb01b && attempts_ok && false_success_ok && latency_ok
    }

    pub fn begin_request(
        &mut self,
        now_ms: u64,
        start_paused: bool,
    ) -> Option<PlaybackRequestOutcome> {
        let cancelled = self.active_request.take().map(|previous| {
            self.counters.user_cancelled = self.counters.user_cancelled.saturating_add(1);
            PlaybackRequestOutcome::UserCancelled {
                attempts: previous.attempts,
            }
        });
        if self.active_recovery.take().is_some() {
            self.counters.midtrack_recoveries_cancelled = self
                .counters
                .midtrack_recoveries_cancelled
                .saturating_add(1);
        }
        self.last_recovery_confirmed_at_ms = None;
        self.counters.user_requests = self.counters.user_requests.saturating_add(1);
        self.counters.total_attempts = self.counters.total_attempts.saturating_add(1);
        self.active_request = Some(ActiveRequest {
            started_at_ms: now_ms,
            attempts: 1,
            start_paused,
            file_loaded: false,
            saw_zero_pos: false,
            from_recovery: false,
        });
        cancelled
    }

    pub fn set_request_start_paused(
        &mut self,
        now_ms: u64,
        start_paused: bool,
    ) -> Option<PlaybackRequestOutcome> {
        if let Some(request) = self.active_request.as_mut() {
            request.start_paused = start_paused;
            if start_paused && request.file_loaded && request.saw_zero_pos {
                let request = self.active_request.take()?;
                return Some(self.settle_paused_request(now_ms, request));
            }
        } else if let Some(recovery) = self.active_recovery.as_mut() {
            recovery.start_paused = start_paused;
            if start_paused && recovery.file_loaded && recovery.saw_zero_pos {
                self.active_recovery = None;
                self.confirm_midtrack_recovery(now_ms);
            }
        }
        None
    }

    pub fn record_internal_retry(
        &mut self,
        now_ms: u64,
        midtrack_recovery: bool,
        start_paused: bool,
    ) {
        if midtrack_recovery {
            let _ = self.consume_recovery_relapse(now_ms);
        }
        if let Some(request) = self.active_request.as_mut() {
            self.counters.total_attempts = self.counters.total_attempts.saturating_add(1);
            request.attempts = request.attempts.saturating_add(1);
            request.file_loaded = false;
            request.saw_zero_pos = false;
            request.start_paused = start_paused;
            request.from_recovery |= midtrack_recovery;
        } else if let Some(recovery) = self.active_recovery.as_mut() {
            self.counters.total_attempts = self.counters.total_attempts.saturating_add(1);
            recovery.attempts = recovery.attempts.saturating_add(1);
            recovery.file_loaded = false;
            recovery.saw_zero_pos = false;
            recovery.start_paused = start_paused;
        } else if midtrack_recovery {
            self.counters.total_attempts = self.counters.total_attempts.saturating_add(1);
            self.counters.midtrack_recoveries = self.counters.midtrack_recoveries.saturating_add(1);
            self.active_recovery = Some(ActiveMidtrackRecovery {
                attempts: 1,
                start_paused,
                file_loaded: false,
                saw_zero_pos: false,
            });
        }
    }

    pub fn record_file_loaded(
        &mut self,
        now_ms: u64,
        paused: bool,
    ) -> Option<PlaybackRequestOutcome> {
        if let Some(request) = self.active_request.as_mut() {
            request.file_loaded = true;
            if paused && request.start_paused && request.saw_zero_pos {
                let request = self.active_request.take()?;
                return Some(self.settle_paused_request(now_ms, request));
            }
        } else if let Some(recovery) = self.active_recovery.as_mut() {
            recovery.file_loaded = true;
            if paused && recovery.start_paused && recovery.saw_zero_pos {
                self.active_recovery = None;
                self.confirm_midtrack_recovery(now_ms);
            }
        }
        None
    }

    pub fn record_progress(
        &mut self,
        now_ms: u64,
        position_secs: f64,
        paused: bool,
    ) -> Option<PlaybackRequestOutcome> {
        if !position_secs.is_finite() || position_secs < 0.0 {
            return None;
        }
        if let Some(request) = self.active_request.as_mut() {
            if position_secs == 0.0 {
                request.saw_zero_pos = true;
            }
            if !paused && position_secs > 0.0 {
                let request = self.active_request.take()?;
                return Some(self.settle_confirmed_progress(now_ms, request));
            }
            if paused && request.start_paused && (position_secs > 0.0 || request.file_loaded) {
                let request = self.active_request.take()?;
                return Some(self.settle_paused_request(now_ms, request));
            }
            return None;
        }

        if let Some(recovery) = self.active_recovery.as_mut() {
            if position_secs == 0.0 {
                recovery.saw_zero_pos = true;
            }
            let active_progress = !paused && position_secs > 0.0;
            let paused_confirmed =
                paused && recovery.start_paused && (position_secs > 0.0 || recovery.file_loaded);
            if active_progress || paused_confirmed {
                self.active_recovery = None;
                self.confirm_midtrack_recovery(now_ms);
            }
        }
        None
    }

    pub fn record_paused_restore_confirmed(
        &mut self,
        now_ms: u64,
        position_secs: f64,
        paused: bool,
    ) -> Option<PlaybackRequestOutcome> {
        if !paused || !position_secs.is_finite() || position_secs < 0.0 {
            return None;
        }
        if let Some(request) = self.active_request {
            if request.start_paused {
                self.active_request = None;
                return Some(self.settle_paused_request(now_ms, request));
            }
            return None;
        }
        if let Some(recovery) = self.active_recovery
            && recovery.start_paused
        {
            self.active_recovery = None;
            self.confirm_midtrack_recovery(now_ms);
        }
        None
    }

    pub fn record_unexpected_skip(&mut self, now_ms: u64) -> Option<PlaybackRequestOutcome> {
        let recovery_relapse = self.consume_recovery_relapse(now_ms);
        if let Some(request) = self.active_request.take() {
            self.counters.unexpected_skip = self.counters.unexpected_skip.saturating_add(1);
            if request.file_loaded {
                self.counters.false_success = self.counters.false_success.saturating_add(1);
            }
            return Some(PlaybackRequestOutcome::UnexpectedSkip {
                attempts: request.attempts,
                had_file_loaded: request.file_loaded,
                recovery_relapse,
            });
        }
        if let Some(recovery) = self.active_recovery.take() {
            self.counters.midtrack_recoveries_failed =
                self.counters.midtrack_recoveries_failed.saturating_add(1);
            if recovery.file_loaded {
                self.counters.false_success = self.counters.false_success.saturating_add(1);
            }
        }
        None
    }

    pub fn record_explicit_failure(&mut self, now_ms: u64) -> Option<PlaybackRequestOutcome> {
        let recovery_relapse = self.consume_recovery_relapse(now_ms);
        if let Some(request) = self.active_request.take() {
            self.counters.explicit_failure = self.counters.explicit_failure.saturating_add(1);
            if request.file_loaded {
                self.counters.false_success = self.counters.false_success.saturating_add(1);
            }
            return Some(PlaybackRequestOutcome::ExplicitFailure {
                attempts: request.attempts,
                had_file_loaded: request.file_loaded,
                recovery_relapse,
            });
        }
        if let Some(recovery) = self.active_recovery.take() {
            self.counters.midtrack_recoveries_failed =
                self.counters.midtrack_recoveries_failed.saturating_add(1);
            if recovery.file_loaded {
                self.counters.false_success = self.counters.false_success.saturating_add(1);
            }
        }
        None
    }

    pub fn record_user_cancel(&mut self) -> Option<PlaybackRequestOutcome> {
        self.last_recovery_confirmed_at_ms = None;
        if self.active_recovery.take().is_some() {
            self.counters.midtrack_recoveries_cancelled = self
                .counters
                .midtrack_recoveries_cancelled
                .saturating_add(1);
        }
        self.active_request.take().map(|request| {
            self.counters.user_cancelled = self.counters.user_cancelled.saturating_add(1);
            PlaybackRequestOutcome::UserCancelled {
                attempts: request.attempts,
            }
        })
    }

    pub fn record_normal_eof(
        &mut self,
        now_ms: u64,
        advancing_to_next: bool,
    ) -> Option<PlaybackRequestOutcome> {
        if let Some(request) = self.active_request.take() {
            if !request.file_loaded {
                let recovery_relapse = self.consume_recovery_relapse(now_ms);
                return if advancing_to_next {
                    self.counters.unexpected_skip = self.counters.unexpected_skip.saturating_add(1);
                    Some(PlaybackRequestOutcome::UnexpectedSkip {
                        attempts: request.attempts,
                        had_file_loaded: false,
                        recovery_relapse,
                    })
                } else {
                    self.counters.explicit_failure =
                        self.counters.explicit_failure.saturating_add(1);
                    Some(PlaybackRequestOutcome::ExplicitFailure {
                        attempts: request.attempts,
                        had_file_loaded: false,
                        recovery_relapse,
                    })
                };
            }
            self.last_recovery_confirmed_at_ms = None;
            return if request.start_paused {
                let confirmation_ms = now_ms.saturating_sub(request.started_at_ms);
                self.counters.paused_restore = self.counters.paused_restore.saturating_add(1);
                Some(PlaybackRequestOutcome::PausedRestore {
                    confirmation_ms,
                    attempts: request.attempts,
                })
            } else {
                let latency_ms = now_ms.saturating_sub(request.started_at_ms);
                self.counters.confirmed_progress =
                    self.counters.confirmed_progress.saturating_add(1);
                self.counters.first_progress_total_ms = self
                    .counters
                    .first_progress_total_ms
                    .saturating_add(latency_ms);
                self.counters.first_progress_max_ms =
                    self.counters.first_progress_max_ms.max(latency_ms);
                Some(PlaybackRequestOutcome::ConfirmedProgress {
                    time_to_first_progress_ms: latency_ms,
                    attempts: request.attempts,
                })
            };
        }
        if let Some(recovery) = self.active_recovery.take() {
            if recovery.file_loaded {
                self.last_recovery_confirmed_at_ms = None;
                self.counters.midtrack_recoveries_confirmed = self
                    .counters
                    .midtrack_recoveries_confirmed
                    .saturating_add(1);
            } else {
                let _ = self.consume_recovery_relapse(now_ms);
                self.counters.midtrack_recoveries_failed =
                    self.counters.midtrack_recoveries_failed.saturating_add(1);
            }
            return None;
        }
        self.last_recovery_confirmed_at_ms = None;
        None
    }

    fn settle_confirmed_progress(
        &mut self,
        now_ms: u64,
        request: ActiveRequest,
    ) -> PlaybackRequestOutcome {
        let latency_ms = now_ms.saturating_sub(request.started_at_ms);
        self.counters.confirmed_progress = self.counters.confirmed_progress.saturating_add(1);
        self.counters.first_progress_total_ms = self
            .counters
            .first_progress_total_ms
            .saturating_add(latency_ms);
        self.counters.first_progress_max_ms = self.counters.first_progress_max_ms.max(latency_ms);
        if request.from_recovery {
            self.last_recovery_confirmed_at_ms = Some(now_ms);
        }
        PlaybackRequestOutcome::ConfirmedProgress {
            time_to_first_progress_ms: latency_ms,
            attempts: request.attempts,
        }
    }

    fn settle_paused_request(
        &mut self,
        now_ms: u64,
        request: ActiveRequest,
    ) -> PlaybackRequestOutcome {
        let confirmation_ms = now_ms.saturating_sub(request.started_at_ms);
        self.counters.paused_restore = self.counters.paused_restore.saturating_add(1);
        if request.from_recovery {
            self.last_recovery_confirmed_at_ms = Some(now_ms);
        }
        PlaybackRequestOutcome::PausedRestore {
            confirmation_ms,
            attempts: request.attempts,
        }
    }

    fn confirm_midtrack_recovery(&mut self, now_ms: u64) {
        self.counters.midtrack_recoveries_confirmed = self
            .counters
            .midtrack_recoveries_confirmed
            .saturating_add(1);
        self.last_recovery_confirmed_at_ms = Some(now_ms);
    }

    fn consume_recovery_relapse(&mut self, now_ms: u64) -> bool {
        let Some(confirmed_at) = self.last_recovery_confirmed_at_ms.take() else {
            return false;
        };
        if now_ms.saturating_sub(confirmed_at) <= RECOVERY_RELAPSE_WINDOW_MS {
            self.counters.recovery_relapse = self.counters.recovery_relapse.saturating_add(1);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_loaded_without_progress_counts_as_false_success_never_confirmed_progress() {
        let mut tracker = PlaybackRequestTracker::default();
        assert_eq!(tracker.begin_request(100, false), None);
        assert_eq!(tracker.record_file_loaded(110, false), None);
        assert_eq!(tracker.record_progress(120, 0.0, false), None);
        assert_eq!(
            tracker.record_unexpected_skip(250),
            Some(PlaybackRequestOutcome::UnexpectedSkip {
                attempts: 1,
                had_file_loaded: true,
                recovery_relapse: false,
            })
        );
        let c = tracker.counters();
        assert_eq!(c.user_requests, 1);
        assert_eq!(c.confirmed_progress, 0);
        assert_eq!(c.unexpected_skip, 1);
        assert_eq!(c.false_success, 1);
        assert!(tracker.check_invariants());
    }

    #[test]
    fn startup_internal_retries_amplify_attempts_without_adding_user_requests() {
        let mut tracker = PlaybackRequestTracker::default();
        tracker.begin_request(1_000, false);
        tracker.record_file_loaded(1_100, false);
        // Prefetch watch retry + generic load retry + yt-dlp heal retry
        tracker.record_internal_retry(1_200, false, false);
        tracker.record_internal_retry(1_500, false, false);
        tracker.record_internal_retry(2_000, false, false);
        assert_eq!(tracker.active_request_attempts(), Some(4));

        // Retry cleared stale file_loaded from attempt 1; failure before reload is not false_success
        let mut failing = tracker;
        assert_eq!(
            failing.record_explicit_failure(2_100),
            Some(PlaybackRequestOutcome::ExplicitFailure {
                attempts: 4,
                had_file_loaded: false,
                recovery_relapse: false,
            })
        );
        assert_eq!(failing.counters().false_success, 0);
        assert_eq!(failing.counters().user_requests, 1);
        assert_eq!(failing.counters().total_attempts, 4);
        assert!(failing.check_invariants());

        // Succeeding on attempt 4 records total time-to-first-progress since initial request.
        tracker.record_file_loaded(2_200, false);
        assert_eq!(
            tracker.record_progress(2_350, 0.4, false),
            Some(PlaybackRequestOutcome::ConfirmedProgress {
                time_to_first_progress_ms: 1_350,
                attempts: 4,
            })
        );
        let c = tracker.counters();
        assert_eq!(c.user_requests, 1);
        assert_eq!(c.total_attempts, 4);
        assert_eq!(c.confirmed_progress, 1);
        assert_eq!(c.first_progress_total_ms, 1_350);
        assert_eq!(c.first_progress_max_ms, 1_350);
        assert!(tracker.check_invariants());
    }

    #[test]
    fn paused_restore_settles_distinctly_from_active_progress_and_failure() {
        let mut tracker = PlaybackRequestTracker::default();
        tracker.begin_request(500, true);
        assert_eq!(
            tracker.record_paused_restore_confirmed(640, 120.0, true),
            Some(PlaybackRequestOutcome::PausedRestore {
                confirmation_ms: 140,
                attempts: 1,
            })
        );
        let c = tracker.counters();
        assert_eq!(c.user_requests, 1);
        assert_eq!(c.paused_restore, 1);
        assert_eq!(c.confirmed_progress, 0);
        assert_eq!(c.explicit_failure, 0);
        assert_eq!(c.first_progress_total_ms, 0);
        assert!(tracker.check_invariants());
    }

    #[test]
    fn paused_zero_pos_before_file_loaded_and_pause_during_load_settle_cleanly() {
        // TimePos(0.0) arriving before FileLoaded on a paused load at 0.0s.
        let mut tracker = PlaybackRequestTracker::default();
        tracker.begin_request(100, true);
        assert_eq!(tracker.record_progress(150, 0.0, true), None);
        assert_eq!(
            tracker.record_file_loaded(220, true),
            Some(PlaybackRequestOutcome::PausedRestore {
                confirmation_ms: 120,
                attempts: 1,
            })
        );
        assert!(tracker.check_invariants());

        // User pauses during startup after FileLoaded + TimePos(0.0); unpausing later must not log fake latency.
        let mut paused_mid_load = PlaybackRequestTracker::default();
        paused_mid_load.begin_request(1_000, false);
        assert_eq!(paused_mid_load.record_file_loaded(1_100, false), None);
        assert_eq!(paused_mid_load.record_progress(1_120, 0.0, false), None);
        assert_eq!(
            paused_mid_load.set_request_start_paused(1_200, true),
            Some(PlaybackRequestOutcome::PausedRestore {
                confirmation_ms: 200,
                attempts: 1,
            })
        );
        assert_eq!(paused_mid_load.record_progress(600_000, 1.0, false), None);
        assert_eq!(paused_mid_load.counters().first_progress_max_ms, 0);
        assert_eq!(paused_mid_load.counters().paused_restore, 1);
        assert!(paused_mid_load.check_invariants());
    }

    #[test]
    fn eof_requires_file_loaded_to_confirm_and_respects_paused_state() {
        let mut unloaded_eof = PlaybackRequestTracker::default();
        unloaded_eof.begin_request(10, false);
        assert_eq!(
            unloaded_eof.record_normal_eof(50, false),
            Some(PlaybackRequestOutcome::ExplicitFailure {
                attempts: 1,
                had_file_loaded: false,
                recovery_relapse: false,
            })
        );
        assert_eq!(unloaded_eof.counters().confirmed_progress, 0);
        assert_eq!(unloaded_eof.counters().explicit_failure, 1);
        assert!(unloaded_eof.check_invariants());

        let mut unloaded_skip = PlaybackRequestTracker::default();
        unloaded_skip.begin_request(10, false);
        assert_eq!(
            unloaded_skip.record_normal_eof(50, true),
            Some(PlaybackRequestOutcome::UnexpectedSkip {
                attempts: 1,
                had_file_loaded: false,
                recovery_relapse: false,
            })
        );
        assert_eq!(unloaded_skip.counters().unexpected_skip, 1);
        assert!(unloaded_skip.check_invariants());

        let mut short_track = PlaybackRequestTracker::default();
        short_track.begin_request(10, false);
        short_track.record_file_loaded(30, false);
        assert_eq!(
            short_track.record_normal_eof(120, false),
            Some(PlaybackRequestOutcome::ConfirmedProgress {
                time_to_first_progress_ms: 110,
                attempts: 1,
            })
        );
        assert!(short_track.check_invariants());

        let mut paused_eof = PlaybackRequestTracker::default();
        paused_eof.begin_request(10, true);
        paused_eof.record_file_loaded(30, true);
        assert_eq!(
            paused_eof.record_normal_eof(120, false),
            Some(PlaybackRequestOutcome::PausedRestore {
                confirmation_ms: 110,
                attempts: 1,
            })
        );
        assert_eq!(paused_eof.counters().confirmed_progress, 0);
        assert_eq!(paused_eof.counters().paused_restore, 1);
        assert!(paused_eof.check_invariants());
    }

    #[test]
    fn stray_startup_retry_after_cancel_does_not_open_midtrack_recovery() {
        let mut tracker = PlaybackRequestTracker::default();
        tracker.begin_request(10, false);
        tracker.record_user_cancel();
        tracker.record_internal_retry(50, false, false);
        assert_eq!(tracker.counters().midtrack_recoveries, 0);
        assert_eq!(tracker.active_recovery_count(), 0);
        assert!(tracker.check_invariants());
    }

    #[test]
    fn merge_delta_preserves_max_le_total_across_multistep_deltas() {
        let before = PlaybackQualityCounters {
            confirmed_progress: 1,
            first_progress_total_ms: 5_000,
            first_progress_max_ms: 5_000,
            ..Default::default()
        };
        let after = PlaybackQualityCounters {
            confirmed_progress: 3,
            first_progress_total_ms: 5_200,
            first_progress_max_ms: 5_000,
            ..Default::default()
        };
        let mut target = PlaybackQualityCounters::default();
        target.merge_delta(before, after);
        assert_eq!(target.confirmed_progress, 2);
        assert_eq!(target.first_progress_total_ms, 200);
        assert!(target.first_progress_max_ms <= target.first_progress_total_ms);
    }

    #[test]
    fn user_cancel_during_retry_never_counts_as_failure_or_skip() {
        let mut tracker = PlaybackRequestTracker::default();
        tracker.begin_request(100, false);
        tracker.record_file_loaded(150, false);
        tracker.record_internal_retry(200, false, false);
        assert_eq!(
            tracker.record_user_cancel(),
            Some(PlaybackRequestOutcome::UserCancelled { attempts: 2 })
        );
        let c = tracker.counters();
        assert_eq!(c.user_requests, 1);
        assert_eq!(c.total_attempts, 2);
        assert_eq!(c.user_cancelled, 1);
        assert_eq!(c.explicit_failure, 0);
        assert_eq!(c.unexpected_skip, 0);
        assert_eq!(c.false_success, 0);
        assert!(tracker.check_invariants());
    }

    #[test]
    fn midtrack_recovery_relapse_triggers_only_within_ten_second_window() {
        let mut tracker = PlaybackRequestTracker::default();
        tracker.begin_request(0, false);
        tracker.record_progress(250, 1.0, false);

        // First mid-track 403 recovery at 60s -> confirms at 60.8s
        tracker.record_internal_retry(60_000, true, false);
        tracker.record_file_loaded(60_400, false);
        assert_eq!(tracker.record_progress(60_800, 60.2, false), None);
        assert_eq!(tracker.counters().midtrack_recoveries, 1);
        assert_eq!(tracker.counters().midtrack_recoveries_confirmed, 1);
        assert_eq!(tracker.counters().recovery_relapse, 0);

        // Relapse within 10s (at 68.0s, delta = 7.2s <= 10s)
        tracker.record_internal_retry(68_000, true, false);
        assert_eq!(tracker.counters().recovery_relapse, 1);
        assert_eq!(tracker.counters().midtrack_recoveries, 2);
        assert_eq!(tracker.record_progress(68_500, 68.1, false), None);
        assert_eq!(tracker.counters().midtrack_recoveries_confirmed, 2);

        // Error strictly outside 10s window (at 78_501ms, delta = 10_001ms > 10s) is NOT a relapse
        tracker.record_internal_retry(78_501, true, false);
        assert_eq!(tracker.counters().recovery_relapse, 1);
        tracker.record_file_loaded(78_800, false);
        tracker.record_explicit_failure(79_000);
        let c = tracker.counters();
        assert_eq!(c.midtrack_recoveries, 3);
        assert_eq!(c.midtrack_recoveries_confirmed, 2);
        assert_eq!(c.midtrack_recoveries_failed, 1);
        assert_eq!(c.false_success, 1);
        assert_eq!(c.user_requests, 1);
        assert_eq!(c.confirmed_progress, 1);
        assert!(tracker.check_invariants());
    }

    #[test]
    fn pb01_and_recovery_conservation_hold_across_randomized_event_traces() {
        let mut state = 0x517c_c1b7_2722_0a95u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };

        for _ in 0..250 {
            let mut tracker = PlaybackRequestTracker::default();
            let mut merged = PlaybackQualityCounters::default();
            let mut now_ms = 0u64;
            for _ in 0..80 {
                let before = tracker.counters();
                now_ms = now_ms.saturating_add(next() % 4_500);
                let paused = (next() & 1) == 1;
                match next() % 10 {
                    0 => {
                        let _ = tracker.begin_request(now_ms, paused);
                    }
                    1 => tracker.record_internal_retry(now_ms, (next() & 1) == 1, paused),
                    2 => {
                        let _ = tracker.record_file_loaded(now_ms, paused);
                    }
                    3 => {
                        let pos = match next() % 5 {
                            0 => 0.0,
                            1 => f64::NAN,
                            2 => -1.0,
                            _ => (next() % 500 + 1) as f64 / 10.0,
                        };
                        let _ = tracker.record_progress(now_ms, pos, paused);
                    }
                    4 => {
                        let _ = tracker.record_paused_restore_confirmed(
                            now_ms,
                            (next() % 600) as f64,
                            paused,
                        );
                    }
                    5 => {
                        let _ = tracker.record_unexpected_skip(now_ms);
                    }
                    6 => {
                        let _ = tracker.record_explicit_failure(now_ms);
                    }
                    7 => {
                        let _ = tracker.record_user_cancel();
                    }
                    8 => {
                        let _ = tracker.record_normal_eof(now_ms, (next() & 1) == 1);
                    }
                    _ => {
                        let _ = tracker.set_request_start_paused(now_ms, paused);
                    }
                }
                let after = tracker.counters();
                merged.merge_delta(before, after);
                assert!(
                    tracker.check_invariants(),
                    "PB-01 violated: tracker={tracker:?}"
                );
                assert_eq!(merged, after, "delta merge must match tracker counters");
            }
        }
    }
}
