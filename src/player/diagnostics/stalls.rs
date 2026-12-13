use super::{Snapshot, State, bump, global};

// This tracker follows one actor's file across late correlation and same-file recovery rebases.
// New media boundaries clear it, independently of the other crossfade deck.
#[derive(Default)]
pub(crate) struct StallTracker {
    pub(crate) waiting: bool,
    interval: Option<u64>,
}

impl StallTracker {
    pub(crate) fn update(&mut self, playing: bool) {
        let blocked = self.waiting && playing;
        if self.interval.is_some() != blocked {
            global().update(|state, now| record(state, &mut self.interval, blocked, now));
        }
    }

    pub(crate) fn reset(&mut self) {
        self.waiting = false;
        self.update(false);
    }

    #[cfg(test)]
    pub(crate) fn is_open(&self) -> bool {
        self.interval.is_some()
    }
}

impl Drop for StallTracker {
    fn drop(&mut self) {
        self.reset();
    }
}

fn record(state: &mut State, interval: &mut Option<u64>, blocked: bool, now_ms: u64) {
    match (*interval, blocked) {
        (None, true) => {
            bump(&mut state.snapshot.playback_stall_count, 1);
            let id = state.snapshot.playback_stall_count;
            state.open_stalls.insert(id, now_ms);
            *interval = Some(id);
        }
        (Some(id), false) => {
            *interval = None;
            if let Some(start) = state.open_stalls.remove(&id) {
                add_duration(&mut state.snapshot, now_ms.saturating_sub(start));
            }
        }
        _ => return,
    }
    state.dirty = true;
}

fn add_duration(snapshot: &mut Snapshot, elapsed: u64) {
    bump(&mut snapshot.playback_stall_total_ms, elapsed);
    snapshot.playback_stall_max_ms = snapshot.playback_stall_max_ms.max(elapsed);
}

// Project open intervals without committing their duration twice. The open gauge is
// the longest current stall, while total time counts each actor's interruption.
pub(super) fn project(state: &State, now_ms: u64) -> Snapshot {
    let mut snapshot = state.snapshot.clone();
    for &start in state.open_stalls.values() {
        let elapsed = now_ms.saturating_sub(start);
        snapshot.playback_stall_open_ms = snapshot.playback_stall_open_ms.max(Some(elapsed));
        add_duration(&mut snapshot, elapsed);
    }
    snapshot
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::diagnostics::{record_paused_for_cache, take_summary};

    #[test]
    fn excludes_startup_and_paused_time_from_a_continuous_cache_wait() {
        let mut state = State::default();
        let mut interval = None;
        record_paused_for_cache(&mut state, Some(7), true, 10);
        record(&mut state, &mut interval, false, 10);
        record(&mut state, &mut interval, true, 150);
        record(&mut state, &mut interval, true, 210);
        record(&mut state, &mut interval, false, 350);
        record(&mut state, &mut interval, true, 800);
        record(&mut state, &mut interval, false, 900);
        record_paused_for_cache(&mut state, Some(7), false, 920);
        let snapshot = take_summary(&mut state, 1_000, true).unwrap();
        assert_eq!(snapshot.paused_for_cache_count, 1);
        assert_eq!(snapshot.paused_for_cache_total_ms, 910);
        assert_eq!(snapshot.playback_stall_count, 2);
        assert_eq!(snapshot.playback_stall_total_ms, 300);
        assert_eq!(snapshot.playback_stall_max_ms, 200);
        assert_eq!(snapshot.playback_stall_open_ms, None);
    }

    #[test]
    fn closing_the_other_deck_cannot_end_an_open_stall_or_double_count_reports() {
        let mut state = State::default();
        let (mut lead, mut standby) = (None, None);
        record(&mut state, &mut lead, true, 2_000);
        record(&mut state, &mut standby, false, 3_000);
        record(&mut state, &mut standby, true, 4_000);
        let live = take_summary(&mut state, 60_000, false).unwrap();
        assert_eq!(live.playback_stall_total_ms, 114_000);
        assert_eq!(live.playback_stall_open_ms, Some(58_000));
        record(&mut state, &mut standby, false, 64_000);
        let live = take_summary(&mut state, 120_000, false).unwrap();
        assert_eq!(live.playback_stall_total_ms, 178_000);
        assert_eq!(live.playback_stall_open_ms, Some(118_000));
        assert_eq!(state.snapshot.playback_stall_total_ms, 60_000);
        record(&mut state, &mut lead, false, 122_000);
        let snapshot = take_summary(&mut state, 123_000, true).unwrap();
        assert_eq!(snapshot.playback_stall_total_ms, 180_000);
        assert_eq!(snapshot.playback_stall_max_ms, 120_000);
        assert_eq!(snapshot.playback_stall_count, 2);
        assert_eq!(snapshot.playback_stall_open_ms, None);
    }
}
