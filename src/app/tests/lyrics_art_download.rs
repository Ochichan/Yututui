use super::*;

#[test]
fn shift_l_toggles_lyrics_and_fetches_on_open() {
    let mut app = app_playing(3, 0); // playing id0
    let cmds = app.update(Msg::Key(key(KeyCode::Char('L'))));
    assert!(app.lyrics.visible);
    assert!(app.lyrics.loading);
    match cmds.as_slice() {
        [Cmd::Fetch(FetchCmd::Lyrics(request))] => assert_eq!(request.video_id, "id0"),
        _ => panic!("expected a FetchLyrics cmd"),
    }
    // Toggling off issues no fetch.
    let cmds = app.update(Msg::Key(key(KeyCode::Char('L'))));
    assert!(!app.lyrics.visible);
    assert!(cmds.is_empty());
}

#[test]
fn advancing_track_clears_lyrics_and_refetches_when_open() {
    let mut app = app_playing(3, 0);
    app.lyrics.visible = true;
    app.update(Msg::LyricsResult {
        video_id: "id0".to_owned(),
        lines: lyric_lines(),
    });
    assert!(app.lyrics.track.is_some());
    let mut cmds = app.update(Msg::Key(key(KeyCode::Char('.')))); // -> id1
    admit_player_transition(&mut app, &mut cmds);
    assert!(app.lyrics.track.is_none());
    assert!(app.lyrics.loading);
    assert!(
        cmds.iter().any(
            |c| matches!(c, Cmd::Fetch(FetchCmd::Lyrics(request)) if request.video_id == "id1")
        )
    );
}

#[test]
fn artwork_result_for_previous_quality_is_ignored_on_the_same_track() {
    let mut app = app_playing(1, 0);
    app.config.album_art = Some(true);
    app.config.album_art_quality = crate::config::AlbumArtQuality::Original;
    app.art.picker = Some(Picker::halfblocks());
    app.art.loading = true;

    app.update(Msg::ArtworkResult {
        video_id: "id0".to_owned(),
        quality: Some(crate::config::AlbumArtQuality::High),
        image: None,
    });
    assert!(
        app.art.loading,
        "the replacement Original request is still in flight"
    );

    app.update(Msg::ArtworkResult {
        video_id: "id0".to_owned(),
        quality: Some(crate::config::AlbumArtQuality::Original),
        image: None,
    });
    assert!(!app.art.loading);
}

#[test]
fn server_track_uses_exact_actor_backed_art_source_without_a_url() {
    let mut app = App::new(100);
    app.config.album_art = Some(true);
    app.art.picker = Some(Picker::halfblocks());
    let item = crate::open_subsonic::OpenSubsonicItemRef::new(
        crate::open_subsonic::BackendId::new("backend").unwrap(),
        crate::open_subsonic::AccountScopeId::new("account").unwrap(),
        crate::open_subsonic::ItemId::new("song").unwrap(),
    );
    let song = Song::from_source(
        crate::search_source::SearchSource::OpenSubsonic,
        "song",
        "Server song",
        "Server artist",
        "3:00",
        crate::api::PlayableRef::OpenSubsonic {
            item: item.clone(),
            cover_art_id: Some(crate::open_subsonic::CoverArtId::new("cover").unwrap()),
        },
    );

    assert!(matches!(
        app.artwork_source(&song),
        Some(ArtSource::OpenSubsonic {
            item: actual,
            cover_art_id,
            ..
        }) if actual == item && cover_art_id.as_str() == "cover"
    ));
    let encoded = serde_json::to_string(&song).unwrap();
    assert!(!encoded.contains("http://"));
    assert!(!encoded.contains("https://"));
}

#[test]
fn d_ignores_local_tracks() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = App::new(100);
    app.queue.set(
        vec![Song::local_file(PathBuf::from("/tmp/local-track.m4a"))],
        0,
    );
    let cmds = app.update(Msg::Key(key(KeyCode::Char('d'))));
    assert!(cmds.is_empty());
    assert!(app.status.text.contains("Already local"));
}

#[test]
fn download_progress_and_done_update_state() {
    let mut app = app_playing(1, 0);
    app.update(Msg::Download(DownloadMsg::Progress {
        video_id: "id0".to_owned(),
        percent: 42.6,
    }));
    assert_eq!(
        app.downloads.active.get("id0"),
        Some(&DownloadState::Running(43))
    );
    app.update(Msg::Download(DownloadMsg::Done {
        video_id: "id0".to_owned(),
        path: "/tmp/x.m4a".to_owned(),
    }));
    assert_eq!(app.downloads.active.get("id0"), Some(&DownloadState::Done));
    assert!(app.status.text.contains("/tmp/x.m4a"));
    assert_eq!(app.library_ui.downloaded.len(), 1);
    assert_eq!(app.library_ui.downloaded[0].playback_target(), "/tmp/x.m4a");
}

#[test]
fn download_error_marks_failed() {
    let mut app = app_playing(1, 0);
    app.update(Msg::Download(DownloadMsg::Error {
        video_id: "id0".to_owned(),
        error: "boom".to_owned(),
    }));
    assert_eq!(
        app.downloads.active.get("id0"),
        Some(&DownloadState::Failed)
    );
    assert!(app.status.text.contains("boom"));
}

#[test]
fn first_load_with_cookies_resolves_once_without_a_next_track() {
    let mut app = App::new(100);
    app.heal.cookie_check_pending = true;
    app.queue.set(songs(1), 0);
    let song = app.queue.current().cloned();
    let mut cmds = app.load_song(song.clone());
    admit_player_transition(&mut app, &mut cmds);
    assert!(
        resolve_cmd(&cmds, "id0").is_some(),
        "yt-dlp reports rejected cookies only while resolving"
    );
    let mut cmds = app.load_song(song);
    admit_player_transition(&mut app, &mut cmds);
    assert!(resolve_cmd(&cmds, "id0").is_none(), "once per session");
}

#[test]
fn prefetch_cache_lru_caps_without_clearing_everything() {
    let mut app = App::new(100);
    for i in 0..65 {
        app.update(StreamingMsg::Resolved {
            video_id: format!("id{i}"),
            stream_url: format!("https://cdn.example/stream-id{i}"),
            self_heal: false,
        });
    }

    assert_eq!(app.prefetch.resolved.len(), 64);
    assert!(!app.prefetch.resolved.contains_fresh("id0"));
    assert!(app.prefetch.resolved.contains_fresh("id64"));
}
