//! Central config/data/cache path resolution with env overrides and `#[cfg(test)]` sandboxing.

use std::path::PathBuf;

fn env_dir(name: &str) -> Option<PathBuf> {
    // Expose env overrides only to the test thread that installed them; other threads stay sandboxed.
    #[cfg(test)]
    if !crate::test_util::env::scoped_mutation_active() {
        return None;
    }
    let raw = std::env::var(name).ok()?;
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

#[cfg(test)]
pub(crate) fn test_base() -> PathBuf {
    use std::sync::OnceLock;
    static BASE: OnceLock<PathBuf> = OnceLock::new();
    BASE.get_or_init(|| {
        let base = std::env::temp_dir().join(format!("yututui-test-{}", std::process::id()));
        // Clear leftovers in case this PID was recycled from an earlier test run.
        let _ = std::fs::remove_dir_all(&base);
        base
    })
    .clone()
}

pub fn config_dir() -> Option<PathBuf> {
    if let Some(dir) = env_dir("YTM_CONFIG_DIR") {
        return Some(dir);
    }
    #[cfg(test)]
    {
        Some(test_base().join("config"))
    }
    #[cfg(not(test))]
    {
        directories::ProjectDirs::from("", "", "yututui").map(|d| d.config_dir().to_path_buf())
    }
}

pub fn data_dir() -> Option<PathBuf> {
    if let Some(dir) = env_dir("YTM_DATA_DIR") {
        return Some(dir);
    }
    #[cfg(test)]
    {
        Some(test_base().join("data"))
    }
    #[cfg(not(test))]
    {
        directories::ProjectDirs::from("", "", "yututui").map(|d| d.data_dir().to_path_buf())
    }
}

/// Uses the `"ytm-tui"` app directory by default to preserve existing local-media indexes.
pub fn local_index_data_dir() -> Option<PathBuf> {
    if let Some(dir) = env_dir("YTM_DATA_DIR") {
        return Some(dir);
    }
    #[cfg(test)]
    {
        Some(test_base().join("data"))
    }
    #[cfg(not(test))]
    {
        directories::ProjectDirs::from("", "", "ytm-tui").map(|d| d.data_dir().to_path_buf())
    }
}

pub fn cache_dir() -> Option<PathBuf> {
    if let Some(dir) = env_dir("YTM_CACHE_DIR") {
        return Some(dir);
    }
    #[cfg(test)]
    {
        Some(test_base().join("cache"))
    }
    #[cfg(not(test))]
    {
        directories::ProjectDirs::from("", "", "yututui").map(|d| d.cache_dir().to_path_buf())
    }
}
