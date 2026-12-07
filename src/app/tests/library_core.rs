use super::*;

fn render_window_ids(app: &App, start: usize, visible: usize) -> Vec<String> {
    app.library_render_window(start, visible)
        .into_iter()
        .flatten()
        .map(|song| song.video_id.clone())
        .collect()
}

#[test]
fn playlist_render_window_handles_empty_and_small_lists() {
    let mut app = App::new(100);
    let empty_id = app.playlists_mut().create("Empty").unwrap();
    app.mode = Mode::Library;
    app.library_ui.tab = LibraryTab::Playlists;
    app.library_ui.open_playlist = Some(empty_id.clone());

    assert_eq!(app.library_rows_len(), 0);
    assert!(app.library_render_window(0, 8).is_empty());

    app.playlists_mut()
        .add(&empty_id, fsong("first", "First", "Artist"));
    app.playlists_mut()
        .add(&empty_id, fsong("second", "Second", "Artist"));
    assert_eq!(app.library_rows_len(), 2);
    assert_eq!(
        render_window_ids(&app, 0, 8),
        vec!["first".to_owned(), "second".to_owned()]
    );
    assert!(app.library_render_window(2, 8).is_empty());
}

#[test]
fn f_toggles_favorite_of_current_track() {
    let mut app = app_playing(3, 0); // playing "id0"
    assert!(!app.library.is_favorite("id0"));
    let cmds = app.update(Msg::Key(key(KeyCode::Char('f'))));
    assert!(app.library.is_favorite("id0"));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Library)))
    );
    app.update(Msg::Key(key(KeyCode::Char('f')))); // toggle off
    assert!(!app.library.is_favorite("id0"));
}

#[test]
fn library_tab_toggles_and_unfavorite_fixes_selection() {
    let mut app = app_playing(1, 0);
    app.library_mut().toggle_favorite(&songs(1)[0]); // favorites = [id0]
    app.update(Msg::Key(key(KeyCode::Char('l'))));
    assert_eq!(app.library_ui.tab, LibraryTab::All);
    app.update(Msg::Key(key(KeyCode::Tab)));
    assert_eq!(app.library_ui.tab, LibraryTab::Favorites);
    app.update(Msg::Key(key(KeyCode::Tab)));
    assert_eq!(app.library_ui.tab, LibraryTab::History);
    app.update(Msg::Key(key(KeyCode::BackTab)));
    assert_eq!(app.library_ui.tab, LibraryTab::Favorites);
    // Unfavorite the only entry: selection clamps to 0, list empties.
    app.update(Msg::Key(key(KeyCode::Char('f'))));
    assert_eq!(app.library_ui.selected, 0);
    assert!(app.library.favorites.is_empty());
}
