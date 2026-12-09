use super::*;

impl App {
    pub(in crate::app) fn on_list_row_click(&mut self, index: usize) -> Vec<Cmd> {
        match self.mode {
            Mode::Search if index < self.search.results.len() => {
                self.interaction.pending_double_click_selection = {
                    let selection = self.search_selection_indices();
                    (selection.len() > 1 && selection.contains(&index)).then_some(
                        PendingDoubleClickSelection {
                            surface: DragSurface::Search,
                            row: index,
                            indices: selection,
                        },
                    )
                };
                self.search.selected = index;
                self.search.anchor = index;
                self.search.picked.clear();
                self.search.focus = SearchFocus::Results;
                self.interaction.drag_selection = Some(DragSelection {
                    surface: DragSurface::Search,
                    anchor: index,
                });
                self.dirty = true;
            }
            Mode::Library if self.local_dedicated_mode => return self.local_row_click(index),
            Mode::Library if index < self.library_len() => {
                self.interaction.pending_double_click_selection = {
                    let selection = self.library_selection_indices();
                    (!self.playlists_root() && selection.len() > 1 && selection.contains(&index))
                        .then_some(PendingDoubleClickSelection {
                            surface: DragSurface::Library,
                            row: index,
                            indices: selection,
                        })
                };
                self.library_ui.selected = index;
                self.library_ui.anchor = index;
                self.library_ui.picked.clear();
                self.interaction.drag_selection = Some(DragSelection {
                    surface: DragSurface::Library,
                    anchor: index,
                });
                self.dirty = true;
            }
            Mode::Settings => {
                let is_button = self
                    .settings
                    .as_ref()
                    .and_then(|st| st.fields().get(index).copied())
                    .is_some_and(|f| matches!(f.kind(), crate::settings::FieldKind::Button));
                if is_button {
                    self.settings_focus_row(index);
                    return self.settings_activate();
                }
                if let Some(st) = self.settings.as_mut() {
                    st.row = index;
                    st.editing_text = false;
                    self.dirty = true;
                }
            }
            _ => {}
        }
        Vec::new()
    }

    pub(super) fn restore_double_click_selection(&mut self, index: usize) {
        let surface = match self.mode {
            Mode::Search => Some(DragSurface::Search),
            Mode::Library if !self.local_dedicated_mode => Some(DragSurface::Library),
            _ => None,
        };
        let Some(snapshot) = self.interaction.pending_double_click_selection.take() else {
            return;
        };
        if surface != Some(snapshot.surface) || snapshot.row != index {
            return;
        }
        match snapshot.surface {
            DragSurface::Search => {
                self.search.selected = index;
                self.search.anchor = index;
                self.search.picked = snapshot.indices.into_iter().collect();
            }
            DragSurface::Library => {
                self.library_ui.selected = index;
                self.library_ui.anchor = index;
                self.library_ui.picked = snapshot.indices.into_iter().collect();
            }
            DragSurface::Queue => {}
        }
    }

    pub(in crate::app) fn on_list_row_activate(&mut self, index: usize) -> Vec<Cmd> {
        match self.mode {
            Mode::Search if index < self.search.results.len() => {
                match self.multi_selected_search_songs() {
                    Some(songs) => self.play_now_many(songs),
                    None => self.activate_search_index(index),
                }
            }
            Mode::Library if self.local_dedicated_mode => self.local_row_activate(index),
            Mode::Library if index < self.library_len() => {
                self.library_ui.selected = index;
                if self.playlists_root() {
                    self.library_ui.anchor = index;
                    return self.open_selected_playlist();
                }
                self.play_now_many(self.selected_library_songs())
            }
            _ => self.on_list_row_click(index),
        }
    }
}
