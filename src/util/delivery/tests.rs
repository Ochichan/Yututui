use super::*;
use crate::util::event_policy::{EventKey, EventLane};

#[derive(Debug, PartialEq, Eq)]
enum TestEvent {
    Control(u16),
    Protected(u16),
    Work(u16),
    Remote,
    Stale(u16),
    Telemetry(u16),
    Wake,
}

impl OwnerEvent for TestEvent {
    type CoalesceKey = EventKey;

    fn policy(&self) -> EventPolicy {
        match self {
            Self::Control(_) | Self::Wake => EventPolicy::MustDeliver {
                lane: EventLane::Control,
            },
            Self::Protected(_) => EventPolicy::CoalesceLatest {
                lane: EventLane::Control,
                key: EventKey::Signal,
            },
            Self::Work(_) => EventPolicy::MustDeliver {
                lane: EventLane::WorkResult,
            },
            Self::Remote => EventPolicy::MustReplyOrBusy {
                lane: EventLane::RemoteCommand,
            },
            Self::Stale(_) => EventPolicy::DropIfStale {
                stale_key: EventKey::SearchRequest,
            },
            Self::Telemetry(_) => EventPolicy::CoalesceLatest {
                lane: EventLane::Telemetry,
                key: EventKey::PlayerTimePos,
            },
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Control(_) => "control",
            Self::Protected(_) => "protected",
            Self::Work(_) => "work",
            Self::Remote => "remote",
            Self::Stale(_) => "stale",
            Self::Telemetry(_) => "telemetry",
            Self::Wake => "wake",
        }
    }

    fn coalesce_key(&self) -> Option<Self::CoalesceKey> {
        match self {
            Self::Stale(_) => Some(EventKey::SearchRequest),
            Self::Protected(_) => Some(EventKey::Signal),
            Self::Telemetry(_) => Some(EventKey::PlayerTimePos),
            _ => None,
        }
    }

    fn wake_event() -> Self {
        Self::Wake
    }
}

fn full_owner(
    prefilled_control: u16,
    deferred_capacity: usize,
) -> (OwnerEventIngress<TestEvent>, mpsc::Receiver<TestEvent>) {
    let (tx, rx) = mpsc::channel(1);
    tx.try_send(TestEvent::Control(prefilled_control)).unwrap();
    let ingress = OwnerEventIngress::with_deferred_capacity("test", tx, 4, deferred_capacity);
    (ingress, rx)
}

#[test]
fn owned_terminal_api_rejects_non_must_deliver_without_consuming_it() {
    let (tx, _rx) = mpsc::channel(1);
    let ingress = OwnerEventIngress::new("test", tx, 4);

    let rejected = ingress
        .emit_must_deliver_owned(TestEvent::Remote)
        .expect_err("reply-or-busy work is not a retryable terminal completion");

    assert_eq!(rejected.0, DeliveryError::Busy);
    assert_eq!(*rejected.1, TestEvent::Remote);
}

#[test]
fn callback_backpressure_stops_when_owner_closes() {
    let (ingress, rx) = full_owner(1, 0);
    drop(rx);

    assert_eq!(
        ingress.emit_callback_blocking(TestEvent::Work(77)),
        Err(DeliveryError::Closed)
    );
}

#[test]
fn cancellable_callback_keeps_nonterminal_policy_nonblocking() {
    let (tx, _rx) = mpsc::channel(1);
    tx.try_send(TestEvent::Control(1)).unwrap();
    let ingress = OwnerEventIngress::new("test", tx, 4);
    let cancellation = CallbackCancellation::new();

    assert_eq!(
        ingress.emit_callback_blocking_until(TestEvent::Remote, &cancellation),
        Err(DeliveryError::Busy)
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn callback_backpressure_yields_a_runtime_worker_to_the_owner() {
    let (ingress, mut rx) = full_owner(1, 0);

    let callback = tokio::spawn(async move { ingress.emit_callback_blocking(TestEvent::Work(77)) });
    tokio::task::yield_now().await;

    assert_eq!(rx.recv().await, Some(TestEvent::Control(1)));
    assert_eq!(
        tokio::time::timeout(std::time::Duration::from_secs(2), callback)
            .await
            .expect("callback worker should be replaced while it waits")
            .expect("callback task panicked"),
        Ok(DeliveryReceipt::Enqueued)
    );
    assert_eq!(rx.recv().await, Some(TestEvent::Work(77)));
}

#[test]
fn lower_priority_event_cannot_evict_a_protected_control_value() {
    for (label, event, want) in [
        (
            "telemetry_cannot_evict_a_protected_control_value",
            TestEvent::Telemetry(9),
            DeliveryError::Saturated,
        ),
        (
            "stale_work_result_cannot_evict_a_control_value",
            TestEvent::Stale(9),
            DeliveryError::StaleOrFull,
        ),
    ] {
        let (tx, mut rx) = mpsc::channel(1);
        let ingress = OwnerEventIngress::new("test", tx, 1);
        assert!(ingress.emit(TestEvent::Protected(7)).is_ok(), "{label}");

        assert_eq!(ingress.emit(event), Err(want), "{label}");
        assert_eq!(rx.try_recv(), Ok(TestEvent::Wake), "{label}");
        assert_eq!(
            ingress.drain_coalesced(),
            vec![TestEvent::Protected(7)],
            "{label}"
        );
    }
}

#[tokio::test(flavor = "current_thread")]
async fn one_shot_coalesced_result_keeps_a_wake_when_both_queues_are_full() {
    let (ingress, mut rx) = full_owner(0, 1);
    assert_eq!(
        ingress.emit(TestEvent::Control(1)),
        Ok(DeliveryReceipt::Deferred)
    );
    assert!(matches!(
        ingress.emit(TestEvent::Telemetry(9)),
        Ok(DeliveryReceipt::Coalesced { .. })
    ));
    assert_eq!(rx.recv().await, Some(TestEvent::Control(0)));
    assert_eq!(rx.recv().await, Some(TestEvent::Control(1)));
    assert_eq!(rx.recv().await, Some(TestEvent::Wake));
    assert_eq!(ingress.drain_coalesced(), vec![TestEvent::Telemetry(9)]);
}

#[tokio::test(flavor = "current_thread")]
async fn active_drainer_does_not_admit_after_owner_closes() {
    let (ingress, rx) = full_owner(0, 2);
    assert_eq!(
        ingress.emit(TestEvent::Control(1)),
        Ok(DeliveryReceipt::Deferred)
    );
    drop(rx);
    assert_eq!(
        ingress.emit(TestEvent::Control(2)),
        Err(DeliveryError::Closed)
    );
    assert_eq!(
        ingress.emit(TestEvent::Control(3)),
        Err(DeliveryError::Closed)
    );
}

#[tokio::test(flavor = "current_thread")]
async fn blocked_drainer_observes_owner_close_and_latches_it() {
    let (ingress, rx) = full_owner(0, 2);
    assert_eq!(
        ingress.emit(TestEvent::Control(1)),
        Ok(DeliveryReceipt::Deferred)
    );
    tokio::task::yield_now().await;
    drop(rx);
    tokio::task::yield_now().await;
    assert_eq!(
        ingress.emit(TestEvent::Control(2)),
        Err(DeliveryError::Closed)
    );
}

#[test]
fn drainer_spawn_failure_releases_non_control_capacity_for_retry() {
    let (ingress, mut rx) = full_owner(0, 2);
    ingress.deferred.fail_next_drainer_spawn();
    assert_eq!(
        ingress.emit(TestEvent::Work(1)),
        Err(DeliveryError::Saturated)
    );
    assert_eq!(
        ingress.emit(TestEvent::Work(2)),
        Ok(DeliveryReceipt::Deferred)
    );
    assert_eq!(rx.blocking_recv(), Some(TestEvent::Control(0)));
    assert_eq!(rx.blocking_recv(), Some(TestEvent::Work(2)));
}

#[test]
fn coalesced_update_reports_closed_even_while_an_old_wake_is_pending() {
    let (tx, rx) = mpsc::channel(1);
    let ingress = OwnerEventIngress::new("test", tx, 4);
    assert!(ingress.emit(TestEvent::Telemetry(1)).is_ok());
    drop(rx);

    assert_eq!(
        ingress.emit(TestEvent::Telemetry(2)),
        Err(DeliveryError::Closed)
    );
    assert!(ingress.drain_coalesced().is_empty());
}
