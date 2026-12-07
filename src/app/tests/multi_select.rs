use super::*;

fn app_with_four_favorites() -> App {
    let mut app = App::new(100);
    app.library_mut().favorites = vec![
        Song::remote("a", "ta", "x", "0:10"),
        Song::remote("b", "tb", "x", "0:10"),
        Song::remote("c", "tc", "x", "0:10"),
        Song::remote("d", "td", "x", "0:10"),
    ];
    app.mode = Mode::Library;
    app.library_ui.tab = LibraryTab::Favorites;
    app
}

#[test]
fn drag_after_a_toggle_returns_to_range_mode() {
    let mut app = app_with_four_favorites();
    render_app(&app);
    let (c0, r0) = button_center(&app, MouseTarget::ListRow(0));
    let (c2, r2) = button_center(&app, MouseTarget::ListRow(2));
    let (c3, r3) = button_center(&app, MouseTarget::ListRow(3));

    app.update(Msg::MouseClick {
        col: c0,
        row: r0,
        multi: false,
    });
    app.update(Msg::MouseLeftUp);
    app.update(Msg::MouseClick {
        col: c2,
        row: r2,
        multi: true,
    });
    assert_eq!(app.selected_library_songs().len(), 2);

    // Dragging onto another row is a range gesture: picks yield to a fresh range
    // anchored at the first dragged-over row (a toggle click arms no drag session).
    app.update(Msg::MouseDrag { col: c3, row: r3 });
    assert!(app.library_ui.picked.is_empty(), "drag clears the picks");
    assert_eq!((app.library_ui.selected, app.library_ui.anchor), (3, 3));
    let ids: Vec<String> = app
        .selected_library_songs()
        .iter()
        .map(|s| s.video_id.clone())
        .collect();
    assert_eq!(ids, ["d"], "the fresh drag range replaces the picks");
}

fn app_with_search_results(n: usize) -> App {
    let mut app = App::new(100);
    app.mode = Mode::Search;
    app.search.results = songs(n);
    app.search.focus = SearchFocus::Results;
    app
}

fn app_with_one_search_pick_off_cursor() -> App {
    let mut app = app_with_search_results(3);
    // Toggle row 2 on and back off. The remaining picked row is 0, while the cursor stays
    // where the last toggle happened (row 2).
    app.search_toggle_pick(2);
    app.search_toggle_pick(2);
    assert_eq!(app.search_selection_indices(), vec![0]);
    assert_eq!(app.search.selected, 2);
    app
}

#[test]
fn search_click_anchors_and_drag_extends_the_range() {
    let mut app = app_with_search_results(4);
    render_app(&app);
    let (c0, r0) = button_center(&app, MouseTarget::ListRow(0));
    let (c2, r2) = button_center(&app, MouseTarget::ListRow(2));

    app.update(Msg::MouseClick {
        col: c0,
        row: r0,
        multi: false,
    });
    assert_eq!((app.search.selected, app.search.anchor), (0, 0));
    app.update(Msg::MouseDrag { col: c2, row: r2 });
    assert_eq!(
        (app.search.selected, app.search.anchor),
        (2, 0),
        "drag extends while the anchor stays put"
    );
    assert_eq!(app.selected_search_songs().len(), 3);

    // Release, then a fresh drag starts its own range (no stale anchor).
    app.update(Msg::MouseLeftUp);
    app.update(Msg::MouseDrag { col: c2, row: r2 });
    assert_eq!((app.search.selected, app.search.anchor), (2, 2));
}

#[test]
fn search_shift_nav_extends_like_the_library() {
    let mut app = app_with_search_results(4);
    app.update(Msg::Key(shift(KeyCode::Down)));
    app.update(Msg::Key(shift(KeyCode::Down)));
    assert_eq!((app.search.selected, app.search.anchor), (2, 0));
    assert_eq!(app.selected_search_songs().len(), 3);

    // Plain nav collapses the range onto the cursor.
    app.update(Msg::Key(key(KeyCode::Down)));
    assert_eq!((app.search.selected, app.search.anchor), (3, 3));
    assert_eq!(app.selected_search_songs().len(), 1);
}

#[test]
fn search_ctrl_click_toggles_and_enter_plays_the_selection() {
    let mut app = app_with_search_results(4);
    render_app(&app);
    let (c0, r0) = button_center(&app, MouseTarget::ListRow(0));
    let (c2, r2) = button_center(&app, MouseTarget::ListRow(2));

    app.update(Msg::MouseClick {
        col: c0,
        row: r0,
        multi: false,
    });
    app.update(Msg::MouseLeftUp);
    app.update(Msg::MouseClick {
        col: c2,
        row: r2,
        multi: true,
    });
    let ids: Vec<String> = app
        .selected_search_songs()
        .iter()
        .map(|s| s.video_id.clone())
        .collect();
    assert_eq!(ids.len(), 2, "rows 0 and 2 are selected");

    // Enter prepares the whole multi-selection as one player transaction. The queue projection
    // stays untouched until the runtime admits that transaction.
    let mut cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    assert!(app.queue.is_empty(), "queue replacement is admission-gated");
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(app.queue.len(), 2, "both selected results were queued");
    let queued: Vec<String> = app
        .queue
        .ordered_iter()
        .map(|s| s.video_id.clone())
        .collect();
    assert_eq!(queued, ids);
}

#[test]
fn every_single_search_action_uses_the_lone_picked_row_instead_of_the_cursor() {
    let mut app = app_with_one_search_pick_off_cursor();
    let cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    assert_loads_video(&cmds, "id0");

    let mut app = app_with_one_search_pick_off_cursor();
    let mut cmds = app.update(Msg::Key(key(KeyCode::Char('\\'))));
    assert!(app.queue.is_empty(), "idle enqueue is admission-gated");
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(current(&app), "id0", "enqueue must use the picked row");

    let mut app = app_with_one_search_pick_off_cursor();
    let cmds = app.update(Msg::Key(key(KeyCode::Char('d'))));
    assert!(
        matches!(
            cmds.as_slice(),
            [Cmd::Download(DownloadCmd::Start(song))] if song.video_id == "id0"
        ),
        "download must use the picked row"
    );

    let mut app = app_with_one_search_pick_off_cursor();
    app.update(Msg::Key(key(KeyCode::Char('p'))));
    assert_eq!(
        app.playlist_picker.as_ref().expect("playlist picker").songs[0].video_id,
        "id0"
    );

    let mut app = app_with_one_search_pick_off_cursor();
    app.update(Msg::Key(key(KeyCode::Char('f'))));
    assert!(
        app.library.is_favorite("id0"),
        "favorite must use the picked row"
    );
    assert!(
        !app.library.is_favorite("id2"),
        "cursor row must remain untouched"
    );
}

#[test]
fn search_matching_double_click_restores_and_plays_pre_click_selection() {
    let mut app = app_with_search_results(4);
    app.search_toggle_pick(2);
    render_app(&app);
    let (c2, r2) = button_center(&app, MouseTarget::ListRow(2));

    app.update(Msg::MouseClick {
        col: c2,
        row: r2,
        multi: false,
    });
    assert_eq!(app.search_selection_indices(), vec![2]);
    app.update(Msg::MouseLeftUp);
    let mut cmds = app.update(Msg::MouseDoubleClick { col: c2, row: r2 });
    assert!(app.queue.is_empty(), "double-click play is admission-gated");
    admit_player_transition(&mut app, &mut cmds);
    let queued: Vec<&str> = app
        .queue
        .ordered_iter()
        .map(|s| s.video_id.as_str())
        .collect();
    assert_eq!(queued, ["id0", "id2"]);
}

#[test]
fn library_matching_double_click_restores_and_plays_pre_click_selection() {
    let mut app = app_with_four_favorites();
    app.library_toggle_pick(2);
    render_app(&app);
    let (c2, r2) = button_center(&app, MouseTarget::ListRow(2));

    app.update(Msg::MouseClick {
        col: c2,
        row: r2,
        multi: false,
    });
    assert_eq!(app.library_selection_indices(), vec![2]);
    app.update(Msg::MouseLeftUp);
    let mut cmds = app.update(Msg::MouseDoubleClick { col: c2, row: r2 });
    assert!(app.queue.is_empty(), "double-click play is admission-gated");
    admit_player_transition(&mut app, &mut cmds);
    let queued: Vec<&str> = app
        .queue
        .ordered_iter()
        .map(|s| s.video_id.as_str())
        .collect();
    assert_eq!(queued, ["a", "c"]);
}
