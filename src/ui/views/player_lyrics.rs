//! Synced-lyrics rendering and its frame-local mouse hit map.

use std::sync::Arc;
use std::time::Instant;

use ratatui::Frame;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, MouseTarget};
use crate::t;
use crate::theme::ThemeRole as R;
use crate::ui::text::{
    StackStr, paragraph_line_offset, paragraph_truncated_width, write_paragraph_text,
};

fn draw_centered_line(buf: &mut ratatui::buffer::Buffer, area: Rect, text: &str, style: Style) {
    if area.width == 0 || area.height == 0 || text.is_empty() {
        return;
    }
    let width = UnicodeWidthStr::width(text).min(usize::from(u16::MAX)) as u16;
    let fitted = if width <= area.width {
        width
    } else {
        paragraph_truncated_width([text], area.width)
    };
    let x = area.x + paragraph_line_offset(fitted, area.width, Alignment::Center);
    write_paragraph_text(buf, x, area.y, area.right(), text, style);
}

pub(super) fn render(frame: &mut Frame, app: &App, area: Rect) {
    let dim = app.theme.style(R::LyricsDim);
    let Some(track) = app.current_loaded_lyrics() else {
        render_empty(frame, app, area, dim);
        return;
    };
    if area.height == 0 {
        return;
    }

    let current = app
        .lyrics
        .active_index
        .filter(|index| *index < track.lines.len());
    let start = current
        .unwrap_or(0)
        .saturating_sub(usize::from(area.height) / 2);
    let current_style = crate::ui::anim::lyrics_current_style(
        app,
        app.theme
            .style(R::LyricsCurrent)
            .add_modifier(Modifier::BOLD),
    );

    let buf = frame.buffer_mut();
    for (row, (line_index, lyric)) in track
        .lines
        .iter()
        .enumerate()
        .skip(start)
        .take(usize::from(area.height))
        .enumerate()
    {
        let rect = Rect::new(area.x, area.y + row as u16, area.width, 1);
        let style = if Some(line_index) == current {
            current_style
        } else {
            let distance = current.map_or(0, |index| index.abs_diff(line_index));
            crate::ui::anim::lyrics_dim_style(app, dim, distance)
        };
        draw_centered_line(buf, rect, &lyric.text, style);
        app.register_mouse_button(
            rect,
            MouseTarget::LyricsLine {
                video_id: Arc::clone(&track.video_id),
                line_index,
            },
        );
    }

    render_delay_osd(frame, app, area, &track.video_id);
}

fn render_empty(frame: &mut Frame, app: &App, area: Rect, dim: Style) {
    let base = if app.lyrics.loading {
        t!("Searching lyrics", "가사 검색 중", "歌詞を検索中")
    } else if app.lyrics.track.is_some() {
        t!(
            "No synced lyrics found.",
            "동기화된 가사가 없어요.",
            "同期歌詞が見つかりません。"
        )
    } else {
        t!("Fetching lyrics", "가사 가져오는 중", "歌詞を取得中")
    };
    let buf = frame.buffer_mut();
    if app.lyrics.track.is_some() && !app.lyrics.loading {
        draw_centered_line(buf, area, base, dim);
    } else {
        let mut msg = StackStr::<96>::new();
        msg.push_str(base);
        if let Some(dots) = crate::ui::anim::activity_dots(app) {
            msg.push_str(dots);
        } else {
            msg.push_str("…");
        }
        draw_centered_line(buf, area, msg.as_str(), dim);
    }
}

fn render_delay_osd(frame: &mut Frame, app: &App, area: Rect, video_id: &Arc<str>) {
    if area.width < 3 || area.height == 0 {
        return;
    }
    let expanded = app
        .lyrics
        .delay_osd_until
        .is_some_and(|deadline| deadline > Instant::now());
    if !expanded {
        return render_handle(frame, app, area, video_id);
    }
    let value = delay_label(app);
    let base = Style::default()
        .fg(app.theme.color(R::TextMuted))
        .bg(app.theme.color(R::Background));
    let accent = Style::default()
        .fg(app.theme.color(R::Accent))
        .bg(app.theme.color(R::Background))
        .add_modifier(Modifier::BOLD);
    let segments = [
        ("[ ", base),
        ("−", accent),
        (" ", base),
        (value.as_str(), base),
        (" ", base),
        ("+", accent),
        (" ]", base),
    ];
    let expanded_w: usize = segments.iter().map(|(text, _)| text.width()).sum();
    if expanded_w > usize::from(area.width) {
        return render_handle(frame, app, area, video_id);
    }

    let width = expanded_w as u16;
    let rect = Rect::new(area.right() - width, area.bottom() - 1, width, 1);
    let buf = frame.buffer_mut();
    let mut x = rect.x;
    for (text, style) in segments {
        let (next_x, truncated) = write_paragraph_text(buf, x, rect.y, rect.right(), text, style);
        x = next_x;
        if truncated {
            break;
        }
    }

    // Rows were registered first. This full blocker consumes the value and padding, and the
    // two one-cell action targets are registered last so only the visible buttons win.
    app.register_mouse_button(rect, MouseTarget::LyricsDelayBlock);
    app.register_mouse_button(
        Rect::new(rect.x + 2, rect.y, 1, 1),
        MouseTarget::LyricsDelayEarlier {
            video_id: Arc::clone(video_id),
        },
    );
    app.register_mouse_button(
        Rect::new(rect.right() - 3, rect.y, 1, 1),
        MouseTarget::LyricsDelayLater {
            video_id: Arc::clone(video_id),
        },
    );
}

fn render_handle(frame: &mut Frame, app: &App, area: Rect, video_id: &Arc<str>) {
    let rect = Rect::new(area.right() - 3, area.bottom() - 1, 3, 1);
    let style = Style::default()
        .fg(app.theme.color(R::Accent))
        .bg(app.theme.color(R::Background))
        .add_modifier(Modifier::BOLD);
    write_paragraph_text(
        frame.buffer_mut(),
        rect.x,
        rect.y,
        rect.right(),
        "[±]",
        style,
    );
    app.register_mouse_button(
        rect,
        MouseTarget::LyricsDelayHandle {
            video_id: Arc::clone(video_id),
        },
    );
}

fn delay_label(app: &App) -> StackStr<16> {
    use std::fmt::Write as _;
    let mut out = StackStr::<16>::new();
    let seconds = app.lyrics.delay.seconds();
    if app.lyrics.delay.steps() == 0 {
        out.push_str("0.0s");
    } else if seconds.is_sign_negative() {
        let _ = write!(out, "−{:.1}s", seconds.abs());
    } else {
        let _ = write!(out, "+{seconds:.1}s");
    }
    out
}
