use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::query::{empty_arc_str, is_normalized_ascii, normalize_text, normalize_to_arc};
use super::search::TermMask;
use super::{
    CollectionBuilder, DocMembers, DocumentHit, FLAG_DOWNLOADED, FLAG_LOSSLESS, FLAG_MISSING_ALBUM,
    FLAG_MISSING_ARTIST, FLAG_MISSING_COVER, FieldValues, LibraryDocuments, LocalAlbumId,
    LocalArtistId, LocalFindCorpusOptions, LocalFindHit, LocalFindHitId, LocalFindScope,
    LocalIndex, LocalTrack, LocalTrackId, NormalizedPath, SearchDocument, SearchFields,
    TrackSearchData, choose_display, document_stats, ordered_members,
};
use crate::local::model::AudioFormat;

const EMPTY_SLOT: u32 = u32::MAX;

#[inline]
fn slot_index_u32(index: usize, label: &str) -> u32 {
    assert!(index < EMPTY_SLOT as usize, "{label} exceeds u32::MAX");
    index as u32
}

#[derive(Debug, Clone)]
pub(super) struct TrackIdTable {
    hasher: RandomState,
    buckets: Box<[u32]>,
}

impl TrackIdTable {
    pub(super) fn new(tracks: &[LocalTrack], source_rows: &[usize]) -> Self {
        let hasher = RandomState::new();
        if source_rows.is_empty() {
            return Self {
                hasher,
                buckets: Box::new([]),
            };
        }
        let cap = source_rows.len().saturating_mul(2).next_power_of_two();
        let mask = cap - 1;
        let mut buckets = vec![EMPTY_SLOT; cap];
        for (slot, &row) in source_rows.iter().enumerate() {
            let slot_u32 = slot_index_u32(slot, "local track count");
            let mut idx = (hasher.hash_one(&tracks[row].id) as usize) & mask;
            while buckets[idx] != EMPTY_SLOT {
                idx = (idx + 1) & mask;
            }
            buckets[idx] = slot_u32;
        }
        Self {
            hasher,
            buckets: buckets.into_boxed_slice(),
        }
    }

    pub(super) fn get(
        &self,
        tracks: &[LocalTrack],
        source_rows: &[usize],
        id: &LocalTrackId,
    ) -> Option<usize> {
        if self.buckets.is_empty() {
            return None;
        }
        let mask = self.buckets.len() - 1;
        let mut idx = (self.hasher.hash_one(id) as usize) & mask;
        loop {
            let entry = self.buckets[idx];
            if entry == EMPTY_SLOT {
                return None;
            }
            let slot = entry as usize;
            if &tracks[source_rows[slot]].id == id {
                return Some(slot);
            }
            idx = (idx + 1) & mask;
        }
    }
}

struct BuildInterner<'a> {
    entries: Vec<(Arc<str>, TermMask)>,
    by_raw: HashMap<&'a str, u32>,
    by_norm: HashMap<Arc<str>, u32>,
}

impl<'a> BuildInterner<'a> {
    fn with_capacity(cap: usize) -> Self {
        let empty = empty_arc_str();
        let mut by_norm = HashMap::with_capacity(cap);
        by_norm.insert(Arc::clone(&empty), 0);
        let mut entries = Vec::with_capacity(cap.max(1));
        entries.push((empty, TermMask::default()));
        Self {
            entries,
            by_raw: HashMap::with_capacity(cap),
            by_norm,
        }
    }

    fn intern_trimmed(&mut self, raw: &'a str) -> Option<u32> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        Some(self.intern_exact(trimmed))
    }

    fn intern_exact(&mut self, raw: &'a str) -> u32 {
        if raw.is_empty() {
            return 0;
        }
        if let Some(&id) = self.by_raw.get(raw) {
            return id;
        }
        let norm = normalize_to_arc(raw);
        if let Some(&id) = self.by_norm.get(&norm) {
            self.by_raw.insert(raw, id);
            return id;
        }
        let id = slot_index_u32(self.entries.len(), "interned string count");
        let mask = TermMask::from_str(&norm);
        self.entries.push((Arc::clone(&norm), mask));
        self.by_norm.insert(norm, id);
        self.by_raw.insert(raw, id);
        id
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn arc(&self, id: u32) -> Arc<str> {
        Arc::clone(&self.entries[id as usize].0)
    }

    fn str(&self, id: u32) -> &str {
        &self.entries[id as usize].0
    }

    fn mask(&self, id: u32) -> &TermMask {
        &self.entries[id as usize].1
    }

    fn lex_ranks(&self) -> Vec<u32> {
        let mut order: Vec<u32> = (0..self.entries.len() as u32).collect();
        order
            .sort_unstable_by(|&a, &b| self.entries[a as usize].0.cmp(&self.entries[b as usize].0));
        let mut ranks = vec![0u32; order.len()];
        for (rank, id) in order.into_iter().enumerate() {
            ranks[id as usize] = rank as u32;
        }
        ranks
    }
}

struct BuiltTrack {
    row: usize,
    data: TrackSearchData,
    mask: TermMask,
    artist_id: u32,
    album_id: u32,
}

#[derive(Clone, Copy)]
struct CanonicalKey {
    artist_rank: u32,
    album_rank: u32,
    disc: u64,
    track: u64,
    idx: u32,
}

pub(super) fn build_library_documents(
    index: Arc<LocalIndex>,
    options: &LocalFindCorpusOptions,
) -> LibraryDocuments {
    let tracks = index.tracks();
    let (unique_rows, has_duplicates) = dedup_track_rows(tracks);
    let track_count = unique_rows.len();

    let mut interner = BuildInterner::with_capacity((track_count / 4).clamp(16, 16_384));
    let mut scratch_ids = Vec::with_capacity(8);
    let mut built = Vec::with_capacity(track_count);
    for row in unique_rows {
        built.push(build_track_entry(
            row,
            &tracks[row],
            options,
            &mut interner,
            &mut scratch_ids,
        ));
    }

    let lex_ranks = interner.lex_ranks();
    let mut keys: Vec<CanonicalKey> = built
        .iter()
        .enumerate()
        .map(|(idx, entry)| {
            let track = &tracks[entry.row];
            CanonicalKey {
                artist_rank: lex_ranks[entry.artist_id as usize],
                album_rank: lex_ranks[entry.album_id as usize],
                disc: track.disc_no.map_or(u64::MAX, u64::from),
                track: track.track_no.map_or(u64::MAX, u64::from),
                idx: idx as u32,
            }
        })
        .collect();
    keys.sort_unstable_by(|a, b| {
        a.artist_rank
            .cmp(&b.artist_rank)
            .then_with(|| a.album_rank.cmp(&b.album_rank))
            .then_with(|| a.disc.cmp(&b.disc))
            .then_with(|| a.track.cmp(&b.track))
            .then_with(|| {
                let left = &built[a.idx as usize];
                let right = &built[b.idx as usize];
                left.data
                    .fields
                    .title
                    .cmp(&right.data.fields.title)
                    .then_with(|| tracks[left.row].id.cmp(&tracks[right.row].id))
            })
    });

    let mut built_slots: Vec<Option<BuiltTrack>> = built.into_iter().map(Some).collect();
    let mut source_rows = Vec::with_capacity(track_count);
    let mut track_data = Vec::with_capacity(track_count);
    let mut track_docs = Vec::with_capacity(track_count);
    for (slot, key) in keys.into_iter().enumerate() {
        let entry = built_slots[key.idx as usize]
            .take()
            .expect("canonical key visits each unique track once");
        let track = &tracks[entry.row];
        let artist_sort = interner.arc(entry.artist_id);
        let album_sort = interner.arc(entry.album_id);
        track_docs.push(SearchDocument {
            label_sort: Arc::clone(&entry.data.fields.title),
            secondary_sort: Arc::clone(&artist_sort),
            members: DocMembers::One(slot),
            mask: entry.mask,
            recent: track.modified_at,
            artist_sort,
            album_sort,
            hit: DocumentHit::lazy_track(entry.row, track.year),
        });
        source_rows.push(entry.row);
        track_data.push(entry.data);
    }
    drop(built_slots);

    let order = TrackIdTable::new(tracks, &source_rows);
    let dup_slots = has_duplicates.then(|| {
        let mut slots = vec![usize::MAX; tracks.len()];
        for (slot, &row) in source_rows.iter().enumerate() {
            slots[row] = slot;
        }
        // Earlier occurrences of a duplicate ID contribute their own groups but
        // refer to the canonical (last) track in every collection.
        for (track, slot) in tracks.iter().zip(&mut slots) {
            if *slot == usize::MAX {
                *slot = order
                    .get(tracks, &source_rows, &track.id)
                    .expect("duplicate ID resolves to its canonical track");
            }
        }
        slots
    });

    let albums = build_albums(
        tracks,
        &source_rows,
        dup_slots.as_deref(),
        &track_data,
        &track_docs,
        &mut interner,
    );
    let artists = build_artists(
        tracks,
        &source_rows,
        dup_slots.as_deref(),
        &track_data,
        &track_docs,
        &mut interner,
    );
    let genres = build_genres(
        tracks,
        &source_rows,
        dup_slots.as_deref(),
        &track_data,
        &track_docs,
        &mut interner,
    );
    let folders = build_folders(
        tracks,
        &source_rows,
        dup_slots.as_deref(),
        &track_data,
        &track_docs,
    );
    drop(interner);
    drop(dup_slots);

    let collection_count = albums.len() + artists.len() + genres.len() + folders.len();
    let mut collections = HashMap::with_capacity(collection_count);
    for (scope, documents) in [
        (LocalFindScope::Albums, &albums),
        (LocalFindScope::Artists, &artists),
        (LocalFindScope::Genres, &genres),
        (LocalFindScope::Folders, &folders),
    ] {
        for (doc_index, document) in documents.iter().enumerate() {
            if let DocumentHit::Ready(hit) = &document.hit {
                collections.insert(hit.id.clone(), (scope, doc_index));
            }
        }
    }

    // Collection membership uses canonical album order. Search ties use title, artist and ID.
    let mut by_title: Vec<(&str, u32)> = track_docs
        .iter()
        .enumerate()
        .map(|(slot, doc)| (doc.label_sort.as_ref(), slot as u32))
        .collect();
    by_title.sort_unstable_by(|&(left_label, a), &(right_label, b)| {
        left_label.cmp(right_label).then_with(|| {
            let left = &track_docs[a as usize];
            let right = &track_docs[b as usize];
            left.secondary_sort
                .cmp(&right.secondary_sort)
                .then_with(|| left.hit.cmp_id(&right.hit, tracks))
        })
    });
    let mut title_ranks = vec![0; by_title.len()];
    for (rank, (_, slot)) in by_title.into_iter().enumerate() {
        title_ranks[slot as usize] = rank;
    }

    LibraryDocuments {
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
    }
}

fn dedup_track_rows(tracks: &[LocalTrack]) -> (Vec<usize>, bool) {
    if tracks.is_empty() {
        return (Vec::new(), false);
    }
    let cap = tracks.len().saturating_mul(2).next_power_of_two();
    let mask = cap - 1;
    let hasher = RandomState::new();
    let mut buckets = vec![EMPTY_SLOT; cap];
    let mut unique_count = 0usize;
    for (row, track) in tracks.iter().enumerate() {
        let row_u32 = slot_index_u32(row, "local track count");
        let mut idx = (hasher.hash_one(&track.id) as usize) & mask;
        loop {
            let entry = buckets[idx];
            if entry == EMPTY_SLOT {
                buckets[idx] = row_u32;
                unique_count += 1;
                break;
            }
            if tracks[entry as usize].id == track.id {
                buckets[idx] = row_u32;
                break;
            }
            idx = (idx + 1) & mask;
        }
    }
    if unique_count == tracks.len() {
        return ((0..tracks.len()).collect(), false);
    }
    let mut rows = Vec::with_capacity(unique_count);
    for entry in buckets {
        if entry != EMPTY_SLOT {
            rows.push(entry as usize);
        }
    }
    (rows, true)
}

fn build_track_entry<'a>(
    row: usize,
    track: &'a LocalTrack,
    options: &LocalFindCorpusOptions,
    interner: &mut BuildInterner<'a>,
    scratch_ids: &mut Vec<u32>,
) -> BuiltTrack {
    let title = normalize_to_arc(&track_display_title_str(track));
    let mut mask = TermMask::from_str(&title);

    let (artists, first_artist_id) =
        intern_field_values(&track.artist, interner, scratch_ids, &mut mask);
    let album_id = track
        .album
        .as_deref()
        .and_then(|value| interner.intern_trimmed(value));
    let album = album_id.map(|id| {
        mask.include(interner.mask(id));
        interner.arc(id)
    });
    let album_artist_id = track
        .album_artist
        .as_deref()
        .and_then(|value| interner.intern_trimmed(value));
    let album_artist = album_artist_id.map(|id| {
        if Some(id) != first_artist_id {
            mask.include(interner.mask(id));
        }
        interner.arc(id)
    });
    let (genres, _) = intern_field_values(&track.genre, interner, scratch_ids, &mut mask);

    let path = match track.path.to_str() {
        Some(raw) if is_normalized_ascii(raw) => {
            mask.push_str(raw);
            NormalizedPath::TrackPath
        }
        Some(raw) => {
            let normalized = normalize_text(raw);
            mask.push_str(&normalized);
            NormalizedPath::Owned(normalized)
        }
        None => {
            let normalized = normalize_text(&track.path.to_string_lossy());
            mask.push_str(&normalized);
            NormalizedPath::Owned(normalized)
        }
    };

    let format = track.format.as_ref().map(|fmt| {
        let (key, fmt_mask) = audio_format_key_and_mask(fmt);
        mask.include(&fmt_mask);
        key
    });

    let downloaded = track.linked_video_id.is_some()
        || track.origin_key.is_some()
        || track.origin_url.is_some()
        || track.import_session_id.is_some()
        || options
            .downloaded_roots
            .iter()
            .any(|root| track.path.starts_with(root));
    let mut flags = 0u8;
    if matches!(track.format, Some(AudioFormat::Flac | AudioFormat::Wav)) {
        flags |= FLAG_LOSSLESS;
    }
    if downloaded {
        flags |= FLAG_DOWNLOADED;
    }
    if track.artist.iter().all(|artist| artist.trim().is_empty()) {
        flags |= FLAG_MISSING_ARTIST;
    }
    if track
        .album
        .as_deref()
        .is_none_or(|album| album.trim().is_empty())
    {
        flags |= FLAG_MISSING_ALBUM;
    }
    if track
        .embedded_art_key
        .as_deref()
        .is_none_or(|cover| cover.trim().is_empty())
    {
        flags |= FLAG_MISSING_COVER;
    }

    let artist_id = album_artist_id.or(first_artist_id).unwrap_or(0);
    let album_sort_id = album_id.unwrap_or(0);
    BuiltTrack {
        row,
        data: TrackSearchData {
            fields: SearchFields {
                title,
                artists,
                album,
                album_artist,
                genres,
                path,
                format,
            },
            year: track.year,
            modified_at: track.modified_at,
            flags,
        },
        mask,
        artist_id,
        album_id: album_sort_id,
    }
}

fn intern_field_values<'a>(
    raw_values: &'a [String],
    interner: &mut BuildInterner<'a>,
    scratch_ids: &mut Vec<u32>,
    mask: &mut TermMask,
) -> (FieldValues, Option<u32>) {
    match raw_values {
        [] => (FieldValues::Empty, None),
        [single] => match interner.intern_trimmed(single) {
            Some(id) => {
                mask.include(interner.mask(id));
                (FieldValues::One(interner.arc(id)), Some(id))
            }
            None => (FieldValues::Empty, None),
        },
        many => {
            scratch_ids.clear();
            for value in many {
                if let Some(id) = interner.intern_trimmed(value) {
                    scratch_ids.push(id);
                }
            }
            match scratch_ids.len() {
                0 => (FieldValues::Empty, None),
                1 => {
                    let id = scratch_ids[0];
                    mask.include(interner.mask(id));
                    (FieldValues::One(interner.arc(id)), Some(id))
                }
                _ => {
                    scratch_ids.sort_unstable_by(|&a, &b| interner.str(a).cmp(interner.str(b)));
                    scratch_ids.dedup();
                    if scratch_ids.len() == 1 {
                        let id = scratch_ids[0];
                        mask.include(interner.mask(id));
                        return (FieldValues::One(interner.arc(id)), Some(id));
                    }
                    let first = scratch_ids[0];
                    let values: Box<[Arc<str>]> = scratch_ids
                        .iter()
                        .map(|&id| {
                            mask.include(interner.mask(id));
                            interner.arc(id)
                        })
                        .collect();
                    (FieldValues::Many(values), Some(first))
                }
            }
        }
    }
}

fn track_display_title_str(track: &LocalTrack) -> Cow<'_, str> {
    if !track.title.trim().is_empty() {
        Cow::Borrowed(track.title.as_str())
    } else {
        Cow::Owned(track.display_title())
    }
}

fn grouping_album_artist_str(track: &LocalTrack) -> &str {
    track
        .album_artist
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| track.artist.first().map(String::as_str))
        .unwrap_or("Unknown Artist")
}

fn audio_format_key_and_mask(format: &AudioFormat) -> (Cow<'static, str>, TermMask) {
    match format {
        AudioFormat::Aac => (Cow::Borrowed("aac"), TermMask::FORMAT_AAC),
        AudioFormat::Flac => (Cow::Borrowed("flac"), TermMask::FORMAT_FLAC),
        AudioFormat::M4a => (Cow::Borrowed("m4a"), TermMask::FORMAT_M4A),
        AudioFormat::Mp3 => (Cow::Borrowed("mp3"), TermMask::FORMAT_MP3),
        AudioFormat::Ogg => (Cow::Borrowed("ogg"), TermMask::FORMAT_OGG),
        AudioFormat::Opus => (Cow::Borrowed("opus"), TermMask::FORMAT_OPUS),
        AudioFormat::Wav => (Cow::Borrowed("wav"), TermMask::FORMAT_WAV),
        AudioFormat::Wma => (Cow::Borrowed("wma"), TermMask::FORMAT_WMA),
        AudioFormat::Other(other) => {
            let key = normalize_text(other.trim());
            let mask = TermMask::from_str(&key);
            (Cow::Owned(key), mask)
        }
    }
}

fn choose_display_same_norm(current: &mut String, candidate: &str) {
    let candidate = candidate.trim();
    if candidate.is_empty() || current == candidate {
        return;
    }
    if current.is_empty() || candidate < current.as_str() {
        *current = candidate.to_owned();
    }
}

fn build_albums<'a>(
    tracks: &'a [LocalTrack],
    source_rows: &[usize],
    dup_slots: Option<&[usize]>,
    track_data: &[TrackSearchData],
    track_docs: &[SearchDocument],
    interner: &mut BuildInterner<'a>,
) -> Vec<SearchDocument> {
    let mut groups: HashMap<(u32, u32), CollectionBuilder> =
        HashMap::with_capacity(source_rows.len() / 8);
    let mut visit = |track: &'a LocalTrack, slot: usize| {
        let Some(album) = track
            .album
            .as_deref()
            .map(str::trim)
            .filter(|album| !album.is_empty())
        else {
            return;
        };
        let album_artist = grouping_album_artist_str(track);
        let album_id = interner.intern_exact(album);
        let artist_id = interner.intern_exact(album_artist);
        let group = groups.entry((album_id, artist_id)).or_default();
        choose_display_same_norm(&mut group.display, album);
        choose_display(&mut group.secondary, album_artist);
        group.members.push(slot);
    };
    if let Some(slots) = dup_slots {
        for (track, &slot) in tracks.iter().zip(slots) {
            visit(track, slot);
        }
    } else {
        for (slot, &row) in source_rows.iter().enumerate() {
            visit(&tracks[row], slot);
        }
    }

    let mut entries: Vec<_> = groups.into_iter().collect();
    entries.sort_unstable_by(|((a_alb, a_art), _), ((b_alb, b_art), _)| {
        interner
            .str(*a_alb)
            .cmp(interner.str(*b_alb))
            .then_with(|| interner.str(*a_art).cmp(interner.str(*b_art)))
    });
    let need_order = dup_slots.is_some();
    entries
        .into_iter()
        .map(|((album_id, artist_id), group)| {
            let ids = if need_order {
                ordered_members(group.members)
            } else {
                group.members
            };
            let (year, recent) = document_stats(&ids, track_data);
            let count = ids.len();
            let album_sort = interner.arc(album_id);
            let artist_sort = interner.arc(artist_id);
            let mut mask = *interner.mask(album_id);
            mask.include(interner.mask(artist_id));
            for &slot in &ids {
                mask.include(&track_docs[slot].mask);
            }
            SearchDocument {
                label_sort: Arc::clone(&album_sort),
                secondary_sort: Arc::clone(&artist_sort),
                members: DocMembers::from_vec(ids),
                mask,
                recent,
                artist_sort,
                album_sort,
                hit: DocumentHit::Ready(Arc::new(LocalFindHit {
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
                })),
            }
        })
        .collect()
}

fn build_artists<'a>(
    tracks: &'a [LocalTrack],
    source_rows: &[usize],
    dup_slots: Option<&[usize]>,
    track_data: &[TrackSearchData],
    track_docs: &[SearchDocument],
    interner: &mut BuildInterner<'a>,
) -> Vec<SearchDocument> {
    let mut slot_by_id = vec![EMPTY_SLOT; interner.len()];
    let mut groups: Vec<(u32, CollectionBuilder)> = Vec::with_capacity(source_rows.len() / 16);
    let mut seen_ids: Vec<u32> = Vec::with_capacity(8);
    let has_duplicates = dup_slots.is_some();
    let mut add_artist =
        |name: &'a str, slot: usize, interner: &mut BuildInterner<'a>, seen_ids: &mut Vec<u32>| {
            let id = interner.intern_exact(name);
            if seen_ids.contains(&id) {
                return;
            }
            seen_ids.push(id);
            let idx = id as usize;
            if idx >= slot_by_id.len() {
                slot_by_id.resize(idx + 1, EMPTY_SLOT);
            }
            let group_idx = slot_by_id[idx];
            let group = if group_idx == EMPTY_SLOT {
                let next = slot_index_u32(groups.len(), "artist group count");
                slot_by_id[idx] = next;
                groups.push((id, CollectionBuilder::default()));
                &mut groups[next as usize].1
            } else {
                &mut groups[group_idx as usize].1
            };
            choose_display_same_norm(&mut group.display, name);
            if has_duplicates || group.members.last() != Some(&slot) {
                group.members.push(slot);
            }
        };
    let mut visit = |track: &'a LocalTrack, slot: usize, interner: &mut BuildInterner<'a>| {
        seen_ids.clear();
        let mut any = false;
        for name in track
            .artist
            .iter()
            .chain(track.album_artist.iter())
            .map(|s| s.trim())
            .filter(|name| !name.is_empty())
        {
            any = true;
            add_artist(name, slot, interner, &mut seen_ids);
        }
        if !any {
            add_artist("Unknown Artist", slot, interner, &mut seen_ids);
        }
    };
    if let Some(slots) = dup_slots {
        for (track, &slot) in tracks.iter().zip(slots) {
            visit(track, slot, interner);
        }
    } else {
        for (slot, &row) in source_rows.iter().enumerate() {
            visit(&tracks[row], slot, interner);
        }
    }

    groups.sort_unstable_by(|(a_id, _), (b_id, _)| interner.str(*a_id).cmp(interner.str(*b_id)));
    let empty = empty_arc_str();
    groups
        .into_iter()
        .map(|(artist_id, group)| {
            let ids = if has_duplicates {
                ordered_members(group.members)
            } else {
                group.members
            };
            let (year, recent) = document_stats(&ids, track_data);
            let count = ids.len();
            let artist_sort = interner.arc(artist_id);
            let mut mask = *interner.mask(artist_id);
            for &slot in &ids {
                mask.include(&track_docs[slot].mask);
            }
            SearchDocument {
                label_sort: Arc::clone(&artist_sort),
                secondary_sort: Arc::clone(&empty),
                members: DocMembers::from_vec(ids),
                mask,
                recent,
                artist_sort,
                album_sort: Arc::clone(&empty),
                hit: DocumentHit::Ready(Arc::new(LocalFindHit {
                    id: LocalFindHitId::Artist(LocalArtistId::from_name(&group.display)),
                    label: group.display,
                    secondary: String::new(),
                    year,
                    locally_playable_count: count,
                    total_track_count: count,
                    match_reason: None,
                })),
            }
        })
        .collect()
}

fn build_genres<'a>(
    tracks: &'a [LocalTrack],
    source_rows: &[usize],
    dup_slots: Option<&[usize]>,
    track_data: &[TrackSearchData],
    track_docs: &[SearchDocument],
    interner: &mut BuildInterner<'a>,
) -> Vec<SearchDocument> {
    let mut slot_by_id = vec![EMPTY_SLOT; interner.len()];
    let mut groups: Vec<(u32, CollectionBuilder)> = Vec::new();
    let has_duplicates = dup_slots.is_some();
    let mut visit = |track: &'a LocalTrack, slot: usize, interner: &mut BuildInterner<'a>| {
        for genre in &track.genre {
            let genre = genre.trim();
            if genre.is_empty() {
                continue;
            }
            let id = interner.intern_exact(genre);
            let idx = id as usize;
            if idx >= slot_by_id.len() {
                slot_by_id.resize(idx + 1, EMPTY_SLOT);
            }
            let group_idx = slot_by_id[idx];
            let group = if group_idx == EMPTY_SLOT {
                let next = slot_index_u32(groups.len(), "genre group count");
                slot_by_id[idx] = next;
                groups.push((id, CollectionBuilder::default()));
                &mut groups[next as usize].1
            } else {
                &mut groups[group_idx as usize].1
            };
            choose_display_same_norm(&mut group.display, genre);
            if has_duplicates || group.members.last() != Some(&slot) {
                group.members.push(slot);
            }
        }
    };
    if let Some(slots) = dup_slots {
        for (track, &slot) in tracks.iter().zip(slots) {
            visit(track, slot, interner);
        }
    } else {
        for (slot, &row) in source_rows.iter().enumerate() {
            visit(&tracks[row], slot, interner);
        }
    }

    groups.sort_unstable_by(|(a_id, _), (b_id, _)| interner.str(*a_id).cmp(interner.str(*b_id)));
    let empty = empty_arc_str();
    groups
        .into_iter()
        .map(|(genre_id, group)| {
            let ids = if has_duplicates {
                ordered_members(group.members)
            } else {
                group.members
            };
            let (year, recent) = document_stats(&ids, track_data);
            let count = ids.len();
            let genre_sort = interner.arc(genre_id);
            let mut mask = *interner.mask(genre_id);
            for &slot in &ids {
                mask.include(&track_docs[slot].mask);
            }
            SearchDocument {
                label_sort: Arc::clone(&genre_sort),
                secondary_sort: Arc::clone(&empty),
                members: DocMembers::from_vec(ids),
                mask,
                recent,
                artist_sort: Arc::clone(&empty),
                album_sort: Arc::clone(&empty),
                hit: DocumentHit::Ready(Arc::new(LocalFindHit {
                    id: LocalFindHitId::Genre(genre_sort.as_ref().to_owned()),
                    label: group.display,
                    secondary: String::new(),
                    year,
                    locally_playable_count: count,
                    total_track_count: count,
                    match_reason: None,
                })),
            }
        })
        .collect()
}

struct FolderGroup<'a> {
    first_row: usize,
    path: &'a Path,
    members: Vec<usize>,
}

fn build_folders<'a>(
    tracks: &'a [LocalTrack],
    source_rows: &[usize],
    dup_slots: Option<&[usize]>,
    track_data: &[TrackSearchData],
    track_docs: &[SearchDocument],
) -> Vec<SearchDocument> {
    let mut groups: HashMap<&'a Path, FolderGroup<'a>> =
        HashMap::with_capacity(source_rows.len() / 8);
    if let Some(slots) = dup_slots {
        // Iterating `tracks` in ascending input order ensures the first insert
        // already holds the earliest lexical representation for component-equal paths.
        for (row, (track, &slot)) in tracks.iter().zip(slots).enumerate() {
            if let Some(parent) = track.path.parent() {
                groups
                    .entry(parent)
                    .or_insert_with(|| FolderGroup {
                        first_row: row,
                        path: parent,
                        members: Vec::new(),
                    })
                    .members
                    .push(slot);
            }
        }
    } else {
        for (slot, &row) in source_rows.iter().enumerate() {
            if let Some(parent) = tracks[row].path.parent() {
                let group = groups.entry(parent).or_insert_with(|| FolderGroup {
                    first_row: row,
                    path: parent,
                    members: Vec::new(),
                });
                // Preserve input-order lexical representation for component-equal paths.
                if row < group.first_row {
                    group.first_row = row;
                    group.path = parent;
                }
                group.members.push(slot);
            }
        }
    }

    let mut entries: Vec<FolderGroup<'a>> = groups.into_values().collect();
    entries.sort_unstable_by_key(|group| group.path);
    let has_duplicates = dup_slots.is_some();
    let empty = empty_arc_str();
    entries
        .into_iter()
        .map(|group| {
            let path = group.path;
            let ids = if has_duplicates {
                ordered_members(group.members)
            } else {
                group.members
            };
            let (year, recent) = document_stats(&ids, track_data);
            let count = ids.len();
            let label = path
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| !name.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| path.display().to_string());
            let path_display = path.to_string_lossy().into_owned();
            let label_sort = normalize_to_arc(&label);
            let secondary_sort = normalize_to_arc(&path_display);
            let mut mask = TermMask::from_str(&label_sort);
            mask.push_str(&secondary_sort);
            for &slot in &ids {
                mask.include(&track_docs[slot].mask);
            }
            SearchDocument {
                label_sort,
                secondary_sort,
                members: DocMembers::from_vec(ids),
                mask,
                recent,
                artist_sort: Arc::clone(&empty),
                album_sort: Arc::clone(&empty),
                hit: DocumentHit::Ready(Arc::new(LocalFindHit {
                    id: LocalFindHitId::Folder(PathBuf::from(path)),
                    label,
                    secondary: path_display,
                    year,
                    locally_playable_count: count,
                    total_track_count: count,
                    match_reason: None,
                })),
            }
        })
        .collect()
}
