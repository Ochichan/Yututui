use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use super::LocalIndex;
use super::model::{AudioFormat, LocalAlbumId, LocalArtistId, LocalTrack, LocalTrackId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum LocalFindScope {
    #[default]
    All,
    Tracks,
    Albums,
    Artists,
    Genres,
    Folders,
    Playlists,
}

impl LocalFindScope {
    pub const RESULT_GROUPS: [Self; 6] = [
        Self::Tracks,
        Self::Albums,
        Self::Artists,
        Self::Genres,
        Self::Folders,
        Self::Playlists,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum LocalFindSort {
    #[default]
    Relevance,
    Title,
    Artist,
    Album,
    Year,
    Recent,
}

impl LocalFindSort {
    pub const ALL: [Self; 6] = [
        Self::Relevance,
        Self::Title,
        Self::Artist,
        Self::Album,
        Self::Year,
        Self::Recent,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Relevance => "relevance",
            Self::Title => "title",
            Self::Artist => "artist",
            Self::Album => "album",
            Self::Year => "year",
            Self::Recent => "recent",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|sort| sort.as_str() == value)
    }
}

mod query;
#[path = "find/search.rs"]
mod search;
use query::normalize_text;
pub use query::{
    LocalFindCommand, LocalFindCommandQuery, LocalFindField, LocalFindIs, LocalFindMissing,
    LocalFindParseError, LocalFindParseErrorKind, LocalFindQuery, LocalFindTerm,
    LocalFindYearRange,
};
use search::TermMask;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LocalFindCorpusRevision {
    pub index: u64,
    pub playlists: u64,
    pub downloads: u64,
    pub options: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalFindCorpusOptions {
    pub downloaded_roots: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalFindPlaylistInput {
    pub id: String,
    pub name: String,
    pub entries: Vec<LocalFindPlaylistEntryInput>,
}

/// `readable_local_path` must be caller-validated; the resolver performs no filesystem I/O.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LocalFindPlaylistEntryInput {
    pub local_track_id: Option<LocalTrackId>,
    pub readable_local_path: Option<PathBuf>,
    pub stable_keys: Vec<String>,
    pub isrc: Option<String>,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalFindPlaylistMatch {
    LocalPath,
    StableIdentity,
    Isrc,
    Metadata,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalFindPlaylistEntryResolution {
    Resolved {
        track_id: LocalTrackId,
        matched_by: LocalFindPlaylistMatch,
    },
    Unresolved,
    Ambiguous,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFindPlaylistProjection {
    pub id: String,
    pub name: String,
    pub total_track_count: usize,
    pub track_ids: Vec<LocalTrackId>,
    pub resolutions: Vec<LocalFindPlaylistEntryResolution>,
}

impl LocalFindPlaylistProjection {
    pub fn locally_playable_count(&self) -> usize {
        self.track_ids.len()
    }

    pub fn unresolved_count(&self) -> usize {
        self.resolutions
            .iter()
            .filter(|resolution| matches!(resolution, LocalFindPlaylistEntryResolution::Unresolved))
            .count()
    }

    pub fn ambiguous_count(&self) -> usize {
        self.resolutions
            .iter()
            .filter(|resolution| matches!(resolution, LocalFindPlaylistEntryResolution::Ambiguous))
            .count()
    }
}

pub fn resolve_playlist_projection(
    tracks: &[LocalTrack],
    playlist: &LocalFindPlaylistInput,
) -> LocalFindPlaylistProjection {
    PlaylistResolver::new(tracks).resolve(playlist)
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LocalFindHitId {
    Track(LocalTrackId),
    Album(LocalAlbumId),
    Artist(LocalArtistId),
    Genre(String),
    Folder(PathBuf),
    Playlist(String),
    Command(LocalFindCommand),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalFindMatchReason {
    PlaylistName,
    ResolvedLocalTrack,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFindHit {
    pub id: LocalFindHitId,
    pub label: String,
    pub secondary: String,
    pub year: Option<i32>,
    pub locally_playable_count: usize,
    pub total_track_count: usize,
    pub match_reason: Option<LocalFindMatchReason>,
}

impl LocalFindHit {
    pub fn is_playable(&self) -> bool {
        self.locally_playable_count > 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFindGroup {
    pub scope: LocalFindScope,
    pub hits: Vec<Arc<LocalFindHit>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalFindSnapshot {
    pub generation: u64,
    pub corpus_revision: LocalFindCorpusRevision,
    pub query: LocalFindQuery,
    pub scope: LocalFindScope,
    pub sort: LocalFindSort,
    pub groups: Vec<LocalFindGroup>,
    pub total_hits: usize,
}

impl LocalFindSnapshot {
    pub fn hits(&self) -> impl Iterator<Item = &LocalFindHit> {
        self.groups
            .iter()
            .flat_map(|group| group.hits.iter())
            .map(Arc::as_ref)
    }

    pub fn hit_at(&self, mut index: usize) -> Option<&LocalFindHit> {
        for group in &self.groups {
            if index < group.hits.len() {
                return group.hits.get(index).map(Arc::as_ref);
            }
            index -= group.hits.len();
        }
        None
    }
}

#[derive(Debug, Clone, Default)]
struct SearchFields {
    title: String,
    artists: Box<[String]>,
    album: Option<String>,
    album_artist: Option<String>,
    genres: Box<[String]>,
    paths: [String; 2],
    format: Option<String>,
}

impl SearchFields {
    fn values(&self, field: LocalFindField) -> impl Iterator<Item = &str> {
        let fields: &[String] = match field {
            LocalFindField::Title => std::slice::from_ref(&self.title),
            LocalFindField::TrackArtist => &self.artists,
            LocalFindField::Album => self.album.as_slice(),
            LocalFindField::AlbumArtist => self.album_artist.as_slice(),
            LocalFindField::Genre => &self.genres,
            LocalFindField::Path => &self.paths,
            LocalFindField::Format => self.format.as_slice(),
            LocalFindField::Any => &[],
        };
        fields.iter().map(String::as_str)
    }

    fn major_values(&self) -> impl Iterator<Item = &str> {
        std::iter::once(&self.title)
            .chain(self.artists.iter())
            .chain(self.album.iter())
            .chain(self.album_artist.iter())
            .chain(self.genres.iter())
            .map(String::as_str)
    }

    fn all_values(&self) -> impl Iterator<Item = &str> {
        self.major_values()
            .chain(self.paths.iter().map(String::as_str))
            .chain(self.format.as_deref())
    }
}

fn sort_key_from(value: &str) -> Arc<str> {
    static EMPTY: std::sync::OnceLock<Arc<str>> = std::sync::OnceLock::new();
    if value.is_empty() {
        Arc::clone(EMPTY.get_or_init(|| Arc::from("")))
    } else {
        Arc::from(value)
    }
}

#[derive(Debug, Clone)]
struct TrackSearchData {
    fields: SearchFields,
    year: Option<i32>,
    modified_at: i64,
    lossless: bool,
    downloaded: bool,
    missing_artist: bool,
    missing_album: bool,
    missing_cover: bool,
    album_sort: Arc<str>,
    artist_sort: Arc<str>,
    disc_no: Option<u32>,
    track_no: Option<u32>,
    title_sort: Arc<str>,
}

impl TrackSearchData {
    fn matches_predicate(&self, predicate: LocalFindIs) -> bool {
        match predicate {
            LocalFindIs::Lossless => self.lossless,
            LocalFindIs::Downloaded => self.downloaded,
            LocalFindIs::LocalOnly => !self.downloaded,
        }
    }

    fn is_missing(&self, field: LocalFindMissing) -> bool {
        match field {
            LocalFindMissing::Artist => self.missing_artist,
            LocalFindMissing::Album => self.missing_album,
            LocalFindMissing::Cover => self.missing_cover,
        }
    }
}

#[derive(Debug, Clone)]
struct SearchDocument {
    hit: Arc<LocalFindHit>,
    label_sort: Arc<str>,
    secondary_sort: Arc<str>,
    members: Vec<usize>,
    mask: TermMask,
    recent: i64,
    artist_sort: Arc<str>,
    album_sort: Arc<str>,
}

#[derive(Debug, Clone)]
pub struct LocalFindCorpus {
    revision: LocalFindCorpusRevision,
    library: Arc<LibraryDocuments>,
    playlists: Vec<SearchDocument>,
    playlist_rows: BTreeMap<LocalFindHitId, usize>,
}

#[derive(Debug, Clone)]
struct LibraryDocuments {
    index: Arc<LocalIndex>,
    options: LocalFindCorpusOptions,
    source_rows: Vec<usize>,
    order: BTreeMap<LocalTrackId, usize>,
    tracks: Vec<SearchDocument>,
    title_ranks: Vec<usize>,
    albums: Vec<SearchDocument>,
    artists: Vec<SearchDocument>,
    genres: Vec<SearchDocument>,
    folders: Vec<SearchDocument>,
    track_data: Vec<TrackSearchData>,
    collections: BTreeMap<LocalFindHitId, (LocalFindScope, usize)>,
}

#[derive(Debug, Clone)]
pub struct LocalFindBuild {
    pub(crate) index: Arc<LocalIndex>,
    pub(crate) revision: LocalFindCorpusRevision,
    pub(crate) options: LocalFindCorpusOptions,
    reuse: Option<Arc<LibraryDocuments>>,
}

impl LocalFindBuild {
    pub(crate) fn new(
        index: Arc<LocalIndex>,
        revision: LocalFindCorpusRevision,
        options: LocalFindCorpusOptions,
        previous: Option<&LocalFindCorpus>,
    ) -> Self {
        let reuse = previous
            .filter(|old| {
                Arc::ptr_eq(&index, &old.library.index)
                    && old.library.options == options
                    && old.revision.index == revision.index
                    && old.revision.downloads == revision.downloads
                    && old.revision.options == revision.options
            })
            .map(|old| Arc::clone(&old.library));
        Self {
            index,
            revision,
            options,
            reuse,
        }
    }

    pub(crate) fn finish(self, playlists: &[LocalFindPlaylistInput]) -> LocalFindCorpus {
        if let Some(library) = self.reuse {
            LocalFindCorpus::with_playlists(library, playlists, self.revision)
        } else {
            LocalFindCorpus::build_from_index(self.index, playlists, self.revision, &self.options)
        }
    }
}

impl SearchDocument {
    fn compare_title(&self, other: &Self) -> Ordering {
        self.label_sort
            .cmp(&other.label_sort)
            .then_with(|| self.secondary_sort.cmp(&other.secondary_sort))
            .then_with(|| self.hit.id.cmp(&other.hit.id))
    }

    fn index_members(&mut self, tracks: &[Self]) {
        self.mask = TermMask::from_values(
            [self.label_sort.as_ref(), self.secondary_sort.as_ref()].into_iter(),
        );
        for &slot in &self.members {
            self.mask.include(&tracks[slot].mask);
        }
    }
}

impl LocalFindCorpus {
    pub fn from_tracks(tracks: &[LocalTrack]) -> Self {
        Self::build(
            tracks,
            &[],
            LocalFindCorpusRevision::default(),
            &LocalFindCorpusOptions::default(),
        )
    }

    pub fn build(
        tracks: &[LocalTrack],
        playlists: &[LocalFindPlaylistInput],
        revision: LocalFindCorpusRevision,
        options: &LocalFindCorpusOptions,
    ) -> Self {
        Self::build_from_index(
            Arc::new(LocalIndex {
                tracks: tracks.to_vec(),
                ..Default::default()
            }),
            playlists,
            revision,
            options,
        )
    }

    pub(crate) fn build_from_index(
        index: Arc<LocalIndex>,
        playlists: &[LocalFindPlaylistInput],
        revision: LocalFindCorpusRevision,
        options: &LocalFindCorpusOptions,
    ) -> Self {
        let tracks = index.tracks();
        let unique: BTreeMap<_, _> = tracks
            .iter()
            .enumerate()
            .map(|(i, track)| (&track.id, i))
            .collect();
        let mut rows: Vec<_> = unique
            .into_values()
            .map(|i| (i, track_search_data(&tracks[i], options)))
            .collect();
        rows.sort_unstable_by(|(left, a), (right, b)| {
            compare_canonical_tracks(a, b).then_with(|| tracks[*left].id.cmp(&tracks[*right].id))
        });
        let order: BTreeMap<_, _> = rows
            .iter()
            .enumerate()
            .map(|(slot, (i, _))| (tracks[*i].id.clone(), slot))
            .collect();
        let mut track_docs = Vec::with_capacity(rows.len());
        for (slot, (i, data)) in rows.iter().enumerate() {
            let track = &tracks[*i];
            track_docs.push(SearchDocument {
                label_sort: data.title_sort.clone(),
                secondary_sort: data.artist_sort.clone(),
                members: vec![slot],
                mask: TermMask::from_values(
                    data.fields
                        .all_values()
                        .chain([data.title_sort.as_ref(), data.artist_sort.as_ref()]),
                ),
                recent: track.modified_at,
                artist_sort: data.artist_sort.clone(),
                album_sort: data.album_sort.clone(),
                hit: Arc::new(LocalFindHit {
                    id: LocalFindHitId::Track(track.id.clone()),
                    label: track.display_title(),
                    secondary: track.display_artist(),
                    year: track.year,
                    locally_playable_count: 1,
                    total_track_count: 1,
                    match_reason: None,
                }),
            });
        }

        let (source_rows, track_data): (Vec<_>, Vec<_>) = rows.into_iter().unzip();
        let mut slots = vec![usize::MAX; tracks.len()];
        for (slot, &row) in source_rows.iter().enumerate() {
            slots[row] = slot;
        }
        // Earlier occurrences of a duplicate ID contribute their own groups but
        // refer to the canonical (last) track in every collection.
        if source_rows.len() != tracks.len() {
            for (track, slot) in tracks.iter().zip(&mut slots) {
                if *slot == usize::MAX {
                    *slot = order[&track.id];
                }
            }
        }
        let mut albums = build_albums(tracks, &track_data, &slots);
        let mut artists = build_artists(tracks, &track_data, &slots);
        let mut genres = build_genres(tracks, &track_data, &slots);
        let mut folders = build_folders(tracks, &track_data, &slots);
        drop(slots);
        let mut collections = BTreeMap::new();
        for (scope, documents) in [
            (LocalFindScope::Albums, &mut albums),
            (LocalFindScope::Artists, &mut artists),
            (LocalFindScope::Genres, &mut genres),
            (LocalFindScope::Folders, &mut folders),
        ] {
            for (index, document) in documents.iter_mut().enumerate() {
                document.index_members(&track_docs);
                collections.insert(document.hit.id.clone(), (scope, index));
            }
        }

        // Collection membership uses canonical album order. Search ties use title, artist and ID.
        let mut by_title: Vec<_> = (0..track_docs.len()).collect();
        by_title.sort_unstable_by(|&a, &b| track_docs[a].compare_title(&track_docs[b]));
        let mut title_ranks = vec![0; by_title.len()];
        for (rank, slot) in by_title.into_iter().enumerate() {
            title_ranks[slot] = rank;
        }
        let library = Arc::new(LibraryDocuments {
            title_ranks,
            index,
            options: options.clone(),
            source_rows,
            order,
            tracks: track_docs,
            albums,
            artists,
            genres,
            folders,
            track_data,
            collections,
        });
        Self::with_playlists(library, playlists, revision)
    }

    fn with_playlists(
        library: Arc<LibraryDocuments>,
        inputs: &[LocalFindPlaylistInput],
        revision: LocalFindCorpusRevision,
    ) -> Self {
        let mut playlists = Vec::with_capacity(inputs.len());
        let mut playlist_rows = BTreeMap::new();
        if !inputs.is_empty() {
            let resolver = PlaylistResolver::new(library.index.tracks());
            for input in inputs {
                let mut document =
                    playlist_document(resolver.resolve(input), &library.track_data, &library.order);
                document.index_members(&library.tracks);
                playlist_rows.insert(document.hit.id.clone(), playlists.len());
                playlists.push(document);
            }
        }
        Self {
            revision,
            library,
            playlists,
            playlist_rows,
        }
    }

    pub fn revision(&self) -> LocalFindCorpusRevision {
        self.revision
    }

    pub fn is_empty(&self) -> bool {
        self.library.tracks.is_empty()
    }

    pub fn track_count(&self) -> usize {
        self.library.tracks.len()
    }

    pub fn local_track(&self, id: &LocalTrackId) -> Option<&LocalTrack> {
        self.library
            .order
            .get(id)
            .map(|&slot| &self.library.index.tracks[self.library.source_rows[slot]])
    }

    fn members(&self, hit: &LocalFindHitId) -> Option<&[usize]> {
        if let LocalFindHitId::Track(id) = hit {
            return self.library.order.get(id).map(std::slice::from_ref);
        }
        if matches!(hit, LocalFindHitId::Playlist(_)) {
            return Some(&self.playlists[*self.playlist_rows.get(hit)?].members);
        }
        let &(scope, index) = self.library.collections.get(hit)?;
        Some(&self.documents(scope)[index].members)
    }

    fn expand_members(&self, members: impl IntoIterator<Item = usize>) -> Vec<LocalTrackId> {
        let mut seen = BTreeSet::new();
        members
            .into_iter()
            .filter(|slot| seen.insert(*slot))
            .map(|slot| {
                self.library.index.tracks[self.library.source_rows[slot]]
                    .id
                    .clone()
            })
            .collect()
    }

    pub fn mix_for_hit(&self, hit: &LocalFindHitId) -> Option<Vec<LocalTrackId>> {
        Some(self.expand_members(self.members(hit)?.iter().copied()))
    }

    /// Returns `None` on revision mismatch; All/Tracks expands direct track hits only.
    pub fn mix_for_snapshot(&self, snapshot: &LocalFindSnapshot) -> Option<Vec<LocalTrackId>> {
        if snapshot.corpus_revision != self.revision {
            return None;
        }
        let mut expanded = Vec::new();
        let direct_tracks_only =
            matches!(snapshot.scope, LocalFindScope::All | LocalFindScope::Tracks);
        for group in snapshot
            .groups
            .iter()
            .filter(|group| !direct_tracks_only || group.scope == LocalFindScope::Tracks)
        {
            for hit in &group.hits {
                expanded.extend_from_slice(self.members(&hit.id)?);
            }
        }
        Some(self.expand_members(expanded))
    }
}

pub fn dedupe_track_ids(track_ids: impl IntoIterator<Item = LocalTrackId>) -> Vec<LocalTrackId> {
    let mut seen = BTreeSet::new();
    track_ids
        .into_iter()
        .filter(|id| seen.insert(id.clone()))
        .collect()
}

fn track_search_data(track: &LocalTrack, options: &LocalFindCorpusOptions) -> TrackSearchData {
    let title = normalize_text(&track.display_title());
    let artists = normalized_nonempty(track.artist.iter().map(String::as_str));
    let album = normalize_optional(track.album.as_deref());
    let album_artist = normalize_optional(track.album_artist.as_deref());
    let genres = normalized_nonempty(track.genre.iter().map(String::as_str));
    let path = normalize_text(&track.path.to_string_lossy());
    let filename = track
        .path
        .file_name()
        .and_then(|name| name.to_str())
        .map(normalize_text)
        .unwrap_or_default();
    let format = track.format.as_ref().map(audio_format_key);

    let downloaded = track.linked_video_id.is_some()
        || track.origin_key.is_some()
        || track.origin_url.is_some()
        || track.import_session_id.is_some()
        || options
            .downloaded_roots
            .iter()
            .any(|root| track.path.starts_with(root));
    TrackSearchData {
        title_sort: sort_key_from(&title),
        album_sort: sort_key_from(album.as_deref().unwrap_or_default()),
        artist_sort: sort_key_from(
            album_artist
                .as_deref()
                .or_else(|| artists.first().map(String::as_str))
                .unwrap_or_default(),
        ),
        fields: SearchFields {
            title,
            artists: artists.into_boxed_slice(),
            album,
            album_artist,
            genres: genres.into_boxed_slice(),
            paths: [filename, path],
            format,
        },
        year: track.year,
        modified_at: track.modified_at,
        downloaded,
        lossless: matches!(track.format, Some(AudioFormat::Flac | AudioFormat::Wav)),
        missing_artist: track.artist.iter().all(|artist| artist.trim().is_empty()),
        missing_album: track
            .album
            .as_deref()
            .is_none_or(|album| album.trim().is_empty()),
        missing_cover: track
            .embedded_art_key
            .as_deref()
            .is_none_or(|cover| cover.trim().is_empty()),
        disc_no: track.disc_no,
        track_no: track.track_no,
    }
}

fn audio_format_key(format: &AudioFormat) -> String {
    match format {
        AudioFormat::Aac => "aac".to_owned(),
        AudioFormat::Flac => "flac".to_owned(),
        AudioFormat::M4a => "m4a".to_owned(),
        AudioFormat::Mp3 => "mp3".to_owned(),
        AudioFormat::Ogg => "ogg".to_owned(),
        AudioFormat::Opus => "opus".to_owned(),
        AudioFormat::Wav => "wav".to_owned(),
        AudioFormat::Wma => "wma".to_owned(),
        AudioFormat::Other(other) => normalize_text(other.trim()),
    }
}

fn normalize_optional(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(normalize_text)
}

fn normalized_nonempty<'a>(values: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut values = values
        .into_iter()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(normalize_text)
        .collect::<Vec<_>>();
    values.sort();
    values.dedup();
    values
}

fn compare_canonical_tracks(
    left_track: &TrackSearchData,
    right_track: &TrackSearchData,
) -> Ordering {
    left_track
        .artist_sort
        .cmp(&right_track.artist_sort)
        .then_with(|| left_track.album_sort.cmp(&right_track.album_sort))
        .then_with(|| option_asc(left_track.disc_no, right_track.disc_no))
        .then_with(|| option_asc(left_track.track_no, right_track.track_no))
        .then_with(|| left_track.title_sort.cmp(&right_track.title_sort))
}

fn option_asc<T: Ord>(left: Option<T>, right: Option<T>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

fn ordered_members(mut slots: Vec<usize>) -> Vec<usize> {
    slots.sort_unstable();
    slots.dedup();
    slots
}

#[derive(Default)]
struct CollectionBuilder {
    display: String,
    secondary: String,
    members: Vec<usize>,
}

fn choose_display(current: &mut String, candidate: &str) {
    let candidate = candidate.trim();
    if candidate.is_empty() || current == candidate {
        return;
    }
    if current.is_empty()
        || normalize_text(candidate)
            .cmp(&normalize_text(current))
            .then_with(|| candidate.cmp(current))
            == Ordering::Less
    {
        *current = candidate.to_owned();
    }
}

fn document_stats(members: &[usize], track_data: &[TrackSearchData]) -> (Option<i32>, i64) {
    let year = members
        .iter()
        .filter_map(|&slot| track_data[slot].year)
        .min();
    let recent = members
        .iter()
        .map(|&slot| track_data[slot].modified_at)
        .max()
        .unwrap_or_default();
    (year, recent)
}

fn build_albums(
    tracks: &[LocalTrack],
    track_data: &[TrackSearchData],
    slots: &[usize],
) -> Vec<SearchDocument> {
    let mut groups = BTreeMap::<(String, String), CollectionBuilder>::new();
    for (track, &slot) in tracks.iter().zip(slots) {
        let Some(album) = track
            .album
            .as_deref()
            .map(str::trim)
            .filter(|album| !album.is_empty())
        else {
            continue;
        };
        let album_artist = track.grouping_album_artist();
        let key = (normalize_text(album), normalize_text(&album_artist));
        let group = groups.entry(key).or_default();
        choose_display(&mut group.display, album);
        choose_display(&mut group.secondary, &album_artist);
        group.members.push(slot);
    }
    groups
        .into_iter()
        .map(|((album_key, artist_key), group)| {
            let ids = ordered_members(group.members);
            let (year, recent) = document_stats(&ids, track_data);
            let count = ids.len();
            let album_sort = sort_key_from(&album_key);
            let artist_sort = sort_key_from(&artist_key);
            SearchDocument {
                label_sort: Arc::clone(&album_sort),
                secondary_sort: Arc::clone(&artist_sort),
                members: ids,
                mask: TermMask::default(),
                recent,
                artist_sort,
                album_sort,
                hit: Arc::new(LocalFindHit {
                    id: LocalFindHitId::Album(LocalAlbumId::from_parts(
                        &group.display,
                        &group.secondary,
                    )),
                    label: group.display,
                    secondary: group.secondary,
                    year,
                    locally_playable_count: count,
                    total_track_count: count,
                    match_reason: None,
                }),
            }
        })
        .collect()
}

fn build_artists(
    tracks: &[LocalTrack],
    track_data: &[TrackSearchData],
    slots: &[usize],
) -> Vec<SearchDocument> {
    let mut groups = BTreeMap::<String, CollectionBuilder>::new();
    for (track, &slot) in tracks.iter().zip(slots) {
        let mut names = track
            .artist
            .iter()
            .map(String::as_str)
            .chain(track.album_artist.iter().map(String::as_str))
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .collect::<Vec<_>>();
        if names.is_empty() {
            names.push("Unknown Artist");
        }
        let mut seen = BTreeSet::new();
        for name in names {
            let key = normalize_text(name);
            if !seen.insert(key.clone()) {
                continue;
            }
            let group = groups.entry(key).or_default();
            choose_display(&mut group.display, name);
            group.members.push(slot);
        }
    }
    groups
        .into_iter()
        .map(|(artist_key, group)| {
            let ids = ordered_members(group.members);
            let (year, recent) = document_stats(&ids, track_data);
            let count = ids.len();
            let artist_sort = sort_key_from(&artist_key);
            SearchDocument {
                label_sort: Arc::clone(&artist_sort),
                secondary_sort: sort_key_from(""),
                members: ids,
                mask: TermMask::default(),
                recent,
                artist_sort,
                album_sort: sort_key_from(""),
                hit: Arc::new(LocalFindHit {
                    id: LocalFindHitId::Artist(LocalArtistId::from_name(&group.display)),
                    label: group.display,
                    secondary: String::new(),
                    year,
                    locally_playable_count: count,
                    total_track_count: count,
                    match_reason: None,
                }),
            }
        })
        .collect()
}

fn build_genres(
    tracks: &[LocalTrack],
    track_data: &[TrackSearchData],
    slots: &[usize],
) -> Vec<SearchDocument> {
    let mut groups = BTreeMap::<String, CollectionBuilder>::new();
    for (track, &slot) in tracks.iter().zip(slots) {
        for genre in &track.genre {
            let genre = genre.trim();
            if genre.is_empty() {
                continue;
            }
            let key = normalize_text(genre);
            let group = groups.entry(key).or_default();
            choose_display(&mut group.display, genre);
            group.members.push(slot);
        }
    }
    groups
        .into_iter()
        .map(|(genre_key, group)| {
            let ids = ordered_members(group.members);
            let (year, recent) = document_stats(&ids, track_data);
            let count = ids.len();
            SearchDocument {
                label_sort: sort_key_from(&genre_key),
                secondary_sort: sort_key_from(""),
                members: ids,
                mask: TermMask::default(),
                recent,
                artist_sort: sort_key_from(""),
                album_sort: sort_key_from(""),
                hit: Arc::new(LocalFindHit {
                    id: LocalFindHitId::Genre(genre_key.clone()),
                    label: group.display,
                    secondary: String::new(),
                    year,
                    locally_playable_count: count,
                    total_track_count: count,
                    match_reason: None,
                }),
            }
        })
        .collect()
}

fn build_folders(
    tracks: &[LocalTrack],
    track_data: &[TrackSearchData],
    slots: &[usize],
) -> Vec<SearchDocument> {
    let mut groups = BTreeMap::<PathBuf, Vec<usize>>::new();
    for (track, &slot) in tracks.iter().zip(slots) {
        if let Some(parent) = track.path.parent() {
            groups.entry(parent.to_path_buf()).or_default().push(slot);
        }
    }
    groups
        .into_iter()
        .map(|(path, ids)| {
            let ids = ordered_members(ids);
            let (year, recent) = document_stats(&ids, track_data);
            let count = ids.len();
            let label = path
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| !name.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| path.display().to_string());
            let path_display = path.to_string_lossy().into_owned();
            let path_key = normalize_text(&path_display);
            SearchDocument {
                label_sort: sort_key_from(&normalize_text(&label)),
                secondary_sort: sort_key_from(&path_key),
                members: ids,
                mask: TermMask::default(),
                recent,
                artist_sort: sort_key_from(""),
                album_sort: sort_key_from(""),
                hit: Arc::new(LocalFindHit {
                    id: LocalFindHitId::Folder(path),
                    label,
                    secondary: path_display,
                    year,
                    locally_playable_count: count,
                    total_track_count: count,
                    match_reason: None,
                }),
            }
        })
        .collect()
}

fn playlist_document(
    projection: LocalFindPlaylistProjection,
    track_data: &[TrackSearchData],
    order: &BTreeMap<LocalTrackId, usize>,
) -> SearchDocument {
    let members: Vec<_> = projection.track_ids.iter().map(|id| order[id]).collect();
    let (year, recent) = document_stats(&members, track_data);
    let local_count = projection.locally_playable_count();
    SearchDocument {
        label_sort: sort_key_from(&normalize_text(&projection.name)),
        secondary_sort: sort_key_from(""),
        members,
        mask: TermMask::default(),
        recent,
        artist_sort: sort_key_from(""),
        album_sort: sort_key_from(""),
        hit: Arc::new(LocalFindHit {
            id: LocalFindHitId::Playlist(projection.id),
            label: projection.name,
            secondary: String::new(),
            year,
            locally_playable_count: local_count,
            total_track_count: projection.total_track_count,
            match_reason: None,
        }),
    }
}

#[derive(Default)]
struct PlaylistResolver<'a> {
    tracks: &'a [LocalTrack],
    by_title: std::cell::OnceCell<std::collections::HashMap<String, Vec<&'a LocalTrack>>>,
    ids: BTreeSet<LocalTrackId>,
    by_path: BTreeMap<PathBuf, BTreeSet<LocalTrackId>>,
    by_stable_key: BTreeMap<String, BTreeSet<LocalTrackId>>,
    by_isrc: BTreeMap<String, BTreeSet<LocalTrackId>>,
}

impl<'a> PlaylistResolver<'a> {
    fn new(tracks: &'a [LocalTrack]) -> Self {
        let mut resolver = Self {
            tracks,
            ..Self::default()
        };
        for track in tracks {
            resolver.ids.insert(track.id.clone());
            resolver
                .by_path
                .entry(track.path.clone())
                .or_default()
                .insert(track.id.clone());
            for key in [
                track.linked_video_id.as_deref(),
                track.origin_key.as_deref(),
                track.origin_url.as_deref(),
            ]
            .into_iter()
            .flatten()
            .map(str::trim)
            .filter(|key| !key.is_empty())
            {
                resolver
                    .by_stable_key
                    .entry(key.to_owned())
                    .or_default()
                    .insert(track.id.clone());
            }
            if let Some(isrc) = track
                .isrc
                .as_deref()
                .map(str::trim)
                .filter(|isrc| !isrc.is_empty())
            {
                resolver
                    .by_isrc
                    .entry(normalize_text(isrc))
                    .or_default()
                    .insert(track.id.clone());
            }
        }
        resolver
    }

    fn resolve(&self, playlist: &LocalFindPlaylistInput) -> LocalFindPlaylistProjection {
        let resolutions = playlist
            .entries
            .iter()
            .map(|entry| self.resolve_entry(entry))
            .collect::<Vec<_>>();
        let track_ids = resolutions
            .iter()
            .filter_map(|resolution| match resolution {
                LocalFindPlaylistEntryResolution::Resolved { track_id, .. } => {
                    Some(track_id.clone())
                }
                LocalFindPlaylistEntryResolution::Unresolved
                | LocalFindPlaylistEntryResolution::Ambiguous => None,
            })
            .collect();
        LocalFindPlaylistProjection {
            id: playlist.id.clone(),
            name: playlist.name.clone(),
            total_track_count: playlist.entries.len(),
            track_ids,
            resolutions,
        }
    }

    fn resolve_entry(
        &self,
        entry: &LocalFindPlaylistEntryInput,
    ) -> LocalFindPlaylistEntryResolution {
        if let Some(path) = &entry.readable_local_path
            && let Some(resolution) =
                resolve_unique(self.by_path.get(path), LocalFindPlaylistMatch::LocalPath)
        {
            return resolution;
        }

        let mut stable_candidates = BTreeSet::new();
        if let Some(id) = &entry.local_track_id
            && self.ids.contains(id)
        {
            stable_candidates.insert(id.clone());
        }
        for key in entry
            .stable_keys
            .iter()
            .map(|key| key.trim())
            .filter(|key| !key.is_empty())
        {
            if let Some(ids) = self.by_stable_key.get(key) {
                stable_candidates.extend(ids.iter().cloned());
            }
        }
        if let Some(resolution) = resolve_unique(
            (!stable_candidates.is_empty()).then_some(&stable_candidates),
            LocalFindPlaylistMatch::StableIdentity,
        ) {
            return resolution;
        }

        if let Some(isrc) = entry
            .isrc
            .as_deref()
            .map(str::trim)
            .filter(|isrc| !isrc.is_empty())
            && let Some(resolution) = resolve_unique(
                self.by_isrc.get(&normalize_text(isrc)),
                LocalFindPlaylistMatch::Isrc,
            )
        {
            return resolution;
        }

        let metadata_candidates = self.metadata_candidates(entry);
        resolve_unique(
            (!metadata_candidates.is_empty()).then_some(&metadata_candidates),
            LocalFindPlaylistMatch::Metadata,
        )
        .unwrap_or(LocalFindPlaylistEntryResolution::Unresolved)
    }

    fn metadata_candidates(&self, entry: &LocalFindPlaylistEntryInput) -> BTreeSet<LocalTrackId> {
        let title = normalize_text(entry.title.trim());
        let artists = normalized_nonempty(entry.artists.iter().map(String::as_str));
        if title.is_empty() || artists.is_empty() {
            return BTreeSet::new();
        }
        let album = normalize_optional(entry.album.as_deref());
        let titles = self.by_title.get_or_init(|| {
            let mut titles = std::collections::HashMap::<_, Vec<_>>::new();
            for track in self.tracks {
                titles
                    .entry(normalize_text(&track.display_title()))
                    .or_default()
                    .push(track);
            }
            titles
        });
        titles
            .get(&title)
            .into_iter()
            .flatten()
            .filter(|track| {
                let track_artists = normalized_nonempty(track.artist.iter().map(String::as_str));
                artists.iter().any(|artist| track_artists.contains(artist))
            })
            .filter(|track| {
                album.as_ref().is_none_or(|album| {
                    normalize_optional(track.album.as_deref()).as_ref() == Some(album)
                })
            })
            .filter(|track| {
                entry.duration_ms.is_none_or(|duration| {
                    track
                        .duration_ms
                        .is_some_and(|candidate| candidate.abs_diff(duration) <= 2_000)
                })
            })
            .map(|track| track.id.clone())
            .collect()
    }
}

fn resolve_unique(
    candidates: Option<&BTreeSet<LocalTrackId>>,
    matched_by: LocalFindPlaylistMatch,
) -> Option<LocalFindPlaylistEntryResolution> {
    let candidates = candidates?;
    match candidates.len() {
        0 => None,
        1 => Some(LocalFindPlaylistEntryResolution::Resolved {
            track_id: candidates.iter().next().expect("one candidate").clone(),
            matched_by,
        }),
        _ => Some(LocalFindPlaylistEntryResolution::Ambiguous),
    }
}

#[cfg(test)]
#[path = "find/tests.rs"]
mod tests;
