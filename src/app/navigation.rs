use super::*;

impl App {
    pub fn active_search_surface(&self) -> ActiveSearchSurface {
        if self.local_dedicated_mode {
            ActiveSearchSurface::Local
        } else if self.radio_dedicated_mode {
            ActiveSearchSurface::Radio
        } else {
            ActiveSearchSurface::Normal
        }
    }

    pub fn help_footer(&self) -> String {
        format!(
            "{}  {}",
            self.keymap.label_for_display(
                KeyContext::Global,
                Action::ToggleHelp,
                self.retro_mode()
            ),
            crate::t!("keybindings", "단축키", "ショートカット")
        )
    }

    pub(in crate::app) fn go_home(&mut self) -> Vec<Cmd> {
        if self.mode == Mode::Settings {
            self.finish_settings_text_edit();
            return self.close_settings_for_home();
        }
        self.overlays.help_visible = false;
        self.overlays.mouse_help_visible = false;
        self.dropdowns.eq_open = false;
        self.dropdowns.streaming_open = false;
        self.dropdowns.search_source_open = false;
        self.queue_popup.open = false;
        self.search_filter.close();
        self.library_ui.confirm_delete = None;
        self.library_ui.confirm_download = None;
        self.local_mode.pending_organize_confirm = None;
        self.local_mode.pending_accept_all_confirm = None;
        self.local_mode.pending_import_record_delete = None;
        self.playlist_picker = None;
        // Settings overlays render top-level but route only in Settings; clear here so they cannot linger unreachable.
        self.overlays.recording_settings = None;
        self.overlays.recordings_browser = None;
        self.overlays.spotify_picker = None;
        self.overlays.audio_output_picker = None;
        self.close_atlas();
        self.reset_playlist_ui_state();
        self.search.select_all = false;
        self.ai.select_all = false;
        self.mode = Mode::Player;
        self.dirty = true;
        Vec::new()
    }

    pub(in crate::app) fn quit_app(&mut self) -> Vec<Cmd> {
        if self.mode == Mode::Settings {
            self.finish_settings_text_edit();
            return self.close_settings_for_quit();
        }
        self.overlays.help_visible = false;
        self.overlays.mouse_help_visible = false;
        self.should_quit = true;
        Vec::new()
    }

    pub(in crate::app) fn page_step(&self) -> usize {
        let rows = self.bridges.list_viewport_rows.get() as usize;
        if rows <= 1 {
            DEFAULT_PAGE_ROWS
        } else {
            rows - 1
        }
    }

    pub(in crate::app) fn nav_repeat_step(&mut self, action: Action) -> usize {
        self.nav_repeat_step_at(Instant::now(), action)
    }

    pub(in crate::app) fn nav_repeat_step_at(&mut self, now: Instant, action: Action) -> usize {
        let held_on = self.interaction.nav_repeat.action == Some(action)
            && self
                .interaction
                .nav_repeat
                .last
                .is_some_and(|t| now.duration_since(t) <= NAV_REPEAT_GAP);
        if !held_on {
            self.interaction.nav_repeat.started = Some(now);
        }
        self.interaction.nav_repeat.action = Some(action);
        self.interaction.nav_repeat.last = Some(now);
        let held = self
            .interaction
            .nav_repeat
            .started
            .map_or(Duration::ZERO, |s| now.duration_since(s));
        nav_step_for_hold(held)
    }

    pub(in crate::app) fn navigate_to(&mut self, mode: Mode) -> Vec<Cmd> {
        if self.mode == Mode::Settings && mode != Mode::Settings {
            self.finish_settings_text_edit();
            return self.close_settings_for_navigation(mode);
        }
        self.overlays.help_visible = false;
        self.overlays.mouse_help_visible = false;
        self.dropdowns.eq_open = false;
        self.dropdowns.streaming_open = false;
        self.dropdowns.search_source_open = false;
        self.queue_popup.open = false;
        self.search_filter.close();
        self.library_ui.confirm_delete = None;
        self.library_ui.confirm_download = None;
        self.local_mode.pending_organize_confirm = None;
        self.local_mode.pending_accept_all_confirm = None;
        self.local_mode.pending_import_record_delete = None;
        self.library_ui.create_input = None;
        self.library_ui.confirm_playlist_delete = None;
        self.playlist_picker = None;
        self.search.select_all = false;
        self.ai.select_all = false;
        if self.mode == mode {
            if mode == Mode::Search && self.active_search_surface() == ActiveSearchSurface::Local {
                return self.open_local_find();
            }
            self.dirty = true;
            return Vec::new();
        }
        if self.mode == Mode::Artist {
            self.search.artist = None;
        }
        match mode {
            Mode::Player => self.mode = Mode::Player,
            Mode::Search if self.active_search_surface() == ActiveSearchSurface::Local => {
                return self.open_local_find();
            }
            Mode::Search => {
                self.mode = Mode::Search;
                self.search.focus = SearchFocus::Input;
                self.search.input_cursor = TextCursor::at_end(&self.search.input);
                let search = self.search_config_for_mode();
                self.search.source = search.normalized_source(self.search.source);
            }
            Mode::Library => {
                self.mode = Mode::Library;
                if !self.library_tab_available(self.library_ui.tab) {
                    self.library_ui.tab = self.library_tabs()[0];
                }
                self.reset_playlist_ui_state();
                self.clear_library_filter();
                if self.effective_library_tab() == LibraryTab::Playlists {
                    self.hint_playlist_create();
                }
            }
            Mode::Settings => self.open_settings(),
            Mode::Ai => self.enter_ai(),
            Mode::Artist => {}
        }
        self.dirty = true;
        Vec::new()
    }

    pub(in crate::app) fn settings_select_tab(&mut self, index: usize) -> Vec<Cmd> {
        let mut entered_sync = false;
        if let Some(st) = self.settings.as_mut()
            && let Some(&tab) = SettingsTab::ALL.get(index)
        {
            st.tab = tab;
            entered_sync = tab == SettingsTab::Sync;
            st.row = 0;
            st.editing_text = false;
            st.capturing = None;
            self.bridges.reset_settings_scroll();
            self.dirty = true;
        }
        if entered_sync {
            self.select_sync_area(self.server.settings.area)
        } else {
            Vec::new()
        }
    }

    pub(in crate::app) fn settings_focus_row(&mut self, row: usize) {
        // Finish edits before moving focus: a secret editor clears its buffer and stashes the old key
        // in secret_restore, which must be restored while the cursor is still on that row.
        self.finish_settings_text_edit();
        if let Some(st) = self.settings.as_mut() {
            let fields = st.fields();
            if !fields.is_empty() {
                st.row = row.min(fields.len() - 1);
            }
            st.editing_text = false;
            self.dirty = true;
        }
    }
}
