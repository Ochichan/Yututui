use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Need {
    Core,
    Downloads,
}

pub const TOOLS: &[(&str, Need)] = &[
    ("mpv", Need::Core),
    ("yt-dlp", Need::Core),
    ("ffmpeg", Need::Downloads),
];

pub(crate) fn on_path(bin: &str) -> bool {
    let path = Path::new(bin);
    if path.is_absolute() || path.components().count() > 1 {
        return is_executable(path);
    }
    resolve_on_path(bin).is_some()
}

pub(crate) fn resolve_on_path(bin: &str) -> Option<PathBuf> {
    let paths = env::var_os("PATH")?;
    for dir in env::split_paths(&paths) {
        for candidate in executable_candidates(&dir, bin) {
            if is_executable(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

pub(crate) fn resolve_all_on_path(bin: &str) -> Vec<PathBuf> {
    let Some(paths) = env::var_os("PATH") else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = Vec::new();
    for dir in env::split_paths(&paths) {
        for candidate in executable_candidates(&dir, bin) {
            if is_executable(&candidate)
                && !found.iter().any(|p| same_path(p.as_path(), &candidate))
            {
                found.push(candidate);
            }
        }
    }
    found
}

fn same_path(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        a.to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

#[cfg(not(windows))]
fn executable_candidates(dir: &Path, bin: &str) -> Vec<PathBuf> {
    vec![dir.join(bin)]
}

#[cfg(windows)]
fn executable_candidates(dir: &Path, bin: &str) -> Vec<PathBuf> {
    let base = dir.join(bin);
    if Path::new(bin).extension().is_some() {
        return vec![base];
    }

    let pathext =
        env::var_os("PATHEXT").unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_string().into());
    let mut candidates = vec![base];
    candidates.extend(
        pathext
            .to_string_lossy()
            .split(';')
            .filter(|ext| !ext.is_empty())
            .map(|ext| dir.join(format!("{bin}{ext}"))),
    );
    candidates
}

fn is_executable(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    is_executable_metadata(&meta)
}

#[cfg(unix)]
fn is_executable_metadata(meta: &fs::Metadata) -> bool {
    meta.permissions().mode() & 0o111 != 0
}

#[cfg(windows)]
fn is_executable_metadata(_: &fs::Metadata) -> bool {
    true
}

/// Missing playback-critical tools; falls back to PATH if called before `tools::init`.
pub fn missing() -> Vec<&'static str> {
    TOOLS
        .iter()
        .filter(|(_, need)| *need == Need::Core)
        .map(|(bin, _)| *bin)
        .filter(|bin| match *bin {
            "yt-dlp" => {
                crate::tools::ytdlp_selection_error().is_some()
                    || (crate::tools::ytdlp_selection().is_none() && !on_path(bin))
            }
            "mpv" => !on_path(&crate::tools::mpv_program()),
            other => !on_path(other),
        })
        .collect()
}

pub fn missing_for_downloads() -> Vec<&'static str> {
    ["yt-dlp", "ffmpeg"]
        .into_iter()
        .filter(|bin| match *bin {
            "yt-dlp" => {
                crate::tools::ytdlp_selection_error().is_some()
                    || (crate::tools::ytdlp_selection().is_none() && !on_path(bin))
            }
            other => !on_path(other),
        })
        .collect()
}

pub fn install_command(missing: &[&str]) -> Option<String> {
    let tools = missing
        .iter()
        .copied()
        .filter(|tool| TOOLS.iter().any(|(known, _)| known == tool))
        .collect::<Vec<_>>();
    if tools.is_empty() {
        return None;
    }
    if cfg!(target_os = "windows") {
        let prefix = if tools.contains(&"mpv") {
            "scoop bucket add extras; "
        } else {
            ""
        };
        Some(format!("{prefix}scoop install {}", tools.join(" ")))
    } else if cfg!(target_os = "macos") {
        Some(format!("brew install {}", tools.join(" ")))
    } else if on_path("apt") || on_path("apt-get") {
        Some(format!("sudo apt install {}", tools.join(" ")))
    } else if on_path("pacman") {
        Some(format!("sudo pacman -S {}", tools.join(" ")))
    } else {
        None
    }
}

pub fn setup_guide_url() -> &'static str {
    match crate::i18n::current() {
        crate::i18n::Language::Korean => {
            "https://github.com/Ochichan/Yututui/blob/main/README.ko.md#재생-도구"
        }
        crate::i18n::Language::Japanese => {
            "https://github.com/Ochichan/Yututui/blob/main/README.ja.md#再生ツール"
        }
        _ => "https://github.com/Ochichan/Yututui/blob/main/README.md#runtime-tools",
    }
}

pub fn install_hint(missing: &[&str]) -> String {
    let tools = missing.join(" ");
    let ytdlp_alt = missing.contains(&"yt-dlp");
    let mut hint = match crate::i18n::current() {
        crate::i18n::Language::Korean => {
            if cfg!(target_os = "macos") {
                format!("{tools} 없음 — 설치: brew install {tools}")
            } else if cfg!(target_os = "windows") {
                format!("{tools} 없음 — 설치: scoop install {tools}  (또는 winget)")
            } else {
                format!("{tools} 없음 — 패키지 매니저로 설치하세요")
            }
        }
        crate::i18n::Language::Japanese => {
            if cfg!(target_os = "macos") {
                format!("{tools} がありません — インストール: brew install {tools}")
            } else if cfg!(target_os = "windows") {
                format!(
                    "{tools} がありません — インストール: scoop install {tools}  (または winget)"
                )
            } else {
                format!("{tools} がありません — パッケージマネージャーでインストールしてください")
            }
        }
        _ => {
            if cfg!(target_os = "macos") {
                format!("Missing {tools} — install with: brew install {tools}")
            } else if cfg!(target_os = "windows") {
                format!("Missing {tools} — install with: scoop install {tools}  (or winget)")
            } else {
                format!("Missing {tools} — install via your package manager")
            }
        }
    };
    if ytdlp_alt {
        hint.push_str(match crate::i18n::current() {
            crate::i18n::Language::Korean => "  (yt-dlp는 `ytt tools update`로도 받을 수 있어요)",
            crate::i18n::Language::Japanese => "  (yt-dlpは`ytt tools update`でも取得できます)",
            _ => "  (yt-dlp: `ytt tools update` also works)",
        });
    }
    hint
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hint_names_each_missing_tool() {
        let h = install_hint(&["mpv", "yt-dlp"]);
        assert!(h.contains("mpv"));
        assert!(h.contains("yt-dlp"));
    }
}
