use super::*;

#[test]
fn plain_down_collapses_library_selection_onto_the_cursor() {
    let mut app = app_with_three_favorites();
    // Build a range with Shift, then a plain Down collapses it (anchor follows the cursor).
    app.update(Msg::Key(shift(KeyCode::Down)));
    assert_eq!((app.library_ui.anchor, app.library_ui.selected), (0, 1));
    app.update(Msg::Key(key(KeyCode::Down)));
    assert_eq!(app.library_ui.selected, 2);
    assert_eq!(app.library_ui.anchor, 2, "plain nav collapses the range");
}

#[test]
fn shift_home_and_end_extend_library_selection_to_the_edges() {
    let mut app = app_with_three_favorites();
    app.library_ui.selected = 1;
    app.library_ui.anchor = 1;

    app.update(Msg::Key(shift(KeyCode::End)));
    assert_eq!(app.library_ui.anchor, 1);
    assert_eq!(
        app.library_ui.selected, 2,
        "Shift+End extends to the bottom"
    );

    app.library_ui.selected = 1;
    app.library_ui.anchor = 1;
    app.update(Msg::Key(shift(KeyCode::Home)));
    assert_eq!(app.library_ui.anchor, 1);
    assert_eq!(app.library_ui.selected, 0, "Shift+Home extends to the top");
}

#[test]
fn shift_down_extends_queue_selection_and_delete_removes_the_range() {
    let mut app = app_playing(5, 0);
    app.update(Msg::Key(key(KeyCode::Char('c')))); // open the queue window at the playing row
    assert!(app.queue_popup.open);
    assert_eq!((app.queue_popup.anchor, app.queue_popup.cursor), (0, 0));

    app.update(Msg::Key(shift(KeyCode::Down)));
    app.update(Msg::Key(shift(KeyCode::Down)));
    assert_eq!(app.queue_popup.anchor, 0, "queue anchor stays put");
    assert_eq!(app.queue_popup.cursor, 2, "queue cursor advanced");

    // Delete acts on the inclusive anchor..=cursor span (rows 0..=2), leaving 2 of 5.
    let mut cmds = app.update(Msg::Key(key(KeyCode::Delete)));
    assert_eq!(app.queue.len(), 5, "range removal waits for admission");
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(app.queue.len(), 2);
}

#[test]
fn nav_step_for_hold_ramps_up_with_hold_duration() {
    use std::time::Duration;
    assert_eq!(super::nav_step_for_hold(Duration::from_millis(0)), 1);
    assert_eq!(super::nav_step_for_hold(Duration::from_millis(399)), 1);
    assert_eq!(super::nav_step_for_hold(Duration::from_millis(400)), 2);
    assert_eq!(super::nav_step_for_hold(Duration::from_millis(999)), 2);
    assert_eq!(super::nav_step_for_hold(Duration::from_millis(1000)), 4);
    assert_eq!(super::nav_step_for_hold(Duration::from_millis(1999)), 4);
    assert_eq!(super::nav_step_for_hold(Duration::from_millis(2000)), 8);
    assert_eq!(super::nav_step_for_hold(Duration::from_secs(10)), 8);
}

#[test]
fn library_delete_cell_context_menu_can_add_that_row_to_the_queue() {
    let mut app = app_playing(1, 0);
    let playing = app.prefetch.loaded_video_id.clone();
    app.mode = Mode::Library;
    app.library_ui.tab = LibraryTab::Favorites;
    app.library_mut().favorites = vec![Song::remote("fav0", "Favorite Zero", "A", "3:00")];

    render_app(&app);
    let (col, row) = button_center(&app, MouseTarget::LibraryDel(0));
    let open_cmds = app.update(Msg::MouseRightClick { col, row });

    assert_eq!(app.library_ui.selected, 0);
    assert_no_load(&open_cmds);
    assert!(app.overlays.context_menu.is_some());
    assert!(!app.queue.video_ids().any(|v| v == "fav0"));

    // Library-song menus contain "Play now" followed by "Add to queue".
    let cmds = choose_context_menu_item(&mut app, 1);
    assert_no_load(&cmds);
    assert_eq!(app.prefetch.loaded_video_id, playing);
    assert!(app.queue.video_ids().any(|v| v == "fav0"));
    assert!(
        app.library.favorites.iter().any(|s| s.video_id == "fav0"),
        "choosing enqueue from the delete-cell menu must not delete the favorite"
    );
}

#[test]
fn q_closes_search_results_without_quitting_app() {
    let mut app = App::new(100);
    app.mode = Mode::Search;
    app.search.focus = SearchFocus::Results;
    app.search.results = songs(1);
    app.update(Msg::Key(key(KeyCode::Char('q'))));
    assert_eq!(app.mode, Mode::Player);
    assert!(!app.should_quit);
}
