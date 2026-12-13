use crate::local::find::{LocalFindPlaylistEntryInput, LocalFindPlaylistInput};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use super::{Msg, RuntimeEvent, RuntimeHandles, RuntimeSender, RuntimeTaskSet};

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
        self.background_tasks.spawn_find_build(
            self.worker_tx.clone(),
            generation,
            index,
            playlists,
            revision,
            options,
        );
    }

    pub(super) fn dispatch_local_find_query(
        &mut self,
        request_id: u64,
        generation: u64,
        corpus: Arc<crate::local::find::LocalFindCorpus>,
        query: crate::local::find::LocalFindQuery,
        scope: crate::local::find::LocalFindScope,
        sort: crate::local::find::LocalFindSort,
    ) {
        let query_epoch = self
            .local_find_query_epoch
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        let latest_query_epoch = Arc::clone(&self.local_find_query_epoch);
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

impl RuntimeTaskSet {
    fn spawn_find_build(
        &mut self,
        sender: RuntimeSender,
        generation: u64,
        index: Arc<crate::local::LocalIndex>,
        playlists: Arc<crate::playlists::Playlists>,
        revision: crate::local::find::LocalFindCorpusRevision,
        options: crate::local::find::LocalFindCorpusOptions,
    ) {
        let emitter = self.emitter(sender);
        self.spawn_blocking("local_find_build", move || {
            let inputs = local_find_playlist_inputs(playlists, index.tracks());
            let corpus = crate::local::find::LocalFindCorpus::build_from_index(
                index, &inputs, revision, &options,
            );
            drop(inputs);
            emitter.emit_terminal_blocking(RuntimeEvent::App(Msg::Local(
                crate::app::LocalMsg::FindCorpusReady {
                    generation,
                    corpus: Arc::new(corpus),
                },
            )));
        });
    }
}

fn local_find_playlist_inputs(
    playlists: Arc<crate::playlists::Playlists>,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::find::{LocalFindCorpusRevision, LocalFindHitId};
    use crate::local::{LocalIndex, LocalTrack};
    use crate::playlists::{Playlist, Playlists};

    fn fixture(count: usize, playlist_count: usize) -> (Arc<LocalIndex>, Arc<Playlists>) {
        let tracks: Vec<_> = (0..count)
            .map(|i| {
                LocalTrack::untagged(format!("/virtual/library/song-{i:05}.wav").into(), 1234, 42)
            })
            .collect();
        let playlists = (0..playlist_count)
            .map(|i| Playlist {
                id: format!("playlist-{i}"),
                name: format!("List {i}"),
                songs: tracks
                    .iter()
                    .cycle()
                    .skip(i * 500)
                    .take(count.min(500))
                    .map(LocalTrack::to_song)
                    .collect(),
            })
            .collect();
        (
            Arc::new(LocalIndex {
                tracks,
                ..Default::default()
            }),
            Arc::new(Playlists {
                playlists,
                ..Default::default()
            }),
        )
    }

    #[test]
    fn projection_releases_the_playlist_store_and_owns_its_inputs() {
        let (index, mut playlists) = fixture(3, 1);
        let inputs = local_find_playlist_inputs(Arc::clone(&playlists), index.tracks());
        Arc::get_mut(&mut playlists)
            .expect("projection must release the store before indexing")
            .playlists
            .clear();
        let entry = &inputs[0].entries[1];
        assert_eq!(entry.local_track_id.as_ref(), Some(&index.tracks[1].id));
        assert_eq!(
            entry.readable_local_path.as_ref(),
            Some(&index.tracks[1].path)
        );
    }

    #[tokio::test]
    #[ignore = "manual Local Find worker dispatch to corpus-ready timing with populated playlists"]
    async fn measure_find_build_with_playlists() {
        let (index, playlists) = fixture(50_000, 20);
        let (tx, mut rx) = crate::runtime::channel(crate::util::backpressure::OWNER_EVENT_QUEUE);
        let mut tasks = RuntimeTaskSet::new();
        let revision = LocalFindCorpusRevision {
            index: 1,
            playlists: 1,
            ..Default::default()
        };
        let start = std::time::Instant::now();
        tasks.spawn_find_build(
            tx,
            7,
            Arc::clone(&index),
            Arc::clone(&playlists),
            revision,
            Default::default(),
        );
        let dispatched = start.elapsed();
        let Some(RuntimeEvent::App(Msg::Local(crate::app::LocalMsg::FindCorpusReady {
            generation,
            corpus,
        }))) = rx.recv().await
        else {
            panic!("missing corpus");
        };
        let ready = start.elapsed();
        assert_eq!(generation, 7);
        assert_eq!(corpus.revision(), revision);
        assert_eq!(corpus.track_count(), 50_000);
        for playlist in playlists.list() {
            let members = corpus
                .mix_for_hit(&LocalFindHitId::Playlist(playlist.id.clone()))
                .unwrap();
            assert_eq!(members.len(), 500);
        }
        eprintln!(
            "[local-find-worker] tracks=50000 playlists=20 entries=10000 dispatch={dispatched:?} ready={ready:?}"
        );
    }
}
