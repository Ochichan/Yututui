use super::*;
use yututui_core::sleep_timer::{SLEEP_MAX_MINUTES, SleepStep, SleepTimer};

#[derive(Debug, Default)]
pub struct SleepState {
    pub timer: Option<SleepTimer>,
    pub popup: Option<SleepPopup>,
}

#[derive(Debug, Default)]
pub struct SleepPopup {
    pub input: String,
    pub cursor: TextCursor,
    pub error: bool,
    /// When true, the first typed char replaces the pre-filled preset instead of appending.
    pub untouched: bool,
}

impl App {
    pub fn sleep_timer_active(&self) -> bool {
        self.sleep.timer.is_some()
    }

    pub(in crate::app) fn open_sleep_popup(&mut self) {
        let preset = self.config.sleep_timer.effective_default_minutes();
        let input = preset.to_string();
        self.sleep.popup = Some(SleepPopup {
            cursor: TextCursor::at_end(&input),
            input,
            error: false,
            untouched: true,
        });
        self.dirty = true;
    }

    pub(in crate::app) fn on_key_sleep_popup(&mut self, k: KeyEvent) -> Vec<Cmd> {
        if let Some(action) = self.keymap.text_edit_action(k.into()) {
            if let Some(popup) = self.sleep.popup.as_mut()
                && let Some(result) =
                    apply_text_edit_action(action, &mut popup.cursor, &mut popup.input)
                && matches!(
                    result,
                    TextEditResult::BufferChanged(true) | TextEditResult::CursorMoved(true)
                )
            {
                popup.untouched = false;
                self.dirty = true;
            }
            return Vec::new();
        }
        match k.code {
            KeyCode::Esc => {
                self.sleep.popup = None;
                self.dirty = true;
            }
            KeyCode::Enter => return self.commit_sleep_popup(),
            KeyCode::Char(c)
                if !k
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if let Some(popup) = self.sleep.popup.as_mut() {
                    if popup.untouched {
                        popup.input.clear();
                        popup.cursor = TextCursor::default();
                        popup.untouched = false;
                    }
                    let lower = c.to_ascii_lowercase();
                    let fits_word = match popup.input.trim().to_ascii_lowercase().as_str() {
                        "" => lower == 'o',
                        "o" => lower == 'f',
                        "of" => lower == 'f',
                        _ => false,
                    };
                    let fits_digit = c.is_ascii_digit()
                        && popup.input.len() < 4
                        && popup.input.chars().all(|ch| ch.is_ascii_digit());
                    if fits_word || fits_digit {
                        popup.input.push(c);
                        popup.cursor = TextCursor::at_end(&popup.input);
                        self.dirty = true;
                    }
                }
            }
            _ => {}
        }
        Vec::new()
    }

    pub(in crate::app) fn commit_sleep_popup(&mut self) -> Vec<Cmd> {
        let popup = self
            .sleep
            .popup
            .take()
            .expect("commit requires an open popup");
        self.dirty = true;
        let input = popup.input.trim();
        if input.is_empty() || input.eq_ignore_ascii_case("off") {
            return self.cancel_sleep_timer();
        }
        match input.parse::<u32>() {
            Ok(0) => self.cancel_sleep_timer(),
            Ok(minutes) => self.arm_sleep_timer(minutes),
            Err(_) => {
                self.sleep.popup = Some(SleepPopup {
                    input: input.to_string(),
                    cursor: TextCursor::default(),
                    error: true,
                    untouched: false,
                });
                Vec::new()
            }
        }
    }

    pub(in crate::app) fn arm_sleep_timer(&mut self, minutes: u32) -> Vec<Cmd> {
        let minutes = minutes.clamp(1, SLEEP_MAX_MINUTES);
        let fade_secs = self.config.sleep_timer.effective_fade_secs();
        self.sleep.timer = Some(SleepTimer::armed(Instant::now(), minutes, fade_secs));
        let label = t!(
            "Sleep timer set:",
            "수면 타이머 설정:",
            "スリープタイマー設定:"
        );
        let unit = t!("min", "분", "分");
        self.set_status_info(format!("{label} {minutes} {unit}"));
        self.dirty = true;
        Vec::new()
    }

    pub(in crate::app) fn cancel_sleep_timer(&mut self) -> Vec<Cmd> {
        let mut cmds = Vec::new();
        if let Some(timer) = self.sleep.timer
            && timer.fading
            && let Some(pre) = timer.pre_fade_volume
            && self.playback.volume != pre
        {
            cmds = self.player_intent(
                "sleep_restore",
                PlayerCmd::SetVolume(pre),
                PlayerCommit::Volume {
                    volume: pre,
                    pre_mute_volume: None,
                },
            );
        }
        self.sleep.timer = None;
        self.set_status_info(t!(
            "Sleep timer off",
            "수면 타이머 꺼짐",
            "スリープタイマーをオフにしました"
        ));
        self.dirty = true;
        cmds
    }

    pub(in crate::app) fn handle_sleep_tick(&mut self) -> Vec<Cmd> {
        let Some(mut timer) = self.sleep.timer else {
            return Vec::new();
        };
        let now = Instant::now();
        match timer.advance(now, self.playback.volume) {
            SleepStep::Idle => {
                self.sleep.timer = Some(timer);
                self.dirty = true;
                Vec::new()
            }
            SleepStep::Volume(volume) => {
                self.sleep.timer = Some(timer);
                self.player_intent(
                    "sleep_fade",
                    PlayerCmd::SetVolume(volume),
                    PlayerCommit::Volume {
                        volume,
                        pre_mute_volume: None,
                    },
                )
            }
            SleepStep::Fired => {
                let restore = timer.pre_fade_volume;
                self.sleep.timer = None;
                let mut cmds = Vec::new();
                if let Some(pre) = restore {
                    cmds.extend(self.player_intent(
                        "sleep_restore",
                        PlayerCmd::SetVolume(pre),
                        PlayerCommit::Volume {
                            volume: pre,
                            pre_mute_volume: None,
                        },
                    ));
                }
                cmds.extend(self.player_intent(
                    "sleep_fire",
                    PlayerCmd::SetProperty {
                        name: "pause".to_owned(),
                        value: serde_json::Value::Bool(true),
                    },
                    PlayerCommit::Pause {
                        paused: true,
                        clear_video_pause: false,
                    },
                ));
                self.set_status_info(t!(
                    "Sleep timer done — playback paused",
                    "수면 타이머 종료 — 재생이 일시정지되었습니다",
                    "スリープタイマー終了 — 再生を一時停止しました"
                ));
                self.dirty = true;
                cmds
            }
        }
    }

    pub(in crate::app) fn sleep_timer_resp(&self) -> crate::remote::proto::RemoteResponse {
        let remaining = self
            .sleep
            .timer
            .and_then(|timer| timer.remaining_secs(Instant::now()))
            .unwrap_or(0);
        crate::remote::proto::RemoteResponse::ok(format!(
            "sleep timer: {}:{:02}",
            remaining / 60,
            remaining % 60
        ))
    }
}
