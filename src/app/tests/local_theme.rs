use super::*;

fn theme_bytes(theme: &ThemeConfig) -> Vec<u8> {
    serde_json::to_vec(theme).expect("theme serializes")
}

#[test]
fn local_retro_seed_is_saved_to_local_slot_without_overwriting_normal_theme() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = App::new(100);
    app.theme.set_preset(crate::theme::ThemePreset::Midnight);
    app.config.theme = app.theme.clone();
    let normal = app.theme.clone();

    super::local::admit_local_mode_confirm(&mut app, LocalModeConfirm::Enter);
    app.open_settings();
    app.settings_toggle_retro_mode();
    assert_eq!(app.theme.preset_enum(), crate::theme::ThemePreset::Retro);

    let mut cmds = app.close_settings();
    admit_player_transition(&mut app, &mut cmds);
    let saved = save_config(&cmds).expect("Retro Local Settings save persists config");
    assert_eq!(theme_bytes(&saved.theme), theme_bytes(&normal));
    assert_eq!(
        saved.local_theme.as_ref().map(ThemeConfig::preset_enum),
        Some(crate::theme::ThemePreset::Retro)
    );

    super::local::admit_local_mode_confirm(&mut app, LocalModeConfirm::Exit);
    assert_eq!(theme_bytes(&app.theme), theme_bytes(&normal));
    super::local::admit_local_mode_confirm(&mut app, LocalModeConfirm::Enter);
    assert_eq!(app.theme.preset_enum(), crate::theme::ThemePreset::Retro);
}
