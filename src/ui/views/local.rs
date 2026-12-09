use std::fmt::Write as _;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::Line;
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::app::{
    App, LocalImportAcceptAllConfirm, LocalModeConfirm, LocalOrganizeConfirm, LocalRowsSnapshot,
    LocalSection, MouseTarget, ScrollSurface,
};
use crate::i18n::Language;
use crate::t;
use crate::theme::ThemeRole as R;
use crate::ui::buttons;
use crate::ui::text::{
    StackStr, editable_window_slices, paragraph_line_offset, paragraph_truncated_width,
    write_paragraph_text,
};

pub fn render(frame: &mut Frame, app: &App, area: Rect) {
    let local_rows = app.local_rows_snapshot();
    render_with_snapshot(frame, app, area, &local_rows);
}

fn render_with_snapshot(frame: &mut Frame, app: &App, area: Rect, local_rows: &LocalRowsSnapshot) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(app.theme.style(R::BorderFocused))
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
    let fixed = 1u16
        .saturating_add(1)
        .saturating_add(docked)
        .saturating_add(1);
    let rows = if inner.height >= fixed {
        let body_h = inner.height - fixed;
        let y0 = inner.y;
        let y1 = y0 + 1;
        let y2 = y1 + 1;
        let y3 = y2 + body_h;
        let y4 = y3 + docked;
        [
            Rect::new(inner.x, y0, inner.width, 1),
            Rect::new(inner.x, y1, inner.width, 1),
            Rect::new(inner.x, y2, inner.width, body_h),
            Rect::new(inner.x, y3, inner.width, docked),
            Rect::new(inner.x, y4, inner.width, 1),
        ]
    } else {
        let split = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(docked),
            Constraint::Length(1),
        ])
        .split(inner);
        [split[0], split[1], split[2], split[3], split[4]]
    };

    render_header(frame, app, local_rows, rows[0]);
    render_status(frame, app, local_rows, rows[1]);
    render_body(frame, app, local_rows, rows[2]);
    crate::ui::control_box::render_docked(frame, app, rows[3]);
    buttons::render_help_button(frame, app, rows[4]);
}

#[cfg(test)]
pub(crate) fn render_test_snapshot(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    local_rows: &LocalRowsSnapshot,
) {
    render_with_snapshot(frame, app, area, local_rows);
}

fn render_header(frame: &mut Frame, app: &App, local_rows: &LocalRowsSnapshot, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let count = local_rows.total_len();
    let visible_count = local_rows.rows().len();
    let mut count_label = StackStr::<32>::new();
    if !app.local_mode.ui.filter_query.is_empty() {
        match crate::i18n::current() {
            Language::Korean => {
                let _ = write!(count_label, "{visible_count}/{count}개");
            }
            Language::Japanese => {
                let _ = write!(count_label, "{visible_count}/{count}件");
            }
            _ => {
                let _ = write!(count_label, "{visible_count}/{count} rows");
            }
        }
    } else if count == 1 {
        count_label.push_str(t!("1 row", "1개", "1件"));
    } else {
        match crate::i18n::current() {
            Language::Korean => {
                let _ = write!(count_label, "{count}개");
            }
            Language::Japanese => {
                let _ = write!(count_label, "{count}件");
            }
            _ => {
                let _ = write!(count_label, "{count} rows");
            }
        }
    }
    let scan_label = if app.local_mode.index.scanning {
        t!("scan: running", "스캔: 진행 중", "スキャン: 実行中")
    } else if app.local_mode.index.loading {
        t!("scan: loading", "스캔: 로드 중", "スキャン: 読み込み中")
    } else {
        t!("scan: idle", "스캔: 대기", "スキャン: 待機")
    };
    let section_owned = (!app.local_mode.ui.drill.is_empty()).then(|| app.local_section_title());
    let section = section_owned
        .as_deref()
        .unwrap_or_else(|| app.local_mode.ui.section.label());
    let accent = app.theme.style(R::Accent).add_modifier(Modifier::BOLD);
    let primary = app.theme.style(R::TextPrimary);
    let muted = app.theme.style(R::TextMuted);
    let buf = frame.buffer_mut();
    let mut x = area.x;
    for (text, style) in [
        (" LOCAL DECK ", accent),
        ("  ", muted),
        (section, primary),
        ("  -  ", muted),
        (count_label.as_str(), muted),
        ("  -  ", muted),
        (scan_label, muted),
    ] {
        let (nx, hit) = write_paragraph_text(buf, x, area.y, area.right(), text, style);
        x = nx;
        if hit {
            break;
        }
    }
}

fn render_status(frame: &mut Frame, app: &App, local_rows: &LocalRowsSnapshot, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let muted = app.theme.style(R::TextMuted);
    let primary = app.theme.style(R::TextPrimary);
    if app.local_mode.ui.filter_editing {
        let query = &app.local_mode.ui.filter_query;
        let cursor = app.local_mode.ui.filter_cursor.byte_index(query);
        let (before, after) =
            editable_window_slices(query, cursor, (area.width as usize).saturating_sub(1));
        let caret = crate::ui::anim::caret_span(
            app,
            app.theme.style(R::Accent),
            app.theme.color(R::Background),
        );
        let buf = frame.buffer_mut();
        let (x, truncated) = write_paragraph_text(buf, area.x, area.y, area.right(), "/", muted);
        if truncated {
            return;
        }
        let (x, truncated) = write_paragraph_text(buf, x, area.y, area.right(), before, primary);
        if truncated {
            return;
        }
        let (x, truncated) = write_paragraph_text(
            buf,
            x,
            area.y,
            area.right(),
            caret.content.as_ref(),
            caret.style,
        );
        if !truncated {
            let _ = write_paragraph_text(buf, x, area.y, area.right(), after, primary);
        }
        return;
    }
    let buf = frame.buffer_mut();
    if !app.local_mode.ui.filter_query.is_empty() {
        let label = t!("Filter", "필터", "フィルター");
        let (x, truncated) = write_paragraph_text(buf, area.x, area.y, area.right(), label, muted);
        if !truncated {
            let (x, truncated) = write_paragraph_text(buf, x, area.y, area.right(), ": /", muted);
            if !truncated {
                let _ = write_paragraph_text(
                    buf,
                    x,
                    area.y,
                    area.right(),
                    &app.local_mode.ui.filter_query,
                    muted,
                );
            }
        }
        return;
    }
    if let Some(hint) = app.local_import_action_hint_for_snapshot(local_rows) {
        let _ = write_paragraph_text(buf, area.x, area.y, area.right(), &hint, muted);
        return;
    }
    let static_text: Option<&str> = if app.local_mode.index.loading {
        Some(t!(
            "Loading the Local Deck index...",
            "로컬 덱 인덱스를 불러오는 중...",
            "ローカルデッキのインデックスを読み込み中..."
        ))
    } else if app.local_mode.index.scanning {
        if let Some(progress) = app.local_scan_progress_text() {
            let _ = write_paragraph_text(buf, area.x, area.y, area.right(), &progress, muted);
            return;
        }
        Some(t!(
            "Scanning the download folder for local audio...",
            "다운로드 폴더의 로컬 오디오를 스캔 중...",
            "ダウンロードフォルダーのローカルオーディオをスキャン中..."
        ))
    } else if let Some(summary) = &app.local_mode.index.last_summary {
        let issue_count = app.local_scan_issue_count();
        let mut line = StackStr::<128>::new();
        if issue_count > 0 {
            let _ = write!(
                line,
                "{}: {} {} (+{} / ~{} / -{} / {} {})",
                t!("Last scan", "마지막 스캔", "前回のスキャン"),
                summary.indexed,
                t!("tracks", "곡", "曲"),
                summary.added,
                summary.changed,
                summary.removed,
                issue_count,
                t!("errors", "오류", "エラー")
            );
        } else {
            let _ = write!(
                line,
                "{}: {} {} (+{} / ~{} / -{})",
                t!("Last scan", "마지막 스캔", "前回のスキャン"),
                summary.indexed,
                t!("tracks", "곡", "曲"),
                summary.added,
                summary.changed,
                summary.removed
            );
        }
        let _ = write_paragraph_text(buf, area.x, area.y, area.right(), line.as_str(), muted);
        return;
    } else if !app.local_mode.index.index.is_empty() {
        Some(t!(
            "Indexed local audio. Press r to rescan or R for a full rebuild.",
            "로컬 오디오 인덱스 사용 중. r로 재스캔, R로 전체 재빌드.",
            "ローカルオーディオのインデックスを使用中。r で再スキャン、R で完全再構築。"
        ))
    } else if app.library_ui.downloaded.is_empty()
        && app.local_mode.ui.section == LocalSection::Home
    {
        Some(t!("Not indexed yet", "아직 인덱스 없음", "未インデックス"))
    } else if app.library_ui.downloaded.is_empty() {
        Some(t!(
            "No local downloads indexed yet - press r to scan the download folder.",
            "아직 로컬 다운로드가 없어요 - r로 다운로드 폴더를 스캔하세요.",
            "まだローカルダウンロードがありません - r でダウンロードフォルダーをスキャンしてください。"
        ))
    } else {
        Some(t!(
            "Showing downloaded audio until the Local Deck index is built.",
            "로컬 덱 인덱스가 만들어질 때까지 다운로드 오디오를 표시합니다.",
            "ローカルデッキのインデックスができるまでダウンロード済みオーディオを表示します。"
        ))
    };
    if let Some(text) = static_text {
        let _ = write_paragraph_text(buf, area.x, area.y, area.right(), text, muted);
    }
}

fn render_body(frame: &mut Frame, app: &App, local_rows: &LocalRowsSnapshot, area: Rect) {
    if area.height == 0 || area.width < 4 {
        return;
    }
    if app.local_mode.ui.section == LocalSection::Home {
        render_home(frame, app, area);
        return;
    }
    if area.width >= 110 {
        let left = Rect::new(area.x, area.y, 18, area.height);
        let mid_w = area.width - 48;
        let mid = Rect::new(area.x + 18, area.y, mid_w, area.height);
        let right = Rect::new(area.x + 18 + mid_w, area.y, 30, area.height);
        render_sidebar(frame, app, left);
        render_rows(frame, app, local_rows, mid);
        render_details(frame, app, local_rows, right);
    } else if area.width >= 80 {
        let (top_row, bottom_row) = if area.height >= 2 {
            (
                Rect::new(area.x, area.y, area.width, area.height - 1),
                Rect::new(area.x, area.y + area.height - 1, area.width, 1),
            )
        } else {
            let rows = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(area);
            (rows[0], rows[1])
        };
        let left = Rect::new(top_row.x, top_row.y, 18, top_row.height);
        let right = Rect::new(
            top_row.x + 18,
            top_row.y,
            top_row.width - 18,
            top_row.height,
        );
        render_sidebar(frame, app, left);
        render_rows(frame, app, local_rows, right);
        render_details_strip(frame, app, local_rows, bottom_row);
    } else if area.width >= 72 {
        let left = Rect::new(area.x, area.y, 18, area.height);
        let right = Rect::new(area.x + 18, area.y, area.width - 18, area.height);
        render_sidebar(frame, app, left);
        render_rows(frame, app, local_rows, right);
    } else {
        render_rows(frame, app, local_rows, area);
    }
}

fn render_details(frame: &mut Frame, app: &App, local_rows: &LocalRowsSnapshot, area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let max_w = usize::from(area.width.saturating_sub(1));
    let accent = app.theme.style(R::Accent).add_modifier(Modifier::BOLD);
    let muted = app.theme.style(R::TextMuted);
    let now_label = t!("Now playing", "재생 중", "再生中");
    let next_label = t!("Up next", "다음 곡", "次の再生");
    let buf = frame.buffer_mut();
    app.for_each_local_details_line_for_snapshot(local_rows, area.height as usize, |i, line| {
        let style = if line.is_empty() {
            muted
        } else if i == 0 || line == now_label || line == next_label {
            accent
        } else {
            muted
        };
        let (clipped, _) = crate::ui::text::truncate_str_to_width(line, max_w);
        if !clipped.is_empty() {
            buf.set_stringn(area.x, area.y + i as u16, clipped, max_w, style);
        }
    });
}

fn render_details_strip(frame: &mut Frame, app: &App, local_rows: &LocalRowsSnapshot, area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let max_w = area.width.saturating_sub(1);
    let right = area.x.saturating_add(max_w);
    let style = app.theme.style(R::TextMuted);
    let buf = frame.buffer_mut();
    if app.queue.current().is_none() {
        let selected_label = t!("Selected", "선택", "選択");
        let selected_arc = local_rows
            .rows()
            .get(app.local_mode.ui.selected)
            .map(|_| app.local_row_text_at(local_rows, app.local_mode.ui.selected));
        let selected_text = selected_arc
            .as_deref()
            .unwrap_or_else(|| t!("No selection", "선택 없음", "選択なし"));
        let mut x = area.x;
        for piece in [selected_label, ": ", selected_text] {
            let (nx, hit) = write_paragraph_text(buf, x, area.y, right, piece, style);
            x = nx;
            if hit {
                break;
            }
        }
        return;
    }
    let summary = app.local_details_summary_for_snapshot(local_rows);
    let (clipped, _) = crate::ui::text::truncate_str_to_width(&summary, usize::from(max_w));
    let _ = write_paragraph_text(buf, area.x, area.y, area.right(), clipped, style);
}

fn render_home(frame: &mut Frame, app: &App, area: Rect) {
    let lines = if app.library_ui.downloaded.is_empty() {
        vec![
            Line::from(t!(
                "Local music has not been indexed yet.",
                "아직 로컬 음악을 인덱싱하지 않았어요.",
                "ローカル音楽はまだインデックスされていません。"
            )),
            Line::from(""),
            Line::from(t!(
                "Press r to scan the download folder.",
                "r로 다운로드 폴더를 스캔하세요.",
                "r でダウンロードフォルダーをスキャンしてください。"
            )),
        ]
    } else {
        vec![
            Line::from(t!(
                "Downloaded local audio is ready.",
                "다운로드된 로컬 오디오를 탐색할 수 있어요.",
                "ダウンロード済みのローカルオーディオを利用できます。"
            )),
            Line::from(""),
            Line::from(t!(
                "Open Tracks to play downloaded files.",
                "곡 목록에서 다운로드 파일을 재생하세요.",
                "曲一覧からダウンロードしたファイルを再生してください。"
            )),
        ]
    };
    frame.render_widget(
        Paragraph::new(lines)
            .alignment(Alignment::Center)
            .style(app.theme.style(R::TextMuted)),
        area,
    );
}

fn render_sidebar(frame: &mut Frame, app: &App, area: Rect) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    const KEYS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];
    let row_w = area.width.saturating_sub(1);
    let max_w = usize::from(row_w);
    let sel_style = crate::ui::selection_highlight(app);
    let muted_style = app.theme.style(R::TextMuted);
    for (i, section) in LocalSection::ALL
        .iter()
        .enumerate()
        .take(area.height as usize)
    {
        let y = area.y + i as u16;
        let selected = *section == app.local_mode.ui.section;
        let marker = if selected { "> " } else { "  " };
        let key = KEYS.get(i).copied().unwrap_or("0");
        let label = section.label();
        let style = if selected { sel_style } else { muted_style };
        let row = Rect {
            x: area.x,
            y,
            width: row_w,
            height: 1,
        };
        let buf = frame.buffer_mut();
        if max_w > 0 {
            let prefix_w = 4usize;
            let label_w = unicode_width::UnicodeWidthStr::width(label);
            let mut x = row.x;
            let (m_str, _) = crate::ui::text::truncate_str_to_width(marker, max_w);
            let (nx, _) = buf.set_stringn(x, y, m_str, max_w, style);
            x = nx;
            let rem = usize::from(row.right().saturating_sub(x));
            if rem > 0 {
                let (nx, _) = buf.set_stringn(x, y, key, rem, style);
                x = nx;
            }
            let rem = usize::from(row.right().saturating_sub(x));
            if rem > 0 {
                let (nx, _) = buf.set_stringn(x, y, " ", rem, style);
                x = nx;
            }
            let rem = usize::from(row.right().saturating_sub(x));
            if rem > 0 {
                if prefix_w + label_w <= max_w {
                    buf.set_stringn(x, y, label, rem, style);
                } else if rem == 1 {
                    buf.set_stringn(x, y, "…", 1, style);
                } else {
                    let (head, _) = crate::ui::text::truncate_str_to_width(label, rem - 1);
                    let (nx, _) = buf.set_stringn(x, y, head, rem - 1, style);
                    buf.set_stringn(nx, y, "…", 1, style);
                }
            }
        }
        app.register_mouse_button(row, MouseTarget::LocalNav(i));
    }
}

fn render_rows(frame: &mut Frame, app: &App, local_rows: &LocalRowsSnapshot, area: Rect) {
    let rows = local_rows.rows();
    if rows.is_empty() {
        if app.local_mode.ui.filter_query.is_empty() {
            render_empty_section(frame, app, area);
        } else {
            render_no_filter_matches(frame, app, area);
        }
        return;
    }

    let len = rows.len();
    let cursor = app.local_mode.ui.selected.min(len - 1);
    let visible = area.height as usize;
    let start =
        app.bridges
            .library_scroll
            .resolve(cursor, area.height, len, crate::ui::scroll::SCROLLOFF);
    let row_width = area.width.saturating_sub(1);
    let sel_style = crate::ui::selection_highlight(app);
    let primary_style = app.theme.style(R::TextPrimary);
    let error_style = app.theme.style(R::Error);
    let sel_del_style = ratatui::style::Style::default()
        .fg(app.theme.color(R::SelectionFg))
        .bg(app.theme.color(R::SelectionBg));

    for (vis, (i, song)) in rows
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
        .enumerate()
    {
        let y = area.y + vis as u16;
        let selected = i == cursor;
        let deletable = app.local_import_record_deletable_at(local_rows, i);
        let delete_width = if deletable { 2 } else { 0 };
        let body_w = row_width.saturating_sub(delete_width) as usize;
        let max_w = body_w.saturating_sub(1);
        let marker = if selected { "> " } else { "  " };
        let text = app.local_row_text_at(local_rows, i);
        let style = if selected { sel_style } else { primary_style };
        let row = Rect {
            x: area.x,
            y,
            width: row_width,
            height: 1,
        };
        let buf = frame.buffer_mut();
        if max_w > 0 {
            if selected {
                let marquee_avail = body_w.saturating_sub(3);
                let text_ref = text.as_ref();
                let marquee_owned = (marquee_avail > 4
                    && unicode_width::UnicodeWidthStr::width(text_ref) > marquee_avail)
                    .then(|| {
                        crate::ui::anim::selected_marquee(
                            app,
                            ScrollSurface::Library,
                            i,
                            text_ref,
                            marquee_avail,
                        )
                    });
                let display = marquee_owned.as_deref().unwrap_or(text_ref);
                let (m_str, m_w) = crate::ui::text::truncate_str_to_width(marker, max_w);
                let (nx, _) = buf.set_stringn(row.x, y, m_str, max_w, style);
                let rem = max_w.saturating_sub(m_w);
                if rem > 0 {
                    let (head, _) = crate::ui::text::truncate_str_to_width(display, rem);
                    buf.set_stringn(nx, y, head, rem, style);
                }
            } else {
                let text_ref = text.as_ref();
                let full_w = 2 + unicode_width::UnicodeWidthStr::width(text_ref);
                if full_w <= max_w {
                    let (nx, _) = buf.set_stringn(row.x, y, marker, max_w, style);
                    buf.set_stringn(nx, y, text_ref, max_w.saturating_sub(2), style);
                } else if max_w == 1 {
                    buf.set_stringn(row.x, y, "…", 1, style);
                } else if max_w == 2 {
                    buf.set_stringn(row.x, y, " …", 2, style);
                } else {
                    let (nx, _) = buf.set_stringn(row.x, y, marker, 2, style);
                    let rem = max_w - 2;
                    let (head, _) = crate::ui::text::truncate_str_to_width(text_ref, rem - 1);
                    let (nx, _) = buf.set_stringn(nx, y, head, rem - 1, style);
                    buf.set_stringn(nx, y, "…", 1, style);
                }
            }
        }
        let body_rect = Rect {
            width: row.width.saturating_sub(delete_width),
            ..row
        };
        app.register_mouse_button(body_rect, MouseTarget::LocalRow(i));
        if deletable {
            let delete_rect = Rect {
                x: row.right().saturating_sub(delete_width),
                width: delete_width,
                ..row
            };
            // Use selection fg on highlighted rows; red on selection bg has poor contrast.
            let delete_style = if selected { sel_del_style } else { error_style };
            let buf = frame.buffer_mut();
            if let Some(cell) = buf.cell_mut((delete_rect.x, y)) {
                cell.set_symbol("✗").set_style(delete_style);
            }
            if let crate::local::LocalRowId::ImportSession(session_id) = song {
                app.register_mouse_button(
                    delete_rect,
                    MouseTarget::LocalImportDel(session_id.clone()),
                );
            }
        }
    }

    buttons::render_list_scrollbar(
        frame,
        app,
        Rect {
            x: area.right().saturating_sub(1),
            y: area.y,
            width: 1,
            height: area.height,
        },
        ScrollSurface::Library,
        len,
        start,
        visible,
    );
}

fn render_empty_section(frame: &mut Frame, app: &App, area: Rect) {
    let msg = match app.local_mode.ui.section {
        LocalSection::Albums => t!(
            "No indexed albums yet.",
            "아직 인덱싱된 앨범이 없어요.",
            "インデックス済みのアルバムはまだありません。"
        ),
        LocalSection::Artists => t!(
            "No indexed artists yet.",
            "아직 인덱싱된 아티스트가 없어요.",
            "インデックス済みのアーティストはまだありません。"
        ),
        LocalSection::Genres => t!(
            "No indexed genres yet.",
            "아직 인덱싱된 장르가 없어요.",
            "インデックス済みのジャンルはまだありません。"
        ),
        LocalSection::Folders => t!(
            "No indexed folders yet.",
            "아직 인덱싱된 폴더가 없어요.",
            "インデックス済みのフォルダーはまだありません。"
        ),
        LocalSection::SmartLists => t!(
            "No smart lists available.",
            "사용할 수 있는 스마트 목록이 없어요.",
            "利用できるスマートリストがありません。"
        ),
        LocalSection::ScanErrors => t!(
            "No scan errors.",
            "스캔 오류가 없어요.",
            "スキャンエラーはありません。"
        ),
        LocalSection::ImportSessions => t!(
            "No import sessions yet. Spotify imports appear here for review and follow-up.",
            "아직 임포트 세션이 없어요. Spotify 가져오기는 검토와 후속 작업을 위해 여기에 표시됩니다.",
            "まだインポートセッションがありません。Spotify のインポートは確認と後続作業のためにここに表示されます。"
        ),
        LocalSection::Inbox => t!(
            "No import inbox rows need attention.",
            "정리할 임포트 인박스 행이 없어요.",
            "対応が必要なインポートインボックスの行はありません。"
        ),
        _ => t!(
            "No local rows yet.",
            "아직 로컬 항목이 없어요.",
            "ローカル項目はまだありません。"
        ),
    };
    if area.width > 0 && area.height > 0 {
        let style = app.theme.style(R::TextMuted);
        let buf = frame.buffer_mut();
        buf.set_style(area, style);
        let fitted = paragraph_truncated_width([msg], area.width);
        let x = area.x + paragraph_line_offset(fitted, area.width, Alignment::Center);
        let _ = write_paragraph_text(buf, x, area.y, area.right(), msg, style);
    }
}

fn render_no_filter_matches(frame: &mut Frame, app: &App, area: Rect) {
    let msg = match crate::i18n::current() {
        Language::Korean => format!(
            "'{}' 와 일치하는 로컬 항목이 없어요.",
            app.local_mode.ui.filter_query
        ),
        Language::Japanese => format!(
            "'{}' に一致するローカル項目がありません。",
            app.local_mode.ui.filter_query
        ),
        _ => format!(
            "No Local Deck rows match \"{}\".",
            app.local_mode.ui.filter_query
        ),
    };
    if area.width > 0 && area.height > 0 {
        let style = app.theme.style(R::TextMuted);
        let buf = frame.buffer_mut();
        buf.set_style(area, style);
        let fitted = paragraph_truncated_width([msg.as_str()], area.width);
        let x = area.x + paragraph_line_offset(fitted, area.width, Alignment::Center);
        let _ = write_paragraph_text(buf, x, area.y, area.right(), msg.as_str(), style);
    }
}

pub fn render_local_mode_confirm(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    confirm: LocalModeConfirm,
) {
    let popup = centered_fixed(area, 64, 11);
    crate::ui::render_modal_background(frame, app, popup);

    let import_search =
        matches!(confirm, LocalModeConfirm::Exit) && app.local_import_search_pending();
    let title = if import_search {
        t!(
            " Confirm online search ",
            " 온라인 검색 확인 ",
            " オンライン検索の確認 "
        )
    } else {
        confirm.title()
    };
    let prompt = if import_search {
        t!(
            "Leave Local Deck and search YouTube?",
            "로컬 덱을 나가 YouTube에서 검색할까요?",
            "ローカルデッキを離れて YouTube で検索しますか?"
        )
    } else {
        confirm.prompt()
    };
    let detail = if import_search {
        t!(
            "This one search runs only after Local Deck exits successfully.",
            "로컬 덱 종료가 성공한 뒤 이 검색을 한 번만 실행합니다.",
            "ローカルデッキの終了が成功した後に、この検索を一度だけ実行します。"
        )
    } else {
        confirm.detail()
    };

    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(crate::ui::confirm_border_style(app))
        .style(crate::ui::popup_style(app, R::TextPrimary));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Min(0),
    ])
    .split(inner);
    frame.render_widget(
        Paragraph::new(prompt)
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::TextPrimary)),
        rows[1],
    );
    frame.render_widget(
        Paragraph::new(detail)
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::TextMuted)),
        rows[2],
    );

    let segs = [
        buttons::Seg::button(
            MouseTarget::ConfirmLocalMode,
            t!(" Confirm (Enter) ", " 확인 (Enter) ", " 確認 (Enter) "),
        ),
        buttons::Seg::label("    "),
        buttons::Seg::button(
            MouseTarget::CancelLocalMode,
            t!(" Cancel (Esc) ", " 취소 (Esc) ", " キャンセル (Esc) "),
        ),
    ];
    buttons::render_segments_with_hit_height(
        frame,
        app,
        rows[4],
        &segs,
        (
            crate::ui::confirm_button_style(app),
            crate::ui::confirm_gap_style(app),
        ),
        Alignment::Center,
        3,
    );
    crate::ui::seal_popup_background(frame, app, popup);
    crate::ui::mark_art_rows_for_popup(frame, app, popup);
}

pub fn render_local_organize_confirm(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    confirm: &LocalOrganizeConfirm,
) {
    let popup = centered_fixed(area, 72, 11);
    crate::ui::render_modal_background(frame, app, popup);

    let block = Block::default()
        .title(confirm.title())
        .borders(Borders::ALL)
        .border_style(crate::ui::confirm_border_style(app))
        .style(crate::ui::popup_style(app, R::TextPrimary));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Min(0),
    ])
    .split(inner);
    frame.render_widget(
        Paragraph::new(confirm.prompt())
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::TextPrimary)),
        rows[1],
    );
    frame.render_widget(
        Paragraph::new(confirm.detail())
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::TextMuted)),
        rows[2],
    );

    let segs = [
        buttons::Seg::button(
            MouseTarget::ConfirmLocalOrganize,
            t!(" Commit (Enter) ", " 커밋 (Enter) ", " コミット (Enter) "),
        ),
        buttons::Seg::label("    "),
        buttons::Seg::button(
            MouseTarget::CancelLocalOrganize,
            t!(" Cancel (Esc) ", " 취소 (Esc) ", " キャンセル (Esc) "),
        ),
    ];
    buttons::render_segments_with_hit_height(
        frame,
        app,
        rows[4],
        &segs,
        (
            crate::ui::confirm_button_style(app),
            crate::ui::confirm_gap_style(app),
        ),
        Alignment::Center,
        3,
    );
    crate::ui::seal_popup_background(frame, app, popup);
    crate::ui::mark_art_rows_for_popup(frame, app, popup);
}

pub fn render_local_accept_all_confirm(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    confirm: &LocalImportAcceptAllConfirm,
) {
    let popup = centered_fixed(area, 72, 9);
    crate::ui::render_modal_background(frame, app, popup);

    let block = Block::default()
        .title(confirm.title())
        .borders(Borders::ALL)
        .border_style(crate::ui::confirm_border_style(app))
        .style(crate::ui::popup_style(app, R::TextPrimary));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
    ])
    .split(inner);
    frame.render_widget(
        Paragraph::new(confirm.prompt())
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::TextPrimary)),
        rows[1],
    );
    frame.render_widget(
        Paragraph::new(confirm.detail())
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::TextMuted)),
        rows[2],
    );

    let segs = [
        buttons::Seg::button(
            MouseTarget::ConfirmLocalAcceptAll,
            t!(
                " Mark Ready (Enter) ",
                " 준비 완료 (Enter) ",
                " 準備完了 (Enter) "
            ),
        ),
        buttons::Seg::label("    "),
        buttons::Seg::button(
            MouseTarget::CancelLocalAcceptAll,
            t!(" Cancel (Esc) ", " 취소 (Esc) ", " キャンセル (Esc) "),
        ),
    ];
    buttons::render_segments(
        frame,
        app,
        rows[4],
        &segs,
        crate::ui::confirm_button_style(app),
        crate::ui::confirm_gap_style(app),
        Alignment::Center,
    );
    crate::ui::seal_popup_background(frame, app, popup);
    crate::ui::mark_art_rows_for_popup(frame, app, popup);
}

/// Confirms removal of transfer/session history only; imported tracks and playlists are untouched.
pub fn render_local_import_delete_confirm(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    session_id: &str,
) {
    let popup = centered_fixed(area, 72, 9);
    crate::ui::render_modal_background(frame, app, popup);
    let block = Block::default()
        .title(t!(
            " ⚠ Delete import record ",
            " ⚠ 임포트 기록 삭제 ",
            " ⚠ インポート記録の削除 "
        ))
        .borders(Borders::ALL)
        .border_style(crate::ui::popup_style(app, R::Error).add_modifier(Modifier::BOLD))
        .style(crate::ui::popup_style(app, R::TextPrimary));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
    ])
    .split(inner);
    let prompt = match crate::i18n::current() {
        Language::Korean => format!("임포트 세션 {session_id}의 기록을 삭제할까요?"),
        Language::Japanese => format!("インポートセッション {session_id} の記録を削除しますか?"),
        _ => format!("Delete the saved record for import session {session_id}?"),
    };
    frame.render_widget(
        Paragraph::new(crate::ui::text::truncate_owned_to_width(
            prompt,
            inner.width as usize,
        ))
        .alignment(Alignment::Center)
        .style(crate::ui::popup_style(app, R::TextPrimary)),
        rows[1],
    );
    frame.render_widget(
        Paragraph::new(t!(
            "Imported songs, audio files, and playlists are not deleted.",
            "임포트한 곡, 오디오 파일, 플레이리스트는 삭제하지 않습니다.",
            "インポートした曲、オーディオファイル、プレイリストは削除しません。"
        ))
        .alignment(Alignment::Center)
        .style(crate::ui::popup_style(app, R::TextMuted)),
        rows[2],
    );
    let segs = [
        buttons::Seg::button(
            MouseTarget::ConfirmLocalImportDelete,
            t!(
                " Delete record (Enter) ",
                " 기록 삭제 (Enter) ",
                " 記録を削除 (Enter) "
            ),
        ),
        buttons::Seg::label("    "),
        buttons::Seg::button(
            MouseTarget::CancelLocalImportDelete,
            t!(" Cancel (Esc) ", " 취소 (Esc) ", " キャンセル (Esc) "),
        ),
    ];
    buttons::render_segments(
        frame,
        app,
        rows[4],
        &segs,
        crate::ui::popup_style(app, R::Error).add_modifier(Modifier::BOLD),
        crate::ui::popup_style(app, R::Accent).add_modifier(Modifier::BOLD),
        Alignment::Center,
    );
    crate::ui::seal_popup_background(frame, app, popup);
    crate::ui::mark_art_rows_for_popup(frame, app, popup);
}

fn centered_fixed(area: Rect, w: u16, h: u16) -> Rect {
    let width = w.min(area.width.saturating_sub(2).max(20));
    let height = h.min(area.height.saturating_sub(2).max(5));
    Rect {
        x: area.x + area.width.saturating_sub(width) / 2,
        y: area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    }
    .intersection(area)
}
