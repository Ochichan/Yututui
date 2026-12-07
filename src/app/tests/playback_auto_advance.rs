use super::*;

#[test]
fn repeated_prefetched_stream_failures_pause_prefetch_temporarily() {
    let mut app = app_playing(4, 0);
    app.prefetch.resolved.insert(
        "id0".to_owned(),
        "https://cdn.example/stale-id0.m4a".to_owned(),
    );
    app.prefetch.last_load_prefetched = true;

    let mut cmds = app.update(PlayerMsg::Error(
        "mpv could not play this track (HTTP error 403 Forbidden)".to_owned(),
    ));
    assert_loads_video(&cmds, "id0");
    assert!(app.prefetch.disabled_until.is_none());
    admit_player_transition(&mut app, &mut cmds);

    app.queue.next(false);
    app.prefetch.loaded_video_id = Some("id1".to_owned());
    app.prefetch.resolved.insert(
        "id1".to_owned(),
        "https://cdn.example/stale-id1.m4a".to_owned(),
    );
    app.prefetch.last_load_prefetched = true;

    let mut cmds = app.update(PlayerMsg::Error(
        "mpv could not play this track (HTTP error 403 Forbidden)".to_owned(),
    ));
    assert_loads_video(&cmds, "id1");
    admit_player_transition(&mut app, &mut cmds);
    assert!(
        app.prefetch.disabled_until.is_some(),
        "second direct URL failure pauses prefetch"
    );
    assert_eq!(
        app.prefetch.resolved.len(),
        0,
        "cooldown clears direct URLs"
    );

    let mut cmds = app.load_song(app.queue.current().cloned());
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(
        resolve_cmd_id(&cmds),
        None,
        "new prefetch requests are blocked during cooldown"
    );
    app.update(StreamingMsg::Resolved {
        video_id: "id2".to_owned(),
        stream_url: "https://cdn.example/late-id2.m4a".to_owned(),
        self_heal: false,
    });
    assert!(
        !app.prefetch.resolved.contains_fresh("id2"),
        "late resolver results are not cached during cooldown"
    );

    app.prefetch.disabled_until = Some(Instant::now() - Duration::from_secs(1));
    let mut cmds = app.load_song(app.queue.current().cloned());
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(
        resolve_cmd_id(&cmds),
        Some("id2"),
        "prefetch resumes after the cooldown expires"
    );
}

#[test]
fn player_error_stops_after_repeated_failures() {
    let mut app = app_playing(6, 0);
    // First MAX failures auto-skip...
    let expected_skips = ["id1", "id2", "id3"];
    assert_eq!(
        MAX_CONSECUTIVE_PLAY_ERRORS as usize,
        expected_skips.len(),
        "update expected skip sequence when the breaker budget changes"
    );
    for expected in expected_skips {
        let mut cmds = app.update(PlayerMsg::Error("boom".to_owned()));
        admit_player_transition(&mut app, &mut cmds);
        assert_loads_video(&cmds, expected);
    }
    // ...the next one gives up instead of skip-storming the whole queue.
    let cmds = app.update(PlayerMsg::Error("boom".to_owned()));
    assert_no_load(&cmds);
    assert!(app.status.text.contains("stopped") || app.status.text.contains("failed"));
}

fn has_load_retry(cmds: &[Cmd]) -> bool {
    cmds.iter()
        .any(|cmd| matches!(cmd, Cmd::ResolveForSelfHeal { .. }))
}

#[test]
fn load_retry_guard_resets_once_the_track_plays() {
    let mut app = app_playing(3, 0);
    app.prefetch.last_load_prefetched = false;
    app.update(PlayerMsg::Error(
        crate::player::recovery::GENERIC_LOADING_FAILURE.to_owned(),
    ));
    let mut cmds = app.update(StreamingMsg::Resolved {
        video_id: "id0".to_owned(),
        stream_url: "https://cdn.example/id0".to_owned(),
        self_heal: true,
    });
    admit_player_transition(&mut app, &mut cmds);
    assert!(app.heal.load_retry_attempted.contains("id0"));

    app.update(PlayerMsg::TimePos(5.0));
    assert!(
        !app.heal.load_retry_attempted.contains("id0"),
        "a track that played earns a fresh retry for a later transient failure"
    );
    assert!(
        !app.prefetch.watch_retry_attempted.contains("id0"),
        "the retry must not spend the prefetched-URL fallback"
    );
}

#[test]
fn midtrack_generic_failure_never_uses_the_load_retry() {
    let mut app = app_playing(3, 0);
    app.prefetch.last_load_prefetched = false;
    let generic = crate::player::recovery::GENERIC_LOADING_FAILURE;
    app.update(PlayerMsg::TimePos(30.0));
    let mut cmds = app.update(PlayerMsg::Error(generic.to_owned()));
    assert!(!has_load_retry(&cmds), "midtrack uses source recovery");
    admit_player_transition(&mut app, &mut cmds);
    app.update(PlayerMsg::TimePos(31.0));

    let mut cmds = app.update(PlayerMsg::Error(generic.to_owned()));
    assert!(
        !has_load_retry(&cmds),
        "spent source recovery falls to the skip path, not a load retry"
    );
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(current(&app), "id1");
}

#[test]
fn heal_runs_once_per_track_then_plain_skip() {
    let mut app = app_playing(3, 0);
    app.update(PlayerMsg::Error(EXTRACTION_ERR.to_owned()));
    let mut cmds = app.update(Msg::YtdlpHealResult {
        video_id: "id0".to_owned(),
        updated: false,
    });
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(current(&app), "id1");
    // Back on the same track later: no second heal (and the 30-min cooldown also
    // bars other tracks from re-checking) — the plain skip path runs instead.
    let mut cmds = app.update(Msg::Key(key(KeyCode::Char(','))));
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(current(&app), "id0");
    let mut cmds = app.update(PlayerMsg::Error(EXTRACTION_ERR.to_owned()));
    admit_player_transition(&mut app, &mut cmds);
    assert!(
        heal_cmd_id(&cmds).is_none(),
        "one heal per track per session"
    );
    assert_loads_video(&cmds, "id1");
}

#[test]
fn non_extraction_error_never_triggers_a_heal() {
    let mut app = app_playing(3, 0);
    let cmds = app.update(PlayerMsg::Error(
        "mpv could not play this track (HTTP error 403 Forbidden)".to_owned(),
    ));
    assert!(
        heal_cmd_id(&cmds).is_none(),
        "network errors skip as before"
    );
    assert_loads_video(&cmds, "id1");
}

#[test]
fn failed_load_retries_stop_at_the_skip_breaker() {
    let _guard = crate::i18n::lock_for_test();
    let failures = MAX_CONSECUTIVE_PLAY_ERRORS as usize + 1;
    let mut app = app_playing(failures + 2, 0);
    for attempt in 1..=failures {
        let video_id = app.queue.current().unwrap().video_id.clone();
        app.prefetch.last_load_prefetched = false;
        app.update(PlayerMsg::Error(
            crate::player::recovery::GENERIC_LOADING_FAILURE.to_owned(),
        ));
        assert_eq!(
            app.heal.pending_video_id.as_deref(),
            Some(video_id.as_str())
        );
        let mut cmds = app.update(Msg::ResolveFailed { video_id });
        if attempt < failures {
            admit_player_transition(&mut app, &mut cmds);
            assert_loads_video(&cmds, &format!("id{attempt}"));
        } else {
            assert_no_load(&cmds);
            assert_eq!(
                app.queue.current().unwrap().video_id,
                format!("id{}", attempt - 1)
            );
            assert!(app.status.text.contains("Several tracks failed"));
        }
    }
}

#[test]
fn rejected_cookies_stay_visible_when_the_retry_starts_playback() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(3, 0);
    app.prefetch.last_load_prefetched = false;
    app.update(PlayerMsg::Error(
        crate::player::recovery::GENERIC_LOADING_FAILURE.to_owned(),
    ));
    // The resolver reports the rejection before the anonymous-client URL.
    app.update(StreamingMsg::CookiesRejected);
    let cmds = app.update(StreamingMsg::Resolved {
        video_id: "id0".to_owned(),
        stream_url: "https://cdn.example/id0".to_owned(),
        self_heal: true,
    });
    assert!(
        reject_player_transition(&mut app, cmds, crate::util::delivery::DeliveryError::Busy)
            .is_empty()
    );
    assert!(
        app.heal.cookies_rejected_unshown,
        "a rejected reload must be able to attach the notice again"
    );

    let mut cmds = app.update(StreamingMsg::Resolved {
        video_id: "id0".to_owned(),
        stream_url: "https://cdn.example/id0".to_owned(),
        self_heal: true,
    });
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(load_url(&cmds), Some("https://cdn.example/id0"));
    assert_eq!(current(&app), "id0");
    assert_eq!(app.status.kind, StatusKind::Error);
    assert!(app.status.text.contains("cookies have expired"));
    assert!(!app.heal.cookies_rejected_unshown);
}
