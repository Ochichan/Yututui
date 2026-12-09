use std::time::Instant;

use image::imageops::FilterType;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use ratatui_image::{Resize, StatefulImage};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::queue::Repeat;
use crate::remote::proto::{InstanceMode, TrackModel};
use crate::t;
use crate::theme::{ThemePreset, ThemeRole as R};
use crate::ui::marquee::col_window;
use crate::util::format;

use super::artwork::DeckArtwork;
use super::state::{ConnStatus, DeckState, LowerDrawer, ToastKind};

const UNICODE_BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const RETRO_BARS: [char; 8] = ['.', ':', '-', '=', '+', '*', '#', '@'];
const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeckHitTarget {
    Prev,
    PlayPause,
    Next,
    SeekBar,
    VolumeDown,
    VolumeUp,
    Shuffle,
    Repeat,
    Streaming,
    DrawerToggle,
    QueueItem { queue_index: usize, rev: u64 },
    StartDaemon,
    ResumeDaemon,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeckHitRegion {
    pub rect: Rect,
    pub target: DeckHitTarget,
}

#[derive(Debug, Default)]
pub struct DeckHitMap {
    regions: Vec<DeckHitRegion>,
    pub seekbar_rect: Option<Rect>,
    pub drawer_rect: Option<Rect>,
}

impl DeckHitMap {
    pub fn clear(&mut self) {
        self.regions.clear();
        self.seekbar_rect = None;
        self.drawer_rect = None;
    }

    fn push(&mut self, rect: Rect, target: DeckHitTarget) {
        if rect.width > 0 && rect.height > 0 {
            self.regions.push(DeckHitRegion { rect, target });
        }
    }

    pub fn hit_test(&self, col: u16, row: u16) -> Option<DeckHitRegion> {
        self.regions.iter().rev().copied().find(|region| {
            col >= region.rect.left()
                && col < region.rect.right()
                && row >= region.rect.top()
                && row < region.rect.bottom()
        })
    }
}

pub fn render(
    frame: &mut Frame,
    state: &DeckState,
    artwork: &mut DeckArtwork,
    hits: &mut DeckHitMap,
    now: Instant,
) {
    hits.clear();
    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }

    frame.render_widget(
        Block::default().style(
            Style::default()
                .fg(state.theme.color(R::TextPrimary))
                .bg(state.theme.color(R::Background)),
        ),
        area,
    );

    if area.height < 8 || area.width < 24 {
        render_strip(frame, state, hits, area, now);
        return;
    }

    let retro = state.theme.preset_enum() == ThemePreset::Retro;
    let border_type = if retro {
        BorderType::Plain
    } else {
        BorderType::Rounded
    };
    let card_block = Block::default()
        .borders(Borders::ALL)
        .border_type(border_type)
        .border_style(state.theme.style(R::BorderPrimary));
    let inner = card_block.inner(area);
    frame.render_widget(card_block, area);
    if inner.width < 4 || inner.height < 4 {
        return;
    }

    let pad_x = u16::from(inner.width >= 26);
    let content = Rect {
        x: inner.x.saturating_add(pad_x),
        y: inner.y,
        width: inner.width.saturating_sub(pad_x.saturating_mul(2)),
        height: inner.height,
    };
    if content.width == 0 || content.height == 0 {
        return;
    }

    render_header(frame, state, content, retro);
    let body = Rect {
        x: content.x,
        y: content.y.saturating_add(1),
        width: content.width,
        height: content.height.saturating_sub(1),
    };
    if body.height == 0 {
        return;
    }

    match &state.conn {
        ConnStatus::Offline { reason } => {
            render_offline_body(frame, state, hits, body, reason, now);
        }
        ConnStatus::Connecting | ConnStatus::StartingDaemon => {
            render_connecting_body(frame, state, body, now);
        }
        ConnStatus::Online { .. } => {
            render_online_body(frame, state, artwork, hits, body, now, retro);
        }
    }
}

fn render_strip(
    frame: &mut Frame,
    state: &DeckState,
    hits: &mut DeckHitMap,
    area: Rect,
    now: Instant,
) {
    let row = |offset: u16| Rect {
        x: area.x,
        y: area.y.saturating_add(offset),
        width: area.width,
        height: 1,
    };

    let (badge, badge_style) = status_badge(state);
    let title = match state.current_track() {
        Some(track) => format!("{} — {}", track_title(track), track_artist(track)),
        None => status_placeholder_text(state),
    };
    let badge_w = UnicodeWidthStr::width(badge) + 1;
    let title_avail = usize::from(area.width).saturating_sub(badge_w);
    let shown_title = marquee_or_fit(&title, title_avail, state.anim_frame, state.is_playing());
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(badge, badge_style),
            Span::raw(" "),
            Span::styled(
                shown_title,
                state
                    .theme
                    .style(R::TextPrimary)
                    .add_modifier(Modifier::BOLD),
            ),
        ])),
        row(0),
    );

    if area.height >= 2 {
        render_seek_row(frame, state, hits, row(1), now, false);
    }
    if area.height >= 3 {
        render_transport_row(frame, state, hits, row(2), false);
    }
    if area.height >= 4 {
        render_footer_row(frame, state, row(3), now);
    }
}

fn render_header(frame: &mut Frame, state: &DeckState, content: Rect, retro: bool) {
    let header_rect = Rect {
        x: content.x,
        y: content.y,
        width: content.width,
        height: 1,
    };
    let brand = if content.width >= 26 {
        if retro {
            "* YUTUTUI DECK"
        } else {
            "♪ YUTUTUI DECK"
        }
    } else if retro {
        "* YUTUTUI"
    } else {
        "♪ YUTUTUI"
    };
    let (badge, badge_style) = status_badge(state);
    let brand_w = UnicodeWidthStr::width(brand);
    let badge_w = UnicodeWidthStr::width(badge);
    let gap = usize::from(content.width)
        .saturating_sub(brand_w)
        .saturating_sub(badge_w);

    let line = Line::from(vec![
        Span::styled(
            brand,
            state.theme.style(R::Accent).add_modifier(Modifier::BOLD),
        ),
        Span::raw(" ".repeat(gap)),
        Span::styled(badge, badge_style),
    ]);
    frame.render_widget(Paragraph::new(line), header_rect);
}

fn render_connecting_body(frame: &mut Frame, state: &DeckState, body: Rect, now: Instant) {
    let spin = SPINNER[(state.anim_frame as usize) % SPINNER.len()];
    let headline = match state.conn {
        ConnStatus::StartingDaemon => t!(
            format!("{spin} Starting daemon…"),
            format!("{spin} 데몬 시작 중…"),
            format!("{spin} デーモン起動中…")
        ),
        _ => t!(
            format!("{spin} Connecting to ytt…"),
            format!("{spin} ytt 연결 중…"),
            format!("{spin} ytt に接続中…")
        ),
    };
    let mid_y = body.y.saturating_add(body.height / 3);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            headline,
            state.theme.style(R::Accent).add_modifier(Modifier::BOLD),
        )))
        .alignment(Alignment::Center),
        Rect::new(body.x, mid_y, body.width, 1),
    );
    if body.height >= 3 {
        let footer_y = body.bottom().saturating_sub(1);
        render_footer_row(
            frame,
            state,
            Rect::new(body.x, footer_y, body.width, 1),
            now,
        );
    }
}

fn render_offline_body(
    frame: &mut Frame,
    state: &DeckState,
    hits: &mut DeckHitMap,
    body: Rect,
    reason: &str,
    now: Instant,
) {
    let top_pad = u16::from(body.height >= 6);
    let title_y = body.y.saturating_add(top_pad);
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            t!("Player offline", "플레이어 대기 중", "プレーヤー待機中"),
            state
                .theme
                .style(R::TextPrimary)
                .add_modifier(Modifier::BOLD),
        )))
        .alignment(Alignment::Center),
        Rect::new(body.x, title_y, body.width, 1),
    );

    if body.height >= top_pad + 2 {
        let msg = truncate_cols(reason, usize::from(body.width));
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                msg,
                state.theme.style(R::TextMuted),
            )))
            .alignment(Alignment::Center),
            Rect::new(body.x, title_y.saturating_add(1), body.width, 1),
        );
    }

    let btn_y = title_y.saturating_add(3);
    if btn_y < body.bottom() {
        render_offline_buttons(frame, state, hits, Rect::new(body.x, btn_y, body.width, 1));
    }

    let footer_y = body.bottom().saturating_sub(1);
    if footer_y > btn_y {
        render_footer_row(
            frame,
            state,
            Rect::new(body.x, footer_y, body.width, 1),
            now,
        );
    }
}

fn render_offline_buttons(frame: &mut Frame, state: &DeckState, hits: &mut DeckHitMap, area: Rect) {
    let start_label = t!("[s] Start", "[s] 시작", "[s] 起動");
    let resume_label = t!("[r] Resume", "[r] 이어듣기", "[r] 再開");
    let quit_label = "[q]";
    let buttons = [
        (start_label, DeckHitTarget::StartDaemon, R::Accent),
        (resume_label, DeckHitTarget::ResumeDaemon, R::TextPrimary),
        (quit_label, DeckHitTarget::Quit, R::TextMuted),
    ];
    let total_w: usize = buttons
        .iter()
        .map(|(label, _, _)| UnicodeWidthStr::width(*label))
        .sum::<usize>()
        + 4;
    let mut x = area
        .x
        .saturating_add(area.width.saturating_sub(total_w as u16) / 2);
    for (label, target, role) in buttons {
        let w = UnicodeWidthStr::width(label) as u16;
        if x.saturating_add(w) > area.right() {
            break;
        }
        let rect = Rect::new(x, area.y, w, 1);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                label,
                state.theme.style(role).add_modifier(Modifier::BOLD),
            ))),
            rect,
        );
        hits.push(rect, target);
        x = x.saturating_add(w).saturating_add(2);
    }
}

fn render_online_body(
    frame: &mut Frame,
    state: &DeckState,
    artwork: &mut DeckArtwork,
    hits: &mut DeckHitMap,
    body: Rect,
    now: Instant,
    retro: bool,
) {
    // Always reserve 1 bottom row when an error/info toast is active so short cards surface feedback.
    let has_footer = body.height >= 7 || state.active_toast(now).is_some();
    let main_h = if has_footer {
        body.height.saturating_sub(1)
    } else {
        body.height
    };
    let footer_rect = Rect::new(body.x, body.bottom().saturating_sub(1), body.width, 1);

    let mut cursor_y = body.y;
    let main_bottom = body.y.saturating_add(main_h);

    // Subtle breathing line below header on taller panes.
    if main_h >= 10 {
        cursor_y = cursor_y.saturating_add(1);
    }

    // 1) Media row (thumbnail + title/artist/seekbar)
    let want_art = state.show_art && body.width >= 24 && main_h >= 6;
    let art_h: u16 = if !want_art {
        0
    } else if body.width >= 30 && main_h >= 9 {
        4
    } else {
        3
    };
    let media_h = art_h.max(3).min(main_bottom.saturating_sub(cursor_y));
    if media_h > 0 {
        let media_rect = Rect::new(body.x, cursor_y, body.width, media_h);
        render_media_block(frame, state, artwork, hits, media_rect, art_h, now, retro);
        cursor_y = cursor_y.saturating_add(media_h);
    }

    // 2) Visualizer block (signature vertical gradient bars)
    let remaining_after_media = main_bottom.saturating_sub(cursor_y);
    let show_viz_rows =
        (state.show_visualizer || state.viz_energy > 0.0) && remaining_after_media >= 4;
    if show_viz_rows {
        let has_drawer_room = state.drawer != LowerDrawer::Hidden && remaining_after_media >= 8;
        let viz_h: u16 = if has_drawer_room {
            3
        } else if remaining_after_media >= 6 {
            4
        } else {
            2
        };
        // 1 blank row above visualizer when vertical room permits.
        if remaining_after_media >= viz_h + 2 {
            cursor_y = cursor_y.saturating_add(1);
        }
        let viz_rect = Rect::new(body.x, cursor_y, body.width, viz_h);
        render_visualizer(frame, state, viz_rect, retro);
        cursor_y = cursor_y.saturating_add(viz_h);
    }

    // 3) Transport & controls strip
    if cursor_y < main_bottom {
        if main_bottom.saturating_sub(cursor_y) >= 2 && show_viz_rows {
            cursor_y = cursor_y.saturating_add(1);
        }
        if cursor_y < main_bottom {
            let transport_rect = Rect::new(body.x, cursor_y, body.width, 1);
            render_transport_row(frame, state, hits, transport_rect, retro);
            cursor_y = cursor_y.saturating_add(1);
        }
    }

    // 4) Tall Sidebar lower drawer (Up Next / Lyrics / Hidden)
    let drawer_avail = main_bottom.saturating_sub(cursor_y);
    if drawer_avail >= 3 && state.drawer != LowerDrawer::Hidden {
        let drawer_rect = Rect::new(
            body.x,
            cursor_y.saturating_add(1),
            body.width,
            drawer_avail - 1,
        );
        hits.drawer_rect = Some(drawer_rect);
        render_lower_drawer(frame, state, hits, drawer_rect, now, retro);
    }

    if has_footer {
        render_footer_row(frame, state, footer_rect, now);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_media_block(
    frame: &mut Frame,
    state: &DeckState,
    artwork: &mut DeckArtwork,
    hits: &mut DeckHitMap,
    area: Rect,
    art_h: u16,
    now: Instant,
    retro: bool,
) {
    let text_area = if art_h >= 3 {
        let art_w = art_h.saturating_mul(2).min(area.width / 3).max(6);
        let art_rect = Rect::new(area.x, area.y, art_w, art_h.min(area.height));
        if let Some(proto) = artwork.protocol_mut() {
            frame.render_stateful_widget(
                StatefulImage::new().resize(Resize::Scale(Some(FilterType::Lanczos3))),
                art_rect,
                proto,
            );
        } else {
            render_art_placeholder(frame, state, art_rect, retro);
        }
        let gap = 1_u16;
        let x = art_rect.right().saturating_add(gap);
        Rect::new(x, area.y, area.right().saturating_sub(x), area.height)
    } else {
        area
    };

    if text_area.width == 0 || text_area.height == 0 {
        return;
    }

    let Some(track) = state.current_track() else {
        let idle = t!("Nothing playing", "재생 중인 곡 없음", "再生中の曲なし");
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate_cols(idle, usize::from(text_area.width)),
                state.theme.style(R::TextMuted),
            ))),
            Rect::new(text_area.x, text_area.y, text_area.width, 1),
        );
        if text_area.height >= 2 {
            let hint = t!(
                "Start music in ytt or queue",
                "ytt에서 곡을 재생하세요",
                "ytt で曲を再生してください"
            );
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    truncate_cols(hint, usize::from(text_area.width)),
                    state.theme.style(R::TextSubtle),
                ))),
                Rect::new(text_area.x, text_area.y + 1, text_area.width, 1),
            );
        }
        return;
    };

    // Row 0: Title (+ favorite badge)
    let raw_title = track_title(track);
    let fav_suffix = if track.favorite {
        if retro { " *" } else { " ♥" }
    } else {
        ""
    };
    let fav_w = UnicodeWidthStr::width(fav_suffix);
    let title_avail = usize::from(text_area.width).saturating_sub(fav_w);
    let title_shown = marquee_or_fit(raw_title, title_avail, state.anim_frame, state.is_playing());
    let mut title_spans = vec![Span::styled(
        title_shown,
        state
            .theme
            .style(R::TextPrimary)
            .add_modifier(Modifier::BOLD),
    )];
    if !fav_suffix.is_empty() {
        title_spans.push(Span::styled(fav_suffix, state.theme.style(R::Accent)));
    }
    frame.render_widget(
        Paragraph::new(Line::from(title_spans)),
        Rect::new(text_area.x, text_area.y, text_area.width, 1),
    );

    // Row 1: Artist (or stream now playing)
    if text_area.height >= 2 {
        let subtitle = state
            .player
            .as_ref()
            .and_then(|p| p.stream_now_playing.as_deref())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| track_artist(track));
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate_cols(subtitle, usize::from(text_area.width)),
                state.theme.style(R::TextMuted),
            ))),
            Rect::new(text_area.x, text_area.y + 1, text_area.width, 1),
        );
    }

    // Row 2 (or bottom row of media block): Slim seek bar
    if text_area.height >= 3 {
        let seek_y = text_area.y.saturating_add(text_area.height.min(4) - 1);
        render_seek_row(
            frame,
            state,
            hits,
            Rect::new(text_area.x, seek_y, text_area.width, 1),
            now,
            retro,
        );
    }
}

fn render_art_placeholder(frame: &mut Frame, state: &DeckState, area: Rect, retro: bool) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(if retro {
            BorderType::Plain
        } else {
            BorderType::Rounded
        })
        .border_style(state.theme.style(R::BorderPrimary));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width > 0 && inner.height > 0 {
        let glyph = if retro { "#" } else { "♪" };
        let mid_y = inner.y.saturating_add(inner.height / 2);
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                glyph,
                state.theme.style(R::Accent).add_modifier(Modifier::BOLD),
            )))
            .alignment(Alignment::Center),
            Rect::new(inner.x, mid_y, inner.width, 1),
        );
    }
}

fn render_seek_row(
    frame: &mut Frame,
    state: &DeckState,
    hits: &mut DeckHitMap,
    area: Rect,
    now: Instant,
    retro: bool,
) {
    let is_live = state.current_track().is_some_and(|track| track.is_live);
    let elapsed_secs = state.elapsed_ms(now).map(|ms| ms as f64 / 1000.0);
    let dur_secs = state.duration_ms().map(|ms| ms as f64 / 1000.0);

    if is_live {
        let label = format!("{} · LIVE", format::time(elapsed_secs.unwrap_or(0.0)));
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate_cols(&label, usize::from(area.width)),
                state.theme.style(R::Accent),
            ))),
            area,
        );
        return;
    }

    let left = format::time(elapsed_secs.unwrap_or(0.0));
    let right = dur_secs
        .filter(|&d| d > 0.0)
        .map(format::time)
        .unwrap_or_else(|| "--:--".to_owned());
    let left_w = UnicodeWidthStr::width(left.as_str());
    let right_w = UnicodeWidthStr::width(right.as_str());
    let total_w = usize::from(area.width);

    if total_w < left_w + right_w + 5 {
        let compact = format!("{left}/{right}");
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate_cols(&compact, total_w),
                state.theme.style(R::TextMuted),
            ))),
            area,
        );
        return;
    }

    let bar_w = total_w - left_w - right_w - 2;
    let ratio = format::seekbar_ratio(elapsed_secs, dur_secs);
    let filled_cells = ((bar_w as f64) * ratio).round() as usize;
    let filled_cells = filled_cells.min(bar_w);
    let empty_cells = bar_w.saturating_sub(filled_cells);
    let (fill_ch, empty_ch) = if retro { ('=', '-') } else { ('━', '─') };

    let line = Line::from(vec![
        Span::styled(left, state.theme.style(R::TextMuted)),
        Span::raw(" "),
        Span::styled(
            fill_ch.to_string().repeat(filled_cells),
            state.theme.style(R::GaugeFilled),
        ),
        Span::styled(
            empty_ch.to_string().repeat(empty_cells),
            state.theme.style(R::GaugeEmpty),
        ),
        Span::raw(" "),
        Span::styled(right, state.theme.style(R::TextSubtle)),
    ]);
    frame.render_widget(Paragraph::new(line), area);

    let bar_rect = Rect::new(
        area.x.saturating_add(left_w as u16 + 1),
        area.y,
        bar_w as u16,
        1,
    );
    hits.seekbar_rect = Some(bar_rect);
    hits.push(bar_rect, DeckHitTarget::SeekBar);
}

fn render_visualizer(frame: &mut Frame, state: &DeckState, area: Rect, retro: bool) {
    if area.width < 4 || area.height == 0 {
        return;
    }
    let blocks = if retro { &RETRO_BARS } else { &UNICODE_BARS };
    let bar_w: u16 = if area.width >= 26 { 2 } else { 1 };
    let gap: u16 = 1;
    let stride = bar_w + gap;
    let count = ((area.width + gap) / stride).clamp(4, 16);
    let used_w = count * stride - gap;
    let start_x = area.x.saturating_add(area.width.saturating_sub(used_w) / 2);

    let bottom_color = state.theme.color(R::GaugeFilled);
    let top_color = state.theme.color(R::Accent);
    let idle_color = state.theme.color(R::GaugeEmpty);
    let f = state.anim_frame as f64;
    let energy = state.viz_energy.clamp(0.0, 1.0);
    let height = f64::from(area.height);

    let buf = frame.buffer_mut();
    for i in 0..count {
        let norm_pos = if count <= 1 {
            0.5
        } else {
            f64::from(i) / f64::from(count - 1)
        };
        // Organic center-weighted harmonic wave envelope.
        let center_bias = 0.72 + 0.28 * (std::f64::consts::PI * norm_pos).sin();
        let w1 = 0.5 + 0.5 * (f * 0.27 + f64::from(i) * 0.85).sin();
        let w2 = 0.5 + 0.5 * (f * 0.43 + f64::from(i) * 1.65 + 1.1).cos();
        let w3 = 0.5 + 0.5 * (f * 0.16 - f64::from(i) * 0.55 + 2.3).sin();
        let level = ((w1 * 0.48 + w2 * 0.34 + w3 * 0.18) * center_bias).clamp(0.08, 1.0);

        let scaled = (level * energy * height).max(0.14 * (1.0 - energy) + 0.18 * energy);
        let full_rows = (scaled.floor() as u16).min(area.height);
        let frac = scaled - f64::from(full_rows);

        let bx = start_x.saturating_add(i * stride);
        for row in 0..area.height {
            let y = area.bottom().saturating_sub(1).saturating_sub(row);
            let t = f64::from(row + 1) / f64::from(area.height.max(1));
            let color = if energy <= 0.01 {
                idle_color
            } else {
                lerp_color(bottom_color, top_color, t)
            };
            let ch = if row < full_rows {
                blocks[blocks.len() - 1]
            } else if row == full_rows && frac > 0.06 {
                let idx = (frac * (blocks.len() - 1) as f64).round() as usize;
                blocks[idx.min(blocks.len() - 1)]
            } else {
                continue;
            };
            for dx in 0..bar_w {
                put_fg(buf, bx.saturating_add(dx), y, ch, color);
            }
        }
    }
}

fn render_transport_row(
    frame: &mut Frame,
    state: &DeckState,
    hits: &mut DeckHitMap,
    area: Rect,
    retro: bool,
) {
    let Some(player) = state.player.as_ref() else {
        return;
    };
    let prev_lbl = if retro { "[<<]" } else { "⏮" };
    let pp_lbl = if player.paused || player.track.is_none() {
        if retro { "[>]" } else { "▶" }
    } else if retro {
        "[||]"
    } else {
        "⏸"
    };
    let next_lbl = if retro { "[>>]" } else { "⏭" };

    let mut x = area.x;
    emit_hit_label(
        frame,
        hits,
        area,
        &mut x,
        prev_lbl,
        state.theme.style(R::TextPrimary),
        DeckHitTarget::Prev,
    );
    x = x.saturating_add(2);
    emit_hit_label(
        frame,
        hits,
        area,
        &mut x,
        pp_lbl,
        state
            .theme
            .style(if state.is_playing() {
                R::Accent
            } else {
                R::TextPrimary
            })
            .add_modifier(Modifier::BOLD),
        DeckHitTarget::PlayPause,
    );
    x = x.saturating_add(2);
    emit_hit_label(
        frame,
        hits,
        area,
        &mut x,
        next_lbl,
        state.theme.style(R::TextPrimary),
        DeckHitTarget::Next,
    );
    x = x.saturating_add(2);

    // Volume group: `- 80% +`
    emit_hit_label(
        frame,
        hits,
        area,
        &mut x,
        "-",
        state.theme.style(R::TextMuted),
        DeckHitTarget::VolumeDown,
    );
    let vol_text = format!(" {}% ", player.volume.clamp(0, 100));
    let vol_w = UnicodeWidthStr::width(vol_text.as_str()) as u16;
    if x.saturating_add(vol_w) <= area.right() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                vol_text,
                state.theme.style(R::TextPrimary),
            ))),
            Rect::new(x, area.y, vol_w, 1),
        );
        x = x.saturating_add(vol_w);
    }
    emit_hit_label(
        frame,
        hits,
        area,
        &mut x,
        "+",
        state.theme.style(R::TextMuted),
        DeckHitTarget::VolumeUp,
    );

    // Right-aligned compact mode pills (Shuffle / Repeat / Autoplay)
    let shuf_lbl = if retro { "S" } else { "⇄" };
    let rep_lbl = match player.repeat {
        Repeat::Off => {
            if retro {
                "R"
            } else {
                "↻"
            }
        }
        Repeat::All => {
            if retro {
                "R*"
            } else {
                "↻"
            }
        }
        Repeat::One => {
            if retro {
                "R1"
            } else {
                "↻1"
            }
        }
    };
    let auto_lbl = if retro { "A" } else { "∞" };

    let modes = [
        (
            shuf_lbl,
            if player.shuffle {
                R::Accent
            } else {
                R::TextSubtle
            },
            DeckHitTarget::Shuffle,
        ),
        (
            rep_lbl,
            if player.repeat.is_on() {
                R::Accent
            } else {
                R::TextSubtle
            },
            DeckHitTarget::Repeat,
        ),
        (
            auto_lbl,
            if player.streaming {
                R::Accent
            } else {
                R::TextSubtle
            },
            DeckHitTarget::Streaming,
        ),
    ];
    let modes_w: u16 = modes
        .iter()
        .map(|(lbl, _, _)| UnicodeWidthStr::width(*lbl) as u16)
        .sum::<u16>()
        + 2;
    if area.right().saturating_sub(x) > modes_w {
        let mut rx = area.right().saturating_sub(modes_w);
        for (lbl, role, target) in modes {
            let w = UnicodeWidthStr::width(lbl) as u16;
            let rect = Rect::new(rx, area.y, w, 1);
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(lbl, state.theme.style(role)))),
                rect,
            );
            hits.push(rect, target);
            rx = rx.saturating_add(w + 1);
        }
    }
}

fn emit_hit_label(
    frame: &mut Frame,
    hits: &mut DeckHitMap,
    area: Rect,
    x: &mut u16,
    label: &str,
    style: Style,
    target: DeckHitTarget,
) {
    let w = UnicodeWidthStr::width(label) as u16;
    if x.saturating_add(w) > area.right() {
        return;
    }
    let rect = Rect::new(*x, area.y, w, 1);
    frame.render_widget(Paragraph::new(Line::from(Span::styled(label, style))), rect);
    hits.push(rect, target);
    *x = x.saturating_add(w);
}

fn render_lower_drawer(
    frame: &mut Frame,
    state: &DeckState,
    hits: &mut DeckHitMap,
    area: Rect,
    now: Instant,
    retro: bool,
) {
    if area.height < 2 {
        return;
    }
    let rule_ch = if retro { '-' } else { '─' };
    let upcoming = state.upcoming_tracks();
    let header_title = match state.drawer {
        LowerDrawer::UpNext => format!(
            "{} ({})",
            t!("Up Next", "다음 곡", "次の曲"),
            upcoming.len()
        ),
        LowerDrawer::Lyrics => t!("Lyrics", "가사", "歌詞").to_owned(),
        LowerDrawer::Hidden => return,
    };
    let tab_hint = "Tab";
    let title_w = UnicodeWidthStr::width(header_title.as_str());
    let hint_w = UnicodeWidthStr::width(tab_hint);
    let fill_w = usize::from(area.width)
        .saturating_sub(title_w)
        .saturating_sub(hint_w)
        .saturating_sub(4);

    let header_rect = Rect::new(area.x, area.y, area.width, 1);
    let header_line = Line::from(vec![
        Span::styled(
            format!("{rule_ch} {header_title} "),
            state.theme.style(R::TextMuted).add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            rule_ch.to_string().repeat(fill_w),
            state.theme.style(R::BorderPrimary),
        ),
        Span::styled(format!(" {tab_hint}"), state.theme.style(R::TextSubtle)),
    ]);
    frame.render_widget(Paragraph::new(header_line), header_rect);
    hits.push(header_rect, DeckHitTarget::DrawerToggle);

    let list_area = Rect::new(area.x, area.y + 1, area.width, area.height - 1);
    match state.drawer {
        LowerDrawer::UpNext => render_up_next_list(frame, state, hits, list_area, &upcoming),
        LowerDrawer::Lyrics => render_lyrics_preview(frame, state, list_area, now),
        LowerDrawer::Hidden => {}
    }
}

fn render_up_next_list(
    frame: &mut Frame,
    state: &DeckState,
    hits: &mut DeckHitMap,
    area: Rect,
    upcoming: &[(usize, &TrackModel)],
) {
    if upcoming.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                t!("Queue is empty", "다음 곡이 없습니다", "次の曲はありません"),
                state.theme.style(R::TextSubtle),
            ))),
            Rect::new(area.x, area.y, area.width, 1),
        );
        return;
    }

    let rev = state.queue.as_ref().map(|q| q.rev).unwrap_or(0);
    let visible = usize::from(area.height);
    let selected = state.up_next_cursor.min(upcoming.len() - 1);
    let mut start = state.up_next_scroll.min(selected);
    if selected >= start + visible {
        start = selected + 1 - visible;
    }

    for (row_idx, &(queue_index, track)) in upcoming.iter().skip(start).take(visible).enumerate() {
        let abs_idx = start + row_idx;
        let is_selected = abs_idx == selected;
        let prefix = if is_selected { "› " } else { "  " };
        let label = format!("{prefix}{} · {}", track_title(track), track_artist(track));
        let fitted = truncate_cols(&label, usize::from(area.width));
        let row_rect = Rect::new(area.x, area.y + row_idx as u16, area.width, 1);
        let style = if is_selected {
            Style::default()
                .fg(state.theme.color(R::SelectionFg))
                .bg(state.theme.color(R::SelectionBg))
                .add_modifier(Modifier::BOLD)
        } else {
            state.theme.style(R::TextMuted)
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(fitted, style))),
            row_rect,
        );
        hits.push(row_rect, DeckHitTarget::QueueItem { queue_index, rev });
    }
}

fn render_lyrics_preview(frame: &mut Frame, state: &DeckState, area: Rect, now: Instant) {
    let Some(active_idx) = state.active_lyric_index(now) else {
        let msg = if matches!(
            state.conn,
            ConnStatus::Online {
                owner_mode: InstanceMode::StandaloneTui
            }
        ) {
            t!(
                "Lyrics require daemon mode",
                "가사는 데몬 모드에서 지원",
                "歌詞はデーモンモード対応"
            )
        } else {
            t!("No synced lyrics", "동기화 가사 없음", "同期歌詞なし")
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate_cols(msg, usize::from(area.width)),
                state.theme.style(R::TextSubtle),
            ))),
            Rect::new(area.x, area.y, area.width, 1),
        );
        return;
    };

    let visible = usize::from(area.height);
    let half = visible / 2;
    let start = active_idx.saturating_sub(half);
    for (row_idx, line) in state.lyrics.iter().skip(start).take(visible).enumerate() {
        let abs_idx = start + row_idx;
        let style = if abs_idx == active_idx {
            state.theme.style(R::Accent).add_modifier(Modifier::BOLD)
        } else if abs_idx < active_idx {
            state.theme.style(R::TextSubtle)
        } else {
            state.theme.style(R::TextMuted)
        };
        let text = truncate_cols(&line.text, usize::from(area.width));
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(text, style))).alignment(Alignment::Center),
            Rect::new(area.x, area.y + row_idx as u16, area.width, 1),
        );
    }
}

fn render_footer_row(frame: &mut Frame, state: &DeckState, area: Rect, now: Instant) {
    if let Some(toast) = state.active_toast(now) {
        let role = match toast.kind {
            ToastKind::Info => R::Success,
            ToastKind::Error => R::Error,
        };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                truncate_cols(&toast.text, usize::from(area.width)),
                state.theme.style(role),
            )))
            .alignment(Alignment::Center),
            area,
        );
        return;
    }

    let footer = if area.width >= 26 {
        "terminal music · yututui"
    } else {
        "yututui deck"
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            footer,
            state.theme.style(R::TextSubtle),
        )))
        .alignment(Alignment::Center),
        area,
    );
}

fn status_badge(state: &DeckState) -> (&'static str, Style) {
    match &state.conn {
        ConnStatus::Connecting => ("◌ SYNC", state.theme.style(R::TextMuted)),
        ConnStatus::StartingDaemon => ("◌ START", state.theme.style(R::Accent)),
        ConnStatus::Offline { .. } => ("○ OFF", state.theme.style(R::Warning)),
        ConnStatus::Online { .. } => match state.player.as_ref() {
            Some(player) if player.track.is_some() && !player.paused => {
                if player.track.as_ref().is_some_and(|t| t.is_live) {
                    (
                        "● LIVE",
                        state.theme.style(R::Accent).add_modifier(Modifier::BOLD),
                    )
                } else {
                    (
                        "● PLAY",
                        state.theme.style(R::Success).add_modifier(Modifier::BOLD),
                    )
                }
            }
            Some(player) if player.track.is_some() => (
                "❚❚ PAUSE",
                state.theme.style(R::Warning).add_modifier(Modifier::BOLD),
            ),
            _ => ("○ IDLE", state.theme.style(R::TextMuted)),
        },
    }
}

fn status_placeholder_text(state: &DeckState) -> String {
    match &state.conn {
        ConnStatus::Connecting => t!("Connecting…", "연결 중…", "接続中…").to_owned(),
        ConnStatus::StartingDaemon => {
            t!("Starting daemon…", "데몬 시작 중…", "デーモン起動中…").to_owned()
        }
        ConnStatus::Offline { .. } => t!("Offline", "오프라인", "オフライン").to_owned(),
        ConnStatus::Online { .. } => t!("Idle", "대기 중", "待機中").to_owned(),
    }
}

fn track_title(track: &TrackModel) -> &str {
    track
        .display_title
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&track.title)
}

fn track_artist(track: &TrackModel) -> &str {
    track
        .display_artist
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&track.artist)
}

fn marquee_or_fit(text: &str, avail: usize, frame: u64, animate: bool) -> String {
    if avail == 0 {
        return String::new();
    }
    let width = UnicodeWidthStr::width(text);
    if width <= avail {
        return text.to_owned();
    }
    if !animate || avail <= 4 {
        return truncate_cols(text, avail);
    }
    let looped = format!("{text}   {text}   ");
    let period = width.saturating_add(3).max(1);
    let step = (frame / 4) as usize;
    let hold = 6usize;
    let offset = if step < hold {
        0
    } else {
        (step - hold) % period
    };
    col_window(&looped, offset, avail)
}

fn truncate_cols(text: &str, max_cols: usize) -> String {
    if max_cols == 0 {
        return String::new();
    }
    if UnicodeWidthStr::width(text) <= max_cols {
        return text.to_owned();
    }
    if max_cols == 1 {
        return "…".to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut cols = 0usize;
    let budget = max_cols - 1;
    for ch in text.chars() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if cols + w > budget {
            break;
        }
        out.push(ch);
        cols += w;
    }
    out.push('…');
    out
}

fn put_fg(buf: &mut Buffer, x: u16, y: u16, ch: char, fg: Color) {
    if let Some(cell) = buf.cell_mut((x, y)) {
        cell.set_char(ch);
        cell.fg = fg;
    }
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
        _ => (190, 160, 120),
    }
}

fn lerp_color(a: Color, b: Color, t: f64) -> Color {
    let t = t.clamp(0.0, 1.0);
    let (ar, ag, ab) = to_rgb(a);
    let (br, bg, bb) = to_rgb(b);
    let mix = |x: u8, y: u8| (f64::from(x) + (f64::from(y) - f64::from(x)) * t).round() as u8;
    Color::Rgb(mix(ar, br), mix(ag, bg), mix(ab, bb))
}
