//! Optional animations gated by `AnimationsConfig`; off-mode returns inputs unchanged and direct writes use width-1 glyphs.

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, Mode};
use crate::theme::ThemeRole as R;
use crate::ui::marquee::col_window;

pub use crate::ui::marquee::selected_marquee;

mod canvas;
mod canvas_ext;
mod canvas_sim;
mod element_ext;

pub use canvas::render_canvas_composite;
pub use element_ext::{
    border_chase_overlay, pause_flash_overlay, progress_sparkle_overlay, time_glow_gauge_style,
    time_glow_label, time_glow_label_style,
};

/// Wall-clock one-shot durations shared by `App::detect_fx` and render progress.
pub mod fx_window {
    pub const TRACK_INTRO_MS: u64 = 800;
    pub const LIKE_MS: u64 = 700;
    pub const VOLUME_MS: u64 = 750;
    pub const SEEK_MS: u64 = 350;
    pub const SWITCH_MS: u64 = 350;
    pub const LIST_MS: u64 = 600;
    pub const POPUP_MS: u64 = 160;
    pub const LYRIC_MS: u64 = 450;
    pub const PAUSE_MS: u64 = 320;
    pub const TOAST_COLS_PER_SEC: u64 = 70;

    pub fn toast_ms(cols: usize) -> u64 {
        (250 + cols as u64 * 1000 / TOAST_COLS_PER_SEC).min(1600)
    }
}

fn wave(frame: u64, period: u64) -> f64 {
    let p = period.max(1);
    let t = (frame % p) as f64 / p as f64;
    0.5 - 0.5 * (std::f64::consts::TAU * t).cos()
}

fn ease_out_cubic(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

fn fx_t(app: &App, start: Option<u64>, ms: u64) -> Option<f64> {
    let start = start?;
    let f = app.anim_frame();
    if f < start {
        // Stale start frame after frame-counter reset.
        return None;
    }
    let len = app.anim_ms_frames(ms).max(1);
    let elapsed = f - start;
    if elapsed >= len {
        return None;
    }
    Some(elapsed as f64 / len as f64)
}

fn hash32(x: u64) -> u32 {
    let mut z = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) & 0xFFFF_FFFF) as u32
}

fn to_rgb(c: Color) -> (u8, u8, u8) {
    match c {
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Black => (0, 0, 0),
        Color::Red => (205, 49, 49),
        Color::Green => (13, 188, 121),
        Color::Yellow => (229, 229, 16),
        Color::Blue => (36, 114, 200),
        Color::Magenta => (188, 63, 188),
        Color::Cyan => (17, 168, 205),
        Color::Gray => (118, 118, 118),
        Color::DarkGray => (84, 84, 84),
        Color::LightRed => (241, 76, 76),
        Color::LightGreen => (35, 209, 139),
        Color::LightYellow => (245, 245, 67),
        Color::LightBlue => (59, 142, 234),
        Color::LightMagenta => (214, 112, 214),
        Color::LightCyan => (41, 184, 219),
        Color::White => (229, 229, 229),
        _ => (160, 160, 160),
    }
}

fn lerp_color(a: Color, b: Color, t: f64) -> Color {
    let t = t.clamp(0.0, 1.0);
    let (ar, ag, ab) = to_rgb(a);
    let (br, bg, bb) = to_rgb(b);
    let mix = |x: u8, y: u8| (f64::from(x) + (f64::from(y) - f64::from(x)) * t).round() as u8;
    Color::Rgb(mix(ar, br), mix(ag, bg), mix(ab, bb))
}

fn put_char(buf: &mut Buffer, x: u16, y: u16, ch: char, style: Style) {
    if let Some(cell) = buf.cell_mut((x, y)) {
        cell.set_char(ch).set_style(style);
    }
}

const TITLE_SEPARATOR: &str = " — ";
const TITLE_LOOP_GAP: &str = "   •   ";

fn title_body(title: &str, artist: &str) -> String {
    let mut body = String::with_capacity(
        title
            .len()
            .saturating_add(TITLE_SEPARATOR.len())
            .saturating_add(artist.len()),
    );
    body.push_str(title);
    body.push_str(TITLE_SEPARATOR);
    body.push_str(artist);
    body
}

fn for_each_title_window_char(
    title: &str,
    artist: &str,
    window: Option<(usize, usize)>,
    mut visit: impl FnMut(char),
) {
    let sources = [
        title,
        TITLE_SEPARATOR,
        artist,
        TITLE_LOOP_GAP,
        title,
        TITLE_SEPARATOR,
        artist,
        TITLE_LOOP_GAP,
    ];
    let source_count = if window.is_some() { sources.len() } else { 3 };
    let (start_col, width) = window.unwrap_or((0, usize::MAX));
    let mut col = 0usize;
    let mut taken = 0usize;
    for source in &sources[..source_count] {
        for ch in source.chars() {
            let ch_width = UnicodeWidthChar::width(ch).unwrap_or(0);
            if col < start_col {
                col += ch_width;
                continue;
            }
            if taken + ch_width > width {
                return;
            }
            visit(ch);
            taken += ch_width;
        }
    }
}

// 6-cell shimmer band plus up to 2 base tails.
const TITLE_MAX_STYLE_RUNS: usize = 8;

pub fn title_line(
    app: &App,
    title: &str,
    artist: &str,
    liked: bool,
    width: u16,
) -> Option<Line<'static>> {
    let a = app.animations();
    if !(a.master && (a.title || a.heart)) {
        return None;
    }
    let f = app.anim_frame();
    let span_capacity = if a.title {
        TITLE_MAX_STYLE_RUNS + usize::from(liked)
    } else {
        1 + usize::from(liked)
    };
    let mut spans: Vec<Span<'static>> = Vec::with_capacity(span_capacity);

    if liked {
        let style = if a.heart {
            let t = wave(f, 28);
            Style::default()
                .fg(lerp_color(
                    app.theme.color(R::Error),
                    app.theme.color(R::AccentAlt),
                    t,
                ))
                .add_modifier(Modifier::BOLD)
        } else {
            app.theme.style(R::TextPrimary).add_modifier(Modifier::BOLD)
        };
        spans.push(Span::styled("♥ ", style));
    }

    if a.title {
        let base = app.theme.color(R::TextPrimary);
        let bright = app.theme.color(R::Accent);
        let used = if liked { 2 } else { 0 };
        let avail = (width as usize).saturating_sub(used);
        let total = UnicodeWidthStr::width(title)
            .saturating_add(UnicodeWidthStr::width(TITLE_SEPARATOR))
            .saturating_add(UnicodeWidthStr::width(artist));

        let window = if total > avail && avail > 4 {
            let period = total
                .saturating_add(UnicodeWidthStr::width(TITLE_LOOP_GAP))
                .max(1);
            let start = (f / 4) as usize % period;
            Some((start, avail))
        } else {
            None
        };

        let mut visible_chars = 0usize;
        for_each_title_window_char(title, artist, window, |_| visible_chars += 1);
        let span_len = visible_chars as f64 + 8.0;
        let head = (f as f64 / 2.0) % span_len;
        let mut col = 0.0f64;
        let mut builder = RunBuilder::new(spans);
        for_each_title_window_char(title, artist, window, |ch| {
            let d = (col - head).abs();
            let b = (1.0 - d / 3.0).clamp(0.0, 1.0);
            let style = Style::default()
                .fg(lerp_color(base, bright, b))
                .add_modifier(Modifier::BOLD);
            builder.push(ch, style);
            col += UnicodeWidthChar::width(ch).unwrap_or(1) as f64;
        });
        spans = builder.finish();
    } else {
        spans.push(Span::styled(
            title_body(title, artist),
            app.theme.style(R::TextPrimary).add_modifier(Modifier::BOLD),
        ));
    }

    Some(Line::from(spans).alignment(Alignment::Center))
}

pub fn render_title_line(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    title: &str,
    artist: &str,
    liked: bool,
) -> bool {
    let a = app.animations();
    if !(a.master && (a.title || a.heart)) {
        return false;
    }
    if area.width == 0 || area.height == 0 {
        return true;
    }
    let f = app.anim_frame();
    let heart_style = if liked {
        if a.heart {
            let t = wave(f, 28);
            Style::default()
                .fg(lerp_color(
                    app.theme.color(R::Error),
                    app.theme.color(R::AccentAlt),
                    t,
                ))
                .add_modifier(Modifier::BOLD)
        } else {
            app.theme.style(R::TextPrimary).add_modifier(Modifier::BOLD)
        }
    } else {
        Style::default()
    };

    let buf = frame.buffer_mut();
    if a.title {
        let base = app.theme.color(R::TextPrimary);
        let bright = app.theme.color(R::Accent);
        let used = if liked { 2 } else { 0 };
        let avail = (area.width as usize).saturating_sub(used);
        let total = UnicodeWidthStr::width(title)
            .saturating_add(UnicodeWidthStr::width(TITLE_SEPARATOR))
            .saturating_add(UnicodeWidthStr::width(artist));

        let window = if total > avail && avail > 4 {
            let period = total
                .saturating_add(UnicodeWidthStr::width(TITLE_LOOP_GAP))
                .max(1);
            let start = (f / 4) as usize % period;
            Some((start, avail))
        } else {
            None
        };

        let mut visible_chars = 0usize;
        let mut fitted_w: u16 = if liked { 2.min(area.width) } else { 0 };
        let mut fit_stopped = false;
        for_each_title_window_char(title, artist, window, |ch| {
            visible_chars += 1;
            if !fit_stopped && !ch.is_control() {
                let cw = UnicodeWidthChar::width(ch).unwrap_or(0) as u16;
                if cw > 0 {
                    if fitted_w.saturating_add(cw) <= area.width {
                        fitted_w = fitted_w.saturating_add(cw);
                    } else {
                        fit_stopped = true;
                    }
                }
            }
        });
        let mut x = area.x
            + crate::ui::text::paragraph_line_offset(fitted_w, area.width, Alignment::Center);
        let mut truncated = false;
        if liked {
            let (nx, hit) = crate::ui::text::write_paragraph_text(
                buf,
                x,
                area.y,
                area.right(),
                "♥ ",
                heart_style,
            );
            x = nx;
            truncated = hit;
        }
        let span_len = visible_chars as f64 + 8.0;
        let head = (f as f64 / 2.0) % span_len;
        let mut col = 0.0f64;
        let mut ch_buf = [0u8; 4];
        let mut run = crate::ui::text::StackStr::<256>::new();
        let mut run_style: Option<Style> = None;
        let mut prev_zwj = false;
        for_each_title_window_char(title, artist, window, |ch| {
            let cw = UnicodeWidthChar::width(ch);
            // Keep combining marks and ZWJ sequences attached to their base grapheme run.
            let extends_grapheme =
                !run.is_empty() && (prev_zwj || (!ch.is_control() && cw == Some(0)));
            if !truncated {
                let d = (col - head).abs();
                let b = (1.0 - d / 3.0).clamp(0.0, 1.0);
                let style = Style::default()
                    .fg(lerp_color(base, bright, b))
                    .add_modifier(Modifier::BOLD);
                let s = ch.encode_utf8(&mut ch_buf);
                let need_flush = !extends_grapheme
                    && !run.is_empty()
                    && (run_style != Some(style) || run.len() + s.len() + 32 > 256);
                if need_flush {
                    let (nx, hit) = crate::ui::text::write_paragraph_text(
                        buf,
                        x,
                        area.y,
                        area.right(),
                        run.as_str(),
                        run_style.unwrap_or(style),
                    );
                    x = nx;
                    truncated = hit;
                    run.clear();
                }
                if !truncated {
                    if run.is_empty() {
                        run_style = Some(style);
                    }
                    run.push_str(s);
                }
            }
            prev_zwj = ch == '\u{200D}';
            col += cw.unwrap_or(1) as f64;
        });
        if !truncated && !run.is_empty() {
            let style =
                run_style.unwrap_or_else(|| Style::default().fg(base).add_modifier(Modifier::BOLD));
            let _ = crate::ui::text::write_paragraph_text(
                buf,
                x,
                area.y,
                area.right(),
                run.as_str(),
                style,
            );
        }
    } else {
        let base_style = app.theme.style(R::TextPrimary).add_modifier(Modifier::BOLD);
        let heart = if liked { "♥ " } else { "" };
        let fitted = crate::ui::text::paragraph_truncated_width(
            [heart, title, TITLE_SEPARATOR, artist],
            area.width,
        );
        let mut x =
            area.x + crate::ui::text::paragraph_line_offset(fitted, area.width, Alignment::Center);
        if liked {
            let (nx, hit) = crate::ui::text::write_paragraph_text(
                buf,
                x,
                area.y,
                area.right(),
                "♥ ",
                heart_style,
            );
            x = nx;
            if hit {
                return true;
            }
        }
        for piece in [title, TITLE_SEPARATOR, artist] {
            let (nx, hit) = crate::ui::text::write_paragraph_text(
                buf,
                x,
                area.y,
                area.right(),
                piece,
                base_style,
            );
            x = nx;
            if hit {
                break;
            }
        }
    }
    true
}
pub fn border_style(app: &App, base: Style) -> Style {
    let a = app.animations();
    if !(a.master && a.border) {
        return base;
    }
    let t = wave(app.anim_frame(), 90);
    base.fg(lerp_color(
        app.theme.color(R::BorderPrimary),
        app.theme.color(R::Accent),
        t,
    ))
}

pub fn controls_style(app: &App, base: Style) -> Style {
    let a = app.animations();
    if !(a.master && a.controls) {
        return base;
    }
    let t = wave(app.anim_frame(), 36);
    base.fg(lerp_color(
        app.theme.color(R::PlayerControl),
        app.theme.color(R::AccentAlt),
        t,
    ))
}

pub fn spinner_prefix(app: &App) -> Option<&'static str> {
    let a = app.animations();
    if !(a.master && a.spinner) {
        return None;
    }
    let syms = if app.retro_mode() {
        throbber_widgets_tui::ASCII.symbols
    } else {
        throbber_widgets_tui::BRAILLE_EIGHT.symbols
    };
    let i = (app.anim_frame() / 2) as usize % syms.len();
    Some(syms[i])
}

/// Retro mode substitutes CP437 shades because most eighth-blocks are absent from 256-glyph console fonts.
const BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const RETRO_BLOCKS: [char; 8] = ['.', ':', '░', '░', '▒', '▒', '▓', '█'];
const EQ_BAR_COUNT: usize = 5;
const EQ_SEPARATOR_MAX_BYTES: usize = 4;
const EQ_BARS_UTF8_CAPACITY: usize = EQ_BAR_COUNT * 3 + EQ_SEPARATOR_MAX_BYTES;

fn bar_blocks(app: &App) -> &'static [char; 8] {
    if app.retro_mode() {
        &RETRO_BLOCKS
    } else {
        &BLOCKS
    }
}

pub fn eq_bars(app: &App) -> Option<String> {
    let a = app.animations();
    if !(a.master && a.eq_bars) {
        return None;
    }
    let blocks = bar_blocks(app);
    let f = app.anim_frame();
    // Pre-size for 3-byte UTF-8 bar glyphs plus the separator prefix added by control_box.
    let mut s = String::with_capacity(EQ_BARS_UTF8_CAPACITY);
    for i in 0..EQ_BAR_COUNT as u64 {
        let t = wave(f + i * 7, 16 + i * 3) * 0.6 + wave(f * 2 + i * 5, 9 + i) * 0.4;
        let idx = (t * (blocks.len() - 1) as f64).round() as usize;
        s.push(blocks[idx.min(blocks.len() - 1)]);
    }
    Some(s)
}

pub fn write_eq_bars(app: &App, gap: &str, out: &mut crate::ui::text::StackStr<32>) -> bool {
    let a = app.animations();
    if !(a.master && a.eq_bars) {
        return false;
    }
    let blocks = bar_blocks(app);
    let f = app.anim_frame();
    out.push_str(gap);
    let mut ch_buf = [0u8; 4];
    for i in 0..EQ_BAR_COUNT as u64 {
        let t = wave(f + i * 7, 16 + i * 3) * 0.6 + wave(f * 2 + i * 5, 9 + i) * 0.4;
        let idx = (t * (blocks.len() - 1) as f64).round() as usize;
        out.push_str(blocks[idx.min(blocks.len() - 1)].encode_utf8(&mut ch_buf));
    }
    true
}
pub fn seekbar_overlay(frame: &mut Frame, app: &App, area: Rect, ratio: f64) {
    let a = app.animations();
    if !(a.master && a.seekbar) || area.width == 0 || area.height == 0 {
        return;
    }
    let filled = (f64::from(area.width) * ratio).round() as u16;
    if filled == 0 {
        return;
    }
    let f = app.anim_frame();
    let head = (f % u64::from(filled)) as u16;
    let gauge = app.theme.color(R::GaugeFilled);
    let buf = frame.buffer_mut();
    for k in 0..3u16 {
        if head < k {
            continue;
        }
        let x = area.x + head - k;
        if head - k >= filled {
            continue;
        }
        let t = 1.0 - f64::from(k) / 3.0;
        if let Some(cell) = buf.cell_mut((x, area.y)) {
            cell.set_bg(lerp_color(gauge, Color::Rgb(255, 255, 255), t));
        }
    }
}

struct RunBuilder {
    spans: Vec<Span<'static>>,
    run: String,
    style: Option<Style>,
}

impl RunBuilder {
    fn new(spans: Vec<Span<'static>>) -> Self {
        Self {
            spans,
            run: String::new(),
            style: None,
        }
    }

    fn push(&mut self, ch: char, style: Style) {
        if self.style != Some(style) {
            self.flush();
            self.style = Some(style);
        }
        self.run.push(ch);
    }

    fn flush(&mut self) {
        if let Some(style) = self.style.take()
            && !self.run.is_empty()
        {
            self.spans
                .push(Span::styled(std::mem::take(&mut self.run), style));
        }
        self.run.clear();
    }

    fn finish(mut self) -> Vec<Span<'static>> {
        self.flush();
        self.spans
    }
}

pub fn smooth_seek_ratio(app: &App, base: f64) -> f64 {
    let a = app.animations();
    if !(a.master && a.seekbar) || app.playback.paused || !app.animation_active() {
        return base;
    }
    let (Some(pos), Some(at), Some(dur)) = (
        app.playback.time_pos(),
        app.playback.time_pos_at(),
        app.playback.duration,
    ) else {
        return base;
    };
    if dur <= 0.0 {
        return base;
    }
    let live = pos + at.elapsed().as_secs_f64() * app.playback.speed.max(0.0);
    // Guard against NaN/inf slipping into ratatui's Gauge::ratio, which panics on NaN.
    (crate::util::finite_or(live, 0.0) / dur).clamp(0.0, 1.0)
}

pub fn seek_flash_overlay(frame: &mut Frame, app: &App, area: Rect, ratio: f64) {
    let a = app.animations();
    if !(a.master && a.seek_flash) || area.width == 0 || area.height == 0 {
        return;
    }
    let Some(t) = fx_t(app, app.fx.seek, fx_window::SEEK_MS) else {
        return;
    };
    let spread = ease_out_cubic(t);
    let head = ((f64::from(area.width) * ratio) as u16).min(area.width.saturating_sub(1));
    let radius = 1.0 + spread * 5.0;
    let gauge = app.theme.color(R::GaugeFilled);
    let empty = app.theme.color(R::GaugeEmpty);
    let buf = frame.buffer_mut();
    for dx in -6i32..=6 {
        let d = dx.unsigned_abs() as f64;
        if d > radius {
            continue;
        }
        let x = i32::from(area.x) + i32::from(head) + dx;
        if x < i32::from(area.x) || x >= i32::from(area.right()) {
            continue;
        }
        let b = (1.0 - d / radius.max(1.0)) * (1.0 - t);
        if let Some(cell) = buf.cell_mut((x as u16, area.y)) {
            let under = if (x - i32::from(area.x)) as f64 / f64::from(area.width.max(1)) < ratio {
                gauge
            } else {
                empty
            };
            cell.set_bg(lerp_color(under, Color::Rgb(255, 255, 255), b * 0.9));
        }
    }
}

pub fn volume_flash_overlay(frame: &mut Frame, app: &App, area: Rect) {
    let a = app.animations();
    if !(a.master && a.volume_flash) || area.width == 0 || area.height == 0 {
        return;
    }
    let Some(t) = fx_t(app, app.fx.volume, fx_window::VOLUME_MS) else {
        return;
    };
    let volume = app.playback.volume.clamp(0, 100);
    let edge_blink = if matches!(volume, 0 | 100) {
        0.82 + 0.18 * (std::f64::consts::PI * t).sin()
    } else {
        1.0
    };
    let alpha = ((1.0 - t) * 3.0).clamp(0.0, 1.0) * edge_blink;
    let vol = volume as f64 / 100.0;
    let filled = (vol * f64::from(area.width)).round() as u16;
    let bg = app.theme.color(R::Background);
    let on = lerp_color(bg, app.theme.color(R::GaugeFilled), alpha);
    let off = lerp_color(bg, app.theme.color(R::GaugeEmpty), alpha * 0.6);
    let buf = frame.buffer_mut();
    for i in 0..area.width {
        let (ch, color) = if i < filled {
            ('█', on)
        } else {
            ('░', off)
        };
        put_char(buf, area.x + i, area.y, ch, Style::default().fg(color));
    }
}

pub fn title_intro_line(
    app: &App,
    title: &str,
    artist: &str,
    liked: bool,
    width: u16,
) -> Option<Line<'static>> {
    let a = app.animations();
    if !(a.master && a.track_intro) {
        return None;
    }
    let t = fx_t(app, app.fx.track_intro, fx_window::TRACK_INTRO_MS)?;
    let heart = if liked { "♥ " } else { "" };
    let body = col_window(&format!("{heart}{title} — {artist}"), 0, width as usize);
    let total = UnicodeWidthStr::width(body.as_str());
    let reveal = ease_out_cubic(t) * (total as f64 + 5.0);
    let pad = (width as usize).saturating_sub(total) / 2;
    let base = app.theme.color(R::TextPrimary);
    let bright = app.theme.color(R::Accent);
    let mut b = RunBuilder::new(vec![Span::raw(" ".repeat(pad))]);
    let mut col = 0f64;
    for ch in body.chars() {
        if col >= reveal {
            break;
        }
        let glow = (1.0 - (reveal - col) / 5.0).clamp(0.0, 1.0);
        let style = Style::default()
            .fg(lerp_color(base, bright, glow))
            .add_modifier(Modifier::BOLD);
        b.push(ch, style);
        col += UnicodeWidthChar::width(ch).unwrap_or(1) as f64;
    }
    Some(Line::from(b.finish()).alignment(Alignment::Left))
}

pub fn status_toast_line(app: &App, width: u16) -> Option<Line<'static>> {
    let a = app.animations();
    let error = matches!(app.status.kind, crate::app::StatusKind::Error);
    let shake_on = a.master && a.error_shake && error;
    if !(shake_on || (a.master && a.toast)) {
        return None;
    }
    let text = app.status.text.as_str();
    if text.is_empty() {
        return None;
    }
    let cols = UnicodeWidthStr::width(text);
    let window_ms = fx_window::toast_ms(cols);
    let t = fx_t(app, app.fx.toast, window_ms)?;
    let type_frac = 1.0 - 250.0 / window_ms as f64;
    let progress = if a.toast {
        (t / type_frac.max(0.05)).min(1.0)
    } else {
        1.0
    };
    let shown = col_window(text, 0, width as usize);
    let shown_cols = UnicodeWidthStr::width(shown.as_str());
    let reveal = progress * shown_cols as f64;
    let role = match app.status.kind {
        crate::app::StatusKind::Error => R::Error,
        crate::app::StatusKind::Info => R::Success,
    };
    let style = app.theme.style(role);
    let mut pad = (width as usize).saturating_sub(shown_cols) / 2;
    if shake_on {
        let swing = (t * std::f64::consts::TAU * 6.0).sin() * 2.0 * (1.0 - t);
        pad = pad.saturating_add_signed(swing.round() as isize);
    }
    let mut b = RunBuilder::new(vec![Span::raw(" ".repeat(pad))]);
    let mut col = 0f64;
    for ch in shown.chars() {
        if col >= reveal {
            break;
        }
        b.push(ch, style);
        col += UnicodeWidthChar::width(ch).unwrap_or(1) as f64;
    }
    let mut spans = b.finish();
    if progress < 1.0 && (col as usize) < width as usize {
        spans.push(Span::styled("\u{2588}", app.theme.style(R::Accent)));
    }
    Some(Line::from(spans).alignment(Alignment::Left))
}

pub(in crate::ui) fn like_burst_active(app: &App, width: u16) -> bool {
    let a = app.animations();
    a.master && a.like_burst && width >= 12 && fx_t(app, app.fx.like, fx_window::LIKE_MS).is_some()
}

pub fn like_burst_overlay(frame: &mut Frame, app: &App, area: Rect, occupied_cols: u16) {
    if !like_burst_active(app, area.width) {
        return;
    }
    let Some(t) = fx_t(app, app.fx.like, fx_window::LIKE_MS) else {
        return;
    };
    let spread = ease_out_cubic(t);
    const GLYPHS: [char; 5] = ['♥', '✦', '·', '*', '♥'];
    let color = lerp_color(app.theme.color(R::Error), app.theme.color(R::AccentAlt), t);
    let cx = i32::from(area.x) + i32::from(area.width) / 2;
    let cy = i32::from(area.y);
    let keep_lo = cx - i32::from(occupied_cols) / 2 - 1;
    let keep_hi = cx + i32::from(occupied_cols) / 2 + 1;
    let buf = frame.buffer_mut();
    for i in 0..12u64 {
        if t > 0.55 && hash32(i * 97).is_multiple_of(3) {
            continue;
        }
        let ang = (i as f64 / 12.0 + f64::from(hash32(i) % 100) / 900.0) * std::f64::consts::TAU;
        let x = cx + (ang.cos() * (2.0 + spread * 14.0)).round() as i32;
        let y = cy + (ang.sin() * (0.4 + spread * 1.7)).round() as i32;
        if y < cy - 1 || y > cy + 1 {
            continue;
        }
        if x < i32::from(area.x) || x >= i32::from(area.right()) {
            continue;
        }
        if y == cy && x >= keep_lo && x <= keep_hi {
            continue;
        }
        let g = GLYPHS[(hash32(i * 31) as usize) % GLYPHS.len()];
        put_char(buf, x as u16, y as u16, g, Style::default().fg(color));
    }
}

pub fn selection_style(app: &App, base: Style) -> Style {
    let a = app.animations();
    if !(a.master && a.selection) {
        return base;
    }
    let Some(bg) = base.bg else { return base };
    let t = wave(app.anim_frame(), app.anim_ms_frames(2800)) * 0.35;
    base.bg(lerp_color(bg, app.theme.color(R::Accent), t))
}

pub fn stagger_style(app: &App, mode: Mode, vis: usize, base: Style) -> Style {
    let Some(alpha) = stagger_alpha(app, mode, vis) else {
        return base;
    };
    let bg_theme = app.theme.color(R::Background);
    let mut out = base;
    if let Some(fg) = base.fg {
        out = out.fg(lerp_color(bg_theme, fg, alpha));
    }
    if let Some(bg) = base.bg {
        out = out.bg(lerp_color(bg_theme, bg, alpha));
    }
    out
}

fn stagger_alpha(app: &App, mode: Mode, vis: usize) -> Option<f64> {
    let a = app.animations();
    if !(a.master && a.stagger) {
        return None;
    }
    let (start, m) = app.fx.list?;
    if m != mode {
        return None;
    }
    let t = fx_t(app, Some(start), fx_window::LIST_MS)?;
    let delay = (vis as f64).min(14.0) / 14.0 * 0.6;
    let alpha = ((t - delay) / 0.25).clamp(0.0, 1.0);
    Some(ease_out_cubic(alpha))
}

pub fn caret_span(app: &App, base: Style, bg: Color) -> Span<'static> {
    let a = app.animations();
    if !(a.master && a.caret) {
        return Span::styled("\u{2588}", base);
    }
    let on = base.fg.unwrap_or_else(|| app.theme.color(R::Accent));
    let alpha = (wave(app.anim_frame(), app.anim_ms_frames(1100)) * 1.6).clamp(0.0, 1.0);
    Span::styled("\u{2588}", base.fg(lerp_color(bg, on, alpha)))
}

pub fn caret_char(app: &App) -> char {
    let a = app.animations();
    if !(a.master && a.caret) {
        return '▏';
    }
    let period = app.anim_ms_frames(1100);
    if app.anim_frame() % period < period * 3 / 5 {
        '▏'
    } else {
        ' '
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TabPop {
    Nav,
    Inner,
}

pub fn active_tab_style(app: &App, pop: TabPop, base: Style) -> Style {
    let a = app.animations();
    if !(a.master && a.tabs) {
        return base;
    }
    let start = match pop {
        TabPop::Nav => app.fx.switch.map(|(f, _)| f),
        TabPop::Inner => app.fx.tabbar,
    };
    let Some(t) = fx_t(app, start, fx_window::SWITCH_MS) else {
        return base;
    };
    let glow = 1.0 - ease_out_cubic(t);
    let mut out = base;
    if let Some(bg) = base.bg {
        out = out.bg(lerp_color(bg, app.theme.color(R::Accent), glow * 0.8));
    }
    out
}

/// Must run after `seal_popup_background` so cells have concrete backgrounds to blend from.
pub fn popup_fade_overlay(frame: &mut Frame, app: &App, area: Rect) {
    let a = app.animations();
    if !(a.master && a.popup_fade) {
        return;
    }
    let Some(t) = fx_t(app, app.fx.popup, fx_window::POPUP_MS) else {
        return;
    };
    let alpha = ease_out_cubic(t);
    let from = crate::ui::popup_bg(app);
    let buf = frame.buffer_mut();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                let fg = lerp_color(from, cell.fg, alpha);
                let bg = lerp_color(from, cell.bg, alpha);
                cell.set_fg(fg).set_bg(bg);
            }
        }
    }
}

pub fn activity_dots(app: &App) -> Option<&'static str> {
    let a = app.animations();
    if !(a.master && a.activity) {
        return None;
    }
    let step = (app.anim_frame() / app.anim_ms_frames(350).max(1)) % 4;
    const DOTS: [&str; 4] = ["   ", ".  ", ".. ", "..."];
    Some(DOTS[step as usize])
}

pub fn download_spinner(app: &App) -> Option<&'static str> {
    let a = app.animations();
    if !(a.master && a.activity) {
        return None;
    }
    let syms = if app.retro_mode() {
        throbber_widgets_tui::ASCII.symbols
    } else {
        throbber_widgets_tui::BRAILLE_EIGHT.symbols
    };
    let i = (app.anim_frame() / 2) as usize % syms.len();
    Some(syms[i])
}

pub fn lyrics_current_style(app: &App, base: Style) -> Style {
    let a = app.animations();
    if !(a.master && a.lyrics) {
        return base;
    }
    let breathe = wave(app.anim_frame(), app.anim_ms_frames(2400)) * 0.35;
    let mut fg = lerp_color(
        app.theme.color(R::LyricsCurrent),
        app.theme.color(R::Accent),
        breathe,
    );
    if let Some(t) = fx_t(app, app.fx.lyric, fx_window::LYRIC_MS) {
        fg = lerp_color(app.theme.color(R::AccentAlt), fg, ease_out_cubic(t));
    }
    base.fg(fg)
}

pub fn lyrics_dim_style(app: &App, base: Style, distance: usize) -> Style {
    let a = app.animations();
    if !(a.master && a.lyrics) || distance <= 2 {
        return base;
    }
    let Color::Rgb(..) = app.theme.color(R::Background) else {
        return base;
    };
    let fade = ((distance as f64 - 2.0) * 0.14).min(0.55);
    base.fg(lerp_color(
        app.theme.color(R::LyricsDim),
        app.theme.color(R::Background),
        fade,
    ))
}

pub fn queue_marker(app: &App) -> Option<String> {
    let a = app.animations();
    if !(a.master && a.eq_bars) || app.playback.paused {
        return None;
    }
    let blocks = bar_blocks(app);
    let f = app.anim_frame();
    let mut s = String::with_capacity(8);
    for i in 0..2u64 {
        let t = wave(f + i * 5, 14 + i * 4) * 0.7 + wave(f * 2 + i * 3, 9) * 0.3;
        let idx = (t * (blocks.len() - 1) as f64).round() as usize;
        s.push(blocks[idx.min(blocks.len() - 1)]);
    }
    Some(s)
}

const ABOUT_SPARKLE_GLYPHS: [char; 6] = ['✦', '✧', '·', '*', '✦', '·'];

/// Skips `keep_clear` because native graphics protocols leave the icon's text cells blank.
pub fn about_sparkles(frame: &mut Frame, app: &App, zone: Rect, keep_clear: Rect) {
    let a = app.animations();
    if !(a.master && a.about_fx) || zone.width < 10 || zone.height < 2 {
        return;
    }
    let f = app.anim_frame();
    let dim = app.theme.color(R::TextSubtle);
    let bright = app.theme.color(R::AccentAlt);
    let count = (u32::from(zone.width) / 4).clamp(6, 16);
    let buf = frame.buffer_mut();
    for i in 0..u64::from(count) {
        let x = zone.left() + (hash32(i * 3 + 1) % u32::from(zone.width)) as u16;
        let y = zone.top() + (hash32(i * 7 + 2) % u32::from(zone.height)) as u16;
        if keep_clear.contains(ratatui::layout::Position { x, y }) {
            continue;
        }
        let phase = u64::from(hash32(i * 11 + 3) % 60);
        let tw = wave(f + phase, app.anim_ms_frames(1600));
        if tw < 0.25 {
            continue;
        }
        if let Some(cell) = buf.cell_mut((x, y)) {
            if cell.symbol() != " " {
                continue;
            }
            let g = ABOUT_SPARKLE_GLYPHS[(hash32(i * 13) as usize) % ABOUT_SPARKLE_GLYPHS.len()];
            cell.set_char(g).set_fg(lerp_color(dim, bright, tw));
        }
    }
}

pub fn about_brand_line(app: &App, name: &str, version: &str) -> Option<Line<'static>> {
    let a = app.animations();
    if !(a.master && a.about_fx) {
        return None;
    }
    let f = app.anim_frame();
    let base = app.theme.color(R::TextPrimary);
    let bright = app.theme.color(R::TextSubtle);
    let bg = crate::ui::popup_bg(app);
    let span_len = name.chars().count() as f64 + 6.0;
    let head = (f as f64 / 3.0) % span_len;
    let mut b = RunBuilder::new(Vec::new());
    for (i, ch) in name.chars().enumerate() {
        let d = (i as f64 - head).abs();
        let glow = (1.0 - d / 3.0).clamp(0.0, 1.0);
        b.push(
            ch,
            Style::default()
                .fg(lerp_color(base, bright, glow))
                .bg(bg)
                .add_modifier(Modifier::BOLD),
        );
    }
    let mut spans = b.finish();
    spans.push(Span::styled(
        format!("  v{version}"),
        app.theme.style(R::TextMuted).bg(bg),
    ));
    Some(Line::from(spans))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{App, Msg};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn advance_frames(app: &mut App, frames: u64) {
        for _ in 0..frames {
            app.update(Msg::AnimTick);
        }
    }

    fn line_text(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<Vec<_>>()
            .join("")
    }

    fn line_cells(line: &Line<'_>) -> Vec<(char, Style)> {
        line.spans
            .iter()
            .flat_map(|span| {
                span.content
                    .chars()
                    .map(move |ch| (ch, line.style.patch(span.style)))
            })
            .collect()
    }

    fn previous_title_cells(
        app: &App,
        title: &str,
        artist: &str,
        liked: bool,
        width: u16,
    ) -> Vec<(char, Style)> {
        let a = app.animations();
        let f = app.anim_frame();
        let mut cells = Vec::new();
        if liked {
            let style = if a.heart {
                let t = wave(f, 28);
                Style::default()
                    .fg(lerp_color(
                        app.theme.color(R::Error),
                        app.theme.color(R::AccentAlt),
                        t,
                    ))
                    .add_modifier(Modifier::BOLD)
            } else {
                app.theme.style(R::TextPrimary).add_modifier(Modifier::BOLD)
            };
            cells.extend([('♥', style), (' ', style)]);
        }

        let body = format!("{title}{TITLE_SEPARATOR}{artist}");
        if !a.title {
            let style = app.theme.style(R::TextPrimary).add_modifier(Modifier::BOLD);
            cells.extend(body.chars().map(|ch| (ch, style)));
            return cells;
        }

        let used = if liked { 2 } else { 0 };
        let avail = usize::from(width).saturating_sub(used);
        let window = if UnicodeWidthStr::width(body.as_str()) > avail && avail > 4 {
            let loop_s = format!("{body}{TITLE_LOOP_GAP}");
            let period = UnicodeWidthStr::width(loop_s.as_str()).max(1);
            let start = (f / 4) as usize % period;
            col_window(&format!("{loop_s}{loop_s}"), start, avail)
        } else {
            body
        };
        let base = app.theme.color(R::TextPrimary);
        let bright = app.theme.color(R::Accent);
        let span_len = window.chars().count() as f64 + 8.0;
        let head = (f as f64 / 2.0) % span_len;
        let mut col = 0.0f64;
        for ch in window.chars() {
            let d = (col - head).abs();
            let glow = (1.0 - d / 3.0).clamp(0.0, 1.0);
            let style = Style::default()
                .fg(lerp_color(base, bright, glow))
                .add_modifier(Modifier::BOLD);
            cells.push((ch, style));
            col += UnicodeWidthChar::width(ch).unwrap_or(1) as f64;
        }
        cells
    }

    fn render_with(
        app: &App,
        width: u16,
        height: u16,
        draw: impl FnOnce(&mut Frame, &App, Rect),
    ) -> Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        let area = Rect::new(0, 0, width, height);
        terminal.draw(|f| draw(f, app, area)).unwrap();
        terminal.backend().buffer().clone()
    }

    #[test]
    fn title_line_matches_previous_cells_and_styles_across_frames() {
        let _guard = crate::i18n::lock_for_test();
        for (title_on, heart_on) in [(true, false), (true, true), (false, true)] {
            let mut app = App::new(100);
            app.config.animations.master = true;
            app.config.animations.title = title_on;
            app.config.animations.heart = heart_on;
            let mut advanced = 0;
            for target in [0u64, 1, 4, 17, 76, 240] {
                advance_frames(&mut app, target - advanced);
                advanced = target;
                for (title, artist) in [
                    ("A Very Long Animated Title", "Artist"),
                    ("긴 애니메이션 제목", "가수"),
                    ("Cafe\u{301} Mix", "DJ Wide 界"),
                    ("", ""),
                ] {
                    for liked in [false, true] {
                        for width in [3u16, 5, 14, 40, 100] {
                            let line = title_line(&app, title, artist, liked, width)
                                .expect("enabled title line");
                            assert_eq!(line.alignment, Some(Alignment::Center));
                            assert_eq!(
                                line_cells(&line),
                                previous_title_cells(&app, title, artist, liked, width),
                                "title={title:?} artist={artist:?} frame={} width={width} liked={liked} title_on={title_on} heart_on={heart_on}",
                                app.anim_frame()
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn one_shot_and_ui_helpers_produce_expected_output_when_armed() {
        let _guard = crate::i18n::lock_for_test();
        let mut app = App::new(100);
        app.config.animations.master = true;
        app.config.animations.track_intro = true;
        app.config.animations.toast = true;
        app.config.animations.selection = true;
        app.config.animations.stagger = true;
        app.config.animations.caret = true;
        app.config.animations.tabs = true;
        app.config.animations.activity = true;
        app.config.animations.lyrics = true;
        app.config.animations.about_fx = true;
        app.config.animations.eq_bars = true;
        app.fx.track_intro = Some(0);
        app.fx.toast = Some(0);
        app.fx.list = Some((0, Mode::Library));
        app.fx.switch = Some((0, Mode::Search));
        app.fx.tabbar = Some(0);
        app.fx.lyric = Some(0);
        app.status.text = "Saved track".to_owned();
        advance_frames(&mut app, 3);

        assert!(
            line_text(&title_intro_line(&app, "Title", "Artist", true, 40).unwrap()).contains('♥')
        );
        assert!(line_text(&status_toast_line(&app, 40).unwrap()).contains("Sav"));
        assert_eq!(activity_dots(&app).unwrap().len(), 3);
        assert!(download_spinner(&app).is_some_and(|s| !s.is_empty()));
        assert!(queue_marker(&app).is_some_and(|s| s.chars().count() == 2));
        assert!(line_text(&about_brand_line(&app, "yututui", "1.2.3").unwrap()).contains("1.2.3"));

        let base = Style::default()
            .fg(Color::Rgb(200, 200, 200))
            .bg(Color::Rgb(10, 10, 10));
        assert_ne!(selection_style(&app, base).bg, base.bg);
        assert_ne!(stagger_style(&app, Mode::Library, 0, base).fg, base.fg);
        assert_ne!(active_tab_style(&app, TabPop::Nav, base).bg, base.bg);
        assert_ne!(active_tab_style(&app, TabPop::Inner, base).bg, base.bg);
        assert_ne!(lyrics_current_style(&app, base).fg, base.fg);
        assert_eq!(lyrics_dim_style(&app, base, 1).fg, base.fg);
        let _ = lyrics_dim_style(&app, base, 8);
        assert_eq!(
            caret_span(&app, base, Color::Rgb(0, 0, 0)).content,
            "\u{2588}"
        );

        let period = app.anim_ms_frames(1100);
        let current = app.anim_frame();
        advance_frames(&mut app, period.saturating_sub(current));
        assert_eq!(caret_char(&app), '▏');
        let target = period + period * 4 / 5;
        let current = app.anim_frame();
        advance_frames(&mut app, target.saturating_sub(current));
        assert_eq!(caret_char(&app), ' ');
    }

    #[test]
    fn paint_overlays_and_canvas_modify_the_buffer_when_enabled() {
        let _guard = crate::i18n::lock_for_test();
        let mut app = App::new(100);
        app.config.animations.master = true;
        app.config.animations.seekbar = true;
        app.config.animations.seek_flash = true;
        app.config.animations.volume_flash = true;
        app.config.animations.like_burst = true;
        app.config.animations.popup_fade = true;
        app.config.animations.about_fx = true;
        app.config.animations.rain = true;
        app.config.animations.starfield = true;
        app.config.animations.visualizer = true;
        app.config.animations.donut = true;
        app.config.animations.bounce = true;
        app.fx.seek = Some(0);
        app.fx.volume = Some(0);
        app.fx.like = Some(0);
        app.fx.popup = Some(0);
        app.playback.volume = 60;
        advance_frames(&mut app, 5);

        let volume = render_with(&app, 12, 1, |f, app, area| {
            volume_flash_overlay(f, app, area);
        });
        let row = (0..volume.area.width)
            .map(|x| volume[(x, 0)].symbol())
            .collect::<Vec<_>>()
            .join("");
        assert!(
            row.contains('█') && row.contains('░'),
            "volume row: {row:?}"
        );

        let burst = render_with(&app, 40, 3, |f, app, area| {
            like_burst_overlay(f, app, area, 0);
        });
        assert!(
            (0..burst.area.height)
                .flat_map(|y| (0..burst.area.width).map(move |x| (x, y)))
                .any(|(x, y)| burst[(x, y)].symbol() != " "),
            "like burst should paint at least one spark"
        );

        let canvas = render_with(&app, 48, 16, |f, app, area| {
            render_canvas_composite(f, app, area, area, None, None, false);
        });
        assert!(
            (0..canvas.area.height)
                .flat_map(|y| (0..canvas.area.width).map(move |x| (x, y)))
                .any(|(x, y)| canvas[(x, y)].symbol() != " "),
            "enabled canvas effects should paint nonblank cells"
        );

        let sparkles = render_with(&app, 32, 6, |f, app, area| {
            about_sparkles(f, app, area, Rect::new(12, 2, 8, 2));
        });
        assert!(
            (0..sparkles.area.height)
                .flat_map(|y| (0..sparkles.area.width).map(move |x| (x, y)))
                .any(|(x, y)| sparkles[(x, y)].symbol() != " "),
            "about sparkles should paint around the keep-clear rect"
        );
    }

    #[test]
    fn render_title_line_stops_width_at_overflow_and_preserves_combining_marks() {
        let mut app = App::new(100);
        app.config.animations.master = true;
        app.config.animations.title = true;
        advance_frames(&mut app, 30);

        let combining = render_with(&app, 40, 1, |f, app, area| {
            assert!(render_title_line(
                f,
                app,
                area,
                "Cafe\u{301}",
                "Artist",
                false
            ));
        });
        let combining_row: String = (0..combining.area.width)
            .map(|x| combining[(x, 0)].symbol())
            .collect();
        assert!(
            combining_row.contains("Cafe\u{301}"),
            "combining mark must stay attached: {combining_row:?}"
        );

        let overflow_direct = render_with(&app, 4, 1, |f, app, area| {
            assert!(render_title_line(f, app, area, "abc界", "Artist", false));
        });
        let overflow_para = render_with(&app, 4, 1, |f, app, area| {
            let line = title_line(app, "abc界", "Artist", false, area.width).unwrap();
            f.render_widget(ratatui::widgets::Paragraph::new(line), area);
        });
        assert_eq!(overflow_direct, overflow_para);
    }
}
