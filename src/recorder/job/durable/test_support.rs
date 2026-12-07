use super::*;

pub(in crate::recorder::job) fn cleanup_with_injected_journal_entry_error(
    temp_dir: &Path,
    final_dir: &Path,
) -> RecoveryReport {
    let mut report = RecoveryReport::default();
    let entries = vec![
        Ok(registry_journal_dir(temp_dir).join("valid.json")),
        Err(io::Error::other("injected read_dir entry failure")),
    ];
    let paths = collect_journal_paths(entries);
    if let Some(preserve) = pending_sources_from_paths(paths, &mut report) {
        cleanup_ordinary_temps(temp_dir, final_dir, &preserve, &HashSet::new(), &mut report);
    }
    report
}

pub(in crate::recorder::job) fn journal_json(save: &AcceptedSave) -> io::Result<serde_json::Value> {
    serde_json::to_value(load_journal(&save.journal_path)?).map_err(io::Error::other)
}

pub(in crate::recorder::job) fn journal_path(save: &AcceptedSave) -> PathBuf {
    save.journal_path.clone()
}

pub(in crate::recorder::job) fn cleanup_atomic_temps_for_test(
    temp_dir: &Path,
    final_dir: &Path,
) -> RecoveryReport {
    let _publication = ownership::acquire_publication_lock(temp_dir).unwrap();
    let mut report = RecoveryReport::default();
    cleanup_atomic_journal_temps(temp_dir, final_dir, &mut report);
    report
}

pub(in crate::recorder::job) fn hold_save_lock_for_test(
    final_dir: &Path,
) -> io::Result<safe_fs::AdvisoryFileLock> {
    safe_fs::ensure_private_dir(&work_dir(final_dir))?;
    let parent = pin_private_absolute_dir(&work_dir(final_dir), None)?;
    parent
        .try_lock_child(std::ffi::OsStr::new(SAVE_LOCK_NAME), None, true)?
        .map(|(lock, _)| lock)
        .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "save lock is already held"))
}

pub(in crate::recorder::job) fn duplicate_accepted(
    save: &AcceptedSave,
) -> io::Result<AcceptedSave> {
    Ok(AcceptedSave {
        journal_path: save.journal_path.clone(),
        intent: load_journal(&save.journal_path)?,
        temp_root: save.temp_root.clone(),
        close_barrier: save.close_barrier.clone(),
    })
}

pub(in crate::recorder::job) fn accept_with_unpublished_would_block(
    job: RecorderJob,
) -> Result<AcceptedSave, RecorderEvent> {
    accept_with_writer(job, |_, _| {
        Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "injected failure before journal publication",
        ))
    })
}

pub(in crate::recorder::job) fn accept_with_partial_initial_journal(
    job: RecorderJob,
) -> Result<AcceptedSave, RecorderEvent> {
    accept_with_writer(job, |path, intent| {
        let parent = pin_private_absolute_dir(
            path.parent().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "recording journal has no parent",
                )
            })?,
            intent.journal_parent_identity,
        )?;
        let mut journal = parent.create_new(path.file_name().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "recording journal has no basename",
            )
        })?)?;
        intent.journal_identity = Some(journal.identity());
        journal.file_mut()?.write_all(b"{\"schema\":1,")?;
        journal.sync_durable()?;
        Err(io::Error::new(
            io::ErrorKind::StorageFull,
            "injected disk-full during the first journal record",
        ))
    })
}

pub(in crate::recorder::job) fn accept_with_partial_initial_journal_cleanup_swap(
    job: RecorderJob,
) -> (
    Result<AcceptedSave, RecorderEvent>,
    io::Result<(PathBuf, PathBuf)>,
) {
    let mut swapped = None;
    let result = accept_with_writer(job, |path, intent| {
        let parent = pin_private_absolute_dir(
            path.parent().ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "recording journal has no parent",
                )
            })?,
            intent.journal_parent_identity,
        )?;
        let mut journal = parent.create_new(path.file_name().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "recording journal has no basename",
            )
        })?)?;
        intent.journal_identity = Some(journal.identity());
        journal.file_mut()?.write_all(b"{\"schema\":1,")?;
        journal.sync_durable()?;
        drop(journal);

        let owned = path.with_file_name(format!(
            ".{}.owned-generation",
            path.file_name().unwrap().to_string_lossy()
        ));
        std::fs::rename(path, &owned)?;
        std::fs::write(path, b"foreign invalid replacement")?;
        safe_fs::sync_parent_dir(path)?;
        swapped = Some((owned, path.to_path_buf()));
        Err(io::Error::new(
            io::ErrorKind::StorageFull,
            "injected disk-full with cleanup generation swap",
        ))
    });
    (
        result,
        swapped.ok_or_else(|| io::Error::other("cleanup swap hook was not reached")),
    )
}

pub(in crate::recorder::job) fn accept_with_double_sync_fault(
    job: RecorderJob,
) -> (Result<AcceptedSave, RecorderEvent>, Vec<&'static str>) {
    use std::sync::{Arc, Mutex};

    let trace = Arc::new(Mutex::new(Vec::new()));
    let write_trace = Arc::clone(&trace);
    let sync_trace = Arc::clone(&trace);
    let result = accept_with_writer_and_limits(
        job,
        move |path, intent| {
            create_journal(path, intent)?;
            write_trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push("journal_visible");
            Err(io::Error::new(
                io::ErrorKind::StorageFull,
                "injected first parent sync failure",
            ))
        },
        move |_| {
            sync_trace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push("parent_resync_failed");
            Err(io::Error::new(
                io::ErrorKind::StorageFull,
                "injected second parent sync failure",
            ))
        },
        safe_fs::ensure_dir_durable,
        |file| file.sync_all(),
        MAX_PENDING_SAVES,
        MAX_PENDING_SOURCE_BYTES,
    );
    let trace = Arc::try_unwrap(trace)
        .expect("fault trace closures released")
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    (result, trace)
}

pub(in crate::recorder::job) fn accept_with_limits(
    job: RecorderJob,
    max_count: usize,
    max_bytes: u64,
) -> Result<AcceptedSave, RecorderEvent> {
    accept_with_writer_and_limits(
        job,
        create_journal,
        safe_fs::sync_parent_dir,
        safe_fs::ensure_dir_durable,
        |file| file.sync_all(),
        max_count,
        max_bytes,
    )
}

pub(in crate::recorder::job) fn inject_ready_stage_before_commit(
    save: &mut AcceptedSave,
) -> io::Result<PathBuf> {
    let _lock = acquire_save_lock(&save.intent)?;
    let destination = select_destination(save)?;
    let work_parent = pin_private_absolute_dir(
        &work_dir(&save.intent.final_dir),
        save.intent.work_parent_identity,
    )?;
    let stage = prepare_or_reuse_stage(save, &work_parent)?;
    save.intent.commit_identity = Some(file_identity_handle(stage.generation.file()?)?);
    write_journal(&save.journal_path, &save.intent)?;
    Ok(destination)
}

pub(in crate::recorder::job) fn inject_legacy_destination(
    save: &mut AcceptedSave,
) -> io::Result<PathBuf> {
    let _lock = acquire_save_lock(&save.intent)?;
    let destination = select_destination(save)?;
    let mut value = serde_json::to_value(&save.intent).map_err(io::Error::other)?;
    let object = value
        .as_object_mut()
        .expect("SaveIntent serializes as an object");
    for field in [
        "commit_identity",
        "source_parent_identity",
        "source_identity",
        "final_parent_identity",
        "work_parent_identity",
        "save_lock_identity",
        "journal_parent_identity",
        "journal_identity",
        "stage_identity",
        "destination_identity",
        "settled",
        "collision_reselected",
    ] {
        object.remove(field);
    }
    let journal_parent = pin_private_absolute_dir(
        save.journal_path.parent().unwrap(),
        save.intent.journal_parent_identity,
    )?;
    let mut journal = journal_parent.open_existing_child(
        save.journal_path.file_name().unwrap(),
        save.intent.journal_identity.unwrap(),
    )?;
    let mut bytes = serde_json::to_vec(&value).map_err(io::Error::other)?;
    bytes.push(b'\n');
    let file = journal.file_mut()?;
    file.set_len(0)?;
    file.seek(SeekFrom::Start(0))?;
    file.write_all(&bytes)?;
    journal.sync_durable()?;
    Ok(destination)
}

#[derive(Clone, Copy)]
pub(in crate::recorder::job) enum CleanupSwap {
    Source,
    Stage,
    Journal,
}

pub(in crate::recorder::job) fn run_with_cleanup_name_swap(
    mut save: AcceptedSave,
    swap: CleanupSwap,
) -> io::Result<(RecorderEvent, PathBuf, PathBuf)> {
    if matches!(swap, CleanupSwap::Stage) {
        let _destination = inject_ready_stage_before_commit(&mut save)?;
        let (owned, replacement) = swap_generation_name(&stage_path(&save.intent))?;
        return Ok((run_accepted(save), owned, replacement));
    }
    let mut swapped = None;
    let result = execute_with_cleanup_hook(&mut save, |accepted| {
        if swapped.is_some() {
            return Ok(());
        }
        let path = match swap {
            CleanupSwap::Source => accepted.intent.source.clone(),
            CleanupSwap::Journal => accepted.journal_path.clone(),
            CleanupSwap::Stage => unreachable!("stage swaps happen before promotion"),
        };
        swapped = Some(swap_generation_name(&path)?);
        Ok(())
    });
    let event = match result {
        Ok(ExecuteOutcome::Committed(final_path, warning)) => RecorderEvent::Saved {
            id: save.intent.id,
            final_path,
            recovery_owned: warning.is_some(),
            durability_warning: warning,
            capacity_available: spool_has_capacity(&save),
        },
        Ok(ExecuteOutcome::AlreadySettled) => RecorderEvent::AlreadySettled {
            id: save.intent.id,
            capacity_available: spool_has_capacity(&save),
        },
        Err(error) => RecorderEvent::SaveDeferred {
            id: save.intent.id,
            error: sanitize_error_text(error.to_string()),
        },
    };
    let (owned, replacement) =
        swapped.ok_or_else(|| io::Error::other("cleanup hook not reached"))?;
    Ok((event, owned, replacement))
}

fn swap_generation_name(path: &Path) -> io::Result<(PathBuf, PathBuf)> {
    let owned = path.with_file_name(format!(
        ".{}.owned-generation",
        path.file_name().unwrap().to_string_lossy()
    ));
    std::fs::rename(path, &owned)?;
    let mut foreign = OpenOptions::new().write(true).create_new(true).open(path)?;
    foreign.write_all(b"foreign replacement")?;
    foreign.sync_all()?;
    safe_fs::sync_parent_dir(path)?;
    Ok((owned, path.to_path_buf()))
}
