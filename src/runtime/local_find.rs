use crate::local::find::{LocalFindPlaylistEntryInput, LocalFindPlaylistInput};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::{Msg, RuntimeEvent, RuntimeHandles, RuntimeSender, RuntimeTaskSet};

impl RuntimeHandles {
    pub(super) fn cancel_local_find_queries(&self) {
        self.local_find_queries.cancel();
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
        self.local_find_queries.submit(
            &mut self.background_tasks,
            &self.worker_tx,
            FindQuery {
                request_id,
                generation,
                corpus,
                query,
                scope,
                sort,
            },
        );
    }
}

struct FindQuery {
    request_id: u64,
    generation: u64,
    corpus: Arc<crate::local::find::LocalFindCorpus>,
    query: crate::local::find::LocalFindQuery,
    scope: crate::local::find::LocalFindScope,
    sort: crate::local::find::LocalFindSort,
}

#[derive(Default)]
struct QueryState {
    running: bool,
    pending: Option<FindQuery>,
}

#[cfg(test)]
#[derive(Debug, PartialEq)]
enum QueryCheckpoint {
    Poll(u64),
    Idle,
}

#[derive(Default)]
pub(super) struct FindQueries {
    #[cfg(test)]
    checkpoint: Option<Box<dyn Fn(QueryCheckpoint) + Send + Sync>>,
    epoch: AtomicU64,
    state: Mutex<QueryState>,
}

impl FindQueries {
    fn cancel(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.epoch.fetch_add(1, Ordering::AcqRel);
        state.pending = None;
    }

    fn submit(self: &Arc<Self>, tasks: &mut RuntimeTaskSet, tx: &RuntimeSender, query: FindQuery) {
        if !tasks.is_open() {
            return;
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.epoch.fetch_add(1, Ordering::AcqRel);
        state.pending = Some(query);
        if state.running {
            return;
        }
        let queries = Arc::clone(self);
        let emitter = tasks.emitter(tx.clone());
        state.running = tasks.spawn_blocking("local_find_query", move || {
            while let Some((job, epoch)) = queries.take_next() {
                let cancelled = || {
                    #[cfg(test)]
                    if let Some(checkpoint) = &queries.checkpoint {
                        checkpoint(QueryCheckpoint::Poll(job.request_id));
                    }
                    queries.epoch.load(Ordering::Acquire) != epoch
                };
                let Some(snapshot) = job.corpus.search_cancellable(
                    &job.query,
                    job.scope,
                    job.sort,
                    job.request_id,
                    cancelled,
                ) else {
                    continue;
                };
                emitter.emit_terminal_blocking_until(
                    RuntimeEvent::App(Msg::Local(crate::app::LocalMsg::FindResultsReady {
                        request_id: job.request_id,
                        generation: job.generation,
                        snapshot,
                    })),
                    cancelled,
                );
            }
            #[cfg(test)]
            if let Some(checkpoint) = &queries.checkpoint {
                checkpoint(QueryCheckpoint::Idle);
            }
        });
        if !state.running {
            state.pending = None;
        }
    }

    fn take_next(&self) -> Option<(FindQuery, u64)> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        // Going idle and checking the slot must be atomic with respect to submit.
        let Some(job) = state.pending.take() else {
            state.running = false;
            return None;
        };
        Some((job, self.epoch.load(Ordering::Acquire)))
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

    #[tokio::test]
    async fn active_cancellation_and_idle_handoff_preserve_the_newest_query() {
        use crate::local::find::{LocalFindCorpus, LocalFindQuery, LocalFindScope, LocalFindSort};
        use std::sync::atomic::AtomicBool;
        use std::time::Duration;

        const WAIT: Duration = Duration::from_secs(10);
        let (at_boundary, boundary) = std::sync::mpsc::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let wait = Mutex::new(wait);
        let polls = AtomicU64::new(0);
        let went_idle = AtomicBool::new(false);
        let queries = Arc::new(FindQueries {
            checkpoint: Some(Box::new(move |point| {
                let stop = match point {
                    QueryCheckpoint::Poll(1) => polls.fetch_add(1, Ordering::Relaxed) == 2,
                    QueryCheckpoint::Poll(_) => false,
                    QueryCheckpoint::Idle => !went_idle.swap(true, Ordering::Relaxed),
                };
                if stop {
                    at_boundary.send(point).unwrap();
                    wait.lock().unwrap().recv_timeout(WAIT).unwrap();
                }
            })),
            ..Default::default()
        });
        let mut tasks = RuntimeTaskSet::new();
        let (tx, mut rx) = crate::runtime::channel(crate::util::backpressure::OWNER_EVENT_QUEUE);
        let (index, _) = fixture(128, 0);
        let corpus = Arc::new(LocalFindCorpus::from_tracks(index.tracks()));
        let job = |request_id| FindQuery {
            request_id,
            generation: 7,
            corpus: Arc::clone(&corpus),
            query: LocalFindQuery::parse("song").unwrap(),
            scope: LocalFindScope::Tracks,
            sort: LocalFindSort::Title,
        };
        queries.submit(&mut tasks, &tx, job(1));
        assert_eq!(
            boundary.recv_timeout(WAIT).unwrap(),
            QueryCheckpoint::Poll(1)
        );
        queries.cancel();
        queries.submit(&mut tasks, &tx, job(2));
        queries.submit(&mut tasks, &tx, job(3));
        release.send(()).unwrap();

        // The original worker has cleared running but its task has not returned.
        assert_eq!(boundary.recv_timeout(WAIT).unwrap(), QueryCheckpoint::Idle);
        queries.submit(&mut tasks, &tx, job(4));
        for expected in [3, 4] {
            let event = tokio::time::timeout(WAIT, rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(matches!(event, RuntimeEvent::App(Msg::Local(
                crate::app::LocalMsg::FindResultsReady { request_id, snapshot, .. }
            )) if request_id == expected && snapshot.generation == expected && snapshot.total_hits == 128));
        }
        release.send(()).unwrap();
        assert!(tasks.finalize().await.is_empty());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_blocked_worker_keeps_only_the_latest_query_and_honors_cancellation() {
        use crate::local::find::{LocalFindCorpus, LocalFindQuery, LocalFindScope, LocalFindSort};

        let runtime = tokio::runtime::Builder::new_current_thread()
            .max_blocking_threads(1)
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(async {
            let (tx, mut rx) =
                crate::runtime::channel(crate::util::backpressure::OWNER_EVENT_QUEUE);
            let queries = Arc::new(FindQueries::default());
            let mut tasks = RuntimeTaskSet::new();
            let (index, _) = fixture(2, 0);
            let corpus = Arc::new(LocalFindCorpus::from_tracks(index.tracks()));
            let job = |request_id| FindQuery {
                request_id,
                generation: 7,
                corpus: Arc::clone(&corpus),
                query: LocalFindQuery::parse("song").unwrap(),
                scope: LocalFindScope::Tracks,
                sort: LocalFindSort::Title,
            };
            let (release, blocked) = std::sync::mpsc::channel::<()>();
            let blocker = tokio::task::spawn_blocking(move || blocked.recv());
            for id in 1..=100 {
                queries.submit(&mut tasks, &tx, job(id));
            }
            assert_eq!(tasks.pending_counts(), (1, 0));
            assert_eq!(Arc::strong_count(&corpus), 2);
            queries.cancel();
            assert_eq!(Arc::strong_count(&corpus), 1);
            queries.submit(&mut tasks, &tx, job(101));
            queries.submit(&mut tasks, &tx, job(102));
            assert_eq!(tasks.pending_counts(), (1, 0));
            release.send(()).unwrap();
            blocker.await.unwrap().unwrap();
            let event = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
                .await
                .unwrap()
                .unwrap();
            let RuntimeEvent::App(Msg::Local(crate::app::LocalMsg::FindResultsReady {
                request_id,
                generation,
                snapshot,
            })) = event
            else {
                panic!("missing query result")
            };
            assert_eq!((request_id, generation, snapshot.generation), (102, 7, 102));
            assert_eq!(snapshot.total_hits, 2);
            assert!(tasks.finalize().await.is_empty());
            assert!(rx.try_recv().is_err());
            queries.submit(&mut tasks, &tx, job(103));
            assert_eq!(Arc::strong_count(&corpus), 1);
            assert_eq!(tasks.pending_counts(), (0, 0));
        });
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
