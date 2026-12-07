use super::*;
use std::cell::{Cell, RefCell};

fn test_dir(label: &str) -> PathBuf {
    let mut suffix = [0_u8; 8];
    getrandom::fill(&mut suffix).unwrap();
    let suffix = suffix
        .into_iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    std::env::temp_dir().join(format!(
        "yututui-writer-lease-{}-{label}-{suffix}",
        std::process::id()
    ))
}

fn assert_read_only(state: &InitializedWriterState) {
    assert!(matches!(state.access(), PersistenceAccess::ReadOnly { .. }));
    assert_eq!(
        state.ensure_writable().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

fn empty_writable_state() -> InitializedWriterState {
    InitializedWriterState::Writable(PersistenceWriterLease { _locks: Vec::new() })
}

#[test]
fn uninitialized_writer_state_is_default_deny() {
    const REASON: &str = "the process did not initialize its persistence writer lease";
    let state = ProcessWriterState::Uninitialized;

    assert_eq!(
        state.access(),
        PersistenceAccess::ReadOnly {
            reason: Arc::from(REASON)
        }
    );
    let error = state.ensure_writable().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
    assert_eq!(
        error.to_string(),
        format!("persistence is read-only: {REASON}")
    );
}

#[test]
fn writer_state_transitions_are_terminal_and_configured_once() {
    let acquisitions = Cell::new(0_u8);
    let configurations = RefCell::new(Vec::new());
    let mut state = ProcessWriterState::Uninitialized;

    assert_eq!(
        initialize_writer_state(
            &mut state,
            std::iter::empty::<PathBuf>(),
            false,
            |_, allow_read_only| {
                assert!(!allow_read_only);
                acquisitions.set(acquisitions.get() + 1);
                Ok(empty_writable_state())
            },
            |access| {
                configurations.borrow_mut().push(access.is_ok());
                Ok(())
            },
        )
        .unwrap(),
        PersistenceAccess::Writable
    );
    assert!(matches!(state, ProcessWriterState::Writable(_)));
    assert_eq!(acquisitions.get(), 1);
    assert_eq!(&*configurations.borrow(), &[true]);

    assert_eq!(
        initialize_writer_state(
            &mut state,
            std::iter::empty::<PathBuf>(),
            false,
            |_, _| panic!("an initialized writer must not reacquire its lease"),
            |_| panic!("an initialized writer must not reconfigure mutations"),
        )
        .unwrap(),
        PersistenceAccess::Writable
    );
    assert_eq!(
        initialize_reader_state(&mut state, Arc::from("reader"), |_| {
            panic!("a writer-to-reader request must not reconfigure mutations")
        })
        .unwrap_err()
        .kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert!(matches!(state, ProcessWriterState::Writable(_)));
}

#[test]
fn read_only_state_cannot_upgrade_and_strict_failure_stays_uninitialized() {
    let reason: Arc<str> = Arc::from("lease contention");
    let mut state = ProcessWriterState::Uninitialized;
    let configured_reason = RefCell::new(None::<Arc<str>>);
    assert!(matches!(
        initialize_writer_state(
            &mut state,
            std::iter::empty::<PathBuf>(),
            true,
            |_, allow_read_only| {
                assert!(allow_read_only);
                Ok(InitializedWriterState::ReadOnly(Arc::clone(&reason)))
            },
            |access| {
                *configured_reason.borrow_mut() = access.err();
                Ok(())
            },
        )
        .unwrap(),
        PersistenceAccess::ReadOnly { .. }
    ));
    assert_eq!(
        configured_reason.borrow().as_deref(),
        Some("lease contention")
    );

    assert!(matches!(
        initialize_writer_state(
            &mut state,
            std::iter::empty::<PathBuf>(),
            true,
            |_, _| panic!("a read-only process must not attempt an upgrade"),
            |_| panic!("a read-only process must not reconfigure mutations"),
        )
        .unwrap(),
        PersistenceAccess::ReadOnly { .. }
    ));
    assert_eq!(
        initialize_writer_state(
            &mut state,
            std::iter::empty::<PathBuf>(),
            false,
            |_, _| panic!("a strict request cannot upgrade a read-only process"),
            |_| panic!("a strict request cannot reconfigure a read-only process"),
        )
        .unwrap_err()
        .kind(),
        std::io::ErrorKind::WouldBlock
    );

    let mut failed = ProcessWriterState::Uninitialized;
    let error = initialize_writer_state(
        &mut failed,
        std::iter::empty::<PathBuf>(),
        false,
        |_, _| Err(std::io::Error::other("acquisition failed")),
        |_| panic!("failed acquisition must not configure mutations"),
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "acquisition failed");
    assert!(matches!(failed, ProcessWriterState::Uninitialized));

    let mut reader = ProcessWriterState::Uninitialized;
    let reader_reason: Arc<str> = Arc::from("explicit reader");
    assert!(matches!(
        initialize_reader_state(&mut reader, Arc::clone(&reader_reason), |access| {
            assert_eq!(access.err().as_deref(), Some("explicit reader"));
            Ok(())
        })
        .unwrap(),
        PersistenceAccess::ReadOnly { .. }
    ));
    assert!(matches!(reader, ProcessWriterState::ReadOnly(_)));
    assert!(matches!(
        initialize_reader_state(&mut reader, Arc::from("ignored"), |_| {
            panic!("an initialized reader must not reconfigure mutations")
        })
        .unwrap(),
        PersistenceAccess::ReadOnly { .. }
    ));
}

#[test]
fn shared_root_is_deduplicated_and_only_one_writer_wins() {
    let root = test_dir("dedupe");
    let primary = acquire_state_for_roots([&root, &root, &root], false).unwrap();
    primary.ensure_writable().unwrap();
    let secondary = acquire_state_for_roots([&root], true).unwrap();
    assert_read_only(&secondary);
    drop(primary);
    acquire_state_for_roots([&root], false)
        .unwrap()
        .ensure_writable()
        .unwrap();
    let _ = std::fs::remove_dir_all(root);
}
