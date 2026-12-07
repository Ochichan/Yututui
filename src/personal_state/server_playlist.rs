//! Exact playlist snapshots derived from the canonical personal-state ledger.
//!
//! Runtime `playlists.json` intentionally remains a compatibility projection and does not carry
//! permanent entry identifiers. Server bridges must use this view so duplicate occurrences,
//! removals, and moves never fall back to title or runtime `video_id` matching.

use super::{
    PersonalStateError, PersonalStateV2, PlaylistEntryId, PlaylistId, PortableTrack, project,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalPlaylistEntry {
    pub entry_id: PlaylistEntryId,
    pub track: PortableTrack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalPlaylistSnapshot {
    pub playlist_id: PlaylistId,
    pub name: String,
    pub entries: Vec<PersonalPlaylistEntry>,
}

pub fn personal_playlist_snapshots(
    state: &PersonalStateV2,
) -> Result<Vec<PersonalPlaylistSnapshot>, PersonalStateError> {
    Ok(project(state)?
        .legacy
        .playlists
        .into_iter()
        .map(snapshot_from_legacy)
        .collect())
}

/// Resolves the compatibility playlist ID shown by the local Library back to its permanent ID.
///
/// Runtime `playlists.json` stores the projection slug in `Playlist::id`; it must not be parsed
/// as a [`PlaylistId`] because a v2 playlist's permanent ID and compatibility slug are separate.
pub fn personal_playlist_snapshot_for_runtime_id(
    state: &PersonalStateV2,
    runtime_id: &str,
) -> Result<Option<PersonalPlaylistSnapshot>, PersonalStateError> {
    Ok(project(state)?
        .legacy
        .playlists
        .into_iter()
        .find(|playlist| playlist.slug == runtime_id)
        .map(snapshot_from_legacy))
}

pub fn personal_playlist_snapshot(
    state: &PersonalStateV2,
    playlist_id: &PlaylistId,
) -> Result<Option<PersonalPlaylistSnapshot>, PersonalStateError> {
    Ok(personal_playlist_snapshots(state)?
        .into_iter()
        .find(|playlist| &playlist.playlist_id == playlist_id))
}

fn snapshot_from_legacy(playlist: super::legacy::LegacyPlaylist) -> PersonalPlaylistSnapshot {
    PersonalPlaylistSnapshot {
        playlist_id: playlist.playlist_id,
        name: playlist.name,
        entries: playlist
            .entries
            .into_iter()
            .map(|entry| PersonalPlaylistEntry {
                entry_id: entry.entry_id,
                track: entry.track,
            })
            .collect(),
    }
}
