use super::*;

fn input(title: &str, artists: &[&str], album: Option<&str>, dur: Option<u32>) -> TrackInput {
    TrackInput {
        title: title.to_owned(),
        artists: artists.iter().map(|s| (*s).to_owned()).collect(),
        album_artists: Vec::new(),
        album: album.map(str::to_owned),
        album_id: None,
        album_uri: None,
        album_release_date: None,
        album_release_date_precision: None,
        album_total_tracks: None,
        album_type: None,
        album_art_url: None,
        disc_number: None,
        track_number: None,
        duration_secs: dur,
        isrc: None,
        explicit: None,
        source_url: None,
        source_key: "src".to_owned(),
        known_video_id: None,
    }
}

fn cand(title: &str, artist: &str, album: Option<&str>, dur: Option<u32>) -> MatchCandidate {
    MatchCandidate {
        key: format!("key-{title}"),
        title: title.to_owned(),
        artist: artist.to_owned(),
        album: album.map(str::to_owned),
        duration_secs: dur,
        track_number: None,
        release_year: None,
        explicit: None,
        source_kind: CandidateSourceKind::YtmCatalogSong,
        music_video_type: None,
        channel: Some(artist.to_owned()),
        channel_id: None,
        channel_verified: None,
        availability: None,
        has_audio_format: None,
        max_audio_bitrate_kbps: None,
        isrc: None,
        metadata_title: None,
        preflighted: false,
        preflight_reject_reason: None,
        preflight_reason_codes: Vec::new(),
    }
}

#[test]
fn normalize_goldens() {
    assert_eq!(normalize("ＴＴ"), "tt"); // NFKC fullwidth fold
    assert_eq!(normalize("Don’t Stop"), "don t stop");
    assert_eq!(normalize("R&B Mix"), "r and b mix");
    assert_eq!(normalize("사건의 지평선"), "사건의 지평선"); // CJK untouched
    assert_eq!(
        normalize_stripped("Song Title (feat. Someone)"),
        "song title"
    );
    assert_eq!(normalize_stripped("Track - 2011 Remaster"), "track");
    assert_eq!(
        normalize_stripped("Album Cut [Deluxe Edition]"),
        "album cut"
    );
    // Identity-changing markers survive.
    assert_eq!(normalize_stripped("Song (Live)"), "song live");
    assert_eq!(
        normalize_stripped("Love Story (Taylor's Version)"),
        "love story taylor s version"
    );
}

#[test]
fn spotify_input_preserves_library_metadata() {
    let track = SpotifyTrack {
        id: Some("sp-track".to_owned()),
        uri: "spotify:track:sp-track".to_owned(),
        spotify_url: Some("https://open.spotify.com/track/sp-track".to_owned()),
        name: "Song".to_owned(),
        artists: vec!["Artist".to_owned()],
        artist_ids: vec!["sp-artist".to_owned()],
        album_artists: vec!["Album Artist".to_owned()],
        album_artist_ids: vec!["sp-album-artist".to_owned()],
        album: "Album".to_owned(),
        album_id: Some("sp-album".to_owned()),
        album_uri: Some("spotify:album:sp-album".to_owned()),
        album_url: Some("https://open.spotify.com/album/sp-album".to_owned()),
        album_type: Some("album".to_owned()),
        album_total_tracks: Some(10),
        album_release_date: Some("2026-07-01".to_owned()),
        album_release_date_precision: Some("day".to_owned()),
        album_images: vec![crate::spotify::models::SpotifyImage {
            url: "https://i.scdn.co/image/cover640".to_owned(),
            width: Some(640),
            height: Some(640),
        }],
        duration_ms: 123_456,
        disc_number: Some(1),
        track_number: Some(4),
        isrc: Some("ISRC1".to_owned()),
        explicit: true,
        added_at: Some("2026-07-02T00:00:00Z".to_owned()),
        is_playable: Some(true),
        restriction_reason: None,
    };

    let input = TrackInput::from_spotify(&track);

    assert_eq!(input.title, "Song");
    assert_eq!(input.artists, vec!["Artist".to_owned()]);
    assert_eq!(input.album_artists, vec!["Album Artist".to_owned()]);
    assert_eq!(input.album.as_deref(), Some("Album"));
    assert_eq!(input.album_id.as_deref(), Some("sp-album"));
    assert_eq!(input.album_uri.as_deref(), Some("spotify:album:sp-album"));
    assert_eq!(input.album_release_date.as_deref(), Some("2026-07-01"));
    assert_eq!(input.album_release_date_precision.as_deref(), Some("day"));
    assert_eq!(input.album_total_tracks, Some(10));
    assert_eq!(input.album_type.as_deref(), Some("album"));
    assert_eq!(
        input.album_art_url.as_deref(),
        Some("https://i.scdn.co/image/cover640")
    );
    assert_eq!(input.disc_number, Some(1));
    assert_eq!(input.track_number, Some(4));
    assert_eq!(input.duration_secs, Some(123));
    assert_eq!(input.isrc.as_deref(), Some("ISRC1"));
    assert_eq!(input.explicit, Some(true));
    assert_eq!(
        input.source_url.as_deref(),
        Some("https://open.spotify.com/track/sp-track")
    );
    assert_eq!(input.source_key, "spotify:track:sp-track");
}

#[test]
fn ytm_query_plan_adds_all_artists_album_and_title_fallbacks() {
    let mut input = input(
        "Song Title (feat. Guest)",
        &["Primary", "Featured"],
        Some("Album Name"),
        Some(180),
    );
    input.album_artists = vec!["Album Artist".to_owned()];
    input.album_release_date = Some("2024-05-01".to_owned());

    assert_eq!(
        ytm_query_plan(&input),
        vec![
            "Primary Song Title".to_owned(),
            "Primary Featured Song Title".to_owned(),
            "Primary Featured Song Title (feat. Guest)".to_owned(),
            "Album Artist Song Title".to_owned(),
            "Primary Song Title Album Name".to_owned(),
            "Song Title Album Name".to_owned(),
            "Primary Song Title 2024".to_owned(),
            "Primary Featured Song Title 2024".to_owned(),
            "Primary Song Title official audio".to_owned(),
            "Primary Song Title topic".to_owned(),
            "Song Title (feat. Guest)".to_owned(),
            "Song Title".to_owned(),
        ]
    );
}

#[test]
fn ytm_query_plan_handles_missing_artists() {
    let input = input("Song", &[], Some("Album"), None);

    assert_eq!(
        ytm_query_plan(&input),
        vec!["Song Album".to_owned(), "Song".to_owned()]
    );
}

#[test]
fn music_video_query_plan_is_video_first_and_never_requests_audio() {
    let input = input(
        "Song Title (feat. Guest)",
        &["Primary"],
        Some("Album"),
        Some(180),
    );

    let queries = ytm_music_video_query_plan(&input);
    assert_eq!(
        queries,
        vec![
            "Primary Song Title official music video".to_owned(),
            "Primary Song Title official video".to_owned(),
            "Primary Song Title (feat. Guest) music video".to_owned(),
            "Song Title official music video".to_owned(),
        ]
    );
    assert!(queries.iter().all(|query| !query.contains("audio")));
}

#[test]
fn in_run_memo_keys_partition_track_and_music_video_intents() {
    let input = input("Song", &["Artist"], Some("Album"), Some(180));
    assert_ne!(
        memo_key_for_media(&input, ImportMediaKind::Track),
        memo_key_for_media(&input, ImportMediaKind::MusicVideo)
    );
    assert_eq!(
        memo_key(&input),
        memo_key_for_media(&input, ImportMediaKind::Track)
    );
}

fn music_video_candidate(video_type: YtmMusicVideoType) -> MatchCandidate {
    let mut candidate = cand("Song (Official Music Video)", "Artist", None, Some(184));
    candidate.source_kind = CandidateSourceKind::YtmCatalogVideo;
    candidate.music_video_type = Some(video_type);
    candidate.preflighted = true;
    candidate.has_audio_format = Some(true);
    candidate
}

fn music_video_config() -> MatchConfig {
    MatchConfig {
        media_kind: ImportMediaKind::MusicVideo,
        ..MatchConfig::default()
    }
}

#[test]
fn omv_and_official_source_music_are_eligible_after_normal_safety_gates() {
    let input = input("Song", &["Artist"], None, Some(180));
    for video_type in [
        YtmMusicVideoType::Omv,
        YtmMusicVideoType::OfficialSourceMusic,
    ] {
        let candidate = music_video_candidate(video_type);
        let score =
            score_candidate_breakdown_with_config(&input, &candidate, &music_video_config());
        assert_eq!(score.reject_reason, None, "{video_type:?}");
        assert!(!score.accept_blocked, "{video_type:?}");
        assert_eq!(
            score.music_video_type.as_deref(),
            Some(video_type.code()),
            "{video_type:?}"
        );
    }
}

#[test]
fn official_video_type_still_requires_metadata_preflight() {
    let input = input("Song", &["Artist"], None, Some(180));
    let mut candidate = music_video_candidate(YtmMusicVideoType::Omv);
    candidate.preflighted = false;

    let score = score_candidate_breakdown_with_config(&input, &candidate, &music_video_config());
    assert!(score.accept_blocked);
    assert!(
        score
            .reason_codes
            .contains(&"music_video_preflight_required".to_owned())
    );
}

#[test]
fn known_non_mv_types_are_hard_rejected_even_under_aggressive_user_video_policy() {
    let input = input("Song", &["Artist"], None, Some(180));
    let cfg = MatchConfig {
        policy: MatchPolicy::Aggressive,
        allow_user_videos: true,
        media_kind: ImportMediaKind::MusicVideo,
        ..MatchConfig::default()
    };
    for (video_type, reason) in [
        (YtmMusicVideoType::Ugc, "music_video_type_ugc"),
        (YtmMusicVideoType::Atv, "music_video_type_atv"),
        (YtmMusicVideoType::Shoulder, "music_video_type_shoulder"),
        (YtmMusicVideoType::Upload, "music_video_type_upload"),
        (YtmMusicVideoType::Episode, "music_video_type_episode"),
    ] {
        let candidate = music_video_candidate(video_type);
        let score = score_candidate_breakdown_with_config(&input, &candidate, &cfg);
        assert_eq!(score.total, 0.0, "{video_type:?}");
        assert_eq!(
            score.reject_reason.as_deref(),
            Some(reason),
            "{video_type:?}"
        );
        assert!(
            score
                .reason_codes
                .contains(&"music_video_hard_reject".to_owned()),
            "{video_type:?}"
        );
    }
}

#[test]
fn unknown_type_needs_strong_preflight_corroboration() {
    let input = input("Song", &["Artist"], None, Some(180));
    let mut candidate = music_video_candidate(YtmMusicVideoType::Unknown);
    candidate.channel = Some("Random uploader".to_owned());
    candidate.channel_verified = Some(false);
    let review = score_candidate_breakdown_with_config(&input, &candidate, &music_video_config());
    assert!(review.accept_blocked);
    assert_eq!(review.reject_reason, None);

    candidate.channel = Some("Artist - Topic".to_owned());
    let corroborated =
        score_candidate_breakdown_with_config(&input, &candidate, &music_video_config());
    assert!(!corroborated.accept_blocked);
    assert!(
        corroborated
            .reason_codes
            .contains(&"music_video_official_corroborated".to_owned())
    );

    candidate.title = "Song".to_owned();
    candidate.metadata_title = None;
    let topic_art_track =
        score_candidate_breakdown_with_config(&input, &candidate, &music_video_config());
    assert!(
        topic_art_track.accept_blocked,
        "a trusted channel without an explicit MV marker is not enough for an unknown type"
    );
}

#[test]
fn song_catalog_candidates_cannot_cross_into_music_video_mode() {
    let input = input("Song", &["Artist"], None, Some(180));
    let candidate = cand("Song", "Artist", None, Some(180));
    let score = score_candidate_breakdown_with_config(&input, &candidate, &music_video_config());
    assert_eq!(score.reject_reason.as_deref(), Some("music_video_required"));
    assert_eq!(score.total, 0.0);
}

#[test]
fn ytm_catalog_plan_uses_only_fast_primary_queries_before_fallbacks() {
    let mut input = input(
        "Song Title (feat. Guest)",
        &["Primary", "Featured"],
        Some("Album Name"),
        Some(180),
    );
    input.album_artists = vec!["Album Artist".to_owned()];
    input.album_release_date = Some("2024-05-01".to_owned());

    assert_eq!(
        ytm_catalog_query_plan(&input),
        vec![
            "Primary Song Title".to_owned(),
            "Primary Song Title (feat. Guest)".to_owned(),
            "Song Title Primary".to_owned(),
        ]
    );
    let fallback = ytm_fallback_query_plan(&input);
    assert_eq!(
        fallback,
        vec![
            "Primary Song Title".to_owned(),
            "Primary Song Title official audio".to_owned(),
            "Song Title official music video".to_owned(),
        ],
        "public search is a separate backend, so its primary query must not be suppressed by a catalog attempt"
    );
}

#[test]
fn ytm_catalog_candidate_beats_plain_video_when_close() {
    let i = input("Song", &["Artist"], Some("Album"), Some(180));
    let mut catalog = cand("Song", "Artist", Some("Album"), Some(180));
    catalog.key = "catalog".to_owned();
    catalog.source_kind = CandidateSourceKind::YtmCatalogSong;
    let mut video = cand("Song", "Artist", Some("Album"), Some(180));
    video.key = "video".to_owned();
    video.source_kind = CandidateSourceKind::YoutubeVideoSearch;
    video.channel = Some("Random Uploads".to_owned());

    match best_outcome(&i, &[video, catalog], &MatchConfig::default()) {
        MatchOutcome::Matched { key, .. } => assert_eq!(key, "catalog"),
        other => panic!("expected matched catalog candidate, got {other:?}"),
    }
}

#[test]
fn blocked_top_candidate_does_not_hide_safe_official_match() {
    let i = input("Song", &["Artist"], Some("Album"), Some(180));
    let mut blocked = cand("Song", "Artist", Some("Album"), Some(180));
    blocked.key = "blocked-generic".to_owned();
    blocked.source_kind = CandidateSourceKind::YoutubeVideoSearch;
    blocked.channel = Some("Random Uploads".to_owned());

    let mut official = cand("Song", "Artist Official", None, Some(180));
    official.key = "safe-official".to_owned();
    official.source_kind = CandidateSourceKind::YoutubeVideoSearch;
    official.channel = Some("Artist Official".to_owned());
    official.preflighted = true;
    official.has_audio_format = Some(true);

    let blocked_score = score_candidate_breakdown(&i, &blocked);
    let official_score = score_candidate_breakdown(&i, &official);
    assert!(blocked_score.accept_blocked);
    assert!(blocked_score.total > official_score.total);

    match best_outcome(&i, &[blocked, official], &MatchConfig::default()) {
        MatchOutcome::Matched { key, .. } => assert_eq!(key, "safe-official"),
        other => panic!("expected safe official match, got {other:?}"),
    }
}

#[test]
fn failed_metadata_preflight_never_auto_accepts_even_when_user_videos_are_allowed() {
    let i = input("Song", &["Artist"], Some("Album"), Some(180));
    let mut video = cand(
        "Artist - Song [OFFICIAL MUSIC VIDEO]",
        "Artist",
        Some("Album"),
        Some(180),
    );
    video.source_kind = CandidateSourceKind::YoutubeVideoSearch;
    video.channel = Some("Artist".to_owned());
    video
        .preflight_reason_codes
        .push("metadata_preflight_failed".to_owned());
    let cfg = MatchConfig {
        allow_user_videos: true,
        ..MatchConfig::default()
    };

    let breakdown = score_candidate_breakdown_with_config(&i, &video, &cfg);
    assert!(breakdown.accept_blocked);
    assert!(
        breakdown
            .reason_codes
            .contains(&"metadata_preflight_failed".to_owned())
    );
    assert!(!matches!(
        best_outcome(&i, &[video], &cfg),
        MatchOutcome::Matched { .. }
    ));
}

#[test]
fn unverified_or_spoofed_title_credit_does_not_replace_channel_artist() {
    let i = input("Marigold", &["Aimyon"], None, Some(306));
    let user_video_config = MatchConfig {
        allow_user_videos: true,
        ..MatchConfig::default()
    };

    let mut unverified = cand(
        "Aimyon - Marigold [OFFICIAL MUSIC VIDEO]",
        "ファン投稿",
        None,
        Some(322),
    );
    unverified.source_kind = CandidateSourceKind::YoutubeVideoSearch;
    unverified.channel = Some("ファン投稿".to_owned());
    unverified.preflighted = true;
    unverified.channel_verified = Some(false);
    unverified.has_audio_format = Some(true);

    let unverified_score =
        score_candidate_breakdown_with_config(&i, &unverified, &user_video_config);
    assert!(unverified_score.artist < 0.5);
    assert!(
        !unverified_score
            .reason_codes
            .contains(&"corroborated_title_artist_credit".to_owned())
    );
    assert!(!matches!(
        best_outcome(&i, &[unverified], &user_video_config),
        MatchOutcome::Matched { .. }
    ));

    let mut spoof = cand(
        "Aimyon Fan Channel - Marigold [OFFICIAL MUSIC VIDEO]",
        "ファン投稿",
        None,
        Some(322),
    );
    spoof.source_kind = CandidateSourceKind::YoutubeVideoSearch;
    spoof.channel = Some("ファン投稿".to_owned());
    spoof.preflighted = true;
    spoof.channel_verified = Some(true);
    spoof.channel_id = Some("verified-fan-channel".to_owned());
    spoof.has_audio_format = Some(true);

    let spoof_score = score_candidate_breakdown_with_config(&i, &spoof, &user_video_config);
    assert!(spoof_score.artist < 0.5);
    assert!(
        !spoof_score
            .reason_codes
            .contains(&"corroborated_title_artist_credit".to_owned())
    );
    assert!(!matches!(
        best_outcome(&i, &[spoof], &user_video_config),
        MatchOutcome::Matched { .. }
    ));
}

#[test]
fn low_audio_ceiling_stays_review_only_and_reason_codes_are_unique() {
    let i = input("Song", &["Artist"], Some("Album"), Some(180));
    let mut video = cand("Song (Official Audio)", "Artist", Some("Album"), Some(180));
    video.source_kind = CandidateSourceKind::YoutubeVideoSearch;
    video.channel = Some("Artist".to_owned());
    video.preflighted = true;
    video.has_audio_format = Some(true);
    video.max_audio_bitrate_kbps = Some(32.0);
    video.preflight_reason_codes = vec![
        "metadata_preflight".to_owned(),
        "low_audio_ceiling".to_owned(),
        "low_audio_ceiling".to_owned(),
    ];

    match best_outcome(&i, &[video], &MatchConfig::default()) {
        MatchOutcome::Ambiguous { candidates } => {
            let score = candidates[0].score_breakdown.as_ref().unwrap();
            assert!(score.accept_blocked);
            assert_eq!(
                score
                    .reason_codes
                    .iter()
                    .filter(|reason| reason.as_str() == "low_audio_ceiling")
                    .count(),
                1
            );
        }
        other => panic!("expected low-quality official upload to need review, got {other:?}"),
    }
}

#[test]
fn adversarial_version_matrix_never_silently_auto_accepts_plain_source() {
    let i = input("Song", &["Artist"], Some("Album"), Some(180));
    let unsafe_versions = [
        "Song (Instrumental)",
        "Song (Karaoke)",
        "Song (Backing Track)",
        "Song (Vocal Removed)",
        "Song (Cover)",
        "Song (AI Cover)",
        "Song (Live)",
        "Song (Acoustic)",
        "Song (Demo)",
        "Song (Rehearsal)",
        "Song (Remix)",
        "Song (Radio Edit)",
        "Song (Extended Mix)",
        "Song (Sped Up)",
        "Song (Slowed)",
        "Song (Slowed + Reverb)",
        "Song (Nightcore)",
        "Song (8D Audio)",
        "Song (Bass Boosted)",
        "Song (Lofi)",
        "Song (2011 Remaster)",
        "Song (Taylor's Version)",
        "Song (Japanese Version)",
    ];

    for title in unsafe_versions {
        let outcome = best_outcome(
            &i,
            &[cand(title, "Artist", Some("Album"), Some(180))],
            &MatchConfig::default(),
        );
        assert!(
            !matches!(outcome, MatchOutcome::Matched { .. }),
            "plain source unexpectedly auto-accepted {title}: {outcome:?}"
        );
    }
}

#[test]
fn requested_version_matrix_requires_the_same_version_marker() {
    for source_title in [
        "Song (Instrumental)",
        "Song (Live)",
        "Song (Acoustic)",
        "Song (Remix)",
        "Song (Radio Edit)",
        "Song (2011 Remaster)",
        "Song (Taylor's Version)",
    ] {
        let source = input(source_title, &["Artist"], Some("Album"), Some(180));
        let plain = cand("Song", "Artist", Some("Album"), Some(180));
        assert!(
            !matches!(
                best_outcome(&source, &[plain], &MatchConfig::default()),
                MatchOutcome::Matched { .. }
            ),
            "requested version {source_title} unexpectedly accepted a plain candidate"
        );

        let same = cand(source_title, "Artist", Some("Album"), Some(180));
        assert!(
            matches!(
                best_outcome(&source, &[same], &MatchConfig::default()),
                MatchOutcome::Matched { .. }
            ),
            "requested version {source_title} did not accept the same marked version"
        );
    }
}

#[test]
fn spotify_query_plan_uses_isrc_first_then_fielded_fallbacks() {
    let mut i = input("Song (feat. Guest)", &["Artist"], Some("Album"), Some(180));
    i.isrc = Some("USRC17607839".to_owned());
    i.album_release_date = Some("2023-09-22".to_owned());

    assert_eq!(
        spotify_query_plan(&i),
        vec![
            "isrc:USRC17607839".to_owned(),
            "track:\"song\" artist:\"Artist\" album:\"Album\"".to_owned(),
            "track:\"song\" year:2023 artist:\"Artist\"".to_owned(),
            "Artist Song (feat. Guest)".to_owned(),
        ]
    );
}

#[test]
fn multi_artist_containment() {
    let i = input("Duet", &["IU", "Someone Else"], None, None);
    let c = cand("Duet", "IU & Someone Else", None, None);
    assert!(score_candidate(&i, &c) >= 0.75);
}

#[test]
fn classification_bands() {
    let cfg = MatchConfig::default();
    let i = input("ETA", &["NewJeans"], None, Some(151));
    // Accept.
    let out = best_outcome(&i, &[cand("ETA", "NewJeans", None, Some(151))], &cfg);
    match out {
        MatchOutcome::Matched {
            score,
            score_breakdown: Some(score_breakdown),
            ..
        } => assert_eq!(score_breakdown.total, score),
        other => panic!("got {other:?}"),
    }
    // Ambiguous band: same title, artist edit-distance-ish, duration off.
    let out = best_outcome(
        &i,
        &[cand("ETA", "NewJeanz Tribute", None, Some(170))],
        &cfg,
    );
    match out {
        MatchOutcome::Ambiguous { candidates } => {
            assert_eq!(
                candidates[0].score_breakdown.as_ref().unwrap().total,
                candidates[0].score
            );
        }
        other => panic!("got {other:?}"),
    }
    // Nothing close.
    let out = best_outcome(&i, &[cand("Different Song", "Other", None, Some(90))], &cfg);
    assert!(matches!(out, MatchOutcome::NotFound));
    // Empty candidate set.
    assert!(matches!(
        best_outcome(&i, &[], &cfg),
        MatchOutcome::NotFound
    ));
}

/// Degraded (yt-dlp video) results: MV-decorated titles, artist-in-title, and
/// channel names must still land above the accept threshold.
#[test]
fn video_result_shapes_still_match() {
    // "IU 'Celebrity' M/V" on the official channel, duration off by MV extras.
    let i = input("Celebrity", &["IU"], None, Some(195));
    let mv = cand(
        "IU 'Celebrity' M/V",
        "이지금 [IU Official]",
        None,
        Some(215),
    );
    assert!(
        score_candidate(&i, &mv) >= 0.80,
        "MV shape: {}",
        score_candidate(&i, &mv)
    );

    // Topic channel = catalog audio: artist is "<Artist> - Topic".
    let i = input("헤어진 후에", &["Y2K"], None, Some(272));
    let topic = cand("헤어진 후에", "Y2K - Topic", None, Some(273));
    assert!(
        score_candidate(&i, &topic) >= 0.90,
        "topic shape: {}",
        score_candidate(&i, &topic)
    );

    // Lyric-video decoration.
    let i = input("Way Back Home", &["SHAUN"], None, Some(217));
    let lyric = cand(
        "숀 (SHAUN) - 웨이백홈 (Way Back Home) [Lyric Video]",
        "Official dingo",
        None,
        Some(218),
    );
    assert!(
        score_candidate(&i, &lyric) >= 0.60,
        "lyric-video shape at least ambiguous: {}",
        score_candidate(&i, &lyric)
    );

    // Noise phrases never eat real titles: "Video Games" stays itself.
    assert_eq!(normalize_stripped("Video Games"), "video games");
    assert_eq!(normalize_stripped("Celebrity (Official MV)"), "celebrity");
    assert_eq!(normalize_stripped("Celebrity M/V"), "celebrity");
}
