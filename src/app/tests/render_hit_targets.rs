use super::*;

#[test]
fn beginner_control_row_tracks_volume_rebinds_and_responsive_fallbacks() {
    let _guard = crate::i18n::lock_for_test();
    crate::i18n::set_language(crate::i18n::Language::English);
    let mut app = app_playing(2, 0);
    app.config.beginner_mode = true;
    app.config.player_bar_position = Some(crate::config::PlayerBarPosition::Top);
    let buf = render_app_buffer(&app, 80, 20);
    let row = (0..80).map(|x| buf[(x, 6)].symbol()).collect::<String>();
    assert!(row.contains("Volume  [↓] - 100% + [↑]"), "got {row:?}");
    assert!(
        app.hits
            .rect_of_target(MouseTarget::VolumeArea)
            .is_some_and(|rect| rect.width > 0)
    );

    // The Player block contributes two border cells, leaving a 35-cell control area.
    let narrow = render_app_buffer(&app, 37, 20);
    let narrow_row = (0..37).map(|x| narrow[(x, 6)].symbol()).collect::<String>();
    assert!(
        narrow_row.contains("vol  [↓] - 100% + [↑]"),
        "got {narrow_row:?}"
    );

    app.keymap
        .rebind(
            KeyContext::Player,
            Action::VolDown,
            crate::keymap::parse_chord("f8").unwrap(),
        )
        .unwrap();
    app.keymap
        .rebind(
            KeyContext::Player,
            Action::VolUp,
            crate::keymap::parse_chord("f9").unwrap(),
        )
        .unwrap();
    let rebound = render_app_buffer(&app, 80, 20);
    let rebound_row = (0..80)
        .map(|x| rebound[(x, 6)].symbol())
        .collect::<String>();
    assert!(
        rebound_row.contains("Volume  [F8] - 100% + [F9]"),
        "got {rebound_row:?}"
    );

    let mini = render_app_buffer(&app, 28, 8);
    let mini_row = (0..28).map(|x| mini[(x, 2)].symbol()).collect::<String>();
    assert!(mini_row.contains("vol  - 100% +"), "got {mini_row:?}");
    assert!(!mini_row.contains("[F"), "got {mini_row:?}");

    app.keymap.unbind(KeyContext::Player, Action::VolDown);
    let unbound = render_app_buffer(&app, 80, 20);
    let unbound_row = (0..80)
        .map(|x| unbound[(x, 6)].symbol())
        .collect::<String>();
    assert!(
        unbound_row.contains("Volume  - 100% + [F9]"),
        "got {unbound_row:?}"
    );
    assert!(!unbound_row.contains("[F8]"), "got {unbound_row:?}");
}

#[test]
fn beginner_coach_actions_fit_the_full_minimum_and_mini_only_offers_skip() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(1, 0);
    app.config.beginner_mode = true;
    app.config.beginner_tutorial.next_step = "welcome".to_owned();
    app.prepare_beginner_onboarding(true);

    let _ = render_app_buffer(&app, 32, 14);
    let full_regions = app
        .hits
        .regions()
        .iter()
        .filter(|region| matches!(region.target, MouseTarget::Onboarding(_)))
        .cloned()
        .collect::<Vec<_>>();
    for action in [
        OnboardingAction::Noop,
        OnboardingAction::Back,
        OnboardingAction::Primary,
        OnboardingAction::Skip,
    ] {
        assert!(
            full_regions
                .iter()
                .any(|region| region.target == MouseTarget::Onboarding(action)),
            "minimum full layout omitted {action:?}: {full_regions:?}"
        );
    }
    assert!(full_regions.iter().all(|region| {
        let rect = region.rect;
        rect.width > 0 && rect.height > 0 && rect.right() <= 32 && rect.bottom() <= 14
    }));

    // The Language step's wider 4-button row must also fit the full-tier minimum.
    let mut language_app = app_playing(1, 0);
    language_app.config.beginner_mode = true;
    language_app.prepare_beginner_onboarding(true);
    let _ = render_app_buffer(&language_app, 32, 14);
    let language_regions = language_app
        .hits
        .regions()
        .iter()
        .filter(|region| matches!(region.target, MouseTarget::Onboarding(_)))
        .cloned()
        .collect::<Vec<_>>();
    for action in [
        OnboardingAction::Noop,
        OnboardingAction::ChooseLanguage(crate::i18n::Language::English),
        OnboardingAction::ChooseLanguage(crate::i18n::Language::Korean),
        OnboardingAction::ChooseLanguage(crate::i18n::Language::Japanese),
        OnboardingAction::Skip,
    ] {
        assert!(
            language_regions
                .iter()
                .any(|region| region.target == MouseTarget::Onboarding(action)),
            "minimum full layout omitted {action:?}: {language_regions:?}"
        );
    }
    assert!(language_regions.iter().all(|region| {
        let rect = region.rect;
        rect.width > 0 && rect.height > 0 && rect.right() <= 32 && rect.bottom() <= 14
    }));

    let _ = render_app_buffer(&app, 31, 14);
    let mini_actions = app
        .hits
        .regions()
        .iter()
        .filter_map(|region| match region.target {
            MouseTarget::Onboarding(OnboardingAction::Noop) => None,
            MouseTarget::Onboarding(action) => Some(action),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(mini_actions, vec![OnboardingAction::Skip]);
}

#[test]
fn minimum_full_finish_primary_turns_beginner_mode_off_for_mouse_users() {
    let mut app = app_playing(1, 0);
    app.config.beginner_mode = true;
    app.config.beginner_tutorial.next_step = "finish".to_owned();
    app.prepare_beginner_onboarding(true);
    app.open_settings();
    focus_settings_field(&mut app, SettingsTab::General, Field::BeginnerMode);
    let _ = render_app_buffer(&app, 32, 14);
    let button = app
        .hits
        .regions()
        .iter()
        .find(|region| region.target == MouseTarget::Onboarding(OnboardingAction::Primary))
        .cloned()
        .expect("Finish primary button");

    app.on_mouse_click(button.rect.x, button.rect.y, false);
    assert!(!app.settings.as_ref().unwrap().draft.beginner_mode);
    assert!(app.onboarding.active(), "saving is still required");
}

#[test]
fn exporting_personal_data_disables_its_mouse_action_without_breaking_narrow_rendering() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(1, 0);
    app.update(Msg::Key(key(KeyCode::Char('o'))));
    let export = SettingsTab::General
        .fields()
        .iter()
        .position(|field| *field == Field::ExportPersonalData)
        .unwrap();
    {
        let st = app.settings.as_mut().unwrap();
        st.row = export;
        st.personal_data_export = crate::settings::PersonalDataExportStatus::Exporting;
    }

    const WIDTH: u16 = 48;
    // Keep the height above the dedicated mini-player tier; this regression is about horizontal
    // clipping and the busy button's hit target, not the intentionally player-only mini layout.
    let backend = TestBackend::new(WIDTH, 20);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| crate::ui::render(f, &app)).unwrap();
    let buffer = terminal.backend().buffer().clone();
    assert!(buffer_contains(&buffer, "Exporting…"));
    assert!(
        app.hits
            .regions()
            .iter()
            .all(|button| button.target != MouseTarget::SettingsActivate(export)),
        "busy export must not publish a second activation target"
    );
}

#[test]
fn selecting_eq_preset_applies_and_closes_dropdown() {
    let mut app = app_playing(1, 0);
    app.dropdowns.eq_open = true;
    app.register_mouse_button(
        Rect {
            x: 30,
            y: 6,
            width: 12,
            height: 1,
        },
        MouseTarget::EqSelect(EqPreset::Vocal),
    );
    let cmds = app.update(Msg::MouseClick {
        col: 33,
        row: 6,
        multi: false,
    });
    assert_eq!(app.audio.preset, EqPreset::Flat);
    assert!(app.dropdowns.eq_open, "dropdown waits for admission");
    assert!(matches!(
        cmds.as_slice(),
        [cmd] if matches!(cmd.player_command(), Some(PlayerCmd::SetAudioFilter(filter)) if filter.contains("equalizer"))
    ));
    app.admit_player_intents_for_test(&cmds);
    assert_eq!(app.audio.preset, EqPreset::Vocal);
    assert_eq!(app.audio.bands, EqPreset::Vocal.gains());
    assert!(!app.dropdowns.eq_open);
}

#[test]
fn outside_click_dismisses_eq_dropdown_without_seeking() {
    let mut app = app_playing(1, 0);
    app.dropdowns.eq_open = true;
    app.playback.duration = Some(200.0);
    app.hits.set_seekbar_rect(Rect {
        x: 0,
        y: 5,
        width: 100,
        height: 1,
    });
    // A click on the seekbar with the dropdown open just closes it (no seek emitted).
    let cmds = app.update(Msg::MouseClick {
        col: 50,
        row: 5,
        multi: false,
    });
    assert!(!app.dropdowns.eq_open);
    assert!(cmds.is_empty());
}
