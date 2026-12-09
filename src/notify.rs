use std::io;
use std::time::Instant;

use crate::terminal_policy::NOTIFICATION_OUTPUT_TIMEOUT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Osc {
    Nine,
    SevenSevenSeven,
    None,
}

#[derive(Clone, Copy, Debug)]
pub struct Notifier {
    osc: Osc,
    /// Requires tmux DCS passthrough (`set -g allow-passthrough on`).
    tmux: bool,
}

impl Notifier {
    pub fn detect() -> Self {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let term = env("TERM").unwrap_or_default();
        let term_program = env("TERM_PROGRAM").unwrap_or_default();
        let tmux = env("TMUX").is_some() || term.starts_with("screen") || term.starts_with("tmux");

        let osc = if env("KITTY_WINDOW_ID").is_some()
            || term.contains("kitty")
            || term_program == "WezTerm"
            || env("WEZTERM_PANE").is_some()
            || env("VTE_VERSION").is_some()
        {
            Osc::SevenSevenSeven
        } else if env("WT_SESSION").is_some_and(|value| !value.is_empty())
            || matches!(
                term_program.as_str(),
                "iTerm.app" | "ghostty" | "Ghostty" | "WarpTerminal" | "Apple_Terminal"
            )
        {
            Osc::Nine
        } else {
            Osc::None
        };
        Self { osc, tmux }
    }

    /// Call between frames only; OSC writes directly to bounded terminal output.
    pub fn emit(&self, title: &str, body: &str) -> io::Result<()> {
        self.emit_until(title, body, Instant::now() + NOTIFICATION_OUTPUT_TIMEOUT)
    }

    pub(crate) fn emit_until(&self, title: &str, body: &str, deadline: Instant) -> io::Result<()> {
        match self.osc {
            Osc::Nine | Osc::SevenSevenSeven => self.emit_osc_until(title, body, deadline),
            Osc::None => {
                emit_native(title.to_owned(), body.to_owned());
                Ok(())
            }
        }
    }

    fn emit_osc_until(&self, title: &str, body: &str, deadline: Instant) -> io::Result<()> {
        let title = sanitize(title);
        let body = sanitize(body);
        let seq = match self.osc {
            Osc::Nine if title.is_empty() => format!("\x1b]9;{body}\x07"),
            Osc::Nine => format!("\x1b]9;{title}: {body}\x07"),
            Osc::SevenSevenSeven => format!("\x1b]777;notify;{title};{body}\x07"),
            Osc::None => return Ok(()),
        };
        let seq = if self.tmux {
            format!("\x1bPtmux;{}\x1b\\", seq.replace('\x1b', "\x1b\x1b"))
        } else {
            seq
        };
        crate::tui::write_control_until("desktop notification", deadline, |out| {
            out.write_all(seq.as_bytes())?;
            out.flush()
        })
    }
}

/// Strips C0 control bytes so BEL/ESC cannot terminate the OSC sequence early.
fn sanitize(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// Native toast on a worker thread (`show()` blocks). Skipped on macOS `panic = "abort"` builds
/// because `NSUserNotification` panics cannot be caught with `catch_unwind` there.
fn emit_native(title: String, body: String) {
    #[cfg(all(target_os = "macos", panic = "abort"))]
    {
        let _ = (title, body);
    }
    #[cfg(not(all(target_os = "macos", panic = "abort")))]
    std::thread::spawn(move || show_native(&title, &body));
}

#[cfg(not(all(target_os = "macos", panic = "abort")))]
fn show_native(title: &str, body: &str) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut n = notify_rust::Notification::new();
        n.appname("YuTuTui!").summary(title).body(body);
        #[cfg(target_os = "windows")]
        {
            // Attribute toast to our AppUserModelId (matching SMTC) rather than PowerShell.
            n.app_id(crate::media::identity::APP_USER_MODEL_ID);
        }
        let _ = n.show();
    }));
}

#[cfg(feature = "desktop")]
pub(crate) fn emit_native_notification(title: &str, body: &str) {
    emit_native(title.to_owned(), body.to_owned());
}

/// Runs synchronously for callers that exit immediately, before a detached thread could deliver.
pub(crate) fn emit_native_notification_blocking(title: &str, body: &str) {
    #[cfg(all(target_os = "macos", panic = "abort"))]
    {
        let _ = (title, body);
    }
    #[cfg(not(all(target_os = "macos", panic = "abort")))]
    show_native(title, body);
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::test_util::env::with_vars;

    const DETECT_ENV: &[(&str, Option<&str>)] = &[
        ("TERM", None),
        ("TERM_PROGRAM", None),
        ("TMUX", None),
        ("KITTY_WINDOW_ID", None),
        ("WEZTERM_PANE", None),
        ("VTE_VERSION", None),
        ("WT_SESSION", None),
    ];

    fn with_detect_env<T>(vars: &[(&str, Option<&str>)], f: impl FnOnce() -> T) -> T {
        let mut scoped = DETECT_ENV.to_vec();
        scoped.extend_from_slice(vars);
        with_vars(&scoped, f)
    }

    #[test]
    fn detect_maps_terminal_environment_to_osc_capability() {
        with_detect_env(&[], || {
            let none = Notifier::detect();
            assert_eq!(none.osc, Osc::None);
            assert!(!none.tmux);
        });

        with_detect_env(&[("KITTY_WINDOW_ID", Some("1"))], || {
            assert_eq!(Notifier::detect().osc, Osc::SevenSevenSeven);
        });

        with_detect_env(&[("TERM_PROGRAM", Some("WezTerm"))], || {
            assert_eq!(Notifier::detect().osc, Osc::SevenSevenSeven);
        });
        with_detect_env(&[("TERM_PROGRAM", Some("Apple_Terminal"))], || {
            assert_eq!(Notifier::detect().osc, Osc::Nine);
        });

        with_detect_env(&[("WT_SESSION", Some("abc"))], || {
            assert_eq!(Notifier::detect().osc, Osc::Nine);
        });

        with_detect_env(&[("TERM", Some("screen-256color"))], || {
            let tmux = Notifier::detect();
            assert_eq!(tmux.osc, Osc::None);
            assert!(tmux.tmux);
        });
    }

    #[test]
    fn sanitize_strips_control_bytes_but_keeps_text() {
        assert_eq!(sanitize("Title\x1b]9;evil\x07\nBody"), "Title]9;evilBody");
        assert_eq!(sanitize("plain text"), "plain text");
    }
}
