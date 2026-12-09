//! Spawning the mpv child process.
//!
//! mpv runs headless (`--no-video --no-terminal --idle=yes`) as a pure audio engine
//! and exposes a JSON IPC endpoint we drive from [`super::ipc`]. `--no-config` keeps
//! startup predictable and the footprint small. stdio is sent to null so mpv can never
//! write into our terminal.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use anyhow::{Context, Result, bail};

use crate::config::MpvAudioRuntimeConfig;
#[cfg(unix)]
use crate::util::runtime;

/// Built-in UI/OSD/subtitle/input options disabled for headless audio playback.
///
/// Even under `--no-config --no-video`, modern mpv loads ~8 built-in Lua UI scripts (`osc`,
/// `stats`, `console`, `select`, `commands`, `auto_profiles`, `positioning`, `context_menu`),
/// OSD, and subtitle auto-loading. Disabling them cuts mpv dirty RAM and startup time while
/// keeping `ytdl_hook` active. Probed once per mpv binary so older builds (0.32–0.38) stay safe.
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
];
const HEADLESS_AUDIO_CACHE_KEY: &str = "__yututui_headless_audio_v1";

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

/// Probe `lifeline`, `--stream-record=`, `--media-controls=no`, modern packet-cache flags, and
/// headless UI-script-disabling flags in ONE batched `guardian::probe` call (with one atomic cache
/// write), falling back to individual probes only if the combined probe fails on an older mpv.
/// Serialized by `WARM_PROBE_LOCK` so an eager `first_play` shares the in-flight startup probe
/// instead of spawning duplicate `guardian -> mpv` processes.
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
        // Fast path: modern mpv (>= 0.39) accepts every flag together in a single spawn.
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
            // Definitive option rejection by an older mpv build: skip repeating the combined
            // batch on later lazy spawns for this same executable stamp.
            record_batch_rejected(&key);
        }
    }

    // Fallback for older mpv builds: probe individually so unsupported optional flags fail closed
    // without breaking playback.
    let _ = lifeline_supported();
    let sr_ok = check_stream_record && stream_record_supported();
    let _ = media_controls_flag_supported();
    let _ = headless_audio_flags_supported();
    sr_ok
}

pub fn headless_audio_flags_supported() -> bool {
    let program = crate::tools::mpv_program();
    if !crate::deps::on_path(&program) {
        return false;
    }
    let stamp = super::mpv_probe_cache::capture_stamp(&program);
    let key = binary_key(&program, &stamp);
    if let Some(supported) = lookup_flag_in_memory(&key, HEADLESS_AUDIO_CACHE_KEY) {
        return supported;
    }
    if let Some(ref stamp) = stamp
        && let Some(supported) =
            super::mpv_probe_cache::lookup_flag(stamp, HEADLESS_AUDIO_CACHE_KEY)
    {
        cache_flag_in_memory(&key, HEADLESS_AUDIO_CACHE_KEY, supported);
        return supported;
    }
    let mut args = Vec::with_capacity(HEADLESS_AUDIO_FLAGS.len() + 2);
    args.push("--no-config".to_owned());
    for &flag in HEADLESS_AUDIO_FLAGS {
        args.push(flag.to_owned());
    }
    args.push("--version".to_owned());
    let supported = match super::guardian::probe(
        &program,
        args,
        std::time::Duration::from_secs(5),
        64 * 1024,
    ) {
        Ok(out) => {
            let decided = out.decided_success();
            if let Some(success) = decided
                && let Some(ref stamp) = stamp
            {
                super::mpv_probe_cache::store_flag(
                    &program,
                    stamp,
                    HEADLESS_AUDIO_CACHE_KEY,
                    success,
                );
            }
            decided == Some(true)
        }
        Err(_) => false,
    };
    cache_flag_in_memory(&key, HEADLESS_AUDIO_CACHE_KEY, supported);
    supported
}

pub fn flag_supported(flag: &str) -> bool {
    let program = crate::tools::mpv_program();
    if !crate::deps::on_path(&program) {
        return false;
    }
    let stamp = super::mpv_probe_cache::capture_stamp(&program);
    let key = binary_key(&program, &stamp);
    if let Some(supported) = lookup_flag_in_memory(&key, flag) {
        return supported;
    }
    if let Some(ref stamp) = stamp
        && let Some(supported) = super::mpv_probe_cache::lookup_flag(stamp, flag)
    {
        cache_flag_in_memory(&key, flag, supported);
        return supported;
    }
    // A wedged mpv must not block startup. A timeout is "unsupported" for this call only;
    // `decided_success` is `None`, so it is not written to the probe cache.
    let probe = super::guardian::probe(
        &program,
        vec![
            "--no-config".to_owned(),
            flag.to_owned(),
            "--version".to_owned(),
        ],
        std::time::Duration::from_secs(5),
        64 * 1024,
    );
    let supported = match probe {
        Ok(out) => {
            let decided = out.decided_success();
            if let Some(success) = decided
                && let Some(ref stamp) = stamp
            {
                super::mpv_probe_cache::store_flag(&program, stamp, flag, success);
            }
            decided == Some(true)
        }
        Err(_) => false,
    };
    cache_flag_in_memory(&key, flag, supported);
    supported
}

/// Whether this platform can enforce the guardian-to-mpv hard-death lease.
///
/// POSIX uses mpv's `--input-ipc-client=fd://N` (introduced in 0.33). Windows instead uses
/// parent-only outer and guardian-only inner kill-on-close Job Objects, so no mpv option gate is
/// needed there.
pub fn lifeline_supported() -> bool {
    #[cfg(any(unix, windows))]
    {
        let program = crate::tools::mpv_program();
        if !crate::deps::on_path(&program) {
            return false;
        }
        let stamp = super::mpv_probe_cache::capture_stamp(&program);
        let key = binary_key(&program, &stamp);
        if let Some(supported) = lookup_lifeline_in_memory(&key) {
            return supported;
        }
        if let Some(ref stamp) = stamp
            && let Some(supported) = super::mpv_probe_cache::lookup_lifeline(stamp)
        {
            cache_lifeline_in_memory(&key, supported);
            return supported;
        }
        // On POSIX the guardian injects its own valid fd:// client immediately before --version.
        // An old mpv rejects that option, while a supported build proves the exact lease path.
        let supported = match super::guardian::probe(
            &program,
            vec!["--version".to_owned()],
            std::time::Duration::from_secs(5),
            64 * 1024,
        ) {
            Ok(output) => {
                let decided = output.decided_success();
                if let Some(success) = decided
                    && let Some(ref stamp) = stamp
                {
                    super::mpv_probe_cache::store_lifeline(&program, stamp, success);
                }
                decided == Some(true)
            }
            Err(_) => false,
        };
        cache_lifeline_in_memory(&key, supported);
        supported
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

/// Fail closed before playback when the required process-lifetime primitive is unavailable.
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

/// First `mpv --version` line, executed under the same native-lease guardian as every other mpv
/// probe. An old POSIX mpv without `fd://` client support intentionally yields no version rather
/// than creating a lease-free process.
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

/// Whether mpv accepts `--media-controls` (added in mpv 0.39).
///
/// mpv ≥ 0.39 registers its **own** OS media session by default — Windows SMTC
/// and macOS Now Playing — even in headless/audio-only mode, which would sit in
/// the flyout next to the session `crate::media` publishes as a duplicate entry
/// with raw stream metadata. Both our spawns pass `--media-controls=no` when
/// supported (see [`flag_supported`]).
pub fn media_controls_flag_supported() -> bool {
    flag_supported("--media-controls=no")
}

/// Whether mpv supports the `stream-record` property used by the radio recorder (a startup
/// option since mpv ~0.31, so present on any mpv this app targets — probed anyway so an
/// ancient build silently disables recording instead of erroring).
pub fn stream_record_supported() -> bool {
    flag_supported("--stream-record=")
}

/// A per-process IPC endpoint: a Unix socket path on macOS/Linux, a named pipe on
/// Windows. Unique per pid so concurrent instances never collide.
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

/// IPC endpoint for the *video overlay* mpv ([`crate::player::video`]), unique per
/// (pid, spawn generation) so a `Shift+V` respawn never races the previous window's
/// socket/pipe.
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

/// Spawn mpv listening on `ipc_path` behind the same-binary guardian. The guardian owns the
/// process tree and a heartbeat/native IPC lease; [`super::Mpv`] owns and boundedly reaps that
/// guardian. Signal, panic, terminal-loss, and disk-recovery backstops live in
/// [`super::lifetime`].
///
/// `cookies_file`, when present, is handed to mpv's bundled yt-dlp so authenticated
/// streams resolve (age-gated / library tracks). yt-dlp owns stream resolution — PO
/// tokens, signature deciphering, throttling — so we never touch those ourselves.
///
/// The yt-dlp that ytdl_hook runs is pinned to [`crate::tools`]' exact selection via
/// `--script-opts=ytdl_hook-ytdl_path=…`; even a system selection is passed as an
/// absolute path so mpv does not redo PATH lookup differently. ytdl_hook reads that
/// option once at spawn, so the TUI's
/// long-lived mpv keeps its spawn-time binary until restart — the playback self-heal
/// therefore feeds mpv *resolved* CDN URLs (via the resolver) instead of watch URLs
/// when a fresher yt-dlp lands mid-session; the daemon simply respawns its player.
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
        // Retained legacy protocol robustness: old JSON end-file events omitted a reason.
        // Keeping a naturally ended file open
        // gives the eof-reached observer one ordered loop turn before the app loads the next
        // track; load failures still enter the explicit idle event used by the IPC actor.
        "--keep-open=yes".to_owned(),
        "--no-config".to_owned(),
        // Don't decode embedded cover art into a video track — pure audio engine.
        "--audio-display=no".to_owned(),
        if gapless {
            "--gapless-audio=yes".to_owned()
        } else {
            "--gapless-audio=no".to_owned()
        },
        // Only allocate mpv's RAM demuxer cache for network streams (`--cache=auto`).
        // Local files already sit in the OS page cache, so forcing `--cache=yes` needlessly
        // copies tens of MiB into mpv's private dirty heap. Preserve `--cache=yes` when the user
        // explicitly turns on `--cache-on-disk=yes` without setting `--cache`.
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

    // Capability-selected current-media cache lifecycle options. They precede both raw user
    // layers so the existing last-option-wins escape hatch remains authoritative.
    for arg in managed_cache_args {
        args.push(arg.clone());
    }

    // Restrict ytdl_hook fallback to audio streams so a watch-URL fallback never builds
    // multi-stream video+audio EDL timelines under `--no-video`. Placed before `extra_args` and
    // `YTM_MPV_EXTRA` so user overrides win.
    args.push("--ytdl-format=bestaudio/best[acodec!=none]/best".to_owned());

    for arg in crate::tools::mpv_ytdl_raw_option_args(cookies_file) {
        args.push(arg);
    }

    // Pin ytdl_hook to the selected yt-dlp. Ancient option, no probe needed;
    // `--no-config` above means there are no user script-opts to clobber. Before
    // YTM_MPV_EXTRA so last-option-wins keeps the user lever.
    if let Some(sel) = crate::tools::ytdlp_selection()
        && let Some(pin) = sel.pin_for_mpv()
    {
        let pin = pin.canonicalize().unwrap_or_else(|_| pin.to_path_buf());
        tracing::info!(
            source = sel.source.label(),
            path = %pin.display(),
            "mpv ytdl_hook pinned"
        );
        // `-append` (not `--script-opts=`) so a pin path containing a comma can't be misread as
        // an option separator by mpv's script-opts parser. Under `--no-config` this is the only
        // script-opt, so append is functionally identical in the normal case — just comma-safe.
        args.push(format!(
            "--script-opts-append=ytdl_hook-ytdl_path={}",
            pin.display()
        ));
    }

    // The OS media session is ours (`crate::media`), not mpv's — see the probe
    // docs. Placed before YTM_MPV_EXTRA so mpv's last-option-wins rule keeps
    // `YTM_MPV_EXTRA=--media-controls=yes` working as a user override.
    if media_controls_flag_supported() {
        args.push("--media-controls=no".to_owned());
    }

    for arg in &audio.extra_args {
        args.push(arg.clone());
    }

    // Escape hatch for tests/debugging, e.g. `YTM_MPV_EXTRA="--ao=null --volume=0"`.
    // Quote-aware so a value with spaces (`--x="/My Music/y"`) survives as one arg; simple
    // space-separated flags behave exactly as the previous `split_whitespace`.
    if let Some(extra) = environment_extra {
        for a in split_shell_like(extra) {
            args.push(a);
        }
    }
    args
}

/// True when the user's extra mpv arguments explicitly enable disk caching (`--cache-on-disk=yes`)
/// without passing an explicit `--cache` flag. In that case mpv needs `--cache=yes` so local files
/// still open a seekable disk cache as before.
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

/// True when the user's extra mpv arguments explicitly set `--ytdl-format` (or `--ytdl_format`).
/// In that case the player bypasses direct InnerTube stream resolution so mpv's `ytdl_hook` honors
/// the user's explicit format selector.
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

/// Split a `YTM_MPV_EXTRA`-style string into args, honoring single/double quotes so a value
/// with spaces (`--ao-null-device="/My Music/x"`) survives as ONE arg. Unquoted runs split on
/// whitespace exactly like the previous `split_whitespace`, so simple debug values
/// (`--ao=null --volume=0`) are unaffected. Not a full shell parser — no escapes or expansion.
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
