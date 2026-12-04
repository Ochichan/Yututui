use std::collections::VecDeque;

use crossterm::event::{KeyCode, KeyEvent, MouseEvent, MouseEventKind};

use super::*;

fn noop_kill_media() -> KillMedia {
    Arc::new(|| {})
}

struct FakeInput {
    operations: VecDeque<io::Result<Option<Event>>>,
    heartbeats: usize,
}

impl InputBackend for FakeInput {
    fn check_owner_attached(&mut self) -> Vec<ProbeOutcome> {
        vec![ProbeOutcome::NoEvidence]
    }

    fn heartbeat(&mut self) -> ProbeOutcome {
        self.heartbeats += 1;
        ProbeOutcome::Alive(EvidenceDomain::Transport)
    }

    fn poll(&mut self, _timeout: Duration) -> io::Result<bool> {
        match self.operations.front() {
            Some(Ok(event)) => Ok(event.is_some()),
            Some(Err(_)) => match self.operations.pop_front().expect("front exists") {
                Err(error) => Err(error),
                Ok(_) => unreachable!(),
            },
            None => Err(io::Error::new(io::ErrorKind::BrokenPipe, "fixture done")),
        }
    }

    fn read(&mut self) -> io::Result<Event> {
        self.operations
            .pop_front()
            .expect("poll promised an event")?
            .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "fixture EOF"))
    }
}

#[test]
fn exclusive_reader_preserves_event_order_before_fatal_eof() {
    let first = Event::Key(KeyEvent::from(KeyCode::Char('a')));
    let second = Event::Mouse(MouseEvent {
        kind: MouseEventKind::Moved,
        column: 7,
        row: 9,
        modifiers: crossterm::event::KeyModifiers::NONE,
    });
    let backend = FakeInput {
        operations: VecDeque::from([
            Ok(Some(first.clone())),
            Ok(Some(second.clone())),
            Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "terminal closed",
            )),
        ]),
        heartbeats: 0,
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
    let stop = Arc::new(AtomicBool::new(false));
    let shutdown = ShutdownLatch::new();
    let failure = Arc::new(FailureStore::default());
    let progress = Arc::new(WatchdogProgress::default());

    run_input_loop(
        backend,
        tx,
        ready_tx,
        InputLoopControl {
            stop,
            shutdown: shutdown.clone(),
            failure: Arc::clone(&failure),
            progress,
            kill_media: noop_kill_media(),
            output_lock: TerminalOutputLock::new(shutdown.clone()),
            heartbeat_interval: HEARTBEAT_INTERVAL,
            owner_probe_interval: OWNER_PROBE_INTERVAL,
        },
    );

    assert_eq!(ready_rx.recv().unwrap(), Ok(()));
    assert_eq!(rx.try_recv().unwrap(), first);
    assert_eq!(rx.try_recv().unwrap(), second);
    assert!(rx.try_recv().is_err());
    assert!(shutdown.is_triggered());
    assert_eq!(
        failure.primary_class(),
        Some(TerminalFailureClass::DefinitiveLoss)
    );
}

#[test]
fn saturated_input_queue_fails_closed_without_dropping_the_admitted_event() {
    let first = Event::Key(KeyEvent::from(KeyCode::Char('a')));
    let second = Event::Key(KeyEvent::from(KeyCode::Char('b')));
    let backend = FakeInput {
        operations: VecDeque::from([Ok(Some(first.clone())), Ok(Some(second))]),
        heartbeats: 0,
    };
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
    let shutdown = ShutdownLatch::new();
    let failure = Arc::new(FailureStore::default());
    let progress = Arc::new(WatchdogProgress::default());

    run_input_loop(
        backend,
        tx,
        ready_tx,
        InputLoopControl {
            stop: Arc::new(AtomicBool::new(false)),
            shutdown: shutdown.clone(),
            failure: Arc::clone(&failure),
            progress,
            kill_media: noop_kill_media(),
            output_lock: TerminalOutputLock::new(shutdown.clone()),
            heartbeat_interval: HEARTBEAT_INTERVAL,
            owner_probe_interval: OWNER_PROBE_INTERVAL,
        },
    );

    assert_eq!(ready_rx.recv().unwrap(), Ok(()));
    assert_eq!(rx.try_recv().unwrap(), first);
    assert!(shutdown.is_triggered());
    assert!(
        failure
            .error_snapshot()
            .unwrap()
            .to_string()
            .contains("queue saturated")
    );
}

#[test]
fn production_liveness_constants_match_the_approved_policy() {
    assert_eq!(HEARTBEAT_INTERVAL, Duration::from_millis(500));
    assert_eq!(OWNER_PROBE_INTERVAL, Duration::from_millis(2500));
    assert_eq!(OWNER_PROBE_TIMEOUT, Duration::from_millis(500));
    assert_eq!(AMBIGUOUS_RETRY_INTERVAL, Duration::from_millis(250));
    assert_eq!(RUNTIME_LIVENESS_DEADLINE, Duration::from_secs(8));
    assert_eq!(WATCHDOG_POLL_INTERVAL, Duration::from_millis(50));
    assert_eq!(STARTUP_READY_TIMEOUT, Duration::from_millis(8250));
    assert_eq!(SHUTDOWN_JOIN_TIMEOUT, Duration::from_millis(2500));
    assert_eq!(WEDGED_JOIN_TIMEOUT, Duration::from_millis(100));
    #[cfg(unix)]
    assert!(
        HEARTBEAT_INTERVAL + OWNER_PROBE_TIMEOUT + Duration::from_secs(2) + WATCHDOG_POLL_INTERVAL
            < RUNTIME_LIVENESS_DEADLINE,
        "a documented worst-case heartbeat must finish with watchdog scheduling margin"
    );
    assert_eq!(
        output_gate::LIVENESS_ACQUIRE_TIMEOUT,
        Duration::from_secs(1)
    );
}

#[test]
fn cpr_and_owner_probe_have_independent_cadences() {
    let start = Instant::now();
    let heartbeat_interval = Duration::from_millis(500);
    let owner_probe_interval = Duration::from_millis(2500);
    let mut schedule = LivenessSchedule::new(start, heartbeat_interval, owner_probe_interval);

    assert_eq!(schedule.due(start + Duration::from_millis(499)), None);
    for elapsed_ms in [500, 1000, 1500, 2000] {
        let now = start + Duration::from_millis(elapsed_ms);
        assert_eq!(schedule.due(now), Some(LivenessAction::Heartbeat));
        schedule.completed(LivenessAction::Heartbeat, now);
    }

    let shared_deadline = start + Duration::from_millis(2500);
    assert_eq!(
        schedule.due(shared_deadline),
        Some(LivenessAction::OwnerProbe),
        "the heavier owner query runs only at its independent 2.5-second deadline"
    );
    schedule.completed(LivenessAction::OwnerProbe, shared_deadline);
    assert_eq!(
        schedule.due(shared_deadline),
        Some(LivenessAction::Heartbeat),
        "an owner query must not postpone a CPR which is already due"
    );
}

#[test]
fn runtime_ambiguity_survives_once_and_requires_distinct_confirmation() {
    let progress = WatchdogProgress::default();
    let mut suspicions = SuspicionTracker::default();
    let start = Instant::now();
    let outcome = |evidence_id| {
        ProbeOutcome::transport(
            io::Error::new(io::ErrorKind::TimedOut, "CPR timed out"),
            evidence_id,
            LivenessStage::CprWait,
        )
    };

    assert_eq!(
        evaluate_probe_outcomes([outcome(1)], &mut suspicions, &progress, false, start,).unwrap(),
        ProbeDisposition::Retry
    );
    assert!(
        evaluate_probe_outcomes(
            [outcome(1)],
            &mut suspicions,
            &progress,
            false,
            start + Duration::from_secs(1),
        )
        .is_ok()
    );
    let failure = evaluate_probe_outcomes(
        [outcome(2)],
        &mut suspicions,
        &progress,
        false,
        start + Duration::from_secs(2),
    )
    .unwrap_err();
    assert_eq!(failure.class, TerminalFailureClass::AmbiguousExhausted);
}

#[test]
fn pending_and_recent_input_have_distinct_startup_semantics() {
    let progress = WatchdogProgress::default();
    let mut startup = SuspicionTracker::default();
    assert_eq!(
        evaluate_probe_outcomes(
            [ProbeOutcome::PendingInput],
            &mut startup,
            &progress,
            true,
            Instant::now(),
        )
        .unwrap(),
        ProbeDisposition::Retry
    );
    assert_eq!(
        evaluate_probe_outcomes(
            [ProbeOutcome::RecentInput],
            &mut startup,
            &progress,
            true,
            Instant::now(),
        )
        .unwrap(),
        ProbeDisposition::Complete,
        "an event queued before the first CPR is conclusive startup liveness evidence"
    );
    let mut runtime = SuspicionTracker::default();
    assert_eq!(
        evaluate_probe_outcomes(
            [ProbeOutcome::PendingInput],
            &mut runtime,
            &progress,
            false,
            Instant::now(),
        )
        .unwrap(),
        ProbeDisposition::Complete
    );

    let timeout = |evidence_id| {
        ProbeOutcome::transport(
            io::Error::new(io::ErrorKind::TimedOut, "CPR timed out"),
            evidence_id,
            LivenessStage::CprWait,
        )
    };
    assert_eq!(
        evaluate_probe_outcomes([timeout(1)], &mut runtime, &progress, false, Instant::now(),)
            .unwrap(),
        ProbeDisposition::Retry
    );
    assert_eq!(
        evaluate_probe_outcomes(
            [ProbeOutcome::RecentInput],
            &mut runtime,
            &progress,
            false,
            Instant::now(),
        )
        .unwrap(),
        ProbeDisposition::Complete
    );
    assert_eq!(
        evaluate_probe_outcomes([timeout(2)], &mut runtime, &progress, false, Instant::now(),)
            .expect("recent input must clear the earlier transport suspicion"),
        ProbeDisposition::Retry
    );
}

#[test]
fn failure_is_stored_before_emergency_latch_and_media_kill() {
    let shutdown = ShutdownLatch::new();
    let stop = AtomicBool::new(false);
    let failure = Arc::new(FailureStore::default());
    let kill_observed_ready_cause = Arc::new(AtomicBool::new(false));
    let kill_observation = Arc::clone(&kill_observed_ready_cause);
    let kill_shutdown = shutdown.clone();
    let kill_failure = Arc::clone(&failure);
    fail_runtime(
        &failure,
        &shutdown,
        &stop,
        TerminalFailure::runtime(
            io::ErrorKind::BrokenPipe,
            TerminalFailureClass::DefinitiveLoss,
            LivenessStage::InputRead,
            Some(EvidenceDomain::Transport),
            Duration::ZERO,
            "fixture terminal detached",
        ),
        &move || {
            kill_observation.store(
                kill_shutdown.is_triggered() && kill_failure.error_snapshot().is_some(),
                Ordering::Release,
            );
        },
        None,
    );
    assert!(shutdown.is_triggered());
    assert!(kill_observed_ready_cause.load(Ordering::Acquire));
    let first = failure.error_snapshot().unwrap().to_string();
    assert!(first.contains("fixture terminal detached"));
    assert_eq!(
        failure.primary_class(),
        Some(TerminalFailureClass::DefinitiveLoss)
    );
}

#[test]
fn panic_is_recorded_before_reporting_channels_can_disconnect() {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Event>(1);
    let event_channel_guard = tx.clone();
    drop(tx);
    let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel::<()>(1);
    let ready_channel_guard = ready_tx.clone();
    drop(ready_tx);
    assert!(matches!(
        rx.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty)
    ));
    assert!(matches!(
        ready_rx.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));

    let stop = AtomicBool::new(false);
    let shutdown = ShutdownLatch::new();
    let failure = Arc::new(FailureStore::default());
    let output = TerminalOutputLock::new(shutdown.clone());
    let panic: std::thread::Result<()> = Err(Box::new("fixture panic"));
    signal_abnormal_worker_exit(
        "terminal input worker",
        panic,
        &stop,
        &shutdown,
        &failure,
        &|| {},
        &output,
    );

    assert!(shutdown.is_triggered());
    assert!(
        failure
            .error_snapshot()
            .unwrap()
            .to_string()
            .contains("terminal input worker panicked")
    );
    assert!(matches!(
        rx.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty)
    ));
    assert!(matches!(
        ready_rx.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Empty)
    ));
    drop(ready_channel_guard);
    drop(event_channel_guard);
    assert!(matches!(
        rx.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Disconnected)
    ));
    assert!(matches!(
        ready_rx.try_recv(),
        Err(std::sync::mpsc::TryRecvError::Disconnected)
    ));
}

#[test]
fn concurrent_worker_failure_enriches_an_existing_terminal_primary() {
    let stop = AtomicBool::new(false);
    let shutdown = ShutdownLatch::new();
    let failure = Arc::new(FailureStore::default());
    assert!(failure.record_primary(TerminalFailure::runtime(
        io::ErrorKind::BrokenPipe,
        TerminalFailureClass::DefinitiveLoss,
        LivenessStage::CprWait,
        Some(EvidenceDomain::Transport),
        Duration::ZERO,
        "authoritative terminal failure",
    )));
    shutdown.trigger();
    signal_abnormal_worker_exit(
        "terminal watchdog",
        Err(Box::new("concurrent panic")),
        &stop,
        &shutdown,
        &failure,
        &|| panic!("an existing shutdown must not rerun emergency teardown"),
        &TerminalOutputLock::new(shutdown.clone()),
    );

    let snapshot = failure.error_snapshot().unwrap().to_string();
    assert!(snapshot.contains("authoritative terminal failure"));
    assert!(snapshot.contains("terminal watchdog panicked"));
}

#[test]
fn concurrent_probe_failure_enriches_primary_without_repeating_emergency() {
    let stop = AtomicBool::new(false);
    let shutdown = ShutdownLatch::new();
    let failure = Arc::new(FailureStore::default());
    assert!(failure.record_primary(TerminalFailure::runtime(
        io::ErrorKind::BrokenPipe,
        TerminalFailureClass::DefinitiveLoss,
        LivenessStage::CprWait,
        Some(EvidenceDomain::Transport),
        Duration::ZERO,
        "authoritative terminal failure",
    )));
    shutdown.trigger();

    fail_runtime(
        &failure,
        &shutdown,
        &stop,
        TerminalFailure::runtime(
            io::ErrorKind::ConnectionAborted,
            TerminalFailureClass::AmbiguousExhausted,
            LivenessStage::OwnerProbe,
            Some(EvidenceDomain::OwnerEnvironment),
            Duration::ZERO,
            "concurrent owner probe failure",
        ),
        &|| panic!("an existing shutdown must not rerun emergency teardown"),
        None,
    );

    let snapshot = failure.error_snapshot().unwrap().to_string();
    assert!(snapshot.contains("authoritative terminal failure"));
    assert!(snapshot.contains("concurrent owner probe failure"));
}
