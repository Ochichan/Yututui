pub mod env;

/// Runs `f` with `YTM_DATA_DIR` and `YTM_CACHE_DIR` pointed at directories no other test uses.
///
/// Under `#[cfg(test)]` every store resolves inside one process-wide sandbox, so each test that
/// writes through a real store shares the same files — `<data dir>/playlists.json` and
/// `<cache dir>/session.json` in particular. Two tests interleaving a load-modify-save there lose
/// one of the writes, which surfaces as an assertion that a playlist the test had just created is
/// missing. It only reproduces under load, which is why it looked like a platform flake on CI
/// rather than a shared-state bug.
///
/// The cache half matters for a second reason. On Windows a concurrent atomic replace of the same
/// file can fail outright, and a daemon command whose save fails does not merely lose a write: the
/// engine replaces its success-shaped response with `durability_unconfirmed`, while the App owner
/// has no such gate and still reports success. In the App/daemon parity tests that reads as the
/// two owners disagreeing about a queue edit — a projection divergence that never happened.
///
/// The overrides are thread-scoped by `paths::env_dir`, so they isolate the calling test without
/// changing what parallel readers on other threads see.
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

/// Longest path `isolated_socket_path` will spend: under the shortest platform cap for
/// `sun_path` (104 on macOS, 108 on Linux) with room to spare for the trailing NUL.
#[cfg(test)]
const MAX_SOCKET_PATH_LEN: usize = 100;

/// A filesystem endpoint for a test that binds a local socket, unique on every call.
///
/// Uniqueness comes from the counter, never from `label`: two tests that happen to pick the same
/// label still get separate paths. Hand-picked labels were the only thing keeping these apart
/// before, and when two of them collided the pair raced on bind and one panicked with
/// `AddrInUse` — a failure that only reproduces under the parallel suite, so it read as CI
/// flakiness rather than as a name clash.
///
/// `label` is truncated to whatever room is left, because a Unix socket path is capped at 104
/// bytes by `sun_path` and the per-user temp dir on macOS already spends 48 of them. The pid and
/// the counter are what make the path unique, so they are never the part that gives way.
#[cfg(test)]
pub fn isolated_socket_path(label: &str) -> String {
    const PREFIX: &str = "ytt-";

    let dir = std::env::temp_dir();
    let suffix = format!("-{}.sock", unique_socket_tag(""));
    let room =
        MAX_SOCKET_PATH_LEN.saturating_sub(dir.as_os_str().len() + 1 + PREFIX.len() + suffix.len());
    // Bytes, not chars: `room` is a byte budget, and taking `room` characters of a multi-byte
    // label would spend up to four times it. Cut on a char boundary so the result stays valid.
    let label: String = label
        .char_indices()
        .take_while(|(offset, ch)| offset + ch.len_utf8() <= room)
        .map(|(_, ch)| ch)
        .collect();

    let path = dir.join(format!("{PREFIX}{label}{suffix}"));
    // A recycled pid can leave a previous run's file here, and bind fails on a stale one.
    let _ = std::fs::remove_file(&path);
    path.to_string_lossy().into_owned()
}

/// The unique part of a test socket name, for endpoints that are not filesystem paths.
///
/// Windows named pipes have no `sun_path` budget to stay under, so they take the tag directly
/// instead of going through [`isolated_socket_path`]. Both share one counter so a process cannot
/// hand out the same tag twice.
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

/// Drives `future` to completion with isolated data and cache directories installed.
///
/// The env overrides and the thread-scoped flag that exposes them both live on one thread, so the
/// future has to run there too: a current-thread runtime built inside the scope. Tests needing
/// this cannot stay `#[tokio::test]`, whose runtime is created outside any scope we control.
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
