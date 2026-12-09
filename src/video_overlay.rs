fn video_overlay_base_args(url: &str, volume_percent: i64) -> Vec<String> {
    let volume_percent = volume_percent.clamp(0, crate::playback_policy::VOLUME_MAX);
    vec![url.to_owned(), format!("--volume={volume_percent}")]
}

/// Omits `--no-config` so user mpv config applies; sets `--keep-open=yes` with `ipc_path` so EOF pauses instead of exiting.
pub fn spawn_video_overlay(
    url: &str,
    cookies: Option<&std::path::Path>,
    layout: crate::config::VideoOverlay,
    volume_percent: i64,
    ipc_path: Option<&str>,
) -> Option<crate::util::process_tree::OwnedProcessTree> {
    if let Err(error) = crate::player::lifetime::ensure_media_start_allowed() {
        tracing::warn!(%error, "refusing video overlay spawn during shutdown");
        return None;
    }
    if let Err(error) = crate::player::mpv::ensure_lifeline_supported() {
        tracing::warn!(%error, "refusing to spawn an unprotected video overlay");
        return None;
    }
    let mut args = video_overlay_base_args(url, volume_percent);
    // Disable mpv >= 0.39 OS media controls so the overlay does not duplicate the audio session.
    if crate::player::mpv::media_controls_flag_supported() {
        args.push("--media-controls=no".to_owned());
    }
    for arg in layout.mpv_window_args() {
        args.push(arg);
    }
    if let Some(path) = ipc_path {
        args.push(format!("--input-ipc-server={path}"));
        args.push("--keep-open=yes".to_owned());
    }
    for arg in crate::tools::mpv_ytdl_raw_option_args(cookies) {
        args.push(arg);
    }
    // Use -append so user mpv script-opts from their config are not overwritten.
    if let Some(sel) = crate::tools::ytdlp_selection()
        && let Some(pin) = sel.pin_for_mpv()
    {
        let pin = pin.canonicalize().unwrap_or_else(|_| pin.to_path_buf());
        args.push(format!(
            "--script-opts-append=ytdl_hook-ytdl_path={}",
            pin.display()
        ));
    }
    crate::player::guardian::spawn(&crate::tools::mpv_program(), args, true)
        .map(crate::util::process_tree::OwnedProcessTree::new_guarded)
        .inspect_err(|error| tracing::warn!(%error, "protected video overlay spawn failed"))
        .ok()
}

#[cfg(test)]
mod tests {
    use super::video_overlay_base_args;

    #[test]
    fn base_args_inherit_live_volume_once_and_clamp() {
        for (input, expected) in [(-1, 0), (0, 0), (37, 37), (100, 100), (101, 100)] {
            let args = video_overlay_base_args("https://example.test/watch", input);
            let expected = format!("--volume={expected}");

            assert_eq!(args, ["https://example.test/watch".to_owned(), expected]);
        }
    }
}
