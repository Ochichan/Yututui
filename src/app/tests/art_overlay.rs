use super::*;

#[test]
fn beginner_player_anchor_volume_change_requests_native_art_clear() {
    let mut app = app_playing(1, 0);
    make_test_art_active(&mut app, ratatui_image::picker::ProtocolType::Sixel);
    app.config.beginner_mode = true;
    app.config.beginner_tutorial.next_step = "player".to_owned();
    app.prepare_beginner_onboarding(true);
    let before = app.onboarding_observation();
    app.playback.volume = 90;

    assert!(app.observe_beginner_tutorial(before).is_empty());
    assert!(app.take_clear_before_draw());
    assert!(!app.take_clear_before_draw());
}

#[test]
fn deleting_last_queue_track_under_overlay_clears_native_art() {
    let mut app = app_playing(1, 0);
    make_test_art_active(&mut app, ratatui_image::picker::ProtocolType::Sixel);

    app.queue_popup.open = true;
    app.update(Msg::Resize);
    assert!(
        app.take_clear_before_draw(),
        "opening the queue popup clears once"
    );
    app.dirty = false;

    let mut cmds = app.remove_queue_range(0, 0);
    assert!(has_stop(&cmds));
    assert!(!app.queue.is_empty(), "full delete waits for admission");
    assert!(app.art_active());
    admit_player_transition(&mut app, &mut cmds);
    assert!(app.queue.is_empty());
    assert!(!app.art_active());
    assert_art_refresh_clear_burst(&mut app, "emptying the queue under overlay");
}

#[test]
fn popup_surfaces_render_opaque_backgrounds_with_transparent_theme() {
    let _guard = crate::i18n::lock_for_test();
    let player_area = ratatui::layout::Rect::new(0, 0, 80, 20);
    let modal_area = ratatui::layout::Rect::new(0, 0, 80, 24);

    let mut eq = app_playing(3, 0);
    eq.dropdowns.eq_open = true;
    let buf = render_app_buffer(&eq, player_area.width, player_area.height);
    assert_opaque_rect(
        &buf,
        dropdown_popup_rect(&eq, |t| matches!(t, MouseTarget::EqSelect(_))),
    );

    let mut streaming = app_playing(3, 0);
    streaming.autoplay_streaming = true;
    streaming.dropdowns.streaming_open = true;
    let buf = render_app_buffer(&streaming, player_area.width, player_area.height);
    assert_opaque_rect(
        &buf,
        dropdown_popup_rect(&streaming, |t| matches!(t, MouseTarget::StreamingSelect(_))),
    );

    let mut queue = app_playing(5, 0);
    queue.open_queue_popup();
    let buf = render_app_buffer(&queue, modal_area.width, modal_area.height);
    assert_opaque_rect(&buf, queue.queue_popup.rect.get().unwrap());

    let mut help = app_playing(1, 0);
    help.overlays.help_visible = true;
    let buf = render_app_buffer(&help, modal_area.width, modal_area.height);
    assert_opaque_rect(&buf, centered_percent(modal_area, 80, 80));

    let mut mouse_help = app_playing(1, 0);
    mouse_help.overlays.mouse_help_visible = true;
    let buf = render_app_buffer(&mouse_help, modal_area.width, modal_area.height);
    assert_opaque_rect(&buf, centered_percent(modal_area, 84, 82));

    let mut about = app_playing(1, 0);
    about.overlays.about_visible = true;
    let buf = render_app_buffer(&about, modal_area.width, modal_area.height);
    assert_opaque_rect(&buf, centered_fixed(modal_area, 60, 25));

    let mut why = app_playing(2, 0);
    why.why_gem.upsert(
        "id0".to_owned(),
        crate::remote::proto::WhyGemModel {
            slot: "bridge".to_owned(),
            reasons: vec!["tr".to_owned()],
            confidence: serde_json::Number::from_f64(0.82),
        },
    );
    why.open_why_gem_at(0);
    let buf = render_app_buffer(&why, modal_area.width, modal_area.height);
    assert_opaque_rect(&buf, centered_fixed(modal_area, 68, 9));

    let mut conflict = app_playing(1, 0);
    conflict.overlays.key_conflict = Some(Conflict {
        ctx: KeyContext::Player,
        existing: Action::TogglePause,
        chord: Chord::new(KeyCode::Char('x'), KeyModifiers::NONE),
    });
    let buf = render_app_buffer(&conflict, modal_area.width, modal_area.height);
    assert_opaque_rect(&buf, centered_fixed(modal_area, 54, 9));

    let mut reset = app_playing(1, 0);
    reset.overlays.pending_settings_confirm = Some(SettingsConfirm::ResetAll);
    let buf = render_app_buffer(&reset, modal_area.width, modal_area.height);
    assert_opaque_rect(&buf, centered_fixed(modal_area, 56, 9));

    let mut delete = app_playing(1, 0);
    delete.library_ui.confirm_delete = Some(vec![std::path::PathBuf::from("track.mp3")]);
    let buf = render_app_buffer(&delete, modal_area.width, modal_area.height);
    assert_opaque_rect(&buf, centered_fixed(modal_area, 56, 9));
}

#[test]
fn about_icon_uses_foreground_kitty_when_available() {
    use ratatui_image::picker::{Picker, ProtocolType};

    let area = ratatui::layout::Rect::new(0, 0, 80, 24);
    let icon = about_icon_rect(area);
    let mut app = app_playing(1, 0);
    app.overlays.about_visible = true;

    let mut picker = Picker::halfblocks();
    picker.set_protocol_type(ProtocolType::Kitty);
    app.art.picker = Some(picker);

    let buf = render_app_buffer(&app, area.width, area.height);
    let cached_protocol = app
        .overlays
        .about_icon
        .borrow()
        .as_ref()
        .map(|(_, protocol, _)| *protocol);
    assert_eq!(cached_protocol, Some(Some(ProtocolType::Kitty)));

    let symbol = buf
        .cell((icon.left(), icon.top()))
        .expect("icon top-left is inside the buffer")
        .symbol();
    assert!(symbol.contains("_G"));
    assert!(symbol.contains("z=0,"));
}

#[test]
fn about_icon_uses_sixel_when_available() {
    use ratatui_image::picker::{Picker, ProtocolType};

    let area = ratatui::layout::Rect::new(0, 0, 80, 24);
    let icon = about_icon_rect(area);
    let mut app = app_playing(1, 0);
    app.overlays.about_visible = true;

    let mut picker = Picker::halfblocks();
    picker.set_protocol_type(ProtocolType::Sixel);
    app.art.picker = Some(picker);

    let buf = render_app_buffer(&app, area.width, area.height);
    let cached_protocol = app
        .overlays
        .about_icon
        .borrow()
        .as_ref()
        .map(|(_, protocol, _)| *protocol);
    assert_eq!(cached_protocol, Some(Some(ProtocolType::Sixel)));

    let symbol = buf
        .cell((icon.left(), icon.top()))
        .expect("icon top-left is inside the buffer")
        .symbol();
    assert!(symbol.contains("\x1bP"));
}
