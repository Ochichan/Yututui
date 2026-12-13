use std::sync::atomic::{AtomicU64, Ordering};

use crate::api::Song;
use serde::{Deserialize, Serialize};

pub use yututui_core::Repeat;

pub(crate) mod mutation;
pub(crate) use mutation::{
    QueueMutationPlan, QueueRemovalOutcome, QueueRemovalPlayback, QueueReplacementDraft,
};

const MAX_QUEUE_LEN: usize = 999;

/// Process-global monotonic counter (not per-`Queue`) so snapshot swaps in radio mode
/// or `--resume` cannot land on a colliding revision.
static QUEUE_REV: AtomicU64 = AtomicU64::new(1);

fn next_queue_rev() -> u64 {
    QUEUE_REV.fetch_add(1, Ordering::Relaxed)
}

pub struct Queue {
    songs: Vec<Song>,
    order: Vec<usize>,
    cursor: usize,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Bumped on membership/order changes only, not cursor moves (`queue_pos` tracks cursor).
    rev: u64,
    rng: fastrand::Rng,
    #[cfg(test)]
    revision_bumps: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueSnapshot {
    pub(crate) songs: Vec<Song>,
    pub(crate) order: Vec<usize>,
    pub(crate) cursor: usize,
    pub(crate) shuffle: bool,
    pub(crate) repeat: Repeat,
}

impl Default for QueueSnapshot {
    fn default() -> Self {
        Self {
            songs: Vec::new(),
            order: Vec::new(),
            cursor: 0,
            shuffle: false,
            repeat: Repeat::Off,
        }
    }
}

impl QueueSnapshot {
    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
    }
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            songs: Vec::new(),
            order: Vec::new(),
            cursor: 0,
            shuffle: false,
            repeat: Repeat::Off,
            rev: next_queue_rev(),
            rng: fastrand::Rng::new(),
            #[cfg(test)]
            revision_bumps: 0,
        }
    }
}

impl Queue {
    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
    }

    pub fn len(&self) -> usize {
        self.songs.len()
    }

    pub(crate) fn remaining_capacity(&self) -> usize {
        MAX_QUEUE_LEN.saturating_sub(self.songs.len())
    }

    pub(crate) const fn max_len() -> usize {
        MAX_QUEUE_LEN
    }

    pub fn rev(&self) -> u64 {
        self.rev
    }

    #[cfg(test)]
    pub(crate) fn seed_rng(&mut self, seed: u64) {
        self.rng = fastrand::Rng::with_seed(seed);
    }

    fn bump_rev(&mut self) {
        self.rev = next_queue_rev();
        #[cfg(test)]
        {
            self.revision_bumps += 1;
        }
    }

    pub fn contains_video_id(&self, video_id: &str) -> bool {
        self.songs.iter().any(|s| s.video_id == video_id)
    }

    pub fn snapshot(&self) -> QueueSnapshot {
        QueueSnapshot {
            songs: self.songs.clone(),
            order: self.order.clone(),
            cursor: self.cursor,
            shuffle: self.shuffle,
            repeat: self.repeat,
        }
    }

    pub fn restore_snapshot(&mut self, snapshot: QueueSnapshot) {
        let plan = self.prepare_snapshot_restore(snapshot);
        self.commit_mutation(plan);
    }

    fn restore_snapshot_without_revision(&mut self, snapshot: QueueSnapshot) {
        self.songs = snapshot.songs;
        self.songs.truncate(MAX_QUEUE_LEN);
        self.order = snapshot.order;
        self.shuffle = snapshot.shuffle;
        self.repeat = snapshot.repeat;

        // Reject duplicate indices in a corrupt snapshot, not just out-of-range ones.
        let n = self.songs.len();
        let is_permutation = self.order.len() == n && {
            let mut seen = vec![false; n];
            self.order
                .iter()
                .all(|&i| i < n && !std::mem::replace(&mut seen[i], true))
        };
        if !is_permutation {
            self.rebuild_order(snapshot.cursor.min(n.saturating_sub(1)));
            return;
        }
        self.cursor = if self.order.is_empty() {
            0
        } else {
            snapshot.cursor.min(self.order.len() - 1)
        };
    }

    #[cfg(test)]
    pub fn video_ids(&self) -> impl Iterator<Item = &str> {
        self.songs.iter().map(|s| s.video_id.as_str())
    }

    pub fn current(&self) -> Option<&Song> {
        let idx = *self.order.get(self.cursor)?;
        self.songs.get(idx)
    }

    pub fn position(&self) -> (usize, usize) {
        (self.cursor + 1, self.songs.len())
    }

    #[cfg(test)]
    pub fn ordered(&self) -> Vec<&Song> {
        self.ordered_iter().collect()
    }

    pub fn ordered_iter(&self) -> impl Iterator<Item = &Song> {
        self.order.iter().filter_map(|&i| self.songs.get(i))
    }

    pub fn cursor_pos(&self) -> usize {
        self.cursor
    }

    pub(crate) fn plan_next_cursor(&self, from: usize, auto: bool) -> Option<usize> {
        if self.songs.is_empty() || from >= self.order.len() {
            return None;
        }
        if auto && self.repeat == Repeat::One {
            return Some(from);
        }
        if from + 1 < self.order.len() {
            Some(from + 1)
        } else if self.repeat == Repeat::All {
            Some(0)
        } else {
            None
        }
    }

    pub(crate) fn plan_prev_cursor(&self, from: usize) -> Option<usize> {
        if self.songs.is_empty() || from >= self.order.len() {
            return None;
        }
        if from > 0 {
            Some(from - 1)
        } else if self.repeat == Repeat::All {
            Some(self.order.len() - 1)
        } else {
            Some(from)
        }
    }

    pub(crate) fn song_at_cursor(&self, cursor: usize) -> Option<&Song> {
        let idx = *self.order.get(cursor)?;
        self.songs.get(idx)
    }

    /// Rejects out-of-range indices instead of clamping (unlike [`Self::goto`]).
    pub(crate) fn plan_goto_cursor(&self, target: usize) -> Option<usize> {
        (target < self.order.len()).then_some(target)
    }

    pub(crate) fn validate_planned_transition(
        &self,
        expected_rev: u64,
        expected_cursor: usize,
        expected_video_id: Option<&str>,
        target_cursor: Option<usize>,
    ) {
        assert_eq!(
            self.rev, expected_rev,
            "queue changed before track-load commit"
        );
        assert_eq!(
            self.cursor, expected_cursor,
            "queue cursor changed before track-load commit"
        );
        assert_eq!(
            self.current().map(|song| song.video_id.as_str()),
            expected_video_id,
            "current track changed before track-load commit"
        );
        if let Some(target_cursor) = target_cursor {
            assert!(
                target_cursor < self.order.len(),
                "planned track cursor is out of range"
            );
        }
    }

    pub(crate) fn planned_transition_matches(
        &self,
        expected_rev: u64,
        expected_cursor: usize,
        expected_video_id: Option<&str>,
        target_cursor: Option<usize>,
    ) -> bool {
        self.rev == expected_rev
            && self.cursor == expected_cursor
            && self.current().map(|song| song.video_id.as_str()) == expected_video_id
            && target_cursor.is_none_or(|cursor| cursor < self.order.len())
    }

    pub(crate) fn commit_planned_cursor(
        &mut self,
        expected_rev: u64,
        expected_cursor: usize,
        expected_video_id: Option<&str>,
        target_cursor: usize,
    ) {
        self.validate_planned_transition(
            expected_rev,
            expected_cursor,
            expected_video_id,
            Some(target_cursor),
        );
        self.cursor = target_cursor;
    }

    pub fn remaining(&self) -> usize {
        self.order.len().saturating_sub(self.cursor + 1)
    }

    pub fn extend(&mut self, more: Vec<Song>) -> usize {
        let added = self.extend_without_revision(more);
        if added > 0 {
            self.bump_rev();
        }
        added
    }

    fn extend_without_revision(&mut self, more: Vec<Song>) -> usize {
        let free = MAX_QUEUE_LEN.saturating_sub(self.songs.len());
        if free == 0 {
            return 0;
        }
        let mut new_indices = Vec::new();
        for song in more.into_iter().take(free) {
            new_indices.push(self.songs.len());
            self.songs.push(song);
        }
        if new_indices.is_empty() {
            return 0;
        }
        let added = new_indices.len();
        if self.shuffle {
            self.rng.shuffle(&mut new_indices);
        }
        self.order.extend(new_indices);
        added
    }

    pub fn insert_next_many(&mut self, more: Vec<Song>) -> usize {
        let free = MAX_QUEUE_LEN.saturating_sub(self.songs.len());
        if free == 0 {
            return 0;
        }
        let old_len = self.songs.len();
        let more: Vec<Song> = more.into_iter().take(free).collect();
        if more.is_empty() {
            return 0;
        }
        let added = more.len();
        self.songs.extend(more);
        let new_indices = old_len..old_len + added;
        if self.order.is_empty() {
            self.order.extend(new_indices);
            self.cursor = 0;
        } else {
            let at = self.cursor + 1;
            for (offset, idx) in new_indices.enumerate() {
                self.order.insert(at + offset, idx);
            }
        }
        self.bump_rev();
        added
    }

    pub fn play_now(&mut self, song: Song) -> bool {
        self.play_now_many(vec![song]) == 1
    }

    pub fn play_now_many(&mut self, more: Vec<Song>) -> usize {
        let added = self.play_now_many_without_revision(more);
        if added > 0 {
            self.bump_rev();
        }
        added
    }

    fn play_now_many_without_revision(&mut self, more: Vec<Song>) -> usize {
        let free = MAX_QUEUE_LEN.saturating_sub(self.songs.len());
        if free == 0 {
            return 0;
        }
        let old_len = self.songs.len();
        let more: Vec<Song> = more.into_iter().take(free).collect();
        if more.is_empty() {
            return 0;
        }
        let added = more.len();
        self.songs.extend(more);
        let new_indices = old_len..old_len + added;
        if self.order.is_empty() {
            self.order.extend(new_indices);
            self.cursor = 0;
        } else {
            let at = self.cursor + 1;
            for (offset, idx) in new_indices.enumerate() {
                self.order.insert(at + offset, idx);
            }
            self.cursor = at;
        }
        added
    }

    pub fn set(&mut self, songs: Vec<Song>, start: usize) {
        let plan = self.prepare_replacement(QueueReplacementDraft::new(songs, start, None));
        self.commit_mutation(plan);
    }

    pub fn next(&mut self, auto: bool) -> Option<&Song> {
        if self.songs.is_empty() {
            return None;
        }
        if auto && self.repeat == Repeat::One {
            return self.current();
        }
        if self.cursor + 1 < self.order.len() {
            self.cursor += 1;
        } else if self.repeat == Repeat::All {
            self.cursor = 0;
        } else {
            return None;
        }
        self.current()
    }

    pub fn upcoming(&self, n: usize) -> Vec<&Song> {
        self.order
            .iter()
            .skip(self.cursor + 1)
            .take(n)
            .filter_map(|&i| self.songs.get(i))
            .collect()
    }

    pub fn peek_next(&self) -> Option<&Song> {
        if self.songs.is_empty() {
            return None;
        }
        let next = if self.cursor + 1 < self.order.len() {
            self.cursor + 1
        } else if self.repeat == Repeat::All {
            0
        } else {
            return None;
        };
        let idx = *self.order.get(next)?;
        self.songs.get(idx)
    }

    pub fn prev(&mut self) -> Option<&Song> {
        if self.songs.is_empty() {
            return None;
        }
        if self.cursor > 0 {
            self.cursor -= 1;
        } else if self.repeat == Repeat::All {
            self.cursor = self.order.len() - 1;
        }
        self.current()
    }

    pub fn goto(&mut self, pos: usize) -> Option<&Song> {
        if self.order.is_empty() {
            return None;
        }
        self.cursor = pos.min(self.order.len() - 1);
        self.current()
    }

    pub fn remove_at(&mut self, pos: usize) -> Option<bool> {
        let was_current = self.remove_at_without_revision(pos)?;
        self.bump_rev();
        Some(was_current)
    }

    fn remove_at_without_revision(&mut self, pos: usize) -> Option<bool> {
        let song_idx = *self.order.get(pos)?;
        let was_current = pos == self.cursor;
        self.songs.remove(song_idx);
        self.order.remove(pos);
        for idx in &mut self.order {
            if *idx > song_idx {
                *idx -= 1;
            }
        }
        if pos < self.cursor {
            self.cursor -= 1;
        }
        if self.cursor >= self.order.len() {
            self.cursor = self.order.len().saturating_sub(1);
        }
        Some(was_current)
    }

    // Order is a permutation of storage indices, including after a manual move with shuffle off.
    fn removal_map(&self, positions: impl IntoIterator<Item = usize>) -> Vec<Option<usize>> {
        let mut remap = vec![Some(0); self.songs.len()];
        for position in positions {
            remap[self.order[position]] = None;
        }
        for (new_index, slot) in remap.iter_mut().flatten().enumerate() {
            *slot = new_index;
        }
        remap
    }

    pub fn move_item(&mut self, from: usize, to: usize) -> Option<()> {
        if from >= self.order.len() || to >= self.order.len() {
            return None;
        }
        if from == to {
            return Some(());
        }
        let song_idx = self.order.remove(from);
        self.order.insert(to, song_idx);
        if self.cursor == from {
            self.cursor = to;
        } else if from < self.cursor && to >= self.cursor {
            self.cursor -= 1;
        } else if from > self.cursor && to <= self.cursor {
            self.cursor += 1;
        }
        self.bump_rev();
        Some(())
    }

    pub fn clear_upcoming(&mut self) -> usize {
        let len = self.order.len();
        if len <= self.cursor + 1 {
            return 0;
        }
        let removed = len - self.cursor - 1;
        if removed == 1 {
            self.remove_at(len - 1).expect("the last row is upcoming");
            return 1;
        }
        let remap = self.removal_map(self.cursor + 1..len);
        let mut keep = remap.iter();
        self.songs
            .retain(|_| keep.next().expect("one slot per song").is_some());
        self.order.truncate(self.cursor + 1);
        for index in &mut self.order {
            *index = remap[*index].expect("the played prefix is retained");
        }
        self.bump_rev();
        removed
    }

    pub fn toggle_shuffle(&mut self) {
        self.set_shuffle(!self.shuffle);
    }

    pub fn set_shuffle(&mut self, shuffle: bool) {
        if self.set_shuffle_without_revision(shuffle) {
            self.bump_rev();
        }
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = self.repeat.cycled();
    }

    fn rebuild_order(&mut self, keep: usize) {
        let n = self.songs.len();
        self.order = (0..n).collect();
        if n == 0 {
            self.cursor = 0;
            return;
        }
        if self.shuffle {
            self.rng.shuffle(&mut self.order);
            if let Some(pos) = self.order.iter().position(|&x| x == keep) {
                self.order.swap(0, pos);
            }
            self.cursor = 0;
        } else {
            self.cursor = keep.min(n - 1);
        }
    }

    fn replace_without_revision(&mut self, mut songs: Vec<Song>, start: usize) {
        songs.truncate(MAX_QUEUE_LEN);
        let start = start.min(songs.len().saturating_sub(1));
        self.songs = songs;
        self.rebuild_order(start);
    }

    fn set_shuffle_without_revision(&mut self, shuffle: bool) -> bool {
        if self.shuffle == shuffle {
            return false;
        }
        self.shuffle = shuffle;
        if let Some(&current_idx) = self.order.get(self.cursor) {
            self.rebuild_order(current_idx);
        }
        true
    }
}
