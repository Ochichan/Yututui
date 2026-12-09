pub mod anim;
pub mod ascii_art;
pub mod buttons;
pub mod control_box;
pub mod layout;
pub mod marquee;
pub mod mascot;
pub mod retro;
pub mod scroll;
pub mod text;
pub mod track_row;
pub mod views;

use ratatui::Frame;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};

use crate::app::{ActiveSearchSurface, App, Mode, StatusKind};
use crate::theme::ThemeRole as R;

pub fn render(frame: &mut Frame, app: &App) {
    app.clear_mouse_regions();
    let area = frame.area();
    frame.render_widget(
        Block::default().style(
            Style::default()
                .fg(app.theme.color(R::TextPrimary))
                .bg(app.theme.color(R::Background)),
        ),
        area,
    );
    // Reset per-frame render bridges so stale Player/list state never leaks across modes.
    app.art.rect.set(None);
    app.bridges.marquee_ran.set(false);
    app.bridges.canvas_active.set(false);
    app.bridges.canvas_heavy_active.set(false);
    // Modals still run in Mini tier because they capture input.
    let mut tier = layout::tier(area);
    // Settings and Server Library have narrow layouts that stay usable down to 30 columns.
    let issue_114_narrow_surface = app.mode == Mode::Settings
        || (app.mode == Mode::Library
            && !app.local_dedicated_mode
            && app.server.library.source == crate::app::LibrarySource::OpenSubsonic);
    if tier == layout::UiTier::Mini
        && issue_114_narrow_surface
        && area.width >= 30
        && area.height >= layout::MINI_MIN_H
    {
        tier = layout::UiTier::Full;
    }
    app.bridges.ui_tier.set(tier);
    if tier == layout::UiTier::Mini {
        views::mini::render(frame, app, area);
    } else {
        match app.mode {
            Mode::Player => views::player::render(frame, app, area),
            Mode::Search if app.active_search_surface() == ActiveSearchSurface::Local => {
                views::local_find::render(frame, app, area)
            }
            Mode::Search => views::search::render(frame, app, area),
            Mode::Library if app.local_dedicated_mode => views::local::render(frame, app, area),
            Mode::Library => views::library::render(frame, app, area),
            Mode::Settings => views::settings::render(frame, app, area),
            Mode::Ai => views::ai::render(frame, app, area),
            Mode::Artist => views::artist::render(frame, app, area),
        }
        // Player draws its own dropdowns in-view so they stay under the queue popup.
        if app.mode != Mode::Player && app.control_box_active() {
            if app.dropdowns.eq_open {
                control_box::render_eq_dropdown(frame, app, area);
            }
            if app.dropdowns.streaming_open {
                control_box::render_streaming_dropdown(frame, app, area);
            }
        }
    }
    views::onboarding::render_beginner_coach(frame, app, area);
    if app.overlays.help_visible {
        views::help::render(frame, app, area);
    }
    if app.overlays.mouse_help_visible {
        views::help::render_mouse(frame, app, area);
    }
    if app.overlays.about_visible {
        views::about::render(frame, app, area);
    }
    views::why_ai::render(frame, app, area);
    if app.overlays.station_card.is_some() {
        views::station_card::render(frame, app, area);
    }
    if app.overlays.listening.is_some() {
        views::listening::render(frame, app, area);
    }
    if app.overlays.now_playing_overlay.is_some() {
        views::now_playing::render(frame, app, area);
    }
    if let Some(confirm) = app.radio_mode.pending_radio_mode_confirm {
        views::player::render_radio_mode_confirm(frame, app, area, confirm);
    }
    if let Some(confirm) = app.local_mode.pending_confirm {
        views::local::render_local_mode_confirm(frame, app, area, confirm);
    }
    if let Some(confirm) = &app.local_mode.pending_organize_confirm {
        views::local::render_local_organize_confirm(frame, app, area, confirm);
    }
    if let Some(confirm) = &app.local_mode.pending_accept_all_confirm {
        views::local::render_local_accept_all_confirm(frame, app, area, confirm);
    }
    if let Some(session_id) = &app.local_mode.pending_import_record_delete {
        views::local::render_local_import_delete_confirm(frame, app, area, session_id);
    }
    if let Some(conflict) = &app.overlays.key_conflict {
        views::settings::render_conflict(frame, app, area, conflict);
    }
    if let Some(confirm) = app.overlays.pending_settings_confirm {
        views::settings::render_confirm(frame, app, area, confirm);
    }
    if app
        .settings
        .as_ref()
        .is_some_and(|state| state.color_picker.is_some())
    {
        views::color_picker::render(frame, app, area);
    }
    if app.overlays.spotify_picker.is_some() {
        views::settings::render_spotify_picker(frame, app, area);
    }
    if app.overlays.audio_output_picker.is_some() {
        views::audio_output_picker::render(frame, app, area);
    }
    if app.overlays.recording_settings.is_some() {
        views::settings::render_recording_settings(frame, app, area);
    }
    if app.library_ui.create_input.is_some() {
        views::library::render_playlist_create(frame, app, area);
    }
    if app.library_ui.confirm_playlist_delete.is_some() {
        views::library::render_confirm_playlist_delete(frame, app, area);
    }
    if app.library_ui.confirm_delete.is_some() {
        views::library::render_confirm_delete(frame, app, area);
    }
    if app.library_ui.confirm_download.is_some() {
        views::library::render_confirm_download(frame, app, area);
    }
    if app.server.library.playlist_preview.is_some() {
        views::server_playlist_preview::render(frame, app, area);
    }
    if app.server.library.playlist_create.is_some() {
        views::server_playlist_create::render(frame, app, area);
    }
    if app.server.library.playlist_recovery.is_some() {
        views::server_playlist_recovery::render(frame, app, area);
    }
    if app.playlist_picker.is_some() {
        views::library::render_playlist_picker(frame, app, area);
    }
    if app.overlays.recordings_browser.is_some() {
        views::settings::render_recordings_browser(frame, app, area);
    }
    if app.overlays.context_menu.is_some() {
        views::context_menu::render(frame, app, area);
    }
    if app.tool_setup.is_some() {
        views::onboarding::render_tool_setup(frame, app, area);
    }
    if app.sleep.popup.is_some() {
        views::sleep_timer::render(frame, app, area);
    }
    if app.personal_state.sync_ui.modal_open() {
        views::settings::render_sync_wizard(frame, app, area);
    }
    if app.server.settings.modal_open() {
        views::settings::render_music_server_wizard(frame, app, area);
    }
    if app.overlays.command_palette.is_some() {
        views::command_palette::render(frame, app, area);
    }
    retro::scrub_frame(frame, app);
}

pub fn centered_list_popup(area: Rect, body_rows: usize, chrome_rows: u16, min_w: u16) -> Rect {
    let max_w = area.width.saturating_sub(2).max(24);
    let box_w = (area.width.saturating_mul(3) / 5).clamp(min_w.min(max_w), max_w);
    let max_h = (area.height.saturating_mul(7) / 10).max(chrome_rows + 1);
    let body = u16::try_from(body_rows).unwrap_or(u16::MAX);
    let box_h = body.saturating_add(chrome_rows).min(max_h);
    Rect {
        x: area.x + area.width.saturating_sub(box_w) / 2,
        y: area.y + area.height.saturating_sub(box_h) / 2,
        width: box_w,
        height: box_h,
    }
    .intersection(area)
}

pub(in crate::ui) fn status_band_active(app: &App) -> bool {
    !app.status.text.is_empty() && !app.control_box_active()
}

pub(in crate::ui) fn render_status_band(frame: &mut Frame, app: &App, area: Rect) {
    if let Some(line) = anim::status_toast_line(app, area.width) {
        frame.render_widget(Paragraph::new(line), area);
    } else {
        let role = match app.status.kind {
            StatusKind::Error => R::Error,
            StatusKind::Info => R::Success,
        };
        frame.render_widget(
            Paragraph::new(
                Line::from(app.status.text.as_str())
                    .style(app.theme.style(role))
                    .alignment(Alignment::Center),
            ),
            area,
        );
    }
}

pub(in crate::ui) fn selection_highlight(app: &App) -> Style {
    anim::selection_style(
        app,
        Style::default()
            .fg(app.theme.color(R::SelectionFg))
            .bg(app.theme.color(R::SelectionBg))
            .add_modifier(Modifier::BOLD),
    )
}

pub fn popup_bg(app: &App) -> Color {
    match app.theme.color(R::Background) {
        Color::Reset => app.theme.color(R::TextInverse),
        bg => bg,
    }
}

pub fn popup_style(app: &App, role: R) -> Style {
    app.theme.style(role).bg(popup_bg(app))
}

pub fn confirm_border_style(app: &App) -> Style {
    popup_style(app, R::BorderFocused).add_modifier(ratatui::style::Modifier::BOLD)
}

pub fn confirm_button_style(app: &App) -> Style {
    popup_style(app, R::Accent).add_modifier(ratatui::style::Modifier::BOLD)
}

pub fn confirm_gap_style(app: &App) -> Style {
    popup_style(app, R::TextMuted)
}

pub fn render_popup_background(frame: &mut Frame, app: &App, area: Rect) {
    frame.render_widget(Clear, area);
    frame.render_widget(
        Block::default().style(Style::default().bg(popup_bg(app))),
        area,
    );
}

pub fn render_modal_background(frame: &mut Frame, app: &App, area: Rect) {
    if !app.retro_mode() {
        let full = frame.area();
        let buf = frame.buffer_mut();
        for y in full.top()..full.bottom() {
            let in_y = y >= area.top() && y < area.bottom();
            for x in full.left()..full.right() {
                if in_y && x >= area.left() && x < area.right() {
                    continue;
                }
                if let Some(cell) = buf.cell_mut((x, y)) {
                    cell.modifier.insert(ratatui::style::Modifier::DIM);
                }
            }
        }
    }
    render_popup_background(frame, app, area);
}

pub fn seal_popup_background(frame: &mut Frame, app: &App, area: Rect) {
    let bg = popup_bg(app);
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = frame.buffer_mut().cell_mut((x, y))
                && cell.bg == Color::Reset
            {
                cell.set_bg(bg);
            }
        }
    }
    // Runs after background sealing so every cell has a concrete background to blend from.
    anim::popup_fade_overlay(frame, app, area);
}

pub fn mark_art_rows_for_popup(_frame: &mut Frame, _app: &App, _popup: Rect) {
    // No-op: `App::sync_art_overlay_state` handles redraws on overlay transitions.
    // Re-planting Kitty row anchors here slices album art under the per-cell placeholder patch.
}
