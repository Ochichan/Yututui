#[cfg(any(target_os = "macos", target_os = "windows"))]
mod native_menu;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod tray_log;

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod panel_window;

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(any(target_os = "macos", target_os = "windows"))]
pub(crate) fn next_webview_generation() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};

    // Process-global so destroyed and recreated panel hosts never alias generation ids.
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Explicit WebView2 user-data dir so read-only install dirs do not break environment creation.
#[cfg(target_os = "windows")]
pub(crate) fn shared_web_context() -> std::io::Result<wry::WebContext> {
    let directory = crate::desktop::persistence::webview_data_dir()?;
    Ok(wry::WebContext::new(Some(directory)))
}

#[cfg(all(test, any(target_os = "macos", target_os = "windows")))]
mod tests {
    use super::next_webview_generation;

    #[test]
    fn webview_generations_are_unique_across_host_recreation() {
        let first = next_webview_generation();
        let second = next_webview_generation();
        assert_ne!(first, second);
        assert_ne!(first, 0);
        assert_ne!(second, 0);
    }
}
