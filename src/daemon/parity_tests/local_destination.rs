//! Dual-owner parity tests for typed local-file destinations (including colon-containing relative
//! paths) and next-track / search-result prefetch targets.

use std::path::PathBuf;

use super::harness::*;
use super::*;
use crate::playback_target::PlaybackDestination;
use crate::player::PlayerCmd;

#[tokio::test]
async fn both_owners_preserve_typed_local_file_with_colon_in_relative_path() {
    let local_song = Song::local_file(PathBuf::from("Album: Live.mp3"));
    let second_song = Song::local_file(PathBuf::from("-leading-dash.flac"));
    let mut queue = Queue::default();
    queue.set(vec![local_song.clone(), second_song.clone()], 0);
    let snapshot = queue.snapshot();

    let (mut app, mut engine) = hermetic_pair();
    app.queue.restore_snapshot(snapshot.clone());
    app.queue.seed_rng(RNG_SEED);
    engine.restore_queue_snapshot(snapshot, RNG_SEED);
    let mut engine_player = engine.install_seek_parity_player(&local_song.video_id, 0.0, 120.0);

    let (app_tx, mut app_rx) = oneshot::channel();
    let raw_app_cmds = app.update(Msg::Remote(
        RemoteCommand::QueuePlay { position: 0 },
        app_tx.into(),
    ));
    let app_dest = raw_app_cmds
        .iter()
        .find_map(|cmd| match cmd {
            Cmd::PlayerControl(PlayerControl::Intent(intent)) => {
                intent.commands.iter().find_map(|pcmd| match pcmd {
                    PlayerCmd::Load(load) => Some(load.destination().clone()),
                    _ => None,
                })
            }
            _ => None,
        })
        .expect("App emitted PlayerCmd::Load for relative local file with colon");
    let _ = admit_app_player_intents_collect(&mut app, raw_app_cmds);
    let app_resp = app_rx
        .try_recv()
        .expect("App remote reply settled after intent admission");
    let (engine_resp, shutdown, engine_effects) = engine
        .handle_remote(RemoteCommand::QueuePlay { position: 0 })
        .await;

    assert!(!shutdown);
    assert!(app_resp.ok && engine_resp.ok);
    assert!(engine_effects.is_empty());

    let mut engine_dest = None;
    while let Ok(cmd) = engine_player.try_recv() {
        if let PlayerCmd::Load(load) = cmd {
            engine_dest = Some(load.destination().clone());
        }
    }
    let engine_dest = engine_dest
        .expect("DaemonEngine emitted PlayerCmd::Load for relative local file with colon");

    assert_eq!(app_dest, PlaybackDestination::local_file("Album: Live.mp3"));
    assert_eq!(engine_dest, app_dest);
    assert!(
        engine.next_prefetch_watch_url().is_none(),
        "local tracks never emit a YouTube prefetch watch URL"
    );
    assert_parity("relative colon local file load", &app, &engine);
}

#[tokio::test]
async fn both_owners_agree_on_next_track_prefetch_target_for_youtube_queue() {
    let first = Song::remote("aAkMkVFwAoo", "Track 1", "Artist 1", "3:00");
    let second = Song::remote("E8gmARGvPlI", "Track 2", "Artist 2", "4:00");
    let mut queue = Queue::default();
    queue.set(vec![first.clone(), second.clone()], 0);
    let snapshot = queue.snapshot();

    let (mut app, mut engine) = hermetic_pair();
    app.queue.restore_snapshot(snapshot.clone());
    app.queue.seed_rng(RNG_SEED);
    engine.restore_queue_snapshot(snapshot, RNG_SEED);
    let _engine_player = engine.install_seek_parity_player(&first.video_id, 0.0, 180.0);

    let (app_resp, app_cmds) =
        app_apply_with_cmds(&mut app, RemoteCommand::QueuePlay { position: 0 });
    let (engine_resp, shutdown, _) = engine
        .handle_remote(RemoteCommand::QueuePlay { position: 0 })
        .await;

    assert!(!shutdown && app_resp.ok && engine_resp.ok);
    let app_prefetch_url = app_cmds
        .iter()
        .find_map(|cmd| match cmd {
            Cmd::Resolve {
                video_id,
                watch_url,
            } if video_id == "E8gmARGvPlI" => Some(watch_url.clone()),
            _ => None,
        })
        .expect("App prefetches the next YouTube track");
    assert_eq!(
        engine.next_prefetch_watch_url(),
        Some(app_prefetch_url),
        "DaemonEngine next-track prefetch matches App"
    );
}

#[test]
fn app_search_results_prefetch_first_playable_youtube_match() {
    let mut app = App::new(100);
    app.search.request_id = 7;
    let songs = vec![
        Song::remote("aAkMkVFwAoo", "First Hit", "Artist", "3:30"),
        Song::remote("E8gmARGvPlI", "Second Hit", "Artist", "4:00"),
    ];
    let cmds = app.update(Msg::Search(crate::app::SearchMsg::Results {
        request_id: 7,
        query: "first hit".to_owned(),
        source: crate::search_source::SearchSource::Youtube,
        songs,
        timed_out: false,
    }));
    assert!(
        cmds.iter().any(|cmd| matches!(
            cmd,
            Cmd::Resolve {
                video_id,
                watch_url,
            } if video_id == "aAkMkVFwAoo" && watch_url == "https://music.youtube.com/watch?v=aAkMkVFwAoo"
        )),
        "App search results should prefetch songs[0] for zero-resolve-delay playback"
    );
}
