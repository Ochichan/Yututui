use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::app::{App, MouseTarget, NowPlayingOverlayState, ScrollSurface};
use crate::keymap::{Action, KeyContext};
use crate::t;
use crate::theme::ThemeRole as R;
use crate::ui::buttons::{self, Seg};
use crate::ui::text::truncate_to_width;

pub fn render(frame: &mut Frame, app: &App, area: Rect) {
    let Some(overlay) = app.overlays.now_playing_overlay.as_ref() else {
        return;
    };

    let popup = centered_fixed(area, 58, 11);
    crate::ui::render_modal_background(frame, app, popup);

    let block = Block::default()
        .title(t!(
            " Now playing ",
            " 지금 듣는 노래 ",
            " いま流れている曲 "
        ))
        .borders(Borders::ALL)
        .border_style(crate::ui::popup_style(app, R::BorderFocused))
        .style(crate::ui::popup_style(app, R::TextPrimary));
    let inner = block.inner(popup);
    frame.render_widget(block, popup);

    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(inner);
    let width = inner.width.saturating_sub(2) as usize;

    frame.render_widget(
        Paragraph::new(truncate_to_width(&overlay.station_label, width))
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::TextMuted)),
        rows[0],
    );

    draw_body(frame, app, rows[2], &overlay.state, &overlay.raw_title);

    let retro = app.retro_mode();
    let fav_key =
        app.keymap
            .label_for_display(KeyContext::NowPlaying, Action::NowPlayingFavorite, retro);
    let ask_key =
        app.keymap
            .label_for_display(KeyContext::NowPlaying, Action::NowPlayingAskAi, retro);
    let fav_label = if overlay.resolving {
        t!("Saving…", "저장 중…", "保存中…").to_owned()
    } else if app.now_playing_is_favorited() {
        format!("{} ({fav_key})", t!("♥ Saved", "♥ 저장됨", "♥ 保存済み"))
    } else {
        format!(
            "{} ({fav_key})",
            t!("♡ Favorite", "♡ 즐겨찾기", "♡ お気に入り")
        )
    };
    let ask_label = format!(
        "{} ({ask_key})",
        t!("Tell me more", "더 알아보기", "もっと詳しく")
    );
    let mut segs: Vec<Seg> = Vec::with_capacity(5);
    if app.now_playing_can_favorite() {
        segs.push(Seg::button(MouseTarget::NowPlayingFavorite, &fav_label));
        segs.push(Seg::label("   "));
    }
    if app.now_playing_can_ask() {
        segs.push(Seg::button(MouseTarget::NowPlayingAskAi, &ask_label));
        segs.push(Seg::label("   "));
    }
    segs.push(Seg::button(
        MouseTarget::CloseNowPlaying,
        t!("Close", "닫기", "閉じる"),
    ));
    buttons::render_segments(
        frame,
        app,
        rows[4],
        &segs,
        crate::ui::confirm_button_style(app),
        crate::ui::confirm_gap_style(app),
        Alignment::Center,
    );

    let close_key =
        app.keymap
            .label_for_display(KeyContext::Player, Action::IdentifyNowPlaying, retro);
    let hint = match crate::i18n::current() {
        crate::i18n::Language::Korean => format!("{close_key} / Esc 닫기"),
        crate::i18n::Language::Japanese => format!("{close_key} / Esc で閉じる"),
        _ => format!("{close_key} / Esc to close"),
    };
    frame.render_widget(
        Paragraph::new(Line::from(hint))
            .alignment(Alignment::Center)
            .style(crate::ui::popup_style(app, R::TextMuted)),
        rows[5],
    );

    crate::ui::seal_popup_background(frame, app, popup);
    crate::ui::mark_art_rows_for_popup(frame, app, popup);
}

fn draw_body(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    state: &NowPlayingOverlayState,
    raw_title: &str,
) {
    let width = area.width.saturating_sub(2) as usize;
    let primary = crate::ui::popup_style(app, R::HelpAction).add_modifier(Modifier::BOLD);
    let muted = crate::ui::popup_style(app, R::TextMuted);

    let lines: Vec<Line> = match state {
        NowPlayingOverlayState::Playing { artist, title } => {
            let headline = match artist {
                Some(artist) => format!("{title} — {artist}"),
                None => title.clone(),
            };
            vec![Line::from(Span::styled(
                crate::ui::anim::selected_marquee(
                    app,
                    ScrollSurface::NowPlaying,
                    0,
                    &headline,
                    width,
                ),
                primary,
            ))]
        }
        NowPlayingOverlayState::StationContent => vec![
            Line::from(Span::styled(
                t!(
                    "Sounds like station content (ad / jingle), not a song.",
                    "광고나 방송국 징글 같아요 — 노래가 아니에요",
                    "広告や局のジングルのようです — 曲ではありません"
                ),
                primary,
            )),
            Line::from(""),
            Line::from(Span::styled(truncate_to_width(raw_title, width), muted)),
        ],
        NowPlayingOverlayState::NoMetadata => vec![
            Line::from(Span::styled(
                t!(
                    "This station doesn't expose song info.",
                    "이 방송국은 곡 정보를 제공하지 않아요",
                    "この放送局は曲情報を提供していません"
                ),
                primary,
            )),
            Line::from(""),
            Line::from(Span::styled(
                t!(
                    "(no usable stream title right now)",
                    "(지금은 쓸 만한 스트림 제목이 없어요)",
                    "(現在利用できるストリームタイトルがありません)"
                ),
                muted,
            )),
        ],
    };
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Center), area);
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
