use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use super::PinnedDir;
use crate::util::safe_fs::{clear_process_mutation_revoke_for_test, ensure_private_dir};

struct MutationRevokeReset;

impl MutationRevokeReset {
    fn clear() -> Self {
        clear_process_mutation_revoke_for_test();
        Self
    }
}

impl Drop for MutationRevokeReset {
    fn drop(&mut self) {
        clear_process_mutation_revoke_for_test();
    }
}

#[cfg(windows)]
#[test]
fn pinned_directory_handle_can_flush_metadata() {
    let _revoke_reset = MutationRevokeReset::clear();
    let root = temp_root("directory-flush");
    fs::create_dir_all(&root).unwrap();

    let pinned = PinnedDir::open_existing(&root, PathBuf::new().as_path()).unwrap();
    pinned
        .sync_directory()
        .expect("write-capable directory handle must authorize metadata flush");

    let _ = fs::remove_dir_all(root);
}

#[test]
fn untrusted_named_generation_cannot_be_promoted_out_of_its_directory() {
    let _revoke_reset = MutationRevokeReset::clear();
    let root = temp_root("untrusted-named-promote");
    let stage_dir = root.join("stage");
    let publish_dir = root.join("publish");
    fs::create_dir_all(&stage_dir).unwrap();
    fs::create_dir_all(&publish_dir).unwrap();
    let staged = PinnedDir::open_existing(&stage_dir, PathBuf::new().as_path()).unwrap();
    let published = PinnedDir::open_existing(&publish_dir, PathBuf::new().as_path()).unwrap();
    let stage = staged.create_new(OsStr::new("owned.stage")).unwrap();

    let error = stage
        .promote_noreplace(&published, OsStr::new("final.audio"))
        .expect_err("untrusted cross-directory promotion must fail closed");

    assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
    assert!(stage_dir.join("owned.stage").is_file());
    assert!(!publish_dir.join("final.audio").exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn private_named_promotion_rejects_a_stage_name_swap() {
    let _revoke_reset = MutationRevokeReset::clear();
    let root = temp_root("private-promote-stage-swap");
    ensure_private_dir(&root).unwrap();
    let pinned = PinnedDir::open_private_existing(&root, PathBuf::new().as_path()).unwrap();
    let mut stage = pinned.create_new(OsStr::new("owned.stage")).unwrap();
    stage.file_mut().unwrap().write_all(b"owned").unwrap();
    stage.sync_durable().unwrap();
    fs::rename(root.join("owned.stage"), root.join("displaced-owned.stage")).unwrap();
    fs::write(root.join("owned.stage"), b"foreign").unwrap();

    let error = stage
        .promote_noreplace(&pinned, OsStr::new("final.audio"))
        .expect_err("a foreign stage name must not be promoted");

    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(root.join("owned.stage")).unwrap(), b"foreign");
    assert_eq!(
        fs::read(root.join("displaced-owned.stage")).unwrap(),
        b"owned"
    );
    assert!(!root.join("final.audio").exists());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn private_generation_cleanup_preserves_a_replacement() {
    let _revoke_reset = MutationRevokeReset::clear();
    let root = temp_root("private-remove-swap");
    ensure_private_dir(&root).unwrap();
    fs::write(root.join("owned.audio"), b"owned").unwrap();
    let pinned = PinnedDir::open_private_existing(&root, PathBuf::new().as_path()).unwrap();
    let generation = pinned
        .open_child_readonly(OsStr::new("owned.audio"))
        .unwrap();
    fs::rename(root.join("owned.audio"), root.join("moved-owned.audio")).unwrap();
    fs::write(root.join("owned.audio"), b"foreign").unwrap();

    let error = generation
        .remove_from_private_parent()
        .expect_err("foreign replacement must not be removed");

    assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(root.join("owned.audio")).unwrap(), b"foreign");
    assert_eq!(fs::read(root.join("moved-owned.audio")).unwrap(), b"owned");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn ordinary_pinned_directory_cannot_claim_private_cleanup_authority() {
    let _revoke_reset = MutationRevokeReset::clear();
    let root = temp_root("nonprivate-remove");
    fs::create_dir_all(&root).unwrap();
    let pinned = PinnedDir::open_existing(&root, PathBuf::new().as_path()).unwrap();
    let generation = pinned.create_new(OsStr::new("owned.audio")).unwrap();

    let error = generation
        .remove_from_private_parent()
        .expect_err("ordinary user directory must not authorize cleanup");

    assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(root.join("owned.audio").is_file());
    let _ = fs::remove_dir_all(root);
}

#[test]
fn rejects_non_basename_children() {
    let _revoke_reset = MutationRevokeReset::clear();
    let root = temp_root("bad-basename");
    fs::create_dir_all(&root).unwrap();
    let pinned = PinnedDir::open_existing(&root, PathBuf::new().as_path()).unwrap();

    for invalid in ["", ".", "..", "nested/child"] {
        let error = pinned
            .create_new(OsStr::new(invalid))
            .expect_err("non-basename must fail");
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    }

    let _ = fs::remove_dir_all(root);
}

#[test]
fn pathname_swap_targets_pinned_original_or_fails_closed() {
    let _revoke_reset = MutationRevokeReset::clear();
    let root = temp_root("path-swap");
    let original_path = root.join("destination");
    let moved_original = root.join("moved-original");
    fs::create_dir_all(&original_path).unwrap();
    let pinned = PinnedDir::open_existing(&root, PathBuf::from("destination").as_path())
        .expect("pin destination");

    fs::rename(&original_path, &moved_original).expect("move pinned directory");
    fs::create_dir(&original_path).expect("install replacement directory");

    if let Ok(mut generation) = pinned.create_new(OsStr::new("owned.part")) {
        generation.file_mut().unwrap().write_all(b"owned").unwrap();
        generation.sync_durable().expect("sync in pinned directory");
        assert_eq!(
            fs::read(moved_original.join("owned.part")).unwrap(),
            b"owned"
        );
    }
    assert!(
        !original_path.join("owned.part").exists(),
        "replacement pathname must never receive the child"
    );

    let _ = fs::remove_dir_all(root);
}

fn temp_root(label: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "ytt-safe-fs-pinned-{label}-{}-{nonce}",
        std::process::id()
    ))
}
