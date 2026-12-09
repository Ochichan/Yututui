use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;

use crate::app::{App, MouseTarget};
use crate::theme::ThemeRole as R;

const ACTION_WIDTH: u16 = 2;

pub(super) fn reserved_width(app: &App, video_id: &str) -> u16 {
    ACTION_WIDTH
        + if app.why_gem_for(video_id).is_some() {
            ACTION_WIDTH
        } else {
            0
        }
}

pub(super) fn render(
    frame: &mut Frame,
    app: &App,
    row: Rect,
    index: usize,
    video_id: &str,
    selected: bool,
) -> u16 {
    let reserved = reserved_width(app, video_id).min(row.width);
    let selected_bg = selected.then(|| app.theme.color(R::SelectionBg));
    let action_rect = |offset: u16| Rect {
        x: row.right().saturating_sub(offset.min(row.width)),
        y: row.y,
        width: ACTION_WIDTH.min(row.width),
        height: row.height.min(1),
    };

    let del_rect = action_rect(ACTION_WIDTH);
    // Use selection fg on highlighted rows; error/accent on selection bg drops to ~1.1:1.
    let del_style = selected_bg.map_or_else(
        || app.theme.style(R::Error),
        |bg| Style::default().fg(app.theme.color(R::SelectionFg)).bg(bg),
    );
    frame.render_widget(Paragraph::new(Line::from("✗").style(del_style)), del_rect);
    if !del_rect.is_empty() {
        app.register_mouse_button(del_rect, MouseTarget::QueueDel(index));
    }

    if app.why_gem_for(video_id).is_some() && row.width >= ACTION_WIDTH.saturating_mul(2) {
        let why_rect = action_rect(ACTION_WIDTH.saturating_mul(2));
        let why_style = selected_bg.map_or_else(
            || app.theme.style(R::Accent),
            |bg| Style::default().fg(app.theme.color(R::SelectionFg)).bg(bg),
        );
        frame.render_widget(Paragraph::new(Line::from("?").style(why_style)), why_rect);
        app.register_mouse_button(why_rect, MouseTarget::QueueWhyGem(index));
    }

    reserved
}
