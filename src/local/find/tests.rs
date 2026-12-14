use super::*;
use crate::local::model::AudioFormat;
use std::time::Instant;

fn track(path: &str, title: &str, artist: &[&str]) -> LocalTrack {
    let mut track = LocalTrack::untagged(PathBuf::from(path), 100, 10);
    track.title = title.to_owned();
    track.artist = artist.iter().map(|value| (*value).to_owned()).collect();
    track.duration_ms = Some(180_000);
    track
}

fn fixture() -> Vec<LocalTrack> {
    let mut exact = track(
        "/music/IU/Palette/01 Palette.flac",
        "Ｐａｌｅｔｔｅ",
        &["아이유"],
    );
    exact.album = Some("Palette".to_owned());
    exact.album_artist = Some("IU".to_owned());
    exact.genre = vec!["K-Pop".to_owned()];
    exact.year = Some(2017);
    exact.disc_no = Some(1);
    exact.track_no = Some(1);
    exact.format = Some(AudioFormat::Flac);
    exact.modified_at = 30;
    exact.embedded_art_key = Some("cover".to_owned());

    let mut prefix = track(
        "/music/IU/Palette/02 Palette Jam.mp3",
        "Palette Jam",
        &["IU"],
    );
    prefix.album = Some("Palette".to_owned());
    prefix.album_artist = Some("IU".to_owned());
    prefix.genre = vec!["Pop".to_owned()];
    prefix.year = Some(2018);
    prefix.disc_no = Some(1);
    prefix.track_no = Some(2);
    prefix.format = Some(AudioFormat::Mp3);
    prefix.modified_at = 20;
    prefix.linked_video_id = Some("yt-palette-jam".to_owned());

    let mut path = track(
        "/music/palette-archive/hidden.ogg",
        "Hidden Song",
        &["Other"],
    );
    path.album = Some("Archive".to_owned());
    path.year = Some(1999);
    path.format = Some(AudioFormat::Ogg);
    path.modified_at = 10;

    vec![exact, prefix, path]
}

fn search_tracks(corpus: &LocalFindCorpus, text: &str) -> LocalFindSnapshot {
    let query = LocalFindQuery::parse(text).expect("valid query");
    corpus.search(&query, LocalFindScope::Tracks, LocalFindSort::Relevance, 7)
}

#[test]
fn normalization_preserves_ascii_and_unicode_search_keys() {
    use unicode_normalization::UnicodeNormalization;

    let ascii: String = (0..=127u8).map(char::from).collect();
    for input in ["", &ascii, "K-Pop 2026", "Ｋ-Ｐｏｐ", "한글 İﬃ"] {
        let expected: String = input.nfkc().flat_map(char::to_lowercase).collect();
        assert_eq!(normalize_text(input), expected);
        assert_eq!(normalize_to_arc(input).as_ref(), expected.as_str());
    }
    let long_ascii = "A".repeat(300);
    assert_eq!(normalize_to_arc(&long_ascii).as_ref(), "a".repeat(300));
}

#[test]
fn single_pass_term_mask_matches_reference_ngrams() {
    fn reference_mask(value: &str) -> [u64; 8] {
        let mut mask = [0u64; 8];
        let bytes = value.as_bytes();
        for &b in bytes {
            mask[usize::from((b >> 6) & 1)] |= 1 << (b & 63);
        }
        for pair in bytes.windows(2) {
            let h = pair[0].wrapping_mul(31) ^ pair[1];
            mask[2 + usize::from((h >> 6) & 1)] |= 1 << (h & 63);
        }
        for triple in bytes.windows(3) {
            let h = triple[0].wrapping_mul(17) ^ triple[1].wrapping_mul(31) ^ triple[2];
            mask[4 + usize::from(h >> 6)] |= 1 << (h & 63);
        }
        mask
    }

    for sample in [
        "",
        "a",
        "ab",
        "abc",
        "neon skyline",
        "aac",
        "flac",
        "m4a",
        "mp3",
        "ogg",
        "opus",
        "wav",
        "wma",
        "아이유 🌃 東京",
    ] {
        let expected = reference_mask(sample);
        assert_eq!(TermMask::from_str(sample).words(), expected, "{sample}");
        assert_eq!(
            TermMask::from_bytes(sample.as_bytes()).words(),
            expected,
            "const {sample}"
        );
    }
}

#[test]
fn interned_case_variants_and_borrowed_paths_preserve_search_semantics() {
    let mut lower = track("/music/lower/01.flac", "Song One", &["artist"]);
    lower.album = Some("Record".into());
    lower.album_artist = Some("Artist".into());
    lower.genre = vec!["Rock".into()];
    lower.format = Some(AudioFormat::Flac);

    let mut upper = track("/Music/Upper/02.MP3", "Song Two", &["ARTIST", "artist"]);
    upper.album = Some("ＲＥＣＯＲＤ".into());
    upper.album_artist = Some("ARTIST".into());
    upper.genre = vec!["rock".into(), "ROCK".into()];
    upper.format = Some(AudioFormat::Mp3);

    let mut non_ascii = track("/음악/밤/03.ogg", "Night", &["아이유"]);
    non_ascii.album = Some("Record".into());
    non_ascii.album_artist = Some("Artist".into());
    non_ascii.format = Some(AudioFormat::Other("ALAC".into()));

    let corpus = LocalFindCorpus::from_tracks(&[lower.clone(), upper.clone(), non_ascii.clone()]);
    assert_eq!(corpus.library.albums.len(), 1);
    assert_eq!(corpus.library.genres.len(), 1);
    assert_eq!(corpus.library.artists.len(), 2);

    let lower_path = search_tracks(&corpus, "path:01.flac");
    assert_eq!(lower_path.total_hits, 1);
    assert_eq!(
        lower_path.hit_at(0).unwrap().id,
        LocalFindHitId::Track(lower.id.clone())
    );

    let upper_path = search_tracks(&corpus, "path:upper/02.mp3");
    assert_eq!(upper_path.total_hits, 1);
    assert_eq!(
        upper_path.hit_at(0).unwrap().id,
        LocalFindHitId::Track(upper.id.clone())
    );

    let korean_path = search_tracks(&corpus, "path:밤/03.ogg fmt:alac");
    assert_eq!(korean_path.total_hits, 1);
    assert_eq!(
        korean_path.hit_at(0).unwrap().id,
        LocalFindHitId::Track(non_ascii.id.clone())
    );

    // Lazy track hits materialize once and remain pointer-identical across corpus clones.
    let first = search_tracks(&corpus, "song one");
    let cloned = corpus.clone();
    let second = search_tracks(&cloned, "song one");
    assert!(Arc::ptr_eq(
        &first.groups[0].hits[0],
        &second.groups[0].hits[0]
    ));
}

#[test]
fn duplicate_ids_keep_all_collection_memberships_on_the_last_track() {
    let mut first = track("/old/a.wav", "Old", &["Older"]);
    first.album = Some("Before".into());
    first.genre = vec!["Jazz".into()];
    let mut last = track("/new/b.wav", "New", &["Newest"]);
    last.id = first.id.clone();
    last.album = Some("After".into());
    last.genre = vec!["Rock".into()];
    let id = first.id.clone();
    let other = track("/other/c.wav", "Other", &["A"]);
    let corpus = LocalFindCorpus::from_tracks(&[first, other, last]);
    assert_eq!(corpus.track_count(), 2);
    assert_eq!(corpus.local_track(&id).unwrap().title, "New");
    for (docs, labels) in [
        (&corpus.library.albums, ["Before", "After"]),
        (&corpus.library.artists, ["Older", "Newest"]),
        (&corpus.library.genres, ["Jazz", "Rock"]),
        (&corpus.library.folders, ["old", "new"]),
    ] {
        for label in labels {
            let tracks = corpus.library.index.tracks();
            let doc = docs
                .iter()
                .find(|doc| doc.hit.materialize(tracks).label == label)
                .unwrap();
            let hit = doc.hit.materialize(tracks);
            assert_eq!(
                corpus.mix_for_hit(&hit.id).unwrap(),
                std::slice::from_ref(&id),
                "{label}"
            );
        }
    }
}

#[test]
fn recognized_prefix_errors_do_not_turn_into_literal_terms() {
    for (query, kind) in [
        ("t:", LocalFindParseErrorKind::EmptyValue),
        ("year:nope", LocalFindParseErrorKind::InvalidYear),
        ("year:2000..1990", LocalFindParseErrorKind::InvalidYear),
        ("is:remote", LocalFindParseErrorKind::InvalidValue),
        ("missing:title", LocalFindParseErrorKind::InvalidValue),
        ("sort:fuzzy", LocalFindParseErrorKind::InvalidValue),
        ("\"open", LocalFindParseErrorKind::UnclosedQuote),
    ] {
        assert_eq!(LocalFindQuery::parse(query).unwrap_err().kind, kind);
    }
}

#[test]
fn parse_errors_are_localized_from_the_typed_error_kind() {
    let _guard = crate::i18n::lock_for_test();
    let error = LocalFindQuery::parse("year:nope").unwrap_err();
    assert_eq!(
        error.localized_message(),
        "year: expects a year or inclusive start..end range"
    );

    crate::i18n::set_language(crate::i18n::Language::Korean);
    let korean = error.localized_message();
    assert!(korean.contains("유효하지 않은 연도"));
    assert!(korean.contains("year:nope"));
}

#[test]
fn unknown_prefix_is_literal_text() {
    let query = LocalFindQuery::parse("mood:blue").unwrap();
    assert_eq!(
        query.terms,
        vec![LocalFindTerm {
            field: LocalFindField::Any,
            value: "mood:blue".to_owned(),
        }]
    );
}

#[test]
fn search_applies_and_field_year_boolean_missing_and_format_filters() {
    let mut tracks = fixture();
    tracks[0].artist.clear();
    let corpus = LocalFindCorpus::from_tracks(&tracks);
    let snapshot = search_tracks(
        &corpus,
        "t:palette al:palette fmt:flac year:2017 is:lossless is:local-only missing:artist",
    );
    assert_eq!(snapshot.total_hits, 1);
    assert_eq!(snapshot.groups[0].hits[0].label, "Ｐａｌｅｔｔｅ");
    assert_eq!(snapshot.generation, 7);
}

#[test]
fn title_ties_use_the_track_id_and_share_hits_across_queries() {
    let mut tracks = [
        track("/a.mp3", "Same", &["Band"]),
        track("/b.mp3", "Ｓａｍｅ", &["Band"]),
        track("/c.mp3", "Same", &["Another"]),
    ];
    tracks[..2].sort_by(|a, b| a.id.cmp(&b.id));
    tracks[0].track_no = Some(2);
    tracks[1].track_no = Some(1);
    let corpus = LocalFindCorpus::from_tracks(&tracks);
    let first = search_tracks(&corpus, "same");
    let second = search_tracks(&corpus, "sam sort:title");
    for (row, slot) in [2, 0, 1].into_iter().enumerate() {
        let hit = &first.groups[0].hits[row];
        assert_eq!(hit.id, LocalFindHitId::Track(tracks[slot].id.clone()));
        assert!(Arc::ptr_eq(hit, &second.groups[0].hits[row]));
    }
}

#[test]
fn structured_title_relevance_is_exact_then_word_prefix_then_substring() {
    let exact = track("/music/exact.flac", "Jam", &["One"]);
    let prefix = track("/music/prefix.flac", "Zed Jam", &["Two"]);
    let substring = track("/music/substring.flac", "Ajam", &["Three"]);
    let corpus = LocalFindCorpus::from_tracks(&[substring, prefix, exact]);

    let snapshot = search_tracks(&corpus, "t:jam");
    let labels = snapshot.groups[0]
        .hits
        .iter()
        .map(|hit| hit.label.as_str())
        .collect::<Vec<_>>();
    assert_eq!(labels, vec!["Jam", "Zed Jam", "Ajam"]);

    let and_filtered = search_tracks(&corpus, "t:jam ar:two");
    assert_eq!(and_filtered.total_hits, 1);
    assert_eq!(and_filtered.groups[0].hits[0].label, "Zed Jam");
}

#[test]
fn explicit_sorts_are_deterministic_and_put_missing_year_last() {
    let corpus = LocalFindCorpus::from_tracks(&fixture());
    let recent = search_tracks(&corpus, "sort:recent");
    let recent_labels: Vec<_> = recent.groups[0]
        .hits
        .iter()
        .map(|hit| hit.label.as_str())
        .collect();
    assert_eq!(
        recent_labels,
        vec!["Ｐａｌｅｔｔｅ", "Palette Jam", "Hidden Song"]
    );

    let year = search_tracks(&corpus, "sort:year");
    let years: Vec<_> = year.groups[0].hits.iter().map(|hit| hit.year).collect();
    assert_eq!(years, vec![Some(2018), Some(2017), Some(1999)]);
}

#[test]
fn collection_filters_can_span_tracks_but_playlist_filters_cannot() {
    let mut tracks = fixture();
    tracks.reverse();
    let playlist = LocalFindPlaylistInput {
        id: "mix".into(),
        name: "Night".into(),
        entries: tracks
            .iter()
            .map(|track| LocalFindPlaylistEntryInput {
                local_track_id: Some(track.id.clone()),
                ..Default::default()
            })
            .collect(),
    };
    let corpus = LocalFindCorpus::build(
        &tracks,
        &[playlist],
        Default::default(),
        &Default::default(),
    );
    let query = LocalFindQuery::parse("t:jam year:2017").unwrap();
    for sort in LocalFindSort::ALL {
        let snapshot = corpus.search(&query, LocalFindScope::All, sort, 1);
        assert!(snapshot.groups.iter().all(|group| !matches!(
            group.scope,
            LocalFindScope::Tracks | LocalFindScope::Playlists
        )));
        let album = snapshot
            .groups
            .iter()
            .find(|group| group.scope == LocalFindScope::Albums)
            .unwrap();
        assert_eq!(album.hits.len(), 1);
        assert_eq!(
            corpus.mix_for_hit(&album.hits[0].id).unwrap(),
            [tracks[2].id.clone(), tracks[1].id.clone()]
        );
        assert_eq!(corpus.mix_for_snapshot(&snapshot), Some(vec![]));
        let playlist = corpus.search(
            &LocalFindQuery::parse("night").unwrap(),
            LocalFindScope::Playlists,
            sort,
            2,
        );
        assert_eq!(
            corpus.mix_for_snapshot(&playlist).unwrap(),
            tracks.iter().map(|t| t.id.clone()).collect::<Vec<_>>()
        );
    }
}

#[test]
fn multiword_relevance_respects_title_priority_and_sort_override() {
    let tracks = [
        track("/a", "Blue Moon", &["Sky"]),
        track("/b", "A Blue Moon", &["Sky"]),
        track("/c", "Sky", &["Blue Moon"]),
        track("/blue-moon/d", "Anchor", &["Sky"]),
    ];
    let corpus = LocalFindCorpus::from_tracks(&tracks);
    for (text, expected) in [
        (
            "blue moon",
            vec!["Blue Moon", "A Blue Moon", "Sky", "Anchor"],
        ),
        ("sky t:blue t:moon", vec!["Blue Moon", "A Blue Moon"]),
        (
            "blue moon sort:title",
            vec!["A Blue Moon", "Anchor", "Blue Moon", "Sky"],
        ),
    ] {
        let result = search_tracks(&corpus, text);
        assert_eq!(
            result
                .hits()
                .map(|hit| hit.label.as_str())
                .collect::<Vec<_>>(),
            expected,
            "{text}"
        );
    }
}

#[test]
fn snapshot_hit_at_indexes_across_groups_without_flattening() {
    let mut tracks = fixture();
    tracks[2].genre = vec!["K-Pop".to_owned()];
    let corpus = LocalFindCorpus::from_tracks(&tracks);
    let snapshot = corpus.search(
        &LocalFindQuery::parse("palette").unwrap(),
        LocalFindScope::All,
        LocalFindSort::Relevance,
        1,
    );
    assert!(snapshot.groups.len() > 1);

    let flattened = snapshot.hits().map(|hit| &hit.id).collect::<Vec<_>>();
    for (index, expected) in flattened.iter().enumerate() {
        assert_eq!(snapshot.hit_at(index).map(|hit| &hit.id), Some(*expected));
    }
    assert_eq!(snapshot.hit_at(flattened.len()), None);
    assert_eq!(snapshot.hit_at(usize::MAX), None);
}

#[test]
fn collection_mix_expands_and_deduplicates_stable_track_ids() {
    let tracks = fixture();
    let playlist = LocalFindPlaylistInput {
        id: "repeat".to_owned(),
        name: "Palette Repeat".to_owned(),
        entries: vec![
            LocalFindPlaylistEntryInput {
                local_track_id: Some(tracks[0].id.clone()),
                ..LocalFindPlaylistEntryInput::default()
            },
            LocalFindPlaylistEntryInput {
                local_track_id: Some(tracks[0].id.clone()),
                ..LocalFindPlaylistEntryInput::default()
            },
            LocalFindPlaylistEntryInput {
                local_track_id: Some(tracks[1].id.clone()),
                ..LocalFindPlaylistEntryInput::default()
            },
        ],
    };
    let corpus = LocalFindCorpus::build(
        &tracks,
        &[playlist],
        LocalFindCorpusRevision {
            index: 4,
            playlists: 5,
            downloads: 0,
            options: 0,
        },
        &LocalFindCorpusOptions::default(),
    );
    let snapshot = corpus.search(
        &LocalFindQuery::parse("repeat").unwrap(),
        LocalFindScope::Playlists,
        LocalFindSort::Relevance,
        9,
    );
    assert_eq!(snapshot.groups[0].hits[0].locally_playable_count, 3);
    assert_eq!(corpus.mix_for_snapshot(&snapshot).unwrap().len(), 2);
    assert_eq!(snapshot.corpus_revision.index, 4);

    let track_match = corpus.search(
        &LocalFindQuery::parse("t:\"Palette Jam\"").unwrap(),
        LocalFindScope::Playlists,
        LocalFindSort::Relevance,
        10,
    );
    let sorted = corpus.search(
        &LocalFindQuery::parse("sort:title").unwrap(),
        LocalFindScope::Playlists,
        LocalFindSort::Relevance,
        11,
    );
    let playlist = sorted.hit_at(0).unwrap();
    assert_eq!(playlist.match_reason, None);
    assert_eq!(snapshot.hit_at(0).unwrap().id, playlist.id);
    assert_eq!(track_match.hit_at(0).unwrap().id, playlist.id);
    assert_eq!(
        snapshot.groups[0].hits[0].match_reason,
        Some(LocalFindMatchReason::PlaylistName)
    );
    assert_eq!(
        track_match.groups[0].hits[0].match_reason,
        Some(LocalFindMatchReason::ResolvedLocalTrack)
    );
}

#[test]
fn playlist_refresh_reuses_only_the_same_library_and_replaces_membership() {
    let index = Arc::new(LocalIndex {
        tracks: fixture(),
        ..Default::default()
    });
    let playlist = |id: &str, slot: usize| LocalFindPlaylistInput {
        id: id.into(),
        name: id.into(),
        entries: vec![
            LocalFindPlaylistEntryInput {
                local_track_id: Some(index.tracks[slot].id.clone()),
                ..Default::default()
            };
            2
        ],
    };
    let original = LocalFindCorpus::build_from_index(
        Arc::clone(&index),
        &[playlist("old", 0)],
        Default::default(),
        &Default::default(),
    );
    let revision = LocalFindCorpusRevision {
        playlists: 1,
        ..Default::default()
    };
    let updated = LocalFindBuild::new(
        Arc::clone(&index),
        revision,
        Default::default(),
        Some(&original),
    )
    .finish(&[playlist("new", 1)]);
    assert!(Arc::ptr_eq(&original.library, &updated.library));
    let old = LocalFindHitId::Playlist("old".into());
    let new = LocalFindHitId::Playlist("new".into());
    assert_eq!(
        original.mix_for_hit(&old).unwrap(),
        std::slice::from_ref(&index.tracks[0].id)
    );
    assert!(updated.mix_for_hit(&old).is_none());
    assert!(original.mix_for_hit(&new).is_none());
    assert_eq!(updated.members(&new).unwrap().len(), 2);
    assert_eq!(
        updated.mix_for_hit(&new).unwrap(),
        std::slice::from_ref(&index.tracks[1].id)
    );
    let stale = search_tracks(&original, "palette");
    assert!(updated.mix_for_snapshot(&stale).is_none());
    let cold = LocalFindCorpus::build_from_index(
        Arc::clone(&index),
        &[playlist("new", 1)],
        revision,
        &Default::default(),
    );
    for raw in ["old", "new", "t:jam", "아이유"] {
        let query = LocalFindQuery::parse(raw).unwrap();
        for scope in [LocalFindScope::All, LocalFindScope::Playlists] {
            let run = |corpus: &LocalFindCorpus| {
                corpus.search(&query, scope, LocalFindSort::Relevance, 2)
            };
            assert_eq!(run(&updated), run(&cold));
        }
    }
    for changed in [
        LocalFindCorpusRevision {
            index: 1,
            ..revision
        },
        LocalFindCorpusRevision {
            downloads: 1,
            ..revision
        },
        LocalFindCorpusRevision {
            options: 1,
            ..revision
        },
    ] {
        assert!(
            LocalFindBuild::new(
                Arc::clone(&index),
                changed,
                Default::default(),
                Some(&original)
            )
            .reuse
            .is_none()
        );
    }
    let options = LocalFindCorpusOptions {
        downloaded_roots: vec!["/downloads".into()],
    };
    assert!(
        LocalFindBuild::new(Arc::clone(&index), revision, options, Some(&original))
            .reuse
            .is_none()
    );
    assert!(
        LocalFindBuild::new(
            Arc::new((*index).clone()),
            revision,
            Default::default(),
            Some(&original)
        )
        .reuse
        .is_none()
    );
}

#[test]
fn metadata_lookup_is_lazy_and_keeps_all_normalized_title_candidates() {
    let mut tracks = fixture();
    let mut other = track("/other.flac", "Palette", &["아이유"]);
    other.album = Some("Other".into());
    tracks.push(other);
    let resolver = PlaylistResolver::new(&tracks);
    let mut entry = LocalFindPlaylistEntryInput {
        readable_local_path: Some(tracks[0].path.clone()),
        title: "  PALETTE ".into(),
        artists: vec!["아이유".into()],
        ..Default::default()
    };
    assert!(matches!(
        resolver.resolve_entry(&entry),
        LocalFindPlaylistEntryResolution::Resolved {
            matched_by: LocalFindPlaylistMatch::LocalPath,
            ..
        }
    ));
    assert!(resolver.by_title.get().is_none());
    entry.readable_local_path = None;
    assert_eq!(
        resolver.resolve_entry(&entry),
        LocalFindPlaylistEntryResolution::Ambiguous
    );
    entry.album = Some("other".into());
    entry.duration_ms = Some(182_000);
    assert_eq!(
        resolver.resolve_entry(&entry),
        LocalFindPlaylistEntryResolution::Resolved {
            track_id: tracks[3].id.clone(),
            matched_by: LocalFindPlaylistMatch::Metadata,
        }
    );
    entry.duration_ms = Some(182_001);
    assert_eq!(
        resolver.resolve_entry(&entry),
        LocalFindPlaylistEntryResolution::Unresolved
    );
}

#[test]
fn playlist_resolution_uses_priority_and_rejects_ambiguity() {
    let mut tracks = fixture();
    tracks[0].linked_video_id = Some("stable-video".to_owned());
    tracks[0].isrc = Some("ISRC-ONE".to_owned());
    tracks[1].isrc = Some("ISRC-DUP".to_owned());
    tracks[2].isrc = Some("ISRC-DUP".to_owned());
    let playlist = LocalFindPlaylistInput {
        id: "mix".to_owned(),
        name: "Mix".to_owned(),
        entries: vec![
            LocalFindPlaylistEntryInput {
                readable_local_path: Some(tracks[1].path.clone()),
                stable_keys: vec!["stable-video".to_owned()],
                ..LocalFindPlaylistEntryInput::default()
            },
            LocalFindPlaylistEntryInput {
                stable_keys: vec!["stable-video".to_owned()],
                ..LocalFindPlaylistEntryInput::default()
            },
            LocalFindPlaylistEntryInput {
                isrc: Some("isrc-dup".to_owned()),
                ..LocalFindPlaylistEntryInput::default()
            },
            LocalFindPlaylistEntryInput {
                title: tracks[2].title.clone(),
                artists: tracks[2].artist.clone(),
                album: tracks[2].album.clone(),
                duration_ms: tracks[2].duration_ms,
                ..LocalFindPlaylistEntryInput::default()
            },
        ],
    };
    let projection = resolve_playlist_projection(&tracks, &playlist);
    assert!(matches!(
        projection.resolutions[0],
        LocalFindPlaylistEntryResolution::Resolved {
            matched_by: LocalFindPlaylistMatch::LocalPath,
            ..
        }
    ));
    assert!(matches!(
        projection.resolutions[1],
        LocalFindPlaylistEntryResolution::Resolved {
            matched_by: LocalFindPlaylistMatch::StableIdentity,
            ..
        }
    ));
    assert_eq!(
        projection.resolutions[2],
        LocalFindPlaylistEntryResolution::Ambiguous
    );
    assert!(matches!(
        projection.resolutions[3],
        LocalFindPlaylistEntryResolution::Resolved {
            matched_by: LocalFindPlaylistMatch::Metadata,
            ..
        }
    ));
}

#[test]
fn remote_only_playlist_is_hidden_from_all_but_visible_in_playlist_scope() {
    let tracks = fixture();
    let remote = LocalFindPlaylistInput {
        id: "remote".to_owned(),
        name: "Remote Only".to_owned(),
        entries: vec![LocalFindPlaylistEntryInput {
            title: "Not Local".to_owned(),
            artists: vec!["Nobody".to_owned()],
            ..LocalFindPlaylistEntryInput::default()
        }],
    };
    let corpus = LocalFindCorpus::build(
        &tracks,
        &[remote],
        LocalFindCorpusRevision::default(),
        &LocalFindCorpusOptions::default(),
    );
    let query = LocalFindQuery::parse("remote").unwrap();
    let all = corpus.search(&query, LocalFindScope::All, LocalFindSort::Relevance, 1);
    assert!(
        all.groups
            .iter()
            .all(|group| group.scope != LocalFindScope::Playlists)
    );
    let playlists = corpus.search(
        &query,
        LocalFindScope::Playlists,
        LocalFindSort::Relevance,
        2,
    );
    assert_eq!(playlists.groups[0].hits[0].locally_playable_count, 0);
    assert_eq!(playlists.groups[0].hits[0].total_track_count, 1);
    assert!(!playlists.groups[0].hits[0].is_playable());
}

#[test]
fn substring_filter_preserves_every_group_and_match_reason() {
    let mut tracks = fixture();
    tracks.push(track(
        "/東京/夜明け.mp3",
        "Ｎｅｏｎ 🌃",
        &["아티스트", "東京"],
    ));
    let playlist = LocalFindPlaylistInput {
        id: "p".into(),
        name: "Blue Moon".into(),
        entries: tracks
            .iter()
            .map(|track| LocalFindPlaylistEntryInput {
                local_track_id: Some(track.id.clone()),
                ..Default::default()
            })
            .collect(),
    };
    let corpus = LocalFindCorpus::build(
        &tracks,
        &[playlist],
        Default::default(),
        &Default::default(),
    );
    let mut unfiltered = corpus.clone();
    let library = Arc::make_mut(&mut unfiltered.library);
    for doc in library
        .tracks
        .iter_mut()
        .chain(&mut library.albums)
        .chain(&mut library.artists)
        .chain(&mut library.genres)
        .chain(&mut library.folders)
        .chain(Arc::make_mut(&mut unfiltered.playlists))
    {
        doc.mask = TermMask::SATURATED;
    }
    for raw in [
        "p",
        "al",
        "ett",
        "ＰＡＬＥＴＴＥ",
        "nEon 🌃",
        "東京",
        "아티",
        "ar:아이유",
        "t:jam year:2017",
        "t:jam ar:iu",
        "blue moon",
        "blue jam",
        "hidden",
        "path:夜明け",
        "fmt:flac",
        "is:lossless",
        "missing:cover",
        "k-pop",
        "sort:year",
    ] {
        let query = LocalFindQuery::parse(raw).unwrap();
        for scope in std::iter::once(LocalFindScope::All).chain(LocalFindScope::RESULT_GROUPS) {
            for sort in [LocalFindSort::Relevance, LocalFindSort::Title] {
                assert_eq!(
                    corpus.search(&query, scope, sort, 1),
                    unfiltered.search(&query, scope, sort, 1),
                    "{raw} {scope:?} {sort:?}"
                );
            }
        }
    }
}

#[test]
fn cancellable_search_polls_inside_one_large_collection() {
    let tracks: Vec<_> = (0..130)
        .map(|index| {
            let mut track = track(
                &format!("/music/album/{index:03}.flac"),
                &format!("Song {index:03}"),
                &["Artist"],
            );
            track.album = Some("One Album".to_owned());
            track
        })
        .collect();
    let corpus = LocalFindCorpus::from_tracks(&tracks);
    // The artist satisfies the byte filter, so cancellation must interrupt the title scan.
    let query = LocalFindQuery::parse("t:artist").unwrap();
    // Five polls can occur even if only the first member and the final result are checked.
    let polls = std::cell::Cell::new(0_u8);

    let snapshot = corpus.search_cancellable(
        &query,
        LocalFindScope::Albums,
        LocalFindSort::Relevance,
        8,
        || {
            polls.set(polls.get().saturating_add(1));
            polls.get() >= 6
        },
    );

    assert!(snapshot.is_none());
    assert!(polls.get() >= 6);
}

fn performance_tracks(count: usize) -> Vec<LocalTrack> {
    (0..count)
        .map(|index| {
            let artist_index = index % 1_000;
            let album_index = index % 5_000;
            let extension = if index % 4 == 0 { "flac" } else { "mp3" };
            let title = if index % 97 == 0 {
                format!("Neon Skyline Take {index:05}")
            } else {
                format!("Archive Cut {index:05}")
            };
            let path = PathBuf::from(format!(
                "/virtual/library/performer-{artist_index:04}/record-{album_index:04}/{index:05}.{extension}"
            ));
            let mut track = LocalTrack::untagged(
                path,
                3_000_000 + index as u64,
                1_700_000_000 + index as i64,
            );
            track.title = title;
            track.artist = vec![format!("Performer {artist_index:04}")];
            track.album = Some(format!("Record {album_index:04}"));
            track.album_artist = track.artist.first().cloned();
            track.genre = vec![match index % 4 {
                0 => "Rock",
                1 => "Jazz",
                2 => "Pop",
                _ => "Folk",
            }
            .to_owned()];
            track.year = Some(1980 + (index % 45) as i32);
            track.disc_no = Some(1 + (index % 2) as u32);
            track.track_no = Some(1 + (index % 24) as u32);
            track.duration_ms = Some(120_000 + (index % 240) as u64 * 1_000);
            track.embedded_art_key = (index % 3 != 0).then(|| format!("cover-{album_index:04}"));
            track.linked_video_id = (index % 5 == 0).then(|| format!("video-{index:05}"));
            track
        })
        .collect()
}

#[test]
fn folders_preserve_input_order_for_component_equal_parent_paths() {
    let mut later_canonical = track("/music/./rock/02.flac", "Zebra", &["Zed"]);
    later_canonical.album = Some("Zed Album".to_owned());
    let mut earlier_canonical = track("/music/rock/01.flac", "Alpha", &["Abe"]);
    earlier_canonical.album = Some("Abe Album".to_owned());

    // Unique-ID path: input order has `/music/./rock` first even though canonical order puts `earlier_canonical` first.
    let corpus = LocalFindCorpus::build(
        &[later_canonical.clone(), earlier_canonical.clone()],
        &[],
        Default::default(),
        &Default::default(),
    );
    let snapshot = corpus.search(
        &LocalFindQuery::parse("rock").unwrap(),
        LocalFindScope::Folders,
        LocalFindSort::Title,
        1,
    );
    let folder = snapshot.groups[0].hits.first().expect("folder hit");
    assert_eq!(
        folder.id,
        LocalFindHitId::Folder(PathBuf::from("/music/./rock"))
    );
    assert_eq!(folder.secondary, "/music/./rock");
    assert_eq!(folder.total_track_count, 2);
    let lexical_snapshot = corpus.search(
        &LocalFindQuery::parse("path:./rock").unwrap(),
        LocalFindScope::Folders,
        LocalFindSort::Title,
        2,
    );
    assert_eq!(lexical_snapshot.total_hits, 1);
    assert_eq!(
        lexical_snapshot.groups[0].hits[0].secondary,
        "/music/./rock"
    );

    // Duplicate-ID path (`dup_slots.is_some()`): earlier duplicate row supplies `/music/./rock`.
    let mut dup_latest = track("/music/rock/02-latest.flac", "Zebra Latest", &["Zed"]);
    dup_latest.id = later_canonical.id.clone();
    let dup_corpus = LocalFindCorpus::build(
        &[later_canonical, earlier_canonical, dup_latest],
        &[],
        Default::default(),
        &Default::default(),
    );
    let dup_snapshot = dup_corpus.search(
        &LocalFindQuery::parse("rock").unwrap(),
        LocalFindScope::Folders,
        LocalFindSort::Title,
        3,
    );
    let dup_folder = dup_snapshot.groups[0].hits.first().expect("dup folder hit");
    assert_eq!(
        dup_folder.id,
        LocalFindHitId::Folder(PathBuf::from("/music/./rock"))
    );
    assert_eq!(dup_folder.secondary, "/music/./rock");
    assert_eq!(dup_folder.total_track_count, 2);
}

#[test]
fn playlist_resolver_caps_ambiguous_buckets_without_losing_resolution() {
    let mut t1 = track("/music/s1.flac", "Same", &["Artist"]);
    let mut t2 = track("/music/s2.flac", "Same", &["Artist"]);
    let mut t3 = track("/music/s3.flac", "Same", &["Artist"]);
    for t in [&mut t1, &mut t2, &mut t3] {
        t.linked_video_id = Some("shared-vid".to_owned());
        t.isrc = Some("US-SHARED-0001".to_owned());
    }
    let t3_id = t3.id.clone();
    let mut unique = track("/music/unique.flac", "Unique", &["Artist"]);
    unique.linked_video_id = Some("unique-vid".to_owned());
    unique.origin_key = Some("unique-vid".to_owned());
    unique.isrc = Some("US-UNIQUE-0001".to_owned());
    let unique_id = unique.id.clone();
    let unique_dup = unique.clone();

    let tracks = vec![t1, t2, t3, unique, unique_dup];
    let playlist = LocalFindPlaylistInput {
        id: "pl-ambig".to_owned(),
        name: "Ambiguous Buckets".to_owned(),
        entries: vec![
            LocalFindPlaylistEntryInput {
                stable_keys: vec!["shared-vid".to_owned()],
                ..Default::default()
            },
            LocalFindPlaylistEntryInput {
                local_track_id: Some(t3_id),
                stable_keys: vec!["shared-vid".to_owned()],
                ..Default::default()
            },
            LocalFindPlaylistEntryInput {
                isrc: Some("us-shared-0001".to_owned()),
                ..Default::default()
            },
            LocalFindPlaylistEntryInput {
                title: "Same".to_owned(),
                artists: vec!["Artist".to_owned()],
                ..Default::default()
            },
            LocalFindPlaylistEntryInput {
                readable_local_path: Some(PathBuf::from("/music/unique.flac")),
                ..Default::default()
            },
            LocalFindPlaylistEntryInput {
                stable_keys: vec!["unique-vid".to_owned()],
                ..Default::default()
            },
            LocalFindPlaylistEntryInput {
                isrc: Some("us-unique-0001".to_owned()),
                ..Default::default()
            },
            LocalFindPlaylistEntryInput {
                title: "Unique".to_owned(),
                artists: vec!["Artist".to_owned()],
                ..Default::default()
            },
        ],
    };

    let projection = resolve_playlist_projection(&tracks, &playlist);
    assert_eq!(
        projection.resolutions,
        vec![
            LocalFindPlaylistEntryResolution::Ambiguous,
            LocalFindPlaylistEntryResolution::Ambiguous,
            LocalFindPlaylistEntryResolution::Ambiguous,
            LocalFindPlaylistEntryResolution::Ambiguous,
            LocalFindPlaylistEntryResolution::Resolved {
                track_id: unique_id.clone(),
                matched_by: LocalFindPlaylistMatch::LocalPath,
            },
            LocalFindPlaylistEntryResolution::Resolved {
                track_id: unique_id.clone(),
                matched_by: LocalFindPlaylistMatch::StableIdentity,
            },
            LocalFindPlaylistEntryResolution::Resolved {
                track_id: unique_id.clone(),
                matched_by: LocalFindPlaylistMatch::Isrc,
            },
            LocalFindPlaylistEntryResolution::Resolved {
                track_id: unique_id.clone(),
                matched_by: LocalFindPlaylistMatch::Metadata,
            },
        ]
    );
    let corpus = LocalFindCorpus::build(
        &tracks,
        &[playlist],
        Default::default(),
        &Default::default(),
    );
    let resolved = corpus
        .mix_for_hit(&LocalFindHitId::Playlist("pl-ambig".to_owned()))
        .expect("playlist hit");
    assert_eq!(resolved, vec![unique_id]);
}

#[test]
#[ignore = "manual Local Find 10k/50k corpus and incremental-query timing evidence"]
fn measure_local_find_corpus_build_and_per_keystroke_queries() {
    const QUERIES: [&str; 7] = [
        "n",
        "ne",
        "neo",
        "neon",
        "neon skyline",
        "neon skyline ar:\"Performer 0042\"",
        "t:archive al:\"Record 0042\" year:2000..2020",
    ];

    eprintln!(
        "[local-find-perf] profile={} timings are evidence only; no threshold is asserted",
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
    );
    for track_count in [10_000, 50_000] {
        let fixture_started = Instant::now();
        let index = Arc::new(LocalIndex {
            tracks: performance_tracks(track_count),
            ..Default::default()
        });
        eprintln!(
            "[local-find-perf] tracks={track_count} phase=fixture elapsed={:?}",
            fixture_started.elapsed()
        );

        let build_started = Instant::now();
        let corpus = LocalFindCorpus::build_from_index(
            std::hint::black_box(Arc::clone(&index)),
            &[],
            LocalFindCorpusRevision {
                index: track_count as u64,
                playlists: 0,
                downloads: 0,
                options: 0,
            },
            &LocalFindCorpusOptions {
                downloaded_roots: vec![PathBuf::from("/virtual/library")],
            },
        );
        let build_elapsed = build_started.elapsed();
        assert_eq!(corpus.track_count(), track_count);
        eprintln!(
            "[local-find-perf] tracks={track_count} phase=corpus_build elapsed={build_elapsed:?}"
        );

        for (keystroke, raw_query) in QUERIES.iter().enumerate() {
            let evaluate_started = Instant::now();
            let query = LocalFindQuery::parse(std::hint::black_box(raw_query))
                .expect("performance query must remain valid");
            let snapshot = std::hint::black_box(&corpus).search(
                std::hint::black_box(&query),
                LocalFindScope::All,
                LocalFindSort::Relevance,
                (keystroke + 1) as u64,
            );
            let elapsed = evaluate_started.elapsed();
            let hits = std::hint::black_box(snapshot.total_hits);
            eprintln!(
                "[local-find-perf] tracks={track_count} keystroke={} query={raw_query:?} phase=parse_and_evaluate elapsed={elapsed:?} hits={hits}",
                keystroke + 1,
            );
        }
    }
}
