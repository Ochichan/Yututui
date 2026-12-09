use std::fmt::Write as _;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, LibrarySource, LibraryTab, MouseTarget, ScrollSurface};
use crate::i18n::Language;
use crate::library::FavoriteLookup;
use crate::t;
use crate::theme::ThemeRole as R;
use crate::ui::buttons;
use crate::ui::text::{StackStr, write_paragraph_text};

pub fn render(frame: &mut Frame, app: &App, area: Rect) {
    if !app.local_dedicated_mode && app.server.library.source == LibrarySource::OpenSubsonic {
        super::server_library::render(frame, app, area);
        return;
    }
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
    let fixed = 1u16
        .saturating_add(1)
        .saturating_add(docked)
        .saturating_add(1);
    let rows = if inner.height >= fixed {
        let list_h = inner.height - fixed;
        let y0 = inner.y;
        let y1 = y0 + 1;
        let y2 = y1 + 1;
        let y3 = y2 + list_h;
        let y4 = y3 + docked;
        [
            Rect::new(inner.x, y0, inner.width, 1),
            Rect::new(inner.x, y1, inner.width, 1),
            Rect::new(inner.x, y2, inner.width, list_h),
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

    let playlists_root = app.playlists_root();
    let library_rows_len = app.library_rows_len();

    render_tabs(frame, app, rows[0]);
    if app.library_ui.filter_editing || !app.library_ui.filter_query.is_empty() {
        let matches = if playlists_root {
            app.filtered_playlists().len()
        } else {
            library_rows_len
        };
        render_filter(frame, app, rows[1], matches);
    } else if crate::ui::status_band_active(app) {
        crate::ui::render_status_band(frame, app, rows[1]);
    } else if app.effective_library_tab() == LibraryTab::Playlists
        && app.library_ui.open_playlist.is_some()
    {
        render_playlist_breadcrumb(frame, app, rows[1]);
    } else {
        super::server_library::render_source_selector(frame, app, rows[1]);
    }
    if playlists_root {
        render_playlist_list(frame, app, rows[2]);
    } else {
        let favorite_lookup = app.favorite_lookup();
        render_list(frame, app, rows[2], library_rows_len, &favorite_lookup);
    }
    crate::ui::control_box::render_docked(frame, app, rows[3]);

    buttons::render_help_button(frame, app, rows[4]);
}

fn render_tabs(frame: &mut Frame, app: &App, area: Rect) {
    let tabs = app.library_tabs();
    let active_tab = if app.library_tab_available(app.library_ui.tab) {
        app.library_ui.tab
    } else {
        tabs[0]
    };
    let mut counts = [0usize; 8];
    let mut full_width: u16 = 0;
    for (i, &t) in tabs.iter().enumerate() {
        let count = app.library_count_for(t);
        if i < counts.len() {
            counts[i] = count;
        }
        let mut label = StackStr::<64>::new();
        let _ = write!(label, " {} ({count}) ", t.label());
        full_width = full_width
            .saturating_add(buttons::text_width(label.as_str()))
            .saturating_add((i > 0) as u16 * 2);
    }
    let compact = full_width > area.width;
    let active_style = crate::ui::anim::active_tab_style(
        app,
        crate::ui::anim::TabPop::Inner,
        Style::default()
            .fg(app.theme.color(R::SelectionFg))
            .bg(app.theme.color(R::SelectionBg))
            .add_modifier(Modifier::BOLD),
    );
    let muted_style = app.theme.style(R::TextMuted);
    let plain_style = Style::default();
    let can_draw = area.height > 0 && area.width > 0;
    let buf = frame.buffer_mut();
    let mut x = area.x;
    let mut draw_x = area.x;
    let mut truncated = false;
    let area_right = area.x.saturating_add(area.width);

    for (i, &t) in tabs.iter().enumerate() {
        let count = if i < counts.len() {
            counts[i]
        } else {
            app.library_count_for(t)
        };
        if i > 0 {
            if can_draw && !truncated {
                let (nx, hit) =
                    write_paragraph_text(buf, draw_x, area.y, area_right, "  ", plain_style);
                draw_x = nx;
                truncated = hit;
            }
            x = x.saturating_add(2);
        }
        let tab_label = if compact {
            t.compact_label()
        } else {
            t.label()
        };
        let mut label = StackStr::<64>::new();
        let _ = write!(label, " {tab_label} ({count}) ");
        let w = buttons::text_width(label.as_str());
        if x < area_right {
            app.register_mouse_button(
                Rect {
                    x,
                    y: area.y,
                    width: w.min(area_right.saturating_sub(x)),
                    height: 1,
                },
                MouseTarget::LibraryTab(t),
            );
        }
        x = x.saturating_add(w);
        let style = if active_tab == t {
            active_style
        } else {
            muted_style
        };
        if can_draw && !truncated {
            let (nx, hit) =
                write_paragraph_text(buf, draw_x, area.y, area_right, label.as_str(), style);
            draw_x = nx;
            truncated = hit;
        }
    }
}

fn render_filter(frame: &mut Frame, app: &App, area: Rect, matches: usize) {
    let editing = app.library_ui.filter_editing;
    let query = &app.library_ui.filter_query;
    let hint = if matches == 0 {
        t!("  (no matches)", "  (일치 없음)", "  (一致なし)").to_owned()
    } else if editing {
        match crate::i18n::current() {
            Language::Korean => format!("  [{matches}개]"),
            Language::Japanese => format!("  [{matches}件]"),
            _ => format!("  [{matches} matches]"),
        }
    } else {
        t!("  (Esc to clear)", "  (Esc: 지우기)", "  (Esc: クリア)").to_owned()
    };
    let label = t!("filter: ", "필터: ", "フィルター: ");
    let mut spans = vec![Span::styled(label, app.theme.style(R::TextMuted))];
    if editing {
        let width = (area.width as usize)
            .saturating_sub(UnicodeWidthStr::width(label) + UnicodeWidthStr::width(hint.as_str()));
        let cursor = app.library_ui.filter_cursor.byte_index(query);
        let window = crate::ui::text::editable_window(query, cursor, width);
        spans.extend([
            Span::styled(window.before, app.theme.style(R::TextPrimary)),
            crate::ui::anim::caret_span(
                app,
                app.theme.style(R::Accent),
                app.theme.color(R::Background),
            ),
            Span::styled(window.after, app.theme.style(R::TextPrimary)),
        ]);
    } else {
        spans.push(Span::styled(query.clone(), app.theme.style(R::TextPrimary)));
    }
    spans.push(Span::styled(hint, app.theme.style(R::TextMuted)));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn empty_list_message(app: &App) -> String {
    if !app.library_ui.filter_query.is_empty() {
        match crate::i18n::current() {
            Language::Korean => {
                format!("'{}' 와 일치하는 곡이 없어요.", app.library_ui.filter_query)
            }
            Language::Japanese => {
                format!(
                    "'{}' に一致する曲はありません。",
                    app.library_ui.filter_query
                )
            }
            _ => format!("No tracks match \"{}\".", app.library_ui.filter_query),
        }
    } else if app.library_ui.tab == LibraryTab::Playlists {
        let add = app.keymap.label_for_display(
            crate::keymap::KeyContext::Library,
            crate::keymap::Action::AddToPlaylist,
            app.retro_mode(),
        );
        let gem = app.keymap.label_for_display(
            crate::keymap::KeyContext::Playlists,
            crate::keymap::Action::OpenAi,
            app.retro_mode(),
        );
        match crate::i18n::current() {
            Language::Korean => format!(
                "빈 플레이리스트예요 — 다른 목록에서 {add} 로 곡을 추가하거나 DJ Gem({gem})에게 부탁하세요."
            ),
            Language::Japanese => format!(
                "空のプレイリストです — 他のリストで {add} を押して曲を追加するか、DJ Gem({gem})に頼んでください。"
            ),
            _ => format!(
                "This playlist is empty — press {add} on any song to add it here, or ask DJ Gem ({gem})."
            ),
        }
    } else {
        match app.library_ui.tab {
            LibraryTab::All => t!(
                "No library tracks yet — play, favorite, or download something.",
                "아직 라이브러리에 곡이 없어요 — 재생하거나 즐겨찾기하거나 다운로드해 보세요.",
                "まだライブラリに曲がありません — 再生・お気に入り・ダウンロードしてみてください。"
            ),
            LibraryTab::Favorites => t!(
                "No favorites yet — press f on a track to save it.",
                "즐겨찾기가 없어요 — 곡에서 f 를 눌러 저장하세요.",
                "お気に入りがありません — 曲で f を押して保存してください。"
            ),
            LibraryTab::History => {
                t!(
                    "No history yet — play something.",
                    "재생 기록이 없어요 — 뭐든 재생해 보세요.",
                    "再生履歴がありません — 何か再生してみてください。"
                )
            }
            LibraryTab::RadioFavorites => t!(
                "No radio favorites yet — press f on a Radio Browser station.",
                "라디오 즐겨찾기가 없어요 — Radio Browser 방송에서 f 를 눌러 저장하세요.",
                "ラジオのお気に入りがありません — Radio Browser の放送局で f を押して保存してください。"
            ),
            LibraryTab::Radio => t!(
                "No recent radio stations yet — play one from Radio Browser search.",
                "최근 라디오가 없어요 — Radio Browser 검색에서 재생해 보세요.",
                "最近のラジオがありません — Radio Browser 検索から再生してみてください。"
            ),
            LibraryTab::Downloads => t!(
                "No downloaded tracks found in the download folder.",
                "다운로드 폴더에 받은 곡이 없어요.",
                "ダウンロードフォルダーに曲が見つかりません。"
            ),
            LibraryTab::Playlists => t!(
                "This playlist is empty.",
                "빈 플레이리스트예요.",
                "空のプレイリストです。"
            ),
        }
        .to_owned()
    }
}

fn render_list(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    len: usize,
    favorite_lookup: &FavoriteLookup<'_>,
) {
    app.bridges.list_viewport_rows.set(area.height);

    if len == 0 {
        frame.render_widget(
            Paragraph::new(
                Line::from(empty_list_message(app)).style(app.theme.style(R::TextMuted)),
            ),
            area,
        );
        return;
    }

    if area.height == 0 || area.width < 4 {
        return;
    }

    let cursor = app.library_ui.selected.min(len - 1);
    let sel_lo = cursor.min(app.library_ui.anchor);
    let sel_hi = cursor.max(app.library_ui.anchor);
    let picked = &app.library_ui.picked;
    let row_selected = |i: usize| {
        if picked.is_empty() {
            i >= sel_lo && i <= sel_hi
        } else {
            picked.contains(&i)
        }
    };
    let deletable = app.library_ui.tab != LibraryTab::All;
    let del_w: u16 = if deletable { 2 } else { 0 };

    let visible = area.height as usize;
    let start =
        app.bridges
            .library_scroll
            .resolve(cursor, area.height, len, crate::ui::scroll::SCROLLOFF);

    // Fixed 2-cell cursor ("▶ ") + 2-cell favorite ("♥ ") slots prevent horizontal jitter.
    const ROW_GUTTER: usize = 4;
    const ROW_RIGHT_MARGIN: usize = 1;
    let body_w = area.width.saturating_sub(del_w) as usize;
    let sel_hl = crate::ui::selection_highlight(app);
    let primary_style = app.theme.style(R::TextPrimary);
    let muted_theme = app.theme.style(R::TextMuted);
    let err_style = app.theme.style(R::Error);
    let sel_del_style = Style::default()
        .fg(app.theme.color(R::SelectionFg))
        .bg(app.theme.color(R::SelectionBg));
    app.for_each_library_render_row(start, visible, |vis, song| {
        let i = start + vis;
        let Some(song) = song else {
            return;
        };
        let y = area.y + vis as u16;
        let selected = row_selected(i);
        let marker = if i == cursor { "▶ " } else { "  " };
        let heart = if favorite_lookup.is_favorite(&song.video_id) {
            "♥ "
        } else {
            "  "
        };
        let row_w = body_w.saturating_sub(ROW_GUTTER + ROW_RIGHT_MARGIN);
        let title = app.display_title(song);
        let artist = app.display_artist(song);
        let marquee_avail = crate::ui::track_row::body_width(&song.duration, row_w);
        let is_cursor = i == cursor;
        let marquee = is_cursor
            .then(|| {
                let title_w = UnicodeWidthStr::width(title.as_ref());
                let total_w = if artist.is_empty() {
                    title_w
                } else {
                    title_w
                        + UnicodeWidthStr::width(crate::ui::track_row::ARTIST_SEPARATOR)
                        + UnicodeWidthStr::width(artist.as_ref())
                };
                if marquee_avail <= 4 || total_w <= marquee_avail {
                    None
                } else {
                    Some(crate::ui::anim::selected_marquee(
                        app,
                        ScrollSurface::Library,
                        i,
                        &app.library_row_text_at(i, song),
                        marquee_avail,
                    ))
                }
            })
            .flatten();

        let base = if selected { sel_hl } else { primary_style };
        let muted = if selected || is_cursor {
            Style::default()
        } else {
            muted_theme
        };
        let base = crate::ui::anim::stagger_style(app, crate::app::Mode::Library, vis, base);
        let row = Rect {
            x: area.x,
            y,
            width: area.width,
            height: 1,
        };
        let buf = frame.buffer_mut();
        let (x, _) = buf.set_stringn(row.x, y, marker, usize::from(row.width), base);
        let rem = usize::from(row.right().saturating_sub(x));
        let (x, _) = buf.set_stringn(x, y, heart, rem, base);
        let rem = usize::from(row.right().saturating_sub(x));
        crate::ui::track_row::render_to_buf(
            buf,
            x,
            y,
            row_w.min(rem),
            title.as_ref(),
            artist.as_ref(),
            &song.duration,
            marquee.as_deref(),
            base,
            muted,
        );

        let body_rect = Rect {
            x: row.x,
            y,
            width: row.width.saturating_sub(del_w),
            height: 1,
        };
        app.register_mouse_button(body_rect, MouseTarget::ListRow(i));

        if deletable {
            let del_x = row.x + row.width.saturating_sub(del_w);
            let del_rect = Rect {
                x: del_x,
                y,
                width: del_w,
                height: 1,
            };
            // Use selection fg on highlighted rows; red on selection bg drops to ~1.1:1 contrast.
            let del_style = if selected { sel_del_style } else { err_style };
            let buf = frame.buffer_mut();
            if let Some(cell) = buf.cell_mut((del_x, y)) {
                cell.set_symbol("✗").set_style(del_style);
            }
            app.register_mouse_button(del_rect, MouseTarget::LibraryDel(i));
        }
    });

    buttons::render_list_scrollbar(
        frame,
        app,
        Rect {
            x: area.right(),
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

fn render_playlist_list(frame: &mut Frame, app: &App, area: Rect) {
    app.bridges.list_viewport_rows.set(area.height);

    let rows = app.filtered_playlists();
    if rows.is_empty() {
        let msg: String = if !app.library_ui.filter_query.is_empty() {
            match crate::i18n::current() {
                Language::Korean => format!(
                    "'{}' 와 일치하는 플레이리스트가 없어요.",
                    app.library_ui.filter_query
                ),
                Language::Japanese => format!(
                    "'{}' に一致するプレイリストはありません。",
                    app.library_ui.filter_query
                ),
                _ => format!("No playlists match \"{}\".", app.library_ui.filter_query),
            }
        } else {
            let key = app.keymap.label_for_display(
                crate::keymap::KeyContext::Playlists,
                crate::keymap::Action::PlaylistCreate,
                app.retro_mode(),
            );
            match crate::i18n::current() {
                Language::Korean => format!(
                    "아직 플레이리스트가 없어요 — {key} 로 만들거나 Spotify에서 가져오세요."
                ),
                Language::Japanese => format!(
                    "まだプレイリストがありません — {key} で作成するか、Spotifyからインポートしてください。"
                ),
                _ => {
                    format!("No playlists yet — press {key} to create one, or import from Spotify.")
                }
            }
        };
        frame.render_widget(
            Paragraph::new(Line::from(msg).style(app.theme.style(R::TextMuted))),
            area,
        );
        return;
    }

    if area.height == 0 || area.width < 4 {
        return;
    }

    let len = rows.len();
    let cursor = app.library_ui.selected.min(len - 1);
    let del_w: u16 = 2;
    let visible = area.height as usize;
    let start =
        app.bridges
            .library_scroll
            .resolve(cursor, area.height, len, crate::ui::scroll::SCROLLOFF);

    let body_w = area.width.saturating_sub(del_w) as usize;
    for (vis, (i, playlist)) in rows
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
        .enumerate()
    {
        let y = area.y + vis as u16;
        let selected = i == cursor;
        let marker = if selected { "▶ " } else { "  " };
        let count = playlist.songs.len();
        let text = match crate::i18n::current() {
            Language::Korean => format!("♪ {} — {count}곡", playlist.name),
            Language::Japanese => format!("♪ {} — {count}曲", playlist.name),
            _ => {
                let noun = if count == 1 { "track" } else { "tracks" };
                format!("♪ {} — {count} {noun}", playlist.name)
            }
        };
        let text = if selected {
            crate::ui::anim::selected_marquee(
                app,
                ScrollSurface::Library,
                i,
                &text,
                body_w.saturating_sub(3),
            )
        } else {
            text
        };
        let body = crate::ui::text::truncate_owned_to_width(
            format!("{marker}{text}"),
            body_w.saturating_sub(1),
        );

        let base = if selected {
            crate::ui::selection_highlight(app)
        } else {
            app.theme.style(R::TextPrimary)
        };
        let base = crate::ui::anim::stagger_style(app, crate::app::Mode::Library, vis, base);
        let row = Rect {
            x: area.x,
            y,
            width: area.width,
            height: 1,
        };
        frame.render_widget(Paragraph::new(Line::from(body).style(base)), row);

        let body_rect = Rect {
            x: row.x,
            y,
            width: row.width.saturating_sub(del_w),
            height: 1,
        };
        app.register_mouse_button(body_rect, MouseTarget::ListRow(i));

        let del_rect = Rect {
            x: row.x + row.width.saturating_sub(del_w),
            y,
            width: del_w,
            height: 1,
        };
        let mut del_style = app.theme.style(R::Error);
        if selected {
            del_style = del_style.bg(app.theme.color(R::SelectionBg));
        }
        frame.render_widget(Paragraph::new(Line::from("✗").style(del_style)), del_rect);
        app.register_mouse_button(del_rect, MouseTarget::LibraryDel(i));
    }

    buttons::render_list_scrollbar(
        frame,
        app,
        Rect {
            x: area.right(),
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

fn render_playlist_breadcrumb(frame: &mut Frame, app: &App, area: Rect) {
    let Some(playlist) = app
        .library_ui
        .open_playlist
        .as_ref()
        .and_then(|key| app.playlists.find(key))
    else {
        return;
    };
    let back_key = app.keymap.label_for_display(
        crate::keymap::KeyContext::Playlists,
        crate::keymap::Action::Back,
        app.retro_mode(),
    );
    let count = playlist.songs.len();
    let text = match crate::i18n::current() {
        Language::Korean => format!("⟵ {} — {count}곡  ({back_key}: 뒤로)", playlist.name),
        Language::Japanese => format!("⟵ {} — {count}曲  ({back_key}: 戻る)", playlist.name),
        _ => {
            let noun = if count == 1 { "track" } else { "tracks" };
            format!("⟵ {} — {count} {noun}  ({back_key}: back)", playlist.name)
        }
    };
    let w = buttons::text_width(&text).min(area.width);
    frame.render_widget(
        Paragraph::new(Line::from(text).style(app.theme.style(R::TextMuted))),
        area,
    );
    app.register_mouse_button(
        Rect {
            x: area.x,
            y: area.y,
            width: w,
            height: 1,
        },
        MouseTarget::PlaylistBack,
    );
}

pub fn render_playlist_create(frame: &mut Frame, app: &App, area: Rect) {
    let Some(name) = app.library_ui.create_input.as_ref() else {
        return;
    };
    let popup = centered_fixed(area, 56, 8);
    crate::ui::render_modal_background(frame, app, popup);

    let block = Block::default()
        .title(t!(
            " ♪ New playlist ",
            " ♪ 새 플레이리스트 ",
            " ♪ 新しいプレイリスト "
        ))
        .borders(Borders::ALL)
        .border_style(crate::ui::popup_style(app, R::Accent).add_modifier(Modifier::BOLD))
        .style(crate::ui::popup_style(app, R::TextPrimary));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
    ])
    .split(inner);

    let label = t!("  name: ", "  이름: ", "  名前: ");
    let cursor = app.library_ui.create_cursor.byte_index(name);
    let shown = crate::ui::text::editable_window(
        name,
        cursor,
        (rows[1].width as usize).saturating_sub(UnicodeWidthStr::width(label)),
    );
    let input = Line::from(vec![
        Span::styled(label, crate::ui::popup_style(app, R::TextMuted)),
        Span::styled(shown.before, crate::ui::popup_style(app, R::TextPrimary)),
        crate::ui::anim::caret_span(
            app,
            crate::ui::popup_style(app, R::Accent),
            crate::ui::popup_bg(app),
        ),
        Span::styled(shown.after, crate::ui::popup_style(app, R::TextPrimary)),
    ]);
    frame.render_widget(Paragraph::new(input), rows[1]);

    let segs = [
        buttons::Seg::button(
            MouseTarget::ConfirmPlaylistCreate,
            t!(" Create (Enter) ", " 만들기 (Enter) ", " 作成 (Enter) "),
        ),
        buttons::Seg::label("    "),
        buttons::Seg::button(
            MouseTarget::CancelPlaylistCreate,
            t!(" Cancel (Esc) ", " 취소 (Esc) ", " キャンセル (Esc) "),
        ),
    ];
    buttons::render_segments(
        frame,
        app,
        rows[3],
        &segs,
        crate::ui::popup_style(app, R::Accent).add_modifier(Modifier::BOLD),
        crate::ui::popup_style(app, R::Accent).add_modifier(Modifier::BOLD),
        Alignment::Center,
    );
    crate::ui::seal_popup_background(frame, app, popup);
    crate::ui::mark_art_rows_for_popup(frame, app, popup);
}

pub fn render_playlist_picker(frame: &mut Frame, app: &App, area: Rect) {
    let Some(picker) = app.playlist_picker.as_ref() else {
        return;
    };
    let playlists = app.playlists.list();
    let rows_total = playlists.len() + 1;
    let visible = rows_total.min(8);
    let h = (visible as u16 + 6).min(area.height);
    let popup = centered_fixed(area, 56, h);
    crate::ui::render_modal_background(frame, app, popup);

    let block = Block::default()
        .title(t!(
            " ♪ Add to playlist ",
            " ♪ 플레이리스트에 추가 ",
            " ♪ プレイリストに追加 "
        ))
        .borders(Borders::ALL)
        .border_style(crate::ui::popup_style(app, R::Accent).add_modifier(Modifier::BOLD))
        .style(crate::ui::popup_style(app, R::TextPrimary));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(1),
        Constraint::Length(1),
    ])
    .split(inner);

    let subject = if picker.songs.len() == 1 {
        app.display_title(&picker.songs[0]).into_owned()
    } else {
        match crate::i18n::current() {
            Language::Korean => format!("{}곡", picker.songs.len()),
            Language::Japanese => format!("{}曲", picker.songs.len()),
            _ => format!("{} tracks", picker.songs.len()),
        }
    };
    let subject = crate::ui::text::truncate_owned_to_width(
        format!(
            "{}{subject}",
            t!("  adding: ", "  추가할 곡: ", "  追加する曲: ")
        ),
        inner.width as usize,
    );
    frame.render_widget(
        Paragraph::new(Line::from(subject).style(crate::ui::popup_style(app, R::TextMuted))),
        rows[0],
    );

    if let Some(name) = picker.naming.as_ref() {
        let label = t!("  name: ", "  이름: ", "  名前: ");
        let cursor = picker.naming_cursor.byte_index(name);
        let shown = crate::ui::text::editable_window(
            name,
            cursor,
            (rows[1].width as usize).saturating_sub(UnicodeWidthStr::width(label)),
        );
        let input = Line::from(vec![
            Span::styled(label, crate::ui::popup_style(app, R::TextMuted)),
            Span::styled(shown.before, crate::ui::popup_style(app, R::TextPrimary)),
            crate::ui::anim::caret_span(
                app,
                crate::ui::popup_style(app, R::Accent),
                crate::ui::popup_bg(app),
            ),
            Span::styled(shown.after, crate::ui::popup_style(app, R::TextPrimary)),
        ]);
        frame.render_widget(Paragraph::new(input), rows[1]);

        let segs = [
            buttons::Seg::button(
                MouseTarget::ConfirmPickerCreate,
                t!(
                    " Create + add (Enter) ",
                    " 만들고 추가 (Enter) ",
                    " 作成して追加 (Enter) "
                ),
            ),
            buttons::Seg::label("    "),
            buttons::Seg::button(
                MouseTarget::CancelPickerCreate,
                t!(" Back (Esc) ", " 뒤로 (Esc) ", " 戻る (Esc) "),
            ),
        ];
        buttons::render_segments(
            frame,
            app,
            rows[2],
            &segs,
            crate::ui::popup_style(app, R::Accent).add_modifier(Modifier::BOLD),
            crate::ui::popup_style(app, R::Accent).add_modifier(Modifier::BOLD),
            Alignment::Center,
        );
    } else {
        let list_h = rows[1].height as usize;
        let start = picker.cursor.saturating_sub(list_h.saturating_sub(1));
        for (vis, i) in (start..rows_total).take(list_h).enumerate() {
            let y = rows[1].y + vis as u16;
            let selected = i == picker.cursor;
            let marker = if selected { "▶ " } else { "  " };
            let body = if i < playlists.len() {
                let p = &playlists[i];
                let count = p.songs.len();
                match crate::i18n::current() {
                    Language::Korean => format!("{marker}♪ {} — {count}곡", p.name),
                    Language::Japanese => format!("{marker}♪ {} — {count}曲", p.name),
                    _ => {
                        let noun = if count == 1 { "track" } else { "tracks" };
                        format!("{marker}♪ {} — {count} {noun}", p.name)
                    }
                }
            } else {
                format!(
                    "{marker}{}",
                    t!(
                        "＋ New playlist…",
                        "＋ 새 플레이리스트…",
                        "＋ 新しいプレイリスト…"
                    )
                )
            };
            let body = crate::ui::text::truncate_owned_to_width(body, rows[1].width as usize);
            let style = if selected {
                crate::ui::selection_highlight(app)
            } else {
                crate::ui::popup_style(app, R::TextPrimary)
            };
            let row = Rect {
                x: rows[1].x,
                y,
                width: rows[1].width,
                height: 1,
            };
            frame.render_widget(Paragraph::new(Line::from(body).style(style)), row);
            app.register_mouse_button(row, MouseTarget::PlaylistPickRow(i));
        }
        frame.render_widget(
            Paragraph::new(t!(
                "↑↓ move · Enter add · n new · Esc close",
                "↑↓ 이동 · Enter 추가 · n 새로 만들기 · Esc 닫기",
                "↑↓ 移動 · Enter 追加 · n 新規作成 · Esc 閉じる"
            ))
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::TextMuted)),
            rows[2],
        );
    }
    crate::ui::seal_popup_background(frame, app, popup);
    crate::ui::mark_art_rows_for_popup(frame, app, popup);
}

pub fn render_confirm_playlist_delete(frame: &mut Frame, app: &App, area: Rect) {
    let Some(key) = app.library_ui.confirm_playlist_delete.as_ref() else {
        return;
    };
    let (name, count) = app
        .playlists
        .find(key)
        .map(|p| (p.name.clone(), p.songs.len()))
        .unwrap_or_else(|| (key.clone(), 0));
    let popup = centered_fixed(area, 56, 9);
    crate::ui::render_modal_background(frame, app, popup);

    let block = Block::default()
        .title(t!(
            " ⚠ Delete playlist ",
            " ⚠ 플레이리스트 삭제 ",
            " ⚠ プレイリストの削除 "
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
        Language::Korean => format!("'{name}' ({count}곡) 플레이리스트를 삭제할까요?"),
        Language::Japanese => format!("プレイリスト '{name}' ({count}曲) を削除しますか?"),
        _ => {
            let noun = if count == 1 { "track" } else { "tracks" };
            format!("Delete \"{name}\" ({count} {noun})?")
        }
    };
    let prompt = crate::ui::text::truncate_owned_to_width(prompt, inner.width as usize);
    frame.render_widget(
        Paragraph::new(prompt)
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::TextPrimary)),
        rows[1],
    );
    frame.render_widget(
        Paragraph::new(t!(
            "The tracks themselves are not deleted.",
            "곡 자체는 삭제되지 않아요.",
            "曲そのものは削除されません。"
        ))
        .alignment(Alignment::Center)
        .style(crate::ui::popup_style(app, R::TextMuted)),
        rows[2],
    );

    let segs = [
        buttons::Seg::button(
            MouseTarget::ConfirmPlaylistDelete,
            t!(" Delete (Enter) ", " 삭제 (Enter) ", " 削除 (Enter) "),
        ),
        buttons::Seg::label("    "),
        buttons::Seg::button(
            MouseTarget::CancelPlaylistDelete,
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

pub fn render_confirm_delete(frame: &mut Frame, app: &App, area: Rect) {
    let count = app.library_ui.confirm_delete.as_ref().map_or(0, Vec::len);
    let popup = centered_fixed(area, 56, 9);
    crate::ui::render_modal_background(frame, app, popup);

    let block = Block::default()
        .title(t!(
            " ⚠ Delete downloaded files ",
            " ⚠ 다운로드한 파일 삭제 ",
            " ⚠ ダウンロードしたファイルの削除 "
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
        Language::Korean => format!("다운로드한 파일 {count}개를 디스크에서 삭제할까요?"),
        Language::Japanese => {
            format!("ダウンロードしたファイル {count}件をディスクから削除しますか?")
        }
        _ => {
            let noun = if count == 1 { "file" } else { "files" };
            format!("Delete {count} downloaded {noun} from disk?")
        }
    };
    frame.render_widget(
        Paragraph::new(prompt)
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::TextPrimary)),
        rows[1],
    );
    frame.render_widget(
        Paragraph::new(t!(
            "This permanently removes the actual files.",
            "실제 파일이 영구적으로 삭제됩니다.",
            "実際のファイルが完全に削除されます。"
        ))
        .alignment(Alignment::Center)
        .style(crate::ui::popup_style(app, R::TextMuted)),
        rows[2],
    );

    let segs = [
        buttons::Seg::button(
            MouseTarget::ConfirmDelete,
            t!(" Delete (Enter) ", " 삭제 (Enter) ", " 削除 (Enter) "),
        ),
        buttons::Seg::label("    "),
        buttons::Seg::button(
            MouseTarget::CancelDelete,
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

pub fn render_confirm_download(frame: &mut Frame, app: &App, area: Rect) {
    let count = app.library_ui.confirm_download.as_ref().map_or(0, Vec::len);
    let popup = centered_fixed(area, 56, 9);
    crate::ui::render_modal_background(frame, app, popup);

    let block = Block::default()
        .title(t!(
            " ⬇ Download songs ",
            " ⬇ 곡 다운로드 ",
            " ⬇ 曲のダウンロード "
        ))
        .borders(Borders::ALL)
        .border_style(crate::ui::popup_style(app, R::Accent).add_modifier(Modifier::BOLD))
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
        Language::Korean => format!("{count}곡을 다운로드할까요?"),
        Language::Japanese => format!("{count}曲をダウンロードしますか?"),
        _ => {
            let noun = if count == 1 { "song" } else { "songs" };
            format!("Download {count} {noun}?")
        }
    };
    frame.render_widget(
        Paragraph::new(prompt)
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::TextPrimary)),
        rows[1],
    );
    frame.render_widget(
        Paragraph::new(t!(
            "Already-downloaded tracks are skipped.",
            "이미 받은 곡은 제외됩니다.",
            "ダウンロード済みの曲はスキップされます。"
        ))
        .alignment(Alignment::Center)
        .style(crate::ui::popup_style(app, R::TextMuted)),
        rows[2],
    );

    let segs = [
        buttons::Seg::button(
            MouseTarget::ConfirmDownload,
            t!(
                " Download (Enter) ",
                " 다운로드 (Enter) ",
                " ダウンロード (Enter) "
            ),
        ),
        buttons::Seg::label("    "),
        buttons::Seg::button(
            MouseTarget::CancelDownload,
            t!(" Cancel (Esc) ", " 취소 (Esc) ", " キャンセル (Esc) "),
        ),
    ];
    buttons::render_segments(
        frame,
        app,
        rows[4],
        &segs,
        crate::ui::popup_style(app, R::Accent).add_modifier(Modifier::BOLD),
        crate::ui::popup_style(app, R::Accent).add_modifier(Modifier::BOLD),
        Alignment::Center,
    );
    crate::ui::seal_popup_background(frame, app, popup);
    crate::ui::mark_art_rows_for_popup(frame, app, popup);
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
