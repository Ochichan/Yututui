//! The play queue: ordering, shuffle, repeat, and next/previous navigation.
//!
//! The model separates *what's in the queue* from *the order it plays in*:
//! `songs` holds tracks in the order they were added, while `order` is a permutation of
//! indices into `songs` describing the actual play sequence. `cursor` points at the
//! current track within `order`. Shuffle just reshuffles `order` (keeping the current
//! track current); turning it off restores natural order. This keeps every operation a
//! pure index manipulation — easy to reason about and unit-test.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::api::Song;
use serde::{Deserialize, Serialize};

pub use yututui_core::Repeat;

pub(crate) mod mutation;
pub(crate) use mutation::{
    QueueMutationPlan, QueueRemovalOutcome, QueueRemovalPlayback, QueueReplacementDraft,
};

/// Hard cap on queued tracks (priority #1: bounded memory).
const MAX_QUEUE_LEN: usize = 999;

/// Owner-global queue revision source. One counter per process —
/// deliberately NOT per-`Queue`: radio mode and `--resume` swap whole queues through
/// snapshots, and two independently-counted queues could land on the same rev across a
/// stash/swap, making a change invisible to rev-comparing observers (the v8 publisher).
/// Drawing every assignment from one monotonic source makes every swap observable.
/// The value is runtime-only: it is never serialized ([`QueueSnapshot`] has no rev).
static QUEUE_REV: AtomicU64 = AtomicU64::new(1);

fn next_queue_rev() -> u64 {
    QUEUE_REV.fetch_add(1, Ordering::Relaxed)
}

/// A bounded play queue with shuffle and repeat.
pub struct Queue {
    songs: Vec<Song>,
    /// Permutation of `0..songs.len()` giving the play order.
    order: Vec<usize>,
    /// Index into `order` of the current track (meaningless when empty).
    cursor: usize,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Membership/order revision, assigned from [`QUEUE_REV`]. Bumped by every mutation
    /// of `songs`/`order` — including [`restore_snapshot`](Self::restore_snapshot) — and
    /// deliberately NOT by cursor moves (`next`/`prev`/`goto`): the cursor rides
    /// `PlayerModel.queue_pos` on the wire, so a track advance must not look like a
    /// queue change. Private: only mutators may touch it.
    rev: u64,
    rng: fastrand::Rng,
    /// Per-instance instrumentation makes exact revision-mint assertions deterministic even
    /// though the production revision source is process-global and tests run concurrently.
    #[cfg(test)]
    revision_bumps: usize,
}

/// A point-in-time copy of the queue's playable state.
///
/// `SessionCache` persists this so a later TUI or daemon can resume the actual queue, not just
/// the most recent history item. Fields are crate-visible for that persistence boundary; restore
/// still goes through [`Queue::restore_snapshot`], which validates the order/cursor.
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

    /// The membership/order revision. Equal revs ⇒ identical contents and play order
    /// (process-wide — safe to compare across queue swaps); cursor moves don't change it.
    pub fn rev(&self) -> u64 {
        self.rev
    }

    /// Test-only: pin the shuffle RNG so two queues driven by the same command script
    /// produce identical permutations (the App↔Daemon parity harness needs shuffle to
    /// be deterministic across owners; the policy itself is what's under test).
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

    /// Capture the current queue exactly as it would play: tracks, play order, cursor,
    /// shuffle, and repeat.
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
        // Enforce the same MAX_QUEUE_LEN cap every other mutation applies, so a corrupt/tampered
        // session snapshot can't inject an unbounded queue. Over-cap truncation drops the tail; the
        // permutation check below then rebuilds a clean play order for the trimmed songs.
        self.songs.truncate(MAX_QUEUE_LEN);
        self.order = snapshot.order;
        self.shuffle = snapshot.shuffle;
        self.repeat = snapshot.repeat;

        // `order` must be a true permutation of `0..songs.len()`. Checking length + upper bound
        // alone would accept a corrupt snapshot with duplicate indices (e.g. `[0, 0, 2]`), which
        // silently repeats one track in the play order and drops another; verify each index
        // appears exactly once and rebuild a clean order otherwise.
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

    /// The track currently selected to play, if any.
    pub fn current(&self) -> Option<&Song> {
        let idx = *self.order.get(self.cursor)?;
        self.songs.get(idx)
    }

    /// 1-based `(position, total)` of the current track, for display.
    pub fn position(&self) -> (usize, usize) {
        (self.cursor + 1, self.songs.len())
    }

    /// Every queued track in play order. Tests keep this collecting helper around
    /// while the UI uses [`ordered_iter`](Self::ordered_iter) to avoid a frame allocation.
    #[cfg(test)]
    pub fn ordered(&self) -> Vec<&Song> {
        self.ordered_iter().collect()
    }

    /// Queued tracks in play order without allocating a temporary list.
    pub fn ordered_iter(&self) -> impl Iterator<Item = &Song> {
        self.order.iter().filter_map(|&i| self.songs.get(i))
    }

    /// The current track's 0-based index within the play order, for highlighting the
    /// playing row in the queue window. Aligns with [`ordered_iter`](Self::ordered_iter).
    pub fn cursor_pos(&self) -> usize {
        self.cursor
    }

    /// Plan a next-track cursor move without changing the live queue. Track loads are admitted
    /// to the bounded player lane before [`commit_planned_cursor`](Self::commit_planned_cursor)
    /// applies the move, so a rejected load cannot leave the UI pointing at a song mpv never
    /// accepted.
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

    /// Plan a previous-track cursor move without changing the live queue. At the beginning this
    /// deliberately returns the current cursor unless repeat-all is active, matching [`prev`].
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

    /// Plan a queue-window jump without mutating the live cursor. Unlike [`goto`](Self::goto),
    /// an out-of-range request is rejected instead of clamped: remote callers validate their
    /// index up front, and a stale UI selection must not silently target a different track.
    pub(crate) fn plan_goto_cursor(&self, target: usize) -> Option<usize> {
        (target < self.order.len()).then_some(target)
    }

    /// Validate that a prepared track transition still refers to the exact queue state it read.
    /// This is deliberately separate from the cursor mutation so callers can establish the
    /// guard before recording outgoing signals or changing any other reducer state.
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

    /// Non-panicking counterpart to [`Self::validate_planned_transition`] for an admission
    /// boundary. A deferred player intent may outlive the queue snapshot it was prepared from;
    /// the runtime must reject that work before sending its stale command batch to mpv.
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

    /// Commit a cursor move prepared from this exact queue state. Queue contents cannot change
    /// between prepare and commit on the single owner lane; the guards make that invariant
    /// explicit instead of silently loading a stale target if a future caller violates it.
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

    /// How many tracks remain *after* the current one in the play order. Drives the
    /// autoplay/streaming hook (extend when this runs low). Zero when empty or at the end.
    pub fn remaining(&self) -> usize {
        self.order.len().saturating_sub(self.cursor + 1)
    }

    /// Append `more` tracks to the end of the queue, respecting the [`MAX_QUEUE_LEN`] cap. Returns
    /// the number actually added — fewer than requested (or zero) when near the cap, so
    /// the caller can report the *real* count rather than what was asked for. The new
    /// tracks are made reachable from the current cursor; with shuffle on they're
    /// randomized among themselves so they don't clump in insertion order.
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
        // If the queue had been empty, the cursor already sits at 0 → the first appended
        // track becomes current, which is what an enqueue-into-empty should do.
        self.order.extend(new_indices);
        added
    }

    /// Insert `more` immediately after the current track without moving the cursor. This powers
    /// the optional "enqueue as next" mode: playback keeps going, but the first inserted song is
    /// what `next` will reach. Into an empty queue it behaves like [`extend`](Self::extend).
    /// Shuffle-agnostic: the inserted block stays directly after the current track so the
    /// "next" promise holds even while shuffle is enabled.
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
    /// Insert `song` immediately after the current track in the play order and make it the new
    /// current — "play this now" without disturbing the rest of the queue, which resumes after
    /// this track ends. Into an empty queue it simply becomes the sole track. Returns `false`
    /// (nothing inserted) when the queue is already at the [`MAX_QUEUE_LEN`] cap, so the caller
    /// can report it; `true` otherwise. Shuffle-agnostic: it always lands right after the cursor
    /// in play order, so the "now playing next" promise holds either way.
    pub fn play_now(&mut self, song: Song) -> bool {
        self.play_now_many(vec![song]) == 1
    }

    /// Insert `more` immediately after the current track and make the first inserted track
    /// current. Returns the number actually inserted, bounded by [`MAX_QUEUE_LEN`].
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

    /// Replace the queue with `songs` and make `start` the current track. Honors the
    /// current shuffle setting (the chosen track plays first, the rest follow randomly).
    pub fn set(&mut self, songs: Vec<Song>, start: usize) {
        let plan = self.prepare_replacement(QueueReplacementDraft::new(songs, start, None));
        self.commit_mutation(plan);
    }

    /// Advance to the next track, returning it. `auto` is true for end-of-track
    /// auto-advance (where repeat-one replays the current track) and false for a manual
    /// "next" (which always moves on). Returns `None` when the queue has ended.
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

    /// Up to `n` upcoming tracks (those after the current one in play order) — feeds the
    /// DJ Gem assistant's `get_queue` context snapshot.
    pub fn upcoming(&self, n: usize) -> Vec<&Song> {
        self.order
            .iter()
            .skip(self.cursor + 1)
            .take(n)
            .filter_map(|&i| self.songs.get(i))
            .collect()
    }

    /// The track a manual "next" would advance to, *without* moving the cursor — used to
    /// prefetch the upcoming stream. Wraps under repeat-all; `None` at the end otherwise.
    /// (Repeat-one's auto-replay of the current track needs no prefetch, so it's ignored
    /// here — this returns the genuinely *next* track.)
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

    /// Step back to the previous track, returning it. At the start, wraps to the end
    /// only when repeat-all is on; otherwise stays put.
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

    /// Jump the cursor to an order position (as listed by [`ordered`](Self::ordered)),
    /// returning the track now current. Out-of-range positions clamp to the last track;
    /// an empty queue is a no-op returning `None`. Used by the queue window's "play this".
    pub fn goto(&mut self, pos: usize) -> Option<&Song> {
        if self.order.is_empty() {
            return None;
        }
        self.cursor = pos.min(self.order.len() - 1);
        self.current()
    }

    /// Remove the track at order position `pos` (as listed by
    /// [`ordered_iter`](Self::ordered_iter)), keeping `songs`, `order`, and `cursor` consistent:
    /// the song is dropped, every later
    /// `songs` index referenced by `order` is shifted down to match, and the cursor is moved
    /// so the same track stays current when possible. Returns `Some(current_changed)` —
    /// `true` when the removed track was the one playing, so the caller loads the new
    /// current track (or stops if the queue is now empty) — or `None` if `pos` is out of
    /// range. Powers the queue window's delete (single row or a drag-selected range).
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
        // `songs` indices above the removed one all shifted down by one; fix the references.
        for idx in &mut self.order {
            if *idx > song_idx {
                *idx -= 1;
            }
        }
        // Keep the cursor on the same track when removing before it; clamp when removing at
        // or after it leaves the cursor past the (now shorter) end.
        if pos < self.cursor {
            self.cursor -= 1;
        }
        if self.cursor >= self.order.len() {
            self.cursor = self.order.len().saturating_sub(1);
        }
        Some(was_current)
    }

    fn remove_range_without_revision(&mut self, lo: usize, hi: usize) {
        debug_assert!(lo <= hi);
        debug_assert!(hi < self.order.len());
        for pos in (lo..=hi).rev() {
            let removed = self.remove_at_without_revision(pos);
            debug_assert!(
                removed.is_some(),
                "prepared queue range must stay in bounds"
            );
        }
    }

    /// Move the track at order position `from` to order position `to` (queue
    /// drag-reorder), keeping the same track current. Pure order change: membership,
    /// the current track, and playback position are untouched — `position_epoch` never
    /// bumps here. Returns `None` when either position is out of range; a no-op move
    /// (`from == to`) succeeds without a revision bump. Shared by both owners
    /// (App + daemon) so the parity harness compares one implementation.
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

    /// Drop every track after the current one (order positions `cursor+1..`), keeping
    /// the current track playing. Returns how many tracks were removed; zero removals
    /// do not bump the revision.
    pub fn clear_upcoming(&mut self) -> usize {
        let len = self.order.len();
        if len <= self.cursor + 1 {
            return 0;
        }
        let removed = len - self.cursor - 1;
        self.remove_range_without_revision(self.cursor + 1, len - 1);
        self.bump_rev();
        removed
    }

    /// Keeps the current track current.
    pub fn toggle_shuffle(&mut self) {
        self.set_shuffle(!self.shuffle);
    }

    /// Set shuffle explicitly, keeping the current track current.
    pub fn set_shuffle(&mut self, shuffle: bool) {
        if self.set_shuffle_without_revision(shuffle) {
            self.bump_rev();
        }
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = self.repeat.cycled();
    }

    /// Rebuild `order` so that song index `keep` becomes the current track. With shuffle
    /// on, `keep` is moved to the front and the rest are randomized (cursor = 0); off, the
    /// order is natural and the cursor sits on `keep`.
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
