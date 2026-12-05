use super::*;
#[cfg(target_os = "macos")]
use std::path::PathBuf;

#[cfg(unix)]
fn child_tree_test_root(label: &str) -> std::path::PathBuf {
    let root = std::env::temp_dir().join(format!(
        "ytt-{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).unwrap();
    root
}

#[cfg(unix)]
fn read_fixture_pid(pid_file: &std::path::Path) -> libc::pid_t {
    // Shell redirection creates the file before `echo` writes the pid. Under a busy parallel
    // test run, observing pathname existence therefore does not yet prove the record is
    // complete. Wait for one parseable record rather than turning that tiny publication
    // window into a flaky process-lifetime failure.
    for _ in 0..100 {
        if let Ok(contents) = std::fs::read_to_string(pid_file)
            && let Ok(pid) = contents.trim().parse()
        {
            return pid;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!(
        "pid file should contain a pid: {:?}",
        std::fs::read_to_string(pid_file)
    );
}

#[cfg(unix)]
fn process_is_alive(pid: libc::pid_t) -> bool {
    process_exists_for_test(pid)
}

#[cfg(unix)]
async fn assert_process_exits(pid: libc::pid_t, root: &std::path::Path) {
    for _ in 0..40 {
        if !process_is_alive(pid) {
            let _ = std::fs::remove_dir_all(root);
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let _ = std::fs::remove_dir_all(root);
    panic!("grandchild process {pid} survived child-tree cleanup");
}

#[cfg(unix)]
#[test]
fn unreaped_child_pid_remains_owned_while_its_guardian_finishes() {
    let mut child = StdCommand::new("sleep")
        .arg("30")
        .spawn()
        .expect("spawn direct child fixture");
    let pid = libc::pid_t::try_from(child.id()).expect("child pid fits pid_t");
    assert_eq!(direct_child_exit_without_reap(pid).unwrap(), None);

    child.kill().expect("terminate direct child fixture");
    let mut observed_exit = false;
    for _ in 0..100 {
        if direct_child_exit_without_reap(pid).unwrap().is_some() {
            observed_exit = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(observed_exit, "waitid should observe the exited child");
    assert!(
        process_exists_for_test(pid),
        "WNOWAIT must retain the exited child's pid while its guardian is live"
    );
    assert!(direct_child_exit_without_reap(pid).unwrap().is_some());
    // WNOWAIT must leave ownership with the Child handle rather than consuming its status.
    child.wait().expect("reap direct child fixture");
    assert!(!process_exists_for_test(pid));
}

#[test]
fn sensitive_keys_are_not_inherited() {
    for key in [
        "GEMINI_API_KEY",
        "AWS_SECRET_ACCESS_KEY",
        "NPM_TOKEN",
        "GITHUB_TOKEN",
        "SERVICE_PASSWORD",
    ] {
        assert!(!should_inherit(key, ProcessProfile::YtDlp));
    }
}

#[test]
fn required_runtime_keys_are_inherited() {
    assert!(should_inherit("PATH", ProcessProfile::YtDlp));
    assert!(should_inherit("HOME", ProcessProfile::Media));
    assert!(should_inherit("USER", ProcessProfile::DesktopOpen));
    assert!(should_inherit("USERNAME", ProcessProfile::DesktopOpen));
    assert!(should_inherit("XDG_RUNTIME_DIR", ProcessProfile::Daemon));
    assert!(should_inherit("HTTPS_PROXY", ProcessProfile::YtDlp));
    assert!(should_inherit("YTM_MPV_EXTRA", ProcessProfile::Daemon));
    assert!(should_inherit("RUST_LOG", ProcessProfile::Daemon));
    // Reaches the spawned daemon child (env is otherwise cleared) so a headless
    // launch can disable the OS media session; daemon-scoped like YTM_MPV_EXTRA.
    assert!(should_inherit(
        "YTM_NO_MEDIA_SESSION",
        ProcessProfile::Daemon
    ));
    assert!(!should_inherit(
        "YTM_NO_MEDIA_SESSION",
        ProcessProfile::YtDlp
    ));
    // Tool-path overrides must survive into the daemon child (env is cleared),
    // or `YTM_YTDLP`/`YTM_MPV` would silently stop applying in daemon mode.
    assert!(should_inherit("YTM_YTDLP", ProcessProfile::Daemon));
    assert!(should_inherit("YTM_MPV", ProcessProfile::Daemon));
    assert!(should_inherit(
        "YTM_YTDLP_USER_CONFIG",
        ProcessProfile::Daemon
    ));
    assert!(!should_inherit("YTM_YTDLP", ProcessProfile::YtDlp));
    assert!(!should_inherit(
        "YTM_YTDLP_USER_CONFIG",
        ProcessProfile::YtDlp
    ));
    assert!(!should_inherit("HTTPS_PROXY", ProcessProfile::Clipboard));
}

#[test]
fn std_output_limited_captures_and_bounds_stdout() {
    let exe = std::env::current_exe().unwrap();
    let mut ok = StdCommand::new(&exe);
    ok.arg("--help");
    let out = std_output_limited(
        ok,
        ProcessProfile::Media,
        Duration::from_secs(5),
        128 * 1024,
    )
    .unwrap();
    assert!(out.status.success());
    assert!(!out.stdout.is_empty());
    assert!(out.stderr_tail.is_empty());

    let mut too_large = StdCommand::new(exe);
    too_large.arg("--help");
    assert!(
        std_output_limited(too_large, ProcessProfile::Media, Duration::from_secs(5), 1).is_err()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn tokio_output_limited_captures_stderr_tail() {
    let mut cmd = TokioCommand::new("sh");
    cmd.args(["-c", "echo out; echo err1 >&2; echo err2 >&2"]);
    let out = tokio_output_limited(
        cmd,
        ProcessProfile::YtDlp,
        Duration::from_secs(5),
        128 * 1024,
    )
    .await
    .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("out"));
    assert!(String::from_utf8_lossy(&out.stderr_tail).contains("err2"));
}

#[cfg(unix)]
#[tokio::test]
async fn tokio_output_limited_bounds_stderr_tail() {
    let mut cmd = TokioCommand::new("sh");
    cmd.args(["-c", "yes x | head -c 9000 >&2; printf final >&2"]);
    let out = tokio_output_limited(
        cmd,
        ProcessProfile::YtDlp,
        Duration::from_secs(5),
        128 * 1024,
    )
    .await
    .unwrap();
    assert!(out.status.success());
    assert_eq!(out.stderr_tail.len(), STDERR_TAIL_MAX);
    assert!(out.stderr_tail.ends_with(b"final"));
}

#[cfg(unix)]
#[tokio::test]
async fn tokio_output_limited_kills_ytdlp_process_group_on_timeout() {
    let root = child_tree_test_root("tokio-timeout-tree");
    let pid_file = root.join("grandchild.pid");
    let script = format!("sleep 30 & echo $! > '{}'; sleep 30", pid_file.display());
    let mut cmd = tokio_command("sh", ProcessProfile::YtDlp);
    cmd.args(["-c", &script]);

    let result =
        tokio_output_limited(cmd, ProcessProfile::YtDlp, Duration::from_millis(250), 128).await;
    assert!(result.is_err(), "the fake yt-dlp process should time out");

    assert_process_exits(read_fixture_pid(&pid_file), &root).await;
}

#[cfg(unix)]
#[test]
fn std_output_limited_kills_ytdlp_process_group_on_timeout() {
    let root = child_tree_test_root("std-timeout-tree");
    let pid_file = root.join("grandchild.pid");
    let script = format!("sleep 30 & echo $! > '{}'; sleep 30", pid_file.display());
    let mut cmd = std_command("sh", ProcessProfile::YtDlp);
    cmd.args(["-c", &script]);

    let result = std_output_limited(cmd, ProcessProfile::YtDlp, Duration::from_millis(250), 128);
    assert!(result.is_err(), "the fake yt-dlp process should time out");

    let pid = read_fixture_pid(&pid_file);
    for _ in 0..40 {
        if !process_is_alive(pid) {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_dir_all(&root);
    panic!("grandchild process {pid} survived child-tree cleanup");
}

#[cfg(unix)]
#[test]
fn successful_std_output_limited_closes_inherited_stdout_before_reader_join() {
    let root = child_tree_test_root("std-success-inherited-stdout");
    let pid_file = root.join("grandchild.pid");
    let script = format!("sleep 30 & echo $! > '{}'; printf ok", pid_file.display());
    let mut cmd = std_command("sh", ProcessProfile::YtDlp);
    cmd.args(["-c", &script]);
    let (completed_tx, completed_rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let result = std_output_limited(cmd, ProcessProfile::YtDlp, Duration::from_secs(5), 128);
        let _ = completed_tx.send(result);
    });

    let result = match completed_rx.recv_timeout(Duration::from_secs(2)) {
        Ok(result) => result,
        Err(error) => {
            if pid_file.exists() {
                let pid = read_fixture_pid(&pid_file);
                force_kill_test_pid(pid);
            }
            let _ = worker.join();
            let _ = std::fs::remove_dir_all(&root);
            panic!("successful output capture waited on inherited stdout: {error}");
        }
    }
    .expect("direct child should finish successfully");
    worker.join().expect("output worker joins");
    assert!(result.status.success());
    assert_eq!(result.stdout, b"ok");

    let pid = read_fixture_pid(&pid_file);
    for _ in 0..40 {
        if !process_is_alive(pid) {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_dir_all(&root);
    panic!("grandchild process {pid} survived successful child-tree cleanup");
}

#[cfg(unix)]
#[tokio::test]
async fn tokio_output_limited_cleans_tree_on_oversized_stdout() {
    let root = child_tree_test_root("tokio-oversize-tree");
    let pid_file = root.join("grandchild.pid");
    let script = format!(
        "sleep 30 </dev/null >/dev/null 2>/dev/null & echo $! > '{}'; \
         head -c 1024 /dev/zero",
        pid_file.display()
    );
    let mut cmd = tokio_command("sh", ProcessProfile::YtDlp);
    cmd.args(["-c", &script]);

    let result = tokio_output_limited(cmd, ProcessProfile::YtDlp, Duration::from_secs(5), 64).await;
    let Err(error) = result else {
        panic!("oversized stdout must fail");
    };
    assert!(error.to_string().contains("stdout too large"));

    assert_process_exits(read_fixture_pid(&pid_file), &root).await;
}

#[cfg(unix)]
#[test]
fn std_output_limited_cleans_tree_on_oversized_stdout() {
    let root = child_tree_test_root("std-oversize-tree");
    let pid_file = root.join("grandchild.pid");
    let script = format!(
        "sleep 30 </dev/null >/dev/null 2>/dev/null & echo $! > '{}'; \
         head -c 1024 /dev/zero",
        pid_file.display()
    );
    let mut cmd = std_command("sh", ProcessProfile::YtDlp);
    cmd.args(["-c", &script]);

    let result = std_output_limited(cmd, ProcessProfile::YtDlp, Duration::from_secs(5), 64);
    let Err(error) = result else {
        panic!("oversized stdout must fail");
    };
    assert!(error.to_string().contains("stdout too large"));

    let pid = read_fixture_pid(&pid_file);
    for _ in 0..40 {
        if !process_is_alive(pid) {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_dir_all(&root);
    panic!("grandchild process {pid} survived child-tree cleanup");
}

#[cfg(unix)]
#[tokio::test]
async fn dropping_tokio_output_limited_kills_ytdlp_process_group() {
    let root = child_tree_test_root("tokio-cancel-tree");
    let pid_file = root.join("grandchild.pid");
    let script = format!("sleep 30 & echo $! > '{}'; sleep 30", pid_file.display());
    let mut cmd = tokio_command("sh", ProcessProfile::YtDlp);
    cmd.args(["-c", &script]);
    let task = tokio::spawn(tokio_output_limited(
        cmd,
        ProcessProfile::YtDlp,
        Duration::from_secs(30),
        128,
    ));

    tokio::time::timeout(Duration::from_secs(5), async {
        while !pid_file.exists() {
            tokio::task::yield_now().await;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("grandchild did not start before cancellation");
    let pid = read_fixture_pid(&pid_file);
    task.abort();
    assert!(matches!(task.await, Err(error) if error.is_cancelled()));

    assert_process_exits(pid, &root).await;
}

#[cfg(unix)]
#[tokio::test]
async fn successful_tokio_output_limited_cleans_detached_ytdlp_helper() {
    let root = child_tree_test_root("tokio-success-tree");
    let pid_file = root.join("grandchild.pid");
    let script = format!(
        "sleep 30 </dev/null >/dev/null 2>/dev/null & echo $! > '{}'; printf ok",
        pid_file.display()
    );
    let mut cmd = tokio_command("sh", ProcessProfile::YtDlp);
    cmd.args(["-c", &script]);

    let result = tokio_output_limited(cmd, ProcessProfile::YtDlp, Duration::from_secs(5), 128)
        .await
        .expect("direct child should finish successfully");
    assert!(result.status.success());
    assert_eq!(result.stdout, b"ok");

    assert_process_exits(read_fixture_pid(&pid_file), &root).await;
}

#[test]
fn desktop_open_inherits_xdg_browser_discovery_keys() {
    // xdg-open needs these to find a Flatpak/Snap/native default browser
    // handler (env is otherwise cleared). Regression guard for the Flatpak
    // Firefox "browser never opens" bug.
    for key in [
        "XDG_DATA_DIRS",
        "XDG_CURRENT_DESKTOP",
        "DESKTOP_SESSION",
        "BROWSER",
    ] {
        assert!(
            should_inherit(key, ProcessProfile::DesktopOpen),
            "{key} must reach xdg-open"
        );
        // Scoped to DesktopOpen only — mpv/yt-dlp must not inherit them.
        assert!(!should_inherit(key, ProcessProfile::YtDlp));
        assert!(!should_inherit(key, ProcessProfile::Media));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn macos_allowed_env_adds_common_gui_launch_paths() {
    let vars = allowed_env(ProcessProfile::Daemon);
    let path = vars
        .iter()
        .find(|(key, _)| key == "PATH")
        .map(|(_, value)| value.as_str())
        .unwrap_or_default();
    let paths: Vec<PathBuf> = std::env::split_paths(path).collect();
    assert!(paths.contains(&PathBuf::from("/opt/homebrew/bin")));
    assert!(paths.contains(&PathBuf::from("/usr/local/bin")));
}
