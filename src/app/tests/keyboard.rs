use super::*;

fn use_legacy_keyboard(app: &mut App) {
    app.terminal_keyboard_mode = crate::terminal_keyboard::KeyboardInputMode::Legacy;
}

fn begin_key_capture(app: &mut App, ctx: KeyContext, action: Action) {
    if app.settings.is_none() {
        app.open_settings();
    }
    let row = crate::keymap::editable_entries()
        .iter()
        .position(|entry| *entry == (ctx, action))
        .expect("editable keybinding");
    let st = app.settings.as_mut().expect("settings open");
    st.tab = SettingsTab::Keys;
    st.row = row;
    app.settings_begin_capture();
    assert_eq!(
        app.settings.as_ref().unwrap().capturing,
        Some((ctx, action))
    );
}

#[test]
fn ctrl_quit_keys_quit_in_player_mode() {
    for (label, ch) in [
        ("ctrl_q_quits_in_player_mode", 'q'),
        ("korean_ctrl_q_key_quits_in_player_mode", 'ㅂ'),
        ("korean_ctrl_c_still_quits", 'ㅊ'),
    ] {
        let mut app = App::new(100);
        app.update(Msg::Key(ctrl(KeyCode::Char(ch))));
        assert!(app.should_quit, "{label}");
    }
}

#[test]
fn legacy_ctrl_h_is_consumed_outside_text_entry_and_by_overlays() {
    let mut app = App::new(100);
    use_legacy_keyboard(&mut app);
    app.mode = Mode::Library;
    app.update(Msg::Key(ctrl(KeyCode::Char('h'))));
    assert_eq!(app.mode, Mode::Library);

    app.mode = Mode::Search;
    app.search.focus = SearchFocus::Input;
    app.search.input = "alpha beta".to_owned();
    app.search.input_cursor = TextCursor::at_end(&app.search.input);
    app.overlays.help_visible = true;
    app.update(Msg::Key(ctrl(KeyCode::Char('h'))));
    assert_eq!(app.mode, Mode::Search);
    assert_eq!(app.search.input, "alpha beta");
    assert!(app.overlays.help_visible);
}

#[test]
fn legacy_fallback_survives_home_remap_but_yields_to_an_explicit_ctrl_h_claim() {
    let mut app = App::new(100);
    use_legacy_keyboard(&mut app);
    app.keymap
        .rebind(
            KeyContext::Global,
            Action::Home,
            crate::keymap::parse_chord("f8").unwrap(),
        )
        .unwrap();
    app.mode = Mode::Search;
    app.search.focus = SearchFocus::Input;
    for c in "alpha beta".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }

    app.update(Msg::Key(ctrl(KeyCode::Char('h'))));
    assert_eq!(app.mode, Mode::Search);
    assert_eq!(app.search.input, "alpha ");

    app.update(Msg::Key(key(KeyCode::F(8))));
    assert_eq!(app.mode, Mode::Player);

    app.keymap
        .rebind(
            KeyContext::Global,
            Action::ToggleAbout,
            crate::keymap::parse_chord("ctrl+h").unwrap(),
        )
        .unwrap();
    app.update(Msg::Key(ctrl(KeyCode::Char('h'))));
    assert!(app.overlays.about_visible);
}

#[test]
fn legacy_settings_capture_owns_ctrl_h_before_home_navigation() {
    let mut app = App::new(100);
    use_legacy_keyboard(&mut app);
    begin_key_capture(&mut app, KeyContext::Global, Action::Home);

    app.update(Msg::Key(ctrl(KeyCode::Char('h'))));

    assert_eq!(app.mode, Mode::Settings);
    assert!(app.settings.is_some());
    assert!(app.settings.as_ref().unwrap().capturing.is_none());
    assert_eq!(
        app.settings
            .as_ref()
            .unwrap()
            .keymap
            .chord(KeyContext::Global, Action::Home),
        crate::keymap::parse_chord("ctrl+h")
    );
}

#[test]
fn settings_capture_escape_still_cancels_without_leaving_settings() {
    let mut app = App::new(100);
    begin_key_capture(&mut app, KeyContext::Player, Action::TogglePause);

    app.update(Msg::Key(key(KeyCode::Esc)));

    assert_eq!(app.mode, Mode::Settings);
    assert!(app.settings.as_ref().unwrap().capturing.is_none());
    assert!(!app.status.text.is_empty());
}

#[test]
fn ctrl_a_then_typing_replaces_search_input() {
    let mut app = App::new(100);
    app.update(Msg::Key(key(KeyCode::Char('s'))));
    for c in "lofi".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }
    app.update(Msg::Key(ctrl(KeyCode::Char('a'))));
    app.update(Msg::Key(key(KeyCode::Char('x'))));
    assert_eq!(app.search.input, "x");
    assert!(!app.search.select_all);
}

#[test]
fn select_all_collapses_directionally_without_an_extra_jump() {
    let mut app = App::new(100);
    app.update(Msg::Key(key(KeyCode::Char('s'))));
    for c in "lofi".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }

    app.update(Msg::Key(ctrl(KeyCode::Char('a'))));
    app.update(Msg::Key(ctrl(KeyCode::Left)));
    assert!(!app.search.select_all);
    assert_eq!(app.search.input_cursor.byte_index(&app.search.input), 0);

    app.update(Msg::Key(ctrl(KeyCode::Char('a'))));
    app.update(Msg::Key(key(KeyCode::Right)));
    assert!(!app.search.select_all);
    assert_eq!(
        app.search.input_cursor.byte_index(&app.search.input),
        app.search.input.len()
    );
}

#[test]
fn ctrl_backspace_deletes_words_in_search_and_ai_inputs() {
    let mut app = App::new(100);
    app.update(Msg::Key(key(KeyCode::Char('s'))));
    for c in "lofi hip hop".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }
    app.update(Msg::Key(ctrl(KeyCode::Backspace)));
    assert_eq!(app.search.input, "lofi hip ");
    app.update(Msg::Key(key(KeyCode::Backspace)));
    assert_eq!(app.search.input, "lofi hip");
    app.update(Msg::Key(ctrl(KeyCode::Char('a'))));
    app.update(Msg::Key(ctrl(KeyCode::Backspace)));
    assert!(app.search.input.is_empty());

    app.update(Msg::Key(ctrl(KeyCode::Char('h'))));
    app.update(Msg::Key(key(KeyCode::Char('g'))));
    for c in "quiet piano".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }
    app.update(Msg::Key(ctrl(KeyCode::Backspace)));
    assert_eq!(app.ai.input, "quiet ");
}

#[test]
fn ctrl_a_selects_then_backspace_clears_ai_input() {
    let mut app = App::new(100);
    app.update(Msg::Key(key(KeyCode::Char('g')))); // open DJ Gem assistant (input focused)
    assert_eq!(app.mode, Mode::Ai);
    for c in "hi".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }
    assert_eq!(app.ai.input, "hi");
    app.update(Msg::Key(ctrl(KeyCode::Char('a'))));
    assert!(app.ai.select_all);
    app.update(Msg::Key(key(KeyCode::Backspace)));
    assert_eq!(app.ai.input, "");
    assert!(!app.ai.select_all);
}

#[cfg(target_os = "macos")]
#[test]
fn mac_backspace_deletes_a_playlist_like_the_delete_key() {
    let mut app = app_with_playlists();
    app.update(Msg::Key(key(KeyCode::Backspace)));
    assert_eq!(
        app.library_ui.confirm_playlist_delete.as_deref(),
        Some("alpha")
    );
}
