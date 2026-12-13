use crate::local::find::{LocalFindPlaylistEntryInput, LocalFindPlaylistInput};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::{Msg, RuntimeEvent, RuntimeHandles};

impl RuntimeHandles {
    pub(super) fn cancel_local_find_queries(&self) {
        self.local_find_query_epoch.fetch_add(1, Ordering::AcqRel);
    }

    pub(super) fn dispatch_local_find_build(
        &mut self,
        generation: u64,
        index: Arc<crate::local::LocalIndex>,
        playlists: Arc<crate::playlists::Playlists>,
        revision: crate::local::find::LocalFindCorpusRevision,
        options: crate::local::find::LocalFindCorpusOptions,
    ) {
        self.cancel_local_find_queries();
        let emitter = self.background_tasks.emitter(self.worker_tx.clone());
        self.background_tasks
            .spawn_blocking("local_find_build", move || {
                let inputs = local_find_playlist_inputs(&playlists, index.tracks());
                let corpus = crate::local::find::LocalFindCorpus::build_from_index(
                    index, &inputs, revision, &options,
                );
                emitter.emit_terminal_blocking(RuntimeEvent::App(Msg::Local(
                    crate::app::LocalMsg::FindCorpusReady {
                        generation,
                        corpus: std::sync::Arc::new(corpus),
                    },
                )));
            });
    }

    pub(super) fn dispatch_local_find_query(
        &mut self,
        request_id: u64,
        generation: u64,
        corpus: std::sync::Arc<crate::local::find::LocalFindCorpus>,
        query: crate::local::find::LocalFindQuery,
        scope: crate::local::find::LocalFindScope,
        sort: crate::local::find::LocalFindSort,
    ) {
        let query_epoch = self
            .local_find_query_epoch
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        let latest_query_epoch = std::sync::Arc::clone(&self.local_find_query_epoch);
        let emitter = self.background_tasks.emitter(self.worker_tx.clone());
        self.background_tasks
            .spawn_blocking("local_find_query", move || {
                // Row/action generations advance per query; `generation` guards the corpus build.
                let Some(snapshot) =
                    corpus.search_cancellable(&query, scope, sort, request_id, || {
                        latest_query_epoch.load(Ordering::Acquire) != query_epoch
                    })
                else {
                    return;
                };
                emitter.emit_terminal_blocking(RuntimeEvent::App(Msg::Local(
                    crate::app::LocalMsg::FindResultsReady {
                        request_id,
                        generation,
                        snapshot,
                    },
                )));
            });
    }
}

fn local_find_playlist_inputs(
    playlists: &crate::playlists::Playlists,
    tracks: &[crate::local::LocalTrack],
) -> Vec<LocalFindPlaylistInput> {
    if playlists.list().is_empty() {
        return Vec::new();
    }
    let by_path: std::collections::BTreeMap<_, _> = tracks
        .iter()
        .map(|track| (track.path.as_path(), &track.id))
        .collect();
    playlists
        .list()
        .iter()
        .map(|playlist| LocalFindPlaylistInput {
            id: playlist.id.clone(),
            name: playlist.name.clone(),
            entries: playlist
                .songs
                .iter()
                .map(|song| {
                    let local_track_id = song
                        .local_path
                        .as_ref()
                        .and_then(|path| by_path.get(path.as_path()).copied())
                        .cloned();
                    let readable_local_path = song
                        .local_path
                        .as_ref()
                        .filter(|path| by_path.contains_key(path.as_path()))
                        .cloned();
                    let stable_keys = [
                        Some(song.video_id.as_str()),
                        song.yt_video_id.as_deref(),
                        song.origin_key.as_deref(),
                        song.origin_url.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .filter(|key| !key.trim().is_empty())
                    .map(str::to_owned)
                    .collect();
                    let artists = if song.artists.is_empty() {
                        if song.artist.trim().is_empty() {
                            Vec::new()
                        } else {
                            vec![song.artist.clone()]
                        }
                    } else {
                        song.artists.clone()
                    };
                    LocalFindPlaylistEntryInput {
                        local_track_id,
                        readable_local_path,
                        stable_keys,
                        isrc: song.isrc.clone(),
                        title: song.title.clone(),
                        artists,
                        album: song.album.clone(),
                        duration_ms: song.duration_secs.map(u64::from).map(|secs| secs * 1_000),
                    }
                })
                .collect(),
        })
        .collect()
}
