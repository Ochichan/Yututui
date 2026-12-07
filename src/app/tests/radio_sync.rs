use super::*;

#[test]
fn offscreen_progress_updates_state_without_redrawing_or_bumping_epoch() {
    for mode in [Mode::Search, Mode::Library, Mode::Ai, Mode::Settings] {
        let mut app = radio_playing("groove");
        app.mode = mode;
        app.dirty = false;
        let epoch = app.playback.position_epoch();

        app.update(PlayerMsg::TimePos(75.4));
        assert_eq!(app.playback.time_pos(), Some(75.4), "mode={mode:?}");
        assert!(app.playback.time_pos_at().is_some(), "mode={mode:?}");
        assert!(!app.dirty, "offscreen time-pos redrew mode={mode:?}");

        app.update(PlayerMsg::CacheTime(Some(135.9)));
        assert_eq!(app.playback.cache_time, Some(135.9), "mode={mode:?}");
        assert!(app.playback.cache_time_at.is_some(), "mode={mode:?}");
        assert_eq!(
            app.radio_behind_secs().map(|behind| behind as i64),
            Some(60),
            "mode={mode:?}"
        );
        assert_eq!(app.media_snapshot().position, 75.4, "mode={mode:?}");
        assert!(
            app.core_view()
                .elapsed_ms
                .is_some_and(|elapsed| elapsed >= 75_400),
            "remote observer did not see latest position in mode={mode:?}"
        );
        assert!(app.media_scrobble_heartbeat_active(), "mode={mode:?}");
        assert!(!app.dirty, "offscreen cache-time redrew mode={mode:?}");

        app.update(PlayerMsg::CacheTime(None));
        assert_eq!(app.playback.cache_time, None, "mode={mode:?}");
        assert!(app.playback.cache_time_at.is_none(), "mode={mode:?}");
        assert_eq!(app.radio_live_synced(), None, "mode={mode:?}");
        assert!(!app.dirty, "offscreen cache Some→None redrew mode={mode:?}");
        assert_eq!(app.playback.position_epoch(), epoch, "mode={mode:?}");
    }
}

#[test]
fn radio_repeat_key_at_normal_live_buffer_does_not_seek_or_reconnect() {
    let mut app = radio_playing("groove");
    app.update(PlayerMsg::TimePos(100.0));
    app.update(PlayerMsg::CacheTime(Some(117.0)));

    let cmds = app.update(Msg::Key(key(KeyCode::Char('r'))));

    assert!(
        cmds.is_empty(),
        "normal live buffer should need no player command"
    );
    assert!(app.radio_resync_at.is_none());
    assert_eq!(app.status.kind, StatusKind::Info);
    assert!(
        app.status.text.contains("live edge") || app.status.text.contains("실시간"),
        "status should report live, got {:?}",
        app.status.text
    );
}

#[test]
fn radio_resync_escalates_to_reconnect_when_seek_does_not_take() {
    let mut app = radio_playing("groove");
    app.update(PlayerMsg::TimePos(100.0));
    app.update(PlayerMsg::CacheTime(Some(200.0)));

    let mut cmds = app.update(Msg::Key(key(KeyCode::Char('r'))));
    assert_no_load(&cmds);
    admit_player_transition(&mut app, &mut cmds);

    // Seconds later the playhead hasn't moved (an unseekable live cache) — the retry
    // inside the window escalates to a stream reconnect.
    let mut cmds = app.update(Msg::Key(key(KeyCode::Char('r'))));
    assert_eq!(load_url(&cmds), Some("https://example.com/groove.mp3"));
    admit_player_transition(&mut app, &mut cmds);
}

#[test]
fn radio_x_reports_sync_state_without_touching_shuffle() {
    let mut app = radio_playing("groove");
    app.update(PlayerMsg::TimePos(100.0));
    app.update(PlayerMsg::CacheTime(Some(103.0)));

    let cmds = app.update(Msg::Key(key(KeyCode::Char('x'))));

    assert!(cmds.is_empty(), "the sync note is read-only");
    assert!(!app.queue.shuffle);
    assert_eq!(app.status.kind, StatusKind::Info);
    assert!(!app.status.text.is_empty());
}
