//! Miniplayer tier (terminal below `ui::layout::{MINI_MIN_H, MINI_MIN_W}`): the whole UI
//! becomes title/seek/transport/status; keys route to the Player context regardless of the
//! retained mode; hidden screens must neither eat input nor take clicks they can't show.

use super::*;
use crate::ui::layout::UiTier;

fn render_mini(app: &App, w: u16, h: u16) {
    let backend = TestBackend::new(w, h);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| crate::ui::render(f, app)).unwrap();
}

#[test]
fn mini_keeps_mode_owned_modals_operable() {
    let mut app = app_playing(1, 0);
    app.mode = Mode::Library;
    app.library_ui.create_input = Some("mix".to_owned());
    render_mini(&app, 28, 8);
    app.update(Msg::Resize);
    // The create-playlist popup renders mode-independently and its keys live inside the
    // Library handler — Esc must still dismiss it under the miniplayer.
    app.update(Msg::Key(key(KeyCode::Esc)));
    assert!(
        app.library_ui.create_input.is_none(),
        "modal stays dismissable under the miniplayer"
    );
}

#[test]
fn mini_keeps_settings_import_dropdown_visible_and_keyed() {
    let mut app = app_playing(1, 0);
    app.open_settings();
    focus_settings_field(&mut app, SettingsTab::Accounts, Field::SpotifyImportMode);
    app.settings_activate();

    let buf = render_app_buffer(&app, 28, 8);
    assert_eq!(app.bridges.ui_tier.get(), UiTier::Mini);
    assert!(
        buffer_contains(&buf, "Strict playlist"),
        "settings import dropdown must render over the miniplayer"
    );

    app.update(Msg::Key(key(KeyCode::Down)));
    assert_eq!(
        app.settings.as_ref().unwrap().spotify_import_mode_dropdown,
        Some(crate::config::SpotifyImportMode::StrictPlaylist.index())
    );
}

#[test]
fn mini_entry_closes_the_search_results_filter() {
    let mut app = app_playing(2, 0);
    app.mode = Mode::Search;
    app.search_filter.open = true; // rendered only by the (suppressed) Search view
    render_mini(&app, 28, 8);
    app.update(Msg::Resize);
    assert!(
        !app.search_filter.open,
        "an unrendered filter popup must not keep capturing keys"
    );
}

#[test]
fn every_mode_uses_mini_until_the_bottom_layout_has_a_content_row() {
    for mode in [
        Mode::Player,
        Mode::Search,
        Mode::Library,
        Mode::Settings,
        Mode::Ai,
    ] {
        let mut app = app_playing(2, 0);
        app.mode = mode;
        render_mini(&app, 32, 13);
        assert_eq!(app.bridges.ui_tier.get(), UiTier::Mini, "{mode:?} at 32x13");
        render_mini(&app, 32, 14);
        assert_eq!(app.bridges.ui_tier.get(), UiTier::Full, "{mode:?} at 32x14");
    }
}

#[test]
fn music_server_library_remains_reachable_at_issue_114_narrow_width() {
    let mut app = app_playing(1, 0);
    app.mode = Mode::Library;
    app.server.library.source = LibrarySource::OpenSubsonic;

    let buffer = render_app_buffer(&app, 30, 30);

    assert_eq!(app.bridges.ui_tier.get(), UiTier::Full);
    assert!(
        buffer_contains(&buffer, t!("Recent", "최근", "最近")),
        "the compact server section selector remains visible"
    );

    app.server.library.source = LibrarySource::Yututui;
    render_mini(&app, 30, 30);
    assert_eq!(
        app.bridges.ui_tier.get(),
        UiTier::Mini,
        "the ordinary local-library transport keeps the existing boundary"
    );
}

#[test]
fn queue_pos_click_opens_the_queue_in_mini_even_with_the_bar_hidden() {
    let mut app = app_playing(3, 1);
    // Top layout: control_box_active() is false, but the mini renders the status line and
    // the queue window itself, so the N/M label must work.
    app.config.player_bar_position = Some(crate::config::PlayerBarPosition::Top);
    app.mode = Mode::Search;
    render_mini(&app, 28, 8);
    let rect = app
        .hits
        .rect_of_target(MouseTarget::QueuePos)
        .expect("queue position label rendered in mini");
    app.update(Msg::MouseClick {
        col: rect.x,
        row: rect.y,
        multi: false,
    });
    assert!(app.queue_popup.open, "N/M opens the queue window in place");
}

#[test]
fn tier_flip_moves_the_art_geometry_key() {
    let mut app = app_playing(1, 0);
    make_test_art_active(&mut app, ratatui_image::picker::ProtocolType::Sixel);
    render_mini(&app, 80, 24);
    app.sync_art_geometry(); // seed at Full
    let _ = app.take_clear_before_draw();
    render_mini(&app, 28, 8); // shrink into mini
    app.sync_art_geometry();
    assert!(
        app.take_clear_before_draw(),
        "entering mini hides native art — the parked bytes need one clear"
    );
}
