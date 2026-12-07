use super::*;

#[test]
fn esc_backs_out_of_an_opened_playlist() {
    let mut app = app_with_playlists();
    app.update(Msg::Key(key(KeyCode::Enter)));
    assert!(app.library_ui.open_playlist.is_some());
    app.update(Msg::Key(key(KeyCode::Esc)));
    assert!(app.library_ui.open_playlist.is_none());
    assert_eq!(app.mode, Mode::Library);
}

#[test]
fn a_on_the_playlist_root_plays_that_playlist_as_a_fresh_queue() {
    let mut app = app_with_playlists();
    app.update(Msg::Key(key(KeyCode::Down))); // cursor to "Beta"
    let mut cmds = app.update(Msg::Key(key(KeyCode::Char('a'))));
    assert_eq!(app.mode, Mode::Library, "mode changes only after admission");
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(app.mode, Mode::Player);
    assert_eq!(app.queue.len(), 1);
    assert_eq!(current(&app), "b1");
    assert_loads_video(&cmds, "b1");
}

#[test]
fn delete_on_the_playlist_root_asks_then_deletes_on_confirm() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_with_playlists();
    app.update(Msg::Key(key(KeyCode::Delete)));
    // Nothing deleted yet — the modal is pending.
    assert_eq!(
        app.library_ui.confirm_playlist_delete.as_deref(),
        Some("alpha")
    );
    assert_eq!(app.playlists.list().len(), 2);

    let cmds = app.update(Msg::Key(key(KeyCode::Char('y'))));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Playlists)))
    );
    assert!(app.library_ui.confirm_playlist_delete.is_none());
    assert_eq!(app.playlists.list().len(), 1);
    assert!(app.playlists.find("alpha").is_none());
    assert!(app.status.text.contains("Deleted playlist"));
}

#[test]
fn any_other_key_cancels_the_playlist_delete_confirm() {
    let mut app = app_with_playlists();
    app.update(Msg::Key(key(KeyCode::Delete)));
    assert!(app.library_ui.confirm_playlist_delete.is_some());
    let cmds = app.update(Msg::Key(key(KeyCode::Char('x'))));
    assert!(
        cmds.iter()
            .all(|c| !matches!(c, Cmd::Persist(PersistCmd::Playlists)))
    );
    assert!(app.library_ui.confirm_playlist_delete.is_none());
    assert_eq!(app.playlists.list().len(), 2);
}

#[test]
fn delete_in_the_drilldown_removes_the_song_from_the_playlist() {
    let mut app = app_with_playlists();
    app.update(Msg::Key(key(KeyCode::Enter))); // open "Alpha"
    let cmds = app.update(Msg::Key(key(KeyCode::Delete))); // remove a1, no confirm
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Playlists)))
    );
    assert_eq!(app.library_ui.open_playlist.as_deref(), Some("alpha"));
    assert_eq!(row_ids(&app), vec!["a2"]);
    assert_eq!(app.playlists.find("alpha").unwrap().songs.len(), 1);
}

#[test]
fn n_opens_the_create_popup_and_enter_creates_and_selects() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_with_playlists();
    app.update(Msg::Key(key(KeyCode::Char('n'))));
    assert_eq!(app.library_ui.create_input.as_deref(), Some(""));

    for c in "My Mix".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }
    assert_eq!(app.library_ui.create_input.as_deref(), Some("My Mix"));

    let cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Playlists)))
    );
    assert!(app.library_ui.create_input.is_none());
    assert!(app.playlists.find("My Mix").is_some());
    // The cursor lands on the new playlist (appended last).
    assert_eq!(app.library_ui.selected, 2);
    assert!(app.status.text.contains("Created playlist"));
}

#[test]
fn ctrl_backspace_edits_both_playlist_name_inputs() {
    let mut create = app_with_playlists();
    create.update(Msg::Key(key(KeyCode::Char('n'))));
    for c in "Road Trip".chars() {
        create.update(Msg::Key(key(KeyCode::Char(c))));
    }
    create.update(Msg::Key(ctrl(KeyCode::Backspace)));
    assert_eq!(create.library_ui.create_input.as_deref(), Some("Road "));

    let mut picker = app_with_picker_fixture();
    picker.update(Msg::Key(key(KeyCode::Char('p'))));
    picker.update(Msg::Key(key(KeyCode::Char('n'))));
    for c in "Night Drive".chars() {
        picker.update(Msg::Key(key(KeyCode::Char(c))));
    }
    picker.update(Msg::Key(ctrl(KeyCode::Backspace)));
    assert_eq!(
        picker
            .playlist_picker
            .as_ref()
            .and_then(|picker| picker.naming.as_deref()),
        Some("Night ")
    );
}

#[test]
fn blank_create_popup_enter_hints_instead_of_creating() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_with_playlists();
    app.update(Msg::Key(key(KeyCode::Char('n'))));
    let cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    assert!(
        cmds.iter()
            .all(|c| !matches!(c, Cmd::Persist(PersistCmd::Playlists)))
    );
    // The popup stays open for a correction.
    assert!(app.library_ui.create_input.is_some());
    assert_eq!(app.playlists.list().len(), 2);
    assert!(app.status.text.contains("Enter a playlist name"));
}

#[test]
fn backslash_on_the_playlist_root_enqueues_the_whole_playlist() {
    // Playing state, so the enqueue is a pure append (idle enqueues start playback).
    let mut app = app_playing(1, 0);
    app.playlists_mut().create("Alpha");
    app.playlists_mut()
        .add("Alpha", fsong("a1", "Song A1", "X"));
    app.playlists_mut()
        .add("Alpha", fsong("a2", "Song A2", "Y"));
    open_library_tab(&mut app, LibraryTab::Playlists);
    let before = app.queue.len();

    let cmds = app.update(Msg::Key(key(KeyCode::Char('\\'))));
    assert_no_load(&cmds); // no interruption
    assert_eq!(app.queue.len(), before + 2); // both "Alpha" tracks
    assert_eq!(app.mode, Mode::Library); // enqueue never leaves the screen
}

#[test]
fn playlists_reload_reconciles_a_dangling_drilldown() {
    let mut app = app_with_playlists();
    app.update(Msg::Key(key(KeyCode::Enter))); // open "Alpha"
    assert!(app.library_ui.open_playlist.is_some());
    // Simulate an external rewrite (finished transfer job) that dropped "alpha".
    app.playlists = Arc::new(crate::playlists::Playlists::default());
    app.reconcile_playlists_reload();
    assert!(app.library_ui.open_playlist.is_none());
    assert_eq!(app.library_ui.selected, 0);
}

/// Favorites tab with two tracks and one existing playlist ("Mix").

#[test]
fn adding_a_duplicate_reports_already_there_without_saving() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_with_picker_fixture();
    app.update(Msg::Key(key(KeyCode::Char('p'))));
    app.update(Msg::Key(key(KeyCode::Enter))); // first add
    app.update(Msg::Key(key(KeyCode::Char('p'))));
    let cmds = app.update(Msg::Key(key(KeyCode::Enter))); // same song again
    assert!(
        cmds.iter()
            .all(|c| !matches!(c, Cmd::Persist(PersistCmd::Playlists)))
    );
    assert_eq!(app.playlists.find("Mix").unwrap().songs.len(), 1);
    assert!(app.status.text.contains("Already in playlist"));
}

#[test]
fn picker_n_creates_a_playlist_and_adds_in_one_go() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_with_picker_fixture();
    app.update(Msg::Key(key(KeyCode::Char('p'))));
    app.update(Msg::Key(key(KeyCode::Char('n')))); // jump to the name entry
    assert!(app.playlist_picker.as_ref().unwrap().naming.is_some());
    for c in "Road".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }
    let cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Playlists)))
    );
    assert!(app.playlist_picker.is_none());
    assert_eq!(app.playlists.find("Road").unwrap().songs.len(), 1);
}

#[test]
fn picker_esc_backs_out_of_naming_then_closes() {
    let mut app = app_with_picker_fixture();
    app.update(Msg::Key(key(KeyCode::Char('p'))));
    app.update(Msg::Key(key(KeyCode::Char('n'))));
    app.update(Msg::Key(key(KeyCode::Esc)));
    let picker = app.playlist_picker.as_ref().expect("back to the list");
    assert!(picker.naming.is_none());
    app.update(Msg::Key(key(KeyCode::Esc)));
    assert!(app.playlist_picker.is_none());
    assert!(app.playlists.find("Mix").unwrap().songs.is_empty()); // nothing added
}

#[test]
fn shift_p_on_the_player_picks_up_the_current_track() {
    let mut app = app_playing(2, 0);
    app.playlists_mut().create("Mix");
    app.update(Msg::Key(key(KeyCode::Char('P'))));
    let picker = app.playlist_picker.as_ref().expect("picker open");
    assert_eq!(picker.songs[0].video_id, "id0");
    app.update(Msg::Key(key(KeyCode::Enter)));
    assert_eq!(app.playlists.find("Mix").unwrap().songs[0].video_id, "id0");
    assert_eq!(app.mode, Mode::Player); // adding never leaves the screen
}

#[test]
fn mouse_tab_click_on_playlists_also_nudges() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = App::new(100);
    app.update(Msg::Key(key(KeyCode::Char('l'))));
    app.on_mouse_target(MouseTarget::LibraryTab(LibraryTab::Playlists));
    assert_eq!(app.library_ui.tab, LibraryTab::Playlists);
    assert!(app.status.text.contains("create a new playlist"));
}
