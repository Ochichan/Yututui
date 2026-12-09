use super::*;

impl App {
    pub(crate) fn favorite_lookup(&self) -> crate::library::FavoriteLookup<'_> {
        let fav_len = self.library.favorites.len();
        let radio_fav_len = self.library.radio_favorites.len();
        if fav_len.saturating_add(radio_fav_len) <= crate::library::FAVORITE_LOOKUP_LINEAR_LIMIT {
            return crate::library::FavoriteLookup::new(&self.library, None);
        }
        if let Some(ids) = self
            .favorite_index
            .borrow()
            .as_ref()
            .filter(|index| {
                index.library_rev == self.library.rev
                    && index.fav_len == fav_len
                    && index.radio_fav_len == radio_fav_len
            })
            .map(|index| Arc::clone(&index.ids))
        {
            return crate::library::FavoriteLookup::new(&self.library, Some(ids));
        }
        let ids = Arc::new(
            self.library
                .favorites
                .iter()
                .chain(&self.library.radio_favorites)
                .map(|song| song.video_id.clone())
                .collect(),
        );
        *self.favorite_index.borrow_mut() = Some(FavoriteIndex {
            library_rev: self.library.rev,
            fav_len,
            radio_fav_len,
            ids: Arc::clone(&ids),
        });
        crate::library::FavoriteLookup::new(&self.library, Some(ids))
    }

    pub(in crate::app) fn library_len(&self) -> usize {
        if self.playlists_root() {
            return self.filtered_playlists().len();
        }
        self.library_rows_len()
    }

    pub(crate) fn library_rows_len(&self) -> usize {
        let tab = self.effective_library_tab();
        if matches!(tab, LibraryTab::Playlists) {
            let Some(playlist) = self
                .library_ui
                .open_playlist
                .as_ref()
                .and_then(|key| self.playlists.find(key))
            else {
                return 0;
            };
            let needle = self.library_ui.filter_query.trim().to_lowercase();
            if needle.is_empty() {
                self.ensure_playlist_rows_cache(playlist, &needle);
                return playlist.songs.len();
            }
            self.ensure_playlist_rows_cache(playlist, &needle);
            return self
                .playlist_rows_cache
                .borrow()
                .as_ref()
                .map_or(0, |cache| cache.rows.len());
        }
        if let Some(cache) = self.library_rows_cache.borrow().as_ref()
            && self.library_rows_key_matches(&cache.key, tab)
        {
            return cache.slots.len();
        }
        let key = self.library_rows_key(tab);
        let slots = self.build_library_slots(tab);
        let n = slots.len();
        *self.library_rows_cache.borrow_mut() = Some(LibraryRowsCache::new(key, slots));
        n
    }

    #[cfg(test)]
    pub(crate) fn library_render_window(&self, start: usize, visible: usize) -> Vec<Option<&Song>> {
        if visible == 0 {
            return Vec::new();
        }
        let tab = self.effective_library_tab();
        if matches!(tab, LibraryTab::Playlists) {
            let Some(playlist) = self
                .library_ui
                .open_playlist
                .as_ref()
                .and_then(|key| self.playlists.find(key))
            else {
                return Vec::new();
            };
            let needle = self.library_ui.filter_query.trim().to_lowercase();
            if needle.is_empty() {
                self.ensure_playlist_rows_cache(playlist, &needle);
                return playlist
                    .songs
                    .iter()
                    .skip(start)
                    .take(visible)
                    .map(Some)
                    .collect();
            }
            self.ensure_playlist_rows_cache(playlist, &needle);
            let cache = self.playlist_rows_cache.borrow();
            let Some(cache) = cache.as_ref() else {
                return Vec::new();
            };
            return cache
                .rows
                .iter()
                .skip(start)
                .take(visible)
                .map(|index| playlist.songs.get(*index))
                .collect();
        }

        self.library_rows_len();
        let cache = self.library_rows_cache.borrow();
        let Some(cache) = cache.as_ref() else {
            return Vec::new();
        };
        cache
            .slots
            .iter()
            .skip(start)
            .take(visible)
            .copied()
            .map(|slot| self.resolve_row_slot(slot))
            .collect()
    }

    /// Zero-allocation visitor over one visible window of filtered library rows.
    pub(crate) fn for_each_library_render_row(
        &self,
        start: usize,
        visible: usize,
        mut visit: impl FnMut(usize, Option<&Song>),
    ) {
        if visible == 0 {
            return;
        }
        let tab = self.effective_library_tab();
        if matches!(tab, LibraryTab::Playlists) {
            let Some(playlist) = self
                .library_ui
                .open_playlist
                .as_ref()
                .and_then(|key| self.playlists.find(key))
            else {
                return;
            };
            let needle = self.library_ui.filter_query.trim().to_lowercase();
            if needle.is_empty() {
                self.ensure_playlist_rows_cache(playlist, &needle);
                for (vis, song) in playlist.songs.iter().skip(start).take(visible).enumerate() {
                    visit(vis, Some(song));
                }
                return;
            }
            self.ensure_playlist_rows_cache(playlist, &needle);
            let cache = self.playlist_rows_cache.borrow();
            let Some(cache) = cache.as_ref() else {
                return;
            };
            for (vis, index) in cache.rows.iter().skip(start).take(visible).enumerate() {
                visit(vis, playlist.songs.get(*index));
            }
            return;
        }

        self.library_rows_len();
        let cache = self.library_rows_cache.borrow();
        let Some(cache) = cache.as_ref() else {
            return;
        };
        for (vis, &slot) in cache.slots.iter().skip(start).take(visible).enumerate() {
            visit(vis, self.resolve_row_slot(slot));
        }
    }

    pub fn library_count_for(&self, tab: LibraryTab) -> usize {
        match tab {
            LibraryTab::All => self.all_library_count(),
            LibraryTab::Favorites => self
                .library
                .favorites
                .iter()
                .filter(|s| !s.is_radio_station())
                .count(),
            LibraryTab::History => self
                .library
                .history
                .iter()
                .filter(|s| !s.is_radio_station())
                .count(),
            LibraryTab::RadioFavorites => self.radio_favorites_library_count(),
            LibraryTab::Radio => self.radio_recent_library_count(),
            LibraryTab::Downloads => self.library_ui.downloaded.len(),
            LibraryTab::Playlists => self.playlists.list().len(),
        }
    }

    pub fn library_rows(&self) -> Vec<&Song> {
        let tab = self.effective_library_tab();
        if matches!(tab, LibraryTab::Playlists) {
            let rows = self.open_playlist_rows();
            return self.apply_library_filter(rows);
        }
        let key = self.library_rows_key(tab);
        if let Some(cache) = self.library_rows_cache.borrow().as_ref()
            && cache.key == key
        {
            return self.rows_from_slots(&cache.slots);
        }
        let slots = self.build_library_slots(tab);
        let rows = self.rows_from_slots(&slots);
        *self.library_rows_cache.borrow_mut() = Some(LibraryRowsCache::new(key, slots));
        rows
    }

    /// Caller must pass the `Song` resolved for `index`; the pair is not cross-checked.
    pub(crate) fn library_row_text_at(&self, index: usize, song: &Song) -> Arc<str> {
        let playlist = matches!(self.effective_library_tab(), LibraryTab::Playlists);
        let cached = if playlist {
            self.playlist_rows_cache
                .borrow()
                .as_ref()
                .and_then(|cache| cache.row_text.borrow().get(&index).cloned())
        } else {
            self.library_rows_cache
                .borrow()
                .as_ref()
                .and_then(|cache| cache.row_text.borrow().get(&index).cloned())
        };
        if let Some(text) = cached {
            return text;
        }
        let title = self.display_title(song);
        let artist = self.display_artist(song);
        let text: Arc<str> = Arc::from(crate::ui::track_row::body_text(&title, &artist));
        if playlist {
            if let Some(cache) = self.playlist_rows_cache.borrow().as_ref() {
                insert_bounded_library_value(&cache.row_text, index, Arc::clone(&text));
            }
        } else if let Some(cache) = self.library_rows_cache.borrow().as_ref() {
            insert_bounded_library_value(&cache.row_text, index, Arc::clone(&text));
        }
        text
    }

    fn ensure_playlist_rows_cache(&self, playlist: &crate::playlists::Playlist, needle: &str) {
        let playlists_revision = self.playlists.revision();
        let open_playlist = self.library_ui.open_playlist.as_deref().unwrap_or_default();
        let filter = self.library_ui.filter_query.as_str();
        let romanize_rev = self.romanization.cache.rev();
        let romanized_on = self.config.effective_romanized_titles();
        if self
            .playlist_rows_cache
            .borrow()
            .as_ref()
            .is_some_and(|cache| {
                cache.key.playlists_revision == playlists_revision
                    && cache.key.open_playlist == open_playlist
                    && cache.key.filter == filter
                    && cache.key.romanize_rev == romanize_rev
                    && cache.key.romanized_on == romanized_on
            })
        {
            return;
        }
        let rows = if needle.is_empty() {
            Vec::new()
        } else {
            playlist
                .songs
                .iter()
                .enumerate()
                .filter_map(|(index, song)| self.song_matches_filter(song, needle).then_some(index))
                .collect()
        };
        *self.playlist_rows_cache.borrow_mut() = Some(PlaylistRowsCache {
            key: PlaylistRowsKey {
                playlists_revision,
                open_playlist: open_playlist.to_owned(),
                filter: filter.to_owned(),
                romanize_rev,
                romanized_on,
            },
            rows,
            row_text: RefCell::new(HashMap::new()),
        });
    }

    fn apply_library_filter<'a>(&self, rows: Vec<&'a Song>) -> Vec<&'a Song> {
        let needle = self.library_ui.filter_query.trim().to_lowercase();
        if needle.is_empty() {
            return rows;
        }
        rows.into_iter()
            .filter(|s| self.song_matches_filter(s, &needle))
            .collect()
    }

    /// Expects `needle` pre-trimmed and lowercased.
    pub(in crate::app) fn song_matches_filter(&self, s: &Song, needle: &str) -> bool {
        s.title.to_lowercase().contains(needle)
            || s.artist.to_lowercase().contains(needle)
            || self.display_title(s).to_lowercase().contains(needle)
            || self.display_artist(s).to_lowercase().contains(needle)
    }

    fn open_playlist_rows(&self) -> Vec<&Song> {
        self.library_ui
            .open_playlist
            .as_ref()
            .and_then(|key| self.playlists.find(key))
            .map(|p| p.songs.iter().collect())
            .unwrap_or_default()
    }

    fn library_rows_key_matches(&self, key: &RowsKey, tab: LibraryTab) -> bool {
        key.library_rev == self.library.rev
            && key.downloaded_rev == self.library_ui.downloaded_rev
            && key.romanize_rev == self.romanization.cache.rev()
            && key.fav_len == self.library.favorites.len()
            && key.hist_len == self.library.history.len()
            && key.radio_fav_len == self.library.radio_favorites.len()
            && key.radios_len == self.library.radios.len()
            && key.down_len == self.library_ui.downloaded.len()
            && key.tab == tab
            && key.filter == self.library_ui.filter_query
            && key.romanized_on == self.config.effective_romanized_titles()
    }

    fn library_rows_key(&self, tab: LibraryTab) -> RowsKey {
        RowsKey {
            library_rev: self.library.rev,
            downloaded_rev: self.library_ui.downloaded_rev,
            romanize_rev: self.romanization.cache.rev(),
            fav_len: self.library.favorites.len(),
            hist_len: self.library.history.len(),
            radio_fav_len: self.library.radio_favorites.len(),
            radios_len: self.library.radios.len(),
            down_len: self.library_ui.downloaded.len(),
            tab,
            filter: self.library_ui.filter_query.clone(),
            romanized_on: self.config.effective_romanized_titles(),
        }
    }

    fn rows_from_slots(&self, slots: &[RowSlot]) -> Vec<&Song> {
        slots
            .iter()
            .filter_map(|slot| self.resolve_row_slot(*slot))
            .collect()
    }

    fn resolve_row_slot(&self, slot: RowSlot) -> Option<&Song> {
        let song = match slot {
            RowSlot::Fav(i) => self.library.favorites.get(i as usize),
            RowSlot::Hist(i) => self.library.history.get(i as usize),
            RowSlot::RadioFav(i) => self.library.radio_favorites.get(i as usize),
            RowSlot::RadioRecent(i) => self.library.radios.get(i as usize),
            RowSlot::Down(i) => self.library_ui.downloaded.get(i as usize),
        };
        debug_assert!(song.is_some(), "stale library row slot {slot:?}");
        song
    }

    fn build_library_slots(&self, tab: LibraryTab) -> Vec<RowSlot> {
        let mut slots: Vec<RowSlot> = match tab {
            LibraryTab::All => {
                let mut slots = Vec::new();
                let mut seen_ids = HashSet::new();
                let mut seen_titles = HashSet::new();
                let favs = self
                    .library
                    .favorites
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (RowSlot::Fav(i as u32), s));
                let hist = self
                    .library
                    .history
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (RowSlot::Hist(i as u32), s));
                let down = self
                    .library_ui
                    .downloaded
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (RowSlot::Down(i as u32), s));
                for (slot, song) in favs
                    .chain(hist)
                    .chain(down)
                    .filter(|(_, song)| !song.is_radio_station())
                {
                    // Dedup by id and normalized title; chain order prefers catalog entries over local files.
                    let title_key = song.title.trim().to_lowercase();
                    let fresh_id = seen_ids.insert(song.video_id.as_str());
                    let fresh_title = seen_titles.insert(title_key);
                    if fresh_id && fresh_title {
                        slots.push(slot);
                    }
                }
                slots
            }
            LibraryTab::Favorites => self
                .library
                .favorites
                .iter()
                .enumerate()
                .filter(|(_, s)| !s.is_radio_station())
                .map(|(i, _)| RowSlot::Fav(i as u32))
                .collect(),
            LibraryTab::History => self
                .library
                .history
                .iter()
                .enumerate()
                .filter(|(_, s)| !s.is_radio_station())
                .map(|(i, _)| RowSlot::Hist(i as u32))
                .collect(),
            LibraryTab::RadioFavorites => self
                .library
                .radio_favorites
                .iter()
                .enumerate()
                .filter(|(_, s)| s.is_radio_station())
                .map(|(i, _)| RowSlot::RadioFav(i as u32))
                .collect(),
            LibraryTab::Radio => {
                let mut seen_ids = HashSet::new();
                self.library
                    .radios
                    .iter()
                    .enumerate()
                    .filter(|(_, song)| {
                        song.is_radio_station()
                            && !self.library.is_radio_favorite(&song.video_id)
                            && seen_ids.insert(song.video_id.as_str())
                    })
                    .map(|(i, _)| RowSlot::RadioRecent(i as u32))
                    .collect()
            }
            LibraryTab::Downloads => (0..self.library_ui.downloaded.len())
                .map(|i| RowSlot::Down(i as u32))
                .collect(),
            LibraryTab::Playlists => Vec::new(),
        };
        let needle = self.library_ui.filter_query.trim().to_lowercase();
        if !needle.is_empty() {
            let matches = |slot: &RowSlot| -> bool {
                let song = self.resolve_row_slot(*slot);
                song.is_some_and(|s| self.song_matches_filter(s, &needle))
            };
            slots.retain(matches);
        }
        slots
    }

    fn all_library_count(&self) -> usize {
        let key: AllCountKey = (
            self.library.rev,
            self.library_ui.downloaded_rev,
            self.library.favorites.len(),
            self.library.history.len(),
            self.library_ui.downloaded.len(),
        );
        if let Some((cached_key, count)) = self.all_count_cache.get()
            && cached_key == key
        {
            return count;
        }
        let mut count = 0usize;
        let mut seen_ids = HashSet::new();
        let mut seen_titles = HashSet::new();
        for song in self
            .library
            .favorites
            .iter()
            .chain(self.library.history.iter())
            .chain(self.library_ui.downloaded.iter())
            .filter(|song| !song.is_radio_station())
        {
            let title_key = song.title.trim().to_lowercase();
            let fresh_id = seen_ids.insert(song.video_id.as_str());
            let fresh_title = seen_titles.insert(title_key);
            if fresh_id && fresh_title {
                count += 1;
            }
        }
        self.all_count_cache.set(Some((key, count)));
        count
    }

    fn radio_favorites_library_count(&self) -> usize {
        self.library
            .radio_favorites
            .iter()
            .filter(|song| song.is_radio_station())
            .count()
    }

    fn radio_recent_library_count(&self) -> usize {
        let mut seen_ids = HashSet::new();
        self.library
            .radios
            .iter()
            .filter(|song| song.is_radio_station())
            .filter(|song| !self.library.is_radio_favorite(&song.video_id))
            .filter(|song| seen_ids.insert(song.video_id.as_str()))
            .count()
    }

    pub(in crate::app) fn library_songs(&self) -> Vec<Song> {
        self.library_rows().into_iter().cloned().collect()
    }

    pub(in crate::app) fn selected_library_song(&self) -> Option<Song> {
        self.library_rows()
            .get(self.library_ui.selected)
            .map(|song| (*song).clone())
    }

    pub(in crate::app) fn library_selection_indices(&self) -> Vec<usize> {
        effective_selection_indices(
            &self.library_ui.picked,
            self.library_ui.selected,
            self.library_ui.anchor,
            self.library_len(),
        )
    }

    pub(in crate::app) fn selected_library_songs(&self) -> Vec<Song> {
        let rows = self.library_rows();
        self.library_selection_indices()
            .into_iter()
            .filter_map(|i| rows.get(i).map(|song| (*song).clone()))
            .collect()
    }

    pub(in crate::app) fn play_from_library(&mut self) -> Vec<Cmd> {
        let songs = self.library_songs();
        if songs.is_empty() {
            return Vec::new();
        }
        self.replace_queue_and_load(
            songs,
            self.library_ui.selected,
            None,
            QueueReplacementOptions {
                player_mode: true,
                romanize_all: true,
                ..QueueReplacementOptions::default()
            },
        )
    }

    pub(in crate::app) fn library_delete_selection(&mut self) -> Vec<Cmd> {
        let rows = self.library_selection_indices();
        self.library_delete_indices(&rows)
    }

    pub(in crate::app) fn library_delete_rows(&mut self, lo: usize, hi: usize) -> Vec<Cmd> {
        let rows: Vec<usize> = (lo..=hi).collect();
        self.library_delete_indices(&rows)
    }

    fn library_delete_indices(&mut self, indices: &[usize]) -> Vec<Cmd> {
        if self.playlists_root() {
            if let Some(&first) = indices.first() {
                self.request_playlist_delete(first);
            }
            return Vec::new();
        }
        // Resolve filtered row positions to Songs first because indices do not map to raw store positions.
        let songs = self.library_songs();
        let targets: Vec<Song> = indices
            .iter()
            .filter_map(|&i| songs.get(i).cloned())
            .collect();
        if targets.is_empty() {
            return Vec::new();
        }
        let targets = &targets[..];
        match self.library_ui.tab {
            LibraryTab::All => Vec::new(),
            LibraryTab::Favorites => {
                let commands = self.neutralize_song_ratings(targets);
                if !commands.is_empty() {
                    self.clamp_library_selection();
                }
                commands
            }
            LibraryTab::History => {
                for song in targets {
                    if let Some(pos) = self
                        .library
                        .history
                        .iter()
                        .position(|s| s.video_id == song.video_id)
                    {
                        self.library_mut().remove_history_at(pos);
                    }
                }
                self.clamp_library_selection();
                self.dirty = true;
                vec![Cmd::Persist(PersistCmd::Library)]
            }
            LibraryTab::RadioFavorites => {
                let mut any = false;
                for song in targets {
                    any |= self
                        .library_mut()
                        .remove_radio_favorite_by_id(&song.video_id);
                }
                if any {
                    self.clamp_library_selection();
                    self.dirty = true;
                    vec![Cmd::Persist(PersistCmd::Library)]
                } else {
                    Vec::new()
                }
            }
            LibraryTab::Radio => {
                let mut any = false;
                for song in targets {
                    any |= self.library_mut().remove_radio_recent_by_id(&song.video_id);
                }
                if any {
                    self.clamp_library_selection();
                    self.dirty = true;
                    vec![Cmd::Persist(PersistCmd::Library)]
                } else {
                    Vec::new()
                }
            }
            LibraryTab::Downloads => {
                let paths: Vec<PathBuf> = targets
                    .iter()
                    .filter_map(|song| song.local_path.clone())
                    .collect();
                if !paths.is_empty() {
                    self.library_ui.confirm_delete = Some(paths);
                    self.dirty = true;
                }
                Vec::new()
            }
            LibraryTab::Playlists => {
                let Some(key) = self.library_ui.open_playlist.clone() else {
                    return Vec::new();
                };
                let mut any = false;
                for song in targets {
                    any |= self.playlists_mut().remove_song(&key, &song.video_id);
                }
                if any {
                    self.clamp_library_selection();
                    self.dirty = true;
                    vec![Cmd::Persist(PersistCmd::Playlists)]
                } else {
                    Vec::new()
                }
            }
        }
    }

    /// Route file deletion through runtime admission rather than unlinking inside the reducer.
    pub(in crate::app) fn confirm_delete_files_apply(&mut self) -> Vec<Cmd> {
        let Some(paths) = self.library_ui.confirm_delete.take() else {
            return Vec::new();
        };
        let root = self.config.effective_download_dir();
        self.dirty = true;
        vec![Cmd::Download(DownloadCmd::Delete { paths, root })]
    }

    pub(in crate::app) fn apply_deleted_downloads(
        &mut self,
        root: PathBuf,
        deleted: Vec<PathBuf>,
        failed: usize,
    ) -> Vec<Cmd> {
        self.library_ui.downloaded_rev = self.library_ui.downloaded_rev.wrapping_add(1);
        self.library_ui.downloaded.retain(|song| {
            song.local_path
                .as_ref()
                .is_none_or(|p| !deleted.contains(p))
        });
        self.download_store.remove_paths(&deleted);
        self.clamp_library_selection();
        self.dirty = true;
        if failed > 0 {
            self.set_status_error(match crate::i18n::current() {
                crate::i18n::Language::Korean => {
                    format!("다운로드 파일 {failed}개를 삭제하지 못했습니다")
                }
                crate::i18n::Language::Japanese => {
                    format!("ダウンロードファイル {failed}件を削除できませんでした")
                }
                _ => format!("Could not delete {failed} downloaded file(s)"),
            });
        }
        let mut commands = vec![Cmd::Download(DownloadCmd::Scan(root))];
        if !deleted.is_empty() {
            commands.push(Cmd::Persist(PersistCmd::Downloads));
        }
        commands
    }

    pub(in crate::app) fn clamp_library_selection(&mut self) {
        let last = self.library_len().saturating_sub(1);
        self.library_ui.selected = self.library_ui.selected.min(last);
        self.library_ui.anchor = self.library_ui.anchor.min(last);
        self.library_ui.picked.clear();
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::app) enum RowSlot {
    Fav(u32),
    Hist(u32),
    RadioFav(u32),
    RadioRecent(u32),
    Down(u32),
}

// Lengths guard direct fixture pushes that bypass store rev counters.
#[derive(PartialEq, Eq)]
pub(in crate::app) struct RowsKey {
    library_rev: u64,
    downloaded_rev: u64,
    romanize_rev: u64,
    fav_len: usize,
    hist_len: usize,
    radio_fav_len: usize,
    radios_len: usize,
    down_len: usize,
    tab: LibraryTab,
    filter: String,
    romanized_on: bool,
}

pub(in crate::app) struct LibraryRowsCache {
    key: RowsKey,
    slots: Vec<RowSlot>,
    row_text: RefCell<HashMap<usize, Arc<str>>>,
}

impl LibraryRowsCache {
    fn new(key: RowsKey, slots: Vec<RowSlot>) -> Self {
        Self {
            key,
            slots,
            row_text: RefCell::new(HashMap::new()),
        }
    }
}

const LIBRARY_VISIBLE_VALUE_CACHE_CAP: usize = 512;

fn insert_bounded_library_value(
    cache: &RefCell<HashMap<usize, Arc<str>>>,
    index: usize,
    value: Arc<str>,
) {
    let mut cache = cache.borrow_mut();
    if cache.len() >= LIBRARY_VISIBLE_VALUE_CACHE_CAP && !cache.contains_key(&index) {
        cache.clear();
    }
    cache.insert(index, value);
}

pub(in crate::app) struct FavoriteIndex {
    library_rev: u64,
    fav_len: usize,
    radio_fav_len: usize,
    ids: Arc<HashSet<String>>,
}

struct PlaylistRowsKey {
    playlists_revision: u64,
    open_playlist: String,
    filter: String,
    romanize_rev: u64,
    romanized_on: bool,
}

pub(in crate::app) struct PlaylistRowsCache {
    key: PlaylistRowsKey,
    rows: Vec<usize>,
    row_text: RefCell<HashMap<usize, Arc<str>>>,
}

pub(in crate::app) type AllCountKey = (u64, u64, usize, usize, usize);

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn song(id: &str, title: &str) -> Song {
        Song::remote(id, title, "Artist", "3:00")
    }

    #[test]
    fn favorite_index_length_belt_invalidates_direct_fixture_replacement() {
        let mut app = App::new(50);
        app.library_mut().favorites = (0..33)
            .map(|index| song(&format!("old-{index}"), "Old"))
            .collect();
        assert!(app.favorite_lookup().is_favorite("old-0"));
        let revision = app.library.rev;

        app.library_mut().favorites = (0..34)
            .map(|index| song(&format!("new-{index}"), "New"))
            .collect();
        assert_eq!(app.library.rev, revision);

        let lookup = app.favorite_lookup();
        assert!(!lookup.is_favorite("old-0"));
        assert!(lookup.is_favorite("new-33"));
    }

    #[test]
    fn playlist_filter_cache_tracks_add_and_remove_revisions() {
        let mut app = App::new(50);
        let playlist_id = app.playlists_mut().create("Cache").unwrap();
        assert!(matches!(
            app.playlists_mut()
                .add(&playlist_id, song("first", "Needle one")),
            crate::playlists::AddResult::Added
        ));
        app.library_ui.tab = LibraryTab::Playlists;
        app.library_ui.open_playlist = Some(playlist_id.clone());
        app.library_ui.filter_query = "needle".to_owned();

        assert_eq!(app.library_rows_len(), 1);
        assert!(app.playlist_rows_cache.borrow().is_some());
        {
            let playlist_song = &app.playlists.find(&playlist_id).unwrap().songs[0];
            let first = app.library_row_text_at(0, playlist_song);
            let second = app.library_row_text_at(0, playlist_song);
            assert!(Arc::ptr_eq(&first, &second));
        }
        assert!(matches!(
            app.playlists_mut()
                .add(&playlist_id, song("second", "Needle two")),
            crate::playlists::AddResult::Added
        ));
        assert_eq!(app.library_rows_len(), 2);

        assert!(app.playlists_mut().remove_song(&playlist_id, "first"));
        assert_eq!(app.library_rows_len(), 1);
        let rows = app.library_render_window(0, 1);
        assert_eq!(
            rows[0].as_ref().map(|song| song.video_id.as_str()),
            Some("second")
        );
    }

    #[test]
    fn favorites_delete_neutralizes_rating_and_persists_one_personal_state_snapshot() {
        let song = Song::remote("favorite", "Favorite", "Artist", "3:00");
        let artist_key = crate::signals::normalize_artist(&song.artist);
        let mut app = App::new(50);
        crate::rating::set(
            Arc::make_mut(&mut app.library),
            Arc::make_mut(&mut app.signals),
            &song,
            crate::personal_state::Rating::Liked,
            1,
        );
        app.mode = Mode::Library;
        app.library_ui.tab = LibraryTab::Favorites;

        let commands = app.library_delete_rows(0, 0);

        assert_eq!(
            crate::rating::current(&app.library, &app.signals, &song.video_id),
            crate::personal_state::Rating::Neutral
        );
        assert_eq!(app.signals.artist_weight(&artist_key), 0.0);
        assert_eq!(
            commands
                .iter()
                .filter(|command| matches!(command, Cmd::Persist(PersistCmd::Library)))
                .count(),
            1
        );
        assert!(
            commands
                .iter()
                .all(|command| !matches!(command, Cmd::Persist(PersistCmd::Signals))),
            "the Library marker persists the whole personal-state snapshot atomically"
        );
    }
}
