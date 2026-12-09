//! Read-only journal intent resolution for external readers (e.g. data export).

use std::path::{Path, PathBuf};

use super::{
    INTENT_JOURNAL_MAX_BYTES, JournalOperation, StoreKind, intent_journal_path, read_journal_state,
    sibling_path_from_record,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PendingStoreIntent {
    Committed,
    Replace {
        sidecar: PathBuf,
        sha256: String,
    },
    Delete,
    /// Journal has non-blank content with no valid record for this store.
    Unreadable,
}

/// Pure read (no lock file or repair). Callers reading a sidecar must re-resolve afterwards
/// and reject any mismatch to detect concurrent writes.
pub(crate) fn pending_store_intent(
    kind: StoreKind,
    path: &Path,
) -> std::io::Result<PendingStoreIntent> {
    let state = read_journal_state(kind, path)?;
    let Some(candidate) = state.candidate else {
        if state.committed_through.is_none() && journal_has_content(path)? {
            return Ok(PendingStoreIntent::Unreadable);
        }
        return Ok(PendingStoreIntent::Committed);
    };
    match candidate.operation {
        JournalOperation::Delete => Ok(PendingStoreIntent::Delete),
        JournalOperation::Replace { sidecar, sha256 } => {
            let sidecar = sibling_path_from_record(path, &sidecar).ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("{} journal names an invalid sidecar", kind.label()),
                )
            })?;
            Ok(PendingStoreIntent::Replace { sidecar, sha256 })
        }
    }
}

fn journal_has_content(path: &Path) -> std::io::Result<bool> {
    let Some(journal_path) = intent_journal_path(path) else {
        return Ok(false);
    };
    match crate::util::safe_fs::read_no_symlink_limited(&journal_path, INTENT_JOURNAL_MAX_BYTES) {
        Ok(bytes) => Ok(String::from_utf8_lossy(&bytes)
            .lines()
            .any(|line| !line.trim().is_empty())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}
