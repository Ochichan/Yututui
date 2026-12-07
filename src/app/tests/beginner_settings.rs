use super::*;

#[test]
fn active_tour_finishes_only_after_beginner_mode_save_is_admitted() {
    let mut app = app_playing(1, 0);
    app.config.beginner_mode = true;
    app.config.beginner_tutorial.next_step = "finish".to_owned();
    app.prepare_beginner_onboarding(true);
    assert!(app.onboarding.active());

    app.open_settings();
    focus_settings_field(&mut app, SettingsTab::General, Field::BeginnerMode);
    app.update(Msg::Key(key(KeyCode::Right)));
    assert!(!app.settings.as_ref().unwrap().draft.beginner_mode);

    let mut cmds = app.update(Msg::Key(key(KeyCode::Char('q'))));
    assert!(
        app.config.beginner_mode,
        "the rejected-or-pending save must leave persisted state untouched"
    );
    assert!(app.onboarding.active());
    assert!(save_config(&cmds).is_none());

    admit_player_transition(&mut app, &mut cmds);
    assert!(!app.config.beginner_mode);
    assert_eq!(
        app.config.beginner_tutorial,
        crate::config::BeginnerTutorialProgress::start()
    );
    assert!(!app.onboarding.active());
    assert_eq!(
        cmds.iter()
            .filter(|cmd| matches!(cmd, Cmd::Persist(PersistCmd::Config(_))))
            .count(),
        1,
        "an admitted completion persists one final Config snapshot"
    );
}
