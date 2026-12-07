use super::*;
use crate::search_source::SearchSource;

/// A neutral draft the value/apply tests can tweak one field at a time.
fn base_draft() -> SettingsDraft {
    SettingsDraft {
        beginner_mode: false,
        restart_beginner_tutorial: false,
        cookies_file: String::new(),
        download_dir: String::new(),
        local_include_download_dir: true,
        local_music_root: String::new(),
        local_music_root_recursive: true,
        search: SearchConfig::default(),
        mouse: true,
        album_art: false,
        album_art_quality: crate::config::AlbumArtQuality::High,
        player_bar_position: crate::config::PlayerBarPosition::Bottom,
        autoplay_on_start: false,
        enqueue_next: false,
        update_check_enabled: true,
        atlas: crate::config::AtlasConfig::default(),
        speed: 1.0,
        seek_seconds: 10.0,
        local_crossfade: crate::crossfade::LocalCrossfade::Off,
        big_text: false,
        big_text_percent: 150,
        mouse_wheel_volume: true,
        gapless: true,
        media_controls: true,
        auto_continue_videos: false,
        skip_non_music: false,
        video_layout: crate::config::VideoOverlay::Compact,
        audio_backend: crate::config::AudioBackend::Mpv,
        audio_mpv_output: String::new(),
        audio_mpv_device: String::new(),
        long_form_seek_optimization: LongFormSeekOptimization::Off,
        audio_mpv_cache_forward: MPV_CACHE_FORWARD_DEFAULT.to_owned(),
        audio_mpv_cache_back: MPV_CACHE_BACK_DEFAULT.to_owned(),
        autoplay_streaming: false,
        curating_mode: CuratingMode::DjGem,
        streaming_mode: StreamingMode::Balanced,
        eq_preset: EqPreset::Flat,
        eq_bands: EqPreset::Flat.gains(),
        normalize: false,
        gemini_model: GeminiModel::default(),
        gemini_api_key: String::new(),
        ai_enabled: true,
        romanized_titles: false,
        dj_gem_language: crate::i18n::DjGemLanguage::Auto,
        theme: ThemeConfig::default(),
        retro_mode: false,
        language: Language::English,
        animations: AnimationsConfig::default(),
        lastfm_enabled: true,
        lastfm_love_sync: true,
        lastfm_session_key: String::new(),
        lastfm_username: String::new(),
        listenbrainz_enabled: true,
        listenbrainz_token: String::new(),
        scrobble_local_files: true,
        spotify_client_id: String::new(),
        spotify_redirect_port: String::new(),
        spotify_import_mode: SpotifyImportMode::FastPlaylist,
        spotify_connected: false,
        spotify_stale: false,
        spotify_username: String::new(),
        recording_mode: crate::recorder::RecordingMode::Nothing,
        recording_min_seconds: 30,
        recording_max_seconds: 900,
        recording_dir: String::new(),
        recording_past_tracks: 10,
        recording_notify: true,
    }
}

/// A `SettingsState` on the given tab for partition tests.
fn state_on(tab: SettingsTab, radio_mode: bool, retro: bool) -> SettingsState {
    let mut draft = base_draft();
    draft.retro_mode = retro;
    SettingsState {
        tab,
        row: 0,
        draft,
        editing_text: false,
        text_cursor: TextCursor::default(),
        color_picker: None,
        secret_restore: None,
        keymap: KeyMap::default(),
        mousemap: MouseMap::default(),
        capturing: None,
        spotify_import_mode_dropdown: None,
        personal_data_export: PersonalDataExportStatus::default(),
        radio_mode,
    }
}

#[test]
fn ai_sections_partition_under_retro() {
    let _guard = crate::i18n::lock_for_test();
    for retro in [false, true] {
        let st = state_on(SettingsTab::Ai, false, retro);
        let sum: usize = st.sections().iter().map(|(_, n)| n).sum();
        assert_eq!(sum, st.fields().len(), "retro={retro}");
    }
}

#[test]
fn accounts_tab_sections_partition_its_fields() {
    let _guard = crate::i18n::lock_for_test();
    let f = SettingsTab::Accounts.fields();
    let sections = SettingsTab::Accounts.sections();
    // Section counts must partition the field list exactly (the view walks them in lockstep).
    assert_eq!(sections.iter().map(|(_, n)| n).sum::<usize>(), f.len());
    assert_eq!(f[0], Field::LastfmEnabled);
    assert_eq!(Field::LastfmConnect.kind(), FieldKind::Button);
    assert_eq!(Field::ListenBrainzToken.kind(), FieldKind::Text);
    assert!(Field::ListenBrainzToken.is_secret());
    // The connect row doubles as the status line: it must reflect the session state.
    let mut d = base_draft();
    assert!(d.value_display(Field::LastfmConnect).contains('↵'));
    d.lastfm_session_key = "sk".to_owned();
    d.lastfm_username = "listener".to_owned();
    assert!(d.value_display(Field::LastfmConnect).contains("listener"));
}

#[test]
fn apply_to_persists_every_settings_field() {
    let mut bands = EqPreset::Flat.gains();
    bands[2] = 4.0;
    let mut theme = ThemeConfig::default();
    theme.set_preset(crate::theme::ThemePreset::HighContrast);
    theme
        .set_override(ThemeRole::BorderPrimary, "#123456")
        .unwrap();

    let draft = SettingsDraft {
        beginner_mode: true,
        restart_beginner_tutorial: true,
        cookies_file: "/tmp/cookies.txt".to_owned(),
        download_dir: "/tmp/downloads".to_owned(),
        local_include_download_dir: false,
        local_music_root: "/Users/listener/Music".to_owned(),
        local_music_root_recursive: false,
        search: SearchConfig {
            source: SearchSource::SoundCloud,
            streaming_source: SearchSource::All,
            jamendo_client_id: Some("jam-id".to_owned()),
            ..SearchConfig::default()
        },
        mouse: false,
        album_art: true,
        album_art_quality: crate::config::AlbumArtQuality::Original,
        player_bar_position: crate::config::PlayerBarPosition::Top,
        autoplay_on_start: true,
        enqueue_next: true,
        update_check_enabled: false,
        atlas: crate::config::AtlasConfig::default(),
        speed: 1.7,
        seek_seconds: 25.0,
        local_crossfade: crate::crossfade::LocalCrossfade::from_tenths(18),
        big_text: false,
        big_text_percent: 150,
        mouse_wheel_volume: false,
        gapless: false,
        media_controls: false,
        auto_continue_videos: true,
        skip_non_music: true,
        video_layout: crate::config::VideoOverlay::Fullscreen,
        audio_backend: crate::config::AudioBackend::Mpv,
        audio_mpv_output: "pipewire".to_owned(),
        audio_mpv_device: "alsa/default".to_owned(),
        long_form_seek_optimization: LongFormSeekOptimization::On,
        audio_mpv_cache_forward: "64MiB".to_owned(),
        audio_mpv_cache_back: "16MiB".to_owned(),
        autoplay_streaming: true,
        curating_mode: CuratingMode::YtNative,
        streaming_mode: StreamingMode::Discovery,
        eq_preset: EqPreset::Custom,
        eq_bands: bands,
        normalize: true,
        gemini_model: GeminiModel::Latest,
        gemini_api_key: "  AIzaPersist  ".to_owned(),
        ai_enabled: false,
        romanized_titles: true,
        dj_gem_language: crate::i18n::DjGemLanguage::Japanese,
        theme,
        retro_mode: false,
        language: Language::Korean,
        animations: AnimationsConfig {
            master: true,
            border: true,
            fps: 45,
            pause_unfocused: false,
            ..Default::default()
        },
        lastfm_enabled: false,
        lastfm_love_sync: false,
        lastfm_session_key: "sk-abc".to_owned(),
        lastfm_username: "listener".to_owned(),
        listenbrainz_enabled: true,
        listenbrainz_token: "lb-tok".to_owned(),
        scrobble_local_files: false,
        spotify_client_id: "  spotify-cid  ".to_owned(),
        spotify_redirect_port: "9333".to_owned(),
        spotify_import_mode: crate::config::SpotifyImportMode::StrictPlaylist,
        spotify_connected: true,
        spotify_stale: false,
        spotify_username: "listener".to_owned(),
        recording_mode: crate::recorder::RecordingMode::Decide,
        recording_min_seconds: 20,
        recording_max_seconds: 1200,
        recording_dir: "/tmp/recs".to_owned(),
        recording_past_tracks: 25,
        recording_notify: false,
    };

    let mut cfg = Config::default();
    cfg.beginner_tutorial.next_step = "finish".to_owned();
    draft.apply_to(&mut cfg);
    assert!(cfg.beginner_mode);
    assert_eq!(cfg.beginner_tutorial, BeginnerTutorialProgress::start());
    assert_eq!(cfg.recording.mode, crate::recorder::RecordingMode::Decide);
    assert_eq!(cfg.recording.min_duration_secs, 20);
    assert_eq!(cfg.recording.max_duration_secs, 1200);
    assert_eq!(
        cfg.recording.track_directory,
        Some(PathBuf::from("/tmp/recs"))
    );
    assert_eq!(cfg.recording.past_tracks_count, 25);
    assert!(!cfg.recording.notify);
    assert_eq!(cfg.language, Language::Korean);
    // The raw pick round-trips (not retro-forced here); `Auto` would too.
    assert_eq!(cfg.dj_gem_language, crate::i18n::DjGemLanguage::Japanese);
    assert_eq!(cfg.ai_enabled, Some(false));
    assert_eq!(cfg.romanized_titles, Some(true));
    assert!(cfg.animations.master);
    assert!(cfg.animations.border);
    assert!(!cfg.animations.rain);
    assert_eq!(cfg.animations.fps, 45);
    assert!(!cfg.animations.pause_unfocused);
    assert_eq!(cfg.cookies_file, Some(PathBuf::from("/tmp/cookies.txt")));
    assert_eq!(cfg.download_dir, Some(PathBuf::from("/tmp/downloads")));
    assert!(!cfg.local.include_download_dir());
    assert_eq!(cfg.local.roots.len(), 1);
    assert_eq!(
        cfg.local.roots[0].path,
        PathBuf::from("/Users/listener/Music")
    );
    assert!(cfg.local.roots[0].enabled());
    assert!(!cfg.local.roots[0].recursive());
    assert_eq!(cfg.search.source, SearchSource::SoundCloud);
    assert_eq!(cfg.search.streaming_source, SearchSource::All);
    assert_eq!(cfg.search.jamendo_client_id.as_deref(), Some("jam-id"));
    assert_eq!(cfg.mouse, Some(false));
    assert_eq!(cfg.album_art, Some(true));
    assert_eq!(
        cfg.album_art_quality,
        crate::config::AlbumArtQuality::Original
    );
    assert_eq!(
        cfg.player_bar_position,
        Some(crate::config::PlayerBarPosition::Top)
    );
    assert_eq!(cfg.autoplay_on_start, Some(true));
    assert_eq!(cfg.enqueue_next, Some(true));
    assert!(!cfg.update_check_enabled);
    assert_eq!(cfg.speed, Some(1.7));
    assert_eq!(cfg.seek_seconds, Some(25.0));
    assert_eq!(cfg.local_crossfade_secs, Some(1.8));
    assert_eq!(cfg.mouse_wheel_volume, Some(false));
    assert_eq!(cfg.gapless, Some(false));
    assert_eq!(cfg.media_controls, Some(false));
    assert_eq!(cfg.auto_continue_videos, Some(true));
    assert_eq!(cfg.streaming.skip_non_music, Some(true));
    assert_eq!(cfg.video_layout, crate::config::VideoOverlay::Fullscreen);
    assert_eq!(cfg.audio.backend, crate::config::AudioBackend::Mpv);
    assert_eq!(cfg.audio.mpv.output.as_deref(), Some("pipewire"));
    assert_eq!(cfg.audio.mpv.device.as_deref(), Some("alsa/default"));
    assert_eq!(cfg.audio.mpv.cache_forward, "64MiB");
    assert_eq!(cfg.audio.mpv.cache_back, "16MiB");
    assert_eq!(
        cfg.audio.mpv.long_form_seek_optimization,
        LongFormSeekOptimization::On
    );
    assert_eq!(cfg.autoplay_streaming, Some(true));
    assert_eq!(cfg.streaming.mode, StreamingMode::Discovery);
    // Curating mode = YT Native → the AI rerank flag persists as false.
    assert!(!cfg.streaming.ai.enabled);
    assert_eq!(cfg.scrobble.lastfm.enabled, Some(false));
    assert_eq!(cfg.scrobble.lastfm.love_sync, Some(false));
    assert_eq!(cfg.scrobble.lastfm.session_key.as_deref(), Some("sk-abc"));
    assert_eq!(cfg.scrobble.lastfm.username.as_deref(), Some("listener"));
    assert_eq!(cfg.scrobble.listenbrainz.enabled, Some(true));
    assert_eq!(cfg.scrobble.listenbrainz.token.as_deref(), Some("lb-tok"));
    assert_eq!(cfg.scrobble.local_files, Some(false));
    assert_eq!(cfg.spotify.client_id.as_deref(), Some("spotify-cid"));
    assert_eq!(cfg.spotify.redirect_port, Some(9333));
    assert_eq!(
        cfg.spotify.import_mode,
        crate::config::SpotifyImportMode::StrictPlaylist
    );
    assert_eq!(cfg.eq_preset, EqPreset::Custom);
    assert_eq!(cfg.eq_bands, Some(bands));
    assert_eq!(cfg.normalize, Some(true));
    assert_eq!(cfg.gemini_model, GeminiModel::Latest);
    assert_eq!(cfg.gemini_api_key.as_deref(), Some("AIzaPersist"));
    assert_eq!(cfg.theme.preset, "high_contrast");
    assert_eq!(
        cfg.theme
            .overrides
            .get("border_primary")
            .map(String::as_str),
        Some("#123456")
    );
}

#[test]
fn big_text_toggle_maps_to_the_zoom_level() {
    // ON with no prior zoom: enables the mode-preferred level.
    let mut draft = base_draft();
    draft.big_text = true;
    draft.big_text_percent = 200;
    let mut cfg = Config::default();
    draft.apply_to(&mut cfg);
    assert_eq!(cfg.text_zoom, Some(200));

    // ON with a custom wheel-set level already in the config: keeps it.
    let mut cfg = Config {
        text_zoom: Some(250),
        ..Config::default()
    };
    draft.apply_to(&mut cfg);
    assert_eq!(cfg.text_zoom, Some(250));

    // OFF always returns to normal size.
    draft.big_text = false;
    draft.apply_to(&mut cfg);
    assert_eq!(cfg.text_zoom, Some(100));
}

#[test]
fn value_display_covers_every_field_of_every_tab() {
    // The display split routes each Field to a per-section helper that ends in
    // `unreachable!` — a misrouted variant would panic at settings render time.
    // Walk every tab's full field list so routing drift fails here, not in the TUI.
    let draft = base_draft();
    for tab in SettingsTab::ALL {
        for field in tab.fields() {
            let _ = draft.value_display(field);
        }
    }
}
