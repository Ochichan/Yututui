//! Status-line segment assembly: builds the transport status line as `(target, text)`
//! parts, one helper per control cluster (queue position, rating, shuffle/repeat or the
//! live-radio transport, EQ, streaming mode, download tag). Split from `control_box.rs`
//! so each control's beginner/compact labelling reads on its own; the push order is the
//! render order and must not change — every later segment's hit rect depends on it.

use std::fmt::Write as _;
use std::ops::Deref;
use std::time::Instant;

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::{Alignment, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols;
use unicode_width::UnicodeWidthStr;

use super::beginner::{
    StatusLabelTier, control_label as beginner_control_label, pad_display_state,
};
use super::status_glyphs::*;
use super::{StatusLinePart, StatusLineParts};
use crate::app::{App, DownloadState, MouseTarget};
use crate::keymap::{Action, KeyContext};
use crate::queue::Repeat;
use crate::t;
use crate::theme::ThemeRole as R;
use crate::ui::buttons;
use crate::ui::text::{
    StackStr, paragraph_line_offset, paragraph_truncated_width, write_paragraph_text,
};

/// Status-line text segment that keeps short dynamic labels (`1/12`, `s:🔀`, `EQ:Flat`, etc.)
/// inline on the stack with zero heap allocation per frame.
pub(in crate::ui) enum PartText {
    Borrowed(&'static str),
    Inline(StackStr<32>),
    Owned(String),
}

impl PartText {
    pub(super) fn as_str(&self) -> &str {
        match self {
            Self::Borrowed(s) => s,
            Self::Inline(s) => s.as_str(),
            Self::Owned(s) => s.as_str(),
        }
    }
}

impl Deref for PartText {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for PartText {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq<str> for PartText {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for PartText {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl std::fmt::Debug for PartText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(self.as_str(), f)
    }
}

/// Direct centered render of the non-animated, non-marquee title row (zero `format!` / `Paragraph`).
pub(super) fn render_plain_title_row(frame: &mut Frame, app: &App, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let style = app.theme.style(R::TextPrimary).add_modifier(Modifier::BOLD);
    let buf = frame.buffer_mut();
    match app.queue.current() {
        Some(s) => {
            let title = app.display_title(s);
            let artist = app.display_artist(s);
            let heart = if app.library.is_favorite(&s.video_id) {
                "♥ "
            } else {
                ""
            };
            let chapter = app.current_chapter_name();
            let mut total = UnicodeWidthStr::width(heart)
                + UnicodeWidthStr::width(title.as_ref())
                + UnicodeWidthStr::width(" — ")
                + UnicodeWidthStr::width(artist.as_ref());
            if let Some(ch) = chapter {
                total += UnicodeWidthStr::width(" · ") + UnicodeWidthStr::width(ch);
            }
            let pieces: [&str; 6] = [
                heart,
                title.as_ref(),
                " — ",
                artist.as_ref(),
                if chapter.is_some() { " · " } else { "" },
                chapter.unwrap_or(""),
            ];
            let total_u16 = total.min(usize::from(u16::MAX)) as u16;
            let fitted = if total_u16 <= area.width {
                total_u16
            } else {
                paragraph_truncated_width(pieces, area.width)
            };
            let mut x = area.x + paragraph_line_offset(fitted, area.width, Alignment::Center);
            for piece in pieces {
                if piece.is_empty() {
                    continue;
                }
                let (next_x, truncated) =
                    write_paragraph_text(buf, x, area.y, area.right(), piece, style);
                x = next_x;
                if truncated {
                    break;
                }
            }
        }
        None => {
            let mut key = StackStr::<24>::new();
            app.keymap.write_label_for_display(
                KeyContext::Player,
                Action::OpenSearch,
                app.retro_mode(),
                &mut key,
            );
            let (prefix, suffix) = match crate::i18n::current() {
                crate::i18n::Language::Korean => ("재생 중인 곡 없음 — ", " 를 눌러 검색"),
                crate::i18n::Language::Japanese => ("再生中の曲なし — ", " を押して検索"),
                _ => ("Nothing playing — press ", " to search"),
            };
            let pieces = [prefix, key.as_str(), suffix];
            let total = UnicodeWidthStr::width(prefix)
                + UnicodeWidthStr::width(key.as_str())
                + UnicodeWidthStr::width(suffix);
            let total_u16 = total.min(usize::from(u16::MAX)) as u16;
            let fitted = if total_u16 <= area.width {
                total_u16
            } else {
                paragraph_truncated_width(pieces, area.width)
            };
            let mut x = area.x + paragraph_line_offset(fitted, area.width, Alignment::Center);
            for piece in pieces {
                let (next_x, truncated) =
                    write_paragraph_text(buf, x, area.y, area.right(), piece, style);
                x = next_x;
                if truncated {
                    break;
                }
            }
        }
    }
}

/// Bit-identical zero-allocation replacement for `ratatui::widgets::Gauge` on the seekbar row.
/// Avoids ratatui's unconditional `format!("{}%", ...)` default-label allocation on every draw.
pub(super) fn render_seekbar_gauge(
    buf: &mut Buffer,
    area: Rect,
    ratio: f64,
    gauge_style: Style,
    label: &str,
    label_style: Style,
) -> u16 {
    let label_width = u16::try_from(UnicodeWidthStr::width(label)).unwrap_or(area.width);
    if area.is_empty() {
        return label_width;
    }
    let ratio = ratio.clamp(0.0, 1.0);
    buf.set_style(area, gauge_style);
    let clamped_label_width = area.width.min(label_width);
    let label_col = area.left() + (area.width - clamped_label_width) / 2;
    let label_row = area.top() + area.height / 2;
    let filled_width = f64::from(area.width) * ratio;
    let end = area.left() + filled_width.round() as u16;
    let fg = gauge_style.fg.unwrap_or(Color::Reset);
    let bg = gauge_style.bg.unwrap_or(Color::Reset);
    for y in area.top()..area.bottom() {
        for x in area.left()..end {
            if x < label_col || x > label_col + clamped_label_width || y != label_row {
                buf[(x, y)]
                    .set_symbol(symbols::block::FULL)
                    .set_fg(fg)
                    .set_bg(bg);
            } else {
                buf[(x, y)].set_symbol(" ").set_fg(bg).set_bg(fg);
            }
        }
    }
    buf.set_stringn(
        label_col,
        label_row,
        label,
        usize::from(clamped_label_width),
        label_style,
    );
    label_width
}

pub(super) fn status_line_parts_with_labels_reusing(
    app: &App,
    gap: &'static str,
    minimal: bool,
    animated: bool,
    labels: StatusLabelTier,
    mut parts: StatusLineParts,
) -> StatusLineParts {
    let retro = app.retro_mode();
    parts.clear();
    if (!minimal || !labels.beginner())
        && animated
        && let Some(spin) = crate::ui::anim::spinner_prefix(app)
    {
        let mut buf = StackStr::<32>::new();
        buf.push_str(spin);
        buf.push_str(" ");
        parts.push((None, PartText::Inline(buf)));
    }
    push_playback_state(&mut parts, app, labels, minimal, retro);
    push_queue_position(&mut parts, app, labels, gap, retro);
    push_rating(&mut parts, app, labels, gap, retro);
    push_why_gem(&mut parts, app, labels, gap, retro);
    if app.current_is_radio_stream() {
        push_live_transport(&mut parts, app, labels, gap, retro);
    } else {
        push_shuffle_repeat(&mut parts, app, labels, gap, retro);
    }
    if !minimal && (app.playback.speed - 1.0).abs() > f64::EPSILON {
        let mut buf = StackStr::<32>::new();
        let _ = write!(buf, "{gap}{:.1}x", app.playback.speed);
        parts.push((None, PartText::Inline(buf)));
    }
    if !minimal && let Some(fade) = app.crossfade_chip() {
        let mut buf = StackStr::<32>::new();
        let _ = write!(buf, "{gap}xfade {fade}");
        parts.push((None, PartText::Inline(buf)));
    }
    push_eq(&mut parts, app, labels, gap, retro);
    if !minimal
        && animated
        && let Some(mut bars) = crate::ui::anim::eq_bars(app)
    {
        bars.insert_str(0, gap);
        parts.push((None, PartText::Owned(bars)));
    }
    push_streaming_mode(&mut parts, app, labels, gap, retro);
    push_taste_counts(&mut parts, app, labels, gap, minimal, retro);
    push_download_tag(&mut parts, app, gap, minimal);
    push_chapter_tag(&mut parts, app, gap, minimal);
    push_sleep_timer(&mut parts, app, gap, minimal);
    push_ab_loop_tag(&mut parts, app, gap, minimal);

    parts
}

/// Per-track provenance for the current queue item.
fn push_why_gem(
    parts: &mut StatusLineParts,
    app: &App,
    labels: StatusLabelTier,
    gap: &'static str,
    retro: bool,
) {
    let Some(song) = app.queue.current() else {
        return;
    };
    if app.why_gem_for(&song.video_id).is_none() {
        return;
    }

    parts.push((None, PartText::Borrowed(gap)));
    let text = if labels.beginner() {
        PartText::Owned(beginner_control_label(
            app,
            labels,
            KeyContext::Global,
            Action::WhyAi,
            if retro {
                "Why"
            } else {
                crate::i18n::why_gem::title()
            },
            None,
        ))
    } else {
        PartText::Borrowed("WHY?")
    };
    parts.push((Some(MouseTarget::Global(Action::WhyAi)), text));
}

fn push_playback_state(
    parts: &mut StatusLineParts,
    app: &App,
    labels: StatusLabelTier,
    minimal: bool,
    retro: bool,
) {
    if !(minimal && labels.beginner()) {
        let idle = app.queue.current().is_none();
        let state = match (minimal, app.playback.paused, labels.beginner() && retro) {
            (true, _, _) if idle => "■",
            (false, _, true) if idle => "■ stopped",
            (false, _, false) if idle => t!("■ stopped", "■ 정지", "■ 停止中"),
            (true, true, _) => "‖",
            (true, false, _) => "▸",
            (false, true, true) => "‖ paused",
            (false, false, true) => "▸ playing",
            (false, true, false) => t!("‖ paused", "‖ 일시정지", "‖ 一時停止"),
            (false, false, false) => t!("▸ playing", "▸ 재생 중", "▸ 再生中"),
        };
        parts.push((None, PartText::Borrowed(state)));
    }
}

fn push_queue_position(
    parts: &mut StatusLineParts,
    app: &App,
    labels: StatusLabelTier,
    gap: &'static str,
    retro: bool,
) {
    if !app.queue.is_empty() {
        let (pos, _) = app.queue.position();
        parts.push((None, PartText::Borrowed(gap)));
        let text = if labels.beginner() {
            let value = format!("{pos}/{}", app.queue.len());
            PartText::Owned(beginner_control_label(
                app,
                labels,
                KeyContext::Player,
                Action::OpenQueue,
                if retro {
                    "Queue"
                } else {
                    t!("Queue", "대기열", "キュー")
                },
                Some(value),
            ))
        } else {
            let mut buf = StackStr::<32>::new();
            let _ = write!(buf, "{pos}/{}", app.queue.len());
            PartText::Inline(buf)
        };
        parts.push((Some(MouseTarget::QueuePos), text));
    }
}

fn push_rating(
    parts: &mut StatusLineParts,
    app: &App,
    labels: StatusLabelTier,
    gap: &'static str,
    retro: bool,
) {
    if let Some(cur) = app.queue.current() {
        let liked = app.library.is_favorite(&cur.video_id);
        let disliked = app.signals.is_disliked(&cur.video_id);
        parts.push((None, PartText::Borrowed(gap)));
        let text = if labels.beginner() {
            let (state, states) = if retro {
                (
                    if liked {
                        "Like"
                    } else if disliked {
                        "Dislike"
                    } else {
                        "None"
                    },
                    ["Like", "Dislike", "None"],
                )
            } else {
                (
                    if liked {
                        t!("Like", "좋아요", "高く評価")
                    } else if disliked {
                        t!("Dislike", "싫어요", "低く評価")
                    } else {
                        t!("None", "없음", "なし")
                    },
                    [
                        t!("Like", "좋아요", "高く評価"),
                        t!("Dislike", "싫어요", "低く評価"),
                        t!("None", "없음", "なし"),
                    ],
                )
            };
            PartText::Owned(beginner_control_label(
                app,
                labels,
                KeyContext::Player,
                Action::CycleRating,
                if retro {
                    "Rating"
                } else {
                    t!("Rating", "평가", "評価")
                },
                Some(pad_display_state(state, &states)),
            ))
        } else {
            PartText::Borrowed(rating_glyph(liked, disliked, retro))
        };
        parts.push((Some(MouseTarget::Player(Action::CycleRating)), text));
    }
}

fn push_live_transport(
    parts: &mut StatusLineParts,
    app: &App,
    labels: StatusLabelTier,
    gap: &'static str,
    retro: bool,
) {
    parts.push((None, PartText::Borrowed(gap)));
    let live = if labels.beginner() {
        let synced = app.radio_live_synced();
        let (state, states) = if retro {
            (
                match synced {
                    Some(true) => "Synced",
                    Some(false) => "Behind",
                    None => "Unknown",
                },
                ["Synced", "Behind", "Unknown"],
            )
        } else {
            (
                match synced {
                    Some(true) => t!("Synced", "동기화", "同期済み"),
                    Some(false) => t!("Behind", "뒤처짐", "遅延"),
                    None => t!("Unknown", "알 수 없음", "不明"),
                },
                [
                    t!("Synced", "동기화", "同期済み"),
                    t!("Behind", "뒤처짐", "遅延"),
                    t!("Unknown", "알 수 없음", "不明"),
                ],
            )
        };
        PartText::Owned(beginner_control_label(
            app,
            labels,
            KeyContext::Player,
            Action::ToggleShuffle,
            if retro {
                "Live"
            } else {
                t!("Live", "라이브", "ライブ")
            },
            Some(pad_display_state(state, &states)),
        ))
    } else {
        let mut buf = StackStr::<32>::new();
        buf.push_str("LIVE:");
        buf.push_str(live_sync_glyph(app.radio_live_synced(), retro));
        PartText::Inline(buf)
    };
    parts.push((Some(MouseTarget::Player(Action::ToggleShuffle)), live));
    parts.push((None, PartText::Borrowed(gap)));
    let resync = if labels.beginner() {
        PartText::Owned(beginner_control_label(
            app,
            labels,
            KeyContext::Player,
            Action::CycleRepeat,
            if retro {
                "Resync"
            } else {
                t!("Resync", "다시 동기화", "再同期")
            },
            None,
        ))
    } else {
        let mut buf = StackStr::<32>::new();
        buf.push_str("SYNC:");
        buf.push_str(resync_glyph(retro));
        PartText::Inline(buf)
    };
    parts.push((Some(MouseTarget::Player(Action::CycleRepeat)), resync));
    parts.push((None, PartText::Borrowed(gap)));
    let identify = if labels.beginner() {
        PartText::Owned(beginner_control_label(
            app,
            labels,
            KeyContext::Player,
            Action::IdentifyNowPlaying,
            if retro {
                "Identify"
            } else {
                t!("Identify", "곡 찾기", "曲を特定")
            },
            None,
        ))
    } else {
        PartText::Borrowed(t!("ID?", "지듣노", "この曲?"))
    };
    parts.push((
        Some(MouseTarget::Player(Action::IdentifyNowPlaying)),
        identify,
    ));
    if app.recorder.is_recording() {
        parts.push((None, PartText::Borrowed(gap)));
        let recordings = if labels.beginner() {
            PartText::Owned(beginner_control_label(
                app,
                labels,
                KeyContext::Player,
                Action::ToggleRecordings,
                if retro {
                    "Recordings"
                } else {
                    t!("Recordings", "녹음 목록", "録音一覧")
                },
                None,
            ))
        } else {
            PartText::Borrowed(t!("REC", "녹음", "録音"))
        };
        parts.push((
            Some(MouseTarget::Player(Action::ToggleRecordings)),
            recordings,
        ));
    }
}

fn push_shuffle_repeat(
    parts: &mut StatusLineParts,
    app: &App,
    labels: StatusLabelTier,
    gap: &'static str,
    retro: bool,
) {
    parts.push((None, PartText::Borrowed(gap)));
    let shuffle = if labels.beginner() {
        let (state, states) = if retro {
            (if app.queue.shuffle { "On" } else { "Off" }, ["On", "Off"])
        } else {
            (
                if app.queue.shuffle {
                    t!("On", "켬", "オン")
                } else {
                    t!("Off", "끔", "オフ")
                },
                [t!("On", "켬", "オン"), t!("Off", "끔", "オフ")],
            )
        };
        PartText::Owned(beginner_control_label(
            app,
            labels,
            KeyContext::Player,
            Action::ToggleShuffle,
            if retro {
                "Shuffle"
            } else {
                t!("Shuffle", "셔플", "シャッフル")
            },
            Some(pad_display_state(state, &states)),
        ))
    } else {
        let mut buf = StackStr::<32>::new();
        write_player_action_key_label(app, Action::ToggleShuffle, retro, &mut buf);
        buf.push_str(":");
        buf.push_str(shuffle_glyph(app.queue.shuffle, retro));
        PartText::Inline(buf)
    };
    parts.push((Some(MouseTarget::Player(Action::ToggleShuffle)), shuffle));
    parts.push((None, PartText::Borrowed(gap)));
    let repeat = if labels.beginner() {
        let (state, states) = if retro {
            (
                match app.queue.repeat {
                    Repeat::Off => "Off",
                    Repeat::All => "All",
                    Repeat::One => "One",
                },
                ["Off", "All", "One"],
            )
        } else {
            (
                match app.queue.repeat {
                    Repeat::Off => t!("Off", "끔", "オフ"),
                    Repeat::All => t!("All", "전체", "すべて"),
                    Repeat::One => t!("One", "한 곡", "1曲"),
                },
                [
                    t!("Off", "끔", "オフ"),
                    t!("All", "전체", "すべて"),
                    t!("One", "한 곡", "1曲"),
                ],
            )
        };
        PartText::Owned(beginner_control_label(
            app,
            labels,
            KeyContext::Player,
            Action::CycleRepeat,
            if retro {
                "Repeat"
            } else {
                t!("Repeat", "반복", "リピート")
            },
            Some(pad_display_state(state, &states)),
        ))
    } else {
        let mut buf = StackStr::<32>::new();
        write_player_action_key_label(app, Action::CycleRepeat, retro, &mut buf);
        buf.push_str(":");
        buf.push_str(repeat_glyph(app.queue.repeat, retro));
        PartText::Inline(buf)
    };
    parts.push((Some(MouseTarget::Player(Action::CycleRepeat)), repeat));
}

fn push_eq(
    parts: &mut StatusLineParts,
    app: &App,
    labels: StatusLabelTier,
    gap: &'static str,
    retro: bool,
) {
    parts.push((None, PartText::Borrowed(gap)));
    let eq = if labels.beginner() {
        PartText::Owned(beginner_control_label(
            app,
            labels,
            KeyContext::Player,
            Action::CycleEq,
            if retro {
                "Equalizer"
            } else {
                t!("Equalizer", "이퀄라이저", "イコライザー")
            },
            Some(pad_display_state(
                app.audio.preset.label(),
                &["Flat", "Bass", "Treble", "Vocal", "Rock", "Jazz", "Custom"],
            )),
        ))
    } else {
        let mut buf = StackStr::<32>::new();
        buf.push_str("EQ:");
        buf.push_str(app.audio.preset.label());
        PartText::Inline(buf)
    };
    parts.push((Some(MouseTarget::EqMenu), eq));
}

fn push_streaming_mode(
    parts: &mut StatusLineParts,
    app: &App,
    labels: StatusLabelTier,
    gap: &'static str,
    retro: bool,
) {
    if app.streaming_active() {
        parts.push((None, PartText::Borrowed(gap)));
        let streaming = if labels.beginner() {
            let states = if retro {
                ["Focused", "Balanced", "Discovery"]
            } else {
                crate::streaming::StreamingMode::CYCLE.map(|mode| mode.label())
            };
            let mode = if retro {
                match app.config.streaming.mode {
                    crate::streaming::StreamingMode::Focused => "Focused",
                    crate::streaming::StreamingMode::Balanced => "Balanced",
                    crate::streaming::StreamingMode::Discovery => "Discovery",
                }
            } else {
                app.config.streaming.mode.label()
            };
            PartText::Owned(beginner_control_label(
                app,
                labels,
                KeyContext::Global,
                Action::ToggleStreaming,
                if retro {
                    "Streaming autoplay"
                } else {
                    t!(
                        "Streaming autoplay",
                        "스트리밍 자동재생",
                        "ストリーミング自動再生"
                    )
                },
                Some(format!(
                    "{} · {}",
                    if retro {
                        "On"
                    } else {
                        t!("On", "켬", "オン")
                    },
                    pad_display_state(mode, &states)
                )),
            ))
        } else {
            let label = app.config.streaming.mode.label();
            let mut buf = StackStr::<32>::new();
            buf.push_str("streaming:");
            for ch in label.chars() {
                for lc in ch.to_lowercase() {
                    let _ = buf.write_char(lc);
                }
            }
            PartText::Inline(buf)
        };
        parts.push((Some(MouseTarget::StreamingMenu), streaming));
    } else if app.local_dedicated_mode && app.autoplay_streaming {
        parts.push((None, PartText::Borrowed(gap)));
        let streaming = if labels.beginner() {
            PartText::Owned(beginner_control_label(
                app,
                labels,
                KeyContext::Global,
                Action::ToggleStreaming,
                if retro {
                    "Streaming autoplay"
                } else {
                    t!(
                        "Streaming autoplay",
                        "스트리밍 자동재생",
                        "ストリーミング自動再生"
                    )
                },
                Some(if retro {
                    "Off (saved On)".to_owned()
                } else {
                    t!("Off (saved On)", "끔 (저장: 켬)", "オフ (保存: オン)").to_owned()
                }),
            ))
        } else {
            PartText::Borrowed("streaming:off(saved:on)")
        };
        parts.push((Some(MouseTarget::StreamingMenu), streaming));
    }
}

fn push_taste_counts(
    parts: &mut StatusLineParts,
    app: &App,
    labels: StatusLabelTier,
    gap: &'static str,
    minimal: bool,
    retro: bool,
) {
    let counts = app.streaming.taste.counts();
    if !app.streaming_active() || (minimal && counts.is_empty()) {
        return;
    }
    parts.push((None, PartText::Borrowed(gap)));
    let text = if labels.beginner() {
        PartText::Owned(beginner_control_label(
            app,
            labels,
            KeyContext::Station,
            Action::OpenStationCard,
            if retro {
                "Bans & seeds"
            } else {
                t!("Bans & seeds", "차단 & 시드", "禁止 & シード")
            },
            Some(format!("{} · {}", counts.banned, counts.seeds)),
        ))
    } else {
        let mut buf = StackStr::<32>::new();
        let _ = write!(buf, "banned {} · seeds {}", counts.banned, counts.seeds);
        PartText::Inline(buf)
    };
    parts.push((Some(MouseTarget::StationCard), text));
}

fn push_download_tag(parts: &mut StatusLineParts, app: &App, gap: &'static str, minimal: bool) {
    if !minimal
        && let Some(s) = app.queue.current()
        && let Some(state) = app.downloads.active.get(&s.video_id)
    {
        let mut buf = StackStr::<32>::new();
        buf.push_str(gap);
        match state {
            DownloadState::Running(p) => {
                let head = crate::ui::anim::download_spinner(app).unwrap_or("⬇");
                let _ = write!(buf, "{head} {p}%");
            }
            DownloadState::Done => buf.push_str("⬇ ✓"),
            DownloadState::Failed => buf.push_str("⬇ ✗"),
        }
        parts.push((None, PartText::Inline(buf)));
    }
}

fn push_chapter_tag(parts: &mut StatusLineParts, app: &App, gap: &'static str, minimal: bool) {
    if minimal {
        return;
    }
    let Some(name) = app.current_chapter_name() else {
        return;
    };
    let name = crate::ui::text::ellipsize_owned_to_width(name.to_owned(), 24);
    parts.push((None, PartText::Owned(format!("{gap}· {name}"))));
}

fn push_sleep_timer(parts: &mut StatusLineParts, app: &App, gap: &'static str, minimal: bool) {
    if minimal {
        return;
    }
    let Some(timer) = app.sleep.timer else {
        return;
    };
    let Some(remaining) = timer.remaining_secs(Instant::now()) else {
        return;
    };
    let mut buf = StackStr::<32>::new();
    if app.retro_mode() {
        let _ = write!(buf, "{gap}sleep {}:{:02}", remaining / 60, remaining % 60);
    } else {
        let _ = write!(buf, "{gap}⏾ {}:{:02}", remaining / 60, remaining % 60);
    }
    parts.push((None, PartText::Inline(buf)));
}

fn push_ab_loop_tag(parts: &mut StatusLineParts, app: &App, gap: &'static str, minimal: bool) {
    if minimal {
        return;
    }
    let retro = app.retro_mode();
    let label = match app.ab_loop() {
        yututui_core::ab_loop::AbLoopState::Off => return,
        yututui_core::ab_loop::AbLoopState::PointA { a_secs } => {
            let a = crate::util::format::time(a_secs);
            if retro {
                format!("A {a}-..")
            } else {
                format!("A {a}–…")
            }
        }
        yututui_core::ab_loop::AbLoopState::Active { a_secs, b_secs } => {
            let a = crate::util::format::time(a_secs);
            let b = crate::util::format::time(b_secs);
            if retro {
                format!("A-B {a}-{b}")
            } else {
                format!("A-B {a}–{b}")
            }
        }
    };
    parts.push((None, PartText::Owned(format!("{gap}{label}"))));
}

/// Seekbar timestamp label, enriched during an active mouse scrub with a signed seek delta
/// (`+0:15` / `-0:22`) and the destination chapter name whenever they fit inside `width`.
pub(super) fn seekbar_label(app: &App, preview: Option<f64>, width: u16) -> String {
    let Some(target) = preview else {
        return crate::util::format::seekbar_label(app.playback.time_pos, app.playback.duration);
    };
    let mut label = crate::util::format::seekbar_label(Some(target), app.playback.duration);
    let budget = usize::from(width.saturating_sub(2));
    if let Some(current) = app.playback.time_pos {
        let delta_secs = (target - current).round() as i64;
        if delta_secs != 0 {
            let sign = if delta_secs > 0 { '+' } else { '-' };
            let delta = format!(
                " ({sign}{})",
                crate::util::format::time(delta_secs.unsigned_abs() as f64)
            );
            if unicode_width::UnicodeWidthStr::width(label.as_str())
                + unicode_width::UnicodeWidthStr::width(delta.as_str())
                <= budget
            {
                label.push_str(&delta);
            }
        }
    }
    if let Some(chapter) = app.chapter_name_at(target) {
        let used = unicode_width::UnicodeWidthStr::width(label.as_str());
        let sep = " · ";
        let sep_w = unicode_width::UnicodeWidthStr::width(sep);
        if used + sep_w + 3 <= budget {
            let rem = budget - used - sep_w;
            label.push_str(sep);
            label.push_str(&crate::ui::text::truncate_to_width(chapter, rem));
        }
    }
    label
}

/// Subtle warning-tinted SponsorBlock non-music spans drawn onto blank seekbar cells so
/// skipped segments are visible at a glance without obscuring the timestamp or chapter ticks.
pub(super) fn render_sponsorblock_ticks(
    frame: &mut ratatui::Frame,
    app: &App,
    area: ratatui::layout::Rect,
    label_width: u16,
) {
    if app.current_is_radio_stream() || area.width < 2 || area.height == 0 {
        return;
    }
    let Some(duration) = app.playback.duration.filter(|d| d.is_finite() && *d > 0.0) else {
        return;
    };
    let segments = app.sponsorblock_segments();
    if segments.is_empty() {
        return;
    }
    // Match `Gauge`'s centered label placement so internal label spaces stay untouched.
    let clamped_label_w = area.width.min(label_width);
    let label_start = area.x + (area.width - clamped_label_w) / 2;
    let label_end = label_start.saturating_add(clamped_label_w);
    let warning = app.theme.color(crate::theme::ThemeRole::Warning);
    let max_x = area.right().saturating_sub(1);
    let span_w = f64::from(area.width.saturating_sub(1));
    let buf = frame.buffer_mut();
    for segment in segments {
        let r0 = (segment.start / duration).clamp(0.0, 1.0);
        let r1 = (segment.end / duration).clamp(0.0, 1.0);
        if r1 <= r0 {
            continue;
        }
        let x0 = area
            .x
            .saturating_add((span_w * r0).round() as u16)
            .min(max_x);
        let x1 = area
            .x
            .saturating_add((span_w * r1).round() as u16)
            .min(max_x);
        for x in x0..=x1 {
            if x >= label_start && x < label_end {
                continue;
            }
            if let Some(cell) = buf.cell_mut((x, area.y))
                && cell.symbol() == " "
            {
                cell.set_char('▒').set_fg(warning);
            }
        }
    }
}

/// Accent-colored A–B loop markers drawn on the seekbar without obscuring the centered label.
pub(super) fn render_ab_loop_markers(
    frame: &mut ratatui::Frame,
    app: &App,
    area: ratatui::layout::Rect,
    label_width: u16,
) {
    use yututui_core::ab_loop::AbLoopState;

    if app.current_is_radio_stream() || area.width < 2 || area.height == 0 {
        return;
    }
    let Some(duration) = app.playback.duration.filter(|d| d.is_finite() && *d > 0.0) else {
        return;
    };
    let state = app.ab_loop();
    if !state.is_set() {
        return;
    }

    let clamped_label_w = area.width.min(label_width);
    let label_start = area.x + (area.width - clamped_label_w) / 2;
    let label_end = label_start.saturating_add(clamped_label_w);
    let in_label = |x: u16| x >= label_start && x < label_end;

    let accent = app.theme.color(crate::theme::ThemeRole::Accent);
    let marker_style = ratatui::style::Style::default()
        .fg(accent)
        .add_modifier(ratatui::style::Modifier::BOLD);
    let max_x = area.right().saturating_sub(1);
    let span_w = f64::from(area.width.saturating_sub(1));
    let x_for = |secs: f64| {
        let ratio = (secs / duration).clamp(0.0, 1.0);
        area.x
            .saturating_add((span_w * ratio).round() as u16)
            .min(max_x)
    };

    let buf = frame.buffer_mut();
    match state {
        AbLoopState::Off => {}
        AbLoopState::PointA { a_secs } => {
            let x_a = x_for(a_secs);
            if !in_label(x_a)
                && let Some(cell) = buf.cell_mut((x_a, area.y))
            {
                cell.set_char('A').set_style(marker_style);
            }
        }
        AbLoopState::Active { a_secs, b_secs } => {
            let x_a = x_for(a_secs);
            let x_b = x_for(b_secs);
            let span_ch = if app.retro_mode() { '=' } else { '═' };
            for x in x_a.saturating_add(1)..x_b {
                if !in_label(x)
                    && let Some(cell) = buf.cell_mut((x, area.y))
                    && cell.symbol() == " "
                {
                    cell.set_char(span_ch).set_fg(accent);
                }
            }
            if !in_label(x_a)
                && let Some(cell) = buf.cell_mut((x_a, area.y))
            {
                cell.set_char('[').set_style(marker_style);
            }
            if !in_label(x_b)
                && let Some(cell) = buf.cell_mut((x_b, area.y))
            {
                cell.set_char(']').set_style(marker_style);
            }
        }
    }
}

/// Chapter-boundary ticks drawn on top of the seekbar gauge so long-form tracks read
/// at a glance. Informational only: drawn directly on the buffer, never part of the
/// clickable gauge. Lives here so the pinned control_box.rs stays under its size cap.
pub(super) fn render_chapter_ticks(
    frame: &mut ratatui::Frame,
    app: &App,
    area: ratatui::layout::Rect,
) {
    if app.current_is_radio_stream()
        || app.loaded_chapters().is_empty()
        || !app.playback.duration.is_some_and(|duration| duration > 0.0)
    {
        return;
    }
    let duration = app.playback.duration.expect("checked above");
    let tick_style = ratatui::style::Style::default()
        .fg(app.theme.color(crate::theme::ThemeRole::GaugeEmpty))
        .bg(app.theme.color(crate::theme::ThemeRole::GaugeFilled))
        .add_modifier(ratatui::style::Modifier::BOLD);
    for chapter in app.loaded_chapters() {
        let chapter_ratio = (chapter.start_secs / duration).clamp(0.0, 1.0);
        // The first/last boundaries sit under the gauge ends — no tick needed there.
        if chapter_ratio <= 0.0 || chapter_ratio >= 1.0 {
            continue;
        }
        let x = area
            .x
            .saturating_add(((area.width.saturating_sub(1)) as f64 * chapter_ratio).round() as u16);
        if let Some(cell) = frame.buffer_mut().cell_mut((x, area.y)) {
            cell.set_char('│').set_style(tick_style);
        }
    }
}

pub(super) fn fitted_status_line_parts_reusing(
    app: &App,
    width: u16,
    animated: bool,
    mut parts: StatusLineParts,
) -> (u16, StatusLineParts) {
    let fits = |parts: &[StatusLinePart]| {
        parts
            .iter()
            .map(|(_, text)| buttons::text_width(text.as_str()))
            .sum::<u16>()
            <= width
    };
    if app.beginner_labels_enabled() {
        for (gap, minimal, labels) in [
            ("    ", false, StatusLabelTier::BeginnerKeys),
            ("  ", false, StatusLabelTier::BeginnerKeys),
            (" ", false, StatusLabelTier::BeginnerKeys),
            (" ", true, StatusLabelTier::BeginnerKeys),
            ("  ", false, StatusLabelTier::BeginnerNames),
            (" ", false, StatusLabelTier::BeginnerNames),
            (" ", true, StatusLabelTier::BeginnerNames),
            (" ", true, StatusLabelTier::Compact),
        ] {
            parts =
                status_line_parts_with_labels_reusing(app, gap, minimal, animated, labels, parts);
            if fits(&parts) {
                return (buttons::text_width(gap), parts);
            }
            parts = without_optional_why_gem(parts);
            if fits(&parts) {
                return (buttons::text_width(gap), parts);
            }
        }
        (1, parts)
    } else {
        for (gap, minimal) in [("    ", false), ("  ", false), (" ", false), (" ", true)] {
            parts = status_line_parts_with_labels_reusing(
                app,
                gap,
                minimal,
                animated,
                StatusLabelTier::Compact,
                parts,
            );
            if fits(&parts) {
                return (buttons::text_width(gap), parts);
            }
            parts = without_optional_why_gem(parts);
            if fits(&parts) {
                return (buttons::text_width(gap), parts);
            }
        }
        (1, parts)
    }
}

/// The WhyGem chip is supplementary. On the final responsive tier it yields its own label and
/// preceding gap before established transport controls are allowed to run off-screen.
fn without_optional_why_gem(mut parts: StatusLineParts) -> StatusLineParts {
    if let Some(index) = parts
        .iter()
        .position(|(target, _)| matches!(target, Some(MouseTarget::Global(Action::WhyAi))))
    {
        parts.remove(index);
        if index > 0 && parts[index - 1].0.is_none() {
            parts.remove(index - 1);
        }
    }
    parts
}
