use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use super::LocalIndex;
use super::model::{LocalAlbumId, LocalArtistId, LocalTrack, LocalTrackId};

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

#[path = "find/build.rs"]
mod build;
mod query;
#[path = "find/search.rs"]
mod search;
use build::TrackIdTable;
pub use query::{
    LocalFindCommand, LocalFindCommandQuery, LocalFindField, LocalFindIs, LocalFindMissing,
    LocalFindParseError, LocalFindParseErrorKind, LocalFindQuery, LocalFindTerm,
    LocalFindYearRange,
};
use query::{empty_arc_str, normalize_text, normalize_to_arc};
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

const FLAG_LOSSLESS: u8 = 1 << 0;
const FLAG_DOWNLOADED: u8 = 1 << 1;
const FLAG_MISSING_ARTIST: u8 = 1 << 2;
const FLAG_MISSING_ALBUM: u8 = 1 << 3;
const FLAG_MISSING_COVER: u8 = 1 << 4;

#[derive(Debug, Clone, Default)]
enum FieldValues {
    #[default]
    Empty,
    One(Arc<str>),
    Many(Box<[Arc<str>]>),
}

impl FieldValues {
    fn as_slice(&self) -> &[Arc<str>] {
        match self {
            Self::Empty => &[],
            Self::One(value) => std::slice::from_ref(value),
            Self::Many(values) => values,
        }
    }
}

#[derive(Debug, Clone, Default)]
enum NormalizedPath {
    #[default]
    TrackPath,
    Owned(String),
}

#[derive(Debug, Clone, Default)]
struct SearchFields {
    title: Arc<str>,
    artists: FieldValues,
    album: Option<Arc<str>>,
    album_artist: Option<Arc<str>>,
    genres: FieldValues,
    path: NormalizedPath,
    format: Option<Cow<'static, str>>,
}

impl SearchFields {
    fn values(&self, field: LocalFindField) -> impl Iterator<Item = &str> {
        let fields: &[Arc<str>] = match field {
            LocalFindField::Title => std::slice::from_ref(&self.title),
            LocalFindField::TrackArtist => self.artists.as_slice(),
            LocalFindField::Album => self.album.as_slice(),
            LocalFindField::AlbumArtist => self.album_artist.as_slice(),
            LocalFindField::Genre => self.genres.as_slice(),
            LocalFindField::Path | LocalFindField::Format | LocalFindField::Any => &[],
        };
        fields.iter().map(Arc::as_ref)
    }

    fn major_values(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.title.as_ref())
            .chain(self.artists.as_slice().iter().map(Arc::as_ref))
            .chain(self.album.as_deref())
            .chain(self.album_artist.as_deref())
            .chain(self.genres.as_slice().iter().map(Arc::as_ref))
    }

    fn path_str<'a>(&'a self, track: &'a LocalTrack) -> &'a str {
        match &self.path {
            NormalizedPath::TrackPath => track.path.to_str().unwrap_or_default(),
            NormalizedPath::Owned(path) => path.as_str(),
        }
    }
}

#[derive(Debug, Clone)]
struct TrackSearchData {
    fields: SearchFields,
    year: Option<i32>,
    modified_at: i64,
    flags: u8,
}

impl TrackSearchData {
    fn matches_predicate(&self, predicate: LocalFindIs) -> bool {
        match predicate {
            LocalFindIs::Lossless => self.flags & FLAG_LOSSLESS != 0,
            LocalFindIs::Downloaded => self.flags & FLAG_DOWNLOADED != 0,
            LocalFindIs::LocalOnly => self.flags & FLAG_DOWNLOADED == 0,
        }
    }

    fn is_missing(&self, field: LocalFindMissing) -> bool {
        match field {
            LocalFindMissing::Artist => self.flags & FLAG_MISSING_ARTIST != 0,
            LocalFindMissing::Album => self.flags & FLAG_MISSING_ALBUM != 0,
            LocalFindMissing::Cover => self.flags & FLAG_MISSING_COVER != 0,
        }
    }
}

#[derive(Debug, Clone)]
enum DocMembers {
    One(usize),
    Many(Box<[usize]>),
}

impl DocMembers {
    fn from_vec(mut members: Vec<usize>) -> Self {
        if members.len() == 1 {
            Self::One(members.pop().expect("one member"))
        } else {
            Self::Many(members.into_boxed_slice())
        }
    }

    fn as_slice(&self) -> &[usize] {
        match self {
            Self::One(slot) => std::slice::from_ref(slot),
            Self::Many(slots) => slots,
        }
    }
}

#[derive(Debug)]
enum DocumentHit {
    Ready(Arc<LocalFindHit>),
    LazyTrack {
        source_row: usize,
        year: Option<i32>,
        cached: OnceLock<Arc<LocalFindHit>>,
    },
}

#[cfg(test)]
impl Clone for DocumentHit {
    fn clone(&self) -> Self {
        match self {
            Self::Ready(hit) => Self::Ready(Arc::clone(hit)),
            Self::LazyTrack {
                source_row,
                year,
                cached,
            } => {
                let next = OnceLock::new();
                if let Some(hit) = cached.get() {
                    let _ = next.set(Arc::clone(hit));
                }
                Self::LazyTrack {
                    source_row: *source_row,
                    year: *year,
                    cached: next,
                }
            }
        }
    }
}

impl DocumentHit {
    fn lazy_track(source_row: usize, year: Option<i32>) -> Self {
        Self::LazyTrack {
            source_row,
            year,
            cached: OnceLock::new(),
        }
    }

    fn year(&self) -> Option<i32> {
        match self {
            Self::Ready(hit) => hit.year,
            Self::LazyTrack { year, .. } => *year,
        }
    }

    fn locally_playable_count(&self) -> usize {
        match self {
            Self::Ready(hit) => hit.locally_playable_count,
            Self::LazyTrack { .. } => 1,
        }
    }

    fn cmp_id(&self, other: &Self, tracks: &[LocalTrack]) -> Ordering {
        match (self, other) {
            (
                Self::LazyTrack {
                    source_row: left, ..
                },
                Self::LazyTrack {
                    source_row: right, ..
                },
            ) => tracks[*left].id.cmp(&tracks[*right].id),
            (Self::Ready(left), Self::Ready(right)) => left.id.cmp(&right.id),
            (left, right) => left
                .materialize(tracks)
                .id
                .cmp(&right.materialize(tracks).id),
        }
    }

    fn materialize(&self, tracks: &[LocalTrack]) -> Arc<LocalFindHit> {
        match self {
            Self::Ready(hit) => Arc::clone(hit),
            Self::LazyTrack {
                source_row, cached, ..
            } => Arc::clone(cached.get_or_init(|| {
                let track = &tracks[*source_row];
                Arc::new(LocalFindHit {
                    id: LocalFindHitId::Track(track.id.clone()),
                    label: track.display_title(),
                    secondary: track.display_artist(),
                    year: track.year,
                    locally_playable_count: 1,
                    total_track_count: 1,
                    match_reason: None,
                })
            })),
        }
    }
}

#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
struct SearchDocument {
    hit: DocumentHit,
    label_sort: Arc<str>,
    secondary_sort: Arc<str>,
    members: DocMembers,
    mask: TermMask,
    recent: i64,
    artist_sort: Arc<str>,
    album_sort: Arc<str>,
}

#[derive(Debug, Clone)]
pub struct LocalFindCorpus {
    revision: LocalFindCorpusRevision,
    library: Arc<LibraryDocuments>,
    playlists: Arc<Vec<SearchDocument>>,
    playlist_rows: Arc<BTreeMap<LocalFindHitId, usize>>,
}

#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
struct LibraryDocuments {
    index: Arc<LocalIndex>,
    options: LocalFindCorpusOptions,
    source_rows: Vec<usize>,
    order: TrackIdTable,
    tracks: Vec<SearchDocument>,
    title_ranks: Vec<usize>,
    albums: Vec<SearchDocument>,
    artists: Vec<SearchDocument>,
    genres: Vec<SearchDocument>,
    folders: Vec<SearchDocument>,
    track_data: Vec<TrackSearchData>,
    collections: HashMap<LocalFindHitId, (LocalFindScope, usize)>,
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
    fn compare_title(&self, other: &Self, tracks: &[LocalTrack]) -> Ordering {
        self.label_sort
            .cmp(&other.label_sort)
            .then_with(|| self.secondary_sort.cmp(&other.secondary_sort))
            .then_with(|| self.hit.cmp_id(&other.hit, tracks))
    }

    fn index_members(&mut self, tracks: &[Self]) {
        self.mask = TermMask::from_values(
            [self.label_sort.as_ref(), self.secondary_sort.as_ref()].into_iter(),
        );
        for &slot in self.members.as_slice() {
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
        let library = Arc::new(build::build_library_documents(index, options));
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
                let mut document = playlist_document(resolver.resolve(input), &library);
                document.index_members(&library.tracks);
                if let DocumentHit::Ready(hit) = &document.hit {
                    playlist_rows.insert(hit.id.clone(), playlists.len());
                }
                playlists.push(document);
            }
        }
        Self {
            revision,
            library,
            playlists: Arc::new(playlists),
            playlist_rows: Arc::new(playlist_rows),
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
        let tracks = self.library.index.tracks();
        self.library
            .order
            .get(tracks, &self.library.source_rows, id)
            .map(|slot| &tracks[self.library.source_rows[slot]])
    }

    fn members(&self, hit: &LocalFindHitId) -> Option<&[usize]> {
        if let LocalFindHitId::Track(id) = hit {
            let slot = self.library.order.get(
                self.library.index.tracks(),
                &self.library.source_rows,
                id,
            )?;
            return Some(self.library.tracks[slot].members.as_slice());
        }
        if matches!(hit, LocalFindHitId::Playlist(_)) {
            return Some(
                self.playlists[*self.playlist_rows.get(hit)?]
                    .members
                    .as_slice(),
            );
        }
        let &(scope, index) = self.library.collections.get(hit)?;
        Some(self.documents(scope)[index].members.as_slice())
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

fn playlist_document(
    projection: LocalFindPlaylistProjection,
    library: &LibraryDocuments,
) -> SearchDocument {
    let tracks = library.index.tracks();
    let members: Vec<_> = projection
        .track_ids
        .iter()
        .map(|id| {
            library
                .order
                .get(tracks, &library.source_rows, id)
                .expect("resolved playlist track exists in index")
        })
        .collect();
    let (year, recent) = document_stats(&members, &library.track_data);
    let local_count = projection.locally_playable_count();
    let empty = empty_arc_str();
    SearchDocument {
        label_sort: normalize_to_arc(&projection.name),
        secondary_sort: Arc::clone(&empty),
        members: DocMembers::from_vec(members),
        mask: TermMask::default(),
        recent,
        artist_sort: Arc::clone(&empty),
        album_sort: empty,
        hit: DocumentHit::Ready(Arc::new(LocalFindHit {
            id: LocalFindHitId::Playlist(projection.id),
            label: projection.name,
            secondary: String::new(),
            year,
            locally_playable_count: local_count,
            total_track_count: projection.total_track_count,
            match_reason: None,
        })),
    }
}

#[derive(Clone, Copy)]
enum IdBucket<'a> {
    One(&'a LocalTrackId),
    Ambiguous,
}

impl<'a> IdBucket<'a> {
    fn insert(slot: &mut Option<Self>, id: &'a LocalTrackId) {
        *slot = match *slot {
            None => Some(Self::One(id)),
            Some(Self::One(existing)) if existing == id => Some(Self::One(existing)),
            Some(Self::One(_)) | Some(Self::Ambiguous) => Some(Self::Ambiguous),
        };
    }

    fn merge(slot: &mut Option<Self>, other: Self) {
        match other {
            Self::One(id) => Self::insert(slot, id),
            Self::Ambiguous => *slot = Some(Self::Ambiguous),
        }
    }

    fn record_in_map<K: Eq + std::hash::Hash>(
        map: &mut HashMap<K, Self>,
        key: K,
        id: &'a LocalTrackId,
    ) {
        map.entry(key)
            .and_modify(|bucket| {
                if let Self::One(existing) = *bucket
                    && existing != id
                {
                    *bucket = Self::Ambiguous;
                }
            })
            .or_insert(Self::One(id));
    }

    fn resolve(self, matched_by: LocalFindPlaylistMatch) -> LocalFindPlaylistEntryResolution {
        match self {
            Self::One(track_id) => LocalFindPlaylistEntryResolution::Resolved {
                track_id: track_id.clone(),
                matched_by,
            },
            Self::Ambiguous => LocalFindPlaylistEntryResolution::Ambiguous,
        }
    }
}

#[derive(Default)]
struct PlaylistResolver<'a> {
    tracks: &'a [LocalTrack],
    by_title: std::cell::OnceCell<HashMap<String, Vec<&'a LocalTrack>>>,
    ids: HashSet<&'a LocalTrackId>,
    by_path: HashMap<&'a Path, IdBucket<'a>>,
    by_stable_key: HashMap<&'a str, IdBucket<'a>>,
    by_isrc: HashMap<String, IdBucket<'a>>,
}

impl<'a> PlaylistResolver<'a> {
    fn new(tracks: &'a [LocalTrack]) -> Self {
        let mut resolver = Self {
            tracks,
            by_title: std::cell::OnceCell::new(),
            ids: HashSet::with_capacity(tracks.len()),
            by_path: HashMap::with_capacity(tracks.len()),
            by_stable_key: HashMap::new(),
            by_isrc: HashMap::new(),
        };
        for track in tracks {
            resolver.ids.insert(&track.id);
            IdBucket::record_in_map(&mut resolver.by_path, track.path.as_path(), &track.id);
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
                IdBucket::record_in_map(&mut resolver.by_stable_key, key, &track.id);
            }
            if let Some(isrc) = track
                .isrc
                .as_deref()
                .map(str::trim)
                .filter(|isrc| !isrc.is_empty())
            {
                IdBucket::record_in_map(&mut resolver.by_isrc, normalize_text(isrc), &track.id);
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
            && let Some(bucket) = self.by_path.get(path.as_path()).copied()
        {
            return bucket.resolve(LocalFindPlaylistMatch::LocalPath);
        }

        let mut stable_candidates = None;
        if let Some(id) = &entry.local_track_id
            && let Some(&existing) = self.ids.get(id)
        {
            IdBucket::insert(&mut stable_candidates, existing);
        }
        for key in entry
            .stable_keys
            .iter()
            .map(|key| key.trim())
            .filter(|key| !key.is_empty())
        {
            if let Some(bucket) = self.by_stable_key.get(key).copied() {
                IdBucket::merge(&mut stable_candidates, bucket);
                if matches!(stable_candidates, Some(IdBucket::Ambiguous)) {
                    break;
                }
            }
        }
        if let Some(bucket) = stable_candidates {
            return bucket.resolve(LocalFindPlaylistMatch::StableIdentity);
        }

        if let Some(isrc) = entry
            .isrc
            .as_deref()
            .map(str::trim)
            .filter(|isrc| !isrc.is_empty())
            && let Some(bucket) = self.by_isrc.get(&normalize_text(isrc)).copied()
        {
            return bucket.resolve(LocalFindPlaylistMatch::Isrc);
        }

        self.metadata_candidates(entry)
            .map(|bucket| bucket.resolve(LocalFindPlaylistMatch::Metadata))
            .unwrap_or(LocalFindPlaylistEntryResolution::Unresolved)
    }

    fn metadata_candidates(&self, entry: &LocalFindPlaylistEntryInput) -> Option<IdBucket<'a>> {
        let title = normalize_text(entry.title.trim());
        let artists = normalized_nonempty(entry.artists.iter().map(String::as_str));
        if title.is_empty() || artists.is_empty() {
            return None;
        }
        let album = normalize_optional(entry.album.as_deref());
        let titles = self.by_title.get_or_init(|| {
            let mut titles = HashMap::<_, Vec<_>>::with_capacity(self.tracks.len());
            for track in self.tracks {
                titles
                    .entry(normalize_text(&track.display_title()))
                    .or_default()
                    .push(track);
            }
            titles
        });
        let mut matched = None;
        for track in titles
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
        {
            IdBucket::insert(&mut matched, &track.id);
            if matches!(matched, Some(IdBucket::Ambiguous)) {
                break;
            }
        }
        matched
    }
}

#[cfg(test)]
#[path = "find/tests.rs"]
mod tests;
