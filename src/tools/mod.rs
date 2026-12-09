//! Process-wide `yt-dlp` and `mpv` selection (override > newest of managed/system; macOS
//! prefers system over standalone managed due to per-exec Gatekeeper scans).

pub mod cli;
pub mod ytdlp;

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::RwLock;
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use crate::config::ToolsConfig;
use crate::util::process;

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum YtdlpChannel {
    #[default]
    Nightly,
    Stable,
}

impl YtdlpChannel {
    pub fn repo(self) -> &'static str {
        match self {
            Self::Nightly => "yt-dlp/yt-dlp-nightly-builds",
            Self::Stable => "yt-dlp/yt-dlp",
        }
    }

    pub fn check_ttl(self) -> Duration {
        match self {
            Self::Nightly => Duration::from_secs(48 * 60 * 60),
            Self::Stable => Duration::from_secs(7 * 24 * 60 * 60),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Nightly => "nightly",
            Self::Stable => "stable",
        }
    }
}

#[derive(Debug, Clone)]
pub enum ToolsEvent {
    Progress {
        channel: YtdlpChannel,
        percent: Option<u8>,
    },
    Installed {
        version: String,
    },
    Failed {
        error: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YtdlpSource {
    Override,
    Managed,
    System,
}

impl YtdlpSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Override => "override",
            Self::Managed => "managed",
            Self::System => "system",
        }
    }
}

#[derive(Debug, Clone)]
pub struct YtdlpSelection {
    pub path: PathBuf,
    pub version: Option<String>,
    pub source: YtdlpSource,
}

impl YtdlpSelection {
    /// Exact path for mpv's `ytdl_hook-ytdl_path` (even system selections are pinned to avoid PATH drift).
    pub fn pin_for_mpv(&self) -> Option<&Path> {
        Some(&self.path)
    }
}

static SELECTION: RwLock<Option<YtdlpSelection>> = RwLock::new(None);
static SELECTION_ERROR: RwLock<Option<String>> = RwLock::new(None);
static MPV_PROGRAM: RwLock<Option<String>> = RwLock::new(None);
/// Probed via `--help` because older yt-dlp passes `--version` but rejects `--js-runtimes`.
static JS_RUNTIMES_SUPPORTED: RwLock<Option<bool>> = RwLock::new(None);

pub fn init_mpv_program(cfg: &ToolsConfig) {
    *MPV_PROGRAM.write().expect("tools mpv lock poisoned") =
        cfg.mpv_override().and_then(normalize_mpv_override);
}

/// Zero-subprocess seed from `ytdlp.json` so early mpv prewarm can pin `ytdl_path`.
pub fn seed_cached_selection(cfg: &ToolsConfig) {
    if ytdlp_selection().is_some() {
        return;
    }
    let candidate = if let Some(path) = cfg.ytdlp_override() {
        normalize_program_override("yt-dlp", path)
            .ok()
            .and_then(|p| {
                ytdlp::lookup_cached_probe(&p).map(|(v, js)| (p, v, js, YtdlpSource::Override))
            })
    } else {
        let managed = managed_candidate(cfg);
        let system = crate::deps::resolve_on_path("yt-dlp");
        let cached = |opt: Option<PathBuf>, src: YtdlpSource| {
            opt.and_then(|p| ytdlp::lookup_cached_probe(&p).map(|(v, js)| (p, v, js, src)))
        };
        if cfg!(target_os = "macos") {
            cached(system, YtdlpSource::System).or_else(|| cached(managed, YtdlpSource::Managed))
        } else {
            match (
                cached(managed, YtdlpSource::Managed),
                cached(system, YtdlpSource::System),
            ) {
                (Some(m), Some(s)) => {
                    if compare_versions(&s.1, &m.1) == Ordering::Greater {
                        Some(s)
                    } else {
                        Some(m)
                    }
                }
                (Some(m), None) => Some(m),
                (None, Some(s)) => Some(s),
                (None, None) => None,
            }
        }
    };
    if let Some((path, version, supports_js_runtimes, source)) = candidate {
        *SELECTION.write().expect("tools selection lock poisoned") = Some(YtdlpSelection {
            path,
            version: Some(version),
            source,
        });
        if let Some(supported) = supports_js_runtimes {
            *JS_RUNTIMES_SUPPORTED
                .write()
                .expect("tools js-runtimes support lock poisoned") = Some(supported);
        }
    }
}

pub async fn init(cfg: &ToolsConfig) {
    init_mpv_program(cfg);
    refresh_selection(cfg).await;
}

pub async fn refresh_selection(cfg: &ToolsConfig) {
    let (sel, probed_js, err) = match select_with_js(cfg).await {
        Ok(Some((sel, js))) => (Some(sel), js, None),
        Ok(None) => (None, None, None),
        Err(e) => (None, None, Some(e)),
    };
    match (&sel, &err) {
        (Some(s), None) => {
            tracing::info!(
                path = %s.path.display(),
                version = s.version.as_deref().unwrap_or("?"),
                source = s.source.label(),
                "yt-dlp selected"
            );
        }
        (None, Some(e)) => {
            tracing::warn!(error = %e, "no usable yt-dlp selected");
        }
        (None, None) => {
            tracing::warn!("no usable yt-dlp found (managed, PATH, or override)");
        }
        (Some(_), Some(_)) => unreachable!("selection cannot have both value and error"),
    }
    let supports_js_runtimes = match &sel {
        Some(selection) => {
            let supported = match probed_js {
                Some(supported) => supported,
                None => ytdlp::cached_js_runtimes_support(&selection.path).await,
            };
            if !supported {
                tracing::warn!(
                    path = %selection.path.display(),
                    version = selection.version.as_deref().unwrap_or("?"),
                    "yt-dlp does not support --js-runtimes; YouTube nsig solving falls back to its own defaults"
                );
            }
            Some(supported)
        }
        None => None,
    };
    *SELECTION.write().expect("tools selection lock poisoned") = sel;
    *SELECTION_ERROR
        .write()
        .expect("tools selection-error lock poisoned") = err;
    *JS_RUNTIMES_SUPPORTED
        .write()
        .expect("tools js-runtimes support lock poisoned") = supports_js_runtimes;
}

/// Unknown selection counts as unsupported to avoid passing `--js-runtimes` to an older binary.
fn selected_supports_js_runtimes() -> bool {
    JS_RUNTIMES_SUPPORTED
        .read()
        .expect("tools js-runtimes support lock poisoned")
        .unwrap_or(false)
}

pub(crate) async fn probe_js_runtimes_option(program: &str) -> Option<bool> {
    let mut cmd = process::tokio_command(program, process::ProcessProfile::YtDlp);
    cmd.arg("--ignore-config")
        .arg("--help")
        .stdin(Stdio::null());
    let out = process::tokio_output_limited(
        cmd,
        process::ProcessProfile::YtDlp,
        Duration::from_secs(30),
        JS_RUNTIMES_HELP_MAX,
    )
    .await
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).contains("--js-runtimes"))
}

pub fn ytdlp_selection() -> Option<YtdlpSelection> {
    SELECTION
        .read()
        .expect("tools selection lock poisoned")
        .clone()
}

pub fn ytdlp_selection_error() -> Option<String> {
    SELECTION_ERROR
        .read()
        .expect("tools selection-error lock poisoned")
        .clone()
}

pub fn ytdlp_program() -> String {
    ytdlp_selection()
        .map(|s| s.path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "yt-dlp".to_owned())
}

pub fn ytdlp_command() -> tokio::process::Command {
    ytdlp_command_for(&ytdlp_program())
}

pub(crate) fn ytdlp_command_for(program: &str) -> tokio::process::Command {
    let mut cmd = process::tokio_command(program, process::ProcessProfile::YtDlp);
    // App-owned invocations are machine-parsed, so ignore ~/.config/yt-dlp/config unless
    // YTM_YTDLP_USER_CONFIG=1 (mpv's ytdl_hook still reads user config).
    if !respect_user_ytdlp_config(std::env::var("YTM_YTDLP_USER_CONFIG").ok().as_deref()) {
        cmd.arg("--ignore-config");
    }
    append_ytdlp_js_runtime_args(&mut cmd);
    cmd
}

fn respect_user_ytdlp_config(env_val: Option<&str>) -> bool {
    env_val.map(str::trim) == Some("1")
}

pub(crate) fn classify_ytdlp_failure(stderr: &str) -> Option<&'static str> {
    let stderr = stderr.to_ascii_lowercase();
    for (needle, class) in [
        // Before bot check: age gate says "Sign in to confirm your age".
        ("confirm your age", "sign-in required"),
        (
            "sign in to confirm",
            "YouTube bot check — sign-in cookies may be needed",
        ),
        (
            "not a bot",
            "YouTube bot check — sign-in cookies may be needed",
        ),
        ("sign in", "sign-in required"),
        ("login required", "sign-in required"),
        ("private video", "sign-in required"),
        ("members-only", "sign-in required"),
        ("not available in your country", "geo-blocked"),
        ("geo restrict", "geo-blocked"),
        (
            "requested format is not available",
            "no playable format (yt-dlp may be stale)",
        ),
        (
            "no video formats",
            "no playable format (yt-dlp may be stale)",
        ),
        ("js runtime", "JS runtime problem (install deno or node)"),
        (
            "javascript runtime",
            "JS runtime problem (install deno or node)",
        ),
        ("nsig", "JS runtime problem (install deno or node)"),
        // Match "error 429", not bare "429" (appears in video IDs/byte counts).
        ("error 429", "rate-limited by YouTube"),
        ("too many requests", "rate-limited by YouTube"),
        ("urlopen error", "network error"),
        ("timed out", "network error"),
        ("connection re", "network error"),
        ("temporary failure in name resolution", "network error"),
        ("ffmpeg", "ffmpeg/post-processing failure"),
        ("postprocess", "ffmpeg/post-processing failure"),
    ] {
        if stderr.contains(needle) {
            return Some(class);
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackFailureClass {
    Extraction,
    Http403,
    RateLimited,
    Network,
    Unknown,
}

pub fn classify_playback_failure(player_error: &str) -> PlaybackFailureClass {
    let e = player_error.to_ascii_lowercase();
    if e.contains("http error 403") || e.contains("error 403") || e.contains("403 forbidden") {
        return PlaybackFailureClass::Http403;
    }
    if e.contains("http error 429")
        || e.contains("error 429")
        || e.contains("429 too many requests")
        || e.contains("too many requests")
        || e.contains("rate limit")
        || e.contains("rate-limit")
    {
        return PlaybackFailureClass::RateLimited;
    }
    if e.contains("unrecognized file format") || e.contains("failed to recognize file format") {
        return PlaybackFailureClass::Extraction;
    }
    if e.contains("connection refused")
        || e.contains("connection reset")
        || e.contains("connection timed out")
        || e.contains("timed out")
        || e.contains("timeout")
        || e.contains("temporary failure in name resolution")
        || e.contains("could not resolve")
        || e.contains("name or service not known")
        || e.contains("network is unreachable")
        || e.contains("no route to host")
        || e.contains("http error 500")
        || e.contains("http error 502")
        || e.contains("http error 503")
        || e.contains("http error 504")
    {
        return PlaybackFailureClass::Network;
    }
    PlaybackFailureClass::Unknown
}

pub fn playback_failure_actionable_error(
    class: PlaybackFailureClass,
    player_error: &str,
) -> String {
    match class {
        PlaybackFailureClass::Extraction => format!(
            "stream resolution failed; run `ytt tools update`, then `ytt doctor --verbose`: {player_error}"
        ),
        PlaybackFailureClass::Http403 | PlaybackFailureClass::RateLimited => format!(
            "YouTube rejected the stream; run `ytt doctor --verbose` (a PO-token provider or fresh cookies often fixes this): {player_error}"
        ),
        PlaybackFailureClass::Network => {
            format!("network error while opening stream: {player_error}")
        }
        PlaybackFailureClass::Unknown => player_error.to_owned(),
    }
}

pub(crate) fn ytdlp_failure_detail(stderr_tail: &[u8]) -> String {
    let stderr = String::from_utf8_lossy(stderr_tail);
    let class = classify_ytdlp_failure(&stderr);
    let line = stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(crate::util::sanitize::sanitize_error_text)
        .map(|line| truncate_chars(&line, 200))
        .filter(|line| !line.is_empty());

    match (class, line) {
        (Some(class), Some(line)) => format!(" ({class}; {line})"),
        (Some(class), None) => format!(" ({class})"),
        (None, Some(line)) => format!(" ({line})"),
        (None, None) => String::new(),
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    s.chars().take(max).collect()
}

pub(crate) async fn run_ytdlp_json(
    mut cmd: tokio::process::Command,
    timeout: Duration,
    stdout_max: usize,
    what: &str,
) -> anyhow::Result<serde_json::Value> {
    cmd.stdin(Stdio::null());
    let out =
        process::tokio_output_limited(cmd, process::ProcessProfile::YtDlp, timeout, stdout_max)
            .await
            .with_context(|| {
                format!("failed to run yt-dlp {what} — is it installed and on PATH?")
            })?;
    if !out.status.success() {
        bail!(
            "yt-dlp {what} exited with status {}{}",
            out.status,
            ytdlp_failure_detail(&out.stderr_tail)
        );
    }
    serde_json::from_slice(&out.stdout)
        .with_context(|| format!("could not parse yt-dlp {what} output"))
}

pub fn mpv_program() -> String {
    if let Some(p) = MPV_PROGRAM.read().expect("tools mpv lock poisoned").clone() {
        return p;
    }
    match std::env::var("YTM_MPV") {
        Ok(v) if !v.trim().is_empty() => {
            normalize_mpv_override(PathBuf::from(v.trim())).unwrap_or_else(|| "mpv".to_owned())
        }
        _ => "mpv".to_owned(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsRuntime {
    Deno,
    Node,
    Bun,
    QuickJs,
}

impl JsRuntime {
    /// `--js-runtimes` token; `None` for Deno (auto-detected by yt-dlp).
    pub fn flag_value(self) -> Option<&'static str> {
        match self {
            JsRuntime::Deno => None,
            JsRuntime::Node => Some("node"),
            JsRuntime::Bun => Some("bun"),
            JsRuntime::QuickJs => Some("quickjs"),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            JsRuntime::Deno => "deno",
            JsRuntime::Node => "node",
            JsRuntime::Bun => "bun",
            JsRuntime::QuickJs => "quickjs",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsRuntimeProbe {
    pub runtime: JsRuntime,
    pub path: PathBuf,
    pub version: Option<String>,
    pub supported: bool,
    pub reason: Option<&'static str>,
}

#[derive(Clone)]
struct JsRuntimeCache {
    checked: Instant,
    probes: Vec<JsRuntimeProbe>,
}

#[derive(Clone)]
struct JsRuntimeSelectionCache {
    checked: Instant,
    runtime: Option<JsRuntime>,
}

static JS_RUNTIME_CACHE: RwLock<Option<JsRuntimeCache>> = RwLock::new(None);
static JS_RUNTIME_SELECTION_CACHE: RwLock<Option<JsRuntimeSelectionCache>> = RwLock::new(None);
const JS_RUNTIME_CACHE_TTL: Duration = Duration::from_secs(60);
const JS_RUNTIME_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const JS_RUNTIME_PROBE_STDOUT_MAX: usize = 4096;
const JS_RUNTIMES_HELP_MAX: usize = 256 * 1024;

pub fn detect_js_runtime() -> Option<JsRuntime> {
    if let Some(cache) = JS_RUNTIME_SELECTION_CACHE
        .read()
        .expect("js runtime selection cache lock poisoned")
        .clone()
        && cache.checked.elapsed() < JS_RUNTIME_CACHE_TTL
    {
        return cache.runtime;
    }

    if let Some(cache) = JS_RUNTIME_CACHE
        .read()
        .expect("js runtime cache lock poisoned")
        .clone()
        && cache.checked.elapsed() < JS_RUNTIME_CACHE_TTL
    {
        let runtime = select_supported_js_runtime(&cache.probes);
        *JS_RUNTIME_SELECTION_CACHE
            .write()
            .expect("js runtime selection cache lock poisoned") = Some(JsRuntimeSelectionCache {
            checked: Instant::now(),
            runtime,
        });
        return runtime;
    }

    let runtime = probe_supported_js_runtime_uncached();
    *JS_RUNTIME_SELECTION_CACHE
        .write()
        .expect("js runtime selection cache lock poisoned") = Some(JsRuntimeSelectionCache {
        checked: Instant::now(),
        runtime,
    });
    runtime
}

fn select_supported_js_runtime(probes: &[JsRuntimeProbe]) -> Option<JsRuntime> {
    probes
        .iter()
        .find(|probe| probe.supported)
        .map(|probe| probe.runtime)
}

pub fn js_runtime_diagnostics() -> Vec<JsRuntimeProbe> {
    if let Some(cache) = JS_RUNTIME_CACHE
        .read()
        .expect("js runtime cache lock poisoned")
        .clone()
        && cache.checked.elapsed() < JS_RUNTIME_CACHE_TTL
    {
        return cache.probes;
    }

    let probes = probe_js_runtimes_uncached();
    *JS_RUNTIME_CACHE
        .write()
        .expect("js runtime cache lock poisoned") = Some(JsRuntimeCache {
        checked: Instant::now(),
        probes: probes.clone(),
    });
    probes
}

fn js_runtime_candidates() -> [(&'static str, JsRuntime); 4] {
    [
        ("deno", JsRuntime::Deno),
        ("node", JsRuntime::Node),
        ("bun", JsRuntime::Bun),
        ("qjs", JsRuntime::QuickJs),
    ]
}

fn probe_js_runtimes_uncached() -> Vec<JsRuntimeProbe> {
    js_runtime_candidates()
        .into_iter()
        .filter_map(|(bin, runtime)| {
            crate::deps::resolve_on_path(bin).map(|path| probe_one_js_runtime(runtime, path))
        })
        .collect()
}

fn probe_supported_js_runtime_uncached() -> Option<JsRuntime> {
    for (bin, runtime) in js_runtime_candidates() {
        let Some(path) = crate::deps::resolve_on_path(bin) else {
            continue;
        };
        let probe = probe_one_js_runtime(runtime, path);
        if probe.supported {
            return Some(probe.runtime);
        }
    }
    None
}

fn probe_one_js_runtime(runtime: JsRuntime, path: PathBuf) -> JsRuntimeProbe {
    let path_str = path.to_string_lossy();
    let mut cmd = process::std_command(path_str.as_ref(), process::ProcessProfile::YtDlp);
    cmd.arg("--version");
    let stdout = process::std_output_limited(
        cmd,
        process::ProcessProfile::YtDlp,
        JS_RUNTIME_PROBE_TIMEOUT,
        JS_RUNTIME_PROBE_STDOUT_MAX,
    )
    .ok()
    .filter(|out| out.status.success())
    .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
    .unwrap_or_default();

    let version = parse_js_runtime_version(runtime, &stdout);
    let (supported, reason) = js_runtime_support(runtime, version.as_deref(), &stdout);
    JsRuntimeProbe {
        runtime,
        path,
        version,
        supported,
        reason,
    }
}

fn parse_js_runtime_version(_runtime: JsRuntime, output: &str) -> Option<String> {
    first_version_like(output)
}

fn first_version_like(text: &str) -> Option<String> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    for (idx, ch) in chars {
        if !ch.is_ascii_digit() {
            continue;
        }
        let version: String = text[idx..]
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
            .collect();
        if version.contains('.') || version.contains('-') {
            return Some(version.replace('-', "."));
        }
    }
    None
}

fn js_runtime_support(
    runtime: JsRuntime,
    version: Option<&str>,
    raw_output: &str,
) -> (bool, Option<&'static str>) {
    match runtime {
        JsRuntime::Deno => min_version_support(version, "2.3.0", "requires deno >= 2.3.0"),
        JsRuntime::Node => min_version_support(version, "22.0.0", "requires node >= 22.0.0"),
        JsRuntime::Bun => match version {
            Some(v) if compare_versions(v, "1.2.11") == Ordering::Less => {
                (false, Some("requires bun >= 1.2.11"))
            }
            Some(v) if compare_versions(v, "1.3.14") == Ordering::Greater => {
                (false, Some("requires bun <= 1.3.14"))
            }
            Some(_) => (true, None),
            None => (false, Some("could not read bun version")),
        },
        JsRuntime::QuickJs => {
            let lower = raw_output.to_ascii_lowercase();
            if lower.contains("quickjs-ng") || lower.contains("qjs-ng") {
                return (true, None);
            }
            match version {
                Some(v) if compare_versions(v, "2023.12.9") == Ordering::Less => {
                    (false, Some("requires quickjs >= 2023.12.9"))
                }
                Some(_) | None => (true, None),
            }
        }
    }
}

fn min_version_support(
    version: Option<&str>,
    minimum: &str,
    reason: &'static str,
) -> (bool, Option<&'static str>) {
    match version {
        Some(v) if compare_versions(v, minimum) != Ordering::Less => (true, None),
        Some(_) => (false, Some(reason)),
        None => (false, Some("could not read runtime version")),
    }
}

pub fn js_runtimes_flag() -> Option<&'static str> {
    js_runtimes_flag_for(detect_js_runtime())
}

fn js_runtimes_flag_for(runtime: Option<JsRuntime>) -> Option<&'static str> {
    runtime.and_then(JsRuntime::flag_value)
}

fn ytdlp_js_runtime_args_for(
    runtime: Option<JsRuntime>,
    supported: bool,
) -> Option<[&'static str; 2]> {
    supported
        .then(|| js_runtimes_flag_for(runtime))
        .flatten()
        .map(|rt| ["--js-runtimes", rt])
}

pub(crate) fn append_ytdlp_js_runtime_args(cmd: &mut tokio::process::Command) {
    if let Some(args) =
        ytdlp_js_runtime_args_for(detect_js_runtime(), selected_supports_js_runtimes())
    {
        cmd.args(args);
    }
}

pub(crate) fn append_ytdlp_cookie_args(cmd: &mut tokio::process::Command, cookies: Option<&Path>) {
    if let Some(path) = cookies {
        cmd.arg("--cookies").arg(path);
    }
}

/// Excludes `TVHTML5` clients under cookie auth (their googlevideo URLs return HTTP 403 in
/// ffmpeg/mpv) while keeping yt-dlp's default chain; `-client` ignores unknown names.
pub const YOUTUBE_STREAM_PLAYER_CLIENTS: &str = "default,-tv,-tv_downgraded,-tv_simply,-tv_samsung";

pub fn youtube_stream_extractor_args() -> String {
    format!("youtube:player_client={YOUTUBE_STREAM_PLAYER_CLIENTS}")
}

pub(crate) fn append_ytdlp_youtube_stream_extractor_args(cmd: &mut tokio::process::Command) {
    cmd.arg("--extractor-args")
        .arg(youtube_stream_extractor_args());
}

fn mpv_ytdl_js_runtime_arg_for(runtime: Option<JsRuntime>, supported: bool) -> Option<String> {
    supported
        .then(|| js_runtimes_flag_for(runtime))
        .flatten()
        .map(|rt| format!("--ytdl-raw-options-append=js-runtimes={rt}"))
}

pub fn mpv_ytdl_js_runtime_arg() -> Option<String> {
    mpv_ytdl_js_runtime_arg_for(detect_js_runtime(), selected_supports_js_runtimes())
}

pub fn mpv_ytdl_raw_option_args(cookies: Option<&Path>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(path) = cookies {
        args.push(format!(
            "--ytdl-raw-options-append=cookies={}",
            path.display()
        ));
        // Only with cookies; anonymous playback keeps yt-dlp's default client chain.
        args.push(format!(
            "--ytdl-raw-options-append=extractor-args={}",
            youtube_stream_extractor_args()
        ));
    }
    if let Some(arg) = mpv_ytdl_js_runtime_arg() {
        args.push(arg);
    }
    args
}

/// Numeric dotted comparison; missing or unparseable segments count as 0.
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let seg = |s: &str| -> Vec<u64> {
        s.trim()
            .split('.')
            .map(|p| p.trim().parse::<u64>().unwrap_or(0))
            .collect()
    };
    let (va, vb) = (seg(a), seg(b));
    for i in 0..va.len().max(vb.len()) {
        let x = va.get(i).copied().unwrap_or(0);
        let y = vb.get(i).copied().unwrap_or(0);
        match x.cmp(&y) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    Ordering::Equal
}

pub const HEAL_COOLDOWN: Duration = Duration::from_secs(30 * 60);

/// True when ytdl_hook returned no stream and mpv probed the watch page; gates self-heal.
pub fn looks_like_extraction_failure(player_error: &str) -> bool {
    classify_playback_failure(player_error) == PlaybackFailureClass::Extraction
}

/// 30s timeout covers PyInstaller self-extraction and macOS Gatekeeper scan on cold probe.
pub(crate) async fn probe_version(program: &str) -> Option<String> {
    let mut cmd = process::tokio_command(program, process::ProcessProfile::YtDlp);
    cmd.arg("--ignore-config")
        .arg("--version")
        .stdin(Stdio::null());
    let out = process::tokio_output_limited(
        cmd,
        process::ProcessProfile::YtDlp,
        Duration::from_secs(30),
        4096,
    )
    .await
    .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let line = stdout.lines().next()?.trim().to_owned();
    (!line.is_empty() && line.chars().all(|c| c.is_ascii_digit() || c == '.') && line.contains('.'))
        .then_some(line)
}

async fn select_with_js(
    cfg: &ToolsConfig,
) -> Result<Option<(YtdlpSelection, Option<bool>)>, String> {
    // Broken explicit override fails instead of falling back.
    if let Some(path) = cfg.ytdlp_override() {
        let path = normalize_program_override("yt-dlp", path)?;
        let (version, js) = ytdlp::cached_probe_full(&path)
            .await
            .ok_or_else(|| format!("yt-dlp override did not run: {}", path.display()))?;
        return Ok(Some((
            YtdlpSelection {
                path,
                version: Some(version),
                source: YtdlpSource::Override,
            },
            js,
        )));
    }

    let managed = managed_candidate(cfg);
    let system = crate::deps::resolve_on_path("yt-dlp");

    // macOS standalone PyInstaller builds re-extract to a new temp dir and pay a ~10s
    // Gatekeeper scan on every exec, so a usable system binary always wins over managed.
    if cfg!(target_os = "macos")
        && let Some(path) = &system
        && let Some((version, js)) = ytdlp::cached_probe_full(path).await
    {
        return Ok(Some((
            YtdlpSelection {
                path: path.clone(),
                version: Some(version),
                source: YtdlpSource::System,
            },
            js,
        )));
    }

    Ok(select_candidates_with_js(managed, system).await)
}

fn normalize_mpv_override(path: PathBuf) -> Option<String> {
    match normalize_program_override("mpv", path) {
        Ok(path) => Some(path.to_string_lossy().into_owned()),
        Err(e) => {
            tracing::warn!(error = %e, "mpv override ignored");
            None
        }
    }
}

fn normalize_program_override(program: &str, path: PathBuf) -> Result<PathBuf, String> {
    let raw = path.to_string_lossy();
    if raw.chars().any(|c| c == '\0' || c == '\n' || c == '\r') {
        return Err(format!(
            "{program} override contains a line break or NUL byte"
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("{program} override is empty"));
    }
    let unquoted = trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
        })
        .unwrap_or(trimmed);
    let candidate = PathBuf::from(unquoted);
    let resolved = if candidate.is_absolute() || candidate.components().count() > 1 {
        candidate
    } else {
        crate::deps::resolve_on_path(unquoted)
            .ok_or_else(|| format!("{program} override `{unquoted}` was not found on PATH"))?
    };
    let resolved_str = resolved.to_string_lossy();
    if !crate::deps::on_path(resolved_str.as_ref()) {
        return Err(format!(
            "{program} override is not an executable file: {}",
            resolved.display()
        ));
    }
    Ok(resolved)
}

fn managed_candidate(cfg: &ToolsConfig) -> Option<PathBuf> {
    if cfg.managed_enabled() {
        ytdlp::installed_managed_path()
    } else {
        None
    }
}

#[cfg(all(test, unix))]
async fn select_candidates(
    managed: Option<PathBuf>,
    system: Option<PathBuf>,
) -> Option<YtdlpSelection> {
    select_candidates_with_js(managed, system)
        .await
        .map(|(sel, _)| sel)
}

async fn select_candidates_with_js(
    managed: Option<PathBuf>,
    system: Option<PathBuf>,
) -> Option<(YtdlpSelection, Option<bool>)> {
    let (managed_probe, system_probe) = tokio::join!(
        async {
            match &managed {
                Some(p) => ytdlp::cached_probe_full(p).await,
                None => None,
            }
        },
        async {
            match &system {
                Some(p) => ytdlp::cached_probe_full(p).await,
                None => None,
            }
        },
    );

    let managed = managed.zip(managed_probe);
    let system = system.zip(system_probe);
    match (managed, system) {
        (Some((mp, (mv, mjs))), Some((sp, (sv, sjs)))) => {
            // Tie prefers managed so the maintainer can keep it updated.
            if compare_versions(&sv, &mv) == Ordering::Greater {
                Some((
                    YtdlpSelection {
                        path: sp,
                        version: Some(sv),
                        source: YtdlpSource::System,
                    },
                    sjs,
                ))
            } else {
                Some((
                    YtdlpSelection {
                        path: mp,
                        version: Some(mv),
                        source: YtdlpSource::Managed,
                    },
                    mjs,
                ))
            }
        }
        (Some((mp, (mv, mjs))), None) => Some((
            YtdlpSelection {
                path: mp,
                version: Some(mv),
                source: YtdlpSource::Managed,
            },
            mjs,
        )),
        (None, Some((sp, (sv, sjs)))) => Some((
            YtdlpSelection {
                path: sp,
                version: Some(sv),
                source: YtdlpSource::System,
            },
            sjs,
        )),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests;
