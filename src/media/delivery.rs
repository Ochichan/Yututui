#![cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code))]

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Instant;

use super::{MediaChanges, MediaPlaybackStatus, MediaSnapshot};

pub(super) const MAX_PENDING_UPDATES: usize = 256;

#[derive(Debug, Clone, Copy)]
pub(super) struct PositionClock {
    pub(super) position_epoch: u64,
    position: f64,
    captured_at: Instant,
    rate: f64,
    volume: f64,
    status: MediaPlaybackStatus,
}

impl PositionClock {
    fn from_snapshot(snapshot: &MediaSnapshot) -> Self {
        Self {
            position_epoch: snapshot.position_epoch,
            position: snapshot.position,
            captured_at: snapshot.captured_at,
            rate: snapshot.rate,
            volume: snapshot.volume,
            status: snapshot.status,
        }
    }

    pub(super) fn apply_to(self, snapshot: &mut MediaSnapshot) {
        snapshot.position = self.position;
        snapshot.captured_at = self.captured_at;
        snapshot.rate = self.rate;
        snapshot.volume = self.volume;
        snapshot.status = self.status;
        snapshot.copy_delivery_clock_from_core(self.position_epoch);
    }
}

#[derive(Debug)]
pub(super) struct OrderedMediaEvent {
    pub(super) snapshot: MediaSnapshot,
    pub(super) changes: MediaChanges,
}

#[derive(Debug)]
#[allow(clippy::large_enum_variant)]
pub(super) enum DeliveryItem {
    Ordered(OrderedMediaEvent),
    Progress(PositionClock),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SubmitOutcome {
    Wake,
    Coalesced,
    Dropped,
    Closed,
}

pub(super) struct LatestMediaSender {
    inner: Arc<Inner>,
}

pub(super) struct LatestMediaReceiver {
    inner: Arc<Inner>,
}

struct Inner {
    pending: Mutex<Pending>,
    ready: Condvar,
    capacity: usize,
}

struct Pending {
    events: VecDeque<OrderedMediaEvent>,
    progress: Option<PositionClock>,
    /// Stays true until the receiver observes the queue empty under this mutex.
    wake_pending: bool,
    sender_open: bool,
    receiver_open: bool,
}

pub(super) fn latest_media_channel_bounded() -> (LatestMediaSender, LatestMediaReceiver) {
    latest_media_channel_with_capacity(MAX_PENDING_UPDATES)
}

fn latest_media_channel_with_capacity(capacity: usize) -> (LatestMediaSender, LatestMediaReceiver) {
    assert!(capacity > 0);
    let inner = Arc::new(Inner {
        pending: Mutex::new(Pending {
            events: VecDeque::new(),
            progress: None,
            wake_pending: false,
            sender_open: true,
            receiver_open: true,
        }),
        ready: Condvar::new(),
        capacity,
    });
    (
        LatestMediaSender {
            inner: Arc::clone(&inner),
        },
        LatestMediaReceiver { inner },
    )
}

impl LatestMediaSender {
    pub(super) fn submit(&self, snapshot: &MediaSnapshot, changes: MediaChanges) -> SubmitOutcome {
        let mut pending = self.inner.lock();
        if !pending.sender_open || !pending.receiver_open {
            return SubmitOutcome::Closed;
        }

        let needs_wake = !pending.wake_pending;
        if changes == MediaChanges::default() {
            if pending.progress.is_none() && pending.len() >= self.inner.capacity {
                // Progress is dropped at capacity, but still re-arm delivery after a failed platform wake.
                if needs_wake {
                    pending.wake_pending = true;
                    drop(pending);
                    self.inner.ready.notify_one();
                    return SubmitOutcome::Wake;
                }
                return SubmitOutcome::Dropped;
            }
            pending.progress = Some(PositionClock::from_snapshot(snapshot));
        } else {
            // Complete ordered snapshots supersede scalar progress and reuse its capacity slot.
            pending.progress = None;
            if pending.events.len() >= self.inner.capacity {
                let tail = pending
                    .events
                    .back_mut()
                    .expect("positive capacity and a full queue imply a tail");
                tail.snapshot = snapshot.clone();
                merge_changes(&mut tail.changes, changes);
            } else {
                pending.events.push_back(OrderedMediaEvent {
                    snapshot: snapshot.clone(),
                    changes,
                });
            }
        }

        pending.wake_pending = true;
        drop(pending);
        if needs_wake {
            self.inner.ready.notify_one();
            SubmitOutcome::Wake
        } else {
            SubmitOutcome::Coalesced
        }
    }

    #[cfg(any(windows, test))]
    pub(super) fn wake_failed(&self) {
        let mut pending = self.inner.lock();
        if pending.has_work() {
            pending.wake_pending = false;
        }
    }

    pub(super) fn close(&self) {
        let mut pending = self.inner.lock();
        if !pending.sender_open {
            return;
        }
        pending.sender_open = false;
        drop(pending);
        self.inner.ready.notify_all();
    }
}

impl Drop for LatestMediaSender {
    fn drop(&mut self) {
        self.close();
    }
}

impl LatestMediaReceiver {
    pub(super) fn try_take(&self) -> Option<DeliveryItem> {
        take_next(&mut self.inner.lock())
    }

    #[cfg(target_os = "linux")]
    pub(super) fn is_closed(&self) -> bool {
        let pending = self.inner.lock();
        !pending.sender_open && !pending.has_work()
    }

    #[cfg(test)]
    fn pending_shape(&self) -> PendingShape {
        let pending = self.inner.lock();
        PendingShape {
            events: pending.events.len(),
            progress: pending.progress.is_some(),
            wake_pending: pending.wake_pending,
        }
    }
}

impl Drop for LatestMediaReceiver {
    fn drop(&mut self) {
        self.inner.lock().receiver_open = false;
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.pending
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Pending {
    fn has_work(&self) -> bool {
        !self.events.is_empty() || self.progress.is_some()
    }

    fn len(&self) -> usize {
        self.events.len() + usize::from(self.progress.is_some())
    }
}

fn take_next(pending: &mut Pending) -> Option<DeliveryItem> {
    if let Some(event) = pending.events.pop_front() {
        return Some(DeliveryItem::Ordered(event));
    }
    if let Some(progress) = pending.progress.take() {
        return Some(DeliveryItem::Progress(progress));
    }
    pending.wake_pending = false;
    None
}

fn merge_changes(into: &mut MediaChanges, update: MediaChanges) {
    into.track |= update.track;
    into.artwork |= update.artwork;
    into.status |= update.status;
    into.position |= update.position;
    into.options |= update.options;
    into.caps |= update.caps;
    into.feedback |= update.feedback;
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingShape {
    events: usize,
    progress: bool,
    wake_pending: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::{MediaCaps, MediaTrack};
    use crate::queue::Repeat;
    use std::time::Duration;

    fn snapshot(title: &str, epoch: u64) -> MediaSnapshot {
        MediaSnapshot {
            track: Some(MediaTrack {
                key: format!("track-{title}"),
                open_subsonic_item: None,
                title: title.to_owned(),
                artist: format!("artist-{title}"),
                album: Some(format!("album-{title}")),
                duration: Some(180.0 + epoch as f64),
                is_live: false,
                url: None,
                art_remote_url: None,
                art_file: None,
                art_query: None,
                liked: false,
                disliked: false,
            }),
            status: MediaPlaybackStatus::Playing,
            position: epoch as f64,
            captured_at: Instant::now(),
            rate: 1.0,
            shuffle: false,
            repeat: Repeat::Off,
            volume: 0.5,
            caps: MediaCaps::default(),
            position_epoch: epoch,
        }
    }

    fn track_seek() -> MediaChanges {
        MediaChanges {
            track: true,
            position: true,
            ..MediaChanges::default()
        }
    }

    fn ordered(item: DeliveryItem) -> OrderedMediaEvent {
        match item {
            DeliveryItem::Ordered(event) => event,
            DeliveryItem::Progress(_) => panic!("expected ordered event"),
        }
    }

    #[test]
    fn progress_at_full_capacity_drops_without_waiting() {
        let (sender, _receiver) = latest_media_channel_with_capacity(1);
        sender.submit(&snapshot("A", 1), track_seek());
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let producer = std::thread::spawn(move || {
            done_tx
                .send(sender.submit(&snapshot("progress", 2), MediaChanges::default()))
                .unwrap();
        });
        assert_eq!(
            done_rx.recv_timeout(Duration::from_secs(1)).unwrap(),
            SubmitOutcome::Dropped
        );
        producer.join().unwrap();
    }

    #[test]
    fn shared_default_capacity_never_exceeds_256_total_items() {
        let (sender, receiver) = latest_media_channel_bounded();
        for epoch in 0..(MAX_PENDING_UPDATES - 1) as u64 {
            sender.submit(&snapshot("accepted", epoch), track_seek());
        }
        sender.submit(&snapshot("progress", 999), MediaChanges::default());
        assert_eq!(receiver.pending_shape().events, MAX_PENDING_UPDATES - 1);
        assert!(receiver.pending_shape().progress);

        sender.submit(&snapshot("ordered", 1_000), track_seek());
        assert_eq!(receiver.pending_shape().events, MAX_PENDING_UPDATES);
        assert!(!receiver.pending_shape().progress);
        sender.submit(&snapshot("tail", 1_001), track_seek());
        assert_eq!(receiver.pending_shape().events, MAX_PENDING_UPDATES);
    }

    #[test]
    fn full_queue_failed_wake_is_rearmed_even_when_progress_drops() {
        let (sender, receiver) = latest_media_channel_with_capacity(1);
        sender.submit(&snapshot("pending", 1), track_seek());
        sender.wake_failed();
        assert_eq!(
            sender.submit(&snapshot("dropped-progress", 2), MediaChanges::default()),
            SubmitOutcome::Wake
        );
        let event = ordered(receiver.try_take().unwrap());
        assert_eq!(event.snapshot.track.unwrap().title, "pending");
        assert!(receiver.try_take().is_none());
    }
}
