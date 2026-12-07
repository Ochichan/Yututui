use super::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::{fs, io};

static NEXT_TEST_DIRECTORY: AtomicU64 = AtomicU64::new(0);
const EXISTING_DIRECTORY_GENERATION_RELIABLE: bool = false;

struct TestImportData {
    root: PathBuf,
    transfers: PathBuf,
}

impl TestImportData {
    fn new() -> Self {
        let sequence = NEXT_TEST_DIRECTORY.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "yututui-import-row-cache-{}-{sequence}",
            std::process::id()
        ));
        let transfers = root.join("transfers");
        let sessions = transfers.join("sessions");
        fs::create_dir_all(&sessions).expect("create isolated import data directories");
        Self { root, transfers }
    }

    fn write_transfer(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.transfers.join(name);
        fs::write(&path, bytes).expect("write isolated transfer artifact");
        path
    }
}

impl Drop for TestImportData {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn app_with_fingerprint_data(data: &TestImportData) -> App {
    let mut app = App::new(100);
    app.mode = Mode::Library;
    super::local::admit_local_mode_confirm(&mut app, LocalModeConfirm::Enter);
    app.update(Msg::Local(LocalMsg::ScanFinished {
        index_path: None,
        result: crate::local::LocalScanResult {
            summary: crate::local::LocalScanSummary::default(),
            index: crate::local::LocalIndex::default(),
            errors: Vec::new(),
        },
    }));
    app.local_mode
        .import_files_fingerprint_cache
        .borrow_mut()
        .set_data_dir_for_test(data.root.clone());
    app
}

#[test]
fn ime_scrub_rejects_changed_or_unreliable_import_fingerprints() {
    let data = TestImportData::new();
    let mut app = app_with_fingerprint_data(&data);
    app.switch_local_section(LocalSection::ImportSessions);
    app.local_mode.ui.filter_query = "ime-external-change".to_owned();
    let _snapshot = app.local_rows_snapshot();
    app.mark_local_rows_rendered();
    assert_eq!(
        app.ime_scrub_local_projection_fresh(),
        EXISTING_DIRECTORY_GENERATION_RELIABLE
    );

    data.write_transfer("ime-external-change.report.json", b"{}");
    assert!(
        !app.ime_scrub_local_projection_fresh(),
        "recognized external writes must invalidate before the next scrub"
    );

    let _snapshot = app.local_rows_snapshot();
    app.mark_local_rows_rendered();
    assert_eq!(
        app.ime_scrub_local_projection_fresh(),
        EXISTING_DIRECTORY_GENERATION_RELIABLE
    );
    app.local_mode
        .import_files_fingerprint_cache
        .borrow_mut()
        .fail_next_transfers_read_dir_for_test(io::ErrorKind::PermissionDenied);
    assert!(
        !app.ime_scrub_local_projection_fresh(),
        "an unreliable filesystem observation must fail closed"
    );
}
