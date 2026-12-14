use super::*;

#[test]
fn transport_recovery_without_a_current_track_restarts_with_an_empty_restore_batch() {
    let mut app = App::new(50);

    let cmds = app.update(PlayerMsg::TransportClosed("unexpected EOF".to_owned()));

    assert!(matches!(
        cmds.as_slice(),
        [Cmd::PlayerControl(PlayerControl::Restart { restore })] if restore.is_empty()
    ));
    assert_no_load(&cmds);
}

#[test]
fn cache_emergency_preserves_position_once_and_requests_a_forced_ram_resume() {
    let mut app = app_playing(1, 0);
    app.playback.paused = true;
    app.playback.seed_time_pos(Some(3_600.25));
    app.playback.duration = Some(7_200.0);
    let epoch = app.playback.position_epoch();
    let history_len = app.library.history.len();

    let cmds = app.update(PlayerMsg::CacheEmergency {
        position_secs: 3_600.25,
        paused: true,
        reason: crate::player::long_form_seek::CacheReason::DisableFailed,
    });

    let request = cmds
        .iter()
        .find_map(|cmd| match cmd {
            Cmd::PlayerControl(PlayerControl::Restart { restore }) => {
                restore.iter().find_map(|command| match command {
                    PlayerCmd::LoadWithResume(request) => Some(request),
                    _ => None,
                })
            }
            _ => None,
        })
        .expect("cache emergency restart must carry a correlated resume");
    assert!((request.position_secs - 3_600.25).abs() < f64::EPSILON);
    assert!(request.paused);
    assert!(request.forces_ram_only());
    assert_eq!(
        request.source_context,
        crate::player::MediaSourceContext::OnDemand
    );
    assert_eq!(app.playback.time_pos(), Some(3_600.25));
    assert_eq!(app.playback.position_epoch(), epoch + 1);
    assert_eq!(app.library.history.len(), history_len);
    assert!(!cmds.iter().any(|cmd| matches!(cmd, Cmd::Persist(_))));
}

#[test]
fn replacement_cache_emergency_replays_new_item_ram_only_without_old_position() {
    let mut app = app_playing(2, 1);
    app.playback.seed_time_pos(None);
    app.playback.paused = false;

    let cmds = app.update(PlayerMsg::CacheReplacementEmergency {
        reason: crate::player::long_form_seek::CacheReason::DisableFailed,
    });

    let request = cmds
        .iter()
        .find_map(|cmd| match cmd {
            Cmd::PlayerControl(PlayerControl::Restart { restore }) => {
                restore.iter().find_map(|command| match command {
                    PlayerCmd::LoadWithResume(request) => Some(request),
                    _ => None,
                })
            }
            _ => None,
        })
        .expect("replacement cache emergency must replay the admitted destination");
    assert_eq!(current(&app), "id1");
    assert_eq!(request.position_secs, 0.0);
    assert!(!request.paused);
    assert!(request.forces_ram_only());
    assert!(
        request
            .destination
            .direct_target()
            .is_some_and(|target| target.contains("id1")),
        "must replay the new item"
    );
}

#[test]
fn stop_cache_emergency_retires_actor_without_replaying_queue_current() {
    let mut app = app_playing(1, 0);
    app.commit_playback_cleared();

    let cmds = app.update(PlayerMsg::CacheReplacementEmergency {
        reason: crate::player::long_form_seek::CacheReason::DisableFailed,
    });

    assert!(matches!(
        cmds.as_slice(),
        [Cmd::PlayerControl(PlayerControl::Restart { restore })] if restore.is_empty()
    ));
    assert_no_load(&cmds);
    assert_eq!(app.playback.time_pos(), None);
    assert_eq!(app.prefetch.loaded_video_id, None);
}

#[test]
fn healed_reload_ending_playback_commits_without_panic_and_records_explicit_failure() {
    let mut app = App::new(100);
    let bad = Song::from_search("PL1234567890123456", "Broken", "Artist", "3:00", None);
    app.queue.set(vec![bad], 0);
    app.playback.request_quality.begin_request(false);
    app.heal.pending_video_id = Some("PL1234567890123456".to_owned());
    app.heal.pending_is_load_retry = true;
    app.heal.cookies_rejected_unshown = true;

    let mut cmds = app.reload_healed_track("PL1234567890123456".to_owned());
    assert!(
        cmds.iter().any(|cmd| matches!(
            cmd,
            Cmd::PlayerControl(PlayerControl::Intent(intent))
                if matches!(intent.commands.as_slice(), [.., PlayerCmd::Stop])
        )),
        "unplayable healed track must plan TrackTransitionKind::End"
    );
    admit_player_transition(&mut app, &mut cmds);

    assert_eq!(app.heal.pending_video_id, None);
    assert!(!app.heal.pending_is_load_retry);
    assert!(
        app.heal.cookies_rejected_unshown,
        "failed healed reload must not consume the cookie rejection notice"
    );
    let c = app.playback.playback_quality_counters();
    assert_eq!(c.user_requests, 1);
    assert_eq!(c.explicit_failure, 1);
    assert_eq!(c.user_cancelled, 0);
    assert!(app.playback.check_playback_quality_invariants());
}
