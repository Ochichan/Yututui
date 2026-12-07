use super::*;

fn buffer_contains_compact_row(buffer: &ratatui::buffer::Buffer, needle: &str) -> bool {
    let needle: String = needle
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    (0..buffer.area.height).any(|y| {
        buffer_row(buffer, y)
            .chars()
            .filter(|character| !character.is_whitespace())
            .collect::<String>()
            .contains(&needle)
    })
}

#[test]
fn long_form_seek_row_scrolls_or_hides_safely_at_short_terminal_sizes() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = App::new(100);
    app.open_settings();
    focus_settings_field(
        &mut app,
        SettingsTab::Playback,
        Field::LongFormSeekOptimization,
    );
    let row = app
        .settings
        .as_ref()
        .expect("settings")
        .fields()
        .iter()
        .position(|field| *field == Field::LongFormSeekOptimization)
        .expect("long-form seek field");

    for (language, label) in [
        (crate::i18n::Language::English, "Long-form seek"),
        (crate::i18n::Language::Korean, "긴 미디어 탐색"),
    ] {
        crate::i18n::set_language(language);
        for (width, height, field_visible) in [(80, 24, true), (60, 15, true), (40, 12, false)] {
            let buffer = render_app_buffer(&app, width, height);
            assert!(
                buffer_contains(&buffer, "0:00"),
                "player fallback missing for {label} at {width}x{height}"
            );
            assert_eq!(
                buffer_contains_compact_row(&buffer, label),
                field_visible,
                "unexpected {label} visibility at {width}x{height}"
            );
            for delta in [-1, 1] {
                assert_eq!(
                    app.hits.regions().iter().any(|region| {
                        region.target == MouseTarget::SettingsChange { row, delta }
                    }),
                    field_visible,
                    "unexpected {label} delta {delta} hit target at {width}x{height}: {:?}",
                    app.hits.regions()
                );
            }
        }
    }
}

#[test]
fn long_form_seek_selector_cycles_forward_reverse_and_enter() {
    use crate::config::LongFormSeekOptimization::{Auto, Off, On};

    let mut app = App::new(100);
    app.open_settings();
    focus_settings_field(
        &mut app,
        SettingsTab::Playback,
        Field::LongFormSeekOptimization,
    );
    app.settings
        .as_mut()
        .unwrap()
        .draft
        .long_form_seek_optimization = Auto;

    assert!(app.settings_change(1).is_empty());
    assert_eq!(
        app.settings
            .as_ref()
            .unwrap()
            .draft
            .long_form_seek_optimization,
        Off
    );
    assert!(app.settings_change(1).is_empty());
    assert_eq!(
        app.settings
            .as_ref()
            .unwrap()
            .draft
            .long_form_seek_optimization,
        On
    );
    assert!(app.settings_change(1).is_empty());
    assert_eq!(
        app.settings
            .as_ref()
            .unwrap()
            .draft
            .long_form_seek_optimization,
        Auto
    );

    assert!(app.settings_change(-1).is_empty());
    assert_eq!(
        app.settings
            .as_ref()
            .unwrap()
            .draft
            .long_form_seek_optimization,
        On
    );

    app.settings
        .as_mut()
        .unwrap()
        .draft
        .long_form_seek_optimization = Auto;
    assert!(app.settings_activate().is_empty());
    assert_eq!(
        app.settings
            .as_ref()
            .unwrap()
            .draft
            .long_form_seek_optimization,
        Off,
        "Enter must match forward cycling"
    );
}

#[test]
fn direct_tui_cache_edits_mark_current_without_lowering_future_revision() {
    let mut app = app_playing(1, 0);
    app.config.audio.mpv.cache_defaults_revision = 0;
    app.update(Msg::Key(key(KeyCode::Char('o'))));

    app.settings.as_mut().unwrap().draft.audio_mpv_cache_forward = "48MiB".to_owned();
    app.settings_persist_text_field(Field::AudioMpvCacheForward);
    assert_eq!(app.config.audio.mpv.cache_forward, "48MiB");
    assert_eq!(
        app.config.audio.mpv.cache_defaults_revision,
        crate::config::MPV_CACHE_DEFAULTS_REVISION
    );

    app.config.audio.mpv.cache_defaults_revision = u64::MAX;
    app.settings.as_mut().unwrap().draft.audio_mpv_cache_back = "6MiB".to_owned();
    app.settings_persist_text_field(Field::AudioMpvCacheBack);
    assert_eq!(app.config.audio.mpv.cache_back, "6MiB");
    assert_eq!(app.config.audio.mpv.cache_defaults_revision, u64::MAX);
}
