use super::*;
use crate::util::query::{MAX_FILTER_QUERY_BYTES, try_insert_query_char};

impl App {
    pub(in crate::app) fn move_library_cursor(&mut self, up: bool, lines: usize) {
        let len = self.library_len();
        if len == 0 {
            return;
        }
        self.library_ui.selected = if up {
            self.library_ui.selected.saturating_sub(lines)
        } else {
            (self.library_ui.selected + lines).min(len - 1)
        };
        self.library_ui.anchor = self.library_ui.selected;
        self.library_ui.picked.clear();
        self.dirty = true;
    }

    pub(in crate::app) fn extend_library_cursor(&mut self, up: bool, lines: usize) {
        if self.playlists_root() {
            self.move_library_cursor(up, lines);
            return;
        }
        let len = self.library_len();
        if len == 0 {
            return;
        }
        self.library_ui.selected = if up {
            self.library_ui.selected.saturating_sub(lines)
        } else {
            (self.library_ui.selected + lines).min(len - 1)
        };
        self.library_ui.picked.clear();
        self.dirty = true;
    }

    pub(in crate::app) fn library_toggle_pick(&mut self, index: usize) -> Vec<Cmd> {
        let len = self.library_len();
        if index >= len {
            return Vec::new();
        }
        if self.playlists_root() {
            return self.on_list_row_click(index);
        }
        if self.library_ui.picked.is_empty() {
            let lo = self
                .library_ui
                .selected
                .min(self.library_ui.anchor)
                .min(len - 1);
            let hi = self
                .library_ui
                .selected
                .max(self.library_ui.anchor)
                .min(len - 1);
            self.library_ui.picked.extend(lo..=hi);
        }
        if !self.library_ui.picked.remove(&index) {
            self.library_ui.picked.insert(index);
        }
        self.library_ui.selected = index;
        self.library_ui.anchor = index;
        self.interaction.drag_selection = None;
        self.dirty = true;
        Vec::new()
    }

    pub(in crate::app) fn clear_library_filter(&mut self) {
        self.library_ui.filter_query.clear();
        self.library_ui.filter_cursor = TextCursor::default();
        self.library_ui.filter_editing = false;
        self.library_ui.selected = 0;
        self.library_ui.anchor = 0;
        self.library_ui.picked.clear();
        self.bridges.library_scroll.reset();
    }

    fn after_library_filter_change(&mut self) {
        self.library_ui.selected = 0;
        self.library_ui.anchor = 0;
        self.library_ui.picked.clear();
        self.bridges.library_scroll.reset();
        self.dirty = true;
    }

    fn on_key_library_filter(&mut self, k: KeyEvent) -> Vec<Cmd> {
        if let Some(result) = self.keymap.text_edit_action(k.into()).and_then(|action| {
            apply_text_edit_action(
                action,
                &mut self.library_ui.filter_cursor,
                &mut self.library_ui.filter_query,
            )
        }) {
            match result {
                TextEditResult::BufferChanged(true) => self.after_library_filter_change(),
                TextEditResult::CursorMoved(true) => self.dirty = true,
                TextEditResult::BufferChanged(false) | TextEditResult::CursorMoved(false) => {}
            }
            return Vec::new();
        }
        match k.code {
            KeyCode::Esc => {
                self.clear_library_filter();
                self.dirty = true;
            }
            KeyCode::Enter => {
                self.library_ui.filter_editing = false;
                self.dirty = true;
            }
            KeyCode::Up => {
                self.library_ui.selected = self.library_ui.selected.saturating_sub(1);
                self.library_ui.anchor = self.library_ui.selected;
                self.library_ui.picked.clear();
                self.dirty = true;
            }
            KeyCode::Down => {
                let len = self.library_len();
                if self.library_ui.selected + 1 < len {
                    self.library_ui.selected += 1;
                }
                self.library_ui.anchor = self.library_ui.selected;
                self.library_ui.picked.clear();
                self.dirty = true;
            }
            KeyCode::Char(c)
                if !k
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                match try_insert_query_char(
                    &mut self.library_ui.filter_query,
                    &mut self.library_ui.filter_cursor,
                    c,
                    MAX_FILTER_QUERY_BYTES,
                ) {
                    Ok(()) => self.after_library_filter_change(),
                    Err(reason) => self.set_query_reject_status(reason),
                }
            }
            _ => {}
        }
        Vec::new()
    }

    pub(in crate::app) fn on_key_library(&mut self, k: KeyEvent) -> Vec<Cmd> {
        if self.library_ui.create_input.is_some() {
            return self.on_key_playlist_create(k);
        }
        let chord = crate::keymap::Chord::from(k);
        if self.library_ui.filter_editing && self.keymap.text_edit_action(chord).is_some() {
            return self.on_key_library_filter(k);
        }
        if !chord.is_typeable()
            && matches!(
                self.keymap.action(KeyContext::Library, chord),
                Some(Action::ToggleLocalMode)
            )
        {
            return self.request_local_mode_switch();
        }
        if self.library_ui.filter_editing {
            return self.on_key_library_filter(k);
        }
        if !self.local_dedicated_mode && self.server.library.source == LibrarySource::OpenSubsonic {
            return self.on_key_server_library(k);
        }
        if !self.local_dedicated_mode && k.code == KeyCode::Right {
            return self.select_library_source(LibrarySource::OpenSubsonic);
        }
        if k.code == KeyCode::Esc && !self.library_ui.filter_query.is_empty() {
            self.clear_library_filter();
            self.dirty = true;
            return Vec::new();
        }
        let playlists_tab = self.effective_library_tab() == LibraryTab::Playlists;
        if k.code == KeyCode::Esc && playlists_tab && self.library_ui.open_playlist.is_some() {
            self.close_open_playlist();
            return Vec::new();
        }
        if matches!(
            self.keymap.action(KeyContext::Library, chord),
            Some(Action::ToggleLocalMode)
        ) {
            return self.request_local_mode_switch();
        }
        let len = self.library_len();
        let ctx = if playlists_tab {
            KeyContext::Playlists
        } else {
            KeyContext::Library
        };
        match self.keymap.action(ctx, chord) {
            Some(Action::LibraryFilter) => {
                self.library_ui.filter_editing = true;
                self.library_ui.filter_cursor = TextCursor::at_end(&self.library_ui.filter_query);
                self.dirty = true;
                Vec::new()
            }
            Some(Action::Back) => {
                if playlists_tab && self.library_ui.open_playlist.is_some() {
                    self.close_open_playlist();
                } else {
                    self.mode = Mode::Player;
                    self.dirty = true;
                }
                Vec::new()
            }
            Some(Action::Quit) => {
                self.should_quit = true;
                Vec::new()
            }
            Some(Action::FocusNext) => {
                self.library_ui.tab = self.next_library_tab(self.library_ui.tab, true);
                self.reset_playlist_ui_state();
                self.clear_library_filter();
                if self.library_ui.tab == LibraryTab::Playlists {
                    self.hint_playlist_create();
                }
                self.dirty = true;
                Vec::new()
            }
            Some(Action::FocusPrev) => {
                self.library_ui.tab = self.next_library_tab(self.library_ui.tab, false);
                self.reset_playlist_ui_state();
                self.clear_library_filter();
                if self.library_ui.tab == LibraryTab::Playlists {
                    self.hint_playlist_create();
                }
                self.dirty = true;
                Vec::new()
            }
            Some(Action::MoveUp) => {
                let step = self.nav_repeat_step(Action::MoveUp);
                self.move_library_cursor(true, step);
                Vec::new()
            }
            Some(Action::MoveDown) => {
                let step = self.nav_repeat_step(Action::MoveDown);
                self.move_library_cursor(false, step);
                Vec::new()
            }
            Some(Action::PageUp) => {
                self.move_library_cursor(true, self.page_step());
                Vec::new()
            }
            Some(Action::PageDown) => {
                self.move_library_cursor(false, self.page_step());
                Vec::new()
            }
            Some(Action::JumpTop) => {
                self.library_ui.selected = 0;
                self.library_ui.anchor = 0;
                self.library_ui.picked.clear();
                self.dirty = true;
                Vec::new()
            }
            Some(Action::JumpBottom) => {
                self.library_ui.selected = len.saturating_sub(1);
                self.library_ui.anchor = self.library_ui.selected;
                self.library_ui.picked.clear();
                self.dirty = true;
                Vec::new()
            }
            Some(Action::SelectUp) => {
                let step = self.nav_repeat_step(Action::SelectUp);
                self.extend_library_cursor(true, step);
                Vec::new()
            }
            Some(Action::SelectDown) => {
                let step = self.nav_repeat_step(Action::SelectDown);
                self.extend_library_cursor(false, step);
                Vec::new()
            }
            Some(Action::SelectPageUp) => {
                self.extend_library_cursor(true, self.page_step());
                Vec::new()
            }
            Some(Action::SelectPageDown) => {
                self.extend_library_cursor(false, self.page_step());
                Vec::new()
            }
            Some(Action::SelectToTop) => {
                self.extend_library_cursor(true, len);
                Vec::new()
            }
            Some(Action::SelectToBottom) => {
                self.extend_library_cursor(false, len);
                Vec::new()
            }
            Some(Action::LibraryRemove) => self.library_delete_selection(),
            Some(Action::Confirm) => {
                if self.playlists_root() {
                    self.open_selected_playlist()
                } else {
                    self.play_now_many(self.selected_library_songs())
                }
            }
            Some(Action::Enqueue) => {
                if self.playlists_root() {
                    self.enqueue_selected_playlist()
                } else {
                    self.enqueue_many(self.selected_library_songs())
                }
            }
            Some(Action::PlayAll) => {
                if self.playlists_root() {
                    self.play_selected_playlist()
                } else {
                    self.play_from_library()
                }
            }
            Some(Action::PlaylistCreate) => {
                self.open_playlist_create();
                Vec::new()
            }
            Some(Action::AddToPlaylist) => {
                if !self.playlists_root() {
                    let songs = self.selected_library_songs();
                    self.open_playlist_picker(songs);
                }
                Vec::new()
            }
            Some(Action::OpenAi) => {
                self.enter_ai();
                Vec::new()
            }
            Some(Action::Download) => {
                if self.playlists_root() {
                    Vec::new()
                } else {
                    let songs = self.selected_library_songs();
                    match songs.len() {
                        0 => Vec::new(),
                        1 => self.start_download(songs.into_iter().next().unwrap()),
                        _ => self.open_confirm_download(songs),
                    }
                }
            }
            Some(Action::DownloadAll) => {
                let songs = if self.playlists_root() {
                    self.selected_root_playlist()
                        .map(|p| p.songs.clone())
                        .unwrap_or_default()
                } else {
                    self.library_songs()
                };
                self.open_confirm_download(songs)
            }
            Some(Action::Favorite) => {
                if let Some(song) = self.selected_library_song() {
                    let rows_before = self.library_len();
                    let commands = self.toggle_song_favorite_rating(&song);
                    if self.library_len() != rows_before {
                        self.clamp_library_selection();
                    }
                    return commands;
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }
}
