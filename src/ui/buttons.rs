use ratatui::Frame;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Modifier, Style};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, Mode, MouseTarget, ScrollSurface};
use crate::t;
use crate::ui::text::{
    StackStr, paragraph_line_offset, paragraph_truncated_width, write_paragraph_text,
};

fn nav_label(mode: Mode, radio_mode: bool, local_mode: bool) -> &'static str {
    match mode {
        Mode::Player if radio_mode => t!("Radio ", "라 디 오", "ラ  ジ  オ"),
        Mode::Player => t!("Player", "플레이어", "プレイヤー"),
        // Pad to match "Search" display width so the nav strip does not shift.
        Mode::Search if local_mode => t!("Find  ", "찾기", "探す"),
        Mode::Search => t!("Search", "검색", "検索"),
        Mode::Library => t!("Library", "라이브러리", "ライブラリ"),
        Mode::Settings => t!("Settings", "설정", "設定"),
        Mode::Ai => t!("DJ Gem", "DJ Gem", "DJ Gem"),
        Mode::Artist => t!("Artist", "아티스트", "アーティスト"),
    }
}
use crate::keymap::Action;
use crate::theme::ThemeRole as R;

pub struct Seg<'a> {
    pub target: Option<MouseTarget>,
    pub text: &'a str,
    pub hit_pad: u16,
}

impl<'a> Seg<'a> {
    pub fn button(target: MouseTarget, text: &'a str) -> Self {
        Self {
            target: Some(target),
            text,
            hit_pad: 0,
        }
    }

    /// Caller must own the flanking air; later hit rects win overlaps in `mouse_region_at`.
    pub fn padded_button(target: MouseTarget, text: &'a str, pad: u16) -> Self {
        Self {
            target: Some(target),
            text,
            hit_pad: pad,
        }
    }

    pub fn label(text: &'a str) -> Self {
        Self {
            target: None,
            text,
            hit_pad: 0,
        }
    }
}

pub fn text_width(s: &str) -> u16 {
    UnicodeWidthStr::width(s) as u16
}

pub fn render_segments(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    segments: &[Seg<'_>],
    button_style: Style,
    label_style: Style,
    alignment: Alignment,
) {
    render_segments_inner(
        frame,
        app,
        area,
        segments,
        SegmentRenderOptions {
            button_style,
            label_style,
            alignment,
            hit_height: 1,
            center_vertically: false,
        },
    );
}

pub fn render_segments_with_hit_height(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    segments: &[Seg<'_>],
    styles: (Style, Style),
    alignment: Alignment,
    hit_height: u16,
) {
    let (button_style, label_style) = styles;
    render_segments_inner(
        frame,
        app,
        area,
        segments,
        SegmentRenderOptions {
            button_style,
            label_style,
            alignment,
            hit_height,
            center_vertically: true,
        },
    );
}

struct SegmentRenderOptions {
    button_style: Style,
    label_style: Style,
    alignment: Alignment,
    hit_height: u16,
    center_vertically: bool,
}

const INLINE_SEGMENT_WIDTHS: usize = 32;

enum SegmentWidths {
    Inline {
        values: [u16; INLINE_SEGMENT_WIDTHS],
        len: usize,
    },
    Heap(Box<[u16]>),
}

impl SegmentWidths {
    fn measure(segments: &[Seg<'_>]) -> (Self, u16) {
        let mut widths = if segments.len() <= INLINE_SEGMENT_WIDTHS {
            Self::Inline {
                values: [0; INLINE_SEGMENT_WIDTHS],
                len: segments.len(),
            }
        } else {
            Self::Heap(vec![0; segments.len()].into_boxed_slice())
        };
        let mut total = 0u16;
        for (slot, seg) in widths.as_mut_slice().iter_mut().zip(segments) {
            let width = text_width(seg.text);
            *slot = width;
            total = total.saturating_add(width);
        }
        (widths, total)
    }

    fn as_slice(&self) -> &[u16] {
        match self {
            Self::Inline { values, len } => &values[..*len],
            Self::Heap(values) => values,
        }
    }

    fn as_mut_slice(&mut self) -> &mut [u16] {
        match self {
            Self::Inline { values, len } => &mut values[..*len],
            Self::Heap(values) => values,
        }
    }

    #[cfg(test)]
    fn is_heap(&self) -> bool {
        matches!(self, Self::Heap(_))
    }
}

fn render_segments_inner(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    segments: &[Seg<'_>],
    opts: SegmentRenderOptions,
) {
    let (widths, total) = SegmentWidths::measure(segments);
    let mut x = match opts.alignment {
        Alignment::Center => area.x + area.width.saturating_sub(total) / 2,
        Alignment::Right => area.x + area.width.saturating_sub(total),
        Alignment::Left => area.x,
    };
    let text_y = if opts.center_vertically {
        area.y + area.height.saturating_sub(1) / 2
    } else {
        area.y
    };
    let can_draw = area.height > 0 && area.width > 0;
    let fitted = if total <= area.width {
        total
    } else if opts.alignment == Alignment::Left {
        area.width
    } else {
        paragraph_truncated_width(segments.iter().map(|s| s.text), area.width)
    };
    let mut draw_x = area.x + paragraph_line_offset(fitted, area.width, opts.alignment);
    let mut truncated = false;
    let buf = frame.buffer_mut();

    for (seg, width) in segments.iter().zip(widths.as_slice().iter().copied()) {
        let style = if let Some(target) = seg.target.clone() {
            let x0 = x.saturating_sub(seg.hit_pad).max(area.x);
            let end = x
                .saturating_add(width)
                .saturating_add(seg.hit_pad)
                .min(area.right());
            let hit_h = opts.hit_height.min(area.height);
            let hit_y = if opts.center_vertically {
                area.y + area.height.saturating_sub(hit_h) / 2
            } else {
                area.y
            };
            app.register_mouse_button(
                Rect {
                    x: x0,
                    y: hit_y,
                    width: end.saturating_sub(x0),
                    height: hit_h,
                },
                target,
            );
            opts.button_style
        } else {
            opts.label_style
        };
        if can_draw && !truncated {
            let (next_x, hit_end) =
                write_paragraph_text(buf, draw_x, text_y, area.right(), seg.text, style);
            draw_x = next_x;
            truncated = hit_end;
        }
        x = x.saturating_add(width);
    }
}

const NAV_ITEMS: [Mode; 5] = [
    Mode::Player,
    Mode::Search,
    Mode::Library,
    Mode::Settings,
    Mode::Ai,
];

/// Renders the top nav bar (paged when narrow) and returns used width in cells.
pub fn render_nav(frame: &mut Frame, app: &App, area: Rect) -> u16 {
    const GAP: &str = "  ";
    const BRAND: &str = "yututui";
    const SEP: &str = " │ ";
    const MARGIN: &str = "  ";
    const END_PAD: &str = " ";

    let brand = app.theme.style(R::TextPrimary).add_modifier(Modifier::BOLD);
    let sep = app.theme.style(R::BorderMuted);
    let active = Style::default()
        .fg(app.theme.color(R::SelectionFg))
        .bg(app.theme.color(R::SelectionBg))
        .add_modifier(Modifier::BOLD);
    let muted = app.theme.style(R::TextMuted);
    let items: &[Mode] = &NAV_ITEMS;

    let update_dot = if app
        .overlays
        .update_status
        .as_ref()
        .is_some_and(|s| s.available)
    {
        " ●"
    } else {
        ""
    };

    let full: u16 = [MARGIN, BRAND, update_dot, SEP, END_PAD]
        .iter()
        .map(|s| text_width(s))
        .sum::<u16>()
        + items
            .iter()
            .map(|m| {
                text_width(nav_label(
                    *m,
                    app.radio_dedicated_mode,
                    app.local_dedicated_mode,
                )) + 2
            })
            .sum::<u16>()
        + text_width(GAP) * (items.len() as u16 - 1);
    if full > area.width {
        return render_nav_paged(frame, app, area, items, active, muted);
    }

    let buf = frame.buffer_mut();
    let can_draw = area.height > 0 && area.width > 0;
    let mut x = area.x;
    let mut truncated = false;
    let mut draw = |buf: &mut ratatui::buffer::Buffer, x: &mut u16, text: &str, style: Style| {
        let w = text_width(text);
        if can_draw && !truncated {
            let (_, hit_end) = write_paragraph_text(buf, *x, area.y, area.right(), text, style);
            truncated = hit_end;
        }
        *x = x.saturating_add(w);
    };

    // Both states are 2 cells wide so the brand and tabs never shift.
    let spark = if app.animations().master {
        "✨"
    } else {
        MARGIN
    };
    app.register_mouse_button(
        Rect {
            x,
            y: area.y,
            width: text_width(MARGIN),
            height: area.height.min(1),
        },
        MouseTarget::Global(Action::ToggleAnimations),
    );
    draw(buf, &mut x, spark, brand);

    app.register_mouse_button(
        Rect {
            x,
            y: area.y,
            width: text_width(BRAND),
            height: area.height.min(1),
        },
        MouseTarget::AboutTitle,
    );
    draw(buf, &mut x, BRAND, brand);
    if !update_dot.is_empty() {
        draw(
            buf,
            &mut x,
            update_dot,
            app.theme.style(R::AccentAlt).add_modifier(Modifier::BOLD),
        );
    }
    draw(buf, &mut x, SEP, sep);

    for (i, mode) in items.iter().enumerate() {
        if i > 0 {
            draw(buf, &mut x, GAP, muted);
        }
        let label = nav_label(*mode, app.radio_dedicated_mode, app.local_dedicated_mode);
        let w = text_width(label).saturating_add(2);
        app.register_mouse_button(
            Rect {
                x,
                y: area.y,
                width: w,
                height: area.height.min(1),
            },
            MouseTarget::Nav(*mode),
        );
        let style = if app.mode == *mode {
            crate::ui::anim::active_tab_style(app, crate::ui::anim::TabPop::Nav, active)
        } else {
            muted
        };
        draw(buf, &mut x, " ", style);
        draw(buf, &mut x, label, style);
        draw(buf, &mut x, " ", style);
    }
    draw(buf, &mut x, END_PAD, Style::default());
    x.saturating_sub(area.x).min(area.width)
}

fn render_nav_paged(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    items: &[Mode],
    active: Style,
    muted: Style,
) -> u16 {
    const MARGIN: &str = " ";
    let arrow_on = app.theme.style(R::Accent).add_modifier(Modifier::BOLD);
    let active_idx = items.iter().position(|m| *m == app.mode).unwrap_or(0);

    let tab_w = |i: usize| {
        text_width(nav_label(
            items[i],
            app.radio_dedicated_mode,
            app.local_dedicated_mode,
        )) + 2
    };
    let chrome = text_width(MARGIN) * 2 + 2 + 2;
    let budget = area.width.saturating_sub(chrome);
    let (mut lo, mut hi) = (active_idx, active_idx);
    let mut used = tab_w(active_idx);
    loop {
        let right = (hi + 1 < items.len()).then(|| tab_w(hi + 1) + 1);
        let left = (lo > 0).then(|| tab_w(lo - 1) + 1);
        match (right, left) {
            (Some(r), _) if used + r <= budget => {
                hi += 1;
                used += r;
            }
            (_, Some(l)) if used + l <= budget => {
                lo -= 1;
                used += l;
            }
            _ => break,
        }
    }

    let buf = frame.buffer_mut();
    let can_draw = area.height > 0 && area.width > 0;
    let mut x = area.x;
    let mut truncated = false;
    let mut draw = |buf: &mut ratatui::buffer::Buffer, x: &mut u16, text: &str, style: Style| {
        let w = text_width(text);
        if can_draw && !truncated {
            let (_, hit_end) = write_paragraph_text(buf, *x, area.y, area.right(), text, style);
            truncated = hit_end;
        }
        *x = x.saturating_add(w);
    };

    draw(buf, &mut x, MARGIN, muted);
    if active_idx > 0 {
        app.register_mouse_button(
            Rect {
                x,
                y: area.y,
                width: 2,
                height: area.height.min(1),
            },
            MouseTarget::Nav(items[active_idx - 1]),
        );
        draw(buf, &mut x, "◀ ", arrow_on);
    } else {
        draw(buf, &mut x, "◁ ", muted);
    }

    for (i, mode) in items.iter().enumerate().take(hi + 1).skip(lo) {
        if i > lo {
            draw(buf, &mut x, " ", muted);
        }
        let label = nav_label(*mode, app.radio_dedicated_mode, app.local_dedicated_mode);
        let w = text_width(label).saturating_add(2);
        app.register_mouse_button(
            Rect {
                x,
                y: area.y,
                width: w,
                height: area.height.min(1),
            },
            MouseTarget::Nav(*mode),
        );
        let style = if app.mode == *mode {
            crate::ui::anim::active_tab_style(app, crate::ui::anim::TabPop::Nav, active)
        } else {
            muted
        };
        draw(buf, &mut x, " ", style);
        draw(buf, &mut x, label, style);
        draw(buf, &mut x, " ", style);
    }

    if active_idx + 1 < items.len() {
        app.register_mouse_button(
            Rect {
                x,
                y: area.y,
                width: 2,
                height: area.height.min(1),
            },
            MouseTarget::Nav(items[active_idx + 1]),
        );
        draw(buf, &mut x, " ▶", arrow_on);
    } else {
        draw(buf, &mut x, " ▷", muted);
    }

    x.saturating_sub(area.x).min(area.width)
}

/// Call after `render_stateful_widget` with the resulting scroll `offset`; `index_of` maps visible to logical index.
pub fn register_list_rows(
    app: &App,
    area: Rect,
    offset: usize,
    count: usize,
    index_of: impl Fn(usize) -> Option<usize>,
) {
    for vis in 0..area.height {
        let item = offset + vis as usize;
        if item >= count {
            break;
        }
        if let Some(logical) = index_of(item) {
            app.register_mouse_button(
                Rect {
                    x: area.x,
                    y: area.y + vis,
                    width: area.width,
                    height: 1,
                },
                MouseTarget::ListRow(logical),
            );
        }
    }
}

pub fn render_list_scrollbar(
    frame: &mut Frame,
    app: &App,
    track: Rect,
    surface: ScrollSurface,
    content_len: usize,
    position: usize,
    viewport: usize,
) {
    if track.width == 0 || track.height == 0 {
        return;
    }
    let Some(thumb) =
        crate::ui::scroll::scrollbar_thumb(content_len, viewport, track.height, position)
    else {
        return;
    };
    let bar = Rect {
        x: track.x,
        y: track.y,
        width: 1,
        height: track.height,
    };
    let target = if surface == ScrollSurface::LocalFind {
        MouseTarget::LocalFindScrollbar {
            stamp: app.local_find_pointer_stamp(),
        }
    } else {
        MouseTarget::Scrollbar(surface)
    };
    app.register_mouse_button(bar, target);

    let thumb_start = thumb.start;
    let thumb_end = thumb.start.saturating_add(thumb.len);
    let thumb_style = app.theme.style(R::Accent);
    let track_style = app.theme.style(R::BorderPrimary);
    let buf = frame.buffer_mut();
    for row in 0..bar.height {
        let is_thumb = row >= thumb_start && row < thumb_end;
        let (symbol, style) = if is_thumb {
            ("█", thumb_style)
        } else {
            ("│", track_style)
        };
        if let Some(cell) = buf.cell_mut((bar.x, bar.y + row)) {
            cell.set_symbol(symbol);
            cell.set_style(style);
        }
    }
}

pub fn render_help_button(frame: &mut Frame, app: &App, area: Rect) {
    let retro = app.retro_mode();
    let mut key_label = StackStr::<64>::new();
    app.keymap.write_label_for_display(
        crate::keymap::KeyContext::Global,
        Action::ToggleHelp,
        retro,
        &mut key_label,
    );
    key_label.push_str("  ");
    key_label.push_str(t!("keybindings", "단축키", "ショートカット"));

    // CP437 lacks a mouse glyph; omit the icon in retro mode.
    let mouse_label = if retro {
        t!("mouse", "마우스", "マウス")
    } else {
        t!("🖱 mouse", "🖱 마우스", "🖱 マウス")
    };

    let mut palette_label = StackStr::<64>::new();
    match app.keymap.chord(
        crate::keymap::KeyContext::Global,
        Action::OpenCommandPalette,
    ) {
        Some(chord) => crate::keymap::write_chord_for_display(chord, retro, &mut palette_label),
        None => palette_label.push_str("Ctrl+K"),
    }
    palette_label.push_str(" ");
    palette_label.push_str(t!("commands", "명령", "コマンド"));

    let mut segs = [
        Seg::button(MouseTarget::Global(Action::ToggleHelp), key_label.as_str()),
        Seg::label("   "),
        Seg::button(MouseTarget::MouseHelp, mouse_label),
        Seg::label(""),
        Seg::label(""),
        Seg::label(""),
        Seg::label(""),
        Seg::label(""),
        Seg::label(""),
    ];
    let mut len = 3usize;
    let mut used = text_width(key_label.as_str())
        .saturating_add(3)
        .saturating_add(text_width(mouse_label));

    if app.player_bar_position() == crate::config::PlayerBarPosition::Bottom
        && app.mode != Mode::Player
    {
        let glyph = match (app.config.control_box_collapsed(), retro) {
            (false, false) => "▼",
            (true, false) => "▲",
            (false, true) => "v",
            (true, true) => "^",
        };
        segs[len] = Seg::label("   ");
        segs[len + 1] = Seg::button(MouseTarget::Global(Action::ToggleControlBox), glyph);
        len += 2;
        used = used.saturating_add(3).saturating_add(text_width(glyph));
    }
    let records_label = t!("bookmarks", "북마크", "ブックマーク");
    let records_w = text_width(records_label);
    if used.saturating_add(records_w).saturating_add(3) <= area.width {
        segs[len] = Seg::label("   ");
        segs[len + 1] = Seg::button(MouseTarget::Global(Action::OpenBookmarks), records_label);
        len += 2;
        used = used.saturating_add(3).saturating_add(records_w);
    }
    let palette_w = text_width(palette_label.as_str());
    if used.saturating_add(palette_w).saturating_add(3) <= area.width {
        segs[len] = Seg::label("   ");
        segs[len + 1] = Seg::button(
            MouseTarget::Global(Action::OpenCommandPalette),
            palette_label.as_str(),
        );
        len += 2;
    }
    let hint = app.theme.style(R::TextMuted);
    render_segments(
        frame,
        app,
        area,
        &segs[..len],
        hint,
        hint,
        Alignment::Center,
    );
}

#[cfg(test)]
mod tests {

    use super::{INLINE_SEGMENT_WIDTHS, Seg, SegmentWidths};

    #[test]
    fn segment_width_scratch_uses_heap_only_beyond_inline_budget() {
        let inline = (0..INLINE_SEGMENT_WIDTHS)
            .map(|_| Seg::label("한"))
            .collect::<Vec<_>>();
        let (widths, total) = SegmentWidths::measure(&inline);
        assert!(!widths.is_heap());
        assert_eq!(widths.as_slice(), vec![2; INLINE_SEGMENT_WIDTHS]);
        assert_eq!(total, (INLINE_SEGMENT_WIDTHS as u16) * 2);

        let heap = (0..=INLINE_SEGMENT_WIDTHS)
            .map(|_| Seg::label("✨"))
            .collect::<Vec<_>>();
        let (widths, total) = SegmentWidths::measure(&heap);
        assert!(widths.is_heap());
        assert_eq!(widths.as_slice(), vec![2; INLINE_SEGMENT_WIDTHS + 1]);
        assert_eq!(total, ((INLINE_SEGMENT_WIDTHS + 1) as u16) * 2);
    }
}
