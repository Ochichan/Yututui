use super::*;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

#[path = "tests/handle.rs"]
mod handle;
#[path = "tests/panic_shadow_seal.rs"]
mod panic_shadow_seal;
#[path = "tests/personal_state.rs"]
mod personal_state;
#[path = "tests/protocol_model.rs"]
mod protocol_model;
#[path = "tests/races.rs"]
mod races;
#[cfg(unix)]
#[path = "tests/removal.rs"]
mod removal;
#[path = "tests/write_queue.rs"]
mod write_queue;

fn temp_dir(name: &str) -> PathBuf {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).unwrap();
    let suffix = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    std::env::temp_dir().join(format!(
        "yututui-persist-{name}-{}-{suffix}",
        std::process::id()
    ))
}

fn intent_sidecar_count(directory: &Path, base_name: &str) -> usize {
    let prefix = format!("{base_name}.intent.");
    std::fs::read_dir(directory)
        .unwrap()
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with(&prefix) && name.ends_with(".json"))
        })
        .count()
}

fn journal_order(sequence: u64, marker: u8) -> JournalOrder {
    journal_order_in_epoch(1, u128::from(sequence), marker)
}

fn journal_order_in_epoch(process_epoch: u64, sequence: u128, marker: u8) -> JournalOrder {
    JournalOrder {
        process_epoch,
        sequence,
        generation: JournalGeneration([marker; 16]),
    }
}

fn accepted_order(order: JournalOrder) -> AcceptedJournalOrder {
    AcceptedJournalOrder { order, error: None }
}

fn next_test_order() -> AcceptedJournalOrder {
    static NEXT_SEQUENCE: AtomicU64 = AtomicU64::new(1);
    let sequence = NEXT_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    accepted_order(journal_order(
        sequence,
        sequence.to_le_bytes()[0].wrapping_add(1),
    ))
}

fn pending_save(snapshot: Snapshot) -> PendingOperation {
    PendingOperation::save(snapshot, next_test_order())
}

fn test_order_source() -> Arc<JournalOrderSource> {
    Arc::new(JournalOrderSource::for_test(1))
}

fn test_operation(
    kind: StoreKind,
    order: JournalOrder,
    storage_path: Option<PathBuf>,
    writer: Arc<dyn Fn() -> std::io::Result<()> + Send + Sync>,
) -> PendingOperation {
    PendingOperation::save(
        Snapshot::Test {
            kind,
            label: "journal interleaving",
            storage_path,
            writer,
        },
        accepted_order(order),
    )
}

#[test]
fn journal_read_failure_removes_each_newly_created_exact_sidecar() {
    let dir = temp_dir("read-failure-cleanup");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tiny.json");
    let journal_path = intent_journal_path(&path).unwrap();
    crate::util::safe_fs::write_private_atomic(
        &journal_path,
        &vec![b'x'; INTENT_JOURNAL_MAX_BYTES as usize + 1],
    )
    .unwrap();

    for sequence in 1..=8_u64 {
        let order = journal_order(sequence, sequence.to_le_bytes()[0]);
        let intent = JournalIntent::Replace {
            order,
            kind: StoreKind::Config,
            path: path.clone(),
            bytes: format!("{{\"value\":{sequence}}}").into_bytes(),
        };
        let _lock = acquire_intent_lock(&path).unwrap();
        let record = prepare_journal_record(&intent).unwrap();
        assert!(record.created_sidecar.is_some());
        assert!(replace_journal_with_record_locked(StoreKind::Config, &path, &record).is_err());
        assert!(!unique_intent_sidecar_path(&path, order).unwrap().exists());
        assert_eq!(intent_sidecar_count(&dir, "tiny.json"), 0);
    }
    clear_store_journal(&path);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn sidecar_artifact_limit_is_a_hard_creation_bound() {
    let dir = temp_dir("sidecar-hard-cap");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tiny.json");
    for index in 0..INTENT_SIDECAR_MAX_COUNT {
        std::fs::write(
            dir.join(format!("tiny.json.intent.orphan-{index}.json")),
            b"orphan",
        )
        .unwrap();
    }
    let order = journal_order(1, 1);
    let error = prepare_journal_record(&JournalIntent::Replace {
        order,
        kind: StoreKind::Config,
        path: path.clone(),
        bytes: br#"{"value":1}"#.to_vec(),
    })
    .err()
    .expect("the hard cap rejects another artifact");
    assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
    assert_eq!(
        intent_sidecar_count(&dir, "tiny.json"),
        INTENT_SIDECAR_MAX_COUNT
    );
    assert!(!unique_intent_sidecar_path(&path, order).unwrap().exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn process_epoch_scans_journal_frontiers_and_sidecar_names() {
    let dir = temp_dir("epoch-artifact-recovery");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("tiny.json");
    let counter = dir.join(".ytt-persist-order.json");
    let journal_order = journal_order_in_epoch(41, 9, 1);
    append_journal_record(&path, &commit_record(StoreKind::Config, journal_order)).unwrap();
    assert_eq!(allocate_process_epoch_at(&counter).unwrap(), 42);

    let sidecar_order = journal_order_in_epoch(55, 1, 2);
    let sidecar = unique_intent_sidecar_path(&path, sidecar_order).unwrap();
    crate::util::safe_fs::write_private_atomic(&sidecar, b"artifact").unwrap();
    assert_eq!(
        allocate_process_epoch_at(&counter).unwrap(),
        56,
        "a sidecar from a newer observed owner must raise the epoch frontier"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn process_epoch_and_acceptance_sequence_exhaustion_fail_explicitly() {
    let dir = temp_dir("epoch-exhaustion");
    std::fs::create_dir_all(&dir).unwrap();
    let counter = dir.join(".ytt-persist-order.json");
    crate::util::safe_fs::write_private_atomic(
        &counter,
        serde_json::json!({ "v": 1, "last_epoch": u64::MAX.to_string() })
            .to_string()
            .as_bytes(),
    )
    .unwrap();
    let epoch_error = allocate_process_epoch_at(&counter).unwrap_err();
    assert_eq!(epoch_error.kind(), std::io::ErrorKind::InvalidData);
    assert!(epoch_error.to_string().contains("exhausted"));

    let source = JournalOrderSource::for_test_with_sequence(9, u128::MAX - 1);
    let last = source.accept();
    assert_eq!(last.order.sequence, u128::MAX);
    assert!(last.error.is_none());
    let exhausted = source.accept();
    assert_eq!(exhausted.order.sequence, u128::MAX);
    assert!(
        exhausted
            .error
            .as_deref()
            .is_some_and(|error| error.contains("sequence exhausted"))
    );
    let _ = std::fs::remove_dir_all(dir);
}
