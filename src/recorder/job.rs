mod durable;

use std::path::PathBuf;
use std::time::Instant;

pub use durable::{AcceptedSave, RecoveryReport};

pub enum RecorderJob {
    AwaitTransition {
        transition_id: u64,
        close: Option<super::barrier::CommandBarrier>,
        open: Option<super::barrier::CommandBarrier>,
    },
    Save {
        id: u64,
        temp: PathBuf,
        temp_dir: PathBuf,
        final_dir: PathBuf,
        filename: String,
        ext: &'static str,
        title: Option<String>,
        artist: Option<String>,
        station: Option<String>,
        close_barrier: Option<super::barrier::CommandBarrier>,
        automatic: bool,
        bypass_limits: bool,
    },
    Discard {
        temp: PathBuf,
        close_barrier: Option<super::barrier::CommandBarrier>,
    },
    ProbeCapacity {
        owner_id: u64,
        temp_dir: PathBuf,
        final_dir: PathBuf,
    },
}

#[derive(Debug)]
pub enum RecorderEvent {
    TransitionResolved {
        transition_id: u64,
        close: Option<Result<(), String>>,
        open: Option<Result<(), String>>,
    },
    SaveAccepted {
        id: u64,
    },
    Saved {
        id: u64,
        final_path: PathBuf,
        recovery_owned: bool,
        /// Destination is visible but directory sync failed; retrying would duplicate the file.
        durability_warning: Option<String>,
        capacity_available: bool,
    },
    /// Post-acceptance failure; journal owns retry via startup recovery, so UI must not offer manual retry.
    SaveDeferred {
        id: u64,
        error: String,
    },
    AlreadySettled {
        id: u64,
        capacity_available: bool,
    },
    SaveFailed {
        id: u64,
        error: String,
        automatic: bool,
    },
    CapacityBlocked {
        id: u64,
        pending_count: usize,
        pending_bytes: u64,
    },
    CapacityProbed {
        owner_id: u64,
        capacity_available: bool,
    },
}

pub fn accept_save(job: RecorderJob) -> Result<AcceptedSave, RecorderEvent> {
    durable::accept(job)
}

pub fn run_accepted(save: AcceptedSave) -> RecorderEvent {
    durable::run_accepted(save)
}

pub fn recover_pending(temp_dir: &std::path::Path, final_dir: &std::path::Path) -> RecoveryReport {
    durable::recover_pending(temp_dir, final_dir)
}

pub fn run(job: RecorderJob) -> Option<RecorderEvent> {
    match job {
        RecorderJob::AwaitTransition {
            transition_id,
            close,
            open,
        } => {
            let deadline = Instant::now() + super::barrier::COMMAND_ACK_TIMEOUT;
            Some(RecorderEvent::TransitionResolved {
                transition_id,
                close: close.map(|barrier| barrier.wait_until(deadline)),
                open: open.map(|barrier| barrier.wait_until(deadline)),
            })
        }
        save @ RecorderJob::Save { .. } => Some(match accept_save(save) {
            Ok(accepted) => run_accepted(accepted),
            Err(event) => event,
        }),
        RecorderJob::Discard {
            temp,
            close_barrier,
        } => {
            if close_barrier.is_none_or(|barrier| barrier.wait().is_ok()) {
                let _ = std::fs::remove_file(temp);
            }
            None
        }
        RecorderJob::ProbeCapacity {
            owner_id,
            temp_dir,
            final_dir,
        } => Some(RecorderEvent::CapacityProbed {
            owner_id,
            capacity_available: durable::capacity_available(&temp_dir, &final_dir),
        }),
    }
}

pub(super) fn tag_file_handle(
    file: &mut std::fs::File,
    title: Option<&str>,
    artist: Option<&str>,
    album: Option<&str>,
) -> Result<(), String> {
    use lofty::config::WriteOptions;
    use lofty::file::TaggedFileExt;
    use lofty::probe::Probe;
    use lofty::tag::{Accessor, Tag, TagExt};

    use std::io::{Seek as _, SeekFrom};

    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let probe_file = file.try_clone().map_err(|e| e.to_string())?;
    let mut tagged = Probe::new(std::io::BufReader::new(probe_file))
        .guess_file_type()
        .map_err(|e| e.to_string())?
        .read()
        .map_err(|e| e.to_string())?;

    let tag_type = tagged.primary_tag_type();
    if tagged.primary_tag().is_none() {
        tagged.insert_tag(Tag::new(tag_type));
    }
    let tag = tagged
        .primary_tag_mut()
        .ok_or_else(|| "no writable tag".to_owned())?;

    if let Some(t) = title {
        tag.set_title(t.to_owned());
    }
    if let Some(a) = artist {
        tag.set_artist(a.to_owned());
    }
    if let Some(al) = album {
        tag.set_album(al.to_owned());
    }
    file.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    tag.save_to(&mut *file, WriteOptions::default())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests;
