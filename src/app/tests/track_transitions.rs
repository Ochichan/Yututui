use super::*;
use crate::crossfade::TrackHandoff;

fn player_batch(cmds: &[Cmd]) -> Vec<&PlayerCmd> {
    cmds.iter().flat_map(Cmd::player_commands).collect()
}

fn is_pause(command: &PlayerCmd, paused: bool) -> bool {
    matches!(
        command,
        PlayerCmd::SetProperty { name, value }
            if name == "pause" && *value == serde_json::Value::Bool(paused)
    )
}

fn assert_load_then_unpause(cmds: &[Cmd]) {
    let batch = player_batch(cmds);
    let load_at = batch
        .iter()
        .position(|command| matches!(command, PlayerCmd::Load(_)))
        .expect("Load");
    let unpause_at = batch
        .iter()
        .position(|command| is_pause(command, false))
        .expect("pause=false after Load");
    assert!(
        unpause_at > load_at,
        "unpause must follow Load (load_at={load_at}, unpause_at={unpause_at})"
    );
    if let Some(af_at) = batch
        .iter()
        .position(|command| matches!(command, PlayerCmd::SetAudioFilter(_)))
    {
        assert!(
            unpause_at > af_at,
            "unpause must follow AF (af_at={af_at}, unpause_at={unpause_at})"
        );
    }
}

fn take_player_intent(cmds: Vec<Cmd>) -> PlayerIntent {
    cmds.into_iter()
        .find_map(|cmd| match cmd {
            Cmd::PlayerControl(PlayerControl::Intent(intent)) => Some(*intent),
            _ => None,
        })
        .expect("track transition intent")
}

#[test]
fn busy_and_closed_next_leave_transition_state_unchanged() {
    use crate::util::delivery::DeliveryError;

    for (error, reason) in [
        (DeliveryError::Busy, "player_busy"),
        (DeliveryError::Closed, "player_unavailable"),
    ] {
        let mut app = app_playing(3, 0);
        app.art.video_id = Some("art-id0".to_owned());
        app.lyrics.track = Some(TrackLyrics {
            video_id: "id0".into(),
            lines: Vec::new().into(),
        });
        let cursor = app.queue.cursor_pos();
        let history: Vec<_> = app
            .library
            .history
            .iter()
            .map(|song| song.video_id.clone())
            .collect();
        let signal_count = app.signals.play_count("id0");
        let session_events = app.streaming.session_events.len();
        let epoch = app.playback.position_epoch();
        let loaded = app.prefetch.loaded_video_id.clone();
        let session_plays = app.session.plays;
        let art = app.art.video_id.clone();
        let lyrics = app
            .lyrics
            .track
            .as_ref()
            .map(|track| track.video_id.clone());
        let (reply, mut reply_rx) = tokio::sync::oneshot::channel();
        let cmds = app.update(Msg::Remote(
            crate::remote::proto::RemoteCommand::Next,
            reply.into(),
        ));

        let effects = crate::runtime::player_delivery::settle_player_intent(
            &mut app,
            take_player_intent(cmds),
            Err(error),
        );

        assert!(effects.is_empty());
        assert_eq!(app.queue.cursor_pos(), cursor);
        assert_eq!(current(&app), "id0");
        assert_eq!(
            app.library
                .history
                .iter()
                .map(|song| song.video_id.clone())
                .collect::<Vec<_>>(),
            history
        );
        assert_eq!(app.signals.play_count("id0"), signal_count);
        assert_eq!(app.streaming.session_events.len(), session_events);
        assert_eq!(app.playback.position_epoch(), epoch);
        assert_eq!(app.prefetch.loaded_video_id, loaded);
        assert_eq!(app.session.plays, session_plays);
        assert_eq!(app.art.video_id, art);
        assert_eq!(
            app.lyrics
                .track
                .as_ref()
                .map(|track| track.video_id.clone()),
            lyrics
        );
        let response = reply_rx.try_recv().expect("correlated rejection response");
        assert!(!response.ok);
        assert_eq!(response.reason.as_deref(), Some(reason));
    }
}

#[test]
fn next_preparation_leaves_all_transition_state_unchanged() {
    let mut app = app_playing(3, 0);
    app.art.video_id = Some("art-id0".to_owned());
    app.lyrics.track = Some(TrackLyrics {
        video_id: "id0".into(),
        lines: Vec::new().into(),
    });
    let cursor = app.queue.cursor_pos();
    let history: Vec<_> = app
        .library
        .history
        .iter()
        .map(|song| song.video_id.clone())
        .collect();
    let signal_count = app.signals.play_count("id0");
    let session_events = app.streaming.session_events.len();
    let epoch = app.playback.position_epoch();
    let loaded = app.prefetch.loaded_video_id.clone();
    let session_plays = app.session.plays;
    let art = app.art.video_id.clone();
    let lyrics = app
        .lyrics
        .track
        .as_ref()
        .map(|track| track.video_id.clone());

    let cmds = app.on_player_action(Action::NextTrack);

    assert_loads_video(&cmds, "id1");
    assert_eq!(app.queue.cursor_pos(), cursor);
    assert_eq!(current(&app), "id0");
    assert_eq!(
        app.library
            .history
            .iter()
            .map(|song| song.video_id.clone())
            .collect::<Vec<_>>(),
        history
    );
    assert_eq!(app.signals.play_count("id0"), signal_count);
    assert_eq!(app.streaming.session_events.len(), session_events);
    assert_eq!(app.playback.position_epoch(), epoch);
    assert_eq!(app.prefetch.loaded_video_id, loaded);
    assert_eq!(app.session.plays, session_plays);
    assert_eq!(app.art.video_id, art);
    assert_eq!(
        app.lyrics
            .track
            .as_ref()
            .map(|track| track.video_id.clone()),
        lyrics
    );
    assert!(
        !cmds.iter().any(|cmd| matches!(cmd, Cmd::Persist(_))),
        "persistence is a post-admission effect"
    );
}

#[test]
fn accepted_next_commits_state_and_effects_exactly_once() {
    let mut app = app_playing(3, 0);
    let epoch = app.playback.position_epoch();
    let history_len = app.library.history.len();
    let signal_count = app.signals.play_count("id0");
    let session_events = app.streaming.session_events.len();
    let session_plays = app.session.plays;
    let mut cmds = app.on_player_action(Action::NextTrack);

    let follow_ups = app.admit_player_intents_with_followups_for_test(&cmds);
    cmds.extend(follow_ups);

    assert_eq!(current(&app), "id1");
    assert_eq!(app.prefetch.loaded_video_id.as_deref(), Some("id1"));
    assert_eq!(app.playback.position_epoch(), epoch + 1);
    assert_eq!(app.signals.play_count("id0"), signal_count + 1);
    assert_eq!(app.streaming.session_events.len(), session_events + 1);
    assert_eq!(app.session.plays, session_plays + 1);
    assert_eq!(app.library.history.len(), history_len + 1);
    assert_eq!(
        app.library
            .history
            .iter()
            .filter(|song| song.video_id == "id1")
            .count(),
        1
    );
    assert_eq!(
        player_batch(&cmds)
            .iter()
            .filter(|command| matches!(command, PlayerCmd::Load(_)))
            .count(),
        1
    );
    assert_eq!(
        cmds.iter()
            .filter(|cmd| matches!(cmd, Cmd::Persist(PersistCmd::Library)))
            .count(),
        1
    );
    assert_eq!(
        cmds.iter()
            .filter(|cmd| matches!(cmd, Cmd::Persist(PersistCmd::Signals)))
            .count(),
        1
    );
}

#[test]
fn admitted_next_uses_the_exact_prefetched_url_selected_during_prepare() {
    let mut app = app_playing(3, 0);
    let direct = "https://cdn.example/id1.m4a";
    app.prefetch
        .resolved
        .insert("id1".to_owned(), direct.to_owned());

    let mut cmds = app.on_player_action(Action::NextTrack);

    assert_eq!(load_url(&cmds), Some(direct));
    assert_eq!(current(&app), "id0", "prefetch selection is still pure");
    assert_eq!(app.prefetch.loaded_video_id.as_deref(), Some("id0"));
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(current(&app), "id1");
    assert_eq!(app.prefetch.loaded_video_id.as_deref(), Some("id1"));
    assert!(app.prefetch.last_load_prefetched);
}

#[test]
fn recorder_clear_load_and_filter_share_one_ordered_batch() {
    let mut app = recording_app(crate::recorder::RecordingMode::Decide);
    feed_title(&mut app, "Artist - Live Track");
    assert!(app.recorder.current.is_some());
    app.queue
        .extend(vec![Song::remote("next", "Next", "Artist", "3:00")]);
    app.audio.bands[0] = 1.0;

    let cmds = app.on_player_action(Action::NextTrack);
    let batch = player_batch(&cmds);

    assert_eq!(batch.len(), 4);
    assert!(batch[0].property().is_some_and(|(name, value)| {
        name == "stream-record" && value == &serde_json::Value::from("")
    }));
    assert!(matches!(batch[1], PlayerCmd::Load(_)));
    assert!(matches!(batch[2], PlayerCmd::SetAudioFilter(_)));
    assert!(is_pause(batch[3], false));
    assert!(
        app.recorder.current.is_some(),
        "recorder state waits for whole-batch admission"
    );

    let follow_ups = app.admit_player_intents_with_followups_for_test(&cmds);
    assert!(app.recorder.current.is_none());
    assert_eq!(
        follow_ups
            .iter()
            .filter(|cmd| matches!(cmd, Cmd::Recorder(_)))
            .count(),
        1
    );
    assert!(
        follow_ups
            .iter()
            .all(|cmd| cmd.player_commands().next().is_none()),
        "required player commands must not be resent after commit"
    );
}

#[test]
fn stream_load_arm_unpauses_after_load() {
    let mut app = app_playing(3, 0);
    app.playback.paused = true;
    let cmds = app.on_player_action(Action::NextTrack);
    assert_loads_video(&cmds, "id1");
    assert_load_then_unpause(&cmds);
}

#[test]
fn local_load_arm_unpauses_after_load() {
    let (mut app, paths) = local_pair_playing();
    app.playback.paused = true;
    let cmds = app.on_player_action(Action::NextTrack);
    assert!(load_url(&cmds).is_some());
    assert_load_then_unpause(&cmds);
    for path in paths {
        let _ = std::fs::remove_file(path);
    }
}

#[test]
fn repeat_one_eof_reloads_once_and_bumps_epoch_once() {
    let mut app = app_playing(2, 0);
    app.queue.repeat = crate::queue::Repeat::One;
    let epoch = app.playback.position_epoch();
    let mut cmds = app.update(PlayerMsg::Eof);

    assert_eq!(current(&app), "id0");
    assert_eq!(app.playback.position_epoch(), epoch);
    assert_eq!(load_watch_video_id(&cmds).as_deref(), Some("id0"));
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(current(&app), "id0");
    assert_eq!(app.playback.position_epoch(), epoch + 1);
    assert_eq!(
        player_batch(&cmds)
            .iter()
            .filter(|command| matches!(command, PlayerCmd::Load(_)))
            .count(),
        1
    );
}

#[test]
fn repeat_all_eof_wraps_only_after_admission() {
    let mut app = app_playing(2, 1);
    app.queue.repeat = crate::queue::Repeat::All;
    let epoch = app.playback.position_epoch();
    let mut cmds = app.update(PlayerMsg::Eof);

    assert_eq!(current(&app), "id1");
    assert_loads_video(&cmds, "id0");
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(current(&app), "id0");
    assert_eq!(app.playback.position_epoch(), epoch + 1);
}

#[test]
fn repeat_off_queue_end_admits_stop_without_a_fake_load() {
    let mut app = app_playing(2, 1);
    let epoch = app.playback.position_epoch();
    let cmds = app.on_player_action(Action::NextTrack);

    assert_no_load(&cmds);
    assert!(has_stop(&cmds));
    assert_eq!(app.playback.position_epoch(), epoch);
    assert_eq!(app.prefetch.loaded_video_id.as_deref(), Some("id1"));
    let follow_ups = app.admit_player_intents_with_followups_for_test(&cmds);
    assert!(
        follow_ups
            .iter()
            .all(|cmd| cmd.player_commands().next().is_none())
    );
    assert_eq!(app.playback.position_epoch(), epoch + 1);
    assert!(app.prefetch.loaded_video_id.is_none());
    assert_eq!(current(&app), "id1", "queue cursor stays at its final item");
}

#[test]
fn queue_play_success_commits_cursor_popup_and_load_exactly_once() {
    use crate::util::delivery::DeliveryReceipt;

    let mut app = app_playing(3, 0);
    app.open_queue_popup();
    app.queue_popup.cursor = 1;
    app.queue_popup.anchor = 1;
    let epoch = app.playback.position_epoch();
    let history_len = app.library.history.len();
    let (reply, mut reply_rx) = tokio::sync::oneshot::channel();

    let cmds = app.update(Msg::Remote(
        crate::remote::proto::RemoteCommand::QueuePlay { position: 1 },
        reply.into(),
    ));

    assert_eq!(current(&app), "id0");
    assert!(app.queue_popup.open);
    assert_eq!(app.queue_popup.cursor, 1);
    assert_eq!(app.library.history.len(), history_len);
    assert_eq!(app.playback.position_epoch(), epoch);
    let intent = take_player_intent(cmds);
    assert_eq!(
        intent
            .commands
            .iter()
            .filter(|command| matches!(command, PlayerCmd::Load(_)))
            .count(),
        1
    );

    let effects = crate::runtime::player_delivery::settle_player_intent(
        &mut app,
        intent,
        Ok(DeliveryReceipt::Deferred),
    );

    assert_eq!(current(&app), "id1");
    assert!(!app.queue_popup.open);
    assert_eq!(app.queue_popup.cursor, 1);
    assert_eq!(app.queue_popup.anchor, 1);
    assert_eq!(app.playback.position_epoch(), epoch + 1);
    assert_eq!(app.library.history.len(), history_len + 1);
    assert_eq!(
        app.library
            .history
            .iter()
            .filter(|song| song.video_id == "id1")
            .count(),
        1
    );
    assert_eq!(
        effects
            .iter()
            .filter(|cmd| matches!(cmd, Cmd::Persist(PersistCmd::Library)))
            .count(),
        1
    );
    let response = reply_rx.try_recv().expect("correlated success response");
    assert!(response.ok);
    assert_eq!(response.status.expect("status snapshot").position, 2);
    assert!(matches!(
        reply_rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
}

#[test]
fn accepted_replacing_load_snapshots_outgoing_listening_position_once() {
    use crate::listening::{ListeningProjection, portable_track};
    use crate::util::delivery::DeliveryReceipt;

    let mut app = app_playing(3, 0);
    app.config.listening_records_enabled = Some(true);
    app.config.listening_local_scope = Some("track-transition-tests".to_owned());
    let mut outgoing = app.queue.current().cloned().expect("outgoing track");
    outgoing.duration = "30:00".to_owned();
    outgoing.duration_secs = Some(1_800);
    let outgoing_track = portable_track(&outgoing, app.config.listening_local_scope.as_deref());
    app.personal_state
        .listening
        .rebind_current_track(outgoing_track.clone());
    let outgoing_key = outgoing_track.key;
    assert!(app.listening_records_enabled());
    let _ = app.observe_listening_duration(Some(1_800.0));
    let _ = app.observe_listening_seekable(Some(true));
    let initial_save = app.observe_listening_position(120.0);
    assert!(
        initial_save
            .iter()
            .any(|cmd| matches!(cmd, Cmd::Persist(PersistCmd::Library))),
        "initial listening save was rejected: {}",
        app.status.text
    );
    assert!(app.observe_listening_position(145.0).is_empty());
    assert!(matches!(
        app.personal_state.listening.clone().snapshot_resume(true),
        Some(crate::listening::PlaybackMemoryAction::SaveResume {
            position_ms: 145_000,
            ..
        })
    ));
    let sequence_before: u64 = app.personal_state.ledger.version_vector.0.values().sum();
    let (reply, _reply_rx) = tokio::sync::oneshot::channel();
    let intent = take_player_intent(app.update(Msg::Remote(
        crate::remote::proto::RemoteCommand::QueuePlay { position: 1 },
        reply.into(),
    )));

    let effects = crate::runtime::player_delivery::settle_player_intent(
        &mut app,
        intent,
        Ok(DeliveryReceipt::Deferred),
    );

    assert!(
        effects
            .iter()
            .any(|cmd| matches!(cmd, Cmd::Persist(PersistCmd::Library))),
        "accepted replacement omitted its listening persistence: {}",
        app.status.text
    );
    let sequence_after: u64 = app.personal_state.ledger.version_vector.0.values().sum();
    assert_eq!(sequence_after, sequence_before + 1);
    let projection = ListeningProjection::from_ledger(&app.personal_state.ledger).unwrap();
    assert_eq!(
        projection
            .automatic_resume(&outgoing_key)
            .map(|point| point.position_ms),
        Some(145_000)
    );
}

#[test]
fn queue_play_busy_and_closed_leave_cursor_popup_and_load_state_unchanged() {
    use crate::util::delivery::DeliveryError;

    for (error, reason) in [
        (DeliveryError::Busy, "player_busy"),
        (DeliveryError::Closed, "player_unavailable"),
    ] {
        let mut app = app_playing(3, 0);
        app.open_queue_popup();
        app.queue_popup.cursor = 1;
        app.queue_popup.anchor = 1;
        let epoch = app.playback.position_epoch();
        let history_len = app.library.history.len();
        let loaded = app.prefetch.loaded_video_id.clone();
        let (reply, mut reply_rx) = tokio::sync::oneshot::channel();
        let cmds = app.update(Msg::Remote(
            crate::remote::proto::RemoteCommand::QueuePlay { position: 1 },
            reply.into(),
        ));

        let effects = crate::runtime::player_delivery::settle_player_intent(
            &mut app,
            take_player_intent(cmds),
            Err(error),
        );

        assert!(effects.is_empty());
        assert_eq!(current(&app), "id0");
        assert!(app.queue_popup.open);
        assert_eq!(app.queue_popup.cursor, 1);
        assert_eq!(app.queue_popup.anchor, 1);
        assert_eq!(app.prefetch.loaded_video_id, loaded);
        assert_eq!(app.library.history.len(), history_len);
        assert_eq!(app.playback.position_epoch(), epoch);
        let response = reply_rx.try_recv().expect("correlated rejection response");
        assert!(!response.ok);
        assert_eq!(response.reason.as_deref(), Some(reason));
    }
}

#[test]
fn resume_success_loads_current_track_and_replies_exactly_once() {
    use crate::util::delivery::DeliveryReceipt;

    let mut app = App::new(100);
    app.queue.set(songs(2), 1);
    app.playback.paused = true;
    let epoch = app.playback.position_epoch();
    let session_plays = app.session.plays;
    let (reply, mut reply_rx) = tokio::sync::oneshot::channel();
    let cmds = app.update(Msg::Remote(
        crate::remote::proto::RemoteCommand::ResumeSession,
        reply.into(),
    ));

    assert_eq!(current(&app), "id1");
    assert!(app.playback.paused);
    assert!(app.prefetch.loaded_video_id.is_none());
    assert!(app.library.history.is_empty());
    assert_eq!(app.playback.position_epoch(), epoch);
    let intent = take_player_intent(cmds);
    assert_eq!(
        intent
            .commands
            .iter()
            .filter(|command| matches!(command, PlayerCmd::Load(_)))
            .count(),
        1
    );

    let effects = crate::runtime::player_delivery::settle_player_intent(
        &mut app,
        intent,
        Ok(DeliveryReceipt::Deferred),
    );

    assert_eq!(current(&app), "id1");
    assert!(!app.playback.paused);
    assert_eq!(app.prefetch.loaded_video_id.as_deref(), Some("id1"));
    assert_eq!(app.playback.position_epoch(), epoch + 1);
    assert_eq!(app.session.plays, session_plays + 1);
    assert_eq!(
        app.library
            .history
            .iter()
            .filter(|song| song.video_id == "id1")
            .count(),
        1
    );
    assert_eq!(
        effects
            .iter()
            .filter(|cmd| matches!(cmd, Cmd::Persist(PersistCmd::Library)))
            .count(),
        1
    );
    let response = reply_rx.try_recv().expect("correlated success response");
    assert!(response.ok);
    let status = response.status.expect("status snapshot");
    assert_eq!(status.position, 2);
    assert!(!status.paused);
    assert!(matches!(
        reply_rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Closed)
    ));
}

#[test]
fn resume_busy_and_closed_leave_current_track_state_unchanged() {
    use crate::util::delivery::DeliveryError;

    for (error, reason) in [
        (DeliveryError::Busy, "player_busy"),
        (DeliveryError::Closed, "player_unavailable"),
    ] {
        let mut app = App::new(100);
        app.queue.set(songs(2), 1);
        app.playback.paused = true;
        let epoch = app.playback.position_epoch();
        let session_plays = app.session.plays;
        let (reply, mut reply_rx) = tokio::sync::oneshot::channel();
        let cmds = app.update(Msg::Remote(
            crate::remote::proto::RemoteCommand::ResumeSession,
            reply.into(),
        ));

        let effects = crate::runtime::player_delivery::settle_player_intent(
            &mut app,
            take_player_intent(cmds),
            Err(error),
        );

        assert!(effects.is_empty());
        assert_eq!(current(&app), "id1");
        assert!(app.playback.paused);
        assert!(app.prefetch.loaded_video_id.is_none());
        assert!(app.library.history.is_empty());
        assert_eq!(app.session.plays, session_plays);
        assert_eq!(app.playback.position_epoch(), epoch);
        let response = reply_rx.try_recv().expect("correlated rejection response");
        assert!(!response.ok);
        assert_eq!(response.reason.as_deref(), Some(reason));
    }
}

#[test]
fn empty_queue_resume_restores_history_only_after_admission() {
    use crate::util::delivery::DeliveryReceipt;

    let mut app = App::new(100);
    app.library_mut()
        .record_play(&Song::remote("history", "History", "A", "3:00"));
    let history_len = app.library.history.len();
    let rev = app.queue.rev();
    let (reply, mut reply_rx) = tokio::sync::oneshot::channel();

    let cmds = app.update(Msg::Remote(
        crate::remote::proto::RemoteCommand::ResumeSession,
        reply.into(),
    ));

    assert_loads_video(&cmds, "history");
    assert!(app.queue.is_empty());
    assert_eq!(app.queue.rev(), rev);
    assert_eq!(app.library.history.len(), history_len);
    assert!(app.prefetch.loaded_video_id.is_none());
    assert!(matches!(
        reply_rx.try_recv(),
        Err(tokio::sync::oneshot::error::TryRecvError::Empty)
    ));

    let effects = crate::runtime::player_delivery::settle_player_intent(
        &mut app,
        take_player_intent(cmds),
        Ok(DeliveryReceipt::Deferred),
    );

    assert_eq!(current(&app), "history");
    assert_ne!(app.queue.rev(), rev);
    assert_eq!(app.prefetch.loaded_video_id.as_deref(), Some("history"));
    assert_eq!(app.library.history.len(), history_len);
    assert!(!effects.is_empty());
    let response = reply_rx.try_recv().expect("correlated success response");
    assert!(response.ok);
    assert_eq!(response.status.expect("status snapshot").queue.len(), 1);
}

#[test]
fn rejected_empty_queue_resume_keeps_history_seed_uncommitted() {
    use crate::util::delivery::DeliveryError;

    for (error, reason) in [
        (DeliveryError::Busy, "player_busy"),
        (DeliveryError::Closed, "player_unavailable"),
    ] {
        let mut app = App::new(100);
        app.library_mut()
            .record_play(&Song::remote("history", "History", "A", "3:00"));
        let history_len = app.library.history.len();
        let rev = app.queue.rev();
        let epoch = app.playback.position_epoch();
        let (reply, mut reply_rx) = tokio::sync::oneshot::channel();
        let cmds = app.update(Msg::Remote(
            crate::remote::proto::RemoteCommand::ResumeSession,
            reply.into(),
        ));

        let effects = crate::runtime::player_delivery::settle_player_intent(
            &mut app,
            take_player_intent(cmds),
            Err(error),
        );

        assert!(effects.is_empty());
        assert!(app.queue.is_empty());
        assert_eq!(app.queue.rev(), rev);
        assert_eq!(app.playback.position_epoch(), epoch);
        assert_eq!(app.library.history.len(), history_len);
        assert!(app.prefetch.loaded_video_id.is_none());
        let response = reply_rx.try_recv().expect("correlated rejection response");
        assert!(!response.ok);
        assert_eq!(response.reason.as_deref(), Some(reason));
    }
}

#[test]
fn cold_toggle_pause_and_startup_autoplay_wait_for_load_admission() {
    use crate::util::delivery::{DeliveryError, DeliveryReceipt};

    let mut cold = App::new(100);
    cold.queue.set(songs(1), 0);
    cold.playback.paused = true;
    let cold_epoch = cold.playback.position_epoch();
    let cmds = cold.on_player_action(Action::TogglePause);
    assert_loads_video(&cmds, "id0");
    assert!(cold.playback.paused);
    assert!(cold.prefetch.loaded_video_id.is_none());
    assert_eq!(cold.playback.position_epoch(), cold_epoch);
    let effects = crate::runtime::player_delivery::settle_player_intent(
        &mut cold,
        take_player_intent(cmds),
        Err(DeliveryError::Busy),
    );
    assert!(effects.is_empty());
    assert!(cold.playback.paused);
    assert!(cold.prefetch.loaded_video_id.is_none());
    assert_eq!(cold.playback.position_epoch(), cold_epoch);

    let mut startup = App::new(100);
    startup.queue.set(songs(1), 0);
    startup.playback.paused = true;
    startup.config.autoplay_on_start = Some(true);
    let startup_epoch = startup.playback.position_epoch();
    let cmds = startup.update(Msg::Autoplay);
    assert_loads_video(&cmds, "id0");
    assert!(startup.playback.paused);
    assert!(startup.prefetch.loaded_video_id.is_none());
    assert_eq!(startup.playback.position_epoch(), startup_epoch);
    let effects = crate::runtime::player_delivery::settle_player_intent(
        &mut startup,
        take_player_intent(cmds),
        Ok(DeliveryReceipt::Deferred),
    );
    assert!(!startup.playback.paused);
    assert_eq!(startup.prefetch.loaded_video_id.as_deref(), Some("id0"));
    assert_eq!(startup.playback.position_epoch(), startup_epoch + 1);
    assert_eq!(
        effects
            .iter()
            .filter(|cmd| matches!(cmd, Cmd::Persist(PersistCmd::Library)))
            .count(),
        1
    );
}

fn loaded_handoff(cmds: &[Cmd]) -> TrackHandoff {
    player_batch(cmds)
        .into_iter()
        .find_map(|cmd| match cmd {
            PlayerCmd::Load(load) => Some(load.handoff()),
            _ => None,
        })
        .expect("a Load command")
}

fn local_pair_playing() -> (App, Vec<std::path::PathBuf>) {
    let paths = vec![temp_audio_file("xfade-a"), temp_audio_file("xfade-b")];
    let songs = paths
        .iter()
        .enumerate()
        .map(|(i, path)| bare_local(&path.to_string_lossy(), &format!("local {i}")))
        .collect();
    let mut app = App::new(100);
    app.queue.set(songs, 0);
    app.mode = Mode::Player;
    let mut cmds = app.load_song(app.queue.current().cloned());
    admit_player_transition(&mut app, &mut cmds);
    app.playback.duration = Some(240.0);
    (app, paths)
}

#[test]
fn a_manual_skip_cuts_even_when_overlap_is_available() {
    for code in [KeyCode::Char('.'), KeyCode::Char(',')] {
        let (mut app, paths) = local_pair_playing();
        app.audio.local_crossfade = crate::crossfade::LocalCrossfade::from_tenths(15);
        app.audio.overlap_support = crate::crossfade::OverlapSupport::Available;
        app.playback.duration = Some(240.0);

        let cmds = app.update(Msg::Key(key(code)));
        assert_eq!(loaded_handoff(&cmds), TrackHandoff::Cut, "{code:?}");

        for path in paths {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[test]
fn remaining_window_time_pos_overlaps_two_local_files() {
    let (mut app, paths) = local_pair_playing();
    app.playback.paused = false;
    app.audio.local_crossfade = crate::crossfade::LocalCrossfade::from_tenths(15);
    app.audio.overlap_support = crate::crossfade::OverlapSupport::Available;
    app.playback.duration = Some(240.0);

    assert_no_load(&app.update(PlayerMsg::TimePos(100.0)));
    assert!(!app.playback.overlap_fired);

    let cmds = app.update(PlayerMsg::TimePos(238.6));
    match loaded_handoff(&cmds) {
        TrackHandoff::Overlap { fade } => assert!((fade.as_secs_f64() - 1.5).abs() < 1e-9),
        other => panic!("expected an overlap, got {other:?}"),
    }
    assert!(app.playback.overlap_fired);

    assert_no_load(&app.update(PlayerMsg::TimePos(238.7)));

    for path in paths {
        let _ = std::fs::remove_file(path);
    }
}

#[test]
fn a_remote_remaining_window_does_not_early_advance() {
    let mut app = app_playing(3, 0);
    app.playback.paused = false;
    app.audio.local_crossfade = crate::crossfade::LocalCrossfade::from_tenths(15);
    app.audio.overlap_support = crate::crossfade::OverlapSupport::Available;
    app.playback.duration = Some(240.0);
    let cursor = app.queue.cursor_pos();

    assert_no_load(&app.update(PlayerMsg::TimePos(238.6)));
    assert_eq!(app.queue.cursor_pos(), cursor);
    assert!(!app.playback.overlap_fired);
}

#[test]
fn eof_overlaps_two_local_files_when_overlap_is_available() {
    let (mut app, paths) = local_pair_playing();
    app.audio.local_crossfade = crate::crossfade::LocalCrossfade::from_tenths(15);
    app.audio.overlap_support = crate::crossfade::OverlapSupport::Available;
    app.playback.duration = Some(240.0);

    let cmds = app.update(PlayerMsg::Eof);
    match loaded_handoff(&cmds) {
        TrackHandoff::Overlap { fade } => assert!((fade.as_secs_f64() - 1.5).abs() < 1e-9),
        other => panic!("expected an overlap, got {other:?}"),
    }

    for path in paths {
        let _ = std::fs::remove_file(path);
    }
}

#[test]
fn a_remote_transition_cuts_even_with_overlap_available() {
    let mut app = app_playing(3, 0);
    app.audio.local_crossfade = crate::crossfade::LocalCrossfade::from_tenths(15);
    app.audio.overlap_support = crate::crossfade::OverlapSupport::Available;
    app.playback.duration = Some(240.0);

    let cmds = app.update(Msg::Key(key(KeyCode::Char('.'))));
    assert_eq!(loaded_handoff(&cmds), TrackHandoff::Cut);
}
