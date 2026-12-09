use unicode_width::UnicodeWidthStr;

use crate::app::App;
use crate::keymap::{self, Action, KeyContext};
use crate::settings::{Field, SettingsState, SettingsTab};
use crate::t;

pub(super) struct Hint {
    text: String,
    priority: Priority,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Priority {
    Optional,
    Secondary,
    Essential,
}

fn hint(text: String, essential: bool) -> Hint {
    Hint {
        text,
        priority: if essential {
            Priority::Essential
        } else {
            Priority::Optional
        },
    }
}

/// Uses the committed keymap (not the draft), which operates Settings until saved.
pub(super) fn footer_hints(app: &App, st: &SettingsState, overflowing: bool) -> Vec<Hint> {
    let k = |a| {
        app.keymap
            .label_for_display(KeyContext::Settings, a, app.retro_mode())
    };
    let save_quit = || {
        hint(
            format!(
                "{} {}",
                k(Action::SettingsCancel),
                t!("save + quit", "저장하고 닫기", "保存して閉じる")
            ),
            true,
        )
    };
    let switch_tab = || {
        hint(
            format!(
                "{} {}",
                k(Action::FocusNext),
                t!("switch tab", "탭 전환", "タブ切替")
            ),
            true,
        )
    };
    let reset = || {
        hint(
            format!(
                "{} {}",
                k(Action::DeleteChar),
                t!("reset", "초기화", "リセット")
            ),
            false,
        )
    };
    let page_keys = format!("{}/{}", k(Action::PageUp), k(Action::PageDown));
    let scroll = t!("scroll", "스크롤", "スクロール");
    let scroll_hint = || {
        overflowing.then(|| Hint {
            text: format!("{page_keys} {scroll}"),
            priority: Priority::Secondary,
        })
    };
    let fixed = |text: &str| hint(text.to_owned(), true);

    if st.editing_text && matches!(st.current_field(), Some(Field::ThemeColor(_))) {
        vec![
            fixed(t!(
                "type #RRGGBB or none",
                "#RRGGBB 또는 none 입력",
                "#RRGGBB または none を入力"
            )),
            fixed(t!("Enter save", "Enter 저장", "Enter 保存")),
            fixed(t!("Backspace delete", "Backspace 삭제", "Backspace 削除")),
        ]
    } else if st.editing_text {
        vec![
            fixed(t!("type value", "값 입력", "値を入力")),
            fixed(t!(
                "Enter or Esc save",
                "Enter 또는 Esc 저장",
                "Enter または Esc 保存"
            )),
            fixed(t!("Backspace delete", "Backspace 삭제", "Backspace 削除")),
        ]
    } else if matches!(st.current_field(), Some(Field::ExportPersonalData)) {
        vec![
            hint(
                format!(
                    "{} {}",
                    k(Action::Confirm),
                    t!("export", "내보내기", "エクスポート")
                ),
                true,
            ),
            fixed(t!(
                "unencrypted JSON · includes private listening history",
                "암호화되지 않은 JSON · 개인 감상 기록 포함",
                "暗号化されないJSON · 個人の再生履歴を含む"
            )),
        ]
    } else if matches!(st.current_field(), Some(Field::LocalCrossfade))
        && !match app.audio.overlap_support {
            crate::crossfade::OverlapSupport::Available => true,
            crate::crossfade::OverlapSupport::Unavailable(_) => false,
            crate::crossfade::OverlapSupport::Untried => {
                crate::crossfade::overlap_support().is_available()
            }
        }
    {
        vec![
            fixed(t!(
                "saved, but this build cannot overlap two files",
                "저장되지만 이 빌드는 두 파일을 겹쳐 재생할 수 없어요",
                "保存されますがこのビルドは2つのファイルを重ねられません"
            )),
            fixed(t!(
                "transitions stay as today",
                "전환은 지금과 같아요",
                "切替は今のままです"
            )),
        ]
    } else if st.tab == SettingsTab::Sync {
        let mut hints = if app.server.settings.area == crate::app::SyncArea::Status {
            vec![hint(
                format!(
                    "{}/{} {page_keys} {scroll}",
                    k(Action::MoveUp),
                    k(Action::MoveDown)
                ),
                true,
            )]
        } else {
            let mut hints = vec![hint(
                format!(
                    "{}/{} {}",
                    k(Action::MoveUp),
                    k(Action::MoveDown),
                    t!("select", "선택", "選択")
                ),
                false,
            )];
            hints.extend(scroll_hint());
            hints.push(hint(
                format!("{} {}", k(Action::Confirm), t!("open", "열기", "開く")),
                true,
            ));
            hints
        };
        hints.push(hint(
            format!(
                "{}/{} {}",
                k(Action::ChangeDecrease),
                k(Action::ChangeIncrease),
                t!("area", "영역", "エリア")
            ),
            true,
        ));
        hints.push(switch_tab());
        hints.push(hint(
            format!(
                "{} {}",
                k(Action::SettingsCancel),
                t!("close", "닫기", "閉じる")
            ),
            true,
        ));
        hints
    } else if st.tab == SettingsTab::Keys {
        let mouse_row = st.row >= keymap::editable_entries().len();
        let rebind = if mouse_row {
            format!(
                "{}/{} {} {} {}",
                k(Action::ChangeDecrease),
                k(Action::ChangeIncrease),
                t!("or", "또는", "または"),
                k(Action::Confirm),
                t!("change", "변경", "変更"),
            )
        } else {
            format!(
                "{} {}",
                k(Action::Confirm),
                t!("rebind", "재설정", "再割り当て")
            )
        };
        vec![
            hint(
                format!(
                    "{}/{} {}",
                    k(Action::MoveUp),
                    k(Action::MoveDown),
                    t!("select", "선택", "選択")
                ),
                false,
            ),
            hint(rebind, true),
            reset(),
            switch_tab(),
            save_quit(),
        ]
    } else if matches!(st.current_field(), Some(Field::ThemeColor(_))) {
        let mut hints = vec![hint(
            format!(
                "{}/{} {}",
                k(Action::MoveUp),
                k(Action::MoveDown),
                t!("color", "색상", "カラー")
            ),
            false,
        )];
        hints.extend(scroll_hint());
        hints.extend([
            hint(
                format!("{} {}", k(Action::Confirm), t!("edit", "편집", "編集")),
                true,
            ),
            reset(),
            switch_tab(),
            save_quit(),
        ]);
        hints
    } else {
        let mut hints = vec![hint(
            format!(
                "{}/{} {}",
                k(Action::MoveUp),
                k(Action::MoveDown),
                t!("field", "이동", "移動")
            ),
            false,
        )];
        hints.extend(scroll_hint());
        hints.extend([
            Hint {
                text: format!(
                    "{}/{} {}",
                    k(Action::ChangeDecrease),
                    k(Action::ChangeIncrease),
                    t!("change", "변경", "変更")
                ),
                priority: Priority::Secondary,
            },
            hint(
                format!(
                    "{} {}",
                    k(Action::Confirm),
                    t!("edit/toggle", "편집/전환", "編集/切替")
                ),
                true,
            ),
            switch_tab(),
            save_quit(),
        ]);
        hints
    }
}

pub(super) const FOOTER_MAX_ROWS: usize = 2;

pub(super) fn fit_footer(hints: &[Hint], help: &str, width: usize) -> Vec<String> {
    const SEP: &str = "  ·  ";
    const TIGHT: &str = " · ";
    let fits = |line: &str| UnicodeWidthStr::width(line) <= width;
    let all: Vec<&str> = hints.iter().map(|h| h.text.as_str()).collect();
    let full = all.join(SEP);
    if fits(&full) {
        return vec![full];
    }
    let keep_from = |floor: Priority| {
        let kept: Vec<&str> = hints
            .iter()
            .filter(|h| h.priority >= floor)
            .map(|h| h.text.as_str())
            .collect();
        if kept.len() < hints.len() {
            std::iter::once(help).chain(kept).collect()
        } else {
            kept
        }
    };
    for floor in [Priority::Secondary, Priority::Essential] {
        let kept = keep_from(floor);
        for sep in [SEP, TIGHT] {
            let line = kept.join(sep);
            if fits(&line) {
                return vec![line];
            }
        }
    }
    let kept = keep_from(Priority::Essential);
    let mut by_hint: Vec<String> = Vec::new();
    let mut current = String::new();
    for text in &kept {
        let candidate = if current.is_empty() {
            (*text).to_owned()
        } else {
            format!("{current}{TIGHT}{text}")
        };
        if fits(&candidate) {
            current = candidate;
        } else {
            if !current.is_empty() {
                by_hint.push(std::mem::take(&mut current));
            }
            let mut parts = crate::ui::text::wrap_to_width(text, width.max(1));
            current = parts.pop().unwrap_or_default();
            by_hint.extend(parts);
        }
    }
    if !current.is_empty() {
        by_hint.push(current);
    }
    let joined = kept.join(TIGHT);
    let by_word = crate::ui::text::wrap_to_width(&joined, width.max(1));
    // Japanese has no word spaces; char-boundary wrap handles it with the fewest lines.
    let by_char = wrap_by_char(&joined, width.max(1));
    let mut lines = [by_word, by_char].into_iter().fold(by_hint, |best, next| {
        if next.len() < best.len() { next } else { best }
    });
    lines.truncate(FOOTER_MAX_ROWS);
    lines
}

fn wrap_by_char(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
        if used + w > width && !current.is_empty() {
            lines.push(std::mem::take(&mut current).trim_end().to_owned());
            used = 0;
            if c == ' ' {
                continue;
            }
        }
        current.push(c);
        used += w;
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

pub(super) fn help_hint(app: &App) -> String {
    format!(
        "{} {}",
        app.keymap
            .label_for_display(KeyContext::Global, Action::ToggleHelp, app.retro_mode()),
        t!("all keys", "전체 키", "全キー")
    )
}

pub(super) fn footer_width(app: &App, width: u16) -> usize {
    let toggle = if app.player_bar_position() == crate::config::PlayerBarPosition::Bottom {
        2
    } else {
        0
    };
    usize::from(width).saturating_sub(toggle)
}
