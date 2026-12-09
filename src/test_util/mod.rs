pub mod env;

/// Runs `f` with thread-scoped, per-call `YTM_DATA_DIR` and `YTM_CACHE_DIR` temp dirs.
#[cfg(test)]
pub fn with_isolated_data_dir<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let (data, cache) = isolated_dir_pair(label);
    env::with_vars(
        &[
            ("YTM_DATA_DIR", Some(&*data.to_string_lossy())),
            ("YTM_CACHE_DIR", Some(&*cache.to_string_lossy())),
        ],
        f,
    )
}

#[cfg(test)]
fn isolated_dir_pair(label: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let base = crate::paths::test_base();
    let data = base.join(format!("isolated-data-{label}-{sequence}"));
    let cache = base.join(format!("isolated-cache-{label}-{sequence}"));
    std::fs::create_dir_all(&data).expect("create the isolated test data directory");
    std::fs::create_dir_all(&cache).expect("create the isolated test cache directory");
    (data, cache)
}

/// Leaves room under the shortest `sun_path` cap (104B macOS, 108B Linux) plus NUL.
#[cfg(test)]
const MAX_SOCKET_PATH_LEN: usize = 100;

/// Unique socket path capped to `sun_path`; truncates `label` while preserving pid and counter.
#[cfg(test)]
pub fn isolated_socket_path(label: &str) -> String {
    const PREFIX: &str = "ytt-";

    let dir = std::env::temp_dir();
    let suffix = format!("-{}.sock", unique_socket_tag(""));
    let room =
        MAX_SOCKET_PATH_LEN.saturating_sub(dir.as_os_str().len() + 1 + PREFIX.len() + suffix.len());
    // `room` is a byte budget; truncate on a UTF-8 char boundary.
    let label: String = label
        .char_indices()
        .take_while(|(offset, ch)| offset + ch.len_utf8() <= room)
        .map(|(_, ch)| ch)
        .collect();

    let path = dir.join(format!("{PREFIX}{label}{suffix}"));
    // Remove stale file left by a recycled pid before bind.
    let _ = std::fs::remove_file(&path);
    path.to_string_lossy().into_owned()
}

/// Process-unique socket tag (used directly by Windows named pipes).
#[cfg(test)]
pub fn unique_socket_tag(label: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    if label.is_empty() {
        format!("{pid}-{sequence}")
    } else {
        format!("{label}-{pid}-{sequence}")
    }
}

/// Runs `future` on a current-thread runtime inside `with_isolated_data_dir` so thread-scoped env overrides stay visible.
#[cfg(test)]
pub fn block_on_isolated<F: std::future::Future>(label: &str, future: F) -> F::Output {
    with_isolated_data_dir(label, || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("build the isolated test runtime")
            .block_on(future)
    })
}
