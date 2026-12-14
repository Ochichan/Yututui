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
    pub first_progress_total_ms: u64,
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
            self.first_progress_max_ms =
                self.first_progress_max_ms.max(after.first_progress_max_ms);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ActiveRequest {
    started_at_ms: u64,
    attempts: u32,
    start_paused: bool,
    file_loaded: bool,
    from_recovery: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ActiveMidtrackRecovery {
    attempts: u32,
    start_paused: bool,
    file_loaded: bool,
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
            from_recovery: false,
        });
        cancelled
    }

    pub fn set_request_start_paused(&mut self, start_paused: bool) {
        if let Some(request) = self.active_request.as_mut() {
            request.start_paused = start_paused;
        }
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
        self.counters.total_attempts = self.counters.total_attempts.saturating_add(1);
        if let Some(request) = self.active_request.as_mut() {
            request.attempts = request.attempts.saturating_add(1);
            request.file_loaded = false;
            request.start_paused = start_paused;
            request.from_recovery |= midtrack_recovery;
        } else if let Some(recovery) = self.active_recovery.as_mut() {
            recovery.attempts = recovery.attempts.saturating_add(1);
            recovery.file_loaded = false;
            recovery.start_paused = start_paused;
        } else {
            self.counters.midtrack_recoveries = self.counters.midtrack_recoveries.saturating_add(1);
            self.active_recovery = Some(ActiveMidtrackRecovery {
                attempts: 1,
                start_paused,
                file_loaded: false,
            });
        }
    }

    pub fn record_file_loaded(&mut self) {
        if let Some(request) = self.active_request.as_mut() {
            request.file_loaded = true;
        } else if let Some(recovery) = self.active_recovery.as_mut() {
            recovery.file_loaded = true;
        }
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
        if let Some(request) = self.active_request {
            if !paused && position_secs > 0.0 {
                self.active_request = None;
                let latency_ms = now_ms.saturating_sub(request.started_at_ms);
                self.counters.confirmed_progress =
                    self.counters.confirmed_progress.saturating_add(1);
                self.counters.first_progress_total_ms = self
                    .counters
                    .first_progress_total_ms
                    .saturating_add(latency_ms);
                self.counters.first_progress_max_ms =
                    self.counters.first_progress_max_ms.max(latency_ms);
                if request.from_recovery {
                    self.last_recovery_confirmed_at_ms = Some(now_ms);
                }
                return Some(PlaybackRequestOutcome::ConfirmedProgress {
                    time_to_first_progress_ms: latency_ms,
                    attempts: request.attempts,
                });
            }
            if paused && request.start_paused && (position_secs > 0.0 || request.file_loaded) {
                self.active_request = None;
                let confirmation_ms = now_ms.saturating_sub(request.started_at_ms);
                self.counters.paused_restore = self.counters.paused_restore.saturating_add(1);
                if request.from_recovery {
                    self.last_recovery_confirmed_at_ms = Some(now_ms);
                }
                return Some(PlaybackRequestOutcome::PausedRestore {
                    confirmation_ms,
                    attempts: request.attempts,
                });
            }
            return None;
        }

        if let Some(recovery) = self.active_recovery {
            let active_progress = !paused && position_secs > 0.0;
            let paused_confirmed =
                paused && recovery.start_paused && (position_secs > 0.0 || recovery.file_loaded);
            if active_progress || paused_confirmed {
                self.active_recovery = None;
                self.counters.midtrack_recoveries_confirmed = self
                    .counters
                    .midtrack_recoveries_confirmed
                    .saturating_add(1);
                self.last_recovery_confirmed_at_ms = Some(now_ms);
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
                let confirmation_ms = now_ms.saturating_sub(request.started_at_ms);
                self.counters.paused_restore = self.counters.paused_restore.saturating_add(1);
                if request.from_recovery {
                    self.last_recovery_confirmed_at_ms = Some(now_ms);
                }
                return Some(PlaybackRequestOutcome::PausedRestore {
                    confirmation_ms,
                    attempts: request.attempts,
                });
            }
            return None;
        }
        if let Some(recovery) = self.active_recovery
            && recovery.start_paused
        {
            self.active_recovery = None;
            self.counters.midtrack_recoveries_confirmed = self
                .counters
                .midtrack_recoveries_confirmed
                .saturating_add(1);
            self.last_recovery_confirmed_at_ms = Some(now_ms);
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

    pub fn record_normal_eof(&mut self, now_ms: u64) -> Option<PlaybackRequestOutcome> {
        self.last_recovery_confirmed_at_ms = None;
        if self.active_recovery.take().is_some() {
            self.counters.midtrack_recoveries_confirmed = self
                .counters
                .midtrack_recoveries_confirmed
                .saturating_add(1);
        }
        self.active_request.take().map(|request| {
            let latency_ms = now_ms.saturating_sub(request.started_at_ms);
            self.counters.confirmed_progress = self.counters.confirmed_progress.saturating_add(1);
            self.counters.first_progress_total_ms = self
                .counters
                .first_progress_total_ms
                .saturating_add(latency_ms);
            self.counters.first_progress_max_ms =
                self.counters.first_progress_max_ms.max(latency_ms);
            PlaybackRequestOutcome::ConfirmedProgress {
                time_to_first_progress_ms: latency_ms,
                attempts: request.attempts,
            }
        })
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
        tracker.record_file_loaded();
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
        tracker.record_file_loaded();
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
        tracker.record_file_loaded();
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
    fn user_cancel_during_retry_never_counts_as_failure_or_skip() {
        let mut tracker = PlaybackRequestTracker::default();
        tracker.begin_request(100, false);
        tracker.record_file_loaded();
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
        tracker.record_file_loaded();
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
        tracker.record_file_loaded();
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
                    2 => tracker.record_file_loaded(),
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
                        let _ = tracker.record_normal_eof(now_ms);
                    }
                    _ => tracker.set_request_start_paused(paused),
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
