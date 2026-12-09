use super::storage::{config_for_missing_profile, import_old_from, old_config_path};
use super::*;

pub(super) fn load_from_path(path: &std::path::Path) -> Config {
    let old = old_config_path();
    load_from_path_with_legacy(path, old.as_deref())
}

pub(super) fn load_from_path_deferred_fresh(path: &std::path::Path) -> (Config, bool) {
    let old = old_config_path();
    load_from_path_with_legacy_deferred(path, old.as_deref(), true)
}

pub(super) fn load_from_path_with_legacy(
    path: &std::path::Path,
    legacy_path: Option<&std::path::Path>,
) -> Config {
    load_from_path_with_legacy_deferred(path, legacy_path, false).0
}

fn load_from_path_with_legacy_deferred(
    path: &std::path::Path,
    legacy_path: Option<&std::path::Path>,
    defer_fresh_install: bool,
) -> (Config, bool) {
    let recovery = crate::persist::begin_config_recovery(path);
    let base = recovery.read_base(MAX_CONFIG_BYTES);
    load_from_path_with_legacy_after_read(recovery, path, legacy_path, base, defer_fresh_install)
}

fn load_from_path_with_legacy_after_read(
    recovery: crate::persist::ConfigRecoveryGuard,
    path: &std::path::Path,
    legacy_path: Option<&std::path::Path>,
    base: std::io::Result<Vec<u8>>,
    defer_fresh_install: bool,
) -> (Config, bool) {
    let (can_persist_default, source_was_missing) = match base {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => {
                if let Ok(value) = serde_json::from_slice::<serde_json::Value>(text.as_bytes()) {
                    return (
                        recover_value(recovery, value, InstallPolicy::IfChanged),
                        false,
                    );
                }
                (safe_fs::backup_aside_secret(path).is_ok(), false)
            }
            Err(_) => (safe_fs::backup_aside_secret(path).is_ok(), false),
        },
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            (safe_fs::backup_too_large_secret(path).is_ok(), false)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (true, true),
        Err(_) => (safe_fs::backup_unreadable_secret(path).is_ok(), false),
    };

    let mut cfg = if source_was_missing {
        config_for_missing_profile(legacy_path)
    } else {
        Config::default()
    };
    let mut imported_legacy = false;
    if let Some(old) = legacy_path
        && !matches!(
            fs::symlink_metadata(old),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        )
    {
        import_old_from(old, &mut cfg);
        imported_legacy = true;
    }
    let value = match serde_json::to_value(&cfg) {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(
                error = %error,
                "failed to encode recovered config; keeping the in-memory recovery"
            );
            return (cfg, false);
        }
    };
    if can_persist_default {
        if defer_fresh_install && source_was_missing && !imported_legacy {
            let prepared = prepare_recovery(
                recovery,
                value,
                InstallPolicy::IfChanged,
                super::audio::migrate_cache_defaults_json,
            );
            let deferred = !prepared.should_install;
            let cfg = decode_config(prepared.complete());
            return (cfg, deferred);
        }
        cfg = recover_value(recovery, value, InstallPolicy::Always);
    } else {
        cfg = recover_value(recovery, value, InstallPolicy::Forbidden);
        tracing::error!(
            path = %path.display(),
            "refusing to overwrite unreadable/corrupt config because recovery backup failed"
        );
    }
    (cfg, false)
}

/// Replay raw JSON and migrate before typed recovery to preserve unknown keys.
/// Replays clear only after atomic install; failed writes leave the journal for retry.
#[derive(Clone, Copy)]
enum InstallPolicy {
    Always,
    IfChanged,
    Forbidden,
}

struct PreparedConfigRecovery {
    transaction: crate::persist::ConfigRecoveryTransaction,
    should_install: bool,
}

impl PreparedConfigRecovery {
    fn complete(self) -> serde_json::Value {
        if self.should_install {
            finish_install(self.transaction.install_and_settle())
        } else {
            self.transaction.into_value()
        }
    }

    #[cfg(test)]
    fn complete_with(
        self,
        write: impl FnOnce(&std::path::Path, &serde_json::Value) -> std::io::Result<()>,
    ) -> serde_json::Value {
        if self.should_install {
            finish_install(self.transaction.install_and_settle_with(write))
        } else {
            self.transaction.into_value()
        }
    }
}

fn finish_install((value, result): (serde_json::Value, std::io::Result<()>)) -> serde_json::Value {
    if let Err(error) = result {
        tracing::warn!(
            error = %error,
            "failed to install recovered config snapshot; will retry"
        );
    }
    value
}

fn prepare_recovery(
    recovery: crate::persist::ConfigRecoveryGuard,
    base_value: serde_json::Value,
    policy: InstallPolicy,
    migrate: impl FnOnce(&mut serde_json::Value) -> bool,
) -> PreparedConfigRecovery {
    let mut recovery = recovery.replay(base_value, MAX_CONFIG_BYTES);
    // Rejected non-object replays stay intact for future compatible readers.
    let replayed = recovery.has_replayed_candidate();
    let migrated = migrate(recovery.value_mut());
    let should_install = match policy {
        InstallPolicy::Always => true,
        InstallPolicy::IfChanged => replayed || migrated,
        InstallPolicy::Forbidden => false,
    };
    PreparedConfigRecovery {
        transaction: recovery,
        should_install,
    }
}

fn recover_value(
    recovery: crate::persist::ConfigRecoveryGuard,
    value: serde_json::Value,
    policy: InstallPolicy,
) -> Config {
    let value = prepare_recovery(
        recovery,
        value,
        policy,
        super::audio::migrate_cache_defaults_json,
    )
    .complete();

    decode_config(value)
}

#[cfg(test)]
fn recover_value_with_writer(
    recovery: crate::persist::ConfigRecoveryGuard,
    base_value: serde_json::Value,
    policy: InstallPolicy,
    write: impl FnOnce(&std::path::Path, &serde_json::Value) -> std::io::Result<()>,
) -> Config {
    recover_value_with_migration_and_writer(
        recovery,
        base_value,
        policy,
        super::audio::migrate_cache_defaults_json,
        write,
    )
}

#[cfg(test)]
fn recover_value_with_migration_and_writer(
    recovery: crate::persist::ConfigRecoveryGuard,
    base_value: serde_json::Value,
    policy: InstallPolicy,
    migrate: impl FnOnce(&mut serde_json::Value) -> bool,
    write: impl FnOnce(&std::path::Path, &serde_json::Value) -> std::io::Result<()>,
) -> Config {
    let value = prepare_recovery(recovery, base_value, policy, migrate).complete_with(write);
    decode_config(value)
}

fn decode_config(value: serde_json::Value) -> Config {
    let mut cfg = serde_json::from_value::<Config>(value.clone())
        .unwrap_or_else(|_| safe_fs::recover_lenient::<Config>(value));
    cfg.audio.mpv.migrate_cache_defaults();
    cfg
}

#[cfg(test)]
mod tests {

    use sha2::{Digest, Sha256};

    use super::*;

    fn temp_path(name: &str) -> std::path::PathBuf {
        let mut random = [0u8; 8];
        getrandom::fill(&mut random).unwrap();
        let suffix = random
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        std::env::temp_dir()
            .join(format!("yututui-config-recovery-{name}-{suffix}"))
            .join("config.json")
    }

    fn write_pending(path: &std::path::Path, value: &serde_json::Value) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        crate::persist::write_test_journaled_snapshot(
            crate::persist::StoreKind::Config,
            path.to_owned(),
            serde_json::to_vec_pretty(value).unwrap(),
        )
        .unwrap();
    }

    fn sibling(path: &std::path::Path, suffix: &str) -> std::path::PathBuf {
        let name = path.file_name().unwrap().to_str().unwrap();
        path.with_file_name(format!("{name}{suffix}"))
    }

    fn journal_path(path: &std::path::Path) -> std::path::PathBuf {
        sibling(path, ".intent.jsonl")
    }

    fn journal_records(path: &std::path::Path) -> Vec<serde_json::Value> {
        let Ok(text) = std::fs::read_to_string(journal_path(path)) else {
            return Vec::new();
        };
        text.lines()
            .enumerate()
            .filter(|(_, line)| !line.trim().is_empty())
            .map(|(index, line)| {
                serde_json::from_str(line).unwrap_or_else(|error| {
                    panic!("invalid journal record at line {}: {error}", index + 1)
                })
            })
            .collect()
    }

    fn record_order(record: &serde_json::Value) -> (String, String, String) {
        (
            record["generation"].as_str().unwrap().to_owned(),
            record["process_epoch"].as_str().unwrap().to_owned(),
            record["sequence"].as_str().unwrap().to_owned(),
        )
    }

    fn record_sidecar(path: &std::path::Path, record: &serde_json::Value) -> std::path::PathBuf {
        path.parent()
            .unwrap()
            .join(record["sidecar"].as_str().unwrap())
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    #[test]
    fn changed_candidate_receipt_is_not_settled_after_install() {
        let path = temp_path("receipt-changed-before-settle");
        let mut base = serde_json::to_value(Config::default()).unwrap();
        base["volume"] = serde_json::json!(17);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        safe_fs::write_private_atomic_json(&path, &base).unwrap();

        let mut pending = base.clone();
        pending["volume"] = serde_json::json!(73);
        pending["unknown_pending"] = serde_json::json!({"keep": true});
        write_pending(&path, &pending);
        let original_record = journal_records(&path).pop().unwrap();
        let original_order = record_order(&original_record);
        let sidecar = record_sidecar(&path, &original_record);
        let mut changed_record = original_record;
        changed_record["unexpected_interference"] = serde_json::json!(true);
        let changed_journal = format!("{changed_record}\n").into_bytes();
        let journal = journal_path(&path);

        let recovered = recover_value_with_writer(
            crate::persist::begin_config_recovery(&path),
            base,
            InstallPolicy::IfChanged,
            move |path, value| {
                safe_fs::write_private_atomic_json(path, value)?;
                safe_fs::write_private_atomic(&journal, &changed_journal)
            },
        );
        assert_eq!(recovered.volume, 73);
        assert!(crate::persist::test_journal_exists(&path));
        let records = journal_records(&path);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["op"], "replace");
        assert_eq!(records[0]["unexpected_interference"], true);
        assert!(sidecar.exists());

        let disk: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let recovered = recover_value(
            crate::persist::begin_config_recovery(&path),
            disk,
            InstallPolicy::IfChanged,
        );
        assert_eq!(recovered.volume, 73);
        let records = journal_records(&path);
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["op"], "commit");
        assert_eq!(record_order(&records[0]), original_order);
        assert!(!sidecar.exists());

        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn failed_legacy_replay_keeps_exact_record_until_successful_install() {
        let path = temp_path("legacy-retry");
        let mut base = serde_json::to_value(Config::default()).unwrap();
        base["volume"] = serde_json::json!(11);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        safe_fs::write_private_atomic_json(&path, &base).unwrap();

        let mut pending = base.clone();
        pending["volume"] = serde_json::json!(67);
        pending["unknown_legacy"] = serde_json::json!({"keep": true});
        let pending_bytes = serde_json::to_vec_pretty(&pending).unwrap();
        let sidecar = sibling(&path, ".intent.latest.json");
        safe_fs::write_private_atomic(&sidecar, &pending_bytes).unwrap();
        let record = serde_json::json!({
            "v": 1,
            "op": "replace",
            "kind": "config",
            "sidecar": sidecar.file_name().unwrap().to_str().unwrap(),
            "sha256": sha256_hex(&pending_bytes),
        });
        let journal = format!("{record}\n").into_bytes();
        safe_fs::write_private_atomic(&journal_path(&path), &journal).unwrap();

        let recovered = recover_value_with_writer(
            crate::persist::begin_config_recovery(&path),
            base.clone(),
            InstallPolicy::IfChanged,
            |_, _| Err(std::io::Error::other("injected legacy install failure")),
        );
        assert_eq!(recovered.volume, 67);
        assert_eq!(std::fs::read(journal_path(&path)).unwrap(), journal);
        assert_eq!(std::fs::read(&sidecar).unwrap(), pending_bytes);

        let recovered = recover_value(
            crate::persist::begin_config_recovery(&path),
            base,
            InstallPolicy::IfChanged,
        );
        assert_eq!(recovered.volume, 67);
        let installed: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(installed, pending);
        assert!(!journal_path(&path).exists());
        #[cfg(unix)]
        assert!(!sidecar.exists());
        #[cfg(not(unix))]
        assert_eq!(std::fs::read(&sidecar).unwrap(), pending_bytes);

        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn non_object_replay_is_neither_installed_nor_cleared() {
        let path = temp_path("invalid-root");
        let mut base = serde_json::to_value(Config::default()).unwrap();
        base["volume"] = serde_json::json!(29);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        safe_fs::write_private_atomic_json(&path, &base).unwrap();
        write_pending(&path, &serde_json::json!(["not", "a", "config"]));

        let recovered = recover_value(
            crate::persist::begin_config_recovery(&path),
            base.clone(),
            InstallPolicy::IfChanged,
        );

        assert_eq!(recovered.volume, 29);
        assert!(crate::persist::test_journal_exists(&path));
        let disk: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(disk, base);

        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
