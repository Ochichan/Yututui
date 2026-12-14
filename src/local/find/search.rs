use super::*;

impl LocalFindCorpus {
    pub fn search(
        &self,
        query: &LocalFindQuery,
        scope: LocalFindScope,
        base_sort: LocalFindSort,
        generation: u64,
    ) -> LocalFindSnapshot {
        self.search_cancellable(query, scope, base_sort, generation, || false)
            .expect("a search with cancellation disabled always completes")
    }

    pub fn search_cancellable(
        &self,
        query: &LocalFindQuery,
        scope: LocalFindScope,
        base_sort: LocalFindSort,
        generation: u64,
        should_cancel: impl Fn() -> bool,
    ) -> Option<LocalFindSnapshot> {
        if should_cancel() {
            return None;
        }
        let sort = query.effective_sort(base_sort);
        let groups = if let Some(command) = &query.command {
            let commands = command
                .suggestions
                .iter()
                .copied()
                .map(|command| LocalFindHit {
                    id: LocalFindHitId::Command(command),
                    label: format!("> {}", command.as_str()),
                    secondary: String::new(),
                    year: None,
                    locally_playable_count: 0,
                    total_track_count: 0,
                    match_reason: None,
                })
                .map(Arc::new)
                .collect::<Vec<_>>();
            if commands.is_empty() {
                Vec::new()
            } else {
                vec![LocalFindGroup {
                    scope: LocalFindScope::All,
                    hits: commands,
                }]
            }
        } else if query.is_blank() {
            Vec::new()
        } else {
            self.search_groups(query, scope, sort, &should_cancel)?
        };
        if should_cancel() {
            return None;
        }
        let total_hits = groups.iter().map(|group| group.hits.len()).sum();
        Some(LocalFindSnapshot {
            generation,
            corpus_revision: self.revision,
            query: query.clone(),
            scope,
            sort,
            groups,
            total_hits,
        })
    }

    fn search_groups(
        &self,
        query: &LocalFindQuery,
        scope: LocalFindScope,
        sort: LocalFindSort,
        should_cancel: &impl Fn() -> bool,
    ) -> Option<Vec<LocalFindGroup>> {
        let scopes: &[LocalFindScope] = if scope == LocalFindScope::All {
            &LocalFindScope::RESULT_GROUPS
        } else {
            std::slice::from_ref(&scope)
        };
        let mut required = TermMask::default();
        let masks: Vec<_> = query
            .terms
            .iter()
            .map(|term| {
                let mask = TermMask::from_values(std::iter::once(term.value.as_str()));
                required.include(&mask);
                mask
            })
            .collect();
        let ranking = Ranking::new(query, sort, &masks);
        let mut groups = Vec::new();
        for result_scope in scopes {
            if should_cancel() {
                return None;
            }
            let ranked_tracks = *result_scope == LocalFindScope::Tracks
                && matches!(sort, LocalFindSort::Title | LocalFindSort::Relevance);
            let mut matches = Vec::new();
            for (index, document) in self.documents(*result_scope).iter().enumerate() {
                if index.is_multiple_of(64) && should_cancel() {
                    return None;
                }
                if !query.terms.is_empty() && !document.mask.contains(&required) {
                    continue;
                }
                if *result_scope == LocalFindScope::Playlists
                    && scope != LocalFindScope::Playlists
                    && document.hit.locally_playable_count() == 0
                {
                    continue;
                }
                let match_reason = match self.document_match(
                    document,
                    query,
                    &masks,
                    *result_scope,
                    should_cancel,
                ) {
                    DocumentMatch::Cancelled => return None,
                    DocumentMatch::No => continue,
                    DocumentMatch::Yes(reason) => reason,
                };
                let relevance = self.relevance(document, &ranking, should_cancel)?;
                matches.push(MatchedDocument {
                    document,
                    relevance,
                    title_rank: if ranked_tracks {
                        self.library.title_ranks[index]
                    } else {
                        0
                    },
                    match_reason,
                });
            }
            if !matches.is_empty() {
                if should_cancel() {
                    return None;
                }
                if ranked_tracks {
                    matches.sort_unstable_by_key(|m| (m.relevance, m.title_rank));
                } else {
                    let tracks = self.library.index.tracks();
                    matches.sort_by(|left, right| compare_matches(left, right, sort, tracks));
                }
                let tracks = self.library.index.tracks();
                let mut hits = Vec::with_capacity(matches.len());
                for (index, matched) in matches.into_iter().enumerate() {
                    if index.is_multiple_of(64) && should_cancel() {
                        return None;
                    }
                    let mut hit = matched.document.hit.materialize(tracks);
                    if matched.match_reason.is_some() {
                        Arc::make_mut(&mut hit).match_reason = matched.match_reason;
                    }
                    hits.push(hit);
                }
                groups.push(LocalFindGroup {
                    scope: *result_scope,
                    hits,
                });
            }
        }
        Some(groups)
    }

    pub(super) fn documents(&self, scope: LocalFindScope) -> &[SearchDocument] {
        match scope {
            LocalFindScope::All | LocalFindScope::Tracks => &self.library.tracks,
            LocalFindScope::Albums => &self.library.albums,
            LocalFindScope::Artists => &self.library.artists,
            LocalFindScope::Genres => &self.library.genres,
            LocalFindScope::Folders => &self.library.folders,
            LocalFindScope::Playlists => &self.playlists,
        }
    }

    fn document_match(
        &self,
        document: &SearchDocument,
        query: &LocalFindQuery,
        masks: &[TermMask],
        scope: LocalFindScope,
        should_cancel: &impl Fn() -> bool,
    ) -> DocumentMatch {
        if scope == LocalFindScope::Playlists {
            return self.playlist_match(document, query, should_cancel);
        }
        match self.document_matches(document, query, masks, should_cancel) {
            Some(true) => DocumentMatch::Yes(None),
            Some(false) => DocumentMatch::No,
            None => DocumentMatch::Cancelled,
        }
    }

    fn document_matches(
        &self,
        document: &SearchDocument,
        query: &LocalFindQuery,
        masks: &[TermMask],
        should_cancel: &impl Fn() -> bool,
    ) -> Option<bool> {
        for (term, mask) in query.terms.iter().zip(masks) {
            if !document_term_matches(document, term)
                && !self.any_track(document.members.as_slice(), should_cancel, |track, slot| {
                    self.library.tracks[slot].mask.contains(mask)
                        && track_term_matches(track, self.track_path(slot), term)
                })?
            {
                return Some(false);
            }
        }
        for range in &query.years {
            if !document.hit.year().is_some_and(|year| range.contains(year))
                && !self.any_track(document.members.as_slice(), should_cancel, |track, _| {
                    track.year.is_some_and(|year| range.contains(year))
                })?
            {
                return Some(false);
            }
        }
        for predicate in &query.predicates {
            if !self.any_track(document.members.as_slice(), should_cancel, |track, _| {
                track.matches_predicate(*predicate)
            })? {
                return Some(false);
            }
        }
        for missing in &query.missing {
            if !self.any_track(document.members.as_slice(), should_cancel, |track, _| {
                track.is_missing(*missing)
            })? {
                return Some(false);
            }
        }
        Some(true)
    }

    /// Matches by playlist name alone, or by one resolved local track satisfying every filter (never mixed across entries).
    fn playlist_match(
        &self,
        document: &SearchDocument,
        query: &LocalFindQuery,
        should_cancel: &impl Fn() -> bool,
    ) -> DocumentMatch {
        let has_filter = !query.terms.is_empty()
            || !query.years.is_empty()
            || !query.predicates.is_empty()
            || !query.missing.is_empty();
        if !has_filter {
            return DocumentMatch::Yes(None);
        }
        let name_matches = query.years.is_empty()
            && query.predicates.is_empty()
            && query.missing.is_empty()
            && query
                .terms
                .iter()
                .all(|term| document_term_matches(document, term));
        if name_matches {
            return DocumentMatch::Yes(Some(LocalFindMatchReason::PlaylistName));
        }
        match self.any_track(document.members.as_slice(), should_cancel, |track, slot| {
            track_matches_query(track, self.track_path(slot), query)
        }) {
            Some(true) => DocumentMatch::Yes(Some(LocalFindMatchReason::ResolvedLocalTrack)),
            Some(false) => DocumentMatch::No,
            None => DocumentMatch::Cancelled,
        }
    }

    fn track_path(&self, slot: usize) -> &str {
        let track = &self.library.track_data[slot];
        track
            .fields
            .path_str(&self.library.index.tracks[self.library.source_rows[slot]])
    }

    fn any_track(
        &self,
        members: &[usize],
        should_cancel: &impl Fn() -> bool,
        mut predicate: impl FnMut(&TrackSearchData, usize) -> bool,
    ) -> Option<bool> {
        for (index, &slot) in members.iter().enumerate() {
            if index.is_multiple_of(64) && should_cancel() {
                return None;
            }
            if predicate(&self.library.track_data[slot], slot) {
                return Some(true);
            }
        }
        Some(false)
    }

    fn relevance(
        &self,
        document: &SearchDocument,
        ranking: &Ranking<'_>,
        should_cancel: &impl Fn() -> bool,
    ) -> Option<u8> {
        let Ranking {
            masks,
            terms,
            phrase,
            field,
        } = ranking;
        if terms.is_empty() {
            return Some(3);
        }
        if *field == LocalFindField::Title {
            return self.title_relevance(document, terms, phrase, should_cancel);
        }
        if document.label_sort.as_ref() == phrase.as_str() {
            return Some(0);
        }
        if document.label_sort.starts_with(phrase) {
            return Some(1);
        }
        let mut all_prefix = true;
        for (term, mask) in terms.iter().zip(masks) {
            if !self.major_term_matches(document, term, mask, true, should_cancel)? {
                all_prefix = false;
                break;
            }
        }
        if all_prefix {
            return Some(2);
        }
        for (term, mask) in terms.iter().zip(masks) {
            if !self.major_term_matches(document, term, mask, false, should_cancel)? {
                return Some(4);
            }
        }
        Some(3)
    }

    fn title_relevance(
        &self,
        document: &SearchDocument,
        terms: &[&str],
        phrase: &str,
        should_cancel: &impl Fn() -> bool,
    ) -> Option<u8> {
        let mut best = None;
        for (index, &slot) in document.members.as_slice().iter().enumerate() {
            if index.is_multiple_of(64) && should_cancel() {
                return None;
            }
            let track = &self.library.track_data[slot];
            best = min_rank(
                best,
                terms_relevance(track.fields.title.as_ref(), terms, phrase),
            );
            if best == Some(0) {
                break;
            }
        }
        Some(best.unwrap_or(3))
    }

    fn major_term_matches(
        &self,
        document: &SearchDocument,
        term: &str,
        mask: &TermMask,
        prefix: bool,
        should_cancel: &impl Fn() -> bool,
    ) -> Option<bool> {
        let matches = |value: &str| {
            if prefix {
                word_prefix_match(value, term)
            } else {
                value.contains(term)
            }
        };
        if matches(&document.label_sort) || matches(&document.secondary_sort) {
            return Some(true);
        }
        self.any_track(document.members.as_slice(), should_cancel, |track, slot| {
            self.library.tracks[slot].mask.contains(mask)
                && track.fields.major_values().any(matches)
        })
    }
}

struct Ranking<'a> {
    masks: Vec<&'a TermMask>,
    terms: Vec<&'a str>,
    phrase: String,
    field: LocalFindField,
}

impl<'a> Ranking<'a> {
    fn new(query: &'a LocalFindQuery, sort: LocalFindSort, masks: &'a [TermMask]) -> Self {
        let field = if query
            .terms
            .iter()
            .any(|term| term.field == LocalFindField::Title)
        {
            LocalFindField::Title
        } else {
            LocalFindField::Any
        };
        let (terms, masks): (Vec<_>, Vec<_>) = query
            .terms
            .iter()
            .zip(masks)
            .filter(|(term, _)| sort == LocalFindSort::Relevance && term.field == field)
            .map(|(term, mask)| (term.value.as_str(), mask))
            .unzip();
        Self {
            masks,
            phrase: terms.join(" "),
            terms,
            field,
        }
    }
}

fn min_rank(left: Option<u8>, right: Option<u8>) -> Option<u8> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (Some(rank), None) | (None, Some(rank)) => Some(rank),
        (None, None) => None,
    }
}

fn terms_relevance(value: &str, terms: &[&str], phrase: &str) -> Option<u8> {
    if value == phrase {
        Some(0)
    } else if terms.iter().all(|term| word_prefix_match(value, term)) {
        Some(1)
    } else if terms.iter().all(|term| value.contains(term)) {
        Some(2)
    } else {
        None
    }
}

fn track_term_matches(track: &TrackSearchData, track_path: &str, term: &LocalFindTerm) -> bool {
    match term.field {
        LocalFindField::Any => {
            track
                .fields
                .major_values()
                .any(|value| value.contains(&term.value))
                || track_path.contains(&term.value)
                || track
                    .fields
                    .format
                    .as_deref()
                    .is_some_and(|value| value.contains(&term.value))
        }
        LocalFindField::Path => track_path.contains(&term.value),
        LocalFindField::Format => track
            .fields
            .format
            .as_deref()
            .is_some_and(|value| value == term.value),
        field => track
            .fields
            .values(field)
            .any(|value| value.contains(&term.value)),
    }
}

fn document_term_matches(document: &SearchDocument, term: &LocalFindTerm) -> bool {
    use LocalFindField as Field;
    use LocalFindHitId as Hit;
    match (&document.hit, term.field) {
        (_, Field::Any) => {
            document.label_sort.contains(&term.value)
                || document.secondary_sort.contains(&term.value)
        }
        (DocumentHit::Ready(hit), field) => match (&hit.id, field) {
            (Hit::Album(_), Field::Album)
            | (Hit::Artist(_), Field::TrackArtist | Field::AlbumArtist)
            | (Hit::Genre(_), Field::Genre) => document.label_sort.contains(&term.value),
            (Hit::Album(_), Field::AlbumArtist) | (Hit::Folder(_), Field::Path) => {
                document.secondary_sort.contains(&term.value)
            }
            _ => false,
        },
        (DocumentHit::LazyTrack { .. }, _) => false,
    }
}

fn track_matches_query(track: &TrackSearchData, track_path: &str, query: &LocalFindQuery) -> bool {
    query
        .terms
        .iter()
        .all(|term| track_term_matches(track, track_path, term))
        && query
            .years
            .iter()
            .all(|range| track.year.is_some_and(|year| range.contains(year)))
        && query
            .predicates
            .iter()
            .all(|predicate| track.matches_predicate(*predicate))
        && query
            .missing
            .iter()
            .all(|missing| track.is_missing(*missing))
}

fn word_prefix_match(value: &str, term: &str) -> bool {
    value
        .split(|ch: char| !ch.is_alphanumeric())
        .any(|word| word.starts_with(term))
}

struct MatchedDocument<'a> {
    document: &'a SearchDocument,
    relevance: u8,
    title_rank: usize,
    match_reason: Option<LocalFindMatchReason>,
}

enum DocumentMatch {
    No,
    Yes(Option<LocalFindMatchReason>),
    Cancelled,
}

fn compare_matches(
    left: &MatchedDocument<'_>,
    right: &MatchedDocument<'_>,
    sort: LocalFindSort,
    tracks: &[LocalTrack],
) -> Ordering {
    let left_doc = left.document;
    let right_doc = right.document;
    let primary = match sort {
        LocalFindSort::Relevance => left.relevance.cmp(&right.relevance),
        LocalFindSort::Title => Ordering::Equal,
        LocalFindSort::Artist => empty_last(&left_doc.artist_sort, &right_doc.artist_sort),
        LocalFindSort::Album => empty_last(&left_doc.album_sort, &right_doc.album_sort),
        LocalFindSort::Year => option_desc(left_doc.hit.year(), right_doc.hit.year()),
        LocalFindSort::Recent => right_doc.recent.cmp(&left_doc.recent),
    };
    primary.then_with(|| left_doc.compare_title(right_doc, tracks))
}

fn empty_last(left: &str, right: &str) -> Ordering {
    match (left.is_empty(), right.is_empty()) {
        (false, true) => Ordering::Less,
        (true, false) => Ordering::Greater,
        _ => left.cmp(right),
    }
}

fn option_desc<T: Ord>(left: Option<T>, right: Option<T>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => right.cmp(&left),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

// Byte n-grams are necessary for a normalized substring match. Collisions only
// admit extra candidates: the field and collection matchers remain authoritative.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct TermMask([u64; 8]);

impl TermMask {
    #[cfg(test)]
    pub(super) const SATURATED: Self = Self([u64::MAX; 8]);
    pub(super) const FORMAT_AAC: Self = Self::from_bytes(b"aac");
    pub(super) const FORMAT_FLAC: Self = Self::from_bytes(b"flac");
    pub(super) const FORMAT_M4A: Self = Self::from_bytes(b"m4a");
    pub(super) const FORMAT_MP3: Self = Self::from_bytes(b"mp3");
    pub(super) const FORMAT_OGG: Self = Self::from_bytes(b"ogg");
    pub(super) const FORMAT_OPUS: Self = Self::from_bytes(b"opus");
    pub(super) const FORMAT_WAV: Self = Self::from_bytes(b"wav");
    pub(super) const FORMAT_WMA: Self = Self::from_bytes(b"wma");

    pub(super) const fn from_bytes(bytes: &[u8]) -> Self {
        let mut mask = [0u64; 8];
        let len = bytes.len();
        if len > 0 {
            let b0 = bytes[0];
            mask[((b0 >> 6) & 1) as usize] |= 1u64 << (b0 & 63);
        }
        if len > 1 {
            let mut prev2 = bytes[0];
            let mut prev1 = bytes[1];
            mask[((prev1 >> 6) & 1) as usize] |= 1u64 << (prev1 & 63);
            let h2 = prev2.wrapping_mul(31) ^ prev1;
            mask[2 + ((h2 >> 6) & 1) as usize] |= 1u64 << (h2 & 63);
            let mut i = 2;
            while i < len {
                let b = bytes[i];
                mask[((b >> 6) & 1) as usize] |= 1u64 << (b & 63);
                let p = prev1.wrapping_mul(31) ^ b;
                mask[2 + ((p >> 6) & 1) as usize] |= 1u64 << (p & 63);
                let t = prev2.wrapping_mul(17) ^ p;
                mask[4 + (t >> 6) as usize] |= 1u64 << (t & 63);
                prev2 = prev1;
                prev1 = b;
                i += 1;
            }
        }
        Self(mask)
    }

    pub(super) fn from_str(value: &str) -> Self {
        let mut mask = Self::default();
        mask.push_str(value);
        mask
    }

    pub(super) fn push_str(&mut self, value: &str) {
        // Reserve 128 bits each for bytes and pairs, and 256 for triples.
        let bytes = value.as_bytes();
        let len = bytes.len();
        if len == 0 {
            return;
        }
        let b0 = bytes[0];
        self.0[usize::from((b0 >> 6) & 1)] |= 1 << (b0 & 63);
        if len == 1 {
            return;
        }
        let mut prev2 = b0;
        let mut prev1 = bytes[1];
        self.0[usize::from((prev1 >> 6) & 1)] |= 1 << (prev1 & 63);
        let h2 = prev2.wrapping_mul(31) ^ prev1;
        self.0[2 + usize::from((h2 >> 6) & 1)] |= 1 << (h2 & 63);
        for &b in &bytes[2..] {
            self.0[usize::from((b >> 6) & 1)] |= 1 << (b & 63);
            let p = prev1.wrapping_mul(31) ^ b;
            self.0[2 + usize::from((p >> 6) & 1)] |= 1 << (p & 63);
            let t = prev2.wrapping_mul(17) ^ p;
            self.0[4 + usize::from(t >> 6)] |= 1 << (t & 63);
            prev2 = prev1;
            prev1 = b;
        }
    }

    pub(super) fn from_values<'a>(values: impl Iterator<Item = &'a str>) -> Self {
        let mut mask = Self::default();
        for value in values {
            mask.push_str(value);
        }
        mask
    }

    pub(super) fn include(&mut self, other: &Self) {
        for (a, b) in self.0.iter_mut().zip(other.0) {
            *a |= b;
        }
    }

    fn contains(&self, query: &Self) -> bool {
        self.0.iter().zip(query.0).all(|(a, b)| a & b == b)
    }

    #[cfg(test)]
    pub(super) fn words(&self) -> [u64; 8] {
        self.0
    }
}
