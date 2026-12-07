use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::{ensure_scoped_directory, reject_symlink_or_non_directory};

fn temp_root(label: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "ytt-library-modes-{label}-{}-{sequence}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn scoped_directories_reject_a_parent_traversal() {
    let root = temp_root("scoped-traversal");

    let error =
        ensure_scoped_directory(&root, Path::new("YuTuTui/../../escaped"), None).unwrap_err();

    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(!root.parent().unwrap().join("escaped").exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
#[cfg(unix)]
fn an_existing_directory_too_closed_for_publication_is_refused() {
    let root = temp_root("scoped-mode-too-closed");
    set_mode(&root, 0o755);
    fs::create_dir(root.join("YuTuTui")).unwrap();
    set_mode(&root.join("YuTuTui"), 0o700);

    // The server daemon could not traverse this, so publishing into it would silently produce a
    // library the server cannot read.
    let error =
        ensure_scoped_directory(&root, Path::new("YuTuTui/Artist"), Some(0o755)).unwrap_err();

    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_regular_file_is_not_a_directory_scope() {
    let root = temp_root("reject-file");
    fs::write(root.join("file"), b"x").unwrap();

    let error = reject_symlink_or_non_directory(&root.join("file")).unwrap_err();

    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    let _ = fs::remove_dir_all(root);
}
