//! Mergeable, portable personal and recommendation state.
//!
//! The v2 ledger is the synchronization source of truth. Existing runtime stores remain
//! projections so the playback and recommendation paths do not depend on a network backend.

mod compaction;
mod coordinator;
mod import;
pub(crate) mod legacy;
mod model;
mod reducer;
mod server_playlist;
mod server_rating;
mod transaction;

pub(crate) use compaction::operation_survives_checkpoint;
pub use compaction::{
    EngagementCompactionPlan, engagement_compaction_leader, plan_engagement_compaction,
};
pub use coordinator::{
    ExternalOperationInput, append_external_operation, append_external_operation_as,
    append_external_operations, append_external_operations_as, append_listening,
    append_operation_as, external_operation_envelope_id, listening_device_id, reconcile_runtime_as,
};
pub(crate) use coordinator::{append_rebased_operation_as, reconcile_runtime};
pub(crate) use import::validate_join_import_extension;
pub use import::{ImportPlan, ImportSummary, plan_import, plan_join_import};
pub use legacy::{LegacyProjection, legacy_state};
#[cfg(test)]
pub(crate) use model::derive_device_registry;
pub(crate) use model::refresh_device_registry;
pub use model::{
    CausalStamp, CompactionCheckpoint, CompactionLeaderAuthorization, DeviceId,
    DevicePublicIdentity, DeviceRecord, DeviceRegistry, Dot, EngagementKind, Operation,
    OperationEnvelope, OperationOrigin, PERSONAL_STATE_KIND,
    PERSONAL_STATE_LISTENING_SCHEMA_VERSION, PERSONAL_STATE_SCHEMA_VERSION, PersonalStateError,
    PersonalStateMetadata, PersonalStateV2, PlaylistEntryId, PlaylistId, PortableTrack,
    PortableTrackKey, Rating, VersionVector,
};
pub(crate) use reducer::runtime_fingerprint;
pub use reducer::{MergeSummary, PersonalProjection, merge, project};
pub use server_playlist::{
    PersonalPlaylistEntry, PersonalPlaylistSnapshot, personal_playlist_snapshot,
    personal_playlist_snapshot_for_runtime_id, personal_playlist_snapshots,
};
pub use server_rating::{OpenSubsonicRatingWinner, open_subsonic_rating_winners};
pub use transaction::{PersonalStateCommit, PersonalStatePaths, recover_pending_transactions};
pub(crate) use transaction::{load_ledger, load_ledger_read_only, load_ledger_with_projection};

#[cfg(test)]
mod import_tests;
#[cfg(test)]
mod tests;
