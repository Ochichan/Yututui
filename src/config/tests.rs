use super::*;
use crate::test_util::env::{with_var, with_vars};

#[test]
fn load_from_preserves_unloadable_config_before_defaulting() {
    let dir = std::env::temp_dir().join(format!("ytm-cfg-load-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    const MARKER: &str = "SAPISID=super-secret-do-not-lose";

    // (1) Oversize file → moved to *.too-large.bak (secret preserved), fresh config written.
    let big = format!(
        "{{\"cookie\":\"{MARKER}\",\"pad\":\"{}\"}}",
        "x".repeat(1024 * 1024)
    );
    std::fs::write(&path, &big).unwrap();
    let recovered = Config::load_from(&path);
    assert!(
        !recovered.beginner_mode,
        "recovering an existing oversized config must not look like a fresh install"
    );
    let too_large = path.with_extension("too-large.bak");
    assert!(
        too_large.exists(),
        "oversize config must be set aside, not clobbered"
    );
    assert!(
        std::fs::read_to_string(&too_large)
            .unwrap()
            .contains(MARKER),
        "the original secret is still recoverable in the backup",
    );
    assert!(path.exists(), "a fresh config is written in place");
    let _ = std::fs::remove_file(&too_large);

    // (2) Invalid UTF-8 → moved to *.corrupt.bak, original bytes preserved.
    std::fs::write(&path, [0xff, 0xfe, 0xfd, 0xfc]).unwrap();
    let recovered = Config::load_from(&path);
    assert!(
        !recovered.beginner_mode,
        "recovering an existing corrupt config must not opt into onboarding"
    );
    let corrupt = path.with_extension("corrupt.bak");
    assert!(corrupt.exists(), "invalid-UTF-8 config must be preserved");
    assert_eq!(
        std::fs::read(&corrupt).unwrap(),
        vec![0xff, 0xfe, 0xfd, 0xfc]
    );
    let _ = std::fs::remove_file(&corrupt);

    // (3) First run (missing) → defaults written, no backup created.
    std::fs::remove_file(&path).unwrap();
    let fresh = recovery::load_from_path_with_legacy(&path, None);
    assert!(fresh.beginner_mode);
    assert_eq!(fresh.beginner_tutorial, BeginnerTutorialProgress::start());
    assert!(path.exists());
    let installed: Config = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(installed.beginner_mode);
    assert_eq!(installed.beginner_tutorial, fresh.beginner_tutorial);
    assert!(!path.with_extension("too-large.bak").exists());
    assert!(!path.with_extension("corrupt.bak").exists());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn beginner_mode_is_opt_in_only_for_genuinely_fresh_profiles() {
    let defaults = Config::default();
    assert!(!defaults.beginner_mode);
    assert_eq!(
        defaults.beginner_tutorial,
        BeginnerTutorialProgress::start()
    );

    for marker in [None, Some(true), Some(false)] {
        let mut value = serde_json::json!({"volume": 42});
        if let Some(seen) = marker {
            value["search_onboarding_seen"] = serde_json::json!(seen);
        }
        let legacy: Config = serde_json::from_value(value).unwrap();
        assert!(
            !legacy.beginner_mode,
            "an existing config must stay off for legacy marker {marker:?}"
        );
        let rewritten = serde_json::to_value(&legacy).unwrap();
        assert!(rewritten.get("search_onboarding_seen").is_none());
    }

    assert!(config_for_missing_profile(None).beginner_mode);

    let dir = std::env::temp_dir().join(format!(
        "ytm-existing-legacy-beginner-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let legacy_path = dir.join("config.json");
    fs::write(&legacy_path, "{}").unwrap();
    assert!(
        !config_for_missing_profile(Some(&legacy_path)).beginner_mode,
        "a present legacy profile keeps onboarding off"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn beginner_progress_round_trips_unknown_future_step_without_resetting_it() {
    let original = Config {
        beginner_mode: true,
        beginner_tutorial: BeginnerTutorialProgress {
            content_version: BEGINNER_TUTORIAL_VERSION + 1,
            next_step: "future_spatial_mixer".to_owned(),
        },
        ..Config::default()
    };
    let json = serde_json::to_string(&original).unwrap();
    let decoded: Config = serde_json::from_str(&json).unwrap();
    assert!(decoded.beginner_mode);
    assert_eq!(decoded.beginner_tutorial, original.beginner_tutorial);

    let partial: Config = serde_json::from_str(
        r#"{"beginner_mode":true,"beginner_tutorial":{"next_step":"library"}}"#,
    )
    .unwrap();
    assert_eq!(
        partial.beginner_tutorial.content_version,
        BEGINNER_TUTORIAL_VERSION
    );
    assert_eq!(partial.beginner_tutorial.next_step, "library");
}

#[test]
fn gemini_key_env_overrides_config() {
    let cfg = Config {
        gemini_api_key: Some("from_config".to_owned()),
        ..Config::default()
    };
    with_var("GEMINI_API_KEY", Some("  from_env  "), || {
        assert_eq!(cfg.effective_gemini_api_key().as_deref(), Some("from_env"));
    });
    // Empty/whitespace key reads as unset.
    let blank = Config {
        gemini_api_key: Some("   ".to_owned()),
        ..Config::default()
    };
    with_var("GEMINI_API_KEY", None, || {
        assert_eq!(
            cfg.effective_gemini_api_key().as_deref(),
            Some("from_config")
        );
        assert_eq!(blank.effective_gemini_api_key(), None);
    });
}

#[test]
fn album_art_quality_defaults_to_legacy_high_and_cycles() {
    let legacy: Config = serde_json::from_str("{}").unwrap();
    assert_eq!(legacy.album_art_quality, AlbumArtQuality::High);
    assert_eq!(
        AlbumArtQuality::Standard.cycled(true),
        AlbumArtQuality::High
    );
    assert_eq!(
        AlbumArtQuality::High.cycled(true),
        AlbumArtQuality::Original
    );
    assert_eq!(
        AlbumArtQuality::Original.cycled(true),
        AlbumArtQuality::Standard
    );
    assert_eq!(
        AlbumArtQuality::Standard.cycled(false),
        AlbumArtQuality::Original
    );
    assert_eq!(
        serde_json::to_string(&AlbumArtQuality::Original).unwrap(),
        "\"original\""
    );
}

#[test]
fn tools_config_defaults_and_overrides() {
    // A config written before the tools section existed forward-migrates to the
    // managed-on / nightly defaults.
    let back: Config = serde_json::from_str("{}").unwrap();
    assert!(back.tools.managed_enabled());
    assert_eq!(back.tools.channel(), crate::tools::YtdlpChannel::Nightly);
    assert_eq!(back.tools.mpv_program(), "mpv");

    let off = ToolsConfig {
        ytdlp_managed: Some(false),
        ..Default::default()
    };
    assert!(!off.managed_enabled());

    let pinned = ToolsConfig {
        ytdlp_path: Some(PathBuf::from("/pin/yt-dlp")),
        mpv_path: Some(PathBuf::from("/pin/mpv")),
        ..Default::default()
    };
    with_vars(&[("YTM_YTDLP", None), ("YTM_MPV", None)], || {
        assert_eq!(pinned.ytdlp_override(), Some(PathBuf::from("/pin/yt-dlp")));
        assert_eq!(pinned.mpv_program(), "/pin/mpv");
    });

    // Env vars beat the config paths.
    with_vars(
        &[
            ("YTM_YTDLP", Some("/env/yt-dlp")),
            ("YTM_MPV", Some("/env/mpv")),
        ],
        || {
            assert_eq!(pinned.ytdlp_override(), Some(PathBuf::from("/env/yt-dlp")));
            assert_eq!(pinned.mpv_program(), "/env/mpv");
        },
    );
}

#[test]
fn animations_off_by_default_and_active_logic() {
    let a = AnimationsConfig::default();
    assert!(!a.master);
    assert!(!a.any_effect());
    assert!(!a.active());

    // An effect on but master off → inactive (global kill-switch wins).
    let effect_only = AnimationsConfig {
        rain: true,
        ..Default::default()
    };
    assert!(effect_only.any_effect());
    assert!(!effect_only.active());

    // The UI-wide effects count as effects too — master + only `caret` (or `toast`)
    // must wake the clock, or the new toggles would silently never run.
    let ui_only = AnimationsConfig {
        master: true,
        caret: true,
        ..Default::default()
    };
    assert!(ui_only.any_effect());
    assert!(ui_only.active());
    let toast_only = AnimationsConfig {
        master: true,
        toast: true,
        ..Default::default()
    };
    assert!(toast_only.active());

    // Master on but no effect → still inactive (nothing to draw).
    let master_only = AnimationsConfig {
        master: true,
        ..Default::default()
    };
    assert!(!master_only.active());

    // Master + an effect → active.
    let on = AnimationsConfig {
        master: true,
        donut: true,
        ..Default::default()
    };
    assert!(on.active());

    // A missing "animations" key forward-migrates to all-off.
    let back: Config = serde_json::from_str("{}").unwrap();
    assert!(!back.animations.active());
}

#[test]
fn normalize_user_dir_trims_and_expands_tilde() {
    // Whitespace-only / empty → unset (falls through to the default), not a spaces-named dir.
    assert_eq!(normalize_user_dir("   "), None);
    assert_eq!(normalize_user_dir(""), None);
    // Surrounding whitespace trimmed.
    assert_eq!(
        normalize_user_dir("  /tmp/x  "),
        Some(PathBuf::from("/tmp/x"))
    );
    // Leading ~ / ~/ expands to home (was a literal `~` dir before).
    if let Some(base) = directories::BaseDirs::new() {
        let home = base.home_dir();
        assert_eq!(normalize_user_dir("~"), Some(home.to_path_buf()));
        assert_eq!(
            normalize_user_dir("~/Music/ytt"),
            Some(home.join("Music/ytt"))
        );
    }
    // A bare relative or absolute path is kept as-is.
    assert_eq!(
        normalize_user_dir("relative/dir"),
        Some(PathBuf::from("relative/dir"))
    );
}

#[test]
fn env_overrides_download_dir() {
    with_var("YTM_DOWNLOAD_DIR", Some("/tmp/ytm-dl-test"), || {
        assert_eq!(
            Config::default().effective_download_dir(),
            PathBuf::from("/tmp/ytm-dl-test")
        );
    });
}

#[test]
fn download_concurrency_defaults_clamps_and_honors_env() {
    let configured = |download_concurrency| {
        Config {
            download_concurrency,
            ..Config::default()
        }
        .effective_download_concurrency()
    };

    with_var("YTM_DOWNLOAD_CONCURRENCY", None, || {
        assert_eq!(configured(None), DOWNLOAD_CONCURRENCY_DEFAULT);
        assert_eq!(configured(Some(99)), DOWNLOAD_CONCURRENCY_MAX);
        assert_eq!(configured(Some(0)), DOWNLOAD_CONCURRENCY_MIN);
    });
    with_var("YTM_DOWNLOAD_CONCURRENCY", Some("99"), || {
        assert_eq!(configured(None), DOWNLOAD_CONCURRENCY_MAX);
    });
    with_var("YTM_DOWNLOAD_CONCURRENCY", Some("not-a-number"), || {
        assert_eq!(configured(Some(1)), 1);
    });
}

#[test]
fn imports_old_download_directory() {
    let dir = std::env::temp_dir().join(format!("ytm-old-dl-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let p = dir.join("config.json");
    fs::write(&p, r#"{"downloadDirectory":"/music/dl"}"#).unwrap();
    let mut cfg = Config::default();
    import_old_from(&p, &mut cfg);
    assert_eq!(cfg.download_dir, Some(PathBuf::from("/music/dl")));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn imports_old_volume_and_cookie() {
    let dir = std::env::temp_dir().join(format!("ytm-old-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let p = dir.join("config.json");
    fs::write(
        &p,
        r#"{"volume":42,"youtubeMusic":{"cookie":"SID=fromold"}}"#,
    )
    .unwrap();
    let mut cfg = Config::default();
    import_old_from(&p, &mut cfg);
    assert_eq!(cfg.volume, 42);
    assert_eq!(cfg.cookie.as_deref(), Some("SID=fromold"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn peek_saved_language_never_writes_and_mirrors_effective_language() {
    let dir = std::env::temp_dir().join(format!("ytm-lang-peek-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.json");
    let peek = storage::peek_saved_language_at;

    // Missing file → English, and the peek must not create it.
    assert_eq!(peek(&path), Language::English);
    assert!(!path.exists(), "a peek must never write a config file");

    // Saved Korean → Korean.
    std::fs::write(&path, r#"{"language":"korean"}"#).unwrap();
    assert_eq!(peek(&path), Language::Korean);

    // Retro mode forces English, mirroring `Config::effective_language`.
    std::fs::write(&path, r#"{"language":"korean","retro_mode":true}"#).unwrap();
    assert_eq!(peek(&path), Language::English);

    // Corrupt JSON and oversize files degrade to English without touching the file
    // (unlike `Config::load`, which would set the file aside and rewrite it).
    std::fs::write(&path, "{not json").unwrap();
    assert_eq!(peek(&path), Language::English);
    std::fs::write(&path, "x".repeat(2 * 1024 * 1024)).unwrap();
    assert_eq!(peek(&path), Language::English);
    assert_eq!(std::fs::read(&path).unwrap().len(), 2 * 1024 * 1024);

    let _ = std::fs::remove_dir_all(&dir);
}
