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
