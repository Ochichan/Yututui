use super::*;

#[test]
fn owner_acknowledgement_handoff_is_bounded_without_retiring_accepted_markers() {
    let (dir, queue) = temp_queue("open-subsonic-ack-cap");
    let (_events, emit) = captured_events();
    let mut actor = test_actor(inactive_settings(), Some(queue), emit);
    for index in 0..OPEN_SUBSONIC_QUEUE_CAP {
        actor.pending_open_subsonic_acks.insert(
            format!("accepted-{index}"),
            PendingOpenSubsonicMarkerAcks::default(),
        );
    }
    let durability = Arc::new(AtomicU8::new(MARKER_ACK_QUEUED));
    actor.confirm_open_subsonic_submission(OpenSubsonicMarkerAckRequest {
        event_id: "overflow".to_owned(),
        stage: OpenSubsonicMarkerAckStage::BridgeQueued,
        durability: Arc::clone(&durability),
    });

    assert_eq!(
        actor.pending_open_subsonic_acks.len(),
        OPEN_SUBSONIC_QUEUE_CAP
    );
    assert!(!actor.pending_open_subsonic_acks.contains_key("overflow"));
    assert!(actor.pending_open_subsonic_acks.contains_key("accepted-0"));
    assert_eq!(durability.load(Ordering::Acquire), MARKER_ACK_IDLE);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "current_thread")]
async fn fresh_terminal_owner_observation_crosses_threshold_before_actor_shutdown() {
    let (dir, queue) = temp_queue("open-subsonic-final-owner-observation");
    let queue_path = queue.path().to_path_buf();
    let (tx, rx) = tokio::sync::mpsc::channel(8);
    let (shutdown_tx, shutdown_rx) = tokio::sync::mpsc::channel(1);
    let (_events, emit) = captured_events();
    let mut handle = ScrobbleHandle::new(tx, shutdown_tx);
    let pending = Arc::clone(&handle.pending);
    let actor = tokio::spawn(run_actor(
        rx,
        shutdown_rx,
        pending,
        inactive_settings(),
        emit,
        Some(queue),
    ));
    let item = crate::open_subsonic::OpenSubsonicItemRef::new(
        crate::open_subsonic::BackendId::new("server-backend").unwrap(),
        crate::open_subsonic::AccountScopeId::new("account-scope").unwrap(),
        crate::open_subsonic::ItemId::new("final-song").unwrap(),
    );
    let observed_track = ObservedTrack {
        key: "final-song".to_owned(),
        open_subsonic_item: Some(item.clone()),
        title: "Final Song".to_owned(),
        artist: "Artist".to_owned(),
        album: Some("Album".to_owned()),
        duration: Some(40.0),
        is_live: false,
        is_local: false,
        origin_url: None,
        liked: false,
    };
    let started_at = Instant::now()
        .checked_sub(Duration::from_secs(20))
        .expect("monotonic clock represents a short prior listen");
    let started_unix = crate::signals::unix_now() - 20;
    for step in 0..4_u64 {
        assert!(
            handle
                .admit_pending(PendingCommand::Observe(Box::new(ObservationBatch::single(
                    Observation {
                        track: Some(observed_track.clone()),
                        playing: true,
                        stopped: false,
                        position: (step * 5) as f64,
                        position_epoch: 1,
                        rate: 1.0,
                        at: started_at + Duration::from_secs(step * 5),
                        wall_unix: started_unix + (step * 5) as i64,
                    },
                ))))
                .is_ok()
        );
    }
    let mut final_snapshot = crate::media::MediaSnapshot::idle();
    final_snapshot.status = crate::media::MediaPlaybackStatus::Playing;
    final_snapshot.position = 20.0;
    final_snapshot.track = Some(crate::media::MediaTrack {
        key: "final-song".to_owned(),
        open_subsonic_item: Some(item),
        title: "Final Song".to_owned(),
        artist: "Artist".to_owned(),
        album: Some("Album".to_owned()),
        duration: Some(40.0),
        is_live: false,
        url: None,
        art_remote_url: None,
        art_file: None,
        art_query: None,
        liked: false,
        disliked: false,
    });

    assert!(handle.observe_shutdown(&final_snapshot).is_ok());
    assert_eq!(handle.shutdown_flush().await, Ok(()));
    actor.await.expect("scrobble actor joins");

    let loaded = QueueFile::at(queue_path).load();
    assert!(!loaded.read_failed);
    assert_eq!(loaded.entries.len(), 1);
    assert_eq!(loaded.entries[0].track_key, "final-song");
    assert!(loaded.entries[0].open_subsonic_pending);
    assert!(loaded.entries[0].open_subsonic_handoff_started);
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn owner_backpressure_reannounces_only_the_deferred_event_in_the_same_actor_run() {
    let (dir, queue) = temp_queue("open-subsonic-same-run-defer");
    let (events, emit) = captured_events();
    let (mut actor, _acknowledgement_rx) =
        test_actor_with_ack(inactive_settings(), Some(queue), emit);
    actor.record_durable_actions(vec![ScrobbleAction::Scrobble(open_subsonic_track(1_000))]);
    assert_eq!(actor.flush().await, Ok(()));

    let first = events.lock().unwrap().pop().unwrap();
    let (event_id, confirmation) = match first {
        ScrobbleEvent::OpenSubsonic {
            event_id,
            kind: crate::open_subsonic::OpenSubsonicScrobbleKind::Submission,
            confirmation: Some(confirmation),
            ..
        } => (event_id, confirmation),
        _ => panic!("expected one exact music-server submission"),
    };
    confirmation.defer_submission();
    assert!(confirmation.submission_is_deferred());

    assert_eq!(actor.flush().await, Ok(()));
    let retry = events.lock().unwrap().pop().unwrap();
    assert!(matches!(
        retry,
        ScrobbleEvent::OpenSubsonic {
            event_id: retried,
            kind: crate::open_subsonic::OpenSubsonicScrobbleKind::Submission,
            confirmation: Some(_),
            ..
        } if retried == event_id
    ));
    assert!(!confirmation.submission_is_deferred());
    assert!(
        actor.next_flush.is_some(),
        "an exact marker keeps the 30-second owner retry poll alive without external services"
    );

    assert_eq!(actor.flush().await, Ok(()));
    assert!(
        events.lock().unwrap().is_empty(),
        "the shared defer bit authorizes exactly one additional emission"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn scope_retirement_requires_audit_and_rewrite_before_preserving_generic_delivery() {
    let (dir, queue) = temp_queue("open-subsonic-scope-retirement");
    let queue_path = queue.path().to_path_buf();
    let mut marker =
        QueueEntry::from_track(&open_subsonic_track(1_000), vec![ServiceKind::ListenBrainz]);
    marker.open_subsonic_handoff_started = true;
    marker.open_subsonic_bridge_durable = true;
    queue.rewrite(std::slice::from_ref(&marker)).unwrap();
    let (events, emit) = captured_events();
    let (mut actor, mut acknowledgement_rx) =
        test_actor_with_ack(inactive_settings(), Some(queue), emit);
    assert_eq!(actor.flush().await, Ok(()));
    let confirmation = match events.lock().unwrap().pop().unwrap() {
        ScrobbleEvent::OpenSubsonic {
            confirmation: Some(confirmation),
            ..
        } => confirmation,
        _ => panic!("expected an awaiting-source-ack marker"),
    };
    assert!(confirmation.bridge_marker_is_durable());
    confirmation.retire_account_scope().unwrap();
    actor.confirm_open_subsonic_submission(acknowledgement_rx.try_recv().unwrap());

    let audit_path = queue_path.with_extension("drops.json");
    std::fs::write(&audit_path, b"{invalid").unwrap();
    assert_eq!(actor.flush().await, Err(DeliveryError::Saturated));
    let after_audit_failure = QueueFile::at(queue_path.clone()).load().entries.remove(0);
    assert!(after_audit_failure.open_subsonic_pending);
    assert!(after_audit_failure.open_subsonic_handoff_started);
    assert!(after_audit_failure.open_subsonic_bridge_durable);
    assert_eq!(after_audit_failure.pending, vec![ServiceKind::ListenBrainz]);
    assert!(!confirmation.account_scope_is_retired());

    std::fs::remove_file(audit_path).unwrap();
    actor.queue.as_ref().unwrap().fail_next_rewrites(1);
    assert_eq!(actor.flush().await, Err(DeliveryError::Saturated));
    let after_rewrite_failure = QueueFile::at(queue_path.clone()).load().entries.remove(0);
    assert!(after_rewrite_failure.open_subsonic_pending);
    assert!(after_rewrite_failure.open_subsonic_handoff_started);
    assert!(after_rewrite_failure.open_subsonic_bridge_durable);
    assert_eq!(
        after_rewrite_failure.pending,
        vec![ServiceKind::ListenBrainz]
    );
    assert!(!confirmation.account_scope_is_retired());

    assert_eq!(actor.flush().await, Ok(()));
    let retired = QueueFile::at(queue_path).load().entries.remove(0);
    assert!(!retired.open_subsonic_pending);
    assert!(!retired.open_subsonic_handoff_started);
    assert!(!retired.open_subsonic_bridge_durable);
    assert_eq!(retired.pending, vec![ServiceKind::ListenBrainz]);
    assert!(confirmation.account_scope_is_retired());
    assert_eq!(
        actor
            .queue
            .as_ref()
            .unwrap()
            .scope_retirement_audit_count()
            .unwrap(),
        1
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn external_service_compaction_preserves_server_marker_until_owner_ack() {
    let (dir, queue) = temp_queue("open-subsonic-service-compaction");
    let marker = QueueEntry::from_track(&open_subsonic_track(1_000), vec![ServiceKind::Lastfm]);
    let event_id = marker.id.clone();
    queue.rewrite(std::slice::from_ref(&marker)).unwrap();
    let mut entries = vec![marker];
    let service = FakeService::new(ServiceKind::Lastfm, Vec::new());
    let mut health = Health::default();
    let (_events, emit) = captured_events();
    let lock = queue.try_lock().expect("test owns queue");

    assert!(
        flush_service(&service, &mut entries, &queue, &lock, &mut health, &emit,)
            .await
            .is_none()
    );
    drop(lock);
    let loaded = queue.load();
    assert_eq!(loaded.entries.len(), 1);
    assert!(loaded.entries[0].pending.is_empty());
    assert!(loaded.entries[0].open_subsonic_pending);

    let (mut actor, mut acknowledgement_rx) =
        test_actor_with_ack(inactive_settings(), Some(queue), emit);
    let confirmation = OpenSubsonicSubmissionAck::new(event_id, actor.open_subsonic_ack_tx.clone());
    confirmation.confirm_bridge_durable().unwrap();
    actor.confirm_open_subsonic_submission(acknowledgement_rx.try_recv().unwrap());
    assert_eq!(actor.flush().await, Ok(()));
    confirmation.confirm_source_acknowledged().unwrap();
    actor.confirm_open_subsonic_submission(acknowledgement_rx.try_recv().unwrap());
    assert_eq!(actor.flush().await, Ok(()));
    assert!(actor.queue.as_ref().unwrap().load().entries.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}
