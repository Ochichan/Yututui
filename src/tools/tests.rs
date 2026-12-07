use super::*;

#[test]
fn extraction_failure_classification() {
    // What the reducer actually sees (ipc.rs wraps mpv's file_error).
    assert!(looks_like_extraction_failure(
        "mpv could not play this track (unrecognized file format)"
    ));
    assert!(looks_like_extraction_failure(
        "Failed to recognize file format."
    ));
    // Network/HTTP/permission failures must NOT trigger a yt-dlp update.
    assert!(!looks_like_extraction_failure(
        "mpv could not play this track (HTTP error 403 Forbidden)"
    ));
    assert!(!looks_like_extraction_failure(
        "mpv could not play this track"
    ));
    assert!(!looks_like_extraction_failure("connection refused"));
}

#[test]
fn ytdlp_failure_detail_formats_class_and_last_line() {
    let detail =
        ytdlp_failure_detail(b"WARNING: ignored\nERROR: HTTP Error 429: Too Many Requests\n");
    assert_eq!(
        detail,
        " (rate-limited by YouTube; ERROR: HTTP Error 429: Too Many Requests)"
    );

    assert_eq!(
        ytdlp_failure_detail(b"ERROR: completely new failure\n"),
        " (ERROR: completely new failure)"
    );
    assert_eq!(
        ytdlp_failure_detail(b"ERROR: Sign in to confirm you're not a bot\n"),
        " (YouTube bot check \u{2014} sign-in cookies may be needed; ERROR: Sign in to confirm you're not a bot)"
    );
    assert_eq!(ytdlp_failure_detail(b"\n \n"), "");

    let long = format!("ERROR: {}", "x".repeat(250));
    let detail = ytdlp_failure_detail(long.as_bytes());
    assert_eq!(detail.len(), " (".len() + 200 + ")".len());
}

#[test]
fn channel_defaults_and_repos() {
    assert_eq!(YtdlpChannel::default(), YtdlpChannel::Nightly);
    assert_eq!(YtdlpChannel::Nightly.repo(), "yt-dlp/yt-dlp-nightly-builds");
    assert_eq!(YtdlpChannel::Stable.repo(), "yt-dlp/yt-dlp");
    assert!(YtdlpChannel::Nightly.check_ttl() < YtdlpChannel::Stable.check_ttl());
}

#[test]
fn js_runtime_args_are_consistent_for_direct_ytdlp_and_mpv_hook() {
    assert_eq!(js_runtimes_flag_for(Some(JsRuntime::Deno)), None);
    assert_eq!(
        ytdlp_js_runtime_args_for(Some(JsRuntime::Node), true),
        Some(["--js-runtimes", "node"])
    );
    assert_eq!(
        ytdlp_js_runtime_args_for(Some(JsRuntime::Bun), true),
        Some(["--js-runtimes", "bun"])
    );
    assert_eq!(
        ytdlp_js_runtime_args_for(Some(JsRuntime::QuickJs), true),
        Some(["--js-runtimes", "quickjs"])
    );
    assert_eq!(ytdlp_js_runtime_args_for(None, true), None);
    assert_eq!(
        mpv_ytdl_js_runtime_arg_for(Some(JsRuntime::Node), true).as_deref(),
        Some("--ytdl-raw-options-append=js-runtimes=node")
    );
    assert_eq!(
        mpv_ytdl_js_runtime_arg_for(Some(JsRuntime::Deno), true),
        None
    );
}

#[test]
fn js_runtime_support_enforces_current_yt_dlp_bounds() {
    assert_eq!(
        js_runtime_support(JsRuntime::Deno, Some("2.2.9"), ""),
        (false, Some("requires deno >= 2.3.0"))
    );
    assert_eq!(
        js_runtime_support(JsRuntime::Deno, Some("2.3.0"), ""),
        (true, None)
    );
    assert_eq!(
        js_runtime_support(JsRuntime::Node, Some("20.19.4"), ""),
        (false, Some("requires node >= 22.0.0"))
    );
    assert_eq!(
        js_runtime_support(JsRuntime::Node, Some("22.0.0"), ""),
        (true, None)
    );
    assert_eq!(
        js_runtime_support(JsRuntime::Bun, Some("1.2.10"), ""),
        (false, Some("requires bun >= 1.2.11"))
    );
    assert_eq!(
        js_runtime_support(JsRuntime::Bun, Some("1.2.11"), ""),
        (true, None)
    );
    assert_eq!(
        js_runtime_support(JsRuntime::Bun, Some("1.3.15"), ""),
        (false, Some("requires bun <= 1.3.14"))
    );
    assert_eq!(
        js_runtime_support(JsRuntime::QuickJs, Some("2023.12.8"), ""),
        (false, Some("requires quickjs >= 2023.12.9"))
    );
    assert_eq!(
        js_runtime_support(JsRuntime::QuickJs, Some("2023.12.9"), ""),
        (true, None)
    );
    assert_eq!(
        js_runtime_support(JsRuntime::QuickJs, None, "quickjs-ng 0.10.0"),
        (true, None)
    );
}

#[cfg(unix)]
mod selection {
    use super::super::*;

    /// Point the probe cache at a per-process temp dir exactly once — these tests
    /// must never write into the user's real `<data>/tools/ytdlp.json`. Shared by
    /// all selection tests (entries are keyed by absolute path, so no conflicts).
    fn isolate_tools_dir() {
        static ONCE: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        ONCE.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("ytt-tools-state-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            crate::test_util::env::set_var("YTM_TOOLS_DIR", &dir);
        });
    }

    /// A fake yt-dlp that prints `version` for `--version` (same trick as the
    /// resolver's tests).
    fn write_fake_ytdlp(dir: &std::path::Path, name: &str, version: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\necho '{version}'\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn tmp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ytt-tools-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn newest_wins_between_managed_and_system() {
        isolate_tools_dir();
        let dir = tmp_dir("newest");
        let managed = write_fake_ytdlp(&dir, "managed", "2026.07.01");
        let system = write_fake_ytdlp(&dir, "system", "2025.04.30");

        let sel = select_candidates(Some(managed.clone()), Some(system.clone()))
            .await
            .unwrap();
        assert_eq!(sel.source, YtdlpSource::Managed);
        assert_eq!(sel.path, managed);
        assert_eq!(sel.version.as_deref(), Some("2026.07.01"));

        // System newer (rolling distro / brew) → system wins, no forced managed.
        let newer_system = write_fake_ytdlp(&dir, "system2", "2027.01.01");
        let sel = select_candidates(Some(managed), Some(newer_system.clone()))
            .await
            .unwrap();
        assert_eq!(sel.source, YtdlpSource::System);
        assert_eq!(sel.path, newer_system);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn broken_candidate_drops_out() {
        isolate_tools_dir();
        use std::os::unix::fs::PermissionsExt;
        let dir = tmp_dir("broken");
        // A managed binary that can't run (exec format error stand-in: exits 1).
        let broken = dir.join("managed");
        std::fs::write(&broken, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&broken, std::fs::Permissions::from_mode(0o755)).unwrap();
        let system = write_fake_ytdlp(&dir, "system", "2025.04.30");

        let sel = select_candidates(Some(broken), Some(system.clone()))
            .await
            .unwrap();
        assert_eq!(sel.source, YtdlpSource::System, "broken managed is skipped");
        assert_eq!(sel.path, system);

        // Nothing usable at all → no selection.
        assert!(select_candidates(None, None).await.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn override_path_rejects_line_breaks_before_path_lookup() {
        let err =
            normalize_program_override("yt-dlp", PathBuf::from("C:\n\\Users\\zznn\\yt-dlp.exe"))
                .expect_err("newline override must be rejected");
        assert!(err.contains("line break"));

        let err = normalize_program_override("mpv", PathBuf::from("/tmp/mpv\n"))
            .expect_err("newline mpv override must be rejected");
        assert!(err.contains("mpv override"));
    }

    #[test]
    fn override_path_rejects_directories_and_non_executable_files() {
        let dir = tmp_dir("override-bad");
        let file = dir.join("plain-file");
        std::fs::write(&file, "not executable").unwrap();

        let dir_err = normalize_program_override("mpv", dir.clone())
            .expect_err("directory must not be accepted as an executable override");
        assert!(dir_err.contains("not an executable"));

        let file_err = normalize_program_override("yt-dlp", file)
            .expect_err("non-executable file must not be accepted as an override");
        assert!(file_err.contains("not an executable"));

        let _ = std::fs::remove_dir_all(dir);
    }
}
