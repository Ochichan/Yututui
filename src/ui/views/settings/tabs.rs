//! Width-aware Settings tab strip.

use std::ops::Range;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use crate::app::{App, MouseTarget};
use crate::settings::{SettingsState, SettingsTab};
use crate::theme::ThemeRole as R;
use crate::ui::buttons;

const DIVIDER: &str = " ";
const BEFORE: &str = "‹ ";
const AFTER: &str = " ›";

fn tab_widths() -> [u16; SettingsTab::ALL.len()] {
    std::array::from_fn(|index| {
        buttons::text_width(SettingsTab::ALL[index].label()).saturating_add(2)
    })
}

pub(super) fn render(frame: &mut Frame, app: &App, settings: &SettingsState, area: Rect) {
    if area.is_empty() {
        return;
    }
    let theme = &settings.draft.theme;
    let active_style = Style::default()
        .fg(theme.color(R::SelectionFg))
        .bg(theme.color(R::SelectionBg))
        .add_modifier(Modifier::BOLD);
    let muted = theme.style(R::TextMuted);
    let widths = tab_widths();
    let visible = visible_range_with_widths(settings.tab.index(), area.width, &widths);
    let buf = frame.buffer_mut();
    let mut x = area.x;
    let right = area.right();

    let mut truncated = false;
    let mut emit = |text: &str, style: Style, x: &mut u16| {
        if truncated {
            return;
        }
        let (next_x, hit_end) =
            crate::ui::text::write_paragraph_text(buf, *x, area.y, right, text, style);
        *x = next_x;
        truncated = hit_end;
    };

    if visible.start > 0 {
        emit(BEFORE, muted, &mut x);
    }
    for index in visible.clone() {
        if index > visible.start {
            emit(DIVIDER, muted, &mut x);
        }
        let tab = SettingsTab::ALL[index];
        let width = widths[index];
        let available = right.saturating_sub(x);
        if available > 0 {
            app.register_mouse_button(
                Rect {
                    x,
                    y: area.y,
                    width: width.min(available),
                    height: 1,
                },
                MouseTarget::SettingsTab(index),
            );
        }
        let style = if settings.tab == tab {
            crate::ui::anim::active_tab_style(app, crate::ui::anim::TabPop::Inner, active_style)
        } else {
            muted
        };
        emit(" ", style, &mut x);
        emit(tab.label(), style, &mut x);
        emit(" ", style, &mut x);
    }
    if visible.end < SettingsTab::ALL.len() {
        emit(AFTER, muted, &mut x);
    }
}

fn visible_range_with_widths(
    active: usize,
    width: u16,
    widths: &[u16; SettingsTab::ALL.len()],
) -> Range<usize> {
    let len = SettingsTab::ALL.len();
    if len == 0 {
        return 0..0;
    }
    let active = active.min(len - 1);
    let mut best: Option<(usize, usize, usize, usize)> = None;
    for start in 0..=active {
        for end in active + 1..=len {
            let used = range_width_with_widths(start..end, widths);
            if used > width {
                continue;
            }
            let count = end - start;
            let imbalance = (active - start).abs_diff(end - active - 1);
            let candidate = (count, usize::MAX - imbalance, start, end);
            if best.is_none_or(|current| candidate > current) {
                best = Some(candidate);
            }
        }
    }
    best.map_or(active..active + 1, |(_, _, start, end)| start..end)
}

fn range_width_with_widths(range: Range<usize>, widths: &[u16; SettingsTab::ALL.len()]) -> u16 {
    let tabs = range
        .clone()
        .map(|index| widths[index])
        .fold(0u16, u16::saturating_add);
    let dividers = range
        .len()
        .saturating_sub(1)
        .saturating_mul(buttons::text_width(DIVIDER) as usize) as u16;
    let before = if range.start > 0 {
        buttons::text_width(BEFORE)
    } else {
        0
    };
    let after = if range.end < SettingsTab::ALL.len() {
        buttons::text_width(AFTER)
    } else {
        0
    };
    tabs.saturating_add(dividers)
        .saturating_add(before)
        .saturating_add(after)
}
