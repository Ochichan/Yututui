use super::*;

#[test]
fn app_library_save_shares_allocation_and_cow_preserves_snapshot() {
    let handle = detached_test_handle();
    let mut app = crate::app::App::new(50);
    let song = crate::api::Song::remote("id0", "Track", "Artist", "3:00");

    let _ = handle
        .save(Snapshot::Library(Arc::clone(&app.library)))
        .expect("library snapshot admitted");
    let captured = {
        let guard = lock(&handle.pending);
        let Some(OwnedSnapshot::Library(library)) = guard
            .get(&StoreKind::Library)
            .and_then(|operation| operation.snapshot())
        else {
            panic!("expected library snapshot");
        };
        assert!(
            Arc::ptr_eq(&app.library, library),
            "save must retain the app's allocation instead of deep-cloning it"
        );
        Arc::clone(library)
    };

    app.library_mut().record_play(&song);

    assert!(!Arc::ptr_eq(&app.library, &captured));
    assert!(captured.history.is_empty(), "captured snapshot changed");
    assert_eq!(
        app.library
            .history
            .front()
            .map(|song| song.video_id.as_str()),
        Some("id0")
    );
}

fn injected_snapshot(kind: StoreKind, label: &'static str) -> Snapshot {
    Snapshot::Test {
        kind,
        label,
        storage_path: None,
        writer: Arc::new(|| Ok(())),
    }
}

fn detached_test_handle() -> PersistHandle {
    PersistHandle {
        tx: crate::util::backpressure::bounded_channel(
            crate::util::backpressure::PERSIST_CONTROL_QUEUE,
        )
        .0,
        pending: Arc::new(Mutex::new(PendingQueue::new())),
        inflight: Arc::new(Mutex::new(HashMap::new())),
        dirty: Arc::new(Notify::new()),
        events: Arc::new(Mutex::new(None)),
        order_source: test_order_source(),
        panic_shadow: Arc::new(PanicShadow::new()),
    }
}

#[tokio::test]
async fn superseded_completion_resolves_exact_operation_but_stale_does_not_resolve_replacement() {
    let directory = temp_dir("snapshot-publication-superseded");
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("config.json");
    let old_order = journal_order_in_epoch(24, 1, 0xa4);
    let newer_order = journal_order_in_epoch(24, 2, 0xa5);
    write_journal_intent(&JournalIntent::Replace {
        order: newer_order,
        kind: StoreKind::Config,
        path: path.clone(),
        bytes: b"newer".to_vec(),
    })
    .unwrap();
    commit_journal_generation(StoreKind::Config, &path, newer_order).unwrap();

    let shadow = PanicShadow::new();
    let old = test_operation(
        StoreKind::Config,
        old_order,
        Some(path.clone()),
        Arc::new(|| Ok(())),
    );
    let old = publish_pending_operation(&shadow, old).unwrap();
    let pending: SharedPending = Arc::new(Mutex::new(PendingQueue::new()));
    lock(&pending).insert_owned(old);
    journal_pending_operations(&pending, WriteSelection::All).await;
    assert_eq!(
        lock(&pending)[&StoreKind::Config].publication(),
        &SnapshotPublication::JournalResolved,
        "a confirmed superseded append settles the exact map operation"
    );

    let stale_intent = JournalIntent::Replace {
        order: old_order,
        kind: StoreKind::Config,
        path: path.clone(),
        bytes: b"stale".to_vec(),
    };
    let replacement = test_operation(
        StoreKind::Config,
        newer_order,
        Some(path.clone()),
        Arc::new(|| Ok(())),
    );
    lock(&pending).insert(StoreKind::Config, replacement);
    assert!(matches!(
        write_journal_intent_if_current(&stale_intent, &pending).unwrap(),
        JournalAppend::Stale
    ));
    {
        let mut pending = lock(&pending);
        assert!(
            !pending.resolve_journal(JournalCompletion::confirmed(StoreKind::Config, old_order,)),
            "an exact-order completion token must not settle a replacement"
        );
        assert_eq!(
            pending[&StoreKind::Config].publication(),
            &SnapshotPublication::NeedsJournal
        );
    }

    clear_store_journal(&path);
    let _ = std::fs::remove_dir_all(directory);
}

#[tokio::test]
async fn ordering_unavailable_stays_pending_without_inflight_transition() {
    let order = journal_order_in_epoch(23, 1, 0xa3);
    let reason: Arc<str> = Arc::from("injected ordering allocation failure");
    let operation = PendingOperation::save(
        injected_snapshot(StoreKind::Config, "unordered config"),
        AcceptedJournalOrder {
            order,
            error: Some(Arc::clone(&reason)),
        },
    );
    let shadow = PanicShadow::new();
    let operation = publish_pending_operation(&shadow, operation).unwrap();
    let pending: SharedPending = Arc::new(Mutex::new(PendingQueue::new()));
    lock(&pending).insert_owned(operation);
    let inflight: SharedInflight = Arc::new(Mutex::new(HashMap::new()));
    let mut due = HashMap::new();
    let mut retries = RetryMap::new();
    let events: EventSinkSlot = Arc::new(Mutex::new(None));

    assert!(
        !write_stores_with_inflight(
            &pending,
            &inflight,
            &shadow,
            &mut due,
            &mut retries,
            &events,
            true,
        )
        .await
    );

    let pending = lock(&pending);
    let retained = pending
        .get(&StoreKind::Config)
        .expect("unordered operation remains pending");
    assert_eq!(retained.order, order);
    assert_eq!(
        retained.publication(),
        &SnapshotPublication::OrderingUnavailable(Arc::clone(&reason))
    );
    drop(pending);
    assert!(lock_inflight(&inflight).is_empty());
    assert!(due.contains_key(&StoreKind::Config));
    assert_eq!(retries[&StoreKind::Config].retry_count, 1);

    let owned = shadow.peek_for_test();
    let Some(PanicOwnedOperation::Pending(operation)) =
        owned[panic_slot(StoreKind::Config)].as_ref()
    else {
        panic!("unordered operation must stay in pending panic-shadow form");
    };
    assert_eq!(operation.order, order);
    assert_eq!(
        operation.publication(),
        &SnapshotPublication::OrderingUnavailable(reason)
    );
}
