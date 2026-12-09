use super::*;

impl Config {
    /// New-profile defaults; kept separate from `Default` so recovery/tests do not enable onboarding.
    pub(crate) fn fresh_install() -> Self {
        Self {
            beginner_mode: true,
            beginner_tutorial: BeginnerTutorialProgress::start(),
            ..Self::default()
        }
    }

    pub(crate) fn preflight_persistence_recovery()
    -> Result<(), crate::persist::StartupRecoveryError> {
        let Some(path) = config_path() else {
            return Ok(());
        };
        crate::persist::preflight_journal_recovery::<Self>(
            crate::persist::StoreKind::Config,
            &path,
            MAX_CONFIG_BYTES,
        )
    }

    pub fn load() -> Self {
        let Some(path) = config_path() else {
            let old = old_config_path();
            let mut cfg = config_for_missing_profile(old.as_deref());
            if let Some(old) = old {
                import_old_from(&old, &mut cfg);
            }
            return cfg;
        };
        Self::load_from(&path)
    }

    /// Defers fresh-profile `config.json` fsync until async persistence starts after `first_draw`.
    pub(crate) fn load_deferred_fresh() -> (Self, bool) {
        let Some(path) = config_path() else {
            return (Self::load(), false);
        };
        recovery::load_from_path_deferred_fresh(&path)
    }

    /// Backs up an unloadable file before writing defaults so stored secrets are not overwritten.
    pub(super) fn load_from(path: &std::path::Path) -> Self {
        recovery::load_from_path(path)
    }

    pub fn save(&self) -> std::io::Result<()> {
        crate::persist::ensure_persistence_writes_allowed()?;
        let Some(path) = config_path() else {
            return Ok(());
        };
        self.save_to(&path)
    }

    pub(super) fn save_to(&self, path: &std::path::Path) -> std::io::Result<()> {
        crate::persist::write_config_json(path, self)
    }
}

pub fn default_cookies_file() -> Option<PathBuf> {
    default_ytm_dir().map(|dir| dir.join("cookies.txt"))
}

pub(super) fn validate_external_cookies_file(path: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "cookies file must not be a symlink",
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "cookies file must not be a reparse point",
            ));
        }
    }
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "cookies path is not a regular file",
        ));
    }
    if meta.len() > MAX_COOKIE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "cookies file is too large",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            tracing::warn!(
                "cookies file is readable outside the owner; importing a private external-tool copy"
            );
        }
    }
    Ok(())
}

pub(super) fn import_external_cookies_file(
    source: &Path,
    data_dir: &Path,
) -> std::io::Result<PathBuf> {
    validate_external_cookies_file(source)?;
    let bytes = safe_fs::read_no_symlink_limited(source, MAX_COOKIE_BYTES)?;
    let target = data_dir.join(EXTERNAL_COOKIES_COPY);
    safe_fs::write_private_atomic(&target, &bytes)?;
    Ok(target)
}

pub(super) fn external_cookies_warning(error: &std::io::Error) -> String {
    let reason = match error.kind() {
        std::io::ErrorKind::NotFound => "file was not found",
        std::io::ErrorKind::PermissionDenied => "permission or symlink check failed",
        std::io::ErrorKind::InvalidInput => "path is not a regular file",
        std::io::ErrorKind::InvalidData => "file is too large or invalid",
        _ => "file could not be read or imported",
    };
    format!(
        "Cookies file not used for mpv/yt-dlp: {reason}. Use a real non-symlink cookies.txt under 4 MiB."
    )
}

pub fn default_download_dir() -> PathBuf {
    default_ytm_dir().unwrap_or_else(|| PathBuf::from("yututui"))
}

pub(super) fn normalize_user_dir(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed == "~" {
        return directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
    }
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(base) = directories::BaseDirs::new()
    {
        return Some(base.home_dir().join(rest));
    }
    Some(PathBuf::from(trimmed))
}

pub fn default_recording_dir() -> PathBuf {
    default_ytm_dir()
        .map(|d| d.join("recordings"))
        .unwrap_or_else(|| PathBuf::from("yututui/recordings"))
}

fn default_ytm_dir() -> Option<PathBuf> {
    directories::UserDirs::new()
        .and_then(|u| u.audio_dir().map(std::path::Path::to_path_buf))
        .map(ytm_dir_under_audio_dir)
}

pub(super) fn ytm_dir_under_audio_dir(audio_dir: PathBuf) -> PathBuf {
    audio_dir.join("yututui")
}

pub(crate) fn config_path() -> Option<PathBuf> {
    crate::paths::config_dir().map(|d| d.join("config.json"))
}

/// Read-only language peek used before the writer lease exists; must not migrate or write.
/// Mirrors `Config::effective_language` (`retro_mode` forces English) and falls back to English.
pub fn peek_saved_language() -> crate::i18n::Language {
    config_path()
        .map(|path| peek_saved_language_at(&path))
        .unwrap_or_default()
}

pub(super) fn peek_saved_language_at(path: &std::path::Path) -> crate::i18n::Language {
    #[derive(Default, serde::Deserialize)]
    struct Peek {
        #[serde(default)]
        language: crate::i18n::Language,
        #[serde(default)]
        retro_mode: bool,
    }
    let Ok(bytes) = crate::util::safe_fs::read_no_symlink_limited(path, MAX_CONFIG_BYTES) else {
        return crate::i18n::Language::English;
    };
    let peek: Peek = serde_json::from_slice(&bytes).unwrap_or_default();
    if peek.retro_mode {
        crate::i18n::Language::English
    } else {
        peek.language
    }
}

pub(super) fn old_config_path() -> Option<PathBuf> {
    // Skip legacy `~/.youtube-music-cli` import under `YTM_CONFIG_DIR` or `cfg!(test)`.
    let overridden = std::env::var("YTM_CONFIG_DIR").is_ok_and(|v| !v.trim().is_empty());
    if overridden || cfg!(test) {
        return None;
    }
    directories::BaseDirs::new().map(|d| d.home_dir().join(".youtube-music-cli/config.json"))
}

/// Uninspectable legacy paths count as present so existing users are not shown onboarding.
pub(super) fn config_for_missing_profile(old: Option<&Path>) -> Config {
    let legacy_present = old.is_some_and(|path| match fs::symlink_metadata(path) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(_) => true,
    });
    if legacy_present {
        Config::default()
    } else {
        Config::fresh_install()
    }
}

pub(super) fn import_old_from(path: &std::path::Path, cfg: &mut Config) {
    let Ok(bytes) = crate::util::safe_fs::read_no_symlink_limited(path, MAX_CONFIG_BYTES) else {
        return;
    };
    let Ok(text) = String::from_utf8(bytes) else {
        return;
    };
    let Ok(json) = serde_json::from_slice::<serde_json::Value>(text.as_bytes()) else {
        return;
    };
    if let Some(v) = json.get("volume").and_then(serde_json::Value::as_i64) {
        cfg.volume = v.clamp(0, 100);
    }
    if let Some(c) = json
        .pointer("/youtubeMusic/cookie")
        .and_then(serde_json::Value::as_str)
        && !c.is_empty()
    {
        cfg.cookie = Some(c.to_owned());
    }
    if let Some(d) = json
        .get("downloadDirectory")
        .and_then(serde_json::Value::as_str)
        && !d.is_empty()
    {
        cfg.download_dir = Some(PathBuf::from(d));
    }
}

pub(super) fn parse_netscape_cookies(content: &str) -> String {
    let mut pairs = Vec::new();
    for raw in content.lines() {
        // `#HttpOnly_` lines are real cookies; any other leading `#` is a comment.
        let line = raw.strip_prefix("#HttpOnly_").unwrap_or(raw);
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() < 7 {
            continue;
        }
        // Require exact or subdomain boundary so `evil-youtube.com` is rejected.
        let domain = fields[0].trim_start_matches('.');
        if !(domain == "youtube.com" || domain.ends_with(".youtube.com")) {
            continue;
        }
        let (name, value) = (fields[5].trim(), fields[6].trim());
        // Reject CR/LF/`;` to prevent header-pair injection from crafted cookie files.
        if name.is_empty() || name.contains(['\r', '\n', ';']) || value.contains(['\r', '\n', ';'])
        {
            continue;
        }
        pairs.push(format!("{name}={value}"));
    }
    pairs.join("; ")
}
