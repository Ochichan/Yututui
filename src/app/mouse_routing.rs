use super::*;

impl App {
    pub(in crate::app) fn blocking_modal_open(&self) -> bool {
        self.overlays.help_visible
            || self.overlays.mouse_help_visible
            || self.overlays.command_palette.is_some()
            || self.overlays.about_visible
            || self.overlays.why_gem_video_id.is_some()
            || self.overlays.station_card.is_some()
            || self.overlays.listening.is_some()
            || self.overlays.key_conflict.is_some()
            || self.overlays.pending_settings_confirm.is_some()
            || self.overlays.spotify_picker.is_some()
            || self.overlays.recordings_browser.is_some()
            || self.overlays.recording_settings.is_some()
            || self.radio_mode.pending_radio_mode_confirm.is_some()
            || self.local_mode.pending_confirm.is_some()
            || self.local_mode.find.pending_bulk_confirm.is_some()
            || self.local_mode.find.pending_rebuild_confirm
            || self.local_mode.find.refine_popup.open
            || self.local_import_confirmation_open()
            || self.server.library.playlist_modal_open()
            || self.library_ui.confirm_delete.is_some()
            || self.library_ui.confirm_playlist_delete.is_some()
            || self.library_ui.create_input.is_some()
            || self.playlist_picker.is_some()
    }

    pub(in crate::app) fn route_mouse_click(
        &mut self,
        col: u16,
        row: u16,
        multi: bool,
    ) -> Vec<Cmd> {
        if self.server.settings.modal_open() {
            return match self.mouse_target_at(col, row) {
                Some(
                    target @ (MouseTarget::MusicServerWizardField(_)
                    | MouseTarget::MusicServerWizardPrimary
                    | MouseTarget::MusicServerWizardSecondary
                    | MouseTarget::MusicServerWizardReveal),
                ) => self.on_music_server_wizard_mouse_target(target),
                _ => Vec::new(),
            };
        }
        if self.personal_state.sync_ui.modal_open() {
            return match self.mouse_target_at(col, row) {
                Some(
                    target @ (MouseTarget::SyncWizardField(_)
                    | MouseTarget::SyncWizardPrimary
                    | MouseTarget::SyncWizardSecondary
                    | MouseTarget::SyncWizardReveal),
                ) => self.on_sync_wizard_mouse_target(target),
                _ => Vec::new(),
            };
        }
        if self.server.library.playlist_create.is_some() {
            return match self.mouse_target_at(col, row) {
                Some(
                    target @ (MouseTarget::ConfirmServerPlaylistCreate
                    | MouseTarget::CancelServerPlaylistCreate),
                ) => self.on_mouse_target(target),
                _ => self.cancel_server_playlist_create(),
            };
        }
        if self.server.library.playlist_recovery.is_some() {
            return match self.mouse_target_at(col, row) {
                Some(
                    target @ (MouseTarget::ConfirmServerPlaylistRecovery
                    | MouseTarget::CancelServerPlaylistRecovery),
                ) => self.on_mouse_target(target),
                _ => self.cancel_server_playlist_recovery(),
            };
        }
        if self.server.library.playlist_preview.is_some() {
            return match self.mouse_target_at(col, row) {
                Some(
                    target @ (MouseTarget::ConfirmServerPlaylistPreview
                    | MouseTarget::CancelServerPlaylistPreview),
                ) => self.on_mouse_target(target),
                _ => self.cancel_server_playlist_preview(),
            };
        }
        if self.tool_setup.is_some() {
            return self
                .mouse_target_at(col, row)
                .map_or_else(Vec::new, |target| self.activate_tool_setup(target));
        }
        if !self.beginner_higher_overlay_open()
            && let Some(MouseTarget::Onboarding(action)) = self.mouse_target_at(col, row)
        {
            return self.activate_onboarding(action);
        }
        self.cancel_seekbar_scrub();
        self.interaction.recording_drag = None;
        self.interaction.context_menu_press = false;
        self.interaction.context_menu_click = None;
        self.interaction.color_picker_click = None;
        self.interaction.why_gem_click = None;
        self.interaction.pending_double_click_selection = None;
        if let Some(cmds) = self.audio_output_picker_mouse_click(col, row) {
            return cmds;
        }
        if self.overlays.why_gem_video_id.is_some() {
            self.interaction.why_gem_click = Some((col, row));
            if !matches!(
                self.mouse_target_at(col, row),
                Some(MouseTarget::WhyGemCard)
            ) {
                self.close_why_gem();
            }
            return Vec::new();
        }
        if self.overlays.command_palette.is_some() {
            return self.on_mouse_command_palette(col, row);
        }
        if self.overlays.listening.is_some() {
            return match self.mouse_target_at(col, row) {
                Some(MouseTarget::Listening(action)) => self.listening_mouse(action),
                _ => Vec::new(),
            };
        }
        if self.overlays.station_card.is_some() {
            if !matches!(
                self.mouse_target_at(col, row),
                Some(MouseTarget::StationCard)
            ) {
                self.close_station_card();
            }
            return Vec::new();
        }
        if self.overlays.context_menu.is_some() {
            self.interaction.context_menu_press = true;
            self.interaction.context_menu_click = Some((col, row));
            if let Some(MouseTarget::ContextMenuItem(index)) = self.mouse_target_at(col, row) {
                return self.activate_context_menu_item(index);
            }
            self.overlays.context_menu = None;
            self.dirty = true;
            return Vec::new();
        }
        if self.overlays.key_conflict.take().is_some() {
            self.dirty = true;
            return Vec::new();
        }
        if self.radio_mode.pending_radio_mode_confirm.is_some() {
            match self.mouse_target_at(col, row) {
                Some(t @ (MouseTarget::ConfirmRadioMode | MouseTarget::CancelRadioMode)) => {
                    return self.on_mouse_target(t);
                }
                _ => {
                    self.radio_mode.pending_radio_mode_confirm = None;
                    self.dirty = true;
                    return Vec::new();
                }
            }
        }
        if self.local_mode.pending_confirm.is_some() {
            match self.mouse_target_at(col, row) {
                Some(t @ (MouseTarget::ConfirmLocalMode | MouseTarget::CancelLocalMode)) => {
                    return self.on_mouse_target(t);
                }
                _ => {
                    self.cancel_local_mode_switch();
                    return Vec::new();
                }
            }
        }
        if let Some(cmds) = self.intercept_local_import_modal_mouse_click(col, row) {
            return cmds;
        }
        if self.overlays.now_playing_overlay.is_some() {
            match self.mouse_target_at(col, row) {
                Some(
                    t @ (MouseTarget::NowPlayingFavorite
                    | MouseTarget::NowPlayingAskAi
                    | MouseTarget::CloseNowPlaying),
                ) => {
                    return self.on_mouse_target(t);
                }
                _ => {
                    self.close_now_playing_overlay();
                    return Vec::new();
                }
            }
        }
        if self.overlays.pending_settings_confirm.is_some() {
            match self.mouse_target_at(col, row) {
                Some(t @ (MouseTarget::ConfirmSettings | MouseTarget::CancelSettings)) => {
                    return self.on_mouse_target(t);
                }
                _ => {
                    self.overlays.pending_settings_confirm = None;
                    self.dirty = true;
                    return Vec::new();
                }
            }
        }
        if self.library_ui.confirm_delete.is_some() {
            match self.mouse_target_at(col, row) {
                Some(t @ (MouseTarget::ConfirmDelete | MouseTarget::CancelDelete)) => {
                    return self.on_mouse_target(t);
                }
                _ => {
                    self.library_ui.confirm_delete = None;
                    self.dirty = true;
                    return Vec::new();
                }
            }
        }
        if self.library_ui.confirm_download.is_some() {
            match self.mouse_target_at(col, row) {
                Some(t @ (MouseTarget::ConfirmDownload | MouseTarget::CancelDownload)) => {
                    return self.on_mouse_target(t);
                }
                _ => {
                    self.library_ui.confirm_download = None;
                    self.dirty = true;
                    return Vec::new();
                }
            }
        }
        if self.library_ui.confirm_playlist_delete.is_some() {
            match self.mouse_target_at(col, row) {
                Some(
                    t @ (MouseTarget::ConfirmPlaylistDelete | MouseTarget::CancelPlaylistDelete),
                ) => {
                    return self.on_mouse_target(t);
                }
                _ => {
                    self.library_ui.confirm_playlist_delete = None;
                    self.dirty = true;
                    return Vec::new();
                }
            }
        }
        if self.playlist_picker.is_some() {
            match self.mouse_target_at(col, row) {
                Some(
                    t @ (MouseTarget::PlaylistPickRow(_)
                    | MouseTarget::ConfirmPickerCreate
                    | MouseTarget::CancelPickerCreate),
                ) => {
                    return self.on_mouse_target(t);
                }
                _ => {
                    self.playlist_picker = None;
                    self.dirty = true;
                    return Vec::new();
                }
            }
        }
        if self.overlays.spotify_picker.is_some() {
            match self.mouse_target_at(col, row) {
                Some(t @ MouseTarget::SpotifyPickRow(_)) => return self.on_mouse_target(t),
                _ => {
                    self.overlays.spotify_picker = None;
                    self.dirty = true;
                    return Vec::new();
                }
            }
        }
        if self.library_ui.create_input.is_some() {
            match self.mouse_target_at(col, row) {
                Some(
                    t @ (MouseTarget::ConfirmPlaylistCreate | MouseTarget::CancelPlaylistCreate),
                ) => {
                    return self.on_mouse_target(t);
                }
                _ => {
                    self.library_ui.create_input = None;
                    self.dirty = true;
                    return Vec::new();
                }
            }
        }
        if self.sleep.popup.is_some() {
            match self.mouse_target_at(col, row) {
                Some(t @ (MouseTarget::ConfirmSleepTimer | MouseTarget::CancelSleepTimer)) => {
                    return self.on_mouse_target(t);
                }
                _ => {
                    self.sleep.popup = None;
                    self.dirty = true;
                    return Vec::new();
                }
            }
        }
        if let Some(commands) = self.local_find_mouse_modal(col, row) {
            return commands;
        }
        if self.search_filter.open && self.active_search_surface() != ActiveSearchSurface::Local {
            let inside = self
                .search_filter
                .rect
                .get()
                .is_some_and(|r| rect_contains(r, col, row));
            if !inside {
                self.search_filter.close();
                self.interaction.drag_scrollbar = None;
                self.dirty = true;
                return Vec::new();
            }
            match self.mouse_region_at(col, row) {
                Some(MouseButtonRegion {
                    target: MouseTarget::Scrollbar(ScrollSurface::SearchFilter),
                    rect,
                }) => return self.on_scrollbar_press(ScrollSurface::SearchFilter, rect, row),
                Some(MouseButtonRegion {
                    target: t @ MouseTarget::SearchFilterRow(_),
                    ..
                }) => return self.on_mouse_target(t),
                _ => return Vec::new(),
            }
        }
        if self.overlays.help_visible {
            self.overlays.help_visible = false;
            self.dirty = true;
            return Vec::new();
        }
        if self.overlays.mouse_help_visible {
            self.overlays.mouse_help_visible = false;
            self.dirty = true;
            return Vec::new();
        }
        if self.overlays.about_visible {
            if let Some(t @ (MouseTarget::AboutLink | MouseTarget::AboutUpdateLink)) =
                self.mouse_target_at(col, row)
            {
                return self.on_mouse_target(t);
            }
            self.overlays.about_visible = false;
            self.dirty = true;
            return Vec::new();
        }
        if self.overlays.recordings_browser.is_some() {
            let inside = self
                .overlays
                .recordings_browser
                .as_ref()
                .and_then(|b| b.rect.get())
                .is_some_and(|r| rect_contains(r, col, row));
            if !inside {
                self.overlays.recordings_browser = None;
                self.dirty = true;
                return Vec::new();
            }
            if let Some(MouseTarget::RecordingBrowseRow(i)) = self.mouse_target_at(col, row) {
                if let Some(b) = self.overlays.recordings_browser.as_mut() {
                    b.selected = i;
                }
                self.dirty = true;
            }
            return Vec::new();
        }
        if self.overlays.recording_settings.is_some() {
            let inside = self
                .overlays
                .recording_settings
                .as_ref()
                .and_then(|p| p.rect.get())
                .is_some_and(|r| rect_contains(r, col, row));
            if !inside {
                self.overlays.recording_settings = None;
                self.dirty = true;
                return Vec::new();
            }
            match self.mouse_region_at(col, row).map(|r| (r.target, r.rect)) {
                Some((MouseTarget::RecordingChange { row: i, delta }, _)) => {
                    if let Some(p) = self.overlays.recording_settings.as_mut() {
                        p.row = i;
                    }
                    self.dirty = true;
                    return self.recording_settings_adjust(delta);
                }
                Some((MouseTarget::RecordingSlider(i), rect)) => {
                    if let Some(p) = self.overlays.recording_settings.as_mut() {
                        p.row = i;
                    }
                    self.interaction.recording_drag = Some((i, rect));
                    self.dirty = true;
                    return self.recording_slider_set(i, col, rect);
                }
                Some((MouseTarget::RecordingRow(i), _)) => {
                    if let Some(p) = self.overlays.recording_settings.as_mut() {
                        p.row = i;
                    }
                    self.dirty = true;
                    // Rows 3/5/6 (folder/notify/browse) activate on bare click; others use arrows/sliders.
                    if matches!(i, 3 | 5 | 6) {
                        return self.recording_settings_confirm();
                    }
                    return Vec::new();
                }
                _ => {}
            }
            return Vec::new();
        }
        if self.queue_popup.open {
            let inside = self
                .queue_popup
                .rect
                .get()
                .is_some_and(|r| rect_contains(r, col, row));
            if !inside {
                self.queue_popup.open = false;
                self.interaction.drag_selection = None;
                self.interaction.drag_scrollbar = None;
                self.dirty = true;
                return Vec::new();
            }
            match self.mouse_region_at(col, row) {
                Some(MouseButtonRegion {
                    target: MouseTarget::Scrollbar(ScrollSurface::Queue),
                    rect,
                }) => return self.on_scrollbar_press(ScrollSurface::Queue, rect, row),
                Some(MouseButtonRegion {
                    target:
                        t @ (MouseTarget::QueueRow(_)
                        | MouseTarget::QueueWhyGem(_)
                        | MouseTarget::QueueDel(_)),
                    ..
                }) => {
                    if matches!(&t, MouseTarget::QueueWhyGem(_)) {
                        self.interaction.why_gem_click = Some((col, row));
                    }
                    return self.on_mouse_target(t);
                }
                _ => return Vec::new(),
            }
        }
        if let Some(region) = self.mouse_region_at(col, row) {
            if let Some(commands) = self.on_any_scrollbar_press(&region.target, region.rect, row) {
                return commands;
            }
            if matches!(region.target, MouseTarget::SettingsColorSwatch(_)) {
                self.interaction.color_picker_click = Some((col, row));
            }
            if matches!(&region.target, MouseTarget::Global(Action::WhyAi)) {
                self.interaction.why_gem_click = Some((col, row));
            }
            if let MouseTarget::Atlas(target) = region.target {
                return self.atlas_mouse_target(target, col, row);
            }
            if multi && let MouseTarget::ListRow(i) = region.target {
                match self.mode {
                    Mode::Search => return self.search_toggle_pick(i),
                    Mode::Library if !self.local_dedicated_mode => {
                        return self.library_toggle_pick(i);
                    }
                    _ => {}
                }
            }
            return self.on_mouse_target(region.target);
        }
        if self.dropdowns.eq_open
            || self.dropdowns.streaming_open
            || self.dropdowns.search_source_open
            || self
                .settings
                .as_ref()
                .is_some_and(|st| st.spotify_import_mode_dropdown.is_some())
        {
            self.dropdowns.eq_open = false;
            self.dropdowns.streaming_open = false;
            self.dropdowns.search_source_open = false;
            self.settings_close_spotify_import_mode_dropdown();
            self.dirty = true;
            return Vec::new();
        }
        if !self.player_controls_live() {
            return Vec::new();
        }
        if let Some(area) = self.hits.seekbar_rect()
            && let Some(dur) = self.playback.duration
            && dur.is_finite()
            && dur > 0.0
            && area.width > 0
            && rect_contains(area, col, row)
        {
            self.begin_seekbar_scrub(col, area, dur);
            return Vec::new();
        }
        Vec::new()
    }

    pub(in crate::app) fn route_mouse_target(&mut self, target: MouseTarget) -> Vec<Cmd> {
        match target {
            target @ (MouseTarget::LyricsLine { .. }
            | MouseTarget::LyricsDelayHandle { .. }
            | MouseTarget::LyricsDelayEarlier { .. }
            | MouseTarget::LyricsDelayLater { .. }
            | MouseTarget::LyricsDelayBlock) => self.on_lyrics_mouse_target(target),
            MouseTarget::ContextMenuItem(_) => Vec::new(),
            MouseTarget::Atlas(_) => Vec::new(),
            target @ (MouseTarget::ToolSetupCopy
            | MouseTarget::ToolSetupGuide
            | MouseTarget::ToolSetupRetry
            | MouseTarget::ToolSetupLater) => self.activate_tool_setup(target),
            MouseTarget::Onboarding(action) => self.activate_onboarding(action),
            MouseTarget::WhyGemCard => Vec::new(),
            MouseTarget::StationCard => self.open_station_card(),
            MouseTarget::Listening(action) => self.listening_mouse(action),
            MouseTarget::Global(Action::OpenBookmarks) => {
                self.open_listening(ListeningTab::Bookmarks)
            }
            MouseTarget::Global(Action::OpenDjPresets) => {
                self.open_listening(ListeningTab::Presets)
            }
            MouseTarget::Global(Action::OpenPassport) => {
                self.open_listening(ListeningTab::Passport)
            }
            MouseTarget::Global(Action::ToggleHelp) => {
                self.overlays.help_visible = true;
                self.overlays.mouse_help_visible = false;
                self.bridges.help_scroll.reset();
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::Global(Action::OpenCommandPalette) => {
                self.open_command_palette();
                Vec::new()
            }
            MouseTarget::Global(Action::ToggleAnimations) => self.toggle_animations(),
            MouseTarget::Global(Action::ToggleControlBox) => self.toggle_control_box(),
            MouseTarget::Global(Action::WhyAi) => {
                self.open_selected_why_gem();
                Vec::new()
            }
            MouseTarget::Global(_) => Vec::new(),
            MouseTarget::Player(action) if self.player_controls_live() => {
                self.on_player_action(action)
            }
            MouseTarget::Player(_) => Vec::new(),
            MouseTarget::EqMenu if self.player_controls_live() => {
                self.dropdowns.streaming_open = false;
                self.dropdowns.search_source_open = false;
                self.dropdowns.eq_open = !self.dropdowns.eq_open;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::EqMenu => Vec::new(),
            MouseTarget::EqSelect(preset) if self.player_controls_live() => {
                self.select_eq_preset(preset)
            }
            MouseTarget::EqSelect(_) => Vec::new(),
            MouseTarget::StreamingMenu if self.player_controls_live() => {
                self.dropdowns.eq_open = false;
                self.dropdowns.search_source_open = false;
                self.dropdowns.streaming_open = !self.dropdowns.streaming_open;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::StreamingMenu => Vec::new(),
            MouseTarget::StreamingSelect(mode) if self.player_controls_live() => {
                self.select_streaming_mode(mode)
            }
            MouseTarget::StreamingSelect(_) => Vec::new(),
            MouseTarget::VolumeArea => Vec::new(),
            MouseTarget::Nav(mode) => self.navigate_to(mode),
            MouseTarget::SearchSubmit
                if self.mode == Mode::Search
                    && self.active_search_surface() != ActiveSearchSurface::Local =>
            {
                self.submit_search_query()
            }
            MouseTarget::SearchSubmit => Vec::new(),
            MouseTarget::SearchInput
                if self.mode == Mode::Search
                    && self.active_search_surface() != ActiveSearchSurface::Local =>
            {
                self.search.focus = SearchFocus::Input;
                self.search.select_all = false;
                self.search.input_cursor = TextCursor::at_end(&self.search.input);
                self.dropdowns.search_source_open = false;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::SearchInput => Vec::new(),
            MouseTarget::SearchFilterOpen
                if self.mode == Mode::Search
                    && self.active_search_surface() != ActiveSearchSurface::Local =>
            {
                self.open_search_filter()
            }
            MouseTarget::SearchFilterOpen => Vec::new(),
            MouseTarget::SearchFilterRow(i) if self.search_filter.open => {
                if i < self.search_filter.matches.len() {
                    self.search_filter.cursor = i;
                    self.dirty = true;
                }
                Vec::new()
            }
            MouseTarget::SearchFilterRow(_) => Vec::new(),
            MouseTarget::SearchSourceMenu if self.mode == Mode::Search => {
                self.dropdowns.eq_open = false;
                self.dropdowns.streaming_open = false;
                self.dropdowns.search_source_open = !self.dropdowns.search_source_open;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::SearchSourceMenu => Vec::new(),
            MouseTarget::SearchSourceSelect(source) if self.mode == Mode::Search => {
                self.select_search_source(source)
            }
            MouseTarget::SearchSourceSelect(_) => Vec::new(),
            MouseTarget::AiInput if self.mode == Mode::Ai => {
                self.ai.focus = AiFocus::Input;
                self.ai.select_all = false;
                self.ai.input_cursor = TextCursor::at_end(&self.ai.input);
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::AiInput => Vec::new(),
            MouseTarget::AiSubmit if self.mode == Mode::Ai => self.submit_ai_prompt(),
            MouseTarget::AiSubmit => Vec::new(),
            MouseTarget::AiModel if self.mode == Mode::Ai => self.cycle_ai_model_from_chat(),
            MouseTarget::AiModel => Vec::new(),
            MouseTarget::AiSuggestionRow(i) if self.mode == Mode::Ai => {
                if i < self.ai.suggestions.len() {
                    self.ai.suggestions_selected = i;
                    self.ai.focus = AiFocus::Suggestions;
                    self.dirty = true;
                }
                Vec::new()
            }
            MouseTarget::AiSuggestionRow(_) => Vec::new(),
            MouseTarget::AiTranscriptRow(i) if self.mode == Mode::Ai => {
                self.interaction.ai_transcript_drag = Some(AiTranscriptDrag {
                    anchor: i,
                    cursor: i,
                    moved: false,
                });
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::AiTranscriptRow(_) => Vec::new(),
            MouseTarget::LibraryTab(tab) if self.mode == Mode::Library => {
                if !self.library_tab_available(tab) {
                    return Vec::new();
                }
                self.library_ui.tab = tab;
                self.reset_playlist_ui_state();
                self.clear_library_filter();
                if tab == LibraryTab::Playlists {
                    self.hint_playlist_create();
                }
                self.interaction.drag_selection = None;
                self.interaction.drag_scrollbar = None;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::LibraryTab(_) => Vec::new(),
            MouseTarget::LibrarySource(source)
                if self.mode == Mode::Library && !self.local_dedicated_mode =>
            {
                self.select_library_source(source)
            }
            MouseTarget::LibrarySource(_) => Vec::new(),
            MouseTarget::ServerLibrarySection(section)
                if self.mode == Mode::Library
                    && self.server.library.source == LibrarySource::OpenSubsonic =>
            {
                self.select_server_library_section(section)
            }
            MouseTarget::ServerLibrarySection(_) => Vec::new(),
            MouseTarget::ServerLibraryRow { generation, index }
                if self.mode == Mode::Library
                    && self.server.library.source == LibrarySource::OpenSubsonic =>
            {
                self.select_server_library_row(generation, index);
                Vec::new()
            }
            MouseTarget::ServerLibraryRow { .. } => Vec::new(),
            MouseTarget::ServerLibraryBack { generation }
                if self.mode == Mode::Library
                    && self.server.library.source == LibrarySource::OpenSubsonic
                    && generation == self.server.library.generation =>
            {
                self.back_server_library()
            }
            MouseTarget::ServerLibraryBack { .. } => Vec::new(),
            MouseTarget::ServerLibraryPreviousPage { generation }
                if self.mode == Mode::Library
                    && self.server.library.source == LibrarySource::OpenSubsonic
                    && generation == self.server.library.generation =>
            {
                self.previous_server_library_page()
            }
            MouseTarget::ServerLibraryPreviousPage { .. } => Vec::new(),
            MouseTarget::ServerLibraryNextPage { generation }
                if self.mode == Mode::Library
                    && self.server.library.source == LibrarySource::OpenSubsonic
                    && generation == self.server.library.generation =>
            {
                self.next_server_library_page()
            }
            MouseTarget::ServerLibraryNextPage { .. } => Vec::new(),
            MouseTarget::LocalNav(i) if self.mode == Mode::Library && self.local_dedicated_mode => {
                let Some(section) = LocalSection::ALL.get(i).copied() else {
                    return Vec::new();
                };
                self.switch_local_section(section);
                Vec::new()
            }
            MouseTarget::LocalNav(_) => Vec::new(),
            MouseTarget::LocalRow(i) if self.mode == Mode::Library && self.local_dedicated_mode => {
                self.local_row_click(i)
            }
            MouseTarget::LocalRow(_) => Vec::new(),
            target @ (MouseTarget::LocalFindRow { .. }
            | MouseTarget::LocalFindInput
            | MouseTarget::LocalFindSubmit
            | MouseTarget::LocalFindRefineOpen
            | MouseTarget::LocalFindRefineRow(_)
            | MouseTarget::LocalFindLaunchpad { .. }
            | MouseTarget::ConfirmLocalFindBulk
            | MouseTarget::CancelLocalFindBulk
            | MouseTarget::ConfirmLocalFindRebuild
            | MouseTarget::CancelLocalFindRebuild) => self.on_local_find_mouse_target(target),
            MouseTarget::LocalImportDel(session_id)
                if self.mode == Mode::Library && self.local_dedicated_mode =>
            {
                self.request_local_import_record_delete_id(session_id)
            }
            MouseTarget::LocalImportDel(_) => Vec::new(),
            MouseTarget::MouseHelp => {
                self.overlays.help_visible = false;
                self.overlays.mouse_help_visible = true;
                self.bridges.help_scroll.reset();
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::SettingsTab(i) if self.mode == Mode::Settings => {
                self.settings_select_tab(i)
            }
            MouseTarget::SettingsTab(_) => Vec::new(),
            MouseTarget::SettingsSyncRow(index)
                if self.mode == Mode::Settings
                    && self
                        .settings
                        .as_ref()
                        .is_some_and(|settings| settings.tab == SettingsTab::Sync)
                    && index < self.sync_settings_model().rows.len() =>
            {
                self.personal_state.sync_ui.row = index;
                self.dirty = true;
                self.activate_sync_row()
            }
            MouseTarget::SettingsSyncRow(_) => Vec::new(),
            MouseTarget::SettingsSyncArea(area)
                if self.mode == Mode::Settings
                    && self
                        .settings
                        .as_ref()
                        .is_some_and(|settings| settings.tab == SettingsTab::Sync) =>
            {
                self.select_sync_area(area)
            }
            MouseTarget::SettingsSyncArea(_) => Vec::new(),
            MouseTarget::SettingsMusicServerRow(index)
                if self.mode == Mode::Settings
                    && self
                        .settings
                        .as_ref()
                        .is_some_and(|settings| settings.tab == SettingsTab::Sync)
                    && self.server.settings.area == SyncArea::MusicServer =>
            {
                self.activate_music_server_row(index)
            }
            MouseTarget::SettingsMusicServerRow(_) => Vec::new(),
            target @ (MouseTarget::MusicServerWizardField(_)
            | MouseTarget::MusicServerWizardPrimary
            | MouseTarget::MusicServerWizardSecondary
            | MouseTarget::MusicServerWizardReveal) => {
                self.on_music_server_wizard_mouse_target(target)
            }
            target @ (MouseTarget::SyncWizardField(_)
            | MouseTarget::SyncWizardPrimary
            | MouseTarget::SyncWizardSecondary
            | MouseTarget::SyncWizardReveal) => {
                if self.personal_state.sync_ui.modal_open() {
                    self.on_sync_wizard_mouse_target(target)
                } else {
                    Vec::new()
                }
            }
            MouseTarget::SettingsChange { row, delta } if self.mode == Mode::Settings => {
                if self.settings_close_spotify_import_mode_dropdown() {
                    return Vec::new();
                }
                self.settings_focus_row(row);
                self.settings_change(delta)
            }
            MouseTarget::SettingsChange { .. } => Vec::new(),
            MouseTarget::SettingsActivate(row) if self.mode == Mode::Settings => {
                if self.settings_close_spotify_import_mode_dropdown() {
                    return Vec::new();
                }
                self.settings_focus_row(row);
                self.settings_activate()
            }
            MouseTarget::SettingsActivate(_) => Vec::new(),
            MouseTarget::SettingsColorSwatch(row) => self.settings_color_swatch_click(row),
            MouseTarget::SettingsColorPickerSurface
            | MouseTarget::SettingsColorPickerCurrent
            | MouseTarget::SettingsColorPickerChoice(_) => Vec::new(),
            MouseTarget::SettingsSpotifyImportModeMenu if self.mode == Mode::Settings => {
                if self
                    .settings
                    .as_ref()
                    .is_some_and(|st| st.spotify_import_mode_dropdown.is_some())
                {
                    self.settings_close_spotify_import_mode_dropdown();
                } else {
                    self.settings_open_spotify_import_mode_dropdown();
                }
                Vec::new()
            }
            MouseTarget::SettingsSpotifyImportModeMenu => Vec::new(),
            MouseTarget::SettingsSpotifyImportModeSelect(mode) if self.mode == Mode::Settings => {
                self.settings_select_spotify_import_mode(mode);
                Vec::new()
            }
            MouseTarget::SettingsSpotifyImportModeSelect(_) => Vec::new(),
            MouseTarget::ListRow(i) => self.on_list_row_click(i),
            MouseTarget::ArtistSongRow(i) => {
                if self.mode == Mode::Artist {
                    self.artist_select(ArtistSection::Songs, i);
                }
                Vec::new()
            }
            MouseTarget::ArtistAlbumRow(i) => {
                if self.mode == Mode::Artist {
                    self.artist_select(ArtistSection::Albums, i);
                }
                Vec::new()
            }
            MouseTarget::Scrollbar(_) | MouseTarget::LocalFindScrollbar { .. } => Vec::new(),
            MouseTarget::QueuePos if self.mode == Mode::Player => {
                self.open_queue_popup();
                Vec::new()
            }
            MouseTarget::QueuePos
                if self.bridges.ui_tier.get() == crate::ui::layout::UiTier::Mini =>
            {
                self.open_queue_popup();
                Vec::new()
            }
            MouseTarget::QueuePos if self.control_box_active() => {
                let cmds = self.navigate_to(Mode::Player);
                self.open_queue_popup();
                cmds
            }
            MouseTarget::QueuePos => Vec::new(),
            MouseTarget::QueueRow(i) if self.queue_popup.open => {
                self.queue_popup.cursor = i;
                self.queue_popup.anchor = i;
                self.interaction.drag_selection = Some(DragSelection {
                    surface: DragSurface::Queue,
                    anchor: i,
                });
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::QueueRow(_) => Vec::new(),
            MouseTarget::QueueWhyGem(i) if self.queue_popup.open => {
                self.open_why_gem_at(i);
                Vec::new()
            }
            MouseTarget::QueueWhyGem(_) => Vec::new(),
            MouseTarget::QueueDel(i) if self.queue_popup.open => self.remove_queue_range(i, i),
            MouseTarget::QueueDel(_) => Vec::new(),
            MouseTarget::LibraryDel(i) if self.mode == Mode::Library => {
                self.library_delete_rows(i, i)
            }
            MouseTarget::LibraryDel(_) => Vec::new(),
            MouseTarget::PlaylistBack if self.mode == Mode::Library => {
                self.close_open_playlist();
                Vec::new()
            }
            MouseTarget::PlaylistBack => Vec::new(),
            MouseTarget::ConfirmPlaylistDelete => self.confirm_playlist_delete_apply(),
            MouseTarget::CancelPlaylistDelete => {
                self.library_ui.confirm_playlist_delete = None;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::ConfirmPlaylistCreate => self.playlist_create_commit(),
            MouseTarget::CancelPlaylistCreate => {
                self.library_ui.create_input = None;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::ConfirmSleepTimer => self.commit_sleep_popup(),
            MouseTarget::CancelSleepTimer => {
                self.sleep.popup = None;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::PlaylistPickRow(i) if self.playlist_picker.is_some() => {
                self.picker_choose(i)
            }
            MouseTarget::PlaylistPickRow(_) => Vec::new(),
            MouseTarget::SpotifyPickRow(i) if self.overlays.spotify_picker.is_some() => {
                let confirm = self.overlays.spotify_picker.as_mut().is_some_and(|p| {
                    let valid = i < p.items.len();
                    let already = valid && p.selected == i;
                    if valid {
                        p.selected = i;
                    }
                    already
                });
                self.dirty = true;
                if confirm {
                    self.spotify_picker_confirm()
                } else {
                    Vec::new()
                }
            }
            MouseTarget::SpotifyPickRow(_) => Vec::new(),
            MouseTarget::ConfirmPickerCreate => self.picker_create_commit(),
            MouseTarget::CancelPickerCreate => {
                if let Some(picker) = self.playlist_picker.as_mut() {
                    picker.naming = None;
                    self.dirty = true;
                }
                Vec::new()
            }
            MouseTarget::ConfirmDownload => self.confirm_download_apply(),
            MouseTarget::CancelDownload => {
                self.library_ui.confirm_download = None;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::ConfirmDelete => self.confirm_delete_files_apply(),
            MouseTarget::CancelDelete => {
                self.library_ui.confirm_delete = None;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::ConfirmSettings => {
                let Some(confirm) = self.overlays.pending_settings_confirm.take() else {
                    return Vec::new();
                };
                self.settings_apply_confirm(confirm)
            }
            MouseTarget::CancelSettings => {
                self.overlays.pending_settings_confirm = None;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::ConfirmServerPlaylistPreview
                if self.server.library.playlist_preview.is_some() =>
            {
                self.apply_server_playlist_preview()
            }
            MouseTarget::CancelServerPlaylistPreview
                if self.server.library.playlist_preview.is_some() =>
            {
                self.cancel_server_playlist_preview()
            }
            MouseTarget::ConfirmServerPlaylistPreview
            | MouseTarget::CancelServerPlaylistPreview => Vec::new(),
            MouseTarget::ConfirmServerPlaylistCreate
                if self.server.library.playlist_create.is_some() =>
            {
                self.apply_server_playlist_create()
            }
            MouseTarget::CancelServerPlaylistCreate
                if self.server.library.playlist_create.is_some() =>
            {
                self.cancel_server_playlist_create()
            }
            MouseTarget::ConfirmServerPlaylistCreate | MouseTarget::CancelServerPlaylistCreate => {
                Vec::new()
            }
            MouseTarget::ConfirmServerPlaylistRecovery
                if self.server.library.playlist_recovery.is_some() =>
            {
                self.apply_server_playlist_recovery()
            }
            MouseTarget::CancelServerPlaylistRecovery
                if self.server.library.playlist_recovery.is_some() =>
            {
                self.cancel_server_playlist_recovery()
            }
            MouseTarget::ConfirmServerPlaylistRecovery
            | MouseTarget::CancelServerPlaylistRecovery => Vec::new(),
            MouseTarget::ConfirmRadioMode => {
                let Some(confirm) = self.radio_mode.pending_radio_mode_confirm else {
                    return Vec::new();
                };
                self.apply_radio_mode_confirm(confirm)
            }
            MouseTarget::CancelRadioMode => {
                self.radio_mode.pending_radio_mode_confirm = None;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::ConfirmLocalMode => {
                let Some(confirm) = self.local_mode.pending_confirm else {
                    return Vec::new();
                };
                self.apply_local_mode_confirm(confirm)
            }
            MouseTarget::CancelLocalMode => {
                self.cancel_local_mode_switch();
                Vec::new()
            }
            MouseTarget::ConfirmLocalOrganize => {
                let Some(confirm) = self.local_mode.pending_organize_confirm.take() else {
                    return Vec::new();
                };
                self.apply_local_import_organize_confirm(confirm)
            }
            MouseTarget::CancelLocalOrganize => {
                self.local_mode.pending_organize_confirm = None;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::ConfirmLocalAcceptAll => {
                let Some(confirm) = self.local_mode.pending_accept_all_confirm.take() else {
                    return Vec::new();
                };
                self.apply_local_import_accept_all_confirm(confirm)
            }
            MouseTarget::CancelLocalAcceptAll => {
                self.local_mode.pending_accept_all_confirm = None;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::ConfirmLocalImportDelete => {
                let Some(session_id) = self.local_mode.pending_import_record_delete.take() else {
                    return Vec::new();
                };
                self.apply_local_import_record_delete(session_id)
            }
            MouseTarget::CancelLocalImportDelete => {
                self.local_mode.pending_import_record_delete = None;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::NowPlayingFavorite => self.now_playing_favorite(),
            MouseTarget::NowPlayingAskAi => self.now_playing_ask_ai(),
            MouseTarget::CloseNowPlaying => {
                self.close_now_playing_overlay();
                Vec::new()
            }
            MouseTarget::AboutTitle => {
                self.overlays.about_visible = true;
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::AboutLink => {
                open_in_browser(crate::ui::views::about::GITHUB_URL);
                self.status.text = t!(
                    "Opening GitHub in your browser…",
                    "브라우저에서 GitHub을 여는 중…",
                    "ブラウザでGitHubを開いています…"
                )
                .to_owned();
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::AboutUpdateLink => {
                open_in_browser(crate::update::RELEASES_URL);
                self.status.text = t!(
                    "Opening Releases in your browser…",
                    "브라우저에서 Releases를 여는 중…",
                    "ブラウザでReleasesを開いています…"
                )
                .to_owned();
                self.dirty = true;
                Vec::new()
            }
            MouseTarget::RecordingRow(_)
            | MouseTarget::RecordingChange { .. }
            | MouseTarget::RecordingSlider(_)
            | MouseTarget::RecordingBrowseRow(_) => Vec::new(),
            MouseTarget::AudioOutputRow(_)
            | MouseTarget::CommandPaletteSurface
            | MouseTarget::CommandPaletteRow(_) => Vec::new(),
        }
    }
}
