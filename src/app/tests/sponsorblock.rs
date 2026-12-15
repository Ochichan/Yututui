use super::*;

fn has_fetch(cmds: &[Cmd], id: &str) -> bool {
    cmds.iter().any(
        |cmd| matches!(cmd, Cmd::Fetch(FetchCmd::SponsorBlock(request)) if request.video_id == id),
    )
}

fn load_current(app: &mut App) -> Vec<Cmd> {
    let song = app.queue.current().cloned();
    let mut cmds = app.load_song(song);
    admit_player_transition(app, &mut cmds);
    cmds
}

#[test]
fn load_requests_segments_only_when_the_setting_is_on() {
    let mut off = App::new(100);
    off.queue.set(songs(2), 0);
    assert!(!has_fetch(&load_current(&mut off), "id0"));

    let mut on = App::new(100);
    on.config.streaming.skip_non_music = Some(true);
    on.queue.set(songs(2), 0);
    assert!(has_fetch(&load_current(&mut on), "id0"));
}

#[test]
fn segment_arrival_invalidates_the_seekbar_only_for_the_loaded_track() {
    let mut app = App::new(100);
    app.config.streaming.skip_non_music = Some(true);
    app.queue.set(songs(2), 0);
    let _ = load_current(&mut app);
    app.dirty = false;
    for (id, expected_dirty) in [("id1", false), ("id0", true)] {
        let segments = crate::sponsorblock::sanitize(&[(20.0, 40.0)], None);
        let event = crate::sponsorblock::SponsorBlockEvent::Result {
            video_id: id.to_owned(),
            segments: segments.clone(),
        };
        assert!(app.handle_sponsorblock_event(event).is_empty());
        assert_eq!(app.dirty, expected_dirty, "segment result for {id}");
        if expected_dirty {
            assert_eq!(app.sponsorblock_segments(), segments);
        } else {
            assert!(app.sponsorblock_segments().is_empty());
        }
    }
}
