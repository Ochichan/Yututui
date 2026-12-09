use std::fmt::Write as _;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, MouseTarget, ScrollSurface, SearchFocus, SearchKind};
use crate::library::FavoriteLookup;
use crate::t;
use crate::theme::ThemeRole as R;
use crate::ui::buttons;
use crate::ui::text::{
    StackStr, editable_window_slices, paragraph_line_offset, paragraph_truncated_width,
    write_paragraph_text,
};

pub fn render(frame: &mut Frame, app: &App, area: Rect) {
    let favorite_lookup = search_favorite_lookup(app);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(app.theme.style(R::BorderPrimary))
        .style(app.theme.style(R::TextPrimary));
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

    let docked = crate::ui::control_box::docked_rows(app);
    let fixed = 2u16
        .saturating_add(3)
        .saturating_add(docked)
        .saturating_add(1);
    let rows = if inner.height >= fixed {
        let results_h = inner.height - fixed;
        let y0 = inner.y;
        let y1 = y0 + 2;
        let y2 = y1 + 3;
        let y3 = y2 + results_h;
        let y4 = y3 + docked;
        [
            Rect::new(inner.x, y0, inner.width, 2),
            Rect::new(inner.x, y1, inner.width, 3),
            Rect::new(inner.x, y2, inner.width, results_h),
            Rect::new(inner.x, y3, inner.width, docked),
            Rect::new(inner.x, y4, inner.width, 1),
        ]
    } else {
        let split = Layout::vertical([
            Constraint::Length(2),
            Constraint::Length(3),
            Constraint::Min(0),
            Constraint::Length(docked),
            Constraint::Length(1),
        ])
        .split(inner);
        [split[0], split[1], split[2], split[3], split[4]]
    };

    if crate::ui::status_band_active(app) {
        crate::ui::render_status_band(frame, app, rows[0]);
    }

    render_input(frame, app, rows[1]);
    render_results(frame, app, rows[2], favorite_lookup.as_ref());
    crate::ui::control_box::render_docked(frame, app, rows[3]);

    buttons::render_help_button(frame, app, rows[4]);
    if app.dropdowns.search_source_open {
        render_source_dropdown(frame, app, inner);
    }
    app.search_filter.rect.set(None);
    if app.search_filter.open {
        render_filter_popup(frame, app, inner, favorite_lookup.as_ref());
    }
}

fn search_favorite_lookup(app: &App) -> Option<FavoriteLookup<'_>> {
    (!app.search.results.is_empty() || app.search_filter.open).then(|| app.favorite_lookup())
}

fn render_input(frame: &mut Frame, app: &App, area: Rect) {
    let fixed_w = SEARCH_SOURCE_W + SEARCH_BTN_W + SEARCH_FILTER_BTN_W;
    let (source_area, input_area, button_area, filter_area) = if area.width >= fixed_w {
        let input_w = area.width - fixed_w;
        let x0 = area.x;
        let x1 = x0 + SEARCH_SOURCE_W;
        let x2 = x1 + input_w;
        let x3 = x2 + SEARCH_BTN_W;
        (
            Rect::new(x0, area.y, SEARCH_SOURCE_W, area.height),
            Rect::new(x1, area.y, input_w, area.height),
            Rect::new(x2, area.y, SEARCH_BTN_W, area.height),
            Rect::new(x3, area.y, SEARCH_FILTER_BTN_W, area.height),
        )
    } else {
        let cols = Layout::horizontal([
            Constraint::Length(SEARCH_SOURCE_W),
            Constraint::Min(0),
            Constraint::Length(SEARCH_BTN_W),
            Constraint::Length(SEARCH_FILTER_BTN_W),
        ])
        .split(area);
        (cols[0], cols[1], cols[2], cols[3])
    };

    render_source_chip(frame, app, source_area);

    let focused = app.search.focus == SearchFocus::Input;
    let border = if focused {
        R::BorderFocused
    } else {
        R::BorderMuted
    };
    let current_source = app
        .search_config_for_mode()
        .normalized_source(app.search.source);
    let tail = match app.search.kind {
        SearchKind::Playlists => t!("playlists (^P)", "플레이리스트 (^P)", "プレイリスト (^P)"),
        SearchKind::Artists => t!("artists (^P)", "아티스트 (^P)", "アーティスト (^P)"),
        SearchKind::Songs => current_source.code(),
    };
    let mut title = StackStr::<64>::new();
    let prefix = if app.authenticated {
        match crate::i18n::current() {
            crate::i18n::Language::Korean => " 검색 · ",
            crate::i18n::Language::Japanese => " 検索 · ",
            _ => " Search · ",
        }
    } else {
        match crate::i18n::current() {
            crate::i18n::Language::Korean => " 검색 · 익명 · ",
            crate::i18n::Language::Japanese => " 検索 · 匿名 · ",
            _ => " Search · anonymous · ",
        }
    };
    title.push_str(prefix);
    title.push_str(tail);
    title.push_str(" ");
    let primary = app.theme.style(R::TextPrimary);
    // Title uses TextMuted rather than border color, which drops to ~1.8:1.
    let title_style = primary.patch(app.theme.style(R::TextMuted));
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(app.theme.style(border))
        .style(primary);

    let inner = block.inner(input_area);
    frame.render_widget(block, input_area);
    if input_area.width > 2 && input_area.height > 0 {
        let _ = write_paragraph_text(
            frame.buffer_mut(),
            input_area.x + 1,
            input_area.y,
            input_area.right() - 1,
            title.as_str(),
            title_style,
        );
    }
    if inner.width > 0 && inner.height > 0 {
        let buf = frame.buffer_mut();
        if focused && app.search.select_all && !app.search.input.is_empty() {
            let hl = Style::default()
                .fg(app.theme.color(R::SelectionFg))
                .bg(app.theme.color(R::SelectionBg));
            let _ =
                write_paragraph_text(buf, inner.x, inner.y, inner.right(), &app.search.input, hl);
        } else if focused {
            let cursor = app.search.input_cursor.byte_index(&app.search.input);
            let (before, after) =
                editable_window_slices(&app.search.input, cursor, inner.width as usize);
            let caret = crate::ui::anim::caret_span(app, primary, app.theme.color(R::Background));
            let (x, truncated) =
                write_paragraph_text(buf, inner.x, inner.y, inner.right(), before, primary);
            if !truncated {
                let (x, truncated) = write_paragraph_text(
                    buf,
                    x,
                    inner.y,
                    inner.right(),
                    caret.content.as_ref(),
                    caret.style,
                );
                if !truncated {
                    let _ = write_paragraph_text(buf, x, inner.y, inner.right(), after, primary);
                }
            }
        } else {
            let _ = write_paragraph_text(
                buf,
                inner.x,
                inner.y,
                inner.right(),
                &app.search.input,
                primary,
            );
        }
    }
    app.register_mouse_button(input_area, MouseTarget::SearchInput);
    render_search_button(frame, app, button_area);
    render_filter_button(frame, app, filter_area);
}

const SEARCH_SOURCE_W: u16 = 6;

const SEARCH_BTN_W: u16 = 10;

const SEARCH_FILTER_BTN_W: u16 = 10;

fn render_source_chip(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(app.theme.style(R::BorderMuted))
        .style(app.theme.style(R::TextPrimary));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width > 0 && inner.height > 0 {
        let current_source = app
            .search_config_for_mode()
            .normalized_source(app.search.source);
        let mut label = StackStr::<16>::new();
        let _ = write!(label, "{}▾", current_source.code());
        let style = app.theme.style(R::Accent).add_modifier(Modifier::BOLD);
        let fitted = paragraph_truncated_width([label.as_str()], inner.width);
        let x = inner.x + paragraph_line_offset(fitted, inner.width, Alignment::Center);
        let _ = write_paragraph_text(
            frame.buffer_mut(),
            x,
            inner.y,
            inner.right(),
            label.as_str(),
            style,
        );
    }
    app.register_mouse_button(area, MouseTarget::SearchSourceMenu);
}

fn render_search_bar_button(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    label: &str,
    style: Style,
    target: MouseTarget,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(app.theme.style(R::BorderMuted))
        .style(app.theme.style(R::TextPrimary));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width > 0 && inner.height > 0 {
        let fitted = paragraph_truncated_width([label], inner.width);
        let x = inner.x + paragraph_line_offset(fitted, inner.width, Alignment::Center);
        let _ = write_paragraph_text(frame.buffer_mut(), x, inner.y, inner.right(), label, style);
    }
    app.register_mouse_button(area, target);
}

fn render_search_button(frame: &mut Frame, app: &App, area: Rect) {
    render_search_bar_button(
        frame,
        app,
        area,
        t!("Search", "검색", "検索"),
        app.theme.style(R::Accent).add_modifier(Modifier::BOLD),
        MouseTarget::SearchSubmit,
    );
}

fn render_filter_button(frame: &mut Frame, app: &App, area: Rect) {
    let style = if app.search.results.is_empty() {
        app.theme.style(R::TextMuted)
    } else {
        app.theme.style(R::Accent).add_modifier(Modifier::BOLD)
    };
    render_search_bar_button(
        frame,
        app,
        area,
        t!("⌕ Filter", "⌕ 필터", "⌕ 絞込"),
        style,
        MouseTarget::SearchFilterOpen,
    );
}

#[derive(Debug, PartialEq, Eq)]
struct ResultCells<'a> {
    source: std::borrow::Cow<'static, str>,
    heart: &'static str,
    title: std::borrow::Cow<'a, str>,
    artist: std::borrow::Cow<'a, str>,
    duration: &'a str,
}

fn padded_source_tag(song: &crate::api::Song) -> std::borrow::Cow<'static, str> {
    if song.youtube_playlist_id().is_some() {
        return std::borrow::Cow::Borrowed("[PL]  ");
    }
    if song.youtube_artist_id().is_some() {
        return std::borrow::Cow::Borrowed("[ART] ");
    }
    match song.source.code() {
        "YT" => std::borrow::Cow::Borrowed("[YT]  "),
        "SC" => std::borrow::Cow::Borrowed("[SC]  "),
        "RAD" => std::borrow::Cow::Borrowed("[RAD] "),
        "LOC" => std::borrow::Cow::Borrowed("[LOC] "),
        "SRV" => std::borrow::Cow::Borrowed("[SRV] "),
        code => std::borrow::Cow::Owned(crate::ui::text::pad_to_width(&format!("[{code}]"), 6)),
    }
}

fn result_row_cells<'a>(
    app: &'a App,
    song: &'a crate::api::Song,
    favorite_lookup: Option<&FavoriteLookup<'_>>,
) -> ResultCells<'a> {
    let is_favorite = favorite_lookup.map_or_else(
        || app.library.is_favorite(&song.video_id),
        |lookup| lookup.is_favorite(&song.video_id),
    );
    let heart = if is_favorite { "♥ " } else { "  " };
    ResultCells {
        source: padded_source_tag(song),
        heart,
        title: app.display_title(song),
        artist: app.display_artist(song),
        duration: song.duration.as_str(),
    }
}

#[allow(clippy::too_many_arguments)]
fn render_result_row_to_buf(
    buf: &mut ratatui::buffer::Buffer,
    row: Rect,
    marker: &str,
    app: &App,
    cells: &ResultCells<'_>,
    width: usize,
    marquee: Option<(ScrollSurface, usize)>,
    base: Style,
    muted: Style,
) {
    let muted_style = base.patch(muted);
    let source_w = UnicodeWidthStr::width(cells.source.as_ref());
    let heart_w = UnicodeWidthStr::width(cells.heart);
    let body_w = width.saturating_sub(source_w + heart_w);
    let marquee_avail = crate::ui::track_row::body_width(cells.duration, body_w);
    let marquee_text = marquee.and_then(|(surface, index)| {
        let title_w = UnicodeWidthStr::width(cells.title.as_ref());
        let total_w = if cells.artist.is_empty() {
            title_w
        } else {
            title_w
                + UnicodeWidthStr::width(crate::ui::track_row::ARTIST_SEPARATOR)
                + UnicodeWidthStr::width(cells.artist.as_ref())
        };
        if marquee_avail <= 4 || total_w <= marquee_avail {
            None
        } else {
            Some(crate::ui::anim::selected_marquee(
                app,
                surface,
                index,
                &crate::ui::track_row::body_text(cells.title.as_ref(), cells.artist.as_ref()),
                marquee_avail,
            ))
        }
    });
    let track_muted = if marquee.is_some() {
        Style::default()
    } else {
        muted
    };
    buf.set_style(row, base);
    let (x, _) = buf.set_stringn(row.x, row.y, marker, usize::from(row.width), base);
    let rem = usize::from(row.right().saturating_sub(x));
    let (x, _) = buf.set_stringn(x, row.y, cells.source.as_ref(), rem, muted_style);
    let rem = usize::from(row.right().saturating_sub(x));
    let (x, _) = buf.set_stringn(x, row.y, cells.heart, rem, base);
    let rem = usize::from(row.right().saturating_sub(x));
    crate::ui::track_row::render_to_buf(
        buf,
        x,
        row.y,
        body_w.min(rem),
        cells.title.as_ref(),
        cells.artist.as_ref(),
        cells.duration,
        marquee_text.as_deref(),
        base,
        track_muted,
    );
}

fn render_results(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    favorite_lookup: Option<&FavoriteLookup<'_>>,
) {
    app.bridges.list_viewport_rows.set(area.height);

    if app.search.searching {
        let text = match crate::ui::anim::activity_dots(app) {
            Some(dots) => format!("{}{dots}", t!("Searching", "검색 중", "検索中")),
            None => t!("Searching…", "검색 중…", "検索中…").to_owned(),
        };
        let msg = Line::from(text).style(app.theme.style(R::Warning));
        frame.render_widget(Paragraph::new(msg), area);
        return;
    }
    if app.search.results.is_empty() {
        let hint = if app.search.failed {
            t!(
                "The search failed. Press Enter to try again, or switch the source.",
                "검색에 실패했어요. Enter로 다시 시도하거나 소스를 바꿔 보세요.",
                "検索に失敗しました。Enter で再試行するか、ソースを切り替えてください。"
            )
        } else {
            t!(
                "Type a song, artist, or album, then press Enter.",
                "곡, 아티스트, 앨범 이름을 입력하고 Enter를 누르세요.",
                "曲・アーティスト・アルバム名を入力して Enter を押してください。"
            )
        };
        frame.render_widget(
            Paragraph::new(hint)
                .style(app.theme.style(R::TextMuted))
                .wrap(ratatui::widgets::Wrap { trim: true }),
            Rect {
                x: area.x + 2,
                width: area.width.saturating_sub(3),
                ..area
            },
        );
        return;
    }

    let focused = app.search.focus == SearchFocus::Results;
    let len = app.search.results.len();
    let offset = app.bridges.search_scroll.resolve(
        app.search.selected.min(len.saturating_sub(1)),
        area.height,
        len,
        crate::ui::scroll::SCROLLOFF,
    );
    let visible_sel = (len > 0)
        .then(|| app.search.selected.min(len - 1))
        .filter(|sel| (offset..offset + area.height as usize).contains(sel));

    let highlight = if focused {
        crate::ui::selection_highlight(app)
    } else {
        Style::default()
            .fg(app.theme.color(R::SelectionInactiveFg))
            .bg(app.theme.color(R::SelectionInactiveBg))
    };
    let picked = &app.search.picked;
    let sel_lo = app.search.selected.min(app.search.anchor);
    let sel_hi = app
        .search
        .selected
        .max(app.search.anchor)
        .min(len.saturating_sub(1));
    let sel_count = if len == 0 {
        0
    } else if !picked.is_empty() {
        picked.iter().filter(|&&i| i < len).count()
    } else if sel_lo < len {
        sel_hi - sel_lo + 1
    } else {
        0
    };
    let is_selected = |i: usize| -> bool {
        if len == 0 || i >= len {
            false
        } else if !picked.is_empty() {
            picked.contains(&i)
        } else {
            sel_lo < len && i >= sel_lo && i <= sel_hi
        }
    };
    let row_selected = |i: usize| sel_count > 1 && is_selected(i);
    // A cursor row toggled out of multi-select keeps its marker without selection highlight.
    let cursor_style = if is_selected(app.search.selected) {
        highlight
    } else {
        app.theme.style(R::TextPrimary)
    };

    let body_width = (area.width as usize).saturating_sub(3);
    for (vis, (i, s)) in app
        .search
        .results
        .iter()
        .enumerate()
        .skip(offset)
        .take(area.height as usize)
        .enumerate()
    {
        let cells = result_row_cells(app, s, favorite_lookup);
        let is_cursor = visible_sel == Some(i);
        // Suppress marquee while filter popup is open so both do not fight over the shared phase cell.
        let marquee = (focused && is_cursor && !app.search_filter.open)
            .then_some((crate::app::ScrollSurface::Search, i));
        let base = if row_selected(i) {
            highlight
        } else {
            app.theme.style(R::TextPrimary)
        };
        let item_style = crate::ui::anim::stagger_style(app, crate::app::Mode::Search, i, base);
        let row_style = if is_cursor {
            item_style.patch(cursor_style)
        } else {
            item_style
        };
        let muted = if row_selected(i) || is_cursor {
            Style::default()
        } else {
            app.theme.style(R::TextMuted)
        };
        let marker = if is_cursor { "▶ " } else { "  " };
        let row = Rect {
            x: area.x,
            y: area.y + vis as u16,
            width: area.width,
            height: 1,
        };
        render_result_row_to_buf(
            frame.buffer_mut(),
            row,
            marker,
            app,
            &cells,
            body_width,
            marquee,
            row_style,
            muted,
        );
    }
    buttons::register_list_rows(app, area, offset, len, Some);
    buttons::render_list_scrollbar(
        frame,
        app,
        Rect {
            x: area.right(),
            y: area.y,
            width: 1,
            height: area.height,
        },
        ScrollSurface::Search,
        len,
        offset,
        area.height as usize,
    );
}

fn render_source_dropdown(frame: &mut Frame, app: &App, area: Rect) {
    let current_source = app
        .search_config_for_mode()
        .normalized_source(app.search.source);
    let rows: Vec<(String, bool, MouseTarget)> = app
        .search_config_for_mode()
        .selectable_sources()
        .into_iter()
        .map(|source| {
            (
                format!("{}  {}", source.code(), source.label()),
                source == current_source,
                MouseTarget::SearchSourceSelect(source),
            )
        })
        .collect();
    render_dropdown(
        frame,
        app,
        area,
        MouseTarget::SearchSourceMenu,
        t!(" Source ", " 소스 ", " ソース "),
        &rows,
    );
}

fn dropdown_width<'a>(labels: impl Iterator<Item = &'a str>) -> u16 {
    labels
        .map(|l| UnicodeWidthStr::width(l) as u16)
        .max()
        .unwrap_or(0)
        + 1
        + 2
}

fn render_dropdown(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    anchor_target: MouseTarget,
    title: &str,
    rows: &[(String, bool, MouseTarget)],
) {
    let Some(anchor) = app.hits.rect_of_target(anchor_target) else {
        return;
    };

    let box_w = dropdown_width(rows.iter().map(|(l, _, _)| l.as_str()));
    let box_h = rows.len() as u16 + 2;
    let x = anchor.x.min(area.right().saturating_sub(box_w));
    let y = (anchor.y + 1).min(area.bottom().saturating_sub(box_h));
    let popup = Rect {
        x,
        y,
        width: box_w,
        height: box_h,
    }
    .intersection(area);
    if popup.is_empty() {
        return;
    }

    crate::ui::render_popup_background(frame, app, popup);
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(crate::ui::popup_style(app, R::BorderPrimary))
        .style(crate::ui::popup_style(app, R::TextPrimary));
    let list = block.inner(popup);
    frame.render_widget(block, popup);

    for (i, (label, active, target)) in rows.iter().enumerate() {
        let i = i as u16;
        if i >= list.height {
            break;
        }
        let row = Rect {
            x: list.x,
            y: list.y + i,
            width: list.width,
            height: 1,
        };
        let mut text = format!(" {label}");
        let pad = (list.width as usize).saturating_sub(UnicodeWidthStr::width(text.as_str()));
        text.push_str(&" ".repeat(pad));
        let style = if *active {
            crate::ui::selection_highlight(app)
        } else {
            app.theme.style(R::TextPrimary)
        };
        frame.render_widget(Paragraph::new(Line::from(text).style(style)), row);
        app.register_mouse_button(row, target.clone());
    }
    crate::ui::seal_popup_background(frame, app, popup);
    crate::ui::mark_art_rows_for_popup(frame, app, popup);
}

fn render_filter_popup(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    favorite_lookup: Option<&FavoriteLookup<'_>>,
) {
    let rows_all = app.search_filter_rows();
    let total = app.search.results.len();

    let popup = crate::ui::centered_list_popup(area, rows_all.len().max(1), 4, 44);
    if popup.is_empty() {
        return;
    }
    app.search_filter.rect.set(Some(popup));

    crate::ui::render_modal_background(frame, app, popup);
    let block = Block::default()
        .title(t!(
            " ⌕ Filter results ",
            " ⌕ 결과 필터 ",
            " ⌕ 結果フィルター "
        ))
        .borders(Borders::ALL)
        .border_style(crate::ui::popup_style(app, R::Accent).add_modifier(Modifier::BOLD))
        .style(crate::ui::popup_style(app, R::TextPrimary));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    if inner.height < 3 || inner.width < 8 {
        crate::ui::seal_popup_background(frame, app, popup);
        crate::ui::mark_art_rows_for_popup(frame, app, popup);
        return;
    }

    let sections = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(inner);

    let count_hint = if rows_all.is_empty() {
        t!("  (no matches)", "  (일치 없음)", "  (一致なし)").to_owned()
    } else {
        match crate::i18n::current() {
            crate::i18n::Language::Korean => format!("  [{}/{total}개]", rows_all.len()),
            crate::i18n::Language::Japanese => format!("  [{}/{total}件]", rows_all.len()),
            _ => format!("  [{}/{total}]", rows_all.len()),
        }
    };
    let label = t!("  filter: ", "  필터: ", "  フィルター: ");
    let input_width = (sections[0].width as usize).saturating_sub(
        UnicodeWidthStr::width(label) + UnicodeWidthStr::width(count_hint.as_str()),
    );
    let cursor = app
        .search_filter
        .input_cursor
        .byte_index(&app.search_filter.query);
    let query = crate::ui::text::editable_window(&app.search_filter.query, cursor, input_width);
    let input = Line::from(vec![
        Span::styled(label, crate::ui::popup_style(app, R::TextMuted)),
        Span::styled(query.before, crate::ui::popup_style(app, R::TextPrimary)),
        crate::ui::anim::caret_span(
            app,
            crate::ui::popup_style(app, R::Accent),
            crate::ui::popup_bg(app),
        ),
        Span::styled(query.after, crate::ui::popup_style(app, R::TextPrimary)),
        Span::styled(count_hint, crate::ui::popup_style(app, R::TextMuted)),
    ]);
    frame.render_widget(Paragraph::new(input), sections[0]);

    let list_area = sections[1];
    if rows_all.is_empty() {
        let msg = match crate::i18n::current() {
            crate::i18n::Language::Korean => {
                format!("'{}' 와 일치하는 결과가 없어요.", app.search_filter.query)
            }
            crate::i18n::Language::Japanese => {
                format!(
                    "「{}」に一致する結果はありません。",
                    app.search_filter.query
                )
            }
            _ => format!("No results match \"{}\".", app.search_filter.query),
        };
        let msg =
            crate::ui::text::truncate_owned_to_width(format!("  {msg}"), list_area.width as usize);
        frame.render_widget(
            Paragraph::new(Line::from(msg).style(crate::ui::popup_style(app, R::TextMuted))),
            list_area,
        );
    } else {
        let len = rows_all.len();
        let cursor = app.search_filter.cursor.min(len - 1);
        let visible = list_area.height as usize;
        let start = app.search_filter.scroll.resolve(
            cursor,
            list_area.height,
            len,
            crate::ui::scroll::SCROLLOFF,
        );
        let body_w = list_area.width as usize;
        for (vis, (display_idx, (orig, song))) in rows_all
            .iter()
            .enumerate()
            .skip(start)
            .take(visible)
            .enumerate()
        {
            let y = list_area.y + vis as u16;
            let selected = display_idx == cursor;
            let marker = if selected { "▶ " } else { "  " };
            let cells = result_row_cells(app, song, favorite_lookup);
            // Key marquee by original index `*orig` so retyping does not reset the crawl on the same song.
            let marquee = selected.then_some((ScrollSurface::SearchFilter, *orig));
            let style = if selected {
                crate::ui::selection_highlight(app)
            } else {
                crate::ui::popup_style(app, R::TextPrimary)
            };
            let muted = if selected {
                Style::default()
            } else {
                crate::ui::popup_style(app, R::TextMuted)
            };
            let row = Rect {
                x: list_area.x,
                y,
                width: list_area.width,
                height: 1,
            };
            render_result_row_to_buf(
                frame.buffer_mut(),
                row,
                marker,
                app,
                &cells,
                body_w.saturating_sub(3),
                marquee,
                style,
                muted,
            );
            app.register_mouse_button(row, MouseTarget::SearchFilterRow(display_idx));
        }

        buttons::render_list_scrollbar(
            frame,
            app,
            Rect {
                x: list_area.right(),
                y: list_area.y,
                width: 1,
                height: list_area.height,
            },
            ScrollSurface::SearchFilter,
            len,
            start,
            visible,
        );
    }

    frame.render_widget(
        Paragraph::new(t!(
            "↑↓ move · Enter play · Esc close",
            "↑↓ 이동 · Enter 재생 · Esc 닫기",
            "↑↓ 移動 · Enter 再生 · Esc 閉じる"
        ))
        .alignment(Alignment::Center)
        .style(crate::ui::popup_style(app, R::TextMuted)),
        sections[2],
    );
    crate::ui::seal_popup_background(frame, app, popup);
    crate::ui::mark_art_rows_for_popup(frame, app, popup);
}
