use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use anyhow::{Context, Result, bail};

use crate::config::MpvAudioRuntimeConfig;
#[cfg(unix)]
use crate::util::runtime;

// Even with --no-config --no-video, modern mpv loads built-in Lua UI scripts; disable to cut RAM/startup.
const HEADLESS_AUDIO_FLAGS: &[&str] = &[
    "--osc=no",
    "--osd-level=0",
    "--video-osd=no",
    "--load-stats-overlay=no",
    "--load-console=no",
    "--load-auto-profiles=no",
    "--load-select=no",
    "--load-positioning=no",
    "--load-commands=no",
    "--load-context-menu=no",
    "--sub-auto=no",
    "--no-sub",
    "--no-input-default-bindings",
    #[cfg(target_os = "macos")]
    "--input-media-keys=no",
    #[cfg(target_os = "macos")]
    "--macos-app-activation-policy=prohibited",
];
const HEADLESS_AUDIO_CACHE_KEY: &str = "__yututui_headless_audio_v2";

type BinaryKey = (String, Option<super::mpv_probe_cache::BinaryStamp>);

static FLAG_CACHE: Mutex<Option<HashMap<(BinaryKey, String), bool>>> = Mutex::new(None);
static LIFELINE_CACHE: Mutex<Option<(BinaryKey, bool)>> = Mutex::new(None);
static BATCH_REJECTED: Mutex<Option<BinaryKey>> = Mutex::new(None);
static WARM_PROBE_LOCK: Mutex<()> = Mutex::new(());

const MODERN_CACHE_FLAGS: &[&str] = &[
    "--demuxer-cache-dir=.",
    "--demuxer-cache-unlink-files=immediate",
    "--cache-on-disk=no",
];

fn binary_key(program: &str, stamp: &Option<super::mpv_probe_cache::BinaryStamp>) -> BinaryKey {
    (program.to_owned(), stamp.clone())
}

fn cache_flag_in_memory(key: &BinaryKey, flag: &str, supported: bool) {
    let mut cache = FLAG_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache
        .get_or_insert_with(HashMap::new)
        .insert((key.clone(), flag.to_owned()), supported);
}

fn lookup_flag_in_memory(key: &BinaryKey, flag: &str) -> Option<bool> {
    let mut cache = FLAG_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cache
        .get_or_insert_with(HashMap::new)
        .get(&(key.clone(), flag.to_owned()))
        .copied()
}

fn cache_lifeline_in_memory(key: &BinaryKey, supported: bool) {
    let mut cached = LIFELINE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    *cached = Some((key.clone(), supported));
}

fn lookup_lifeline_in_memory(key: &BinaryKey) -> Option<bool> {
    let cached = LIFELINE_CACHE.lock().unwrap_or_else(|e| e.into_inner());
    cached
        .as_ref()
        .and_then(|(cached_key, supported)| (cached_key == key).then_some(*supported))
}

fn batch_was_rejected(key: &BinaryKey) -> bool {
    let rejected = BATCH_REJECTED.lock().unwrap_or_else(|e| e.into_inner());
    rejected.as_ref() == Some(key)
}

fn record_batch_rejected(key: &BinaryKey) {
    let mut rejected = BATCH_REJECTED.lock().unwrap_or_else(|e| e.into_inner());
    *rejected = Some(key.clone());
}

/// Batches startup capability probes into one spawn under `WARM_PROBE_LOCK`; falls back individually on old mpv.
pub fn warm_startup_probes(check_stream_record: bool) -> bool {
    let _probe_guard = WARM_PROBE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let program = crate::tools::mpv_program();
    if !crate::deps::on_path(&program) {
        return false;
    }
    let stamp = super::mpv_probe_cache::capture_stamp(&program);
    let key = binary_key(&program, &stamp);
    if lookup_lifeline_in_memory(&key).is_some()
        && let Some(sr_ok) = lookup_flag_in_memory(&key, "--stream-record=")
        && lookup_flag_in_memory(&key, "--media-controls=no").is_some()
        && lookup_flag_in_memory(&key, HEADLESS_AUDIO_CACHE_KEY).is_some()
        && MODERN_CACHE_FLAGS
            .iter()
            .all(|flag| lookup_flag_in_memory(&key, flag).is_some())
    {
        return check_stream_record && sr_ok;
    }

    if let Some(ref stamp) = stamp
        && let Some((lifeline, flags)) = super::mpv_probe_cache::lookup_all(stamp)
        && let Some(lifeline_ok) = lifeline
        && let Some(&sr_ok) = flags.get("--stream-record=")
        && let Some(&mc_ok) = flags.get("--media-controls=no")
        && let Some(&headless_ok) = flags.get(HEADLESS_AUDIO_CACHE_KEY)
        && MODERN_CACHE_FLAGS
            .iter()
            .all(|flag| flags.contains_key(*flag))
    {
        cache_lifeline_in_memory(&key, lifeline_ok);
        cache_flag_in_memory(&key, "--stream-record=", sr_ok);
        cache_flag_in_memory(&key, "--media-controls=no", mc_ok);
        cache_flag_in_memory(&key, HEADLESS_AUDIO_CACHE_KEY, headless_ok);
        for &flag in MODERN_CACHE_FLAGS {
            cache_flag_in_memory(&key, flag, flags[flag]);
        }
        return check_stream_record && sr_ok;
    }

    if !batch_was_rejected(&key) {
        let mut args =
            Vec::with_capacity(HEADLESS_AUDIO_FLAGS.len() + MODERN_CACHE_FLAGS.len() + 4);
        args.push("--no-config".to_owned());
        args.push("--stream-record=".to_owned());
        args.push("--media-controls=no".to_owned());
        for &flag in MODERN_CACHE_FLAGS {
            args.push(flag.to_owned());
        }
        for &flag in HEADLESS_AUDIO_FLAGS {
            args.push(flag.to_owned());
        }
        args.push("--version".to_owned());

        if let Ok(out) =
            super::guardian::probe(&program, args, std::time::Duration::from_secs(5), 64 * 1024)
            && let Some(success) = out.decided_success()
        {
            if success {
                cache_lifeline_in_memory(&key, true);
                cache_flag_in_memory(&key, "--stream-record=", true);
                cache_flag_in_memory(&key, "--media-controls=no", true);
                cache_flag_in_memory(&key, HEADLESS_AUDIO_CACHE_KEY, true);
                for &flag in MODERN_CACHE_FLAGS {
                    cache_flag_in_memory(&key, flag, true);
                }
                if let Some(ref stamp) = stamp {
                    super::mpv_probe_cache::store_batch(
                        &program,
                        stamp,
                        Some(true),
                        &[
                            ("--stream-record=", true),
                            ("--media-controls=no", true),
                            (HEADLESS_AUDIO_CACHE_KEY, true),
                            ("--demuxer-cache-dir=.", true),
                            ("--demuxer-cache-unlink-files=immediate", true),
                            ("--cache-on-disk=no", true),
                        ],
                    );
                }
                return check_stream_record;
            }
            record_batch_rejected(&key);
        }
    }

    let _ = lifeline_supported();
    let sr_ok = check_stream_record && stream_record_supported();
    let _ = media_controls_flag_supported();
    let _ = headless_audio_flags_supported();
    sr_ok
}

#[derive(Clone, Copy)]
enum Capability<'a> {
    Flag(&'a str),
    Lifeline,
}

fn cached_capability(
    key: &BinaryKey,
    capability: Capability<'_>,
    probe: impl FnOnce() -> Result<super::guardian::ProbeOutput>,
) -> bool {
    use super::mpv_probe_cache;

    let (program, stamp) = key;
    let memory = match capability {
        Capability::Flag(flag) => lookup_flag_in_memory(key, flag),
        Capability::Lifeline => lookup_lifeline_in_memory(key),
    };
    if let Some(supported) = memory {
        return supported;
    }
    let disk = stamp.as_ref().and_then(|stamp| match capability {
        Capability::Flag(flag) => mpv_probe_cache::lookup_flag(stamp, flag),
        Capability::Lifeline => mpv_probe_cache::lookup_lifeline(stamp),
    });
    let supported = if let Some(supported) = disk {
        supported
    } else {
        // A timeout or guardian error says nothing about the executable's capabilities.
        let Some(supported) = probe().ok().and_then(|out| out.decided_success()) else {
            return false;
        };
        if let Some(stamp) = stamp {
            match capability {
                Capability::Flag(flag) => {
                    mpv_probe_cache::store_flag(program, stamp, flag, supported)
                }
                Capability::Lifeline => mpv_probe_cache::store_lifeline(program, stamp, supported),
            }
        }
        supported
    };
    match capability {
        Capability::Flag(flag) => cache_flag_in_memory(key, flag, supported),
        Capability::Lifeline => cache_lifeline_in_memory(key, supported),
    }
    supported
}

fn capability_supported(capability: Capability<'_>, flags: &[&str]) -> bool {
    let program = crate::tools::mpv_program();
    if !crate::deps::on_path(&program) {
        return false;
    }
    let stamp = super::mpv_probe_cache::capture_stamp(&program);
    let key = (program, stamp);
    cached_capability(&key, capability, || {
        let mut args = Vec::with_capacity(flags.len() + 2);
        if !flags.is_empty() {
            args.push("--no-config".to_owned());
            args.extend(flags.iter().map(|flag| (*flag).to_owned()));
        }
        args.push("--version".to_owned());
        super::guardian::probe(&key.0, args, std::time::Duration::from_secs(5), 64 * 1024)
    })
}

pub fn headless_audio_flags_supported() -> bool {
    capability_supported(
        Capability::Flag(HEADLESS_AUDIO_CACHE_KEY),
        HEADLESS_AUDIO_FLAGS,
    )
}

pub fn flag_supported(flag: &str) -> bool {
    capability_supported(Capability::Flag(flag), &[flag])
}

/// POSIX requires mpv >= 0.33 (`--input-ipc-client=fd://`); Windows uses nested Job Objects.
pub fn lifeline_supported() -> bool {
    #[cfg(any(unix, windows))]
    {
        // The guardian injects the POSIX lifeline before --version.
        capability_supported(Capability::Lifeline, &[])
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

pub fn ensure_lifeline_supported() -> Result<()> {
    let program = crate::tools::mpv_program();
    if !crate::deps::on_path(&program) {
        bail!("mpv is not installed or not executable: {program}");
    }
    if !lifeline_supported() {
        #[cfg(unix)]
        bail!(
            "mpv lifetime protection unavailable: POSIX playback requires mpv 0.33 or newer \
             with --input-ipc-client=fd:// support"
        );
        #[cfg(windows)]
        bail!(
            "mpv lifetime protection unavailable: Windows outer/inner Job Object guardian \
             setup or the guarded mpv probe failed"
        );
        #[cfg(not(any(unix, windows)))]
        bail!("mpv lifetime protection unavailable on this platform");
    }
    Ok(())
}

pub fn version_line(program: &str) -> Option<String> {
    if !crate::deps::on_path(program) {
        return None;
    }
    let out = super::guardian::probe(
        program,
        vec!["--version".to_owned()],
        std::time::Duration::from_secs(5),
        64 * 1024,
    )
    .ok()?;
    if out.decided_success() != Some(true) {
        return None;
    }
    let stdout = String::from_utf8(out.into_stdout()).ok()?;
    stdout.lines().next().map(str::to_owned)
}

/// mpv >= 0.39 registers its own OS media session by default; disable so `crate::media` owns it.
pub fn media_controls_flag_supported() -> bool {
    flag_supported("--media-controls=no")
}

pub fn stream_record_supported() -> bool {
    flag_supported("--stream-record=")
}

pub fn ipc_path() -> Result<String> {
    let pid = std::process::id();
    #[cfg(windows)]
    {
        Ok(format!(r"\\.\pipe\yututui-mpv-{pid}"))
    }
    #[cfg(unix)]
    {
        Ok(runtime::app_runtime_dir()
            .context("prepare mpv IPC runtime dir")?
            .join(format!("yututui-mpv-{pid}.sock"))
            .to_string_lossy()
            .into_owned())
    }
}

pub fn video_ipc_path(generation: u64) -> Result<String> {
    let pid = std::process::id();
    #[cfg(windows)]
    {
        Ok(format!(r"\\.\pipe\yututui-mpv-video-{pid}-{generation}"))
    }
    #[cfg(unix)]
    {
        Ok(runtime::app_runtime_dir()
            .context("prepare mpv IPC runtime dir")?
            .join(format!("yututui-mpv-video-{pid}-{generation}.sock"))
            .to_string_lossy()
            .into_owned())
    }
}

pub fn deck_ipc_path(generation: u64) -> Result<String> {
    let pid = std::process::id();
    #[cfg(windows)]
    {
        Ok(format!(r"\\.\pipe\yututui-mpv-deck-{pid}-{generation}"))
    }
    #[cfg(unix)]
    {
        Ok(runtime::app_runtime_dir()
            .context("prepare mpv IPC runtime dir")?
            .join(format!("yututui-mpv-deck-{pid}-{generation}.sock"))
            .to_string_lossy()
            .into_owned())
    }
}

pub fn second_deck_supported() -> bool {
    crate::deps::on_path(&crate::tools::mpv_program()) && lifeline_supported()
}

pub(crate) fn spawn(
    ipc_path: &str,
    cookies_file: Option<&Path>,
    gapless: bool,
    audio: &MpvAudioRuntimeConfig,
    managed_cache_args: &[String],
) -> Result<super::guardian::GuardedSpawn> {
    super::lifetime::ensure_media_start_allowed()?;
    ensure_lifeline_supported()?;
    let environment_extra = std::env::var("YTM_MPV_EXTRA").ok();
    let args = shared_spawn_args(
        ipc_path,
        cookies_file,
        gapless,
        audio,
        managed_cache_args,
        environment_extra.as_deref(),
    );

    super::guardian::spawn(&crate::tools::mpv_program(), args, false)
        .context("failed to spawn protected mpv")
}

fn shared_spawn_args(
    ipc_path: &str,
    cookies_file: Option<&Path>,
    gapless: bool,
    audio: &MpvAudioRuntimeConfig,
    managed_cache_args: &[String],
    environment_extra: Option<&str>,
) -> Vec<String> {
    let mut args = vec![
        "--no-video".to_owned(),
        "--no-terminal".to_owned(),
        "--idle=yes".to_owned(),
        // Keep ended files open so eof-reached fires reliably (mpv 0.32 end-file omitted reason).
        "--keep-open=yes".to_owned(),
        "--no-config".to_owned(),
        "--audio-display=no".to_owned(),
        if gapless {
            "--gapless-audio=yes".to_owned()
        } else {
            "--gapless-audio=no".to_owned()
        },
        // Use --cache=auto to avoid copying local files into RAM unless user requested --cache-on-disk.
        if explicit_disk_cache_requested(&audio.extra_args, environment_extra) {
            "--cache=yes".to_owned()
        } else {
            "--cache=auto".to_owned()
        },
        format!("--input-ipc-server={ipc_path}"),
    ];
    if headless_audio_flags_supported() {
        for &flag in HEADLESS_AUDIO_FLAGS {
            args.push(flag.to_owned());
        }
    }
    args.extend(structured_audio_args(audio));
    if audio.long_form_seek_optimization == crate::config::LongFormSeekOptimization::Off
        && !explicit_disk_cache_requested(&audio.extra_args, environment_extra)
    {
        args.push("--cache-secs=120".to_owned());
    }

    // Precedes user extra_args/YTM_MPV_EXTRA so last-option-wins overrides remain authoritative.
    for arg in managed_cache_args {
        args.push(arg.clone());
    }

    // Restrict ytdl_hook fallback to audio so watch URLs do not build video+audio EDLs.
    args.push("--ytdl-format=bestaudio/best[acodec!=none]/best".to_owned());

    for arg in crate::tools::mpv_ytdl_raw_option_args(cookies_file) {
        args.push(arg);
    }

    if let Some(sel) = crate::tools::ytdlp_selection()
        && let Some(pin) = sel.pin_for_mpv()
    {
        let pin = pin.canonicalize().unwrap_or_else(|_| pin.to_path_buf());
        tracing::info!(
            source = sel.source.label(),
            path = %pin.display(),
            "mpv ytdl_hook pinned"
        );
        // Use -append so a comma in the yt-dlp path is not parsed as an option separator.
        args.push(format!(
            "--script-opts-append=ytdl_hook-ytdl_path={}",
            pin.display()
        ));
    }

    if media_controls_flag_supported() {
        args.push("--media-controls=no".to_owned());
    }

    for arg in &audio.extra_args {
        args.push(arg.clone());
    }

    if let Some(extra) = environment_extra {
        for a in split_shell_like(extra) {
            args.push(a);
        }
    }
    args
}

fn explicit_disk_cache_requested(audio_extra: &[String], environment_extra: Option<&str>) -> bool {
    let mut disk_cache_enabled = false;
    let mut explicit_cache = false;
    let env_tokens = environment_extra.map(split_shell_like).unwrap_or_default();
    for raw in audio_extra
        .iter()
        .map(String::as_str)
        .chain(env_tokens.iter().map(String::as_str))
    {
        let Some(opt) = raw
            .trim()
            .strip_prefix('-')
            .map(|s| s.trim_start_matches('-'))
        else {
            continue;
        };
        let (negated, rest) = match opt.strip_prefix("no-") {
            Some(r) => (true, r),
            None => (false, opt),
        };
        let (name, val) = rest
            .split_once('=')
            .map_or((rest, None), |(k, v)| (k, Some(v)));
        let norm = name.replace('_', "-").to_ascii_lowercase();
        match norm.as_str() {
            "cache-on-disk" => {
                disk_cache_enabled = if negated {
                    false
                } else {
                    !matches!(
                        val.map(|v| v.trim().to_ascii_lowercase()).as_deref(),
                        Some("no" | "false" | "0" | "off")
                    )
                };
            }
            "cache" => {
                explicit_cache = true;
            }
            _ => {}
        }
    }
    disk_cache_enabled && !explicit_cache
}

/// When set, bypass direct InnerTube resolution so mpv's `ytdl_hook` honors the user's format.
pub(crate) fn explicit_ytdl_format_requested(
    audio_extra: &[String],
    environment_extra: Option<&str>,
) -> bool {
    let env_tokens = environment_extra.map(split_shell_like).unwrap_or_default();
    let mut explicit = false;
    for raw in audio_extra
        .iter()
        .map(String::as_str)
        .chain(env_tokens.iter().map(String::as_str))
    {
        let Some(opt) = raw
            .trim()
            .strip_prefix('-')
            .map(|s| s.trim_start_matches('-'))
        else {
            continue;
        };
        let (negated, rest) = match opt.strip_prefix("no-") {
            Some(r) => (true, r),
            None => (false, opt),
        };
        let (name, val) = rest
            .split_once('=')
            .map_or((rest, None), |(k, v)| (k, Some(v)));
        if name.replace('_', "-").eq_ignore_ascii_case("ytdl-format") {
            explicit = if negated {
                false
            } else {
                !matches!(val.map(str::trim), Some(""))
            };
        }
    }
    explicit
}

pub(crate) fn spawn_standby(
    ipc_path: &str,
    cookies_file: Option<&Path>,
    audio: &MpvAudioRuntimeConfig,
    managed_cache_args: &[String],
) -> Result<super::guardian::GuardedSpawn> {
    super::lifetime::ensure_media_start_allowed()?;
    ensure_lifeline_supported()?;
    let environment_extra = std::env::var("YTM_MPV_EXTRA").ok();
    let args = standby_spawn_args(
        ipc_path,
        cookies_file,
        audio,
        managed_cache_args,
        environment_extra.as_deref(),
    );

    super::guardian::spawn(&crate::tools::mpv_program(), args, false)
        .context("failed to spawn protected standby mpv")
}

fn standby_spawn_args(
    ipc_path: &str,
    cookies_file: Option<&Path>,
    audio: &MpvAudioRuntimeConfig,
    managed_cache_args: &[String],
    environment_extra: Option<&str>,
) -> Vec<String> {
    let mut args = shared_spawn_args(
        ipc_path,
        cookies_file,
        false,
        audio,
        managed_cache_args,
        environment_extra,
    );
    if flag_supported("--audio-exclusive=no") {
        args.push("--audio-exclusive=no".to_owned());
    }
    args.push("--volume=0".to_owned());
    args
}

pub(crate) fn structured_audio_args(audio: &MpvAudioRuntimeConfig) -> Vec<String> {
    let mut args = vec!["--audio-fallback-to-null=yes".to_owned()];
    if let Some(device) = &audio.device {
        args.push(format!("--audio-device={device}"));
    } else if let Some(output) = &audio.output {
        args.push(format!("--ao={output}"));
    }
    args.push(format!("--demuxer-max-bytes={}", audio.cache_forward));
    args.push(format!("--demuxer-max-back-bytes={}", audio.cache_back));
    args
}

fn split_shell_like(s: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut in_arg = false;
    let mut quote: Option<char> = None;
    for ch in s.chars() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
                in_arg = true;
            }
            None if ch.is_whitespace() => {
                if in_arg {
                    args.push(std::mem::take(&mut cur));
                    in_arg = false;
                }
            }
            None => {
                cur.push(ch);
                in_arg = true;
            }
        }
    }
    if in_arg || quote.is_some() {
        args.push(cur);
    }
    args
}

#[cfg(test)]
mod tests {
    use super::{
        explicit_ytdl_format_requested, shared_spawn_args, split_shell_like, standby_spawn_args,
    };
    use crate::config::MpvAudioRuntimeConfig;
    use std::path::Path;

    #[test]
    fn transient_probes_retry_for_the_same_binary_and_cache_only_decided_exits() {
        use super::{Capability, HEADLESS_AUDIO_CACHE_KEY, cached_capability};
        use crate::player::guardian::ProbeOutput;

        for (flag, verdict) in [("--test-probe", false), (HEADLESS_AUDIO_CACHE_KEY, true)] {
            let key = ("probe-retry-test".to_owned(), None);
            let capability = Capability::Flag(flag);
            for failure in [
                Ok(ProbeOutput::from_response(false, true, Vec::new())),
                Err(anyhow::anyhow!("guardian unavailable")),
            ] {
                assert!(!cached_capability(&key, capability, || failure));
                assert_eq!(super::lookup_flag_in_memory(&key, flag), None);
            }
            assert_eq!(
                cached_capability(&key, capability, || {
                    Ok(ProbeOutput::from_response(true, verdict, Vec::new()))
                }),
                verdict
            );
            assert_eq!(
                cached_capability(&key, capability, || panic!("cached exit was retried")),
                verdict
            );
        }
    }

    #[test]
    fn lifeline_timeout_does_not_install_a_negative_verdict() {
        let key = ("lifeline-timeout-test".to_owned(), None);
        assert!(!super::cached_capability(
            &key,
            super::Capability::Lifeline,
            || {
                Ok(crate::player::guardian::ProbeOutput::from_response(
                    false,
                    false,
                    Vec::new(),
                ))
            }
        ));
        assert_eq!(super::lookup_lifeline_in_memory(&key), None);
    }

    #[test]
    fn split_shell_like_keeps_quoted_spaces_together() {
        assert_eq!(
            split_shell_like(r#"--ao-null-device="/My Music/x" --volume=0"#),
            ["--ao-null-device=/My Music/x", "--volume=0"]
        );
        assert_eq!(split_shell_like("--x='a b c'"), ["--x=a b c"]);
    }

    #[test]
    fn standby_uses_the_primary_shared_arguments_and_stays_muted() {
        let audio = MpvAudioRuntimeConfig {
            output: None,
            device: None,
            cache_forward: "32MiB".to_owned(),
            cache_back: "8MiB".to_owned(),
            long_form_seek_optimization: crate::config::LongFormSeekOptimization::Off,
            extra_args: vec!["--audio-client-name=yututui".to_owned()],
        };
        let managed_cache_args = vec!["--cache-on-disk=no".to_owned()];
        let common = shared_spawn_args(
            "/tmp/primary.sock",
            Some(Path::new("/tmp/cookies.txt")),
            false,
            &audio,
            &managed_cache_args,
            Some("--demuxer-lavf-o=timeout=10"),
        );
        let standby = standby_spawn_args(
            "/tmp/standby.sock",
            Some(Path::new("/tmp/cookies.txt")),
            &audio,
            &managed_cache_args,
            Some("--demuxer-lavf-o=timeout=10"),
        );

        assert!(standby.contains(&"--volume=0".to_owned()));
        assert!(standby.contains(&"--audio-client-name=yututui".to_owned()));
        assert!(standby.contains(&"--demuxer-lavf-o=timeout=10".to_owned()));
        for argument in common
            .iter()
            .filter(|argument| !argument.starts_with("--input-ipc-server="))
        {
            assert!(
                standby.contains(argument),
                "standby omitted shared primary argument {argument}"
            );
        }
        for argument in crate::tools::mpv_ytdl_raw_option_args(Some(Path::new("/tmp/cookies.txt")))
        {
            assert!(
                standby.contains(&argument),
                "standby omitted yt-dlp argument {argument}"
            );
        }
    }

    #[test]
    fn detects_explicit_ytdl_format_override_in_extra_args_and_env() {
        assert!(!explicit_ytdl_format_requested(&[], None));
        assert!(!explicit_ytdl_format_requested(
            &["--volume=50".to_owned()],
            Some("--ao=null")
        ));
        assert!(explicit_ytdl_format_requested(
            &["--ytdl-format=bestaudio[ext=m4a]".to_owned()],
            None
        ));
        assert!(explicit_ytdl_format_requested(
            &[],
            Some("--ytdl_format=140")
        ));
        assert!(explicit_ytdl_format_requested(
            &["--ytdl-format".to_owned(), "bestaudio".to_owned()],
            None
        ));
        assert!(!explicit_ytdl_format_requested(
            &["--ytdl-format=bestaudio[ext=m4a]".to_owned()],
            Some("--ytdl-format=")
        ));
    }
}
