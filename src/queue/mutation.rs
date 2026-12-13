use super::{Queue, QueueSnapshot, Repeat};
use crate::api::Song;

#[derive(Clone)]
pub(crate) struct QueueReplacementDraft {
    songs: Vec<Song>,
    start: usize,
    shuffle_override: Option<bool>,
}

impl QueueReplacementDraft {
    pub(crate) fn new(songs: Vec<Song>, start: usize, shuffle_override: Option<bool>) -> Self {
        Self {
            songs,
            start,
            shuffle_override,
        }
    }
}

/// `requested` includes cap-rejected tracks; `selected_cursor` is play-order before invalid-track filtering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QueueMutationOutcome {
    requested: usize,
    added: usize,
    selected_cursor: Option<usize>,
}

impl QueueMutationOutcome {
    pub(crate) fn requested(self) -> usize {
        self.requested
    }

    pub(crate) fn added(self) -> usize {
        self.added
    }

    pub(crate) fn selected_cursor(self) -> Option<usize> {
        self.selected_cursor
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueRemovalPlayback {
    Unchanged,
    LoadSelected,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QueueRemovalOutcome {
    removed: usize,
    popup_cursor: usize,
    playback: QueueRemovalPlayback,
}

impl QueueRemovalOutcome {
    pub(crate) fn removed(self) -> usize {
        self.removed
    }

    pub(crate) fn popup_cursor(self) -> usize {
        self.popup_cursor
    }

    pub(crate) fn playback(self) -> QueueRemovalPlayback {
        self.playback
    }
}

/// Prepared queue state and cloned RNG; commit installs the advanced RNG so shuffles stay deterministic.
#[derive(Clone)]
pub(crate) struct QueueMutationPlan {
    expected_rev: u64,
    expected_cursor: usize,
    expected_video_id: Option<String>,
    expected_repeat: Repeat,
    songs: Vec<Song>,
    order: Vec<usize>,
    cursor: usize,
    shuffle: bool,
    repeat: Repeat,
    rng: fastrand::Rng,
}

impl QueueMutationPlan {
    pub(crate) fn is_empty(&self) -> bool {
        self.songs.is_empty()
    }

    pub(crate) fn len(&self) -> usize {
        self.songs.len()
    }

    pub(crate) fn cursor_pos(&self) -> usize {
        self.cursor
    }

    #[cfg(test)]
    pub(crate) fn current(&self) -> Option<&Song> {
        self.song_at_cursor(self.cursor)
    }

    pub(crate) fn song_at_cursor(&self, cursor: usize) -> Option<&Song> {
        let idx = *self.order.get(cursor)?;
        self.songs.get(idx)
    }

    #[cfg(test)]
    pub(crate) fn ordered_iter(&self) -> impl Iterator<Item = &Song> {
        self.order.iter().filter_map(|&idx| self.songs.get(idx))
    }

    pub(crate) fn plan_next_cursor(&self, from: usize) -> Option<usize> {
        if self.songs.is_empty() || from >= self.order.len() {
            return None;
        }
        if from + 1 < self.order.len() {
            Some(from + 1)
        } else if self.repeat == Repeat::All {
            Some(0)
        } else {
            None
        }
    }

    pub(crate) fn select_cursor(&mut self, cursor: usize) {
        assert!(
            cursor < self.order.len(),
            "prepared queue cursor is out of range"
        );
        self.cursor = cursor;
    }

    pub(crate) fn select_first_playable(
        &mut self,
        mut is_playable: impl FnMut(&Song) -> bool,
    ) -> QueueRemovalPlayback {
        let mut cursor = self.cursor;
        let mut last_cursor = cursor;
        for _ in 0..self.len() {
            let Some(song) = self.song_at_cursor(cursor) else {
                break;
            };
            if is_playable(song) {
                self.select_cursor(cursor);
                return QueueRemovalPlayback::LoadSelected;
            }
            last_cursor = cursor;
            let Some(next) = self.plan_next_cursor(cursor) else {
                break;
            };
            cursor = next;
        }
        self.select_cursor(last_cursor);
        QueueRemovalPlayback::Stop
    }
}

impl Queue {
    /// Clones live fields directly (not via `Default`) so the global revision counter is untouched.
    fn mutation_scratch(&self) -> Self {
        self.scratch_with(self.songs.clone(), self.order.clone(), self.cursor)
    }

    fn scratch_with(&self, songs: Vec<Song>, order: Vec<usize>, cursor: usize) -> Self {
        Self {
            songs,
            order,
            cursor,
            shuffle: self.shuffle,
            repeat: self.repeat,
            rev: self.rev,
            rng: self.rng.clone(),
            #[cfg(test)]
            revision_bumps: self.revision_bumps,
        }
    }

    fn mutation_plan(&self, scratch: Self) -> QueueMutationPlan {
        QueueMutationPlan {
            expected_rev: self.rev,
            expected_cursor: self.cursor,
            expected_video_id: self.current().map(|song| song.video_id.clone()),
            expected_repeat: self.repeat,
            songs: scratch.songs,
            order: scratch.order,
            cursor: scratch.cursor,
            shuffle: scratch.shuffle,
            repeat: scratch.repeat,
            rng: scratch.rng,
        }
    }

    pub(crate) fn prepare_replacement(&self, draft: QueueReplacementDraft) -> QueueMutationPlan {
        let QueueReplacementDraft {
            songs,
            start,
            shuffle_override,
        } = draft;
        let mut scratch = self.mutation_scratch();
        scratch.replace_without_revision(songs, start);
        if let Some(shuffle) = shuffle_override {
            scratch.set_shuffle_without_revision(shuffle);
        }
        self.mutation_plan(scratch)
    }

    pub(crate) fn prepare_play_now_many(
        &self,
        more: Vec<Song>,
    ) -> (QueueMutationPlan, QueueMutationOutcome) {
        let requested = more.len();
        let mut scratch = self.mutation_scratch();
        let added = scratch.play_now_many_without_revision(more);
        let selected_cursor = (added > 0).then_some(scratch.cursor);
        let outcome = QueueMutationOutcome {
            requested,
            added,
            selected_cursor,
        };
        (self.mutation_plan(scratch), outcome)
    }

    pub(crate) fn prepare_idle_enqueue(
        &self,
        more: Vec<Song>,
    ) -> (QueueMutationPlan, QueueMutationOutcome) {
        let requested = more.len();
        let old_len = self.songs.len();
        let mut scratch = self.mutation_scratch();
        let added = scratch.extend_without_revision(more);
        let selected_cursor = if added == 0 {
            None
        } else {
            let cursor = old_len.min(scratch.order.len().saturating_sub(1));
            scratch.cursor = cursor;
            Some(cursor)
        };
        let outcome = QueueMutationOutcome {
            requested,
            added,
            selected_cursor,
        };
        (self.mutation_plan(scratch), outcome)
    }

    pub(crate) fn prepare_remove_range(
        &self,
        lo: usize,
        hi: usize,
    ) -> Option<(QueueMutationPlan, QueueRemovalOutcome)> {
        let len = self.order.len();
        if len == 0 || lo > hi {
            return None;
        }
        let lo = lo.min(len - 1);
        let hi = hi.min(len - 1);
        self.prepare_removals(lo..=hi)
    }

    pub(crate) fn prepare_purge(
        &self,
        reject: impl Fn(&Song) -> bool,
    ) -> Option<(QueueMutationPlan, QueueRemovalOutcome)> {
        self.prepare_removals(
            self.order
                .iter()
                .enumerate()
                .filter_map(|(pos, &index)| reject(&self.songs[index]).then_some(pos)),
        )
    }

    fn prepare_removals(
        &self,
        mut positions: impl Iterator<Item = usize>,
    ) -> Option<(QueueMutationPlan, QueueRemovalOutcome)> {
        let first = positions.next()?;
        let mut rest = positions.peekable();
        let (mut scratch, removed_current, has_successor) = if rest.peek().is_none() {
            let mut scratch = self.mutation_scratch();
            let removed_current = scratch.remove_at_without_revision(first)?;
            let has_successor = first < scratch.len();
            (scratch, removed_current, has_successor)
        } else {
            self.compact_removals(std::iter::once(first).chain(rest))
        };
        let remaining = scratch.len();
        let playback = if !removed_current {
            QueueRemovalPlayback::Unchanged
        } else if has_successor {
            QueueRemovalPlayback::LoadSelected
        } else if remaining > 0 && self.repeat == Repeat::All {
            scratch.cursor = 0;
            QueueRemovalPlayback::LoadSelected
        } else {
            QueueRemovalPlayback::Stop
        };
        Some((
            self.mutation_plan(scratch),
            QueueRemovalOutcome {
                removed: self.len() - remaining,
                popup_cursor: first.min(remaining.saturating_sub(1)),
                playback,
            },
        ))
    }

    fn compact_removals(&self, positions: impl Iterator<Item = usize>) -> (Self, bool, bool) {
        let remap = self.removal_map(positions);
        let removed_current = remap[self.order[self.cursor]].is_none();
        let order: Vec<_> = self
            .order
            .iter()
            .filter_map(|&index| remap[index])
            .collect();
        let remaining = order.len();
        let before = self.order[..self.cursor]
            .iter()
            .filter(|&&index| remap[index].is_some())
            .count();
        let mut songs = Vec::with_capacity(remaining);
        for (song, slot) in self.songs.iter().zip(remap) {
            if slot.is_some() {
                songs.push(song.clone());
            }
        }
        let cursor = before.min(remaining.saturating_sub(1));
        (
            self.scratch_with(songs, order, cursor),
            removed_current,
            before < remaining,
        )
    }

    pub(crate) fn prepare_snapshot_restore(&self, snapshot: QueueSnapshot) -> QueueMutationPlan {
        let mut scratch = self.mutation_scratch();
        scratch.restore_snapshot_without_revision(snapshot);
        self.mutation_plan(scratch)
    }

    pub(crate) fn validate_mutation(&self, plan: &QueueMutationPlan) {
        self.validate_planned_transition(
            plan.expected_rev,
            plan.expected_cursor,
            plan.expected_video_id.as_deref(),
            None,
        );
        assert_eq!(
            self.repeat, plan.expected_repeat,
            "queue repeat mode changed before prepared mutation commit"
        );
    }

    pub(crate) fn mutation_matches(&self, plan: &QueueMutationPlan) -> bool {
        self.planned_transition_matches(
            plan.expected_rev,
            plan.expected_cursor,
            plan.expected_video_id.as_deref(),
            None,
        ) && self.repeat == plan.expected_repeat
    }

    pub(crate) fn commit_mutation(&mut self, plan: QueueMutationPlan) {
        self.validate_mutation(&plan);
        let QueueMutationPlan {
            songs,
            order,
            cursor,
            shuffle,
            repeat,
            rng,
            ..
        } = plan;
        self.songs = songs;
        self.order = order;
        self.cursor = cursor;
        self.shuffle = shuffle;
        self.repeat = repeat;
        self.rng = rng;
        self.bump_rev();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn songs(n: usize) -> Vec<Song> {
        (0..n)
            .map(|i| Song::remote(i.to_string(), format!("title-{i}"), "artist", "3:00"))
            .collect()
    }

    #[test]
    fn prepare_purge_classifies_unchanged_wrap_and_stop_like_range() {
        let mut queue = Queue::default();
        queue.set(songs(4), 1);
        assert!(queue.prepare_purge(|_| false).is_none());

        let (kept, unchanged) = queue
            .prepare_purge(|song| song.video_id == "3")
            .expect("later row matches");
        assert_eq!(unchanged.playback(), QueueRemovalPlayback::Unchanged);
        assert_eq!(kept.current().map(|song| song.video_id.as_str()), Some("1"));

        queue.repeat = Repeat::Off;
        queue.goto(3);
        let (stopped, stop) = queue
            .prepare_purge(|song| song.video_id == "3")
            .expect("current tail matches");
        assert_eq!(stop.playback(), QueueRemovalPlayback::Stop);
        assert_eq!(
            stopped
                .ordered_iter()
                .map(|song| song.video_id.as_str())
                .collect::<Vec<_>>(),
            vec!["0", "1", "2"]
        );

        queue.repeat = Repeat::All;
        let (wrapped, wrap) = queue
            .prepare_purge(|song| song.video_id == "3")
            .expect("current tail matches");
        assert_eq!(wrap.playback(), QueueRemovalPlayback::LoadSelected);
        assert_eq!(
            wrapped.current().map(|song| song.video_id.as_str()),
            Some("0")
        );

        let (empty, full) = queue.prepare_purge(|_| true).expect("every row matches");
        assert_eq!(full.playback(), QueueRemovalPlayback::Stop);
        assert!(empty.is_empty());
        assert_eq!(full.popup_cursor(), 0);
    }

    fn assert_same_queue(actual: &Queue, expected: &Queue) {
        assert_eq!(actual.order, expected.order);
        assert_eq!(actual.cursor, expected.cursor);
        assert_eq!(actual.shuffle, expected.shuffle);
        assert_eq!(actual.repeat, expected.repeat);
        assert!(actual.video_ids().eq(expected.video_ids()));
    }

    #[test]
    fn bulk_removal_matches_reverse_deletion_in_storage_and_play_order() {
        for (order, shuffle) in [
            (vec![0, 1, 2, 3, 4], false),
            (vec![2, 3, 0, 4, 1], true),
            (vec![4, 3, 2, 1, 0], false),
        ] {
            for cursor in 0..5 {
                for repeat in [Repeat::Off, Repeat::One, Repeat::All] {
                    let mut original = Queue::default();
                    original.set(songs(5), cursor);
                    original.order.clone_from(&order);
                    original.repeat = repeat;
                    original.shuffle = shuffle;
                    let mut cleared = original.mutation_scratch();
                    let mut expected = original.mutation_scratch();
                    for pos in (cursor + 1..5).rev() {
                        expected.remove_at_without_revision(pos).unwrap();
                    }
                    let bumps = cleared.revision_bumps;
                    assert_eq!(cleared.clear_upcoming(), 4 - cursor);
                    assert_eq!(cleared.revision_bumps - bumps, usize::from(cursor != 4));
                    assert_same_queue(&cleared, &expected);
                    for mask in 1..32 {
                        let matches = |pos: usize| mask & (1 << pos) != 0;
                        let mut expected = original.mutation_scratch();
                        for pos in (0..5).rev().filter(|&pos| matches(pos)) {
                            expected.remove_at_without_revision(pos).unwrap();
                        }
                        let playback = if !matches(cursor) {
                            QueueRemovalPlayback::Unchanged
                        } else if (cursor + 1..5).any(|pos| !matches(pos)) {
                            QueueRemovalPlayback::LoadSelected
                        } else if !expected.is_empty() && repeat == Repeat::All {
                            expected.cursor = 0;
                            QueueRemovalPlayback::LoadSelected
                        } else {
                            QueueRemovalPlayback::Stop
                        };
                        let mut actual = original.mutation_scratch();
                        let (plan, outcome) = actual
                            .prepare_purge(|song| {
                                let id = song.video_id.parse::<usize>().unwrap();
                                matches(order.iter().position(|&i| i == id).unwrap())
                            })
                            .unwrap();
                        let first = (0..5).find(|&i| matches(i)).unwrap();
                        let last = (0..5).rfind(|&i| matches(i)).unwrap();
                        assert_eq!(outcome.playback(), playback);
                        assert_eq!(outcome.removed(), 5 - expected.len());
                        assert_eq!(
                            outcome.popup_cursor(),
                            first.min(expected.len().saturating_sub(1))
                        );
                        let bumps = actual.revision_bumps;
                        actual.commit_mutation(plan);
                        assert_eq!(actual.revision_bumps, bumps + 1);
                        assert_same_queue(&actual, &expected);
                        if last - first + 1 == outcome.removed() {
                            let mut range = original.mutation_scratch();
                            let (plan, range_outcome) =
                                range.prepare_remove_range(first, last).unwrap();
                            assert_eq!(range_outcome, outcome);
                            range.commit_mutation(plan);
                            assert_same_queue(&range, &expected);
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "manual queue bulk-edit timing comparison"]
    fn measure_bulk_queue_removal() {
        use std::hint::black_box;
        use std::time::Instant;
        for shuffled in [false, true] {
            let mut queue = Queue::default();
            queue.seed_rng(42);
            queue.set(songs(Queue::max_len()), 0);
            queue.set_shuffle(shuffled);
            for removed in [1, 100, 500, 998] {
                let lo = queue.len() - removed;
                let mut before = Vec::new();
                let mut after = Vec::new();
                for _ in 0..31 {
                    let start = Instant::now();
                    let mut old = queue.mutation_scratch();
                    for pos in (lo..queue.len()).rev() {
                        old.remove_at_without_revision(pos).unwrap();
                    }
                    let old = black_box(queue.mutation_plan(old));
                    before.push(start.elapsed());
                    let start = Instant::now();
                    let (new, _) =
                        black_box(queue.prepare_remove_range(lo, queue.len() - 1)).unwrap();
                    after.push(start.elapsed());
                    assert_eq!(old.order, new.order);
                    assert_eq!(old.cursor, new.cursor);
                    assert!(
                        old.ordered_iter()
                            .map(|s| &s.video_id)
                            .eq(new.ordered_iter().map(|s| &s.video_id))
                    );
                }
                before.sort_unstable();
                after.sort_unstable();
                eprintln!(
                    "shuffle={shuffled} removed={removed} median old={:?} new={:?}",
                    before[15], after[15]
                );
            }
        }
    }
}
