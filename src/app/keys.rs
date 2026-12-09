use super::*;

// macOS keyboards label Backspace "delete" and require Fn for forward Delete.
const BACKSPACE_ALIASES_DELETE: bool = cfg!(target_os = "macos");

impl App {
    pub(in crate::app) fn on_key(&mut self, mut k: KeyEvent) -> Vec<Cmd> {
        if k.kind == crossterm::event::KeyEventKind::Repeat
            && !crate::event::is_autorepeat_nav_key(k.code)
            && !self.lyrics_repeat_has_keyboard(k)
        {
            return Vec::new();
        }
        // Always redraw after key presses to clear terminal-rendered IME preedit ghosts.
        self.dirty = true;
        let mut chord = Chord::from(k);
        if chord == Chord::new(KeyCode::Char('c'), KeyModifiers::CONTROL) {
            return self.quit_app();
        }

        // Run before Home and Legacy Ctrl+H normalization so key capture records the raw chord.
        if self.mode == Mode::Settings
            && self
                .settings
                .as_ref()
                .is_some_and(|s| s.capturing.is_some())
        {
            return self.settings_capture_key(k);
        }
        if self.tool_setup.is_some() {
            return self.on_key_tool_setup(k);
        }
        if self.server.settings.modal_open() {
            return self.on_key_music_server_settings(k);
        }
        if self.personal_state.sync_ui.modal_open() {
            return self.on_key_sync_wizard(k);
        }
        if self.server.library.playlist_create.is_some() {
            return self.on_key_server_playlist_create(k);
        }
        if self.sleep.popup.is_some() {
            return self.on_key_sleep_popup(k);
        }
        if self.overlays.command_palette.is_some() {
            return self.on_key_command_palette(k);
        }
        if self.server.library.playlist_recovery.is_some() {
            return self.on_key_server_playlist_recovery(k);
        }
        if self.server.library.playlist_preview.is_some() {
            return self.on_key_server_playlist_preview(k);
        }
        if !self.beginner_higher_overlay_open()
            && let Some(cmds) = self.on_key_beginner(k)
        {
            return cmds;
        }

        if self.settings_color_picker_is_open() {
            return self.settings_color_picker_key(k);
        }

        if self.overlays.key_conflict.take().is_some() {
            self.dirty = true;
            return Vec::new();
        }

        if let Some(confirm) = self.radio_mode.pending_radio_mode_confirm {
            self.dirty = true;
            let confirmed = k.code == KeyCode::Enter
                || chord == Chord::new(KeyCode::Char('y'), KeyModifiers::empty());
            if confirmed {
                return self.apply_radio_mode_confirm(confirm);
            }
            self.radio_mode.pending_radio_mode_confirm = None;
            return Vec::new();
        }

        if let Some(confirm) = self.local_mode.pending_confirm {
            self.dirty = true;
            let confirmed = k.code == KeyCode::Enter
                || chord == Chord::new(KeyCode::Char('y'), KeyModifiers::empty());
            if confirmed {
                return self.apply_local_mode_confirm(confirm);
            }
            self.cancel_local_mode_switch();
            return Vec::new();
        }

        if self.local_mode.find.pending_bulk_confirm.is_some() {
            self.dirty = true;
            let confirmed = k.code == KeyCode::Enter
                || chord == Chord::new(KeyCode::Char('y'), KeyModifiers::empty());
            return if confirmed {
                self.confirm_local_find_bulk()
            } else {
                self.local_mode.find.pending_bulk_confirm = None;
                Vec::new()
            };
        }

        if let Some(confirm) = self.local_mode.pending_organize_confirm.take() {
            self.dirty = true;
            let confirmed = k.code == KeyCode::Enter
                || chord == Chord::new(KeyCode::Char('y'), KeyModifiers::empty());
            return if confirmed {
                self.apply_local_import_organize_confirm(confirm)
            } else {
                Vec::new()
            };
        }

        if let Some(confirm) = self.local_mode.pending_accept_all_confirm.take() {
            self.dirty = true;
            let confirmed = k.code == KeyCode::Enter
                || chord == Chord::new(KeyCode::Char('y'), KeyModifiers::empty());
            return if confirmed {
                self.apply_local_import_accept_all_confirm(confirm)
            } else {
                Vec::new()
            };
        }

        if let Some(session_id) = self.local_mode.pending_import_record_delete.take() {
            self.dirty = true;
            let confirmed = k.code == KeyCode::Enter
                || chord == Chord::new(KeyCode::Char('y'), KeyModifiers::empty());
            return if confirmed {
                self.apply_local_import_record_delete(session_id)
            } else {
                Vec::new()
            };
        }

        if let Some(confirm) = self.overlays.pending_settings_confirm.take() {
            self.dirty = true;
            let confirmed = k.code == KeyCode::Enter
                || chord == Chord::new(KeyCode::Char('y'), KeyModifiers::empty());
            return if confirmed {
                self.settings_apply_confirm(confirm)
            } else {
                Vec::new()
            };
        }

        if self.library_ui.confirm_delete.is_some() {
            self.dirty = true;
            let confirmed = k.code == KeyCode::Enter
                || chord == Chord::new(KeyCode::Char('y'), KeyModifiers::empty());
            if confirmed {
                return self.confirm_delete_files_apply();
            }
            self.library_ui.confirm_delete = None;
            return Vec::new();
        }

        if self.library_ui.confirm_download.is_some() {
            self.dirty = true;
            let confirmed = k.code == KeyCode::Enter
                || chord == Chord::new(KeyCode::Char('y'), KeyModifiers::empty());
            if confirmed {
                return self.confirm_download_apply();
            }
            self.library_ui.confirm_download = None;
            return Vec::new();
        }

        if self.library_ui.confirm_playlist_delete.is_some() {
            self.dirty = true;
            let confirmed = k.code == KeyCode::Enter
                || chord == Chord::new(KeyCode::Char('y'), KeyModifiers::empty());
            if confirmed {
                return self.confirm_playlist_delete_apply();
            }
            self.library_ui.confirm_playlist_delete = None;
            return Vec::new();
        }

        if self.overlays.context_menu.is_some() {
            return self.on_key_context_menu(k);
        }

        // Legacy terminals report both Ctrl+Backspace and Ctrl+H as ^H; treat as Backspace in
        // text entry and consume elsewhere.
        if self.terminal_keyboard_mode == crate::terminal_keyboard::KeyboardInputMode::Legacy
            && chord == Chord::new(KeyCode::Char('h'), KeyModifiers::CONTROL)
            && self.keymap.legacy_ctrl_backspace_fallback_active()
        {
            if self.in_text_entry() {
                k.code = KeyCode::Backspace;
                chord = Chord::from(k);
            } else {
                return Vec::new();
            }
        }

        if self.backspace_reads_as_delete(chord, BACKSPACE_ALIASES_DELETE) {
            k.code = KeyCode::Delete;
            chord = Chord::from(k);
        }

        if self.playlist_picker.is_some() {
            return self.on_key_playlist_picker(k);
        }

        if !(self.in_text_entry() && chord.is_typeable())
            && matches!(
                self.keymap.global_action(chord),
                Some(Action::OpenContextMenu)
            )
        {
            return self.open_context_menu_for_keyboard();
        }

        if self.local_mode.find.refine_popup.open
            && self.active_search_surface() == ActiveSearchSurface::Local
        {
            return self.on_key_local_find_refine(k);
        }
        if self.search_filter.open && self.active_search_surface() != ActiveSearchSurface::Local {
            return self.on_key_search_filter(k);
        }

        if self.mode == Mode::Search
            && !self.overlays.help_visible
            && !self.overlays.mouse_help_visible
            && k.code == KeyCode::Enter
        {
            return if self.active_search_surface() == ActiveSearchSurface::Local {
                self.on_key_local_find(k)
            } else {
                self.on_key_search(k)
            };
        }

        if matches!(self.keymap.global_action(chord), Some(Action::Home)) {
            return self.go_home();
        }

        if !(self.in_text_entry() && chord.is_typeable())
            && let Some(action @ (Action::TextZoomIn | Action::TextZoomOut)) =
                self.keymap.global_action(chord)
        {
            return self.zoom_step(matches!(action, Action::TextZoomIn));
        }

        if let Some(cmds) = self.route_modal_key_contexts(k, chord) {
            return cmds;
        }

        // Route before globals because Shift+A overlaps ToggleAnimations.
        if self.mode == Mode::Library
            && self.local_dedicated_mode
            && !self.local_mode.ui.filter_editing
            && matches!(k.code, KeyCode::Char('A'))
            && (k.modifiers.is_empty() || k.modifiers == KeyModifiers::SHIFT)
        {
            return self.on_key_local(k);
        }

        if self.streaming_active()
            && !(self.in_text_entry() && chord.is_typeable())
            && let Some(action) = self.keymap.context_action(KeyContext::Station, chord)
        {
            return match action {
                Action::BanTrack => self.ban_current_track(),
                Action::BanArtist => self.ban_current_artist(),
                Action::OpenStationCard => self.open_station_card(),
                _ => Vec::new(),
            };
        }

        if let Some(cmds) = self.route_global_key_context(chord) {
            return cmds;
        }

        if self.queue_popup.open {
            return self.on_key_queue(k);
        }

        if self.bridges.ui_tier.get() == crate::ui::layout::UiTier::Mini
            && !self.mini_mode_owns_modal()
        {
            return self.on_key_player(k);
        }

        if self.local_dedicated_mode
            && !(self.in_text_entry() && chord.is_typeable())
            && matches!(
                self.keymap.action(KeyContext::LocalDeck, chord),
                Some(Action::OpenLocalFind)
            )
        {
            return self.navigate_to(Mode::Search);
        }

        self.route_mode_key_context(k)
    }

    fn route_modal_key_contexts(&mut self, k: KeyEvent, chord: Chord) -> Option<Vec<Cmd>> {
        if self.overlays.listening.is_some() {
            if matches!(self.keymap.global_action(chord), Some(Action::Quit)) {
                return Some(self.quit_app());
            }
            return Some(self.listening_key(k, chord));
        }
        if self.overlays.station_card.is_some() {
            if matches!(self.keymap.global_action(chord), Some(Action::Quit)) {
                return Some(self.quit_app());
            }
            return Some(self.station_card_key(k, chord));
        }

        if self.overlays.help_visible {
            if matches!(self.keymap.global_action(chord), Some(Action::Quit)) {
                return Some(self.quit_app());
            }
            if self.scroll_help_overlay(chord) {
                return Some(Vec::new());
            }
            let close = matches!(self.keymap.global_action(chord), Some(Action::ToggleHelp))
                || k.code == KeyCode::Esc
                || matches!(
                    self.keymap.action(KeyContext::Common, chord),
                    Some(Action::Back)
                );
            if close {
                self.overlays.help_visible = false;
                self.dirty = true;
            }
            return Some(Vec::new());
        }

        if self.overlays.mouse_help_visible {
            if matches!(self.keymap.global_action(chord), Some(Action::Quit)) {
                return Some(self.quit_app());
            }
            if self.scroll_help_overlay(chord) {
                return Some(Vec::new());
            }
            let close = k.code == KeyCode::Esc
                || matches!(
                    self.keymap.action(KeyContext::Common, chord),
                    Some(Action::Back)
                );
            if close {
                self.overlays.mouse_help_visible = false;
                self.dirty = true;
            }
            return Some(Vec::new());
        }

        if self.overlays.about_visible {
            if matches!(self.keymap.global_action(chord), Some(Action::Quit)) {
                return Some(self.quit_app());
            }
            let close = matches!(self.keymap.global_action(chord), Some(Action::ToggleAbout))
                || k.code == KeyCode::Esc
                || matches!(
                    self.keymap.action(KeyContext::Common, chord),
                    Some(Action::Back)
                );
            if close {
                self.overlays.about_visible = false;
                self.dirty = true;
            }
            return Some(Vec::new());
        }

        if self.overlays.now_playing_overlay.is_some() {
            if matches!(self.keymap.global_action(chord), Some(Action::Quit)) {
                return Some(self.quit_app());
            }
            match self.keymap.context_action(KeyContext::NowPlaying, chord) {
                Some(Action::NowPlayingFavorite) => return Some(self.now_playing_favorite()),
                Some(Action::NowPlayingAskAi) => return Some(self.now_playing_ask_ai()),
                _ => {}
            }
            let close = matches!(
                self.keymap.action(KeyContext::Player, chord),
                Some(Action::IdentifyNowPlaying)
            ) || k.code == KeyCode::Esc
                || k.code == KeyCode::Enter
                || matches!(
                    self.keymap.action(KeyContext::Common, chord),
                    Some(Action::Back)
                );
            if close {
                self.close_now_playing_overlay();
            }
            return Some(Vec::new());
        }

        if self.overlays.recordings_browser.is_some() {
            if matches!(self.keymap.global_action(chord), Some(Action::Quit)) {
                return Some(self.quit_app());
            }
            return Some(self.recordings_browser_key(k));
        }

        if self.overlays.audio_output_picker.is_some() {
            return Some(self.audio_output_picker_key(k));
        }

        // Capture here (not only in Settings) because this popup renders at the top level.
        if self.overlays.recording_settings.is_some() {
            if matches!(self.keymap.global_action(chord), Some(Action::Quit)) {
                return Some(self.quit_app());
            }
            return Some(self.recording_settings_key(k));
        }

        if self.overlays.why_gem_video_id.is_some() {
            if matches!(self.keymap.global_action(chord), Some(Action::Quit)) {
                return Some(self.quit_app());
            }
            let close = matches!(self.keymap.global_action(chord), Some(Action::WhyAi))
                || k.code == KeyCode::Esc
                || matches!(
                    self.keymap.action(KeyContext::Common, chord),
                    Some(Action::Back)
                );
            if close {
                self.close_why_gem();
            }
            return Some(Vec::new());
        }

        None
    }

    pub(in crate::app) fn route_global_key_context(&mut self, chord: Chord) -> Option<Vec<Cmd>> {
        if !(self.in_text_entry() && chord.is_typeable())
            && let Some(action) = self.keymap.global_action(chord)
        {
            match action {
                Action::OpenBookmarks => return Some(self.open_listening(ListeningTab::Bookmarks)),
                Action::OpenDjPresets => return Some(self.open_listening(ListeningTab::Presets)),
                Action::OpenPassport => return Some(self.open_listening(ListeningTab::Passport)),
                Action::ToggleHelp => {
                    self.overlays.help_visible = true;
                    self.bridges.help_scroll.reset();
                    self.dirty = true;
                    return Some(Vec::new());
                }
                Action::OpenCommandPalette => {
                    self.open_command_palette();
                    return Some(Vec::new());
                }
                Action::ToggleAbout => {
                    self.overlays.about_visible = true;
                    self.dirty = true;
                    return Some(Vec::new());
                }
                Action::WhyAi => {
                    self.open_selected_why_gem();
                    return Some(Vec::new());
                }
                Action::ToggleAnimations => return Some(self.toggle_animations()),
                Action::ToggleControlBox => return Some(self.toggle_control_box()),
                Action::ToggleZoomWheelLock => return Some(self.toggle_zoom_wheel_lock()),
                Action::ToggleStreaming => {
                    if self.local_dedicated_mode {
                        self.status.text = t!(
                            "Autoplay stays off in Local Deck",
                            "로컬 덱에서는 자동재생이 꺼져 있어요",
                            "ローカルデッキでは自動再生はオフのままです"
                        )
                        .to_owned();
                        self.dirty = true;
                        return Some(Vec::new());
                    }
                    if self.radio_dedicated_mode {
                        self.status.text = t!(
                            "Autoplay stays off in Radio mode",
                            "라디오 모드에서는 자동재생이 꺼져 있어요",
                            "ラジオモードでは自動再生はオフのままです"
                        )
                        .to_owned();
                        self.dirty = true;
                        return Some(Vec::new());
                    }
                    let Some(transition) = self.apply_playback_mode(
                        PlaybackModeAction::SetStreaming(!self.autoplay_streaming),
                    ) else {
                        return Some(Vec::new());
                    };
                    let enabling = transition.state.autoplay_streaming;
                    self.status.text = format!(
                        "{}: {}",
                        t!("Autoplay", "자동재생", "自動再生"),
                        if enabling { "✓" } else { "✗" }
                    );
                    self.dirty = true;
                    let mut cmds = vec![self.save_playback_modes_cmd()];
                    if enabling {
                        cmds.extend(self.maybe_autoplay_extend());
                    }
                    return Some(cmds);
                }
                Action::Quit => {
                    return Some(self.quit_app());
                }
                Action::Home => return Some(self.go_home()),
                _ => {}
            }
        }

        None
    }

    fn route_mode_key_context(&mut self, k: KeyEvent) -> Vec<Cmd> {
        match self.mode {
            Mode::Player => self.on_key_player(k),
            Mode::Search if self.active_search_surface() == ActiveSearchSurface::Local => {
                self.on_key_local_find(k)
            }
            Mode::Search => self.on_key_search(k),
            Mode::Library if self.local_dedicated_mode => self.on_key_local(k),
            Mode::Library => self.on_key_library(k),
            Mode::Settings => self.on_key_settings(k),
            Mode::Ai => self.on_key_ai(k),
            Mode::Artist => self.on_key_artist(k),
        }
    }

    fn mini_mode_owns_modal(&self) -> bool {
        match self.mode {
            Mode::Settings => {
                self.personal_state.sync_ui.modal_open()
                    || self.overlays.spotify_picker.is_some()
                    || self.settings.as_ref().is_some_and(|s| {
                        s.spotify_import_mode_dropdown.is_some() || s.color_picker.is_some()
                    })
            }
            Mode::Library => !self.local_dedicated_mode && self.library_ui.create_input.is_some(),
            _ => false,
        }
    }

    fn lyrics_repeat_has_keyboard(&self, key: KeyEvent) -> bool {
        self.mode == Mode::Player
            && self.bridges.ui_tier.get() != crate::ui::layout::UiTier::Mini
            && self.art_overlay_mask() == 0
            && self.local_mode.pending_confirm.is_none()
            && self.overlays.spotify_picker.is_none()
            && self.overlays.now_playing_overlay.is_none()
            && self.overlays.recording_settings.is_none()
            && self.overlays.recordings_browser.is_none()
            && matches!(
                self.keymap
                    .context_action(KeyContext::Player, Chord::from(key)),
                Some(Action::LyricsDelayEarlier | Action::LyricsDelayLater)
            )
    }

    // Render clamps the offset to the sheet height, so usize::MAX means unclamped.
    fn scroll_help_overlay(&mut self, chord: crate::keymap::Chord) -> bool {
        let scroll = &self.bridges.help_scroll;
        let page = scroll.viewport().max(1);
        match self.keymap.action(KeyContext::Common, chord) {
            Some(Action::MoveUp) => scroll.wheel(true, 1, usize::MAX),
            Some(Action::MoveDown) => scroll.wheel(false, 1, usize::MAX),
            Some(Action::PageUp) => scroll.wheel(true, page, usize::MAX),
            Some(Action::PageDown) => scroll.wheel(false, page, usize::MAX),
            Some(Action::JumpTop) => scroll.set_offset(0, usize::MAX),
            Some(Action::JumpBottom) => scroll.wheel(false, usize::MAX / 2, usize::MAX),
            _ => return false,
        }
        self.dirty = true;
        true
    }

    // Excludes Player so a held Backspace cannot drain the queue unseen.
    pub(in crate::app) fn backspace_reads_as_delete(
        &self,
        chord: Chord,
        platform_alias: bool,
    ) -> bool {
        if !platform_alias
            || chord != Chord::new(KeyCode::Backspace, KeyModifiers::empty())
            || self.overlay_text_entry()
            || self.playlist_picker.is_some()
            || self.keymap.binds_beyond_delete_char(chord)
        {
            return false;
        }
        if self.overlays.listening.is_some() || self.queue_popup.open {
            return true;
        }
        self.mode == Mode::Library
            && !self.mode_text_entry()
            && self.bridges.ui_tier.get() != crate::ui::layout::UiTier::Mini
    }

    pub(in crate::app) fn in_text_entry(&self) -> bool {
        self.overlay_text_entry() || self.mode_text_entry()
    }

    fn overlay_text_entry(&self) -> bool {
        if self
            .overlays
            .listening
            .as_ref()
            .is_some_and(|dialog| dialog.editing.is_some())
        {
            return true;
        }
        if self.overlays.station_card.is_some() {
            return true;
        }
        if self.atlas_active() && self.radio_mode.atlas.search_editing {
            return true;
        }
        if matches!(
            self.personal_state.sync_ui.wizard.as_ref(),
            Some(SyncWizard::Setup { .. } | SyncWizard::Join { .. } | SyncWizard::Recovery(_))
        ) {
            return true;
        }
        if self
            .overlays
            .audio_output_picker
            .as_ref()
            .is_some_and(|picker| picker.editing_manual)
            || self
                .overlays
                .recording_settings
                .as_ref()
                .is_some_and(|settings| settings.editing_dir)
        {
            return true;
        }
        if self
            .playlist_picker
            .as_ref()
            .is_some_and(|p| p.naming.is_some())
        {
            return true;
        }
        self.search_filter.open
    }

    fn mode_text_entry(&self) -> bool {
        match self.mode {
            Mode::Search if self.active_search_surface() == ActiveSearchSurface::Local => {
                self.local_mode.find.focus == LocalFindFocus::Input
            }
            Mode::Search => self.search.focus == SearchFocus::Input,
            Mode::Ai => self.ai.focus == AiFocus::Input,
            Mode::Settings => self.settings.as_ref().is_some_and(|s| s.editing_text),
            Mode::Library => {
                if self.local_dedicated_mode {
                    self.local_mode.ui.filter_editing
                } else {
                    self.library_ui.filter_editing || self.library_ui.create_input.is_some()
                }
            }
            _ => false,
        }
    }

    pub fn should_scrub_ime_preedit(&self) -> bool {
        !self.in_text_entry() && self.ime_scrub_burst > 0
    }

    pub fn arm_ime_scrub_burst(&mut self) {
        self.ime_scrub_burst = super::IME_SCRUB_BURST_TICKS;
    }

    pub fn consume_ime_scrub_tick(&mut self) {
        self.ime_scrub_burst = self.ime_scrub_burst.saturating_sub(1);
    }
}
