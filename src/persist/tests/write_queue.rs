use super::*;

#[test]
fn queued_saves_are_latest_wins_without_extending_deadline() {
    let pending: SharedPending = Arc::new(Mutex::new(PendingQueue::new()));
    let mut due = HashMap::new();
    let mut created = crate::playlists::Playlists::default();
    created.create("Focus").expect("playlist created");
    let mut added = created.clone();
    assert_eq!(
        added.add(
            "Focus",
            crate::api::Song::remote("id0", "Track", "Artist", "3:00")
        ),
        crate::playlists::AddResult::Added
    );

    queue_pending_save(&pending, &mut due, Snapshot::Playlists(Arc::new(created)));
    let first_due = due[&StoreKind::Playlists];
    queue_pending_save(&pending, &mut due, Snapshot::Playlists(Arc::new(added)));

    assert_eq!(due[&StoreKind::Playlists], first_due);
    let guard = lock(&pending);
    let Some(OwnedSnapshot::Playlists(playlists)) = guard
        .get(&StoreKind::Playlists)
        .and_then(|operation| operation.snapshot())
    else {
        panic!("expected playlists snapshot");
    };
    let focus = playlists.find("Focus").expect("focus playlist");
    assert_eq!(focus.songs.len(), 1);
    assert_eq!(focus.songs[0].video_id, "id0");
}

#[tokio::test]
async fn panicking_blocking_writer_is_requeued_and_can_succeed_on_retry() {
    let pending: SharedPending = Arc::new(Mutex::new(PendingQueue::new()));
    let mut due = HashMap::from([(StoreKind::Config, tokio::time::Instant::now())]);
    let mut retries = HashMap::new();
    let events = Arc::new(Mutex::new(None));
    let attempts = Arc::new(AtomicUsize::new(0));
    let writer_attempts = Arc::clone(&attempts);
    lock(&pending).insert(
        StoreKind::Config,
        pending_save(Snapshot::Test {
            kind: StoreKind::Config,
            label: "panicking config",
            storage_path: None,
            writer: Arc::new(move || {
                if writer_attempts.fetch_add(1, Ordering::SeqCst) == 0 {
                    panic!("fault injection: blocking persistence writer panic");
                }
                Ok(())
            }),
        }),
    );

    assert!(!write_stores(&pending, &mut due, &mut retries, &events, false).await);
    assert!(lock(&pending).contains_key(&StoreKind::Config));
    assert!(due.contains_key(&StoreKind::Config));

    assert!(write_stores(&pending, &mut due, &mut retries, &events, true).await);
    assert!(lock(&pending).is_empty());
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn delete_is_latest_wins_with_save_in_both_orders() {
    let (tx, _rx) = crate::util::backpressure::bounded_channel(
        crate::util::backpressure::PERSIST_CONTROL_QUEUE,
    );
    let pending: SharedPending = Arc::new(Mutex::new(PendingQueue::new()));
    let handle = PersistHandle {
        tx,
        pending: Arc::clone(&pending),
        inflight: Arc::new(Mutex::new(HashMap::new())),
        dirty: Arc::new(Notify::new()),
        events: Arc::new(Mutex::new(None)),
        order_source: test_order_source(),
        panic_shadow: Arc::new(PanicShadow::new()),
    };
    let saves = Arc::new(AtomicUsize::new(0));
    let old_save_count = Arc::clone(&saves);
    let deletes = Arc::new(AtomicUsize::new(0));
    let delete_count = Arc::clone(&deletes);
    let _ = handle
        .save(Snapshot::Test {
            kind: StoreKind::RomanizedTitles,
            label: "romanized title cache",
            storage_path: None,
            writer: Arc::new(move || {
                old_save_count.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
        })
        .unwrap();
    handle.delete_romanized_titles_with(move || {
        delete_count.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });

    let mut due = HashMap::new();
    let mut retries = HashMap::new();
    assert!(write_stores(&pending, &mut due, &mut retries, &handle.events, true).await);
    assert_eq!(saves.load(Ordering::SeqCst), 0);
    assert_eq!(deletes.load(Ordering::SeqCst), 1);

    let replaced_delete_count = Arc::clone(&deletes);
    handle.delete_romanized_titles_with(move || {
        replaced_delete_count.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });
    let new_save_count = Arc::clone(&saves);
    let _ = handle
        .save(Snapshot::Test {
            kind: StoreKind::RomanizedTitles,
            label: "newer romanized title cache",
            storage_path: None,
            writer: Arc::new(move || {
                new_save_count.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
        })
        .unwrap();

    assert!(write_stores(&pending, &mut due, &mut retries, &handle.events, true).await);
    assert_eq!(deletes.load(Ordering::SeqCst), 1);
    assert_eq!(saves.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn flush_acknowledges_when_there_is_no_pending_work() {
    let handle = spawn();

    assert!(handle.flush(Duration::from_secs(1)).await);
    assert!(lock(&handle.pending().inner).is_empty());
}
