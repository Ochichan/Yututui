use super::*;

#[test]
fn zoom_clamps_at_both_ends_with_a_toast_and_no_save() {
    let mut app = app_playing(1, 0);
    app.zoom.set_mode(crate::zoom::ZoomMode::Osc66);
    app.zoom.set(300);
    app.config.text_zoom = Some(300);

    let cmds = app.update(Msg::Key(ctrl(KeyCode::Char('='))));
    assert_eq!(app.zoom.percent(), 300);
    assert!(cmds.is_empty(), "at max: no config churn, just a toast");
    assert!(!app.status.text.is_empty());

    app.zoom.set(100);
    let cmds = app.update(Msg::Key(ctrl(KeyCode::Char('-'))));
    assert_eq!(app.zoom.percent(), 100);
    assert!(cmds.is_empty());
}

#[test]
fn zoom_on_unsupported_terminal_explains_itself_and_stays_at_1() {
    let mut app = app_playing(1, 0);
    assert!(!app.zoom.supported(), "mode defaults to unsupported");

    let cmds = app.update(Msg::Key(ctrl(KeyCode::Char('='))));
    assert_eq!(app.zoom.scale(), 1);
    assert!(cmds.is_empty());
    assert!(
        !app.status.text.is_empty(),
        "a cheat-sheet-advertised key must never be silently dead"
    );
}

#[test]
fn zoomed_kitty_track_change_without_overlay_requests_one_full_clear() {
    let mut app = app_playing(2, 0);
    app.zoom.set_mode(crate::zoom::ZoomMode::Osc66);
    app.zoom.set(125);
    configure_test_art_picker(&mut app, ratatui_image::picker::ProtocolType::Kitty);
    let (tx, mut rx) = tokio::sync::mpsc::channel(8);
    app.set_art_resize_tx(tx);
    let video_id = app.queue.current().unwrap().video_id.clone();
    app.set_artwork(video_id, Some(image::DynamicImage::new_rgba8(32, 32)));
    assert_eq!(
        app.art.overlay_mask, 0,
        "regression requires no popup/overlay"
    );

    let _ = render_app_buffer(&app, 100, 30);
    let request = rx
        .try_recv()
        .expect("first render queues the direct Kitty encode");
    app.apply_artwork_resize(request.resize_encode().unwrap());
    let rendered = render_app_buffer(&app, 100, 30);
    assert!(
        rendered
            .content()
            .iter()
            .any(|cell| cell.symbol().contains("a=T") && cell.symbol().contains("C=1")),
        "sanity: a direct Kitty placement may now exist in the terminal"
    );
    assert!(
        !app.take_clear_before_draw(),
        "drawing supported zoomed art does not cause steady-frame clears"
    );

    let mut cmds = app.advance(false);
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(
        app.queue.current().map(|song| song.video_id.as_str()),
        Some("id1")
    );
    assert!(
        !app.art_active(),
        "old track art is dropped before the new fetch returns"
    );
    assert!(
        app.take_clear_before_draw(),
        "dropping the old random-id direct placement requests a full clear"
    );
    assert!(
        !app.take_clear_before_draw(),
        "without an overlay the direct-placement clear remains one-shot"
    );
}

#[test]
fn sixel_album_art_uses_decdhl_physical_rows() {
    let mut app = app_playing(1, 0);
    app.zoom.set_mode(crate::zoom::ZoomMode::Decdhl);
    make_test_art_active(&mut app, ratatui_image::picker::ProtocolType::Sixel);

    app.update(Msg::Key(ctrl(KeyCode::Char('='))));

    assert!(app.art_active(), "Sixel raster joins DECDHL zoom");
    assert_eq!(
        app.art_render_scale(),
        ratatui_image::RenderScale::Uniform {
            factor: 2,
            double_width_lines: true,
        }
    );
}

#[test]
fn mismatched_native_album_art_stays_hidden_until_scale_one() {
    let mut app = app_playing(1, 0);
    app.zoom.set_mode(crate::zoom::ZoomMode::Osc66);
    make_test_art_active(&mut app, ratatui_image::picker::ProtocolType::Sixel);
    assert!(app.art_active(), "sanity: art shows at scale 1");

    app.update(Msg::Key(ctrl(KeyCode::Char('='))));
    assert!(
        !app.art_active(),
        "Sixel cannot follow an OSC 66 placement grid"
    );
    assert_eq!(app.art_render_scale(), ratatui_image::RenderScale::Normal);

    app.update(Msg::Key(ctrl(KeyCode::Char('-'))));
    assert!(app.art_active(), "art returns at scale 1");
}

/// Render the UI into a TestBackend of the given size and return the registered mouse
/// targets plus the first screen row as text (the nav strip).

#[test]
fn search_rows_keep_alignment_when_selection_scrolls_off() {
    let mut app = App::new(100);
    app.mode = Mode::Search;
    app.search.focus = SearchFocus::Results;
    app.search.results = songs(40);
    app.search.selected = 0;

    // Column of each row's leading `[` source tag.
    let bracket_cols = |buf: &ratatui::buffer::Buffer| -> Vec<usize> {
        (0..24)
            .filter_map(|y| buffer_row(buf, y).chars().position(|c| c == '['))
            .collect()
    };

    let before = render_app_buffer(&app, 80, 24);
    let cols_before = bracket_cols(&before);
    assert!(!cols_before.is_empty(), "results should be on screen");

    // Wheel far past the keyboard selection (which stays on row 0, now off-screen).
    for _ in 0..10 {
        app.update(Msg::MouseScroll {
            up: false,
            col: 40,
            row: 12,
            ctrl: false,
        });
    }
    let after = render_app_buffer(&app, 80, 24);
    let cols_after = bracket_cols(&after);
    assert!(
        app.bridges.search_scroll.offset() > 0,
        "the wheel must actually scroll the viewport"
    );
    assert_eq!(
        cols_before[0], cols_after[0],
        "rows must not shift left when the selection leaves the viewport (the ▶ gutter is reserved unconditionally)"
    );
    assert!(
        cols_after.iter().all(|&c| c == cols_after[0]),
        "every visible row shares one tag column: {cols_after:?}"
    );
}

#[test]
fn help_overlay_scrolls_with_wheel_and_keys_and_resets_on_open() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(1, 0);
    app.update(Msg::Key(key(KeyCode::Char('?'))));
    assert!(app.overlays.help_visible);

    // First render records the viewport; the sheet is far longer than 12 rows.
    render_at(&app, 40, 12);
    assert_eq!(app.bridges.help_scroll.offset(), 0);

    app.update(Msg::MouseScroll {
        up: false,
        col: 5,
        row: 5,
        ctrl: false,
    });
    let after_wheel = app.bridges.help_scroll.offset();
    assert!(after_wheel > 0, "wheel-down must scroll the sheet");

    app.update(Msg::Key(key(KeyCode::Down)));
    assert_eq!(app.bridges.help_scroll.offset(), after_wheel + 1);
    app.update(Msg::Key(key(KeyCode::Up)));
    assert_eq!(app.bridges.help_scroll.offset(), after_wheel);
    assert!(
        app.overlays.help_visible,
        "scroll keys must not dismiss the overlay"
    );

    // Close and reopen: the offset starts back at the top.
    app.update(Msg::Key(key(KeyCode::Esc)));
    app.update(Msg::Key(key(KeyCode::Char('?'))));
    assert_eq!(app.bridges.help_scroll.offset(), 0);
}

#[test]
fn zoom_wheel_lock_freezes_the_gesture_but_not_the_keys() {
    let mut app = app_playing(3, 0);
    app.zoom.set_mode(crate::zoom::ZoomMode::Osc66);

    // Ctrl+L locks, persists, and explains itself.
    let cmds = app.update(Msg::Key(ctrl(KeyCode::Char('l'))));
    assert_eq!(app.config.zoom_wheel_lock, Some(true));
    assert!(matches!(
        cmds.as_slice(),
        [Cmd::Persist(PersistCmd::Config(_))]
    ));
    assert!(!app.status.text.is_empty());

    // Ctrl+wheel now scrolls instead of zooming.
    app.update(Msg::MouseScroll {
        up: true,
        col: 5,
        row: 5,
        ctrl: true,
    });
    assert_eq!(app.zoom.percent(), 100, "locked gesture must not zoom");

    // The keyboard chords stay live.
    app.update(Msg::Key(ctrl(KeyCode::Char('='))));
    assert_eq!(app.zoom.percent(), 125);

    // Ctrl+L again unlocks and the wheel zooms once more.
    app.update(Msg::Key(ctrl(KeyCode::Char('l'))));
    assert_eq!(app.config.zoom_wheel_lock, Some(false));
    app.update(Msg::MouseScroll {
        up: true,
        col: 5,
        row: 5,
        ctrl: true,
    });
    assert_eq!(app.zoom.percent(), 150);
}
