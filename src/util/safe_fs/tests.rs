use super::*;

fn temp_root(name: &str) -> PathBuf {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).unwrap();
    let suffix = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    std::env::temp_dir().join(format!("yututui-{name}-{}-{suffix}", std::process::id()))
}

#[test]
fn windows_change_time_requires_a_positive_generation() {
    assert_eq!(validate_windows_change_time(1).unwrap(), 1);
    assert_eq!(
        validate_windows_change_time(0).unwrap_err().kind(),
        io::ErrorKind::Unsupported
    );
    assert_eq!(
        validate_windows_change_time(-1).unwrap_err().kind(),
        io::ErrorKind::Unsupported
    );
}

#[cfg(windows)]
#[test]
fn windows_file_change_time_uses_a_transient_handle() {
    let dir = temp_root("file-change-time");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("artifact.json");
    fs::write(&path, b"{}").unwrap();

    assert!(windows_file_change_time(&path).unwrap() > 0);
    // The helper's local handle has already been dropped, so the artifact is not pinned.
    fs::remove_file(&path).unwrap();
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(windows)]
fn atomic_temp_paths(path: &Path) -> Vec<PathBuf> {
    let parent = path.parent().expect("test target has a parent");
    let file_name = path
        .file_name()
        .expect("test target has a file name")
        .to_string_lossy();
    let prefix = format!(".{file_name}.tmp.");
    let mut paths = fs::read_dir(parent)
        .expect("test directory exists")
        .map(|entry| entry.expect("test directory entry").path())
        .filter(|entry| {
            entry
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(&prefix))
        })
        .collect::<Vec<_>>();
    paths.sort();
    paths
}

#[cfg(unix)]
#[test]
fn durable_private_directory_creation_rejects_requested_symlink() {
    use std::os::unix::fs::symlink;

    let root = temp_root("durable-private-dir-symlink");
    let target = root.join("target");
    fs::create_dir_all(&target).unwrap();
    let link = root.join("link");
    symlink(&target, &link).unwrap();
    let error = ensure_private_dir_durable(&link).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    let _ = fs::remove_dir_all(root);
}

#[cfg(windows)]
#[test]
fn windows_atomic_write_replaces_existing_target() {
    let dir = temp_root("windows-atomic-replace");
    let path = dir.join("queue.jsonl");
    write_private_atomic(&path, b"old queue\n").expect("seed existing target");

    write_private_atomic(&path, b"compacted queue\n")
        .expect("MoveFileExW atomically replaces an existing target");

    assert_eq!(fs::read(&path).unwrap(), b"compacted queue\n");
    assert!(atomic_temp_paths(&path).is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[cfg(windows)]
#[test]
fn reparse_point_reads_and_appends_are_rejected() {
    use std::os::windows::fs::symlink_file;

    let dir = temp_root("reparse");
    fs::create_dir_all(&dir).unwrap();
    let real = dir.join("real");
    let link = dir.join("link");
    fs::write(&real, b"secret").unwrap();
    if symlink_file(&real, &link).is_err() {
        let _ = fs::remove_dir_all(dir);
        return;
    }
    assert!(read_no_symlink(&link).is_err());
    assert!(append_private_jsonl(&link, r#"{"overwrite":true}"#).is_err());
    assert_eq!(fs::read(&real).unwrap(), b"secret");
    let _ = fs::remove_dir_all(dir);
}

#[cfg(windows)]
#[test]
fn windows_recorder_sync_uses_a_write_capable_non_reparse_handle() {
    use std::os::windows::fs::symlink_file;

    let dir = temp_root("windows-recorder-source-sync");
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.mkv");
    fs::write(&source, b"durable recorder source").unwrap();

    sync_regular_file_durable(&source)
        .expect("FlushFileBuffers succeeds only because the sync handle has GENERIC_WRITE");
    sync_regular_file_durable(&source).expect("the deterministic marker is safely replaceable");
    assert_eq!(
        fs::read(dir.join(SOURCE_DURABILITY_MARKER)).unwrap(),
        b"v1\n"
    );
    assert_eq!(
        fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(SOURCE_DURABILITY_MARKER)
            })
            .count(),
        1,
        "repeated source syncs retain one bounded write-through marker"
    );

    let link = dir.join("source-link.mkv");
    if symlink_file(&source, &link).is_ok() {
        assert!(sync_regular_file_durable(&link).is_err());
    }
    assert_eq!(fs::read(source).unwrap(), b"durable recorder source");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn limited_load_reads_within_cap_and_sets_oversized_aside() {
    use serde::{Deserialize, Serialize};
    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    struct S {
        n: u32,
    }
    let dir = temp_root("limited");
    let path = dir.join("s.json");

    // Under the cap → loads normally.
    write_private_atomic(&path, br#"{"n":7}"#).unwrap();
    assert_eq!(load_json_or_default_limited::<S>(&path, 1024), S { n: 7 });

    // Over the cap → default, and the offending file is moved to `*.too-large.bak`
    // (never destroyed, so nothing is silently lost).
    let big = format!(r#"{{"n":7,"pad":"{}"}}"#, "x".repeat(2048));
    write_private_atomic(&path, big.as_bytes()).unwrap();
    assert_eq!(load_json_or_default_limited::<S>(&path, 1024), S::default());
    assert!(!path.exists());
    assert!(path.with_extension("too-large.bak").exists());

    // Invalid UTF-8 under the cap is still present-but-unreadable and must be preserved.
    write_private_atomic(&path, &[0xff, 0xfe, 0xfd]).unwrap();
    assert_eq!(load_json_or_default_limited::<S>(&path, 1024), S::default());
    assert!(!path.exists());
    assert!(path.with_extension("unreadable.bak").exists());

    // Missing file → default (no panic, no backup).
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(load_json_or_default_limited::<S>(&path, 1024), S::default());
}

#[test]
fn copy_backup_preserves_original_when_linking_is_unavailable() {
    let dir = temp_root("backup-copy");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.json");
    let bak = path.with_extension("corrupt.bak");
    fs::write(&path, b"copy-me").unwrap();

    backup_by_copy(&path, &bak).unwrap();

    assert!(!path.exists());
    assert_eq!(fs::read(&bak).unwrap(), b"copy-me");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn failed_recovery_blocks_default_overwrite_until_original_is_removed() {
    let dir = temp_root("backup-guard");
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("s.json");
    fs::write(&path, b"original").unwrap();

    mark_do_not_clobber(&path);
    let err = write_private_atomic(&path, b"replacement").unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&path).unwrap(), b"original");

    fs::remove_file(&path).unwrap();
    write_private_atomic(&path, b"replacement").unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"replacement");
    let _ = fs::remove_dir_all(dir);
}

mod recover {
    use super::*;
    use serde::{Deserialize, Serialize};
    use serde_json::json;

    #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum Mode {
        #[default]
        Balanced,
        Aggressive,
    }

    #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct Inner {
        mode: Mode,
        weight: f32,
        label: String,
    }

    #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct Row {
        id: String,
        kind: Mode,
    }

    #[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
    #[serde(default)]
    struct Store {
        volume: u8,
        name: String,
        inner: Inner,
        log: Vec<Row>,
    }

    #[test]
    fn unknown_nested_enum_defaults_only_that_field() {
        // `inner.mode` is a variant this build no longer knows; everything else survives.
        let value = json!({
            "volume": 55,
            "name": "keep me",
            "inner": { "mode": "wild", "weight": 0.9, "label": "still here" },
            "log": [],
        });
        let recovered = recover_lenient::<Store>(value);
        assert_eq!(recovered.volume, 55, "sibling scalar preserved");
        assert_eq!(recovered.name, "keep me");
        assert_eq!(recovered.inner.mode, Mode::Balanced, "bad enum -> default");
        assert_eq!(
            recovered.inner.weight, 0.9,
            "sibling in same object preserved"
        );
        assert_eq!(recovered.inner.label, "still here");
    }

    #[test]
    fn bad_array_element_is_dropped_not_the_whole_log() {
        let value = json!({
            "log": [
                { "id": "a", "kind": "balanced" },
                { "id": "b", "kind": "wild" },        // drifted enum
                { "id": "c", "kind": "aggressive" },
            ],
        });
        let recovered = recover_lenient::<Store>(value);
        assert_eq!(
            recovered.log,
            vec![
                Row {
                    id: "a".into(),
                    kind: Mode::Balanced
                },
                Row {
                    id: "c".into(),
                    kind: Mode::Aggressive
                },
            ],
            "only the drifted record is dropped",
        );
    }

    #[test]
    fn overwhelmingly_incompatible_array_drops_to_default() {
        // 300 rows whose enum variant this build no longer knows. Element-wise recovery
        // would try each one; the early-abort keeps the default once the keep-ratio
        // collapses, bounding startup CPU on a crafted under-size-cap file.
        let rows: Vec<Value> = (0..300)
            .map(|i| json!({ "id": format!("r{i}"), "kind": "wild" }))
            .collect();
        let recovered = recover_lenient::<Store>(json!({ "log": rows, "volume": 9 }));
        assert!(
            recovered.log.is_empty(),
            "all-drifted array -> default (empty)"
        );
        assert_eq!(recovered.volume, 9, "sibling field is still preserved");
    }

    #[test]
    fn unrelated_json_falls_back_to_default() {
        assert_eq!(
            recover_lenient::<Store>(json!({ "nope": 1 })),
            Store::default()
        );
        assert_eq!(recover_lenient::<Store>(json!([1, 2, 3])), Store::default());
    }

    #[test]
    fn corrupt_file_is_backed_up_and_defaulted() {
        let dir = temp_root("recover-corrupt");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("store.json");
        fs::write(&path, b"this is not { json").unwrap();

        let recovered = load_json_or_default::<Store>(&path);
        assert_eq!(recovered, Store::default());
        assert!(
            dir.join("store.corrupt.bak").exists(),
            "unparseable file must be preserved as a backup, not destroyed",
        );
        let _ = fs::remove_dir_all(dir);
    }
}
