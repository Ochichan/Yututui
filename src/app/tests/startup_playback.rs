use super::*;

#[test]
fn autoplay_on_start_plays_restored_track_when_enabled() {
    let mut app = App::new(100);
    app.library_mut().record_play(&songs(1)[0]);
    app.restore_last_played_from_library();
    app.config.autoplay_on_start = Some(true);
    // The launch trigger loads the restored track and starts it (no key press).
    let cmds = app.update(Msg::Autoplay);
    assert_loads_video(&cmds, "id0");
    assert!(app.prefetch.loaded_video_id.is_none());
    assert!(app.playback.paused);
    let follow_ups = app.admit_player_intents_with_followups_for_test(&cmds);
    assert!(
        follow_ups
            .iter()
            .all(|cmd| cmd.player_commands().next().is_none())
    );
    assert_eq!(app.prefetch.loaded_video_id.as_deref(), Some("id0"));
    assert!(!app.playback.paused);
}

#[test]
fn restores_normal_session_mode_from_song_history() {
    let mut app = App::new(100);
    app.library_mut().record_play(&radio_station("station"));
    app.library_mut().record_play(&songs(1)[0]);

    app.restore_last_session_from_library(false);

    assert!(!app.radio_dedicated_mode);
    assert_eq!(app.queue.len(), 1);
    assert_eq!(current(&app), "id0");
    assert!(app.playback.paused);
}
