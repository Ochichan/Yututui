use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Instant;

use interprocess::local_socket::GenericFilePath;
use interprocess::local_socket::tokio::Stream;
use interprocess::local_socket::tokio::prelude::*;
use tokio::io::BufReader;
use tokio::sync::{mpsc::Receiver, watch};
use tokio::time::{Duration, sleep};

use super::proto::{self, MpvIncoming};
use super::{
    EventSink, MediaSourceContext, PlayerCmd, PlayerEvent, RouteRevocationRegistry,
    SharedLongFormSeekStatus, cache_runtime::CacheRuntime, pending,
};
use crate::player::long_form_seek::{CacheAction, CacheEffectiveState};

mod actor_exit;
mod actor_handlers;
mod audio_output;
mod chapters;
mod resume;
mod wire;

pub(super) use wire::write_json;

use actor_exit::{ActorExit, finish_actor, transport_exit_or_shutdown};
use resume::ResumeCoordinator;

#[cfg(test)]
use audio_output::{
    Selection as PendingAudioDeviceSelection, SelectionPhase as AudioDeviceSelectionPhase,
    fail_pending_commands, remember_refresh as remember_pending_audio_device_refresh,
    remember_selection as remember_pending_audio_device_selection,
    selection_command as audio_device_selection_command, timeout as timeout_audio_device_selection,
};

pub(crate) const MPV_IPC_MAX_LINE: usize = 1024 * 1024;

struct DispatchState {
    last_sent_time_sec: Option<i64>,
    last_sent_cache_sec: Option<i64>,
    cache_stall: super::diagnostics::StallTracker,
    // Latch that forwards only the first duration=null after a real value as Duration(None).
    duration_known: bool,
    pending: HashMap<u64, PendingCommand>,
    admitted_file_generation: u64,
    issued_file_generation: u64,
    active_file_generation: Option<u64>,
    active_playlist_entry_id: Option<u64>,
    // Seeks wait for both so a load's own playback-restart cannot complete a subsequent seek.
    file_loaded_generation: Option<u64>,
    playback_ready_generation: Option<u64>,
    pending_load_restart_generation: Option<u64>,
    uncorrelated_file_loaded: bool,
    uncorrelated_load_restart: bool,
    // Authoritative playlist_entry_id -> file_generation map from loadfile replies.
    entry_generations: HashMap<u64, u64>,
    media_source_contexts: HashMap<u64, MediaSourceContext>,
    playback_route_leases: HashMap<u64, crate::playback_target::PlaybackRouteLease>,
    route_revocations: Arc<RouteRevocationRegistry>,
    stream_resolver: crate::playback_target::DirectStreamResolverHandle,
    resolved_watch_urls: HashMap<u64, (String, String)>,
    // Redirects can arrive before the loadfile reply; hold until the old entry's generation is known.
    pending_redirects: HashMap<u64, (u64, u64)>,
    failed_load_generations: HashSet<u64>,
    playlist_identity_mode: PlaylistIdentityMode,
    // Legacy mpv 0.32 fallback (no playlist entry IDs in events or replies).
    legacy_loads: VecDeque<LegacyLoad>,
    legacy_redirect_generation: Option<u64>,
    legacy_latest_playlist_filename: Option<String>,
    legacy_start_waiting: bool,
    eof_emitted: bool,
    // Legacy mpv 0.32 reasonless end-file waits for idle (error), start (redirect), or eof-reached.
    legacy_pending_end_generation: Option<u64>,
    // Holds property events arriving after start-file before the loadfile reply supplies generation.
    quarantined_file_events: VecDeque<PlayerEvent>,
    quarantined_cache_facts: QuarantinedCacheFacts,
    numeric_perf: Option<NumericPerfWindow>,
    audio_output: audio_output::State,
    seek_observation: Option<SeekObservation>,
    seek_landing: Option<SeekLanding>,
    cache: Option<CacheRuntime>,
    cache_actions: VecDeque<CacheAction>,
    cache_status: Option<Arc<std::sync::Mutex<SharedLongFormSeekStatus>>>,
    range_cache_bypassed_by_mpv_args: bool,
    range_cache: Option<(
        super::range_cache::RangeCacheHandle,
        super::range_cache::RangeCacheGuard,
    )>,
    last_confirmed_time: f64,
    paused: bool,
    media_seekable: Option<bool>,
    resume: ResumeCoordinator,
    terminal_failure: Option<ActorExit>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum PlaylistIdentityMode {
    #[default]
    Unknown,
    EntryIds,
    Legacy,
}

struct LegacyLoad {
    generation: u64,
    url: String,
    replied: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct QuarantinedCacheFacts {
    duration_secs: Option<Option<f64>>,
    via_network: Option<Option<bool>>,
    seekable: Option<Option<bool>>,
    partially_seekable: Option<Option<bool>>,
}

const FILE_EVENT_QUARANTINE_CAPACITY: usize = 32;
const REDIRECT_ENTRY_RANGE_CAPACITY: u64 = 1024;
const ENTRY_GENERATION_CAPACITY: usize = 2048;
const PENDING_REDIRECT_CAPACITY: usize = 128;
const LEGACY_LOAD_CAPACITY: usize = 128;
const LOAD_VALIDATION_BACKLOG_CAPACITY: usize = 256;
const INTERNAL_COMMAND_REPLY_TIMEOUT: Duration = Duration::from_secs(2);
const INTERACTIVE_SEEK_TIMEOUT: Duration = Duration::from_secs(3);
include!("ipc/seek.rs");

include!("ipc/command_queue.rs");

impl Default for DispatchState {
    fn default() -> Self {
        Self {
            last_sent_time_sec: None,
            last_sent_cache_sec: None,
            cache_stall: Default::default(),
            duration_known: false,
            pending: HashMap::new(),
            admitted_file_generation: 0,
            issued_file_generation: 0,
            active_file_generation: Some(0),
            active_playlist_entry_id: None,
            file_loaded_generation: None,
            playback_ready_generation: None,
            pending_load_restart_generation: None,
            uncorrelated_file_loaded: false,
            uncorrelated_load_restart: false,
            entry_generations: HashMap::new(),
            media_source_contexts: HashMap::new(),
            playback_route_leases: HashMap::new(),
            route_revocations: Arc::new(RouteRevocationRegistry::default()),
            stream_resolver: crate::playback_target::DirectStreamResolverHandle::disabled(),
            resolved_watch_urls: HashMap::new(),
            pending_redirects: HashMap::new(),
            failed_load_generations: HashSet::new(),
            playlist_identity_mode: PlaylistIdentityMode::Unknown,
            legacy_loads: VecDeque::new(),
            legacy_redirect_generation: None,
            legacy_latest_playlist_filename: None,
            legacy_start_waiting: false,
            eof_emitted: false,
            legacy_pending_end_generation: None,
            quarantined_file_events: VecDeque::new(),
            quarantined_cache_facts: QuarantinedCacheFacts::default(),
            numeric_perf: None,
            audio_output: audio_output::State::default(),
            seek_observation: None,
            seek_landing: None,
            cache: None,
            cache_actions: VecDeque::new(),
            cache_status: None,
            range_cache_bypassed_by_mpv_args: false,
            range_cache: None,
            last_confirmed_time: 0.0,
            paused: true,
            media_seekable: None,
            resume: ResumeCoordinator::default(),
            terminal_failure: None,
        }
    }
}

fn queue_cache_action(state: &mut DispatchState, action: Option<CacheAction>) {
    if let Some(action) = action {
        state.cache_actions.push_back(action);
    }
    publish_cache_status(state);
}

fn command_ready_for_dispatch(state: &DispatchState, command: &PlayerCmd) -> bool {
    let waiting_for_resume_position = matches!(
        command,
        PlayerCmd::SetProperty { name, .. } if name == "pause"
    ) && state.resume.pause_waits_for_position();
    !waiting_for_resume_position
        && (SeekPurpose::for_command(command).is_none()
            || (state.active_file_generation == Some(state.issued_file_generation)
                && state.file_loaded_generation == Some(state.issued_file_generation)
                && state.playback_ready_generation == Some(state.issued_file_generation)))
}

fn publish_cache_status(state: &mut DispatchState) {
    let status = state
        .cache
        .as_mut()
        .and_then(CacheRuntime::take_changed_status);
    if let (Some(status), Some(shared)) = (status, state.cache_status.as_ref()) {
        shared
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .update(status);
        if super::diagnostics::cache_status(status) {
            tracing::info!(
                requested = status.requested.id(),
                effective = status.effective.id(),
                reason = status.reason.id(),
                file_generation = ?status.file_generation,
                "long-form seek cache state changed"
            );
        }
    }
}

struct PendingCommand {
    label: String,
    file_generation: Option<u64>,
    acknowledgement: Option<crate::util::command_barrier::CommandBarrierSignal>,
    audio_output: Option<audio_output::Pending>,
    terminal_contract: Option<PendingTerminalContract>,
}

#[derive(Clone, Copy, Debug)]
struct PendingTerminalContract {
    operation: &'static str,
    deadline: Instant,
}

struct NumericPerfWindow {
    started: Instant,
    raw_time_pos: u64,
    raw_cache_time: u64,
    borrowed_fast_path: u64,
    generic_fallback: u64,
    forwarded_time_pos: u64,
    forwarded_cache_time: u64,
}

impl NumericPerfWindow {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            raw_time_pos: 0,
            raw_cache_time: 0,
            borrowed_fast_path: 0,
            generic_fallback: 0,
            forwarded_time_pos: 0,
            forwarded_cache_time: 0,
        }
    }

    fn reset(&mut self, now: Instant) {
        self.started = now;
        self.raw_time_pos = 0;
        self.raw_cache_time = 0;
        self.borrowed_fast_path = 0;
        self.generic_fallback = 0;
        self.forwarded_time_pos = 0;
        self.forwarded_cache_time = 0;
    }
}

const NUMERIC_PERF_WINDOW: Duration = Duration::from_secs(5);

fn record_numeric_input(state: &mut DispatchState, name: &str, borrowed: bool) {
    let Some(perf) = state.numeric_perf.as_mut() else {
        return;
    };
    match name {
        "time-pos" => perf.raw_time_pos += 1,
        "demuxer-cache-time" => perf.raw_cache_time += 1,
        _ => return,
    }
    if borrowed {
        perf.borrowed_fast_path += 1;
    } else {
        perf.generic_fallback += 1;
    }
}

fn record_numeric_forward(state: &mut DispatchState, name: &str) {
    let Some(perf) = state.numeric_perf.as_mut() else {
        return;
    };
    match name {
        "time-pos" => perf.forwarded_time_pos += 1,
        "demuxer-cache-time" => perf.forwarded_cache_time += 1,
        _ => {}
    }
}

fn log_numeric_perf(state: &mut DispatchState, force: bool) {
    let Some(perf) = state.numeric_perf.as_mut() else {
        return;
    };
    let now = Instant::now();
    let elapsed = now.saturating_duration_since(perf.started);
    if !force && elapsed < NUMERIC_PERF_WINDOW {
        return;
    }
    let raw_total = perf.raw_time_pos + perf.raw_cache_time;
    if raw_total > 0 {
        let seconds = elapsed.as_secs_f64().max(f64::EPSILON);
        tracing::info!(
            target: "ytt::perf",
            window_ms = elapsed.as_millis() as u64,
            raw_time_pos_lines = perf.raw_time_pos,
            raw_cache_time_lines = perf.raw_cache_time,
            raw_numeric_hz = raw_total as f64 / seconds,
            borrowed_numeric_lines = perf.borrowed_fast_path,
            generic_numeric_lines = perf.generic_fallback,
            forwarded_time_pos = perf.forwarded_time_pos,
            forwarded_cache_time = perf.forwarded_cache_time,
            "mpv numeric IPC window"
        );
    }
    perf.reset(now);
}

include!("ipc/incoming.rs");

pub(crate) const MPV_IPC_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const MPV_IPC_CONNECT_INITIAL_DELAY: Duration = Duration::from_millis(1);
const MPV_IPC_CONNECT_MAX_DELAY: Duration = Duration::from_millis(15);

/// Exponential backoff from 1 ms up to 10 s while mpv creates the IPC endpoint.
pub async fn connect_retry(path: &str) -> io::Result<Stream> {
    let deadline = Instant::now() + MPV_IPC_CONNECT_TIMEOUT;
    let mut delay = MPV_IPC_CONNECT_INITIAL_DELAY;
    loop {
        let name = path.to_fs_name::<GenericFilePath>()?;
        match Stream::connect(name).await {
            Ok(stream) => return Ok(stream),
            Err(e) => {
                if Instant::now() >= deadline {
                    return Err(e);
                }
                sleep(delay).await;
                delay = (delay * 2).min(MPV_IPC_CONNECT_MAX_DELAY);
            }
        }
    }
}

pub(super) struct ActorInput {
    pub(super) conn: Stream,
    pub(super) cmd_rx: Receiver<PlayerCmd>,
    pub(super) emit: EventSink,
    pub(super) intentional_close: Arc<AtomicBool>,
    pub(super) file_generation_rx: watch::Receiver<u64>,
    pub(super) route_provider: crate::playback_target::PlaybackRouteProviderHandle,
    pub(super) route_revocations: Arc<RouteRevocationRegistry>,
    pub(super) stream_resolver: crate::playback_target::DirectStreamResolverHandle,
    pub(super) cache_runtime: CacheRuntime,
    pub(super) cache_status: Arc<std::sync::Mutex<SharedLongFormSeekStatus>>,
    pub(super) range_cache_bypassed_by_mpv_args: bool,
}

pub(super) async fn run_actor(input: ActorInput) {
    let ActorInput {
        conn,
        mut cmd_rx,
        emit,
        intentional_close,
        file_generation_rx,
        route_provider,
        route_revocations,
        stream_resolver,
        cache_runtime,
        cache_status,
        range_cache_bypassed_by_mpv_args,
    } = input;
    let mut state = DispatchState {
        cache: Some(cache_runtime),
        cache_status: Some(cache_status),
        range_cache_bypassed_by_mpv_args,
        route_revocations,
        stream_resolver: stream_resolver.clone(),
        ..DispatchState::default()
    };
    inherit_owner_file_generation(&mut state, *file_generation_rx.borrow());
    publish_cache_status(&mut state);
    if std::env::var_os("YTM_PERF").is_some() {
        state.numeric_perf = Some(NumericPerfWindow::new());
    }

    let observed_properties = [
        (1u64, "time-pos"),
        (2, "duration"),
        (3, "pause"),
        (4, "volume"),
        (5, "metadata"),
        (6, "demuxer-cache-time"),
        (7, "audio-codec-name"),
        (8, "file-format"),
        // mpv 0.32 legacy correlation (playlist) and natural-EOF fallback (eof-reached).
        (9, "playlist"),
        (10, "eof-reached"),
        (11, "seeking"),
        (12, "demuxer-via-network"),
        (13, "seekable"),
        (14, "partially-seekable"),
        (15, "cache-speed"),
        (16, "paused-for-cache"),
        (17, "audio-device-list"),
        (18, "audio-device"),
        (19, "current-ao"),
        (20, "chapter-list"),
    ];
    let mut batch_wire = Vec::with_capacity(observed_properties.len() * 64);
    for &(id, prop) in &observed_properties {
        remember_pending_command(&mut state, id, format!("observe {prop}"));
        let cmd = proto::cmd_observe(id, prop);
        batch_wire.extend_from_slice(cmd.as_bytes());
        batch_wire.push(b'\n');
    }
    if let Err(error) = wire::write_framed(&conn, &batch_wire).await {
        let exit = transport_exit_or_shutdown(
            &cmd_rx,
            &intentional_close,
            ActorExit::Write {
                operation: "property subscription",
                error,
            },
        );
        finish_actor(exit, &emit);
        return;
    }

    let mut reader = BufReader::new(&conn);
    let mut line: Vec<u8> = Vec::new();
    // Start dynamic request IDs above observation IDs so pending keys never collide.
    let mut request_id: u64 = observed_properties
        .iter()
        .map(|&(id, _)| id)
        .max()
        .unwrap_or(0);
    let mut validating_load: Option<PendingLoadValidation> = None;
    let mut pending_load_boundary: Option<PendingLoadBoundary> = None;
    // Process-global barrier: a newer Load/Stop must not clear uncertainty over cache-on-disk.
    let mut cache_reset_pending = false;
    let mut command_backlog = VecDeque::new();
    let mut seek_flight: Option<SeekFlight> = None;
    let mut seek_sequence = 0u64;
    let mut interactive_burst_gate = InteractiveBurstGate::default();
    let mut cache_watchdog = tokio::time::interval(Duration::from_secs(1));
    cache_watchdog.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let exit = loop {
        if state.audio_output.is_idle()
            && let Some(action) = state.cache_actions.pop_front()
        {
            let Some(action) = prepare_cache_action(&mut state, action) else {
                continue;
            };
            if let CacheAction::EmergencyCloseAndResume {
                file_generation,
                position_secs,
                paused,
                reason,
            } = action
            {
                break ActorExit::CacheEmergency {
                    file_generation,
                    position_secs,
                    paused,
                    reason,
                };
            }
            if let Err(error) =
                dispatch_cache_action(&conn, &emit, &mut state, &mut request_id, action).await
            {
                tracing::error!(%error, "managed cache policy IPC write failed");
                break transport_exit_or_shutdown(
                    &cmd_rx,
                    &intentional_close,
                    cache_io_failure_exit(
                        &state,
                        crate::player::long_form_seek::CacheReason::PropertyVerificationFailed,
                    ),
                );
            }
        }
        if cache_reset_pending
            && state.cache.as_ref().is_some_and(|cache| {
                cache.status().effective == CacheEffectiveState::LatchedUntilClose
            })
        {
            if let Some(cache) = state.cache.as_mut() {
                cache.close_media();
            }
            cache_reset_pending = false;
            publish_cache_status(&mut state);
        }
        if pending_load_boundary
            .as_ref()
            .and_then(PendingLoadBoundary::supersedable_generation)
            .is_some_and(|generation| *file_generation_rx.borrow() > generation)
        {
            let superseded = pending_load_boundary
                .take()
                .expect("superseded validated load remains installed");
            superseded.record_resume_superseded();
            tracing::debug!(
                file_generation = superseded.file_generation(),
                "discarded validated load after a newer file admission"
            );
        }
        // Drain ready commands into the semantic backlog so bursts coalesce before hitting mpv.
        if validating_load.is_none() && seek_flight.is_none() {
            while command_backlog.len() < LOAD_VALIDATION_BACKLOG_CAPACITY {
                match cmd_rx.try_recv() {
                    Ok(cmd) => {
                        interactive_burst_gate.observe_command(&cmd, Instant::now());
                        if !supersede_pending_load_boundary(&cmd, &mut pending_load_boundary) {
                            accept_actor_command(
                                &mut state,
                                cmd,
                                &mut validating_load,
                                &mut command_backlog,
                                &mut seek_flight,
                            );
                        }
                    }
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty)
                    | Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => break,
                }
            }
        }
        // Drain admitted commands first so user input can supersede recovery before load dispatch.
        let pending_load_boundary_ready = pending_load_boundary
            .as_ref()
            .is_some_and(|boundary| !boundary.wait_for_cache_reset() || !cache_reset_pending);
        if pending_load_boundary_ready {
            let boundary = pending_load_boundary
                .take()
                .expect("ready load boundary remains installed");
            let result = match boundary {
                PendingLoadBoundary::Validated(load) => {
                    dispatch_validated_load(&conn, &mut state, &mut request_id, *load).await
                }
                PendingLoadBoundary::RejectedStop {
                    file_generation, ..
                } => {
                    dispatch_rejected_load_stop(
                        &conn,
                        &emit,
                        &mut state,
                        &mut request_id,
                        file_generation,
                    )
                    .await
                }
            };
            if let Err(error) = result {
                break transport_exit_or_shutdown(
                    &cmd_rx,
                    &intentional_close,
                    ActorExit::Write {
                        operation: "load command",
                        error,
                    },
                );
            }
        }
        if let Some(landing) = state.seek_landing.as_mut()
            && landing.request_id.is_none()
        {
            request_id = request_id.wrapping_add(1);
            landing.request_id = Some(request_id);
            if let Err(error) =
                write_json(&conn, &proto::cmd_get_property("time-pos", request_id)).await
            {
                break transport_exit_or_shutdown(
                    &cmd_rx,
                    &intentional_close,
                    ActorExit::Write {
                        operation: "seek position",
                        error,
                    },
                );
            }
        }
        let dispatch_check_at = Instant::now();
        let next_command_ready = state
            .resume
            .front_command()
            .or_else(|| command_backlog.front())
            .is_none_or(|command| {
                command_ready_for_dispatch(&state, command)
                    && interactive_burst_gate.command_ready(command, dispatch_check_at)
            });
        if validating_load.is_none()
            && pending_load_boundary.is_none()
            && !cache_reset_pending
            && seek_flight.is_none()
            && !state.resume.is_awaiting_boundary()
            && state.audio_output.is_idle()
            && next_command_ready
            && let Some(cmd) = pop_next_actor_command(&mut state, &mut command_backlog)
        {
            let seek_purpose = SeekPurpose::for_command(&cmd);
            let prior_epoch = match &cmd {
                PlayerCmd::SeekRelative(_, epoch)
                | PlayerCmd::SeekAbsolute {
                    prior_epoch: epoch, ..
                } => *epoch,
                _ => None,
            };
            if seek_purpose.is_some() {
                state.seek_landing = None;
            }
            interactive_burst_gate.dispatched(&cmd, Instant::now());
            if matches!(cmd, PlayerCmd::Stop)
                && let Some(action) = state
                    .cache
                    .as_mut()
                    .and_then(CacheRuntime::prepare_replacement)
            {
                queue_cache_action(&mut state, Some(action));
                cache_reset_pending = true;
                command_backlog.push_front(cmd);
                publish_cache_status(&mut state);
                continue;
            }
            match begin_or_dispatch_command(
                &conn,
                &emit,
                &mut state,
                &mut request_id,
                &file_generation_rx,
                &route_provider,
                &stream_resolver,
                &mut pending_load_boundary,
                &mut cache_reset_pending,
                cmd,
            )
            .await
            {
                Ok(validation) => {
                    validating_load = validation;
                    if let Some(purpose) = seek_purpose {
                        seek_sequence = seek_sequence.wrapping_add(1);
                        let flight_generation = state.issued_file_generation;
                        begin_resume_seek_observation(&mut state, flight_generation, request_id);
                        let mut flight = SeekFlight::new(
                            seek_sequence,
                            request_id,
                            flight_generation,
                            purpose,
                            state.media_seekable == Some(false),
                        );
                        flight.prior_epoch = prior_epoch;
                        seek_flight = Some(flight);
                        tracing::trace!(
                            sequence = seek_sequence,
                            request_id,
                            file_generation = flight_generation,
                            "seek completion flight dispatched"
                        );
                    }
                    if state.audio_output.is_idle() && !state.cache_actions.is_empty() {
                        continue;
                    }
                }
                Err(error) => {
                    break transport_exit_or_shutdown(
                        &cmd_rx,
                        &intentional_close,
                        ActorExit::Write {
                            operation: "command",
                            error,
                        },
                    );
                }
            }
        }

        let resume_terminal_deadline = resume_position_terminal_deadline(&state);
        let pending_terminal_contract = earliest_terminal_contract(&state);
        let audio_device_selection_deadline = state.audio_output.tokio_deadline();
        let cache_timer_active = state.cache.as_ref().is_some_and(CacheRuntime::timer_active);
        tokio::select! {
            cmd = cmd_rx.recv(), if command_backlog.len() < LOAD_VALIDATION_BACKLOG_CAPACITY => {
                if let Some(exit) = actor_handlers::handle_command(
                    cmd,
                    &mut state,
                    &mut validating_load,
                    &mut pending_load_boundary,
                    &mut command_backlog,
                    &mut seek_flight,
                    &mut interactive_burst_gate,
                ) {
                    break exit;
                }
            },
            validation = async {
                let task = &mut validating_load
                    .as_mut()
                    .expect("validation branch is guarded")
                    .task;
                task.await
            }, if validating_load.is_some() => actor_handlers::handle_validation(
                validation,
                &emit,
                &mut state,
                &mut validating_load,
                &mut pending_load_boundary,
                &mut cache_reset_pending,
            ),
            read = crate::util::io::read_bounded_line_buf(&mut reader, &mut line, MPV_IPC_MAX_LINE) => {
                if let Some(exit) = actor_handlers::handle_read(
                    read,
                    &conn,
                    &cmd_rx,
                    &emit,
                    &intentional_close,
                    &mut state,
                    &mut request_id,
                    &mut seek_flight,
                    &mut line,
                ).await {
                    break exit;
                }
            },
            _ = async {
                let deadline = seek_flight
                    .as_ref()
                    .expect("timeout branch is guarded")
                    .wake_deadline();
                tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
            }, if seek_flight.is_some() => match actor_handlers::handle_seek_timeout(
                &cmd_rx,
                &emit,
                &intentional_close,
                &mut state,
                &mut seek_flight,
            ) {
                Ok(()) => continue,
                Err(exit) => break exit,
            },
            _ = async {
                let deadline = resume_terminal_deadline
                    .expect("resume terminal branch is guarded");
                tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
            }, if resume_terminal_deadline.is_some() => break actor_handlers::handle_resume_timeout(
                    &cmd_rx,
                    &intentional_close,
                    &state,
                ),
            _ = async {
                let deadline = audio_device_selection_deadline
                    .expect("audio device timeout branch is guarded");
                tokio::time::sleep_until(deadline).await;
            }, if audio_device_selection_deadline.is_some() => actor_handlers::handle_audio_timeout(
                &mut state,
                &emit,
            ),
            _ = async {
                let contract = pending_terminal_contract
                    .expect("internal terminal branch is guarded");
                tokio::time::sleep_until(
                    tokio::time::Instant::from_std(contract.deadline),
                ).await;
            }, if pending_terminal_contract.is_some() => break actor_handlers::handle_terminal_timeout(
                pending_terminal_contract,
                &cmd_rx,
                &intentional_close,
                &state,
            ),
            _ = cache_watchdog.tick(), if cache_timer_active => {
                if let Some(exit) = actor_handlers::handle_cache_watchdog(
                    &conn,
                    &cmd_rx,
                    &intentional_close,
                    &mut state,
                    &mut request_id,
                ).await {
                    break exit;
                }
            },
            _ = async {
                let deadline = interactive_burst_gate
                    .wake_deadline()
                    .expect("debounce branch is guarded");
                tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)).await;
            }, if state.audio_output.is_idle()
                && seek_flight.is_none()
                && !next_command_ready
                && interactive_burst_gate
                    .wake_deadline()
                    .is_some_and(|deadline| Instant::now() < deadline)
                && state
                    .resume
                    .front_command()
                    .or_else(|| command_backlog.front())
                    .is_some_and(PlayerCmd::is_interactive_seek) => actor_handlers::handle_debounce_ready(),
            // Yield between queued writes so IPC reads are not starved by a full backlog.
            _ = tokio::task::yield_now(), if validating_load.is_none()
                && pending_load_boundary.is_none()
                && !cache_reset_pending
                && seek_flight.is_none()
                && state.audio_output.is_idle()
                && next_command_ready
                && !command_backlog.is_empty() => actor_handlers::handle_dispatch_yield(),
        }
    };

    if let Some(validation) = validating_load.take() {
        validation.task.abort();
    }
    state.cache_stall.reset();
    log_numeric_perf(&mut state, true);

    let barrier_error = exit.barrier_reason();
    audio_output::fail_pending_commands(&state, &emit, &barrier_error);
    // Revoke routes before TransportClosed so a replacement player cannot reuse generation 1 alongside old routes.
    revoke_all_playback_routes(&mut state);

    // Must be last: the owner may spawn a replacement upon receiving this terminal event.
    finish_actor(exit, &emit);
}

include!("ipc/playback_routes.rs");

async fn dispatch_cache_action(
    conn: &Stream,
    _emit: &EventSink,
    state: &mut DispatchState,
    request_id: &mut u64,
    action: CacheAction,
) -> io::Result<()> {
    if let CacheAction::EmergencyCloseAndResume {
        file_generation,
        position_secs,
        paused,
        reason,
    } = action
    {
        tracing::error!(
            file_generation,
            position_secs,
            paused,
            reason = reason.id(),
            "managed cache safety boundary requires player recycle"
        );
        return Err(io::Error::other(format!(
            "managed cache safety recycle required ({})",
            reason.id()
        )));
    }

    *request_id = request_id.wrapping_add(1);
    let actor_request_id = *request_id;
    let json = match action {
        CacheAction::QueryRanges(_) => {
            proto::cmd_get_property("demuxer-cache-state", actor_request_id)
        }
        CacheAction::SetCacheOnDisk { enabled, .. } => proto::cmd_set_property(
            "cache-on-disk",
            &serde_json::Value::Bool(enabled),
            actor_request_id,
        ),
        CacheAction::ReadBackCacheOnDisk { .. } => {
            proto::cmd_get_property("cache-on-disk", actor_request_id)
        }
        CacheAction::EmergencyCloseAndResume { .. } => unreachable!("handled above"),
    };
    if let Some(cache) = state.cache.as_mut() {
        cache.register(actor_request_id, action);
    }
    write_json(conn, &json).await
}

async fn dispatch_file_cache_query(
    conn: &Stream,
    state: &mut DispatchState,
    request_id: &mut u64,
) -> io::Result<()> {
    let Some(cache) = state.cache.as_mut() else {
        return Ok(());
    };
    let candidate = request_id.wrapping_add(1);
    if !cache.register_file_bytes_query(candidate) {
        return Ok(());
    }
    *request_id = candidate;
    write_json(
        conn,
        &proto::cmd_get_property("demuxer-cache-state", candidate),
    )
    .await
}

async fn dispatch_cache_speed_query(
    conn: &Stream,
    state: &mut DispatchState,
    request_id: &mut u64,
) -> io::Result<()> {
    let Some(cache) = state.cache.as_mut() else {
        return Ok(());
    };
    let candidate = request_id.wrapping_add(1);
    if !cache.register_cache_speed_query(candidate) {
        return Ok(());
    }
    *request_id = candidate;
    write_json(conn, &proto::cmd_get_property("cache-speed", candidate)).await
}

async fn dispatch_command(
    conn: &Stream,
    emit: &EventSink,
    state: &mut DispatchState,
    request_id: &mut u64,
    cmd: PlayerCmd,
    terminal_operation: Option<&'static str>,
) -> io::Result<()> {
    let recovery_terminal_operation = recovery_terminal_operation(state, &cmd);
    let recovery_pause_restore = recovery_terminal_operation == Some("recovery pause restore");
    let terminal_operation = command_terminal_operation(state, &cmd, terminal_operation);
    if let PlayerCmd::SeekAbsolute {
        seconds,
        precision: super::SeekPrecision::InteractiveFast,
        ..
    } = &cmd
    {
        let action = state
            .cache
            .as_mut()
            .and_then(|cache| cache.before_interactive_seek(state.last_confirmed_time, *seconds));
        if let Some(action) = action {
            // Order range snapshot before the user seek without waiting on its reply.
            dispatch_cache_action(conn, emit, state, request_id, action).await?;
            publish_cache_status(state);
        }
    }
    *request_id = request_id.wrapping_add(1);
    let command_request_id = *request_id;
    if audio_output::is_command(&cmd) {
        return audio_output::dispatch_command(conn, emit, state, command_request_id, cmd).await;
    }
    let (json, label, acknowledgement) = match cmd {
        PlayerCmd::Load(_) | PlayerCmd::LoadWithResume(_) => {
            unreachable!("loads start in begin_or_dispatch_command")
        }
        PlayerCmd::SetLongFormSeekOptimization(_) => {
            unreachable!("policy updates are actor-local commands")
        }
        PlayerCmd::RefreshAudioDevices
        | PlayerCmd::SelectAudioDevice { .. }
        | PlayerCmd::ReplayAudioDevice { .. } => {
            unreachable!("audio-output commands are routed above")
        }
        PlayerCmd::Stop => {
            state.cache_stall.reset();
            revoke_all_playback_routes(state);
            state.resolved_watch_urls.clear();
            state.legacy_loads.clear();
            state.legacy_redirect_generation = None;
            state.legacy_latest_playlist_filename = None;
            state.legacy_start_waiting = false;
            state.last_sent_time_sec = None;
            state.last_sent_cache_sec = None;
            state.duration_known = false;
            state.eof_emitted = false;
            state.legacy_pending_end_generation = None;
            state.file_loaded_generation = None;
            state.playback_ready_generation = None;
            state.pending_load_restart_generation = None;
            state.uncorrelated_file_loaded = false;
            state.uncorrelated_load_restart = false;
            state.media_source_contexts.clear();
            state.quarantined_cache_facts = QuarantinedCacheFacts::default();
            if let Some(cache) = state.cache.as_mut() {
                cache.close_media();
            }
            publish_cache_status(state);
            (proto::cmd_stop(command_request_id), "stop".to_owned(), None)
        }
        PlayerCmd::CyclePause => (
            proto::cmd_cycle("pause", command_request_id),
            "cycle pause".to_owned(),
            None,
        ),
        PlayerCmd::SeekRelative(secs, _) => (
            proto::cmd_seek_relative(secs, command_request_id),
            "seek".to_owned(),
            None,
        ),
        PlayerCmd::SeekAbsolute {
            seconds, precision, ..
        } => (
            proto::cmd_seek_absolute(seconds, precision, command_request_id),
            "seek".to_owned(),
            None,
        ),
        PlayerCmd::SetVolume(vol) => (
            proto::cmd_set_volume(vol, command_request_id),
            "set volume".to_owned(),
            None,
        ),
        PlayerCmd::SetAudioFilter(af) => (
            proto::cmd_set_property("af", &serde_json::Value::from(af), command_request_id),
            "set af".to_owned(),
            None,
        ),
        PlayerCmd::AfCommand {
            label,
            param,
            value,
        } => (
            proto::cmd_af_command(&label, &param, &value, command_request_id),
            "af-command".to_owned(),
            None,
        ),
        PlayerCmd::SetProperty { name, value } => {
            let label = format!("set_property {name}");
            (
                proto::cmd_set_property(&name, &value, command_request_id),
                label,
                None,
            )
        }
        PlayerCmd::TrackedProperty(tracked) => {
            let label = format!("set_property {}", tracked.name);
            (
                proto::cmd_set_property(&tracked.name, &tracked.value, command_request_id),
                label,
                Some(tracked.acknowledgement),
            )
        }
        PlayerCmd::SetOverlap(_) => {
            unreachable!("SetOverlap is conductor-local")
        }
    };
    if let Some(operation) = terminal_operation {
        remember_pending_terminal(
            state,
            command_request_id,
            state.issued_file_generation,
            label,
            operation,
        )?;
        if recovery_pause_restore {
            state.resume.finish_dispatch();
        }
    } else if let Some(acknowledgement) = acknowledgement {
        remember_pending_tracked(state, command_request_id, label, acknowledgement)?;
    } else {
        remember_pending_command(state, command_request_id, label);
    }
    write_json(conn, &json).await
}

fn recovery_terminal_operation(state: &DispatchState, command: &PlayerCmd) -> Option<&'static str> {
    state.resume.dispatch_generation()?;
    match command {
        PlayerCmd::SeekAbsolute {
            precision: super::SeekPrecision::Exact,
            ..
        } => Some("recovery exact seek"),
        PlayerCmd::SetProperty { name, .. } if name == "pause" => Some("recovery pause restore"),
        _ => None,
    }
}

fn command_terminal_operation(
    state: &DispatchState,
    command: &PlayerCmd,
    explicit: Option<&'static str>,
) -> Option<&'static str> {
    explicit
        .or_else(|| recovery_terminal_operation(state, command))
        .or_else(|| SeekPurpose::for_command(command).map(|_| "seek"))
}

#[cfg(test)]
mod tests;
