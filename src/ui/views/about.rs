use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::{Resize, StatefulImage};

use image::imageops::FilterType;
use unicode_width::UnicodeWidthStr;

use crate::app::{App, MouseTarget};
use crate::t;
use crate::theme::ThemeRole as R;
use crate::ui::buttons::{self, Seg};

pub const GITHUB_URL: &str = "https://github.com/Ochichan/Yututui";
const GITHUB_LABEL: &str = "github.com/Ochichan/Yututui";

const ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/yututui-about.png");

const ICON_ROWS: u16 = 12;
const NORMAL_TEXT_ROWS: u16 = 13;
const UPDATE_TEXT_ROWS: u16 = 17;
const CARD_WIDTH: u16 = 66;
const KEY_COL: usize = 9;
/// Foreground Kitty z-index (0); album art uses a negative z-index behind text.
const ABOUT_ICON_KITTY_Z_INDEX: i32 = 0;

pub fn render(frame: &mut Frame, app: &App, area: Rect) {
    let height = if update_available(app) { 31 } else { 27 };
    let popup = centered_fixed(area, CARD_WIDTH, height);
    crate::ui::render_modal_background(frame, app, popup);

    let block = Block::default()
        .title(t!(" About ", " 정보 ", " 情報 "))
        .borders(Borders::ALL)
        .border_style(crate::ui::popup_style(app, R::BorderFocused))
        .style(crate::ui::popup_style(app, R::TextPrimary));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let icon_rows = about_icon_rows(inner.height, update_available(app));
    let rows = Layout::vertical([Constraint::Length(icon_rows), Constraint::Min(0)]).split(inner);
    let icon = draw_icon(frame, app, rows[0]);
    crate::ui::anim::about_sparkles(frame, app, rows[0], icon);
    draw_text(frame, app, rows[1]);
    crate::ui::seal_popup_background(frame, app, popup);
    crate::ui::mark_art_rows_for_popup(frame, app, popup);
}

fn about_icon_rows(inner_height: u16, update_available: bool) -> u16 {
    let text_rows = if update_available {
        UPDATE_TEXT_ROWS
    } else {
        NORMAL_TEXT_ROWS
    };
    inner_height.saturating_sub(text_rows).clamp(1, ICON_ROWS)
}

fn draw_icon(frame: &mut Frame, app: &App, band: Rect) -> Rect {
    let h = band.height.clamp(1, ICON_ROWS);
    let w = (h * 2).min(band.width);
    let rect = Rect {
        x: band.x + band.width.saturating_sub(w) / 2,
        y: band.y + band.height.saturating_sub(h) / 2,
        width: w,
        height: h,
    };
    if app.retro_mode() {
        crate::ui::ascii_art::render_png(
            frame,
            crate::ui::ascii_art::Slot::AboutIcon,
            "about-icon",
            ICON_PNG,
            rect,
        );
        return rect;
    }
    ensure_icon(app);
    let mut guard = app.overlays.about_icon.borrow_mut();
    let Some((_, _, proto)) = guard.as_mut() else {
        return rect;
    };
    frame.render_stateful_widget(
        StatefulImage::new().resize(Resize::Fit(Some(FilterType::Lanczos3))),
        rect,
        proto,
    );
    rect
}

fn ensure_icon(app: &App) {
    let bg = crate::ui::popup_bg(app);
    let target_protocol = about_icon_protocol(app);
    let needs_build =
        app.overlays
            .about_icon
            .borrow()
            .as_ref()
            .is_none_or(|(cached_bg, cached_protocol, _)| {
                *cached_bg != bg || *cached_protocol != target_protocol
            });
    if needs_build && let Ok(img) = image::load_from_memory(ICON_PNG) {
        let proto = match target_protocol {
            Some(ProtocolType::Kitty) => {
                let mut picker = app
                    .art
                    .picker
                    .as_ref()
                    .cloned()
                    .unwrap_or_else(Picker::halfblocks);
                picker.set_background_color(Some(color_to_rgba(bg)));
                picker.new_resize_protocol_with_kitty_z_index(img, Some(ABOUT_ICON_KITTY_Z_INDEX))
            }
            Some(_) => {
                let mut picker = app
                    .art
                    .picker
                    .as_ref()
                    .cloned()
                    .unwrap_or_else(Picker::halfblocks);
                picker.set_background_color(Some(color_to_rgba(bg)));
                picker.new_resize_protocol(img)
            }
            _ => {
                let mut picker = Picker::halfblocks();
                picker.set_background_color(Some(color_to_rgba(bg)));
                picker.new_resize_protocol(img)
            }
        };
        *app.overlays.about_icon.borrow_mut() = Some((bg, target_protocol, proto));
    }
}

fn about_icon_protocol(app: &App) -> Option<ProtocolType> {
    // Force halfblock icon under text zoom because pixel-protocol placeholders stripe on scaled grids.
    if app.zoom.scale() > 1 {
        return None;
    }
    app.art
        .picker
        .as_ref()
        .map(|picker| picker.protocol_type())
        .filter(|protocol| *protocol != ProtocolType::Halfblocks)
}

fn color_to_rgba(color: Color) -> image::Rgba<u8> {
    let (r, g, b) = match color {
        Color::Reset => (255, 255, 255),
        Color::Black => (0, 0, 0),
        Color::Red => (205, 0, 0),
        Color::Green => (0, 205, 0),
        Color::Yellow => (205, 205, 0),
        Color::Blue => (0, 0, 238),
        Color::Magenta => (205, 0, 205),
        Color::Cyan => (0, 205, 205),
        Color::Gray => (229, 229, 229),
        Color::DarkGray => (127, 127, 127),
        Color::LightRed => (255, 0, 0),
        Color::LightGreen => (0, 255, 0),
        Color::LightYellow => (255, 255, 0),
        Color::LightBlue => (92, 92, 255),
        Color::LightMagenta => (255, 0, 255),
        Color::LightCyan => (0, 255, 255),
        Color::White => (255, 255, 255),
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Indexed(i) => indexed_to_rgb(i),
    };
    image::Rgba([r, g, b, 255])
}

fn indexed_to_rgb(i: u8) -> (u8, u8, u8) {
    match i {
        0 => (0, 0, 0),
        1 => (205, 0, 0),
        2 => (0, 205, 0),
        3 => (205, 205, 0),
        4 => (0, 0, 238),
        5 => (205, 0, 205),
        6 => (0, 205, 205),
        7 => (229, 229, 229),
        8 => (127, 127, 127),
        9 => (255, 0, 0),
        10 => (0, 255, 0),
        11 => (255, 255, 0),
        12 => (92, 92, 255),
        13 => (255, 0, 255),
        14 => (0, 255, 255),
        15 => (255, 255, 255),
        16..=231 => {
            let i = i - 16;
            let r = (i / 36) % 6;
            let g = (i / 6) % 6;
            let b = i % 6;
            let to_val = |c: u8| if c == 0 { 0 } else { 55 + c * 40 };
            (to_val(r), to_val(g), to_val(b))
        }
        232..=255 => {
            let gray = 8 + (i - 232) * 10;
            (gray, gray, gray)
        }
    }
}

fn update_available(app: &App) -> bool {
    app.overlays
        .update_status
        .as_ref()
        .is_some_and(|s| s.available)
}

fn push_row(constraints: &mut Vec<Constraint>, c: Constraint) -> usize {
    constraints.push(c);
    constraints.len() - 1
}

fn kv_left_pad(inner_w: u16) -> usize {
    let widest = [
        "ytt",
        "MIT · © 2026 Ochichan",
        "Ochichan",
        "Rust · ratatui",
        GITHUB_LABEL,
    ]
    .iter()
    .map(|v| UnicodeWidthStr::width(*v))
    .max()
    .unwrap_or(0);
    (inner_w as usize).saturating_sub(KEY_COL + widest) / 2
}

fn draw_text(frame: &mut Frame, app: &App, area: Rect) {
    let has_update = update_available(app);

    let mut constraints: Vec<Constraint> = Vec::new();
    let name_row = push_row(&mut constraints, Constraint::Length(1));
    push_row(&mut constraints, Constraint::Length(1));
    let desc_row = push_row(&mut constraints, Constraint::Length(2));
    push_row(&mut constraints, Constraint::Length(1));
    let info_row = push_row(&mut constraints, Constraint::Length(4));
    let section_row = push_row(&mut constraints, Constraint::Length(1));
    let update_rows = if has_update {
        let headline = push_row(&mut constraints, Constraint::Length(1));
        let body = push_row(&mut constraints, Constraint::Length(1));
        let link = push_row(&mut constraints, Constraint::Length(1));
        push_row(&mut constraints, Constraint::Length(1));
        Some((headline, body, link))
    } else {
        None
    };
    let github_row = push_row(&mut constraints, Constraint::Length(1));
    push_row(&mut constraints, Constraint::Length(1));
    let close_row = push_row(&mut constraints, Constraint::Min(1));
    let rows = Layout::vertical(constraints).split(area);

    let name = crate::ui::anim::about_brand_line(app, "YuTuTui!", env!("CARGO_PKG_VERSION"))
        .unwrap_or_else(|| {
            Line::from(vec![
                Span::styled(
                    "YuTuTui!",
                    crate::ui::popup_style(app, R::TextPrimary).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("  v{}", env!("CARGO_PKG_VERSION")),
                    crate::ui::popup_style(app, R::TextMuted),
                ),
            ])
        });
    frame.render_widget(
        Paragraph::new(name).alignment(Alignment::Center),
        rows[name_row],
    );

    let desc = vec![
        Line::from(t!(
            "A YouTube Music player that lives",
            "터미널에서 바로 실행되는",
            "ターミナルの中で動く"
        )),
        Line::from(t!(
            "inside your terminal.",
            "YouTube Music 플레이어.",
            "YouTube Musicプレイヤー。"
        )),
    ];
    frame.render_widget(
        Paragraph::new(desc)
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::TextMuted)),
        rows[desc_row],
    );

    let block_pad = " ".repeat(kv_left_pad(area.width));
    let info = [
        (t!("Command", "명령어", "コマンド"), "ytt"),
        (
            t!("License", "라이선스", "使用許諾"),
            "MIT · © 2026 Ochichan",
        ),
        (t!("Author", "제작자", "作者"), "Ochichan"),
        (t!("Built", "빌드", "ビルド"), "Rust · ratatui"),
    ];
    let key_style = crate::ui::popup_style(app, R::HelpKey);
    let val_style = crate::ui::popup_style(app, R::HelpAction);
    let lines: Vec<Line> = info
        .iter()
        .map(|(k, v)| {
            let pad = KEY_COL.saturating_sub(UnicodeWidthStr::width(*k));
            Line::from(vec![
                Span::styled(format!("{block_pad}{k}{}", " ".repeat(pad)), key_style),
                Span::styled((*v).to_owned(), val_style),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), rows[info_row]);

    if let Some((headline, body, link)) = update_rows {
        frame.render_widget(
            Paragraph::new(Line::from("─".repeat(28)))
                .alignment(Alignment::Center)
                .style(crate::ui::popup_style(app, R::TextSubtle)),
            rows[section_row],
        );
        draw_update_block(frame, app, rows[headline], rows[body], rows[link]);
    }

    let link_style = app
        .theme
        .style(R::TextPrimary)
        .bg(crate::ui::popup_bg(app))
        .add_modifier(Modifier::UNDERLINED);
    let github_label = format!("{block_pad}{:<width$}", "GitHub", width = KEY_COL);
    let segs = [
        Seg::label(&github_label),
        Seg::button(MouseTarget::AboutLink, GITHUB_LABEL),
    ];
    buttons::render_segments(
        frame,
        app,
        rows[github_row],
        &segs,
        link_style,
        key_style,
        Alignment::Left,
    );

    let hint = Line::from(vec![
        Span::styled("F1 / Esc", key_style),
        Span::styled(
            t!(
                " to close · click the link to open ↗",
                " 닫기 · 링크를 클릭해 열기 ↗",
                " で閉じる · リンクをクリックで開く ↗"
            ),
            crate::ui::popup_style(app, R::TextMuted),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(hint).alignment(Alignment::Center),
        rows[close_row],
    );
}

fn draw_update_block(frame: &mut Frame, app: &App, headline: Rect, body: Rect, link: Rect) {
    let Some(status) = app.overlays.update_status.as_ref() else {
        return;
    };
    let ins = crate::update::update_instructions(status.method);

    // Use text-presentation arrows (U+2191/U+2197); U+2B06 renders double-width and breaks centering.
    let head = match crate::i18n::current() {
        crate::i18n::Language::Korean => {
            format!("↑ 새 버전 v{} 사용 가능", status.latest_display())
        }
        crate::i18n::Language::Japanese => {
            format!("↑ 新バージョン v{} が利用可能", status.latest_display())
        }
        _ => format!("↑ New version v{} available", status.latest_display()),
    };
    frame.render_widget(
        Paragraph::new(Line::from(head))
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::Accent).add_modifier(Modifier::BOLD)),
        headline,
    );

    let body_text = match ins.command {
        Some(cmd) => format!("$ {cmd}"),
        None => ins.note.to_owned(),
    };
    frame.render_widget(
        Paragraph::new(Line::from(body_text))
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::HelpAction)),
        body,
    );

    let link_style = app
        .theme
        .style(R::TextPrimary)
        .bg(crate::ui::popup_bg(app))
        .add_modifier(Modifier::UNDERLINED);
    let segs = [Seg::button(
        MouseTarget::AboutUpdateLink,
        t!("Releases ↗", "릴리스 ↗", "リリース ↗"),
    )];
    buttons::render_segments(
        frame,
        app,
        link,
        &segs,
        link_style,
        link_style,
        Alignment::Center,
    );
}

fn centered_fixed(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect {
        x: area.x + area.width.saturating_sub(w) / 2,
        y: area.y + area.height.saturating_sub(h) / 2,
        width: w,
        height: h,
    }
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::update::{InstallMethod, UpdateStatus};

    fn buffer_text(terminal: &Terminal<TestBackend>) -> String {
        terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    fn draw(app: &App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|frame| render(frame, app, frame.area()))
            .unwrap();
        buffer_text(&terminal)
    }

    #[test]
    fn update_card_marks_the_upgrade_with_the_up_arrow() {
        let mut app = App::new(100);
        app.overlays.update_status = Some(UpdateStatus {
            current: "0.1.0".into(),
            latest: "v9.9.9".into(),
            available: true,
            first_seen: false,
            method: InstallMethod::Homebrew,
        });
        let text = draw(&app, 90, 40);
        assert!(text.contains("↑"));
        assert!(text.contains("9.9.9"));
        assert!(text.contains("Releases"));
        assert!(text.contains("↗"));
        assert!(!text.contains("⬆"));
    }
}
