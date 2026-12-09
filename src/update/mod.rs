//! Checks GitHub `releases/latest` (302 redirect) and reports channel-specific upgrade guidance; never self-installs.

pub mod cli;

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::t;
use crate::util::background_task::BackgroundTask;
use crate::util::safe_fs;

pub const RELEASES_URL: &str = "https://github.com/Ochichan/Yututui/releases/latest";

pub const REPO: &str = "Ochichan/Yututui";

const CHECK_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const ATTEMPT_BACKOFF: Duration = Duration::from_secs(60 * 60);
const POST_START_DELAY: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallMethod {
    Homebrew,
    Scoop,
    Aur,
    Nix,
    Cargo,
    InstallerUnix,
    InstallerWindows,
    MacAppBundle,
    Winget,
    Development,
    Unknown,
}

impl InstallMethod {
    pub fn label(self) -> &'static str {
        match self {
            Self::Homebrew => "Homebrew",
            Self::Scoop => "Scoop",
            Self::Aur => "AUR",
            Self::Nix => "Nix",
            Self::Cargo => "cargo",
            Self::InstallerUnix => "install.sh",
            Self::InstallerWindows => "install.ps1",
            Self::MacAppBundle => "macOS .app",
            Self::Winget => "winget",
            Self::Development => "development build",
            Self::Unknown => "unknown",
        }
    }

    fn from_label(raw: &str) -> Option<Self> {
        Some(match raw.trim().to_ascii_lowercase().as_str() {
            "homebrew" | "brew" => Self::Homebrew,
            "scoop" => Self::Scoop,
            "aur" => Self::Aur,
            "nix" => Self::Nix,
            "cargo" => Self::Cargo,
            "install.sh" | "installer-unix" | "unix" => Self::InstallerUnix,
            "install.ps1" | "installer-windows" | "windows" => Self::InstallerWindows,
            "macapp" | "app" | "macos-app" => Self::MacAppBundle,
            "winget" => Self::Winget,
            "development" | "dev" => Self::Development,
            "unknown" => Self::Unknown,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Os {
    Macos,
    Windows,
    Linux,
}

fn current_os() -> Os {
    if cfg!(windows) {
        Os::Windows
    } else if cfg!(target_os = "macos") {
        Os::Macos
    } else {
        Os::Linux
    }
}

pub struct UpdateInstructions {
    pub command: Option<&'static str>,
    pub note: &'static str,
}

pub fn detect_install_method() -> InstallMethod {
    let exe = std::env::current_exe()
        .ok()
        .map(|p| p.canonicalize().unwrap_or(p));
    detect_from(exe.as_deref(), current_os())
}

fn detect_from(exe: Option<&Path>, os: Os) -> InstallMethod {
    let Some(path) = exe else {
        return InstallMethod::Unknown;
    };
    let hay = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let has = |needle: &str| hay.contains(needle);

    if has("/target/debug/") || has("/target/release/") {
        return InstallMethod::Development;
    }
    if has("/nix/store/") {
        return InstallMethod::Nix;
    }
    if has("/cellar/") || has("/opt/homebrew/") || has("/linuxbrew/") {
        return InstallMethod::Homebrew;
    }
    if os == Os::Macos && has("/usr/local/") {
        return InstallMethod::Homebrew; // Intel Homebrew prefix
    }
    if has("/scoop/apps/") || has("/scoop/shims/") {
        return InstallMethod::Scoop;
    }
    if os == Os::Windows && has("/microsoft/winget/") {
        return InstallMethod::Winget;
    }
    if has(".app/contents/macos/") {
        return InstallMethod::MacAppBundle;
    }
    if has("/.cargo/bin/") {
        return InstallMethod::Cargo;
    }
    if has("/.local/bin/") {
        return InstallMethod::InstallerUnix;
    }
    if os == Os::Windows && has("/programs/ytt/") {
        return InstallMethod::InstallerWindows;
    }
    if os == Os::Linux && has("/usr/bin/") {
        return InstallMethod::Aur;
    }
    InstallMethod::Unknown
}

pub fn update_instructions(method: InstallMethod) -> UpdateInstructions {
    let (command, note) = match method {
        InstallMethod::Homebrew => (
            Some("brew update && brew upgrade yututui"),
            t!(
                "Update with Homebrew.",
                "Homebrew로 업데이트하세요.",
                "Homebrewでアップデートしてください。"
            ),
        ),
        InstallMethod::Scoop => (
            Some("scoop update yututui"),
            t!(
                "Update with Scoop.",
                "Scoop으로 업데이트하세요.",
                "Scoopでアップデートしてください。"
            ),
        ),
        InstallMethod::Aur => (
            Some("yay -Syu yututui-bin"),
            t!(
                "Update with your AUR helper.",
                "AUR 헬퍼로 업데이트하세요.",
                "AURヘルパーでアップデートしてください。"
            ),
        ),
        InstallMethod::Nix => (
            Some("nix profile upgrade yututui"),
            t!(
                "Update with Nix.",
                "Nix로 업데이트하세요.",
                "Nixでアップデートしてください。"
            ),
        ),
        InstallMethod::Cargo => (
            Some("cargo install --git https://github.com/Ochichan/Yututui --force"),
            t!(
                "Reinstall from the Git repository with cargo.",
                "cargo로 Git 저장소에서 재설치하세요.",
                "Gitリポジトリからcargoで再インストールしてください。"
            ),
        ),
        InstallMethod::InstallerUnix => (
            None,
            t!(
                "Re-run the install script to update.",
                "설치 스크립트를 다시 실행해 업데이트하세요.",
                "インストールスクリプトを再実行してアップデートしてください。"
            ),
        ),
        InstallMethod::InstallerWindows => (
            Some("scoop update yututui"),
            t!(
                "Re-run install.ps1, or update with Scoop.",
                "install.ps1을 다시 실행하거나 Scoop으로 업데이트하세요.",
                "install.ps1を再実行するか、Scoopでアップデートしてください。"
            ),
        ),
        InstallMethod::MacAppBundle => (
            None,
            t!(
                "Download the latest macOS build from Releases.",
                "Releases에서 최신 macOS 빌드를 받으세요.",
                "Releasesから最新のmacOSビルドをダウンロードしてください。"
            ),
        ),
        InstallMethod::Winget => (
            Some("winget upgrade yututui"),
            t!(
                "Update with winget.",
                "winget으로 업데이트하세요.",
                "wingetでアップデートしてください。"
            ),
        ),
        InstallMethod::Development => (
            None,
            t!("Development build.", "개발 빌드입니다.", "開発ビルドです。"),
        ),
        InstallMethod::Unknown => (
            None,
            t!(
                "Get the latest build from Releases.",
                "Releases에서 최신 빌드를 받으세요.",
                "Releasesから最新ビルドを入手してください。"
            ),
        ),
    };
    UpdateInstructions { command, note }
}

#[derive(Debug, Clone)]
pub struct UpdateStatus {
    pub current: String,
    pub latest: String,
    pub available: bool,
    pub first_seen: bool,
    pub method: InstallMethod,
}

impl UpdateStatus {
    pub fn latest_display(&self) -> &str {
        self.latest.trim_start_matches(['v', 'V'])
    }
}

#[derive(Debug, Clone)]
pub enum UpdateEvent {
    Checked(UpdateStatus),
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct UpdateState {
    last_check_unix: Option<u64>,
    last_attempt_unix: Option<u64>,
    latest_tag: Option<String>,
    #[serde(alias = "toasted_tag")]
    notified_tag: Option<String>,
    checked_for: Option<String>,
}

/// Voids cached check state when `CARGO_PKG_VERSION` changes so version changes never nag from a
/// stale tag; preserves `notified_tag`. Key on `CARGO_PKG_VERSION` (`ytt`/`ytt-dev` share `update.json`).
fn revalidated(state: UpdateState, current: &str) -> UpdateState {
    if state.checked_for.as_deref() == Some(current) {
        state
    } else {
        UpdateState {
            checked_for: Some(current.to_owned()),
            notified_tag: state.notified_tag,
            ..UpdateState::default()
        }
    }
}

fn state_path() -> Option<PathBuf> {
    crate::paths::data_dir().map(|d| d.join("update.json"))
}

fn load_state() -> UpdateState {
    match state_path() {
        Some(p) => safe_fs::load_json_or_default(&p),
        None => UpdateState::default(),
    }
}

fn save_state(state: &UpdateState) {
    let Some(path) = state_path() else { return };
    if let Some(dir) = path.parent() {
        let _ = safe_fs::ensure_private_dir(dir);
    }
    if let Err(e) = safe_fs::write_private_atomic_json(&path, state) {
        tracing::warn!(error = %e, "failed to persist update-check state");
    }
}

pub fn mark_notified(tag: &str) {
    let tag = tag.trim();
    if tag.is_empty() {
        return;
    }
    let mut state = load_state();
    if state.notified_tag.as_deref() == Some(tag) {
        return;
    }
    state.notified_tag = Some(tag.to_owned());
    save_state(&state);
}

fn now_unix() -> u64 {
    crate::tools::ytdlp::now_unix()
}

fn parse_semver(tag: &str) -> Option<(u64, u64, u64)> {
    let core = tag.trim().trim_start_matches(['v', 'V']);
    let core = core.split(['-', '+']).next().unwrap_or(core);
    let mut it = core.split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next().unwrap_or("0").parse().ok()?;
    let patch = it.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_semver(latest), parse_semver(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

fn forced_latest_tag() -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var("YTM_UPDATE_FORCE")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn method_override(detected: InstallMethod) -> InstallMethod {
    if !cfg!(debug_assertions) {
        return detected;
    }
    std::env::var("YTM_INSTALL_METHOD")
        .ok()
        .and_then(|s| InstallMethod::from_label(&s))
        .unwrap_or(detected)
}

pub fn resolved_install_method() -> InstallMethod {
    method_override(detect_install_method())
}

pub async fn resolve_latest() -> Result<String, String> {
    if let Some(forced) = forced_latest_tag() {
        return Ok(forced);
    }
    crate::util::github::latest_release_tag(REPO).await
}

pub fn cached_newer_tag() -> Option<String> {
    let latest = revalidated(load_state(), env!("CARGO_PKG_VERSION")).latest_tag?;
    is_newer(&latest, env!("CARGO_PKG_VERSION")).then_some(latest)
}

pub fn spawn_update_check<F>(current: &'static str, enabled: bool, emit: F) -> BackgroundTask
where
    F: Fn(UpdateEvent) + Send + Sync + 'static,
{
    if !enabled {
        return BackgroundTask::disabled("application update check");
    }
    let method = resolved_install_method();
    if method == InstallMethod::Development && forced_latest_tag().is_none() {
        return BackgroundTask::disabled("application update check");
    }

    BackgroundTask::spawn("application update check", async move {
        tokio::time::sleep(POST_START_DELAY).await;
        let mut state = revalidated(load_state(), env!("CARGO_PKG_VERSION"));
        let now = now_unix();

        let within_ttl = state
            .last_check_unix
            .is_some_and(|c| now.saturating_sub(c) < CHECK_TTL.as_secs());
        let backoff_active = state.last_attempt_unix.is_some_and(|a| {
            now.saturating_sub(a) < ATTEMPT_BACKOFF.as_secs()
                && state.last_check_unix.is_none_or(|c| c < a)
        });

        let latest = if within_ttl || backoff_active {
            match state.latest_tag.clone() {
                Some(t) => t,
                None => return,
            }
        } else {
            state.last_attempt_unix = Some(now);
            match resolve_latest().await {
                Ok(tag) => {
                    state.last_check_unix = Some(now);
                    state.latest_tag = Some(tag.clone());
                    tag
                }
                Err(e) => {
                    tracing::warn!(error = %e, "app update check failed");
                    save_state(&state);
                    return;
                }
            }
        };

        let available = is_newer(&latest, current);
        let first_seen = update_first_seen(available, &latest, &state);
        save_state(&state);

        emit(UpdateEvent::Checked(UpdateStatus {
            current: current.to_owned(),
            latest,
            available,
            first_seen,
            method,
        }));
    })
}

fn update_first_seen(available: bool, latest: &str, state: &UpdateState) -> bool {
    available && state.notified_tag.as_deref() != Some(latest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_maps_representative_paths() {
        use InstallMethod::*;
        let cases = [
            ("/home/u/proj/target/debug/ytt", Os::Linux, Development),
            ("/home/u/proj/target/release/ytt", Os::Linux, Development),
            ("/nix/store/abc-yututui-1.6.1/bin/ytt", Os::Linux, Nix),
            (
                "/opt/homebrew/Cellar/yututui/1.6.1/bin/ytt",
                Os::Macos,
                Homebrew,
            ),
            ("/usr/local/bin/ytt", Os::Macos, Homebrew),
            ("/home/linuxbrew/.linuxbrew/bin/ytt", Os::Linux, Homebrew),
            (
                "C:/Users/u/scoop/apps/yututui/current/ytt.exe",
                Os::Windows,
                Scoop,
            ),
            ("C:/Users/u/scoop/shims/ytt.exe", Os::Windows, Scoop),
            (
                "C:/Users/u/AppData/Local/Microsoft/WinGet/Packages/x/ytt.exe",
                Os::Windows,
                Winget,
            ),
            (
                "/Applications/YuTuTui!.app/Contents/MacOS/ytt",
                Os::Macos,
                MacAppBundle,
            ),
            ("/home/u/.cargo/bin/ytt", Os::Linux, Cargo),
            ("/home/u/.local/bin/ytt", Os::Linux, InstallerUnix),
            (
                "C:/Users/u/AppData/Local/Programs/ytt/ytt.exe",
                Os::Windows,
                InstallerWindows,
            ),
            ("/usr/bin/ytt", Os::Linux, Aur),
            ("/some/weird/place/ytt", Os::Linux, Unknown),
        ];
        for (path, os, want) in cases {
            assert_eq!(
                detect_from(Some(Path::new(path)), os),
                want,
                "path {path} on {os:?}"
            );
        }
        assert_eq!(detect_from(None, Os::Linux), Unknown);
    }

    #[test]
    fn instructions_cover_every_method() {
        use InstallMethod::*;
        let _g = crate::i18n::lock_for_test();
        for m in [
            Homebrew,
            Scoop,
            Aur,
            Nix,
            Cargo,
            InstallerUnix,
            InstallerWindows,
            MacAppBundle,
            Winget,
            Development,
            Unknown,
        ] {
            let ins = update_instructions(m);
            assert!(!ins.note.is_empty(), "{}", m.label());
        }
        assert_eq!(
            update_instructions(Homebrew).command,
            Some("brew update && brew upgrade yututui")
        );
        assert_eq!(update_instructions(MacAppBundle).command, None);
        assert_eq!(update_instructions(InstallerUnix).command, None);
    }

    #[test]
    fn cached_tag_from_another_version_is_ignored() {
        save_state(&UpdateState {
            last_check_unix: Some(100),
            latest_tag: Some("v99.0.0".to_owned()),
            checked_for: Some("0.0.0-some-other-build".to_owned()),
            ..Default::default()
        });
        assert_eq!(cached_newer_tag(), None);

        save_state(&UpdateState {
            last_check_unix: Some(100),
            latest_tag: Some("v99.0.0".to_owned()),
            checked_for: Some(env!("CARGO_PKG_VERSION").to_owned()),
            ..Default::default()
        });
        assert_eq!(cached_newer_tag().as_deref(), Some("v99.0.0"));

        save_state(&UpdateState::default());
    }

    #[test]
    fn first_seen_waits_for_reducer_notification_mark() {
        let state = UpdateState {
            latest_tag: Some("v1.7.0".to_owned()),
            ..Default::default()
        };
        assert!(update_first_seen(true, "v1.7.0", &state));
        assert!(!update_first_seen(false, "v1.7.0", &state));

        let state = UpdateState {
            notified_tag: Some("v1.7.0".to_owned()),
            ..Default::default()
        };
        assert!(!update_first_seen(true, "v1.7.0", &state));
        assert!(update_first_seen(true, "v1.7.1", &state));
    }

    #[tokio::test]
    async fn disabled_check_returns_explicit_noop_owner() {
        let task = spawn_update_check("1.0.0", false, |_| {});

        assert!(!task.is_enabled());
    }
}
