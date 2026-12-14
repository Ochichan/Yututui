use std::time::Instant;

use yututui_core::playback_outcome::{
    PlaybackQualityCounters, PlaybackRequestOutcome, PlaybackRequestTracker,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RequestQualityMonitor {
    origin: Option<Instant>,
    tracker: PlaybackRequestTracker,
}

impl RequestQualityMonitor {
    #[cfg(test)]
    pub(crate) const fn counters(&self) -> PlaybackQualityCounters {
        self.tracker.counters()
    }

    #[cfg(test)]
    pub(crate) const fn check_invariants(&self) -> bool {
        self.tracker.check_invariants()
    }

    fn now_ms(&mut self, now: Instant) -> u64 {
        let origin = *self.origin.get_or_insert(now);
        u64::try_from(now.saturating_duration_since(origin).as_millis()).unwrap_or(u64::MAX)
    }

    fn record_with<R>(&mut self, update: impl FnOnce(&mut PlaybackRequestTracker) -> R) -> R {
        let before = self.tracker.counters();
        let result = update(&mut self.tracker);
        let after = self.tracker.counters();
        if before != after {
            record_delta(before, after);
        }
        result
    }

    pub(crate) fn begin_request(&mut self, start_paused: bool) -> Option<PlaybackRequestOutcome> {
        self.begin_request_at(Instant::now(), start_paused)
    }

    pub(crate) fn begin_request_at(
        &mut self,
        now: Instant,
        start_paused: bool,
    ) -> Option<PlaybackRequestOutcome> {
        let now_ms = self.now_ms(now);
        self.record_with(|tracker| tracker.begin_request(now_ms, start_paused))
    }

    pub(crate) fn record_internal_retry(&mut self, midtrack_recovery: bool, start_paused: bool) {
        self.record_internal_retry_at(Instant::now(), midtrack_recovery, start_paused);
    }

    pub(crate) fn record_internal_retry_at(
        &mut self,
        now: Instant,
        midtrack_recovery: bool,
        start_paused: bool,
    ) {
        let now_ms = self.now_ms(now);
        self.record_with(|tracker| {
            tracker.record_internal_retry(now_ms, midtrack_recovery, start_paused);
        });
    }

    pub(crate) fn set_start_paused(&mut self, paused: bool) -> Option<PlaybackRequestOutcome> {
        self.set_start_paused_at(Instant::now(), paused)
    }

    pub(crate) fn set_start_paused_at(
        &mut self,
        now: Instant,
        paused: bool,
    ) -> Option<PlaybackRequestOutcome> {
        let now_ms = self.now_ms(now);
        self.record_with(|tracker| tracker.set_request_start_paused(now_ms, paused))
    }

    pub(crate) fn record_file_loaded(&mut self, paused: bool) -> Option<PlaybackRequestOutcome> {
        self.record_file_loaded_at(Instant::now(), paused)
    }

    pub(crate) fn record_file_loaded_at(
        &mut self,
        now: Instant,
        paused: bool,
    ) -> Option<PlaybackRequestOutcome> {
        let now_ms = self.now_ms(now);
        self.record_with(|tracker| tracker.record_file_loaded(now_ms, paused))
    }

    pub(crate) fn record_progress(
        &mut self,
        position_secs: f64,
        paused: bool,
    ) -> Option<PlaybackRequestOutcome> {
        self.record_progress_at(Instant::now(), position_secs, paused)
    }

    pub(crate) fn record_progress_at(
        &mut self,
        now: Instant,
        position_secs: f64,
        paused: bool,
    ) -> Option<PlaybackRequestOutcome> {
        let now_ms = self.now_ms(now);
        self.record_with(|tracker| tracker.record_progress(now_ms, position_secs, paused))
    }

    pub(crate) fn record_paused_restore_confirmed(
        &mut self,
        position_secs: f64,
        paused: bool,
    ) -> Option<PlaybackRequestOutcome> {
        self.record_paused_restore_confirmed_at(Instant::now(), position_secs, paused)
    }

    pub(crate) fn record_paused_restore_confirmed_at(
        &mut self,
        now: Instant,
        position_secs: f64,
        paused: bool,
    ) -> Option<PlaybackRequestOutcome> {
        let now_ms = self.now_ms(now);
        self.record_with(|tracker| {
            tracker.record_paused_restore_confirmed(now_ms, position_secs, paused)
        })
    }

    pub(crate) fn record_unexpected_skip(&mut self) -> Option<PlaybackRequestOutcome> {
        self.record_unexpected_skip_at(Instant::now())
    }

    pub(crate) fn record_unexpected_skip_at(
        &mut self,
        now: Instant,
    ) -> Option<PlaybackRequestOutcome> {
        let now_ms = self.now_ms(now);
        self.record_with(|tracker| tracker.record_unexpected_skip(now_ms))
    }

    pub(crate) fn record_explicit_failure(&mut self) -> Option<PlaybackRequestOutcome> {
        self.record_explicit_failure_at(Instant::now())
    }

    pub(crate) fn record_explicit_failure_at(
        &mut self,
        now: Instant,
    ) -> Option<PlaybackRequestOutcome> {
        let now_ms = self.now_ms(now);
        self.record_with(|tracker| tracker.record_explicit_failure(now_ms))
    }

    pub(crate) fn record_user_cancel(&mut self) -> Option<PlaybackRequestOutcome> {
        self.record_with(PlaybackRequestTracker::record_user_cancel)
    }

    pub(crate) fn record_normal_eof(
        &mut self,
        advancing_to_next: bool,
    ) -> Option<PlaybackRequestOutcome> {
        self.record_normal_eof_at(Instant::now(), advancing_to_next)
    }

    pub(crate) fn record_normal_eof_at(
        &mut self,
        now: Instant,
        advancing_to_next: bool,
    ) -> Option<PlaybackRequestOutcome> {
        let now_ms = self.now_ms(now);
        self.record_with(|tracker| tracker.record_normal_eof(now_ms, advancing_to_next))
    }
}

pub(crate) fn record_delta(before: PlaybackQualityCounters, after: PlaybackQualityCounters) {
    super::global().update(|state, _| {
        state.snapshot.request_quality.merge_delta(before, after);
        state.dirty = true;
    });
}

pub(super) fn log_summary(counters: &PlaybackQualityCounters) {
    if counters.user_requests == 0
        && counters.total_attempts == 0
        && counters.midtrack_recoveries == 0
    {
        return;
    }
    tracing::info!(
        playback_user_requests = counters.user_requests,
        playback_total_attempts = counters.total_attempts,
        playback_confirmed_progress = counters.confirmed_progress,
        playback_paused_restore = counters.paused_restore,
        playback_explicit_failure = counters.explicit_failure,
        playback_unexpected_skip = counters.unexpected_skip,
        playback_user_cancelled = counters.user_cancelled,
        playback_false_success = counters.false_success,
        playback_midtrack_recoveries = counters.midtrack_recoveries,
        playback_midtrack_recoveries_confirmed = counters.midtrack_recoveries_confirmed,
        playback_midtrack_recoveries_failed = counters.midtrack_recoveries_failed,
        playback_midtrack_recoveries_cancelled = counters.midtrack_recoveries_cancelled,
        playback_recovery_relapse = counters.recovery_relapse,
        playback_first_progress_total_ms = counters.first_progress_total_ms,
        playback_first_progress_max_ms = counters.first_progress_max_ms,
        "playback request quality summary"
    );
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn monitor_records_progress_latency_and_enforces_pb01() {
        let mut monitor = RequestQualityMonitor::default();
        let t0 = Instant::now();
        monitor.begin_request_at(t0, false);
        monitor.record_file_loaded_at(t0 + Duration::from_millis(60), false);
        monitor.record_internal_retry_at(t0 + Duration::from_millis(120), false, false);
        monitor.record_file_loaded_at(t0 + Duration::from_millis(200), false);
        let outcome = monitor.record_progress_at(t0 + Duration::from_millis(450), 1.2, false);
        assert_eq!(
            outcome,
            Some(PlaybackRequestOutcome::ConfirmedProgress {
                time_to_first_progress_ms: 450,
                attempts: 2,
            })
        );
        let c = monitor.counters();
        assert_eq!(c.user_requests, 1);
        assert_eq!(c.total_attempts, 2);
        assert_eq!(c.confirmed_progress, 1);
        assert_eq!(c.first_progress_total_ms, 450);
        assert_eq!(c.first_progress_max_ms, 450);
        assert!(monitor.check_invariants());
    }

    #[test]
    fn diagnostics_snapshot_merges_request_quality_deltas() {
        let diagnostics = super::super::ProductionDiagnostics::default();
        let mut tracker = PlaybackRequestTracker::default();
        let before = tracker.counters();
        tracker.begin_request(10, false);
        tracker.record_file_loaded(20, false);
        tracker.record_unexpected_skip(50);
        let after = tracker.counters();
        diagnostics.update_at(100, |state, _| {
            state.snapshot.request_quality.merge_delta(before, after);
            state.dirty = true;
        });
        let snapshot = diagnostics
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .snapshot
            .clone();
        assert_eq!(snapshot.request_quality.user_requests, 1);
        assert_eq!(snapshot.request_quality.unexpected_skip, 1);
        assert_eq!(snapshot.request_quality.false_success, 1);
    }
}
