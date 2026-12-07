use std::path::PathBuf;
use std::sync::{Arc, Barrier};

use super::durable;
use super::*;

mod path_identity;

fn temp_dir(name: &str) -> PathBuf {
    let mut bytes = [0u8; 8];
    getrandom::fill(&mut bytes).unwrap();
    let suffix = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    std::env::temp_dir().join(format!(
        "yututui-recorder-job-{name}-{}-{suffix}",
        std::process::id()
    ))
}

fn save_job(id: u64, temp: PathBuf, final_dir: PathBuf, filename: &str) -> RecorderJob {
    let temp_dir = temp
        .parent()
        .expect("test recording source has a temp parent")
        .to_path_buf();
    RecorderJob::Save {
        id,
        temp,
        temp_dir,
        final_dir,
        filename: filename.to_owned(),
        ext: "mkv",
        title: Some(format!("Title {id}")),
        artist: Some("Artist".to_owned()),
        station: Some("Station".to_owned()),
        close_barrier: None,
        automatic: false,
        bypass_limits: false,
    }
}

fn automatic(job: RecorderJob) -> RecorderJob {
    match job {
        RecorderJob::Save {
            id,
            temp,
            temp_dir,
            final_dir,
            filename,
            ext,
            title,
            artist,
            station,
            close_barrier,
            bypass_limits,
            ..
        } => RecorderJob::Save {
            id,
            temp,
            temp_dir,
            final_dir,
            filename,
            ext,
            title,
            artist,
            station,
            close_barrier,
            automatic: true,
            bypass_limits,
        },
        RecorderJob::Discard { .. }
        | RecorderJob::AwaitTransition { .. }
        | RecorderJob::ProbeCapacity { .. } => {
            unreachable!("test helper expects Save")
        }
    }
}

fn bypass_limits(job: RecorderJob) -> RecorderJob {
    match automatic(job) {
        RecorderJob::Save {
            id,
            temp,
            temp_dir,
            final_dir,
            filename,
            ext,
            title,
            artist,
            station,
            close_barrier,
            automatic,
            ..
        } => RecorderJob::Save {
            id,
            temp,
            temp_dir,
            final_dir,
            filename,
            ext,
            title,
            artist,
            station,
            close_barrier,
            automatic,
            bypass_limits: true,
        },
        _ => unreachable!("test helper expects Save"),
    }
}

fn with_temp_root(job: RecorderJob, temp_root: PathBuf) -> RecorderJob {
    match job {
        RecorderJob::Save {
            id,
            temp,
            final_dir,
            filename,
            ext,
            title,
            artist,
            station,
            close_barrier,
            automatic,
            bypass_limits,
            ..
        } => RecorderJob::Save {
            id,
            temp,
            temp_dir: temp_root,
            final_dir,
            filename,
            ext,
            title,
            artist,
            station,
            close_barrier,
            automatic,
            bypass_limits,
        },
        RecorderJob::Discard { .. }
        | RecorderJob::AwaitTransition { .. }
        | RecorderJob::ProbeCapacity { .. } => {
            unreachable!("test helper expects Save")
        }
    }
}

fn saved_path(event: RecorderEvent) -> PathBuf {
    match event {
        RecorderEvent::Saved {
            final_path,
            durability_warning: None,
            ..
        } => final_path,
        RecorderEvent::Saved {
            durability_warning: Some(warning),
            ..
        } => panic!("unexpected durability warning: {warning}"),
        RecorderEvent::AlreadySettled { id, .. } => {
            panic!("unexpected peer settlement for recording {id}")
        }
        RecorderEvent::SaveDeferred { error, .. } => panic!("unexpected deferral: {error}"),
        RecorderEvent::SaveFailed { error, .. } => panic!("unexpected failure: {error}"),
        RecorderEvent::CapacityBlocked { .. } => panic!("unexpected spool capacity block"),
        RecorderEvent::SaveAccepted { .. } | RecorderEvent::CapacityProbed { .. } => {
            panic!("unexpected recorder control event")
        }
        RecorderEvent::TransitionResolved { .. } => panic!("unexpected transition outcome"),
    }
}

#[test]
fn config_change_preserves_recovered_old_destination_nested_in_temp() {
    let dir = temp_dir("nested-destination-change");
    let temp_dir = dir.join("temp");
    let old_final_dir = temp_dir.join("saved");
    let new_final_dir = dir.join("new-final");
    let source = temp_dir.join("accepted.mkv");
    let ordinary = temp_dir.join("ordinary.mkv");
    std::fs::create_dir_all(&temp_dir).unwrap();
    std::fs::write(&source, b"nested destination survives cleanup").unwrap();
    std::fs::write(&ordinary, b"ordinary stale temp").unwrap();

    let accepted = accept_save(save_job(
        27,
        source.clone(),
        old_final_dir.clone(),
        "Nested",
    ))
    .unwrap();
    drop(accepted);

    let report = recover_pending(&temp_dir, &new_final_dir);
    assert_eq!(report.recovered, 1, "warnings: {:?}", report.warnings);
    assert_eq!(report.pending, 0, "warnings: {:?}", report.warnings);
    assert_eq!(
        std::fs::read(old_final_dir.join("Nested.mkv")).unwrap(),
        b"nested destination survives cleanup"
    );
    assert!(!new_final_dir.join("Nested.mkv").exists());
    assert!(!source.exists());
    assert!(!ordinary.exists());
    assert!(crate::recorder::ownership::stable_root(&temp_dir).exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn two_contenders_for_exact_intent_commit_once_and_stale_owner_stops() {
    let dir = temp_dir("exact-contenders");
    let temp_dir = dir.join("temp");
    let final_dir = dir.join("final");
    let source = temp_dir.join("accepted.mkv");
    std::fs::create_dir_all(&temp_dir).unwrap();
    std::fs::write(&source, b"one accepted intent").unwrap();

    let first = accept_save(save_job(25, source, final_dir.clone(), "Once")).unwrap();
    let second = durable::duplicate_accepted(&first).unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let mut contenders = Vec::new();
    for accepted in [first, second] {
        let barrier = Arc::clone(&barrier);
        contenders.push(std::thread::spawn(move || {
            barrier.wait();
            run_accepted(accepted)
        }));
    }
    let events = contenders
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect::<Vec<_>>();

    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, RecorderEvent::Saved { .. }))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, RecorderEvent::AlreadySettled { id: 25, .. }))
            .count(),
        1
    );
    assert_eq!(
        std::fs::read(final_dir.join("Once.mkv")).unwrap(),
        b"one accepted intent"
    );
    assert!(!final_dir.join("Once (2).mkv").exists());
    assert_eq!(
        std::fs::read_dir(crate::recorder::ownership::pending_dir(&temp_dir))
            .unwrap()
            .count(),
        0
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn legacy_schema_one_destination_is_untrusted_and_recovered_without_clobbering() {
    #[derive(serde::Deserialize)]
    struct LegacyProjection {
        schema: u8,
        token: String,
        destination: Option<PathBuf>,
    }

    let dir = temp_dir("legacy-journal");
    let temp_dir = dir.join("temp");
    let final_dir = dir.join("final");
    let temp = temp_dir.join("legacy.mkv");
    std::fs::create_dir_all(&temp_dir).unwrap();
    std::fs::write(&temp, b"legacy accepted recording").unwrap();

    let mut accepted = accept_save(save_job(20, temp, final_dir.clone(), "Legacy")).unwrap();
    let legacy_destination = durable::inject_legacy_destination(&mut accepted).unwrap();
    let legacy: LegacyProjection =
        serde_json::from_value(durable::journal_json(&accepted).unwrap()).unwrap();
    assert_eq!(legacy.schema, 1);
    assert_eq!(legacy.token.len(), 32);
    assert_eq!(
        legacy.destination.as_deref(),
        Some(legacy_destination.as_path())
    );
    std::fs::write(&legacy_destination, b"unrelated external file").unwrap();
    drop(accepted);

    let report = recover_pending(&temp_dir, &final_dir);
    assert_eq!(report.recovered, 0, "warnings: {:?}", report.warnings);
    assert_eq!(report.pending, 1, "warnings: {:?}", report.warnings);
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("lacks kernel identities")),
        "{:?}",
        report.warnings
    );
    assert_eq!(
        std::fs::read(&legacy_destination).unwrap(),
        b"unrelated external file"
    );
    assert!(!final_dir.join("Legacy (2).mkv").exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn read_dir_entry_error_aborts_all_ordinary_temp_cleanup() {
    let dir = temp_dir("entry-error");
    let temp_dir = dir.join("temp");
    let final_dir = dir.join("final");
    let ordinary = temp_dir.join("ordinary.mkv");
    std::fs::create_dir_all(&temp_dir).unwrap();
    std::fs::write(&ordinary, b"must survive ambiguous enumeration").unwrap();

    let report = durable::cleanup_with_injected_journal_entry_error(&temp_dir, &final_dir);
    assert_eq!(report.discarded_temps, 0);
    assert!(report.admission_uncertain);
    assert!(report.capacity_blocked());
    assert!(ordinary.exists());
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("injected read_dir entry failure"))
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn zero_byte_closed_source_is_retry_safe_and_never_journaled() {
    let dir = temp_dir("empty-source");
    let temp_root = dir.join("temp");
    let final_dir = dir.join("final");
    let source = temp_root.join("empty.mkv");
    std::fs::create_dir_all(&temp_root).unwrap();
    std::fs::write(&source, []).unwrap();

    let event = run(save_job(69, source.clone(), final_dir.clone(), "Empty")).unwrap();
    assert!(matches!(
        event,
        RecorderEvent::SaveFailed {
            id: 69,
            automatic: false,
            ..
        }
    ));
    assert!(source.exists());
    let report = recover_pending(&temp_root, &final_dir);
    assert_eq!(report.pending, 0);
    assert_eq!(report.recovered, 0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn automatic_spool_enforces_count_and_byte_limits_then_frees_capacity() {
    let dir = temp_dir("spool-limits");
    let temp_root = dir.join("temp");
    let final_dir = dir.join("final");
    std::fs::create_dir_all(&temp_root).unwrap();
    let first_source = temp_root.join("first.mkv");
    let second_source = temp_root.join("second.mkv");
    std::fs::write(&first_source, b"1234").unwrap();
    std::fs::write(&second_source, b"5678").unwrap();

    let first = durable::accept_with_limits(
        automatic(save_job(80, first_source, final_dir.clone(), "First")),
        1,
        6,
    )
    .unwrap();
    let blocked = match durable::accept_with_limits(
        automatic(save_job(
            81,
            second_source.clone(),
            final_dir.clone(),
            "Second",
        )),
        1,
        6,
    ) {
        Err(event) => event,
        Ok(_) => panic!("second automatic save must exceed both test ceilings"),
    };
    assert!(matches!(
        blocked,
        RecorderEvent::CapacityBlocked {
            id: 81,
            pending_count: 2,
            pending_bytes: 8
        }
    ));
    assert!(second_source.exists());

    assert!(matches!(run_accepted(first), RecorderEvent::Saved { .. }));
    let next = durable::accept_with_limits(
        automatic(save_job(81, second_source, final_dir, "Second")),
        1,
        6,
    );
    assert!(next.is_ok(), "settlement must free spool admission");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn unpublished_shutdown_save_is_quarantined_on_next_startup() {
    let dir = temp_dir("shutdown-unpublished-quarantine");
    let temp_root = dir.join("recordings");
    let final_dir = dir.join("final");
    let mut owner = crate::recorder::RecorderState {
        temp_dir: temp_root.clone(),
        ..Default::default()
    };
    owner.ensure_owner_active().unwrap();
    let (_, source) = owner.next_temp("mkv");
    std::fs::write(&source, b"must survive journal ENOSPC").unwrap();

    let result = durable::accept_with_unpublished_would_block(bypass_limits(with_temp_root(
        save_job(83, source.clone(), final_dir.clone(), "Quarantine"),
        temp_root.clone(),
    )));
    assert!(matches!(
        result,
        Err(RecorderEvent::SaveFailed { id: 83, .. })
    ));
    drop(owner);

    let report = recover_pending(&temp_root, &final_dir);
    assert!(
        source.exists(),
        "unjournaled source must survive stale cleanup"
    );
    assert!(report.admission_uncertain);
    assert!(report.capacity_blocked());
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains(&source.display().to_string()))
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn atomic_journal_temporaries_are_reaped_but_busy_targets_are_preserved() {
    let dir = temp_dir("journal-temp-cleanup");
    let temp_root = dir.join("recordings");
    let final_dir = dir.join("final");
    let pending = crate::recorder::ownership::pending_dir_for_test(&temp_root);
    std::fs::create_dir_all(&pending).unwrap();

    let mut abandoned = Vec::new();
    for index in 0..24u64 {
        let path = pending.join(format!(".{:032x}.json.tmp.999.{index:016x}", index + 1));
        std::fs::write(&path, b"cutoff").unwrap();
        abandoned.push(path);
    }
    let report = durable::cleanup_atomic_temps_for_test(&temp_root, &final_dir);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(abandoned.iter().all(|path| !path.exists()));

    let source = temp_root.join("busy.mkv");
    std::fs::create_dir_all(&temp_root).unwrap();
    std::fs::write(&source, b"busy journal bytes").unwrap();
    let accepted = accept_save(save_job(84, source, final_dir.clone(), "Busy")).unwrap();
    let journal = durable::journal_path(&accepted);
    let busy_temp = journal.with_file_name(format!(
        ".{}.tmp.999.0123456789abcdef",
        journal.file_name().unwrap().to_string_lossy()
    ));
    std::fs::write(&busy_temp, b"active rewrite").unwrap();
    let save_lock = durable::hold_save_lock_for_test(&final_dir).unwrap();
    let report = durable::cleanup_atomic_temps_for_test(&temp_root, &final_dir);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(
        busy_temp.exists(),
        "busy worker temporary must remain fenced"
    );
    drop(save_lock);
    durable::cleanup_atomic_temps_for_test(&temp_root, &final_dir);
    assert!(!busy_temp.exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn new_layout_recovery_waits_for_live_owner_then_uses_original_destination() {
    let dir = temp_dir("new-layout-config-change");
    let temp_root = dir.join("recordings");
    let old_final = dir.join("old-final");
    let new_final = dir.join("new-final");
    let mut owner = crate::recorder::RecorderState {
        temp_dir: temp_root.clone(),
        ..Default::default()
    };
    owner.ensure_owner_active().unwrap();
    let (_, source) = owner.next_temp("mkv");
    std::fs::write(&source, b"stable owner source").unwrap();
    let accepted = accept_save(with_temp_root(
        save_job(90, source, old_final.clone(), "Stable"),
        temp_root.clone(),
    ))
    .unwrap();
    drop(accepted);

    let live_report = recover_pending(&temp_root, &new_final);
    assert_eq!(live_report.recovered, 0);
    assert_eq!(live_report.pending, 1);
    assert!(!old_final.join("Stable.mkv").exists());
    drop(owner);

    let recovered = recover_pending(&temp_root, &new_final);
    assert_eq!(recovered.recovered, 1, "{:?}", recovered.warnings);
    assert_eq!(
        std::fs::read(old_final.join("Stable.mkv")).unwrap(),
        b"stable owner source"
    );
    assert!(!new_final.join("Stable.mkv").exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn visible_journal_with_two_sync_failures_is_deferred_and_recovers_once() {
    let dir = temp_dir("double-sync-failure");
    let temp_root = dir.join("temp");
    let final_dir = dir.join("final");
    let source = temp_root.join("source.mkv");
    std::fs::create_dir_all(&temp_root).unwrap();
    std::fs::write(&source, b"ambiguous durable publication").unwrap();

    let (result, trace) =
        durable::accept_with_double_sync_fault(save_job(91, source, final_dir.clone(), "Twice"));
    assert_eq!(trace, ["journal_visible", "parent_resync_failed"]);
    assert!(matches!(
        result,
        Err(RecorderEvent::SaveDeferred { id: 91, .. })
    ));
    let report = recover_pending(&temp_root, &final_dir);
    assert_eq!(report.recovered, 1, "{:?}", report.warnings);
    assert_eq!(
        std::fs::read(final_dir.join("Twice.mkv")).unwrap(),
        b"ambiguous durable publication"
    );
    let second = recover_pending(&temp_root, &final_dir);
    assert_eq!(second.recovered, 0);
    assert!(!final_dir.join("Twice (2).mkv").exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn tag_write_failure_does_not_fail_the_audio_save() {
    let dir = temp_dir("tag-failure");
    let temp = dir.join("temp").join("rec-1.mp3");
    let final_dir = dir.join("final");
    std::fs::create_dir_all(temp.parent().unwrap()).unwrap();
    std::fs::write(&temp, b"not actually audio").unwrap();

    let event = run(RecorderJob::Save {
        id: 10,
        temp: temp.clone(),
        temp_dir: temp.parent().unwrap().to_path_buf(),
        final_dir: final_dir.clone(),
        filename: "Tagged".to_owned(),
        ext: "mp3",
        title: Some("Title".to_owned()),
        artist: Some("Artist".to_owned()),
        station: Some("Station".to_owned()),
        close_barrier: None,
        automatic: false,
        bypass_limits: false,
    })
    .unwrap();
    let path = saved_path(event);
    assert_eq!(path, final_dir.join("Tagged.mp3"));
    assert_eq!(std::fs::read(path).unwrap(), b"not actually audio");
    let _ = std::fs::remove_dir_all(dir);
}
