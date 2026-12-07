use super::*;

fn streaming_app_with_duplicate_current() -> App {
    let mut app = App::new(100);
    let tracks = vec![
        Song::remote("id0", "t0", "Alpha", "0:10"),
        Song::remote("id1", "t1", "Beta", "0:10"),
        Song::remote("id0", "t0 copy", "Alpha", "0:10"),
    ];
    app.queue.set(tracks, 0);
    app.mode = Mode::Player;
    let song = app.queue.current().cloned();
    let mut cmds = app.load_song(song);
    admit_player_transition(&mut app, &mut cmds);
    app.autoplay_streaming = true;
    app.ai.available = false;
    app.config.streaming.ai.enabled = false;
    app
}

#[test]
fn station_card_opens_and_esc_closes_while_streaming() {
    let mut app = streaming_app_with_duplicate_current();
    app.update(Msg::Key(key(KeyCode::Char('e'))));
    assert!(app.overlays.station_card.is_some());
    app.update(Msg::Key(key(KeyCode::Esc)));
    assert!(app.overlays.station_card.is_none());
}

#[test]
fn station_card_e_closes_without_typing_into_the_field() {
    let mut app = streaming_app_with_duplicate_current();
    app.update(Msg::Key(key(KeyCode::Char('e'))));
    assert!(app.overlays.station_card.is_some());
    app.update(Msg::Key(key(KeyCode::Char('e'))));
    assert!(app.overlays.station_card.is_none());
}

#[test]
fn station_card_enter_seeds_the_current_artist() {
    let mut app = streaming_app_with_duplicate_current();
    app.update(Msg::Key(key(KeyCode::Char('e'))));
    let cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    assert_eq!(app.streaming.taste.counts().seeds, 1);
    assert!(
        cmds.iter()
            .any(|cmd| matches!(cmd, Cmd::StreamingFallback { .. })),
        "a seed edit force-refills the live station"
    );
}

#[test]
fn empty_artist_ban_does_not_write_taste() {
    let mut app = App::new(100);
    app.queue
        .set(vec![Song::remote("bare", "Untitled", "", "0:10")], 0);
    app.mode = Mode::Player;
    let song = app.queue.current().cloned();
    let mut cmds = app.load_song(song);
    admit_player_transition(&mut app, &mut cmds);
    app.autoplay_streaming = true;

    app.update(Msg::Key(key(KeyCode::Char('A'))));
    assert!(app.streaming.taste.counts().is_empty());
    assert_eq!(current(&app), "bare");
}
