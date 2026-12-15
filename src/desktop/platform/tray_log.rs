use std::panic;

pub(super) fn init_file_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let dir = crate::desktop::persistence::cache_dir()?;
    if let Err(e) = crate::util::safe_fs::ensure_private_dir(&dir) {
        report_error(format_args!(
            "could not create log directory {}: {e}",
            dir.display()
        ));
        return None;
    }

    let guard = crate::logging::init_named(&dir, "yututray.log");
    if guard.is_some() {
        tracing::info!(
            target: "ytt_tray",
            path = %dir.join("yututray.log").display(),
            "yututray logging initialized"
        );
    }
    guard
}

pub(super) fn install_tray_panic_hook() {
    // Mirror panics synchronously to disk because panic = "abort" skips tracing-appender flush.
    let panic_log =
        crate::desktop::persistence::cache_dir().map(|dir| dir.join("yututray-panic.jsonl"));
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        tracing::error!(target: "ytt_tray", panic = %info, "yututray panic");
        if let Some(path) = &panic_log {
            let unix_secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|elapsed| elapsed.as_secs())
                .unwrap_or_default();
            let record = serde_json::json!({
                "unix": unix_secs,
                "process": "yututray",
                "panic": info.to_string(),
            });
            let _ = crate::util::safe_fs::append_private_jsonl(path, &record.to_string());
        }
        previous(info);
    }));
}

pub(super) fn report_error(message: impl std::fmt::Display) {
    let message = message.to_string();
    tracing::error!(target: "ytt_tray", "yututray: {message}");
    #[cfg(debug_assertions)]
    eprintln!("yututray: {message}");
}

pub(super) fn report_command_error(message: impl std::fmt::Display) {
    let message = message.to_string();
    report_error(&message);
    crate::desktop::native_error::notify("YuTuTui! command failed", &message);
}
