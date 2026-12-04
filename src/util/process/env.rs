#[cfg(target_os = "macos")]
use std::path::PathBuf;
use std::process::Command as StdCommand;

use tokio::process::Command as TokioCommand;

use super::ProcessProfile;

pub fn apply_std_env(cmd: &mut StdCommand, profile: ProcessProfile) {
    cmd.env_clear();
    for (k, v) in allowed_env(profile) {
        cmd.env(k, v);
    }
}

pub fn apply_tokio_env(cmd: &mut TokioCommand, profile: ProcessProfile) {
    cmd.env_clear();
    for (k, v) in allowed_env(profile) {
        cmd.env(k, v);
    }
}

pub(super) fn allowed_env(profile: ProcessProfile) -> Vec<(String, String)> {
    #[cfg_attr(not(any(target_os = "macos", target_os = "linux")), allow(unused_mut))]
    let mut vars = std::env::vars()
        .filter(|(k, _)| should_inherit(k, profile))
        .collect();
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    augment_env(&mut vars, profile);
    vars
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) fn augment_env(vars: &mut Vec<(String, String)>, profile: ProcessProfile) {
    #[cfg(target_os = "macos")]
    augment_macos_path(vars, profile);
    if matches!(profile, ProcessProfile::Media | ProcessProfile::Daemon) {
        let ensure_var = |vars: &mut Vec<(String, String)>, key: &str, val: &str| {
            if !vars.iter().any(|(k, _)| k == key) {
                vars.push((key.to_owned(), val.to_owned()));
            }
        };
        #[cfg(target_os = "macos")]
        ensure_var(vars, "MallocSpaceEfficient", "1");
        #[cfg(target_os = "linux")]
        {
            ensure_var(vars, "MALLOC_ARENA_MAX", "2");
            ensure_var(vars, "MALLOC_MMAP_THRESHOLD_", "131072");
            ensure_var(vars, "MALLOC_TRIM_THRESHOLD_", "131072");
        }
    }
}

#[cfg(target_os = "macos")]
fn augment_macos_path(vars: &mut Vec<(String, String)>, profile: ProcessProfile) {
    if !matches!(
        profile,
        ProcessProfile::Media
            | ProcessProfile::Daemon
            | ProcessProfile::YtDlp
            | ProcessProfile::DesktopOpen
            | ProcessProfile::Clipboard
    ) {
        return;
    }

    let current = vars
        .iter()
        .find(|(key, _)| key == "PATH")
        .map(|(_, value)| value.clone())
        .unwrap_or_default();
    let mut paths: Vec<PathBuf> = std::env::split_paths(&current).collect();
    for hint in macos_path_hints() {
        if !paths.iter().any(|path| path == &hint) {
            paths.push(hint);
        }
    }
    let Ok(joined) = std::env::join_paths(&paths) else {
        return;
    };
    let joined = joined.to_string_lossy().into_owned();
    if let Some((_, value)) = vars.iter_mut().find(|(key, _)| key == "PATH") {
        *value = joined;
    } else {
        vars.push(("PATH".to_string(), joined));
    }
}

#[cfg(target_os = "macos")]
fn macos_path_hints() -> Vec<PathBuf> {
    let mut hints = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        hints.push(home.join(".cargo/bin"));
        hints.push(home.join(".local/bin"));
    }
    hints
}

pub(super) fn should_inherit(key: &str, profile: ProcessProfile) -> bool {
    if is_sensitive_env_key(key) {
        return false;
    }
    let upper = key.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "PATH"
            | "PATHEXT"
            | "HOME"
            | "USER"
            | "USERNAME"
            | "LOGNAME"
            | "USERPROFILE"
            | "LOCALAPPDATA"
            | "APPDATA"
            | "TMPDIR"
            | "TEMP"
            | "TMP"
            | "SYSTEMROOT"
            | "WINDIR"
            | "COMSPEC"
            | "LANG"
            | "SSL_CERT_FILE"
            | "SSL_CERT_DIR"
            | "NIX_SSL_CERT_FILE"
    ) || upper.starts_with("LC_")
    {
        return true;
    }

    if matches!(
        profile,
        ProcessProfile::Media | ProcessProfile::Daemon | ProcessProfile::YtDlp
    ) && matches!(
        upper.as_str(),
        "HTTP_PROXY" | "HTTPS_PROXY" | "ALL_PROXY" | "NO_PROXY"
    ) {
        return true;
    }

    if matches!(profile, ProcessProfile::Daemon)
        && matches!(
            upper.as_str(),
            "RUST_LOG"
                | "YTM_MPV_EXTRA"
                | "YTM_NO_MEDIA_SESSION"
                | "YTM_YTDLP"
                | "YTM_MPV"
                | "YTM_YTDLP_USER_CONFIG"
        )
    {
        return true;
    }

    if matches!(
        profile,
        ProcessProfile::Media
            | ProcessProfile::Daemon
            | ProcessProfile::DesktopOpen
            | ProcessProfile::Clipboard
    ) && matches!(
        upper.as_str(),
        "DISPLAY"
            | "WAYLAND_DISPLAY"
            | "XAUTHORITY"
            | "XDG_RUNTIME_DIR"
            | "XDG_CONFIG_HOME"
            | "XDG_CACHE_HOME"
            | "XDG_DATA_HOME"
            | "DBUS_SESSION_BUS_ADDRESS"
            | "__CF_USER_TEXT_ENCODING"
    ) {
        return true;
    }

    if matches!(profile, ProcessProfile::DesktopOpen)
        && matches!(
            upper.as_str(),
            "XDG_DATA_DIRS" | "XDG_CURRENT_DESKTOP" | "DESKTOP_SESSION" | "BROWSER"
        )
    {
        return true;
    }

    false
}

fn is_sensitive_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    upper == "GEMINI_API_KEY"
        || upper == "GOOGLE_API_KEY"
        || upper == "OPENAI_API_KEY"
        || upper == "ANTHROPIC_API_KEY"
        || upper.starts_with("AWS_")
        || upper.starts_with("NPM_")
        || upper.starts_with("GITHUB_")
        || upper.contains("TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
        || upper.ends_with("_KEY")
}
