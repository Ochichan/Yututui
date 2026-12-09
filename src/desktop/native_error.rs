pub fn show(title: &str, message: &str) {
    #[cfg(windows)]
    show_windows(title, message);
    #[cfg(target_os = "macos")]
    show_macos(title, message);
    #[cfg(all(not(windows), not(target_os = "macos")))]
    eprintln!("{title}: {message}");
}

pub fn notify(title: &str, message: &str) {
    crate::notify::emit_native_notification(title, message);
}

#[cfg(windows)]
fn show_windows(title: &str, message: &str) {
    let title = title.encode_utf16().chain([0]).collect::<Vec<_>>();
    let message = message.encode_utf16().chain([0]).collect::<Vec<_>>();
    crate::desktop::platform::windows::show_native_error(&title, &message);
}

#[cfg(target_os = "macos")]
fn show_macos(title: &str, message: &str) {
    use std::process::Command;

    // Pass text via argv to avoid AppleScript injection; works before the AppKit loop starts.
    let status = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "display alert (item 1 of argv) message (item 2 of argv) as critical",
            "-e",
            "end run",
            "--",
            title,
            message,
        ])
        .status();
    if !status.is_ok_and(|status| status.success()) {
        eprintln!("{title}: {message}");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn module_is_linked_without_showing_a_dialog() {
        let show: fn(&str, &str) = super::show;
        let notify: fn(&str, &str) = super::notify;
        let _ = show;
        let _ = notify;
    }
}
