use std::time::{Duration, Instant};

use super::*;

impl App {
    pub fn status_visible(&self) -> bool {
        self.status.set_at.is_some()
    }

    pub(crate) fn status_tick_deadline_at(&self, now: Instant) -> Option<Instant> {
        let mut earliest: Option<Instant> = None;
        let mut consider = |candidate: Instant| {
            earliest = Some(match earliest {
                Some(current) => current.min(candidate),
                None => candidate,
            });
        };
        if let Some(set_at) = self.status.set_at {
            // +1 ms ensures set_at.elapsed() >= STATUS_TTL on wake without a spin retry.
            let deadline = set_at
                .checked_add(STATUS_TTL + Duration::from_millis(1))
                .unwrap_or(now);
            consider(deadline);
        }
        if let Some(osd_until) = self.lyrics.delay_osd_until {
            let deadline = osd_until
                .checked_add(Duration::from_millis(1))
                .unwrap_or(now);
            consider(deadline);
        }
        // Join polls share the personal-sync lane and no-op while busy; park instead of spinning
        // on a due deadline. Sync completion wakes the loop and recomputes this deadline.
        let pairing_poll_ready = match &self.personal_state.sync_ui.wizard {
            Some(crate::app::sync_ui::SyncWizard::JoinWaiting(_)) => {
                !self.personal_state.sync.in_progress
            }
            Some(crate::app::sync_ui::SyncWizard::Host {
                host: Some(_),
                review: None,
                ..
            }) => true,
            _ => false,
        };
        if self.personal_state.sync_ui.busy.is_none()
            && self.personal_state.sync_ui.auto_poll_enabled
            && pairing_poll_ready
        {
            let wait = match self.personal_state.sync_ui.last_poll_unix {
                Some(last) => {
                    let elapsed = crate::signals::unix_now().saturating_sub(last);
                    if elapsed >= 2 {
                        Duration::ZERO
                    } else {
                        let remaining = u64::try_from(2 - elapsed.max(0)).unwrap_or(2);
                        Duration::from_secs(remaining) + Duration::from_millis(20)
                    }
                }
                None => Duration::ZERO,
            };
            consider(now.checked_add(wait).unwrap_or(now));
        }
        earliest
    }

    pub(crate) fn set_status_info(&mut self, text: impl Into<String>) {
        self.status.kind = StatusKind::Info;
        self.status.text = text.into();
        self.status.set_at = (!self.status.text.is_empty()).then(Instant::now);
        self.dirty = true;
    }

    pub(crate) fn set_status_error(&mut self, text: impl Into<String>) {
        self.status.kind = StatusKind::Error;
        self.status.text = text.into();
        self.status.set_at = (!self.status.text.is_empty()).then(Instant::now);
        self.dirty = true;
    }

    pub(crate) fn clear_status(&mut self) {
        self.status.kind = StatusKind::Error;
        self.status.text.clear();
        self.status.set_at = None;
        self.dirty = true;
    }

    pub(in crate::app) fn sync_ui_tier(&mut self) {
        let tier = self.bridges.ui_tier.get();
        if tier != self.fx.last_ui_tier {
            self.fx.last_ui_tier = tier;
            self.dirty = true;
        }
        if tier != crate::ui::layout::UiTier::Mini {
            return;
        }
        self.close_atlas();
        // Level-triggered: miniplayer navigation can re-focus hidden inputs and trap typeable globals.
        if self.search.focus == SearchFocus::Input {
            self.search.focus = SearchFocus::Results;
            self.search.select_all = false;
            self.dirty = true;
        }
        if self.ai.focus == AiFocus::Input {
            self.ai.focus = AiFocus::Suggestions;
            self.dirty = true;
        }
        // Search filter captures keys before the miniplayer guard, so close it here.
        if self.search_filter.open {
            self.search_filter.close();
            self.dirty = true;
        }
        self.library_ui.filter_editing = false;
        self.local_mode.ui.filter_editing = false;
        if let Some(s) = self.settings.as_mut() {
            s.editing_text = false;
        }
    }

    /// Sync logical tier before draw; text zoom can cross the Mini boundary without a Resize event.
    pub(crate) fn prepare_ui_tier_for_render(&mut self, tier: crate::ui::layout::UiTier) {
        if self.bridges.ui_tier.replace(tier) != tier {
            let commands = self.update(Msg::Noop);
            debug_assert!(commands.is_empty());
        }
    }

    pub(in crate::app) fn toggle_control_box(&mut self) -> Vec<Cmd> {
        if self.player_bar_position() != crate::config::PlayerBarPosition::Bottom {
            self.set_status_info(
                t!(
                    "Player bar is in the classic Top layout — nothing to collapse",
                    "플레이어 바가 클래식 상단 배치예요 — 접을 것이 없어요",
                    "プレイヤーバーはクラシックの上部配置です — 折りたたむものがありません"
                )
                .to_owned(),
            );
            return Vec::new();
        }
        let collapsed = !self.config.control_box_collapsed();
        self.config.control_box_collapsed = Some(collapsed);
        if collapsed && self.mode != Mode::Player {
            self.dropdowns.eq_open = false;
            self.dropdowns.streaming_open = false;
        }
        self.set_status_info(if collapsed {
            t!(
                "Player bar collapsed on other screens (B to expand)",
                "다른 화면에서 플레이어 바를 접었어요 (B로 펼치기)",
                "他の画面ではプレイヤーバーを折りたたみました (Bで展開)"
            )
            .to_owned()
        } else {
            t!(
                "Player bar expanded",
                "플레이어 바를 펼쳤어요",
                "プレイヤーバーを展開しました"
            )
            .to_owned()
        });
        self.dirty = true;
        vec![Cmd::Persist(PersistCmd::Config(Box::new(
            self.config.clone(),
        )))]
    }

    pub(in crate::app) fn zoom_step(&mut self, zoom_in: bool) -> Vec<Cmd> {
        if !self.zoom.supported() {
            self.set_status_info(t!(
                "This terminal can't scale text (kitty 0.40+, Windows Terminal, …)",
                "이 터미널은 글자 확대를 지원하지 않아요 (kitty 0.40+, Windows Terminal 등 가능)",
                "このターミナルは文字の拡大に対応していません (kitty 0.40+, Windows Terminal など対応)"
            )
            .to_owned());
            return Vec::new();
        }
        let current = self.zoom.percent();
        let next = self.zoom.step(zoom_in);
        if next == current {
            let status = if zoom_in {
                let max = self.zoom.max_percent();
                match crate::i18n::current() {
                    crate::i18n::Language::Korean => format!("이미 최대 글자 크기예요 ({max}%)"),
                    crate::i18n::Language::Japanese => {
                        format!("すでに最大の文字サイズです ({max}%)")
                    }
                    _ => format!("Text is already at its largest ({max}%)"),
                }
            } else {
                t!(
                    "Text is back to its normal size (100%)",
                    "기본 글자 크기예요 (100%)",
                    "標準の文字サイズです (100%)"
                )
                .to_owned()
            };
            self.set_status_info(status);
            return Vec::new();
        }
        self.zoom.set(next);
        let status = match crate::i18n::current() {
            crate::i18n::Language::Korean => format!("글자 크기 {next}%"),
            crate::i18n::Language::Japanese => format!("文字サイズ {next}%"),
            _ => format!("Text size {next}%"),
        };
        self.set_status_info(status);
        // Virtual grid size changed; force a full VT clear so scaled multicells/images do not linger.
        self.request_native_image_clear();
        self.config.text_zoom = Some(next);
        vec![Cmd::Persist(PersistCmd::Config(Box::new(
            self.config.clone(),
        )))]
    }

    pub(in crate::app) fn toggle_zoom_wheel_lock(&mut self) -> Vec<Cmd> {
        let locked = !self.config.effective_zoom_wheel_lock();
        self.config.zoom_wheel_lock = Some(locked);
        self.status.kind = StatusKind::Info;
        self.status.text = if locked {
            t!(
                "Ctrl+wheel zoom locked (Ctrl+-/= still zoom)",
                "Ctrl+휠 확대 잠금 켜짐 (Ctrl+-/= 는 그대로 동작)",
                "Ctrl+ホイール拡大をロック (Ctrl+-/= は引き続き有効)"
            )
        } else {
            t!(
                "Ctrl+wheel zoom unlocked",
                "Ctrl+휠 확대 잠금 꺼짐",
                "Ctrl+ホイール拡大のロック解除"
            )
        }
        .to_owned();
        self.dirty = true;
        vec![Cmd::Persist(PersistCmd::Config(Box::new(
            self.config.clone(),
        )))]
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    #[test]
    fn status_tick_deadline_parks_when_idle_and_picks_earliest_deadline() {
        let t0 = Instant::now();
        let mut app = App::new(100);
        assert_eq!(app.status_tick_deadline_at(t0), None);

        app.status.set_at = Some(t0);
        assert_eq!(
            app.status_tick_deadline_at(t0),
            Some(t0 + STATUS_TTL + Duration::from_millis(1))
        );

        let earlier_osd = t0 + Duration::from_secs(1);
        app.lyrics.delay_osd_until = Some(earlier_osd);
        assert_eq!(
            app.status_tick_deadline_at(t0),
            Some(earlier_osd + Duration::from_millis(1))
        );

        app.status.set_at = None;
        app.lyrics.delay_osd_until = None;
        assert_eq!(app.status_tick_deadline_at(t0), None);
    }

    #[test]
    fn status_tick_deadline_arms_only_for_active_unbusy_sync_wizard() {
        let t0 = Instant::now();
        let mut app = App::new(100);
        app.personal_state.sync_ui.auto_poll_enabled = true;
        assert_eq!(app.status_tick_deadline_at(t0), None);

        app.personal_state.sync_ui.wizard = Some(crate::app::sync_ui::SyncWizard::JoinWaiting(
            Box::new(crate::sync::service::PairingJoinWaiting {
                device_id: "dev".to_owned(),
                expires_at_unix: crate::signals::unix_now() + 60,
                resumed: false,
            }),
        ));
        app.personal_state.sync_ui.last_poll_unix = Some(crate::signals::unix_now());
        let deadline = app
            .status_tick_deadline_at(t0)
            .expect("waiting sync wizard should arm status_tick");
        assert!(deadline > t0);

        app.personal_state.sync_ui.busy = Some(crate::app::sync_ui::SyncBusy::PairJoinPoll);
        assert_eq!(app.status_tick_deadline_at(t0), None);
    }
}
