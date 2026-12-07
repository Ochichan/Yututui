use super::*;

fn apply_radio_mode_and_admit(app: &mut App, confirm: RadioModeConfirm) -> Vec<Cmd> {
    let mut cmds = app.apply_radio_mode_confirm(confirm);
    admit_player_transition(app, &mut cmds);
    cmds
}

fn confirm_pending_radio_mode_and_admit(app: &mut App) -> Vec<Cmd> {
    let mut cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    admit_player_transition(app, &mut cmds);
    cmds
}

#[test]
fn alt_shift_r_confirms_dedicated_radio_mode() {
    let mut app = app_playing(1, 0);
    assert!(!app.radio_dedicated_mode);
    assert!(
        !app.search_config_for_mode()
            .selectable_sources()
            .contains(&SearchSource::RadioBrowser)
    );
    assert_eq!(app.library_tabs(), &LibraryTab::NORMAL);

    let cmds = app.update(Msg::Key(alt_shift(KeyCode::Char('r'))));
    assert!(cmds.is_empty());
    assert_eq!(
        app.radio_mode.pending_radio_mode_confirm,
        Some(RadioModeConfirm::Enter)
    );
    assert!(!app.radio_dedicated_mode);

    let mut enter = app.update(Msg::Key(key(KeyCode::Enter)));
    assert!(
        !app.radio_dedicated_mode,
        "the visible mode must wait for player admission"
    );
    assert_eq!(
        app.radio_mode.pending_radio_mode_confirm,
        Some(RadioModeConfirm::Enter)
    );
    admit_player_transition(&mut app, &mut enter);
    assert!(app.radio_dedicated_mode);
    assert!(app.radio_mode.pending_radio_mode_confirm.is_none());
    assert_eq!(app.theme.preset, "dario");
    assert_eq!(
        app.theme.effective_hex(crate::theme::ThemeRole::Background),
        "none"
    );
    assert_eq!(
        app.search_config_for_mode().selectable_sources(),
        vec![SearchSource::RadioBrowser]
    );
    assert_eq!(app.search.source, SearchSource::RadioBrowser);
    assert_eq!(app.library_tabs(), &LibraryTab::RADIO_MODE);

    app.update(Msg::Key(key(KeyCode::Char('g'))));
    assert_eq!(app.mode, Mode::Ai, "DJ Gem remains available in Radio mode");
    app.update(Msg::Key(ctrl(KeyCode::Char('h'))));
    assert_eq!(app.mode, Mode::Player);

    app.update(Msg::Key(alt_shift(KeyCode::Char('r'))));
    assert_eq!(
        app.radio_mode.pending_radio_mode_confirm,
        Some(RadioModeConfirm::Exit)
    );
    confirm_pending_radio_mode_and_admit(&mut app);
    assert!(!app.radio_dedicated_mode);
    assert_eq!(app.theme.preset, "default");
    assert!(
        !app.search_config_for_mode()
            .selectable_sources()
            .contains(&SearchSource::RadioBrowser)
    );
}

#[test]
fn alt_shift_r_radio_mode_switch_only_works_on_player() {
    let mut app = App::new(100);

    app.mode = Mode::Search;
    app.update(Msg::Key(alt_shift(KeyCode::Char('r'))));
    assert!(app.radio_mode.pending_radio_mode_confirm.is_none());
    assert!(!app.radio_dedicated_mode);

    app.mode = Mode::Library;
    app.update(Msg::Key(alt_shift(KeyCode::Char('r'))));
    assert!(app.radio_mode.pending_radio_mode_confirm.is_none());
    assert!(!app.radio_dedicated_mode);

    app.mode = Mode::Player;
    app.update(Msg::Key(alt_shift(KeyCode::Char('r'))));
    assert_eq!(
        app.radio_mode.pending_radio_mode_confirm,
        Some(RadioModeConfirm::Enter)
    );
}

#[test]
fn persisted_radio_theme_survives_restart_into_radio_session() {
    // Quit while in radio mode with a saved radio theme, relaunch: the session restore
    // must find the persisted radio theme instead of falling back to Radio.
    let mut cfg = crate::config::Config::default();
    let mut radio_theme = crate::theme::ThemeConfig::default();
    radio_theme.set_preset(crate::theme::ThemePreset::RosePine);
    cfg.radio_theme = Some(radio_theme);

    let mut app = App::new(100);
    app.apply_config(&cfg);
    app.library_mut().record_play(&radio_station("latest"));
    app.restore_last_session_from_library(true);

    assert!(app.radio_dedicated_mode);
    assert_eq!(app.theme.preset, "rose_pine");
}

#[test]
fn radio_art_animates_when_animation_master_is_on() {
    let mut app = App::new(100);
    // The set piece rides the album-art toggle (off by default).
    app.config.album_art = Some(true);
    apply_radio_mode_and_admit(&mut app, RadioModeConfirm::Enter);
    app.queue.set(vec![radio_station("moving")], 0);
    app.playback.paused = false;
    app.config.animations.master = true;

    assert!(
        app.animation_active(),
        "radio art should wake the animation clock when the master switch is on"
    );

    app.anim.anim_frame = 0;
    let first = render_app_buffer(&app, 80, 24);
    let first_text: String = first
        .content()
        .iter()
        .map(|c| c.symbol().to_owned())
        .collect();

    app.anim.anim_frame = 24;
    let later = render_app_buffer(&app, 80, 24);
    let later_text: String = later
        .content()
        .iter()
        .map(|c| c.symbol().to_owned())
        .collect();

    assert_ne!(
        first_text, later_text,
        "radio mode art should move on a slower animation phase"
    );
}

/// Read one buffer row as a string of cell symbols (index == column, one symbol per cell).

#[test]
fn toggle_animations_in_radio_mode_flips_radio_master_not_master() {
    let mut app = App::new(100);
    app.config.animations.master = true;
    apply_radio_mode_and_admit(&mut app, RadioModeConfirm::Enter);
    assert!(
        app.animations().master,
        "radio inherits the music master until first toggled"
    );

    let cmds = app.toggle_animations();

    assert!(
        app.config.animations.master,
        "the music-mode switch must stay untouched"
    );
    assert_eq!(app.config.animations.radio_master, Some(false));
    assert!(
        !app.animations().master,
        "radio mode now resolves to its own switch"
    );
    // The raw config (music master intact) is what gets persisted, never the resolved copy.
    assert!(matches!(
        &cmds[..],
        [Cmd::Persist(PersistCmd::Config(c))] if c.animations.master && c.animations.radio_master == Some(false)
    ));

    app.radio_dedicated_mode = false;
    assert!(
        app.animations().master,
        "music mode keeps animating independently of the radio switch"
    );
}

#[test]
fn double_clicking_active_player_tab_confirms_radio_mode() {
    let mut app = App::new(100);

    let cmds = double_click_target(&mut app, MouseTarget::Nav(Mode::Player));

    assert!(cmds.is_empty());
    assert_eq!(
        app.radio_mode.pending_radio_mode_confirm,
        Some(RadioModeConfirm::Enter)
    );
}
