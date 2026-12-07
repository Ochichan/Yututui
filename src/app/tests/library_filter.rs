use super::*;

#[test]
fn enter_commits_filter_and_esc_clears_it() {
    let mut app = app_with_favorites(vec![
        fsong("a", "Lovely", "Billie Eilish"),
        fsong("b", "Bad Guy", "Billie Eilish"),
    ]);
    app.update(Msg::Key(key(KeyCode::Char('/'))));
    app.update(Msg::Key(key(KeyCode::Char('l'))));
    app.update(Msg::Key(key(KeyCode::Char('o'))));

    // Enter commits: stop editing, keep the filter applied.
    app.update(Msg::Key(key(KeyCode::Enter)));
    assert!(!app.library_ui.filter_editing);
    assert_eq!(app.library_ui.filter_query, "lo");
    assert_eq!(app.library_len(), 1);
    assert_eq!(app.mode, Mode::Library);

    // Esc with a committed filter clears it (full list back) and stays in the Library.
    app.update(Msg::Key(key(KeyCode::Esc)));
    assert!(app.library_ui.filter_query.is_empty());
    assert_eq!(app.mode, Mode::Library);
    assert_eq!(app.library_len(), 2);
}

#[test]
fn library_and_search_popup_filters_insert_at_the_word_cursor() {
    let mut library = app_with_favorites(vec![fsong("a", "One", "Artist")]);
    library.update(Msg::Key(key(KeyCode::Char('/'))));
    for c in "one two".chars() {
        library.update(Msg::Key(key(KeyCode::Char(c))));
    }
    library.update(Msg::Key(ctrl(KeyCode::Left)));
    library.update(Msg::Key(key(KeyCode::Char('X'))));
    assert_eq!(library.library_ui.filter_query, "one Xtwo");

    let mut search = app_with_search_results();
    search.update(Msg::Key(key(KeyCode::Char('/'))));
    for c in "billie eilish".chars() {
        search.update(Msg::Key(key(KeyCode::Char(c))));
    }
    search.update(Msg::Key(ctrl(KeyCode::Left)));
    search.update(Msg::Key(key(KeyCode::Char('X'))));
    assert_eq!(search.search_filter.query, "billie Xeilish");
}

/// Search screen with three results loaded; results arrival focuses the list.

#[test]
fn slash_opens_the_filter_popup_and_typing_narrows_it() {
    let mut app = app_with_search_results();
    app.update(Msg::Key(key(KeyCode::Char('/'))));
    assert!(app.search_filter.open);
    // The popup opens fresh: empty query shows the full result set.
    assert_eq!(filter_row_ids(&app), vec!["a", "b", "c"]);

    // Case-insensitive title/artist matching, exactly like the Library filter.
    for c in "BILLIE".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }
    assert_eq!(app.search_filter.query, "BILLIE");
    assert_eq!(filter_row_ids(&app), vec!["a", "b"]);
    assert_eq!(app.search_filter.cursor, 0);

    // A query with no matches leaves the popup open (still refining); Enter is a no-op.
    for c in " zzz".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }
    assert!(filter_row_ids(&app).is_empty());
    let cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    assert!(cmds.is_empty());
    assert!(app.search_filter.open);
    assert_eq!(app.mode, Mode::Search);

    // Backspace re-widens.
    for _ in 0..4 {
        app.update(Msg::Key(key(KeyCode::Backspace)));
    }
    assert_eq!(filter_row_ids(&app), vec!["a", "b"]);
}

#[test]
fn filter_popup_esc_closes_without_acting() {
    let mut app = app_with_search_results();
    app.update(Msg::Key(key(KeyCode::Char('/'))));
    for c in "anti".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }
    let cmds = app.update(Msg::Key(key(KeyCode::Esc)));
    assert!(cmds.is_empty());
    assert!(!app.search_filter.open);
    assert!(app.search_filter.query.is_empty());
    assert_eq!(app.mode, Mode::Search);
    assert_eq!(app.queue.len(), 0);
}

#[test]
fn filter_button_opens_the_popup_and_clicking_rows_selects_and_plays() {
    let mut app = app_with_search_results();
    // The `⌕ Filter` button is registered on render and opens the popup.
    click_target(&mut app, MouseTarget::SearchFilterOpen);
    assert!(app.search_filter.open);
    // Single-click a popup row: the popup cursor moves there, nothing plays yet.
    let cmds = click_target(&mut app, MouseTarget::SearchFilterRow(1));
    assert!(cmds.is_empty());
    assert!(app.search_filter.open);
    assert_eq!(app.search_filter.cursor, 1);
    // Double-click plays it and closes the popup, landing the main cursor on the row.
    let mut cmds = double_click_target(&mut app, MouseTarget::SearchFilterRow(1));
    assert!(!app.search_filter.open);
    assert_eq!(app.search.selected, 1);
    assert_loads_video(&cmds, "b");
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(app.mode, Mode::Player);
}

#[test]
fn filter_popup_right_click_menu_can_enqueue_without_closing() {
    // Something is already playing, so opening the menu and enqueueing must not interrupt it.
    let mut app = app_playing(2, 0);
    app.mode = Mode::Search;
    app.update(Msg::Search(SearchMsg::Results {
        request_id: app.search.request_id,
        query: "x".to_owned(),
        source: SearchSource::Youtube,
        timed_out: false,
        songs: vec![fsong("r0", "R0", "A"), fsong("r1", "R1", "B")],
    }));
    app.update(Msg::Key(key(KeyCode::Char('/'))));
    assert!(app.search_filter.open);
    render_app(&app);
    let (col, row) = button_center(&app, MouseTarget::SearchFilterRow(1));
    let before = app.queue.len();
    let open_cmds = app.update(Msg::MouseRightClick { col, row });
    assert!(open_cmds.is_empty());
    assert!(app.overlays.context_menu.is_some());
    assert_eq!(
        app.queue.len(),
        before,
        "opening the menu is side-effect free"
    );

    // Search menus contain "Play now" followed by "Add to queue".
    let cmds = choose_context_menu_item(&mut app, 1);
    assert_no_load(&cmds);
    assert_eq!(app.queue.len(), before + 1);
    assert!(app.search_filter.open);
    assert_eq!(app.search_filter.cursor, 1);
}

#[test]
fn filter_popup_click_outside_closes_it() {
    let mut app = app_with_search_results();
    app.update(Msg::Key(key(KeyCode::Char('/'))));
    render_app(&app);
    // (0, 0) is the screen corner, well outside the centered popup.
    app.update(Msg::MouseClick {
        col: 0,
        row: 0,
        multi: false,
    });
    assert!(!app.search_filter.open);
    assert_eq!(app.mode, Mode::Search);
}

#[test]
fn filter_popup_wheel_scrolls_its_own_viewport() {
    let mut app = App::new(100);
    app.mode = Mode::Search;
    let songs = (0..40)
        .map(|i| fsong(&format!("id{i}"), &format!("Song {i}"), "A"))
        .collect();
    app.update(Msg::Search(SearchMsg::Results {
        request_id: app.search.request_id,
        query: "x".to_owned(),
        source: SearchSource::Youtube,
        timed_out: false,
        songs,
    }));
    app.update(Msg::Key(key(KeyCode::Char('/'))));
    render_app(&app); // records the popup viewport + rect
    let (col, row) = app
        .search_filter
        .rect
        .get()
        .map(|r| (r.x + r.width / 2, r.y + r.height / 2))
        .expect("an open popup rect");
    app.update(Msg::MouseScroll {
        up: false,
        col,
        row,
        ctrl: false,
    });
    assert!(app.search_filter.scroll.offset() > 0);
    // The main results viewport underneath did not move.
    assert_eq!(app.bridges.search_scroll.offset(), 0);
}

#[test]
fn esc_while_editing_cancels_the_filter() {
    let mut app = app_with_favorites(vec![fsong("a", "One", "x"), fsong("b", "Two", "x")]);
    app.update(Msg::Key(key(KeyCode::Char('/'))));
    app.update(Msg::Key(key(KeyCode::Char('o'))));
    app.update(Msg::Key(key(KeyCode::Char('n')))); // "on" matches "One" only
    assert_eq!(app.library_len(), 1);
    app.update(Msg::Key(key(KeyCode::Esc)));
    assert!(!app.library_ui.filter_editing);
    assert!(app.library_ui.filter_query.is_empty());
    assert_eq!(app.library_len(), 2);
}
