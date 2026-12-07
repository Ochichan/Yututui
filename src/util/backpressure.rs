//! Explicit queue policies for actor inboxes.

use tokio::sync::mpsc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueuePolicy {
    /// A bounded FIFO queue. Producers must decide what to do when it is full.
    Bounded { name: &'static str, capacity: usize },
    /// Logically coalesced by a domain key before work starts.
    CoalescedByKey { name: &'static str, capacity: usize },
}

impl QueuePolicy {
    pub const fn capacity(self) -> Option<usize> {
        match self {
            QueuePolicy::Bounded { capacity, .. }
            | QueuePolicy::CoalescedByKey { capacity, .. } => Some(capacity),
        }
    }
}

pub const DOWNLOAD_QUEUE: QueuePolicy = QueuePolicy::Bounded {
    name: "download",
    capacity: 128,
};

pub const RESOLVER_QUEUE: QueuePolicy = QueuePolicy::CoalescedByKey {
    name: "resolver",
    capacity: 64,
};

pub const OWNER_EVENT_QUEUE: QueuePolicy = QueuePolicy::Bounded {
    name: "owner-events",
    capacity: 4096,
};

pub const DAEMON_EVENT_QUEUE: QueuePolicy = QueuePolicy::Bounded {
    name: "daemon-events",
    capacity: 4096,
};

pub const PLAYER_CMD_QUEUE: QueuePolicy = QueuePolicy::Bounded {
    name: "player-cmd",
    capacity: 256,
};

pub const VIDEO_CMD_QUEUE: QueuePolicy = QueuePolicy::Bounded {
    name: "video-cmd",
    capacity: 32,
};

pub const ART_RESIZE_QUEUE: QueuePolicy = QueuePolicy::CoalescedByKey {
    name: "art-resize",
    capacity: 8,
};

pub const MEDIA_ARTWORK_QUEUE: QueuePolicy = QueuePolicy::CoalescedByKey {
    name: "media-artwork",
    capacity: 128,
};

pub const PERSIST_CONTROL_QUEUE: QueuePolicy = QueuePolicy::Bounded {
    name: "persist-control",
    capacity: 32,
};

pub const AI_QUEUE: QueuePolicy = QueuePolicy::Bounded {
    name: "ai",
    capacity: 64,
};

pub const LYRICS_QUEUE: QueuePolicy = QueuePolicy::CoalescedByKey {
    name: "lyrics",
    capacity: 1,
};

pub const SPONSORBLOCK_QUEUE: QueuePolicy = QueuePolicy::CoalescedByKey {
    name: "sponsorblock",
    capacity: 1,
};

pub const TRANSFER_QUEUE: QueuePolicy = QueuePolicy::Bounded {
    name: "transfer",
    capacity: 64,
};

pub const TRANSFER_CONTROL_QUEUE: QueuePolicy = QueuePolicy::Bounded {
    name: "transfer-control",
    capacity: 1,
};

pub const SCROBBLE_QUEUE: QueuePolicy = QueuePolicy::Bounded {
    name: "scrobble",
    capacity: 512,
};

pub const SCROBBLE_CONTROL_QUEUE: QueuePolicy = QueuePolicy::Bounded {
    name: "scrobble-control",
    capacity: 1,
};

pub const DESKTOP_GATEWAY_QUEUE: QueuePolicy = QueuePolicy::Bounded {
    name: "desktop-gateway",
    capacity: 512,
};

pub fn bounded_channel<T>(policy: QueuePolicy) -> (mpsc::Sender<T>, mpsc::Receiver<T>) {
    let capacity = policy
        .capacity()
        .expect("bounded_channel requires a bounded policy");
    mpsc::channel(capacity)
}
