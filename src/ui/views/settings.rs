mod dialogs;
mod footer;
mod keys;
mod music_server;
mod recording;
mod spotify;
mod sync;
mod sync_wizard;
mod tabs;

pub use dialogs::{render_confirm, render_conflict};
pub(crate) use music_server::render_music_server_wizard;
pub use recording::{render_recording_settings, render_recordings_browser};
pub(super) use spotify::render_spotify_import_mode_dropdown_popup;
pub use spotify::render_spotify_picker;
pub(crate) use sync::render_sync;
pub(crate) use sync_wizard::render_sync_wizard;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, HighlightSpacing, List, ListItem, ListState, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, MouseTarget, ScrollSurface};
use crate::config::{
    FPS_DEFAULT, FPS_MAX, FPS_MIN, SEEK_SECONDS_MAX, SEEK_SECONDS_MIN, SPEED_MAX, SPEED_MIN,
};
use crate::keymap::Action;
use crate::settings::{BAND_GAIN_MAX, BAND_GAIN_MIN};
use crate::settings::{Field, FieldKind, SettingsState, SettingsTab};
use crate::t;
use crate::theme::ThemeRole as R;
use crate::ui::buttons;
use crate::ui::text::pad_to_width;

use footer::{FOOTER_MAX_ROWS, fit_footer, footer_hints, footer_width, help_hint};
use keys::render_keys;

pub fn render(frame: &mut Frame, app: &App, area: Rect) {
    let Some(st) = app.settings.as_deref() else {
        return;
    };
    let theme = &st.draft.theme;
    let mut block = Block::default()
        .borders(Borders::ALL)
        .border_style(theme.style(R::BorderPrimary));
    if theme.style(R::TextPrimary) != app.theme.style(R::TextPrimary) {
        block = block.style(theme.style(R::TextPrimary));
    }
    let inner = block.inner(area);
    frame.render_widget(block, area);

    buttons::render_nav(
        frame,
        app,
        Rect {
            x: inner.x,
            y: area.y,
            width: inner.width,
            height: 1,
        },
    );

    let text_width = footer_width(app, inner.width);
    let status_active = crate::ui::status_band_active(app);
    let help = if status_active {
        String::new()
    } else {
        help_hint(app)
    };
    let overflow_footer = if status_active {
        None
    } else {
        Some(fit_footer(&footer_hints(app, st, true), &help, text_width))
    };
    let footer_rows = overflow_footer
        .as_ref()
        .map_or(1, |lines| lines.len().clamp(1, FOOTER_MAX_ROWS) as u16);
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(crate::ui::control_box::docked_rows(app)),
        Constraint::Length(footer_rows),
    ])
    .split(inner);

    // Reset per-frame list bridges; Keys tab leaves both None.
    app.bridges.settings_list_len.set(None);
    app.bridges.settings_focus.set(None);
    render_tabs(frame, app, st, rows[0]);
    if st.tab == SettingsTab::Sync {
        music_server::render_sync_area_selector(frame, app, st, rows[1]);
    }
    if st.tab == SettingsTab::Keys {
        render_keys(frame, app, st, rows[2]);
    } else if st.tab == SettingsTab::Sync {
        let pane = Rect {
            y: rows[2].y.saturating_add(1),
            height: rows[2].height.saturating_sub(1),
            ..rows[2]
        };
        match app.server.settings.area {
            crate::app::SyncArea::Status => {
                music_server::render_status(frame, app, st, pane);
            }
            crate::app::SyncArea::PersonalState | crate::app::SyncArea::DevicesRecovery => {
                let model = app.sync_settings_model();
                render_sync(frame, app, st, &model, pane);
            }
            crate::app::SyncArea::MusicServer => {
                music_server::render_music_server(frame, app, st, pane);
            }
        }
    } else {
        render_fields(frame, app, st, rows[2]);
    }
    crate::ui::control_box::render_docked(frame, app, rows[3]);

    // Footer shows app.status when no docked control box is visible so Settings actions stay observable.
    if status_active {
        crate::ui::render_status_band(frame, app, rows[4]);
    } else {
        let overflowing = app
            .bridges
            .settings_list_len
            .get()
            .is_some_and(|len| len > app.bridges.settings_scroll.viewport());
        let footer_lines = if overflowing {
            overflow_footer.unwrap_or_default()
        } else {
            fit_footer(&footer_hints(app, st, false), &help, text_width)
        };
        let footer: Vec<Line> = footer_lines.into_iter().map(Line::from).collect();
        frame.render_widget(
            Paragraph::new(footer).style(theme.style(R::TextMuted)),
            rows[4],
        );
    }
    if app.player_bar_position() == crate::config::PlayerBarPosition::Bottom && rows[4].width >= 2 {
        let glyph = match (app.config.control_box_collapsed(), app.retro_mode()) {
            (false, false) => "▼",
            (true, false) => "▲",
            (false, true) => "v",
            (true, true) => "^",
        };
        let rect = Rect {
            x: rows[4].right().saturating_sub(2),
            y: rows[4].y,
            width: 2,
            height: 1,
        };
        crate::ui::text::write_paragraph_text(
            frame.buffer_mut(),
            rect.x,
            rect.y,
            rect.right(),
            glyph,
            theme.style(R::TextMuted),
        );
        app.register_mouse_button(rect, MouseTarget::Global(Action::ToggleControlBox));
    }
}

fn render_tabs(frame: &mut Frame, app: &App, st: &SettingsState, area: Rect) {
    tabs::render(frame, app, st, area);
}

/// `HighlightSpacing::Always` reserves this width on every row so control hit rects stay at a fixed x.
const HL_SYMBOL: &str = "▶ ";

fn other_label_width(tab: SettingsTab) -> usize {
    tab.fields()
        .iter()
        .filter(|f| !matches!(f, Field::ThemeColor(_)))
        .map(|f| UnicodeWidthStr::width(f.label_cow().as_ref()))
        .max()
        .unwrap_or(20)
        .max(20)
        + 2
}

fn color_label_width() -> usize {
    R::ALL
        .iter()
        .map(|r| UnicodeWidthStr::width(r.label()))
        .max()
        .unwrap_or(22)
}

fn slider_str(bar: &str, num: &str) -> String {
    format!("‹ {bar}  {num} ›")
}

fn toggle_on(st: &SettingsState, field: Field) -> bool {
    st.draft.toggle_value(field).unwrap_or(false)
}

/// Shape carries toggle state because focused rows repaint all spans in one color; retro keeps `[x]`.
fn switch_str(on: bool, retro: bool) -> &'static str {
    match (on, retro) {
        (true, false) => "━━●",
        (false, false) => "○──",
        (true, true) => "[x]",
        (false, true) => "[ ]",
    }
}

fn field_value_text(
    app: &App,
    st: &SettingsState,
    field: Field,
    focused: bool,
    width: usize,
) -> String {
    let retro = app.retro_mode();
    let bar = |value: f64, min: f64, max: f64| bar(value, min, max, retro);
    match (field, field.kind()) {
        (Field::ExportPersonalData, _) => st.personal_data_export.value_display(),
        (Field::AudioOutput, _) => app.audio_output_display_label(&st.draft.audio_mpv_device),
        (_, FieldKind::Toggle) => switch_str(toggle_on(st, field), retro).to_owned(),
        (f, FieldKind::Text) if focused && st.editing_text => {
            let value = st.draft.text_value(field).unwrap_or_default();
            let cursor = st.text_cursor.byte_index(value);
            crate::ui::text::editable_value(
                value,
                cursor,
                width,
                crate::ui::anim::caret_char(app),
                f.is_secret(),
            )
        }
        (Field::Speed, _) => slider_str(
            &bar(st.draft.speed, SPEED_MIN, SPEED_MAX),
            &format!("{:.1}x", st.draft.speed),
        ),
        (Field::SeekInterval, _) => slider_str(
            &bar(st.draft.seek_seconds, SEEK_SECONDS_MIN, SEEK_SECONDS_MAX),
            &format!("{:.0}s", st.draft.seek_seconds),
        ),
        (Field::LocalCrossfade, _) => slider_str(
            &bar(
                f64::from(st.draft.local_crossfade.tenths()),
                0.0,
                f64::from(crate::crossfade::CrossfadeSecs::MAX.tenths()),
            ),
            &st.draft.local_crossfade.label(),
        ),
        (Field::Band(i), _) => slider_str(
            &centered_bar(st.draft.eq_bands[i], BAND_GAIN_MIN, BAND_GAIN_MAX, retro),
            &format!("{:+.0} dB", st.draft.eq_bands[i]),
        ),
        (Field::AnimFps, _) => {
            let fps = st.draft.animations.effective_fps();
            slider_str(
                &bar(f64::from(fps), f64::from(FPS_MIN), f64::from(FPS_MAX)),
                &format!("{fps} fps"),
            )
        }
        (_, FieldKind::Select) => format!("< {} >", st.draft.value_display(field)),
        _ => st.draft.value_display(field),
    }
}

fn render_fields(frame: &mut Frame, app: &App, st: &SettingsState, area: Rect) {
    enum DisplayRow {
        Spacer,
        Header {
            title: &'static str,
            stagger_row: usize,
        },
        Field {
            index: usize,
            stagger_row: usize,
        },
        Detail(usize),
    }

    let theme = &st.draft.theme;
    let fields = st.fields();
    // Use `st.sections()` (not `st.tab.sections()`) so counts match `st.fields()` visibility filtering.
    let sections = st.sections();
    let focused_field = st.row.min(fields.len().saturating_sub(1));
    let other_lw = other_label_width(st.tab);
    let color_lw = if fields.iter().any(|f| matches!(f, Field::ThemeColor(_))) {
        color_label_width()
    } else {
        0
    };
    let hl_w = UnicodeWidthStr::width(HL_SYMBOL);
    let value_width = (area.width as usize).saturating_sub(hl_w + other_lw);

    let mut detail = fields
        .get(focused_field)
        .map(|&field| detail_rows(app, st, field, area.width, value_width))
        .unwrap_or_default();
    let detail_len = detail.len();

    let est_rows = fields.len() + sections.len() * 2 + detail_len;
    let mut rows: Vec<DisplayRow> = Vec::with_capacity(est_rows);
    let mut display_to_field: Vec<Option<usize>> = Vec::with_capacity(est_rows);
    let mut selected = 0usize;
    let mut stagger_row = 0usize;

    let push_field = |i: usize,
                      rows: &mut Vec<DisplayRow>,
                      display_to_field: &mut Vec<Option<usize>>,
                      selected: &mut usize,
                      stagger_row: &mut usize| {
        if i == focused_field {
            *selected = rows.len();
        }
        rows.push(DisplayRow::Field {
            index: i,
            stagger_row: *stagger_row,
        });
        display_to_field.push(Some(i));
        *stagger_row += 1;
        if i == focused_field {
            for di in 0..detail_len {
                rows.push(DisplayRow::Detail(di));
                display_to_field.push(None);
            }
        }
    };

    if sections.is_empty() {
        for i in 0..fields.len() {
            push_field(
                i,
                &mut rows,
                &mut display_to_field,
                &mut selected,
                &mut stagger_row,
            );
        }
    } else {
        let mut i = 0usize;
        for (si, (title, count)) in sections.iter().enumerate() {
            if si > 0 {
                rows.push(DisplayRow::Spacer);
                display_to_field.push(None);
                stagger_row += 1;
            }
            rows.push(DisplayRow::Header { title, stagger_row });
            display_to_field.push(None);
            stagger_row += 1;
            for _ in 0..*count {
                push_field(
                    i,
                    &mut rows,
                    &mut display_to_field,
                    &mut selected,
                    &mut stagger_row,
                );
                i += 1;
            }
        }
    }

    let len = rows.len();
    app.bridges.settings_list_len.set(Some(len));
    let first = display_to_field
        .iter()
        .position(Option::is_some)
        .unwrap_or(0);
    app.bridges
        .settings_focus
        .set(Some((first, selected, selected + detail_len)));

    let offset = resolve_keeping_cursor_on_resize(
        &app.bridges.settings_scroll,
        selected,
        area.height,
        len,
        detail_len,
    );
    let visible_end = (offset + usize::from(area.height)).min(len);
    let mut visible_items: Vec<ListItem> = Vec::with_capacity(visible_end.saturating_sub(offset));
    for row in &rows[offset..visible_end] {
        match *row {
            DisplayRow::Spacer => visible_items.push(ListItem::new(Line::from(""))),
            DisplayRow::Header { title, stagger_row } => {
                let fade = |s: Style| {
                    crate::ui::anim::stagger_style(app, crate::app::Mode::Settings, stagger_row, s)
                };
                let rule_width = (area.width as usize)
                    .saturating_sub(hl_w)
                    .saturating_sub(UnicodeWidthStr::width(title) + 1);
                visible_items.push(ListItem::new(Line::from(vec![
                    Span::styled(
                        title,
                        fade(theme.style(R::SettingsGroup).add_modifier(Modifier::BOLD)),
                    ),
                    Span::styled(
                        format!(" {}", "─".repeat(rule_width)),
                        fade(theme.style(R::BorderMuted)),
                    ),
                ])));
            }
            DisplayRow::Field { index, stagger_row } => {
                visible_items.push(field_row(
                    app,
                    st,
                    fields[index],
                    index == focused_field,
                    stagger_row,
                    value_width,
                    other_lw,
                    color_lw,
                ));
            }
            DisplayRow::Detail(di) => {
                visible_items.push(ListItem::new(std::mem::take(&mut detail[di])));
            }
        }
    }

    let list = List::new(visible_items)
        .style(theme.style(R::TextPrimary))
        .highlight_style(
            theme
                .style(R::SettingsValueFocused)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol(HL_SYMBOL)
        .highlight_spacing(HighlightSpacing::Always);

    let mut state = ListState::default();
    if (offset..visible_end).contains(&selected) {
        state.select(Some(selected - offset));
    }
    frame.render_stateful_widget(list, area, &mut state);

    buttons::register_list_rows(app, area, offset, display_to_field.len(), |d| {
        display_to_field.get(d).copied().flatten()
    });
    // Register per-control targets after row rects so controls win overlap.
    register_field_controls(
        app,
        st,
        area,
        offset,
        &display_to_field,
        other_lw as u16,
        color_lw as u16,
    );
    spotify::render_spotify_import_mode_dropdown(frame, app, st, area, offset, &display_to_field);
    buttons::render_list_scrollbar(
        frame,
        app,
        Rect {
            x: area.right(),
            y: area.y,
            width: 1,
            height: area.height,
        },
        ScrollSurface::Settings,
        len,
        offset,
        area.height as usize,
    );
}

/// Extends `ScrollState::resolve` to pull an off-screen cursor back in when viewport height changes.
pub(super) fn resolve_keeping_cursor_on_resize(
    scroll: &crate::ui::scroll::ScrollState,
    selected: usize,
    height: u16,
    len: usize,
    scrolloff: usize,
) -> usize {
    let resized = scroll.viewport() != usize::from(height);
    let offset = scroll.resolve(selected, height, len, scrolloff);
    let height = usize::from(height);
    if !resized || height == 0 || (offset..offset + height).contains(&selected) {
        return offset;
    }
    let offset = if selected < offset {
        selected
    } else {
        selected + 1 - height
    };
    scroll.set_offset(offset, len);
    scroll.offset()
}

fn register_field_controls(
    app: &App,
    st: &SettingsState,
    area: Rect,
    offset: usize,
    display_to_field: &[Option<usize>],
    other_lw: u16,
    color_lw: u16,
) {
    let fields = st.fields();
    let focused_field = st.row.min(fields.len().saturating_sub(1));
    let gutter = buttons::text_width(HL_SYMBOL);
    let right = area.right();

    let put = |x: u16, w: u16, y: u16, target: MouseTarget| {
        if w == 0 || x >= right {
            return;
        }
        app.register_mouse_button(
            Rect {
                x,
                y,
                width: w.min(right - x),
                height: 1,
            },
            target,
        );
    };

    for vis in 0..area.height {
        let display = offset + vis as usize;
        if display >= display_to_field.len() {
            break;
        }
        let Some(i) = display_to_field[display] else {
            continue;
        };
        let field = fields[i];
        let y = area.y + vis;
        let focused = i == focused_field;

        if let Field::ThemeColor(_) = field {
            let vx = area.x + gutter + color_lw + 1;
            put(vx, 2, y, MouseTarget::SettingsColorSwatch(i));
            put(vx + 4, 9, y, MouseTarget::SettingsActivate(i));
            continue;
        }

        let vx = area.x + gutter + other_lw;
        match field.kind() {
            FieldKind::Toggle => {
                put(vx, 3, y, MouseTarget::SettingsChange { row: i, delta: 1 });
            }
            FieldKind::Button
                if field == Field::ExportPersonalData && st.personal_data_export.is_busy() =>
            {
                // Keep row focusable while running, but omit action target to block duplicate clicks.
            }
            FieldKind::Select | FieldKind::Slider => {
                let value =
                    field_value_text(app, st, field, focused, right.saturating_sub(vx) as usize);
                let w = buttons::text_width(&value);
                if field == Field::SpotifyImportMode {
                    put(vx, w, y, MouseTarget::SettingsSpotifyImportModeMenu);
                }
                put(vx, 1, y, MouseTarget::SettingsChange { row: i, delta: -1 });
                let last = vx.saturating_add(w.saturating_sub(1));
                put(last, 1, y, MouseTarget::SettingsChange { row: i, delta: 1 });
            }
            FieldKind::Button | FieldKind::Text => {
                let value =
                    field_value_text(app, st, field, focused, right.saturating_sub(vx) as usize);
                let w = buttons::text_width(&value);
                put(vx, w, y, MouseTarget::SettingsActivate(i));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn field_row<'a>(
    app: &App,
    st: &SettingsState,
    field: Field,
    focused: bool,
    display_row: usize,
    value_width: usize,
    other_lw: usize,
    color_lw: usize,
) -> ListItem<'a> {
    let theme = &st.draft.theme;
    let fade =
        |s: Style| crate::ui::anim::stagger_style(app, crate::app::Mode::Settings, display_row, s);
    if let Field::ThemeColor(role) = field {
        let label = pad_to_width(role.label(), color_lw);
        let value = if focused && st.editing_text {
            let raw = st.draft.text_value(field).unwrap_or_default();
            let cursor = st.text_cursor.byte_index(raw);
            crate::ui::text::editable_value(raw, cursor, 9, crate::ui::anim::caret_char(app), false)
        } else {
            st.draft.value_display(field)
        };
        let value_role = if focused {
            R::SettingsValueFocused
        } else {
            R::SettingsValue
        };
        let swatch = if theme.is_role_transparent(role) {
            Span::styled("▒▒", fade(theme.style(R::TextMuted)))
        } else {
            Span::styled("  ", fade(Style::default().bg(theme.color(role))))
        };
        return ListItem::new(Line::from(vec![
            Span::styled(label, fade(theme.style(R::SettingsLabel))),
            Span::raw(" "),
            swatch,
            Span::raw("  "),
            Span::styled(pad_to_width(&value, 9), fade(theme.style(value_role))),
            Span::styled(role.description(), fade(theme.style(R::TextMuted))),
        ]));
    }
    let label = pad_to_width(field.label_cow().as_ref(), other_lw);
    let kind = field.kind();
    let toggle_state = (kind == FieldKind::Toggle).then(|| toggle_on(st, field));
    let placeholder = kind == FieldKind::Text
        && !(focused && st.editing_text)
        && st
            .draft
            .text_value(field)
            .is_none_or(|value| value.trim().is_empty());
    let value_role = if field == Field::ExportPersonalData && st.personal_data_export.is_busy() {
        R::TextMuted
    } else if focused {
        R::SettingsValueFocused
    } else if placeholder {
        R::TextMuted
    } else if matches!(field, Field::ResetAll | Field::ResetKeybindings) {
        R::Error
    } else if kind == FieldKind::Button || toggle_state == Some(true) {
        R::Accent
    } else if kind == FieldKind::Toggle {
        R::TextMuted
    } else {
        R::SettingsValue
    };
    if let Some(on) = toggle_state {
        return ListItem::new(Line::from(vec![
            Span::styled(label, fade(theme.style(R::SettingsLabel))),
            Span::styled(
                switch_str(on, app.retro_mode()),
                fade(theme.style(value_role)),
            ),
        ]));
    }
    // Keep glyphs identical to `field_value_text` so arrow hit rects stay aligned.
    if field == Field::AnimFps {
        let fps = st.draft.animations.effective_fps();
        let track = bar(
            f64::from(fps),
            f64::from(FPS_MIN),
            f64::from(FPS_MAX),
            app.retro_mode(),
        );
        let width = track.chars().count().max(1);
        let mark = ((f64::from(FPS_DEFAULT - FPS_MIN) / f64::from(FPS_MAX - FPS_MIN))
            * (width - 1) as f64)
            .round() as usize;
        let normal: String = track.chars().take(mark + 1).collect();
        let hot: String = track.chars().skip(mark + 1).collect();
        let val_style = fade(theme.style(value_role));
        let hot_style = fade(theme.style(value_role).fg(Color::Red));
        let num = format!("{fps} fps");
        let num_style = if fps > FPS_DEFAULT {
            hot_style
        } else {
            val_style
        };
        return ListItem::new(Line::from(vec![
            Span::styled(label, fade(theme.style(R::SettingsLabel))),
            Span::styled("\u{2039} ", val_style),
            Span::styled(normal, val_style),
            Span::styled(hot, hot_style),
            Span::styled("  ", val_style),
            Span::styled(num, num_style),
            Span::styled(" \u{203a}", val_style),
        ]));
    }
    let value = field_value_text(app, st, field, focused, value_width);
    ListItem::new(Line::from(vec![
        Span::styled(label, fade(theme.style(R::SettingsLabel))),
        Span::styled(value, fade(theme.style(value_role))),
    ]))
}

fn detail_rows(
    app: &App,
    st: &SettingsState,
    field: Field,
    width: u16,
    value_width: usize,
) -> Vec<Line<'static>> {
    const INDENT: &str = "  ";
    let theme = &st.draft.theme;
    let retro = app.retro_mode();
    let inner = usize::from(width)
        .saturating_sub(UnicodeWidthStr::width(HL_SYMBOL) + INDENT.len())
        .max(1);
    let mut lines = Vec::new();
    if !matches!(field, Field::ThemeColor(_)) {
        let value = field_value_text(app, st, field, true, usize::MAX);
        if UnicodeWidthStr::width(value.as_str()) > value_width {
            let marker = if retro { "> " } else { "› " };
            for (i, part) in crate::ui::text::wrap_to_width(&value, inner.saturating_sub(2))
                .into_iter()
                .enumerate()
            {
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{INDENT}{}", if i == 0 { marker } else { "  " }),
                        theme.style(R::TextMuted),
                    ),
                    Span::styled(part, theme.style(R::SettingsValue)),
                ]));
            }
        }
    }
    if let Some(cost) = crate::settings::anim_cost(field) {
        let (full, empty) = if retro { ('#', '.') } else { ('■', '□') };
        let meter: String = (1..=5)
            .map(|i| if i <= cost { full } else { empty })
            .collect();
        lines.push(Line::from(vec![
            Span::styled(
                format!("{INDENT}{} ", t!("cost", "부하", "負荷")),
                theme.style(R::TextMuted),
            ),
            Span::styled(meter, theme.style(R::Warning)),
        ]));
    }
    for part in crate::ui::text::wrap_to_width(field.description(), inner) {
        lines.push(Line::from(Span::styled(
            format!("{INDENT}{part}"),
            theme.style(R::TextMuted),
        )));
    }
    lines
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

const BAR_WIDTH: usize = 11;

fn bar_pos(value: f64, min: f64, max: f64) -> usize {
    let frac = if max > min {
        ((value - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (frac * (BAR_WIDTH - 1) as f64).round() as usize
}

/// Retro uses `=`/`-` because the retro scrubber folds both heavy and light box lines into `-`.
fn track(pos: usize, filled: std::ops::RangeInclusive<usize>, retro: bool) -> String {
    let (heavy, light) = if retro { ('=', '-') } else { ('━', '─') };
    (0..BAR_WIDTH)
        .map(|i| {
            if i == pos {
                '●'
            } else if filled.contains(&i) {
                heavy
            } else {
                light
            }
        })
        .collect()
}

fn bar(value: f64, min: f64, max: f64, retro: bool) -> String {
    let pos = bar_pos(value, min, max);
    track(pos, 0..=pos, retro)
}

fn centered_bar(value: f64, min: f64, max: f64, retro: bool) -> String {
    let pos = bar_pos(value, min, max);
    let mid = bar_pos((min + max) / 2.0, min, max);
    track(pos, pos.min(mid)..=pos.max(mid), retro)
}
