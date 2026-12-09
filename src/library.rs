use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::api::Song;
use crate::util::safe_fs;

const FAVORITES_MAX: usize = 999;
const HISTORY_MAX: usize = 999;
const RADIO_FAVORITES_MAX: usize = 999;
const RADIOS_MAX: usize = 999;
const DOWNLOADS_MAX: usize = 999;
const LIBRARY_MAX_BYTES: u64 = 50 * 1024 * 1024;
const AUDIO_EXTENSIONS: &[&str] = &["aac", "flac", "m4a", "mp3", "ogg", "opus", "wav", "wma"];
pub(crate) const FAVORITE_LOOKUP_LINEAR_LIMIT: usize = 32;

pub(crate) struct FavoriteLookup<'a> {
    library: &'a Library,
    ids: Option<Arc<HashSet<String>>>,
}

impl<'a> FavoriteLookup<'a> {
    pub(crate) fn new(library: &'a Library, ids: Option<Arc<HashSet<String>>>) -> Self {
        Self { library, ids }
    }

    pub(crate) fn is_favorite(&self, video_id: &str) -> bool {
        self.ids.as_ref().map_or_else(
            || self.library.is_favorite(video_id),
            |ids| ids.contains(video_id),
        )
    }
}

#[derive(Debug, Clone, Default)]
pub struct DownloadScan {
    pub songs: Vec<Song>,
    pub truncated: bool,
    pub limit: usize,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub favorites: Vec<Song>,
    pub history: VecDeque<Song>,
    pub radio_favorites: Vec<Song>,
    pub radios: VecDeque<Song>,
    /// Bumped by every `&mut self` mutator for downstream cache invalidation.
    #[serde(skip)]
    pub(crate) rev: u64,
}

impl Library {
    pub(crate) fn preflight_persistence_recovery()
    -> Result<(), crate::persist::StartupRecoveryError> {
        let Some(path) = library_path() else {
            return Ok(());
        };
        crate::persist::preflight_journal_recovery::<Self>(
            crate::persist::StoreKind::Library,
            &path,
            LIBRARY_MAX_BYTES,
        )
    }

    pub fn load() -> Self {
        let Some(path) = library_path() else {
            return Library::default();
        };
        let mut lib = crate::persist::load_with_journal_recovery(
            crate::persist::StoreKind::Library,
            &path,
            LIBRARY_MAX_BYTES,
            || safe_fs::load_json_or_default_limited::<Library>(&path, LIBRARY_MAX_BYTES),
        );
        lib.trim_to_caps();
        lib
    }

    pub fn save(&self) -> std::io::Result<()> {
        crate::persist::ensure_persistence_writes_allowed()?;
        let Some(path) = library_path() else {
            return Ok(());
        };
        crate::persist::write_store_json(&path, self)
    }

    pub fn is_favorite(&self, video_id: &str) -> bool {
        self.favorites.iter().any(|s| s.video_id == video_id) || self.is_radio_favorite(video_id)
    }

    pub fn is_radio_favorite(&self, video_id: &str) -> bool {
        self.radio_favorites.iter().any(|s| s.video_id == video_id)
    }

    fn touch(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }

    pub fn toggle_favorite(&mut self, song: &Song) -> bool {
        self.touch();
        if song.is_radio_station() {
            return self.toggle_radio_favorite(song);
        }
        if let Some(pos) = self
            .favorites
            .iter()
            .position(|s| s.video_id == song.video_id)
        {
            self.favorites.remove(pos);
            false
        } else {
            self.favorites.insert(0, song.clone());
            self.favorites.truncate(FAVORITES_MAX);
            true
        }
    }

    pub fn toggle_radio_favorite(&mut self, song: &Song) -> bool {
        self.touch();
        if !song.is_radio_station() {
            return false;
        }
        self.remove_from_song_lists(&song.video_id);
        if let Some(pos) = self
            .radio_favorites
            .iter()
            .position(|s| s.video_id == song.video_id)
        {
            self.radio_favorites.remove(pos);
            false
        } else {
            self.radio_favorites.insert(0, song.clone());
            self.radio_favorites.truncate(RADIO_FAVORITES_MAX);
            true
        }
    }

    pub fn remove_favorite_at(&mut self, index: usize) -> bool {
        self.touch();
        if index < self.favorites.len() {
            self.favorites.remove(index);
            true
        } else {
            false
        }
    }

    pub fn remove_history_at(&mut self, index: usize) -> bool {
        self.touch();
        self.history.remove(index).is_some()
    }

    pub fn remove_radio_favorite_by_id(&mut self, video_id: &str) -> bool {
        self.touch();
        let before = self.radio_favorites.len();
        self.radio_favorites.retain(|s| s.video_id != video_id);
        self.radio_favorites.len() != before
    }

    pub fn remove_radio_recent_by_id(&mut self, video_id: &str) -> bool {
        self.touch();
        let before = self.radios.len();
        self.radios.retain(|s| s.video_id != video_id);
        self.radios.len() != before
    }

    pub fn record_play(&mut self, song: &Song) {
        self.touch();
        if song.is_radio_station() {
            self.record_radio(song);
            return;
        }
        self.history.retain(|s| s.video_id != song.video_id);
        self.history.push_front(song.clone());
        while self.history.len() > HISTORY_MAX {
            self.history.pop_back();
        }
    }

    pub fn record_radio(&mut self, song: &Song) {
        self.touch();
        if !song.is_radio_station() {
            return;
        }
        self.remove_from_song_lists(&song.video_id);
        self.radios.retain(|s| s.video_id != song.video_id);
        self.radios.push_front(song.clone());
        while self.radios.len() > RADIOS_MAX {
            self.radios.pop_back();
        }
    }

    fn trim_to_caps(&mut self) {
        // Pre-truncate before `normalize_radio_entries`, which is O(n^2) on moved entries.
        self.favorites.truncate(FAVORITES_MAX.saturating_mul(4));
        self.radio_favorites
            .truncate(RADIO_FAVORITES_MAX.saturating_mul(4));
        self.history.truncate(HISTORY_MAX.saturating_mul(4));
        self.radios.truncate(RADIOS_MAX.saturating_mul(4));
        self.normalize_radio_entries();
        self.favorites.truncate(FAVORITES_MAX);
        while self.history.len() > HISTORY_MAX {
            self.history.pop_back();
        }
        self.radio_favorites.truncate(RADIO_FAVORITES_MAX);
        while self.radios.len() > RADIOS_MAX {
            self.radios.pop_back();
        }
    }

    fn normalize_radio_entries(&mut self) {
        let mut moved_radio_favorites = Vec::new();
        let mut moved_radios = Vec::new();

        let mut favorites = Vec::with_capacity(self.favorites.len());
        for song in self.favorites.drain(..) {
            if song.is_radio_station() {
                moved_radio_favorites.push(song);
            } else {
                favorites.push(song);
            }
        }
        self.favorites = favorites;

        let mut history = VecDeque::with_capacity(self.history.len());
        while let Some(song) = self.history.pop_front() {
            if song.is_radio_station() {
                moved_radios.push(song);
            } else {
                history.push_back(song);
            }
        }
        self.history = history;

        for song in self.radio_favorites.drain(..) {
            if song.is_radio_station() {
                moved_radio_favorites.push(song);
            }
        }

        while let Some(song) = self.radios.pop_front() {
            if song.is_radio_station() {
                moved_radios.push(song);
            }
        }

        for song in moved_radio_favorites.into_iter().rev() {
            self.add_radio_favorite_front(song);
        }
        for song in moved_radios.into_iter().rev() {
            self.record_radio(&song);
        }
    }

    fn add_radio_favorite_front(&mut self, song: Song) {
        self.radio_favorites.retain(|s| s.video_id != song.video_id);
        self.radio_favorites.insert(0, song);
        self.radio_favorites.truncate(RADIO_FAVORITES_MAX);
    }

    fn remove_from_song_lists(&mut self, video_id: &str) {
        self.favorites.retain(|s| s.video_id != video_id);
        self.history.retain(|s| s.video_id != video_id);
    }
}

pub(crate) fn library_path() -> Option<PathBuf> {
    crate::paths::data_dir().map(|d| d.join("library.json"))
}

const DOWNLOADS_MAX_DEPTH: u32 = 2;

pub fn scan_downloads(dir: &Path) -> DownloadScan {
    // Max-heap keeps the alphabetically-first DOWNLOADS_MAX entries in O(cap) memory.
    use std::collections::BinaryHeap;
    let mut heap: BinaryHeap<(String, PathBuf)> = BinaryHeap::new();
    let mut truncated = false;
    walk_download_audio(dir, 0, &mut |path| {
        let key = path
            .strip_prefix(dir)
            .unwrap_or(path)
            .to_string_lossy()
            .to_lowercase();
        heap.push((key, path.to_path_buf()));
        if heap.len() > DOWNLOADS_MAX {
            truncated = true;
            heap.pop();
        }
    });
    let mut kept = heap.into_vec();
    kept.sort_by(|a, b| a.0.cmp(&b.0));
    DownloadScan {
        songs: kept.into_iter().map(|(_, p)| Song::local_file(p)).collect(),
        truncated,
        limit: DOWNLOADS_MAX,
    }
}

fn walk_download_audio(dir: &Path, depth: u32, on_audio: &mut dyn FnMut(&Path)) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if is_hidden_path(&path) {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_dir() {
            if depth < DOWNLOADS_MAX_DEPTH {
                walk_download_audio(&path, depth + 1, on_audio);
            }
            continue;
        }
        if file_type.is_file() && is_audio_file(&path) {
            on_audio(&path);
        }
    }
}

fn is_hidden_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with('.'))
}

fn is_audio_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            AUDIO_EXTENSIONS
                .iter()
                .any(|known| e.eq_ignore_ascii_case(known))
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn song(id: &str) -> Song {
        Song::remote(id, format!("t-{id}"), "a", "1:00")
    }

    fn radio(id: &str) -> Song {
        Song::from_source(
            crate::search_source::SearchSource::RadioBrowser,
            id,
            format!("radio-{id}"),
            "KR / MP3",
            "",
            crate::api::PlayableRef::RadioStream {
                url: format!("https://example.com/{id}.mp3"),
            },
        )
    }

    #[test]
    fn remove_favorite_at_drops_the_indexed_track() {
        let mut lib = Library::default();
        lib.toggle_favorite(&song("a"));
        lib.toggle_favorite(&song("b"));
        assert!(lib.remove_favorite_at(0));
        let ids: Vec<&str> = lib.favorites.iter().map(|s| s.video_id.as_str()).collect();
        assert_eq!(ids, vec!["a"]);
        assert!(!lib.remove_favorite_at(5));
        assert_eq!(lib.favorites.len(), 1);
    }

    #[test]
    fn history_is_capped() {
        let mut lib = Library::default();
        for i in 0..(HISTORY_MAX + 25) {
            lib.record_play(&song(&i.to_string()));
        }
        assert_eq!(lib.history.len(), HISTORY_MAX);
        assert_eq!(
            lib.history.front().unwrap().video_id,
            (HISTORY_MAX + 24).to_string()
        );
    }

    #[test]
    fn loaded_library_is_trimmed_to_caps() {
        let mut lib = Library {
            favorites: (0..(FAVORITES_MAX + 25))
                .map(|i| song(&format!("fav-{i}")))
                .collect(),
            history: (0..(HISTORY_MAX + 25))
                .map(|i| song(&format!("hist-{i}")))
                .collect(),
            ..Library::default()
        };
        lib.trim_to_caps();
        assert_eq!(lib.favorites.len(), FAVORITES_MAX);
        assert_eq!(lib.history.len(), HISTORY_MAX);
    }

    #[test]
    fn trim_moves_legacy_radio_entries_out_of_song_lists() {
        let fav_radio = radio("fav-radio");
        let hist_radio = radio("hist-radio");
        let mut lib = Library {
            favorites: vec![fav_radio],
            history: VecDeque::from(vec![hist_radio]),
            ..Library::default()
        };

        lib.trim_to_caps();

        assert!(lib.favorites.is_empty());
        assert!(lib.history.is_empty());
        assert_eq!(
            lib.radio_favorites
                .iter()
                .map(|s| s.video_id.as_str())
                .collect::<Vec<_>>(),
            vec!["rad:fav-radio"]
        );
        assert_eq!(
            lib.radios
                .iter()
                .map(|s| s.video_id.as_str())
                .collect::<Vec<_>>(),
            vec!["rad:hist-radio"]
        );
    }

    #[test]
    fn scan_downloads_finds_supported_audio_files() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("b.MP3"), b"").unwrap();
        fs::write(dir.join("a.m4a"), b"").unwrap();
        fs::write(dir.join("note.txt"), b"").unwrap();
        fs::create_dir_all(dir.join("Artist").join("Album")).unwrap();
        fs::write(dir.join("Artist").join("cover.mp3"), b"").unwrap();
        fs::write(dir.join("Artist").join("Album").join("nested.flac"), b"").unwrap();
        fs::create_dir_all(dir.join("Artist").join("Album").join("extra")).unwrap();
        fs::write(
            dir.join("Artist")
                .join("Album")
                .join("extra")
                .join("too-deep.wav"),
            b"",
        )
        .unwrap();
        fs::create_dir_all(dir.join(".hidden")).unwrap();
        fs::write(dir.join(".hidden").join("secret.mp3"), b"").unwrap();

        let scan = scan_downloads(&dir);
        let titles: Vec<&str> = scan.songs.iter().map(|s| s.title.as_str()).collect();
        assert_eq!(titles, vec!["a", "nested", "cover", "b"]);
        assert!(!scan.truncated);
        assert_eq!(scan.limit, DOWNLOADS_MAX);
        assert!(scan.songs.iter().all(Song::is_local));
        assert!(scan.songs.iter().all(|s| s.video_id.starts_with("local:")));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn scan_downloads_reports_when_cap_hides_files() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        for i in 0..=DOWNLOADS_MAX {
            fs::write(dir.join(format!("track{i:04}.mp3")), b"").unwrap();
        }

        let scan = scan_downloads(&dir);

        assert!(scan.truncated);
        assert_eq!(scan.songs.len(), DOWNLOADS_MAX);
        assert_eq!(
            scan.songs.first().map(|s| s.title.as_str()),
            Some("track0000")
        );
        assert_eq!(
            scan.songs.last().map(|s| s.title.as_str()),
            Some("track0998")
        );

        let _ = fs::remove_dir_all(dir);
    }

    fn temp_dir() -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "yututui-library-test-{}-{nanos}",
            std::process::id()
        ))
    }
}
