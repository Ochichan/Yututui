use std::fmt;

use crate::api::Song;
use crate::playlists::{AddResult, Playlists};

#[derive(Debug, Clone)]
pub(crate) struct LocalPlaylistPatchRow {
    pub(crate) checkpoint_index: usize,
    pub(crate) song: Song,
}

#[derive(Debug, Clone)]
pub(crate) struct LocalPlaylistPatch {
    pub(crate) observed_revision: u64,
    pub(crate) destination_id: Option<String>,
    pub(crate) destination_name: String,
    pub(crate) rows: Vec<LocalPlaylistPatchRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LocalPlaylistRowOutcome {
    pub(crate) checkpoint_index: usize,
    pub(crate) result: AddResult,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalPlaylistWriteOutcome {
    pub(crate) destination_id: String,
    pub(crate) rows: Vec<LocalPlaylistRowOutcome>,
    pub(crate) rebased: bool,
}

pub(crate) struct LocalPlaylistApplyPlan {
    pub(crate) candidate: Playlists,
    pub(crate) outcome: LocalPlaylistWriteOutcome,
}

#[derive(Debug, Clone)]
pub(crate) enum LocalPlaylistOwnerRequest {
    Snapshot,
    Apply(LocalPlaylistPatch),
}

#[derive(Debug)]
pub(crate) enum LocalPlaylistOwnerReply {
    Snapshot(Playlists),
    Applied(LocalPlaylistWriteOutcome),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LocalPlaylistStoreError {
    message: String,
    resumable: bool,
}

impl LocalPlaylistStoreError {
    pub(crate) fn fatal(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            resumable: false,
        }
    }

    pub(crate) fn resumable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            resumable: true,
        }
    }

    pub(crate) fn is_resumable(&self) -> bool {
        self.resumable
    }
}

impl fmt::Display for LocalPlaylistStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for LocalPlaylistStoreError {}

pub(crate) fn plan_apply_local_playlist_patch(
    current: &Playlists,
    patch: &LocalPlaylistPatch,
) -> Result<LocalPlaylistApplyPlan, LocalPlaylistStoreError> {
    let mut candidate = current.clone();
    let existing_id = patch
        .destination_id
        .as_deref()
        .and_then(|id| candidate.find(id))
        .or_else(|| candidate.find(&patch.destination_name))
        .map(|playlist| playlist.id.clone());
    let destination_id = match existing_id {
        Some(id) => id,
        None => candidate.create(&patch.destination_name).ok_or_else(|| {
            LocalPlaylistStoreError::fatal(format!(
                "could not create the local playlist `{}`",
                patch.destination_name
            ))
        })?,
    };
    let results = candidate.add_many(
        &destination_id,
        patch.rows.iter().map(|row| row.song.clone()).collect(),
    );
    if results.contains(&AddResult::NotFound) {
        return Err(LocalPlaylistStoreError::fatal(format!(
            "local playlist `{}` vanished while applying its patch",
            patch.destination_name
        )));
    }
    let rows = patch
        .rows
        .iter()
        .zip(results)
        .map(|(row, result)| LocalPlaylistRowOutcome {
            checkpoint_index: row.checkpoint_index,
            result,
        })
        .collect();
    Ok(LocalPlaylistApplyPlan {
        candidate,
        outcome: LocalPlaylistWriteOutcome {
            destination_id,
            rows,
            rebased: current.revision() != patch.observed_revision,
        },
    })
}

pub(crate) trait LocalPlaylistStore: Send {
    async fn snapshot(&mut self) -> Result<Playlists, LocalPlaylistStoreError>;

    async fn apply(
        &mut self,
        patch: LocalPlaylistPatch,
    ) -> Result<LocalPlaylistWriteOutcome, LocalPlaylistStoreError>;
}

#[derive(Default)]
pub(crate) struct DiskLocalPlaylistStore;

impl LocalPlaylistStore for DiskLocalPlaylistStore {
    async fn snapshot(&mut self) -> Result<Playlists, LocalPlaylistStoreError> {
        Ok(Playlists::load())
    }

    async fn apply(
        &mut self,
        patch: LocalPlaylistPatch,
    ) -> Result<LocalPlaylistWriteOutcome, LocalPlaylistStoreError> {
        // Reload at commit time so long CLI jobs rebase onto newer playlist edits.
        let current = Playlists::load();
        let plan = plan_apply_local_playlist_patch(&current, &patch)?;
        plan.candidate.save().map_err(|error| {
            LocalPlaylistStoreError::fatal(format!("saving playlists.json: {error}"))
        })?;
        Ok(plan.outcome)
    }
}
