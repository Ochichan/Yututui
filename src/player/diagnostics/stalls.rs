use super::{Snapshot, State, bump};

pub(super) fn observe(state: &mut State, playing: Option<u64>, now_ms: u64) {
    let waiting = state
        .paused_for_cache
        .and_then(|(generation, _)| generation);
    match (
        state.stall_started_ms,
        waiting.is_some() && waiting == playing,
    ) {
        (None, true) => {
            state.stall_started_ms = Some(now_ms);
            bump(&mut state.snapshot.playback_stall_count, 1);
        }
        (Some(start), false) => {
            state.stall_started_ms = None;
            add_duration(&mut state.snapshot, now_ms.saturating_sub(start));
        }
        _ => return,
    }
    state.dirty = true;
}

fn add_duration(snapshot: &mut Snapshot, elapsed: u64) {
    bump(&mut snapshot.playback_stall_total_ms, elapsed);
    snapshot.playback_stall_max_ms = snapshot.playback_stall_max_ms.max(elapsed);
}

// Summaries include the unfinished interval without moving its start or committing it twice.
pub(super) fn project(state: &State, now_ms: u64) -> Snapshot {
    let mut snapshot = state.snapshot.clone();
    if let Some(start) = state.stall_started_ms {
        let elapsed = now_ms.saturating_sub(start);
        snapshot.playback_stall_open_ms = Some(elapsed);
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
        record_paused_for_cache(&mut state, Some(7), true, 10);
        observe(&mut state, None, 10);
        observe(&mut state, Some(7), 150);
        observe(&mut state, Some(7), 210);
        observe(&mut state, None, 350);
        observe(&mut state, Some(7), 800);
        record_paused_for_cache(&mut state, Some(7), false, 900);
        let snapshot = take_summary(&mut state, 1_000, true).unwrap();
        assert_eq!(snapshot.paused_for_cache_count, 1);
        assert_eq!(snapshot.paused_for_cache_total_ms, 890);
        assert_eq!(snapshot.playback_stall_count, 2);
        assert_eq!(snapshot.playback_stall_total_ms, 300);
        assert_eq!(snapshot.playback_stall_max_ms, 200);
        assert_eq!(snapshot.playback_stall_open_ms, None);
    }

    #[test]
    fn live_summaries_do_not_double_count_or_cross_generation_boundaries() {
        let mut state = State::default();
        record_paused_for_cache(&mut state, None, true, 0);
        observe(&mut state, None, 0);
        record_paused_for_cache(&mut state, Some(2), true, 1_000);
        observe(&mut state, Some(3), 1_000);
        assert_eq!(state.snapshot.playback_stall_count, 0);
        observe(&mut state, Some(2), 2_000);
        for now in [60_000, 120_000] {
            let snapshot = take_summary(&mut state, now, false).unwrap();
            assert_eq!(snapshot.playback_stall_total_ms, now - 2_000);
            assert_eq!(snapshot.playback_stall_open_ms, Some(now - 2_000));
            assert_eq!(state.snapshot.playback_stall_total_ms, 0);
        }
        record_paused_for_cache(&mut state, Some(3), true, 122_000);
        observe(&mut state, Some(3), 122_000);
        record_paused_for_cache(&mut state, None, false, 123_000);
        let snapshot = take_summary(&mut state, 123_000, true).unwrap();
        assert_eq!(snapshot.playback_stall_total_ms, 121_000);
        assert_eq!(snapshot.playback_stall_max_ms, 120_000);
        assert_eq!(snapshot.playback_stall_count, 2);
        assert_eq!(snapshot.playback_stall_open_ms, None);
    }
}
