use ratatui::Frame;
use ratatui::layout::Rect;

use crate::app::{App, Mode};
use crate::ui::control_box;

pub fn render(frame: &mut Frame, app: &App, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let animated = app.mode == Mode::Player;
    // Direct row offsets preserve title -> seek -> transport priority where ratatui Layout would collapse rows.
    let row = |offset: u16| Rect {
        x: area.x,
        y: area.y.saturating_add(offset),
        width: area.width,
        height: 1,
    };
    control_box::render_title_row(frame, app, row(0), animated, true);
    if area.height >= 2 {
        control_box::render_seekbar(frame, app, row(1), animated);
    }
    if area.height >= 3 {
        control_box::render_controls(frame, app, row(2), animated);
    }
    if area.height >= 4 {
        control_box::render_status_line(frame, app, row(3), animated);
    }
    // Render open dropdowns/queue in Mini so active popups do not capture input invisibly.
    if app.dropdowns.eq_open {
        control_box::render_eq_dropdown(frame, app, area);
    }
    if app.dropdowns.streaming_open {
        control_box::render_streaming_dropdown(frame, app, area);
    }
    app.queue_popup.rect.set(None);
    if app.queue_popup.open {
        super::player::render_queue_popup(frame, app, area);
    }
    super::settings::render_spotify_import_mode_dropdown_popup(frame, app, area);
}
