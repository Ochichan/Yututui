use super::*;

use std::sync::{Arc, Barrier};

fn hub(tuning: SessionTuning) -> RemoteSessionHub {
    RemoteSessionHub::new(
        InstanceMode::StandaloneTui,
        vec!["events-v8".to_string()],
        tuning,
    )
}

fn raw(len: usize) -> SessionLine {
    SessionLine::Raw(vec![b'a'; len])
}

#[test]
fn command_reply_timeouts_keep_quick_playback_and_export_classes_distinct() {
    let tuning = SessionTuning {
        reply_timeout: Duration::from_millis(10),
        playback_reply_timeout: Duration::from_millis(20),
        personal_export_reply_timeout: Duration::from_millis(30),
        manual_sync_reply_timeout: Duration::from_millis(40),
        ..SessionTuning::default()
    };
    assert_eq!(
        tuning.command_reply_timeout(&crate::remote::proto::RemoteCommand::ToggleShuffle),
        Duration::from_millis(10)
    );
    assert_eq!(
        tuning.command_reply_timeout(&crate::remote::proto::RemoteCommand::TogglePause),
        Duration::from_millis(20)
    );
    assert_eq!(
        tuning.command_reply_timeout(&crate::remote::proto::RemoteCommand::ExportPersonalData {
            directory: std::env::temp_dir().to_string_lossy().into_owned(),
            schema: None,
        }),
        Duration::from_millis(30)
    );
    assert_eq!(
        tuning.command_reply_timeout(&crate::remote::proto::RemoteCommand::SyncNow),
        Duration::from_millis(40)
    );
}

#[test]
fn quiesce_and_wire_token_creation_share_one_monotonic_admission_frontier() {
    let hub = hub(SessionTuning::default());
    let accepted = hub
        .admit_tracked(std::convert::identity)
        .expect("running hub admits a tracked request");
    assert_eq!(hub.active_wire_settlements(), 1);

    assert!(hub.quiesce_owner_admission());
    assert!(!hub.quiesce_owner_admission());
    assert!(matches!(hub.register(), Err(RegisterError::ShuttingDown)));
    assert!(
        hub.admit_tracked(std::convert::identity).is_none(),
        "no token may be created beyond the quiesce linearization point"
    );
    assert_eq!(hub.active_wire_settlements(), 1);

    drop(accepted);
    assert_eq!(hub.active_wire_settlements(), 0);
}

#[test]
fn outbound_queue_trips_on_exact_items_and_bytes_without_underflow() {
    let tuning = SessionTuning {
        max_queued_items: 2,
        max_queued_bytes: 64,
        ..SessionTuning::default()
    };
    let hub = hub(tuning);
    let (_, handle, _rx) = hub.register().unwrap();

    assert!(handle.try_send_line(raw(8)));
    assert!(handle.try_send_line(raw(8)));
    assert_eq!(handle.budget.snapshot(), (true, 2, 16));
    assert!(
        !handle.try_send_line(raw(8)),
        "item cap trips without an extra in-flight slot"
    );

    let (_, fat, mut fat_rx) = hub.register().unwrap();
    assert!(!fat.try_send_line(raw(65)));
    assert!(fat_rx.try_recv().is_err());
    assert_eq!(fat.budget.snapshot(), (true, 0, 0));

    let (_, disconnected, disconnected_rx) = hub.register().unwrap();
    drop(disconnected_rx);
    assert!(!disconnected.try_send_line(raw(8)));
    assert_eq!(disconnected.budget.snapshot(), (true, 0, 0));
    disconnected.request_close(CloseReason::ClientGone);
    assert!(!disconnected.try_send_line(raw(8)));
    assert_eq!(disconnected.budget.snapshot(), (false, 0, 0));
}

#[test]
fn concurrent_send_close_and_writer_finish_never_underflow_or_admit_after_close() {
    for _ in 0..512 {
        let hub = hub(SessionTuning {
            max_queued_items: 1,
            max_queued_bytes: 8,
            ..SessionTuning::default()
        });
        let (_, handle, mut rx) = hub.register().unwrap();
        let gate = Arc::new(Barrier::new(3));

        let accepted = std::thread::scope(|scope| {
            let sender_handle = Arc::clone(&handle);
            let sender_gate = Arc::clone(&gate);
            let sender = scope.spawn(move || {
                sender_gate.wait();
                sender_handle.try_send_line(raw(8))
            });

            let close_handle = Arc::clone(&handle);
            let close_budget = Arc::clone(&handle.budget);
            let close_gate = Arc::clone(&gate);
            let closer = scope.spawn(move || {
                close_gate.wait();
                close_handle.request_close(CloseReason::ShuttingDown);
                close_budget.finish_writer(&mut rx);
            });

            gate.wait();
            let accepted = sender.join().unwrap();
            closer.join().unwrap();
            accepted
        });

        assert_eq!(handle.budget.snapshot(), (false, 0, 0));
        assert!(!handle.try_send_line(raw(1)));
        if accepted {
            assert!(handle.close.is_closed(), "accepted work must precede close");
        }
    }
}

#[test]
fn event_budget_matches_exact_max_width_wire_frame() {
    let payload = Arc::new(br#"{"kind":"shutting_down"}"#.to_vec());
    let seq = u64::MAX;
    let prefix = format!(
        "{{\"frame\":\"event\",\"seq\":{seq},\"topic\":\"{}\",\"event\":",
        Topic::Settings.wire_str()
    )
    .into_bytes();
    let exact_wire_len = prefix.len() + payload.len() + 2;
    assert_eq!(prefix.len() + 2, 73, "pin the maximum envelope width");

    let tuning = SessionTuning {
        max_queued_items: 1,
        max_queued_bytes: exact_wire_len,
        ..SessionTuning::default()
    };
    let exact_hub = hub(tuning);
    let (_, handle, mut rx) = exact_hub.register().unwrap();
    handle.seq.store(u64::MAX - 1, Ordering::Relaxed);

    assert!(handle.push_event(Topic::Settings, &payload));
    assert_eq!(handle.budget.snapshot(), (true, 1, exact_wire_len));
    let line = rx.try_recv().expect("event admitted at the exact byte cap");
    assert_eq!(line.cost(), Some(exact_wire_len));
    let SessionLine::Event {
        prefix: actual_prefix,
        payload: actual_payload,
        ..
    } = line
    else {
        panic!("expected event");
    };
    let mut actual = actual_prefix;
    actual.extend_from_slice(&actual_payload);
    actual.extend_from_slice(b"}\n");
    assert_eq!(actual.len(), exact_wire_len);
    assert!(actual.ends_with(b"}\n"));

    let too_small = hub(SessionTuning {
        max_queued_items: 1,
        max_queued_bytes: exact_wire_len - 1,
        ..SessionTuning::default()
    });
    let (_, rejected, mut rejected_rx) = too_small.register().unwrap();
    rejected.seq.store(u64::MAX - 1, Ordering::Relaxed);
    assert!(!rejected.push_event(Topic::Settings, &payload));
    assert!(rejected_rx.try_recv().is_err());
    assert_eq!(rejected.budget.snapshot(), (true, 0, 0));

    let overflow = hub(SessionTuning::default());
    let (_, exhausted, mut exhausted_rx) = overflow.register().unwrap();
    exhausted.seq.store(u64::MAX, Ordering::Relaxed);
    assert!(!exhausted.push_event(Topic::Settings, &payload));
    assert!(exhausted_rx.try_recv().is_err());
}

#[tokio::test]
async fn hello_ack_write_is_deadline_bounded() {
    let (mut writer, _non_reading_peer) = tokio::io::duplex(1);
    let ack = HelloAck {
        ok: true,
        version: PROTOCOL_VERSION,
        session_id: 1,
        capabilities: vec!["events-v8".to_string()],
        owner_mode: InstanceMode::StandaloneTui,
        reason: None,
    };

    let error = write_ack(&mut writer, &ack, Duration::from_millis(5))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
}

#[test]
fn stale_fanout_after_unsubscribe_cannot_restore_a_queue_or_emit_an_event() {
    let hub = hub(SessionTuning::default());
    let (session_id, handle, mut rx) = hub.register_client(true).unwrap();
    let session = RemoteSessionRef { session_id, handle };
    session
        .apply_subscribe(None, &[Topic::Queue], |_| ())
        .unwrap();
    let captured = hub.subscribers(Topic::Queue).pop().unwrap();
    let model = Arc::new(crate::remote::proto::QueueModel {
        rev: 7,
        items: Vec::new(),
    });
    session.set_queue_base(Arc::clone(&model));
    assert!(session.unsubscribe_if_current(None, &[Topic::Queue]));
    assert!(captured.queue_base().is_none());
    let payload = Arc::new(b"{}".to_vec());
    hub.send_queue_update(&captured, &payload, Some(&model));
    assert!(captured.queue_base().is_none());
    assert!(rx.try_recv().is_err());
    session
        .apply_subscribe(None, &[Topic::Queue], |_| ())
        .unwrap();
    hub.send_queue_update(&session, &payload, Some(&model));
    assert!(matches!(
        rx.try_recv(),
        Ok(SessionLine::Event {
            topic: Topic::Queue,
            ..
        })
    ));
    assert!(Arc::ptr_eq(&model, &session.queue_base().unwrap()));
}
