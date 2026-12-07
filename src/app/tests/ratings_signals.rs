use super::*;

#[test]
fn rating_radio_toggles_radio_favorite_without_signals() {
    let mut app = App::new(100);
    let station = radio_station("station-like");
    app.queue.set(vec![station], 0);
    app.mode = Mode::Player;
    let mut load = app.load_song(app.queue.current().cloned());
    admit_player_transition(&mut app, &mut load);

    let cmds = app.update(Msg::Key(key(KeyCode::Char('f'))));

    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Library)))
    );
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Signals)))
    );
    assert!(app.library.favorites.is_empty());
    assert!(app.library.is_radio_favorite("rad:station-like"));
    assert!(!app.signals.is_disliked("rad:station-like"));
    assert_eq!(
        app.library.radios.front().map(|s| s.video_id.as_str()),
        Some("rad:station-like")
    );

    app.mode = Mode::Library;
    app.library_ui.tab = LibraryTab::RadioFavorites;
    assert!(app.library_rows().is_empty());

    let mut cmds = app.apply_radio_mode_confirm(RadioModeConfirm::Enter);
    admit_player_transition(&mut app, &mut cmds);
    app.mode = Mode::Library;
    app.library_ui.tab = LibraryTab::RadioFavorites;
    assert_eq!(row_ids(&app), vec!["rad:station-like"]);
    app.library_ui.tab = LibraryTab::Radio;
    assert!(app.library_rows().is_empty());

    app.mode = Mode::Player;
    app.queue.set(vec![radio_station("station-like")], 0);
    let mut load = app.load_song(app.queue.current().cloned());
    admit_player_transition(&mut app, &mut load);
    let cmds = app.update(Msg::Key(key(KeyCode::Char('f'))));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Library)))
    );
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Signals)))
    );
    assert!(!app.library.is_radio_favorite("rad:station-like"));

    app.mode = Mode::Library;
    app.library_ui.tab = LibraryTab::RadioFavorites;
    assert!(app.library_rows().is_empty());
    app.library_ui.tab = LibraryTab::Radio;
    assert_eq!(row_ids(&app), vec!["rad:station-like"]);
}
