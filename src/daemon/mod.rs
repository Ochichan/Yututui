use std::collections::VecDeque;
use std::future::Future;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use crate::remote::client::{self, ClientError};
use crate::remote::proto::{
    InstanceMode, RETAINED_REQUEST_OUTCOMES_CAPABILITY, RemoteCommand, StatusSnapshot,
};
use crate::remote::server::RemoteEvent;
use crate::remote::{
    LONG_FORM_SEEK_OPTIMIZATION_CAPABILITY, PERSONAL_EXPORT_CAPABILITY,
    PERSONAL_STATE_V2_CAPABILITY, WEB_DAV_SYNC_CAPABILITY,
};
use crate::util::process::{self, ProcessProfile};
mod capabilities;
mod cli;
mod effects;
mod engine;
mod events;
mod lyrics_host;
mod observer_plan;
#[cfg(test)]
mod parity_tests;
mod personal_export;
mod personal_sync;
mod serve_setup;
mod shutdown_drain;

use capabilities::daemon_capabilities;
use cli::{ParseOutcome, parse};
use effects::{DaemonEffectTasks, dispatch_engine_effects};
#[cfg(test)]
use events::DaemonTelemetrySlot;
#[cfg(any(windows, test))]
use events::emit_daemon_callback_result_until;
use events::{DaemonEvent, DaemonEventSender, emit_daemon_event, record_daemon_event};
use serve_setup::transport_or_return;
use shutdown_drain::{drain_playback_report_frontier, playback_report_frontier_succeeded};

const EXIT_OK: i32 = 0;
const EXIT_TRANSPORT: i32 = 1;
const EXIT_USAGE: i32 = 2;
const READY_TIMEOUT: Duration = Duration::from_secs(20);

const USAGE: &str = "\
Usage: ytt daemon <command> [flags]

Commands:
  start [--resume]       Start the headless playback daemon
  serve [--from-tray] [--resume]
                         Run the daemon in the foreground
  status [--json]        Print daemon/owner status
  stop                   Stop the daemon if it owns playback

Flags:
  -h, --help             Show this help
";

#[derive(Debug, Clone, PartialEq, Eq)]
enum DaemonCommand {
    Start { resume: bool },
    Serve { from_tray: bool, resume: bool },
    Status { json: bool },
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartOptions {
    pub resume: bool,
    pub from_tray: bool,
    pub executable: Option<PathBuf>,
}

impl StartOptions {
    fn cli(resume: bool) -> Self {
        Self {
            resume,
            from_tray: false,
            executable: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartOutcome {
    Started,
    Resumed,
    AlreadyRunning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DaemonError {
    StandaloneOwner,
    InspectOwner(String),
    ResolveExecutable(String),
    Spawn(String),
    NotReady(String),
    NotRunning(String),
    ResumeRejected(String),
    StopRejected(String),
    Transport(String),
}

impl std::fmt::Display for DaemonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DaemonError::StandaloneOwner => {
                write!(f, "YuTuTui! is already running in standalone TUI mode")
            }
            DaemonError::InspectOwner(message) => {
                write!(f, "could not inspect current owner: {message}")
            }
            DaemonError::ResolveExecutable(message) => write!(f, "{message}"),
            DaemonError::Spawn(message) => write!(f, "{message}"),
            DaemonError::NotReady(message) => write!(f, "{message}"),
            DaemonError::NotRunning(message) => write!(f, "{message}"),
            DaemonError::ResumeRejected(reason) => write!(f, "resume rejected: {reason}"),
            DaemonError::StopRejected(reason) => write!(f, "stop rejected: {reason}"),
            DaemonError::Transport(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for DaemonError {}

pub fn run_cli(args: &[String]) -> i32 {
    let command = match parse(args) {
        Ok(command) => command,
        Err(ParseOutcome::Usage) => {
            print!("{USAGE}");
            return EXIT_OK;
        }
        Err(ParseOutcome::Invalid(message)) => {
            eprintln!("ytt daemon: {message}");
            return EXIT_USAGE;
        }
    };

    // Multi-thread runtime keeps the owner schedulable while `block_in_place` handles callback backpressure.
    let rt = transport_or_return!(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build(),
        "could not start runtime: "
    );
    rt.block_on(run_command(command))
}

async fn run_command(command: DaemonCommand) -> i32 {
    match command {
        DaemonCommand::Start { resume } => start_cli(resume).await,
        DaemonCommand::Serve { from_tray, resume } => serve(from_tray, resume).await,
        DaemonCommand::Status { json } => status(json).await,
        DaemonCommand::Stop => stop_cli().await,
    }
}

async fn start_cli(resume: bool) -> i32 {
    match start_daemon(StartOptions::cli(resume)).await {
        Ok(StartOutcome::AlreadyRunning) => {
            println!("YuTuTui! daemon is already running.");
            EXIT_OK
        }
        Ok(StartOutcome::Resumed) => {
            println!("YuTuTui! daemon resumed the last session.");
            EXIT_OK
        }
        Ok(StartOutcome::Started) => {
            if resume {
                println!("YuTuTui! daemon started and resumed the last session.");
            } else {
                println!("YuTuTui! daemon started.");
            }
            EXIT_OK
        }
        Err(e) => {
            eprintln!("ytt daemon: {e}");
            daemon_error_exit_code(&e)
        }
    }
}

/// Poll shutdown before the handler and discard its result if shutdown won concurrently.
async fn await_owner_handler<T>(
    shutdown: &crate::player::lifetime::ShutdownLatch,
    handler: impl Future<Output = T>,
) -> Option<T> {
    tokio::select! {
        biased;
        _ = shutdown.wait() => None,
        output = handler => (!shutdown.is_triggered()).then_some(output),
    }
}

async fn serve(_from_tray: bool, resume: bool) -> i32 {
    crate::player::lifetime::install_panic_hook();
    // Bind endpoint and acquire persistence lease before any loader, reaper, or logger touches disk.
    let server = match serve_setup::bind_endpoint().await {
        Ok(server) => server,
        Err(exit) => return exit,
    };
    transport_or_return!(serve_setup::initialize_persistence());
    let (raw_event_tx, event_rx) = crate::util::backpressure::bounded_channel::<DaemonEvent>(
        crate::util::backpressure::DAEMON_EVENT_QUEUE,
    );
    let event_tx = DaemonEventSender::new(raw_event_tx);
    let player_event_tx = event_tx.clone();
    // Arm shutdown latch before `Engine::start` because `--resume` may spawn mpv.
    let shutdown = crate::player::lifetime::ShutdownLatch::new();
    let signal_handlers = transport_or_return!(
        serve_setup::spawn_signals(&event_tx, &shutdown),
        "failed to register termination signals: "
    );
    let Some(engine) = serve_setup::start_engine(resume, player_event_tx, &shutdown).await else {
        return EXIT_OK;
    };
    let engine = transport_or_return!(engine);
    if resume && engine.status().title.is_none() {
        eprintln!("ytt daemon: resume rejected: session_empty");
        return EXIT_USAGE;
    }
    // Start logging only after recovery loads succeed so failed recovery writes no cache artifacts.
    let _log_guard = init_daemon_logging();

    let api_event_tx = event_tx.clone();
    let api = crate::api::spawn(engine.api_cookie(), move |event| {
        record_daemon_event(&api_event_tx, DaemonEvent::Api(event));
    });

    let remote_event_tx = event_tx.clone();
    let (remote_guard, session_hub) = server.start(move |event| {
        emit_daemon_event(&remote_event_tx, DaemonEvent::Remote(event)).is_ok()
    });
    let publisher = crate::remote::publish::Publisher::new(session_hub);

    // `YTM_NO_MEDIA_SESSION` disables OS media in headless contexts (CI, ssh, launchd) where
    // macOS has no Aqua session and activating MPNowPlayingInfoCenter wedges the event loop.
    let media_cmd_tx = event_tx.clone();
    let media_art_tx = event_tx.clone();
    let media_session_allowed = std::env::var_os("YTM_NO_MEDIA_SESSION").is_none();
    let media_enabled = daemon_media_enabled(&engine, media_session_allowed);
    let media = crate::media::MediaSession::new_cancellable(
        media_enabled,
        move |cmd, callback_cancellation| {
            let event = DaemonEvent::Media(cmd);
            #[cfg(windows)]
            {
                // SMTC callbacks run on a dedicated thread without a busy-return path; block until admitted or retired.
                emit_daemon_callback_result_until(&media_cmd_tx, event, callback_cancellation)
            }
            #[cfg(not(windows))]
            {
                if callback_cancellation.is_cancelled() {
                    return Err(crate::util::delivery::DeliveryError::Closed);
                }
                emit_daemon_event(&media_cmd_tx, event)
            }
        },
        move |ready| {
            record_daemon_event(&media_art_tx, DaemonEvent::MediaArt(ready));
        },
    );
    let scrobble_event_tx = event_tx.clone();
    let scrobble = crate::scrobble::spawn(engine.scrobble_settings(), move |event| {
        record_daemon_event(&scrobble_event_tx, DaemonEvent::Scrobble(event));
    });

    run_owner_loop(
        event_rx,
        event_tx,
        shutdown,
        signal_handlers,
        engine,
        _log_guard,
        api,
        remote_guard,
        publisher,
        media_session_allowed,
        media,
        scrobble,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_owner_loop(
    mut event_rx: tokio::sync::mpsc::Receiver<DaemonEvent>,
    event_tx: DaemonEventSender,
    shutdown: crate::player::lifetime::ShutdownLatch,
    mut signal_handlers: crate::util::background_task::BackgroundTask,
    mut engine: engine::DaemonEngine,
    // Keep drop order between `api` and `engine` so destructor tracing finishes before log writer shutdown.
    _log_guard: Option<tracing_appender::non_blocking::WorkerGuard>,
    api: crate::api::ApiHandle,
    mut remote_guard: crate::remote::server::InstanceGuard,
    mut publisher: crate::remote::publish::Publisher,
    media_session_allowed: bool,
    mut media: crate::media::MediaSession,
    mut scrobble: crate::scrobble::ScrobbleHandle,
) -> i32 {
    let mut lyrics_host = lyrics_host::LyricsHost::spawn(event_tx.clone());
    let sponsorblock = crate::sponsorblock::spawn({
        let event_tx = event_tx.clone();
        move |event| record_daemon_event(&event_tx, DaemonEvent::SponsorBlock(event))
    });

    if !shutdown.is_triggered() {
        let startup_snapshot = engine.media_snapshot();
        if !shutdown.is_triggered() {
            let _ = scrobble.observe(&startup_snapshot);
        }
        if !shutdown.is_triggered() {
            media.publish(startup_snapshot);
        }
    }
    // macOS delivers remote-command callbacks via the main run loop; pump while active.
    let mut media_pump = tokio::time::interval(Duration::from_millis(100));
    media_pump.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut scrobble_retry_tick = tokio::time::interval(Duration::from_millis(250));
    scrobble_retry_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut sleep_pump = tokio::time::interval(Duration::from_secs(1));
    sleep_pump.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    const DAEMON_PREFETCH_RETRY_BACKOFF: Duration = Duration::from_secs(30);
    let mut effect_tasks = DaemonEffectTasks::new();
    let mut last_prefetch_attempt: Option<(String, Instant)> = None;
    let mut personal_export = personal_export::PersonalExport::default();
    let mut personal_sync = personal_sync::PersonalSync::default();
    let mut pending_events: VecDeque<DaemonEvent> = VecDeque::new();
    macro_rules! dispatch_effects {
        ($effects:expr) => {
            pending_events.extend(dispatch_engine_effects(
                &api,
                &event_tx,
                &shutdown,
                &mut effect_tasks,
                $effects,
            ))
        };
    }
    if !shutdown.is_triggered() {
        let initial_effects = engine.initial_effects();
        dispatch_effects!(initial_effects);
    }
    personal_sync.enable_automatic(&mut engine, &event_tx, &shutdown);
    'owner: loop {
        effect_tasks.reap_finished();
        if shutdown.is_triggered() {
            break 'owner;
        }
        let event = if let Some(event) = pending_events.pop_front() {
            event
        } else {
            tokio::select! {
                biased;
                _ = shutdown.wait() => {
                    break 'owner;
                },
                wake = personal_sync.wait_for_automatic_wake() => {
                    personal_sync.handle_automatic_wake(wake, &mut engine, &event_tx, &shutdown);
                    continue;
                },
                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(
                    media.retry_deadline().unwrap_or_else(Instant::now)
                )), if media.retry_deadline().is_some() => {
                    media.publish(engine.media_snapshot());
                    continue;
                },
                maybe = event_rx.recv() => match maybe {
                    Some(event) => event,
                    None => {
                        shutdown.trigger();
                        break 'owner;
                    },
                },
                _ = media_pump.tick(), if media.wants_pump() => {
                    if shutdown.is_triggered() {
                        break 'owner;
                    }
                    media.pump();
                    continue;
                },
                _ = scrobble_retry_tick.tick(), if scrobble.retry_needed() => {
                    let _ = scrobble.observe(&engine.media_snapshot());
                    continue;
                },
                _ = sleep_pump.tick(), if engine.sleep_timer_active() => {
                    if shutdown.is_triggered() {
                        break 'owner;
                    }
                    let _changed = engine.sleep_tick();
                    continue;
                },
            }
        };
        if shutdown.is_triggered() {
            break 'owner;
        }
        if event.is_telemetry_wake() {
            pending_events.extend(event_tx.drain_coalesced());
            continue;
        }
        let observer = event.observer_context(&engine);
        match event {
            DaemonEvent::Remote(
                RemoteEvent::Command(command, reply)
                | RemoteEvent::SessionCommand {
                    command,
                    origin: _,
                    reply,
                },
            ) => match command {
                RemoteCommand::ExportPersonalData { directory, schema } => {
                    personal_export.start_engine(
                        personal_export::Target::new(
                            directory,
                            schema.unwrap_or(crate::remote::proto::DEFAULT_EXPORT_SCHEMA),
                        ),
                        reply,
                        &engine,
                        &event_tx,
                        &shutdown,
                        &mut effect_tasks,
                    );
                }
                command @ (RemoteCommand::SyncNow | RemoteCommand::SyncRevokeDevice { .. }) => {
                    personal_sync.start_command(command, reply, &mut engine, &event_tx, &shutdown);
                }
                command => {
                    let Some((response, wants_shutdown, effects)) =
                        await_owner_handler(&shutdown, engine.handle_remote(command)).await
                    else {
                        break 'owner;
                    };
                    if shutdown.is_triggered() {
                        break 'owner;
                    }
                    let _ = reply.send(response);
                    if wants_shutdown {
                        shutdown.trigger();
                        break 'owner;
                    }
                    dispatch_effects!(effects);
                }
            },
            DaemonEvent::Remote(RemoteEvent::SessionSubscribe {
                session,
                frame_id,
                page_id,
                topics,
                settlement,
            }) => {
                if shutdown.is_triggered() {
                    break 'owner;
                }
                publisher.handle_tracked_subscribe(
                    &engine.core_view(),
                    &session,
                    page_id.as_deref(),
                    frame_id,
                    &topics,
                    settlement,
                );
                continue;
            }
            DaemonEvent::Player(event) => {
                let Some(effects) =
                    await_owner_handler(&shutdown, engine.handle_player_event(event)).await
                else {
                    break 'owner;
                };
                dispatch_effects!(effects);
            }
            DaemonEvent::Api(event) => {
                let Some(effects) =
                    await_owner_handler(&shutdown, engine.handle_api_event(event)).await
                else {
                    break 'owner;
                };
                dispatch_effects!(effects);
            }
            DaemonEvent::Media(command) => {
                let Some((wants_shutdown, effects)) =
                    await_owner_handler(&shutdown, engine.handle_media(command)).await
                else {
                    break 'owner;
                };
                if wants_shutdown {
                    shutdown.trigger();
                    break 'owner;
                }
                dispatch_effects!(effects);
            }
            DaemonEvent::MediaArt(ready) => {
                if shutdown.is_triggered() {
                    break 'owner;
                }
                engine.set_media_art(ready);
            }
            DaemonEvent::YtdlpHeal { video_id, updated } => {
                let Some(effects) =
                    await_owner_handler(&shutdown, engine.handle_heal_result(video_id, updated))
                        .await
                else {
                    break 'owner;
                };
                dispatch_effects!(effects);
            }
            DaemonEvent::ResolveRetry {
                video_id,
                stream_url,
                cookies_rejected,
            } => {
                let Some(effects) = await_owner_handler(
                    &shutdown,
                    engine.handle_resolve_retry(video_id, stream_url, cookies_rejected),
                )
                .await
                else {
                    break 'owner;
                };
                dispatch_effects!(effects);
            }
            DaemonEvent::TransportRecoveryRetry { generation } => {
                let Some(effects) =
                    await_owner_handler(&shutdown, engine.attempt_transport_recovery(generation))
                        .await
                else {
                    break 'owner;
                };
                dispatch_effects!(effects);
            }
            DaemonEvent::PersonalExportFinished(finished) => personal_export.finish(finished),
            DaemonEvent::PersonalSyncFinished(finished) => {
                personal_sync.finish(*finished, &mut engine, &event_tx, &shutdown)
            }
            DaemonEvent::OpenSubsonicBridge(import) => {
                engine.accept_open_subsonic_bridge_import(&import);
            }
            DaemonEvent::OpenSubsonicReady => {}
            DaemonEvent::Scrobble(crate::scrobble::ScrobbleEvent::OpenSubsonic {
                event_id,
                kind,
                track,
                confirmation,
            }) => {
                engine.queue_open_subsonic_scrobble(event_id, kind, track, confirmation);
            }
            DaemonEvent::Scrobble(event) => {
                log_scrobble_event(event);
            }
            DaemonEvent::Lyrics(crate::lyrics::LyricsEvent::Result { video_id, lines }) => {
                lyrics_host.on_result(&mut publisher, video_id, &lines);
            }
            DaemonEvent::SponsorBlock(crate::sponsorblock::SponsorBlockEvent::Result {
                video_id,
                segments,
            }) => engine.on_sponsorblock_result(video_id, segments),
            DaemonEvent::Signal => {
                shutdown.trigger();
                break 'owner;
            }
            DaemonEvent::TelemetryWake => {
                unreachable!("telemetry wake is handled before dispatch")
            }
        }
        if shutdown.is_triggered() {
            break 'owner;
        }
        engine.maintain_open_subsonic_bridge();
        personal_sync.observe(&mut engine, &event_tx, &shutdown);
        // Reconcile before publishing so an in-flight autoplay request cannot mutate a replacement session.
        engine.reconcile_pending_streaming_request();
        if let Some(watch_url) = engine.next_prefetch_watch_url() {
            if crate::innertube::peek_cached_watch_url(&watch_url).is_some() {
                last_prefetch_attempt = Some((watch_url, Instant::now()));
            } else if crate::innertube::can_resolve_watch_url(&watch_url) {
                let should_schedule = match &last_prefetch_attempt {
                    Some((prev_url, at)) if prev_url == &watch_url => {
                        at.elapsed() >= DAEMON_PREFETCH_RETRY_BACKOFF
                    }
                    _ => true,
                };
                if should_schedule && effect_tasks.schedule_prefetch(&shutdown, watch_url.clone()) {
                    last_prefetch_attempt = Some((watch_url, Instant::now()));
                }
            }
        } else {
            last_prefetch_attempt = None;
        }
        let media_enabled = daemon_media_enabled(&engine, media_session_allowed);
        let media_enabled_changed = media.set_enabled(media_enabled);
        if shutdown.is_triggered() {
            break 'owner;
        }

        // Progress turns only rebase the platform clock to avoid allocating a full media snapshot;
        // if progress triggered a seek (e.g. SponsorBlock), publish the new snapshot and epoch instead.
        let position_epoch_changed = observer.position_epoch_changed(&engine);
        let media_progress_publish_due = observer.position_turn
            && !position_epoch_changed
            && engine
                .media_position_update()
                .is_some_and(|(position, captured_at)| {
                    media.rebase_position(position, captured_at)
                });
        if shutdown.is_triggered() {
            break 'owner;
        }

        let media_changed = observer.media_changed(&engine);
        let scrobble_due = observer.plan.drive_scrobble_heartbeat
            && engine.media_scrobble_heartbeat_active()
            && scrobble.heartbeat_due();
        let media_enable_publish_due = media_enabled_changed && media_enabled;
        if media_changed || scrobble_due || media_progress_publish_due || media_enable_publish_due {
            let snapshot = engine.media_snapshot();
            if shutdown.is_triggered() {
                break 'owner;
            }
            if media_changed || scrobble_due || media_progress_publish_due {
                let _ = scrobble.observe(&snapshot);
            }
            if shutdown.is_triggered() {
                break 'owner;
            }
            if media_changed || media_progress_publish_due || media_enable_publish_due {
                media.publish(snapshot);
            }
            if shutdown.is_triggered() {
                break 'owner;
            }
        }
        let view = engine.core_view();
        publisher.observe(&view);
        lyrics_host.observe(&mut publisher, view.queue.current());
        if let Some(request) = engine.take_sponsorblock_request() {
            let _ = sponsorblock.fetch(request);
        }
    }
    // Latch is set with no await before retiring the player, so queued TransportClosed cannot respawn mpv.
    shutdown.trigger();
    engine.suppress_transport_recovery_for_shutdown();
    // Close remote admission before owner ingress so every accepted request holds a wire-settlement token.
    publisher.quiesce_owner_admission();
    shutdown_drain::seal_final_playback_observation(&mut scrobble, &engine);
    engine.shutdown_media_owners();
    // Unregister OS media before slow drains so a fast successor does not race a stale target.
    let _ = media.set_enabled(false);
    // Keep pumping owner events until scrobble joins so a final OpenSubsonic threshold persists to the bridge.
    let (scrobble_outcome, open_subsonic_outcome, drain) = drain_playback_report_frontier(
        &mut scrobble,
        &event_tx,
        &mut event_rx,
        &mut pending_events,
        &publisher,
        &mut personal_export,
        &mut engine,
    )
    .await;
    personal_export.shutdown();
    personal_sync.shutdown();
    drain.log_summary();
    if !publisher.wait_for_wire_settlements().await {
        crate::remote::await_shutdown_reply_grace().await;
    }
    // Hold endpoint lease through settlement so retries cannot hit a successor; unlink before stopping listener.
    remote_guard.release_endpoint();
    publisher.shutting_down();
    remote_guard.shutdown().await;
    signal_handlers.shutdown().await;
    engine.shutdown_background().await;
    effect_tasks.shutdown().await;
    if playback_report_frontier_succeeded(scrobble_outcome, open_subsonic_outcome) {
        EXIT_OK
    } else {
        EXIT_TRANSPORT
    }
}

fn daemon_media_enabled(engine: &engine::DaemonEngine, media_session_allowed: bool) -> bool {
    media_session_allowed && engine.media_controls_enabled()
}

fn log_scrobble_event(event: crate::scrobble::ScrobbleEvent) {
    use crate::scrobble::ScrobbleEvent;
    match event {
        ScrobbleEvent::OpenSubsonic { .. } => {
            tracing::warn!("music server playback report missed its owner route");
        }
        ScrobbleEvent::SessionInvalid(kind) => {
            tracing::warn!(
                service = kind.label(),
                "scrobble session invalid; run `ytt auth`"
            );
        }
        ScrobbleEvent::QueueStalled { pending } => {
            if pending == 0 {
                tracing::info!("scrobble storage recovered; retained listens were saved");
            } else {
                tracing::warn!(pending, "scrobble queue stalled");
            }
        }
        ScrobbleEvent::QueueDropped { dropped } => {
            tracing::warn!(dropped, "scrobble queue over cap; dropped oldest entries");
        }
        ScrobbleEvent::AuthUrl(_) | ScrobbleEvent::AuthDone { .. } => {
            tracing::info!("unexpected scrobble auth event in daemon");
        }
        ScrobbleEvent::AuthFailed(error) => {
            tracing::warn!(error = %crate::util::sanitize::sanitize_error_text(error), "scrobble auth failed");
        }
    }
}

async fn status(json: bool) -> i32 {
    let response = match client::send(RemoteCommand::Status).await {
        Ok(response) => response,
        Err(e) => {
            eprintln!("ytt daemon: {}", e.human_message());
            return EXIT_TRANSPORT;
        }
    };

    if json {
        match serde_json::to_string(&response) {
            Ok(line) => println!("{line}"),
            Err(e) => {
                eprintln!("ytt daemon: could not encode status: {e}");
                return EXIT_TRANSPORT;
            }
        }
    } else if let Some(status) = response.status {
        let owner = match status.owner_mode {
            InstanceMode::StandaloneTui => "standalone TUI",
            InstanceMode::Daemon => "daemon",
        };
        println!("{owner}: {}", status.human_line());
    } else if let Some(message) = response.message {
        println!("{message}");
    }

    EXIT_OK
}

async fn stop_cli() -> i32 {
    match stop_daemon().await {
        Ok(()) => {
            println!("YuTuTui! daemon stopped.");
            EXIT_OK
        }
        Err(e) => {
            eprintln!("ytt daemon: {e}");
            daemon_error_exit_code(&e)
        }
    }
}

pub async fn start_daemon(options: StartOptions) -> Result<StartOutcome, DaemonError> {
    match current_status().await {
        Ok(status) if status.owner_mode == InstanceMode::Daemon => {
            if options.resume {
                resume_running_daemon().await?;
                return Ok(StartOutcome::Resumed);
            }
            return Ok(StartOutcome::AlreadyRunning);
        }
        Ok(_) => return Err(DaemonError::StandaloneOwner),
        Err(ClientError::NoRunningInstance | ClientError::ConnectFailed) => {}
        Err(e) => return Err(DaemonError::InspectOwner(e.human_message())),
    }

    let mut spawn_options = options.clone();
    spawn_options.resume = false;
    spawn_daemon_process(&spawn_options)?;
    wait_until_ready().await.map_err(DaemonError::NotReady)?;
    if options.resume
        && let Err(e) = resume_running_daemon().await
    {
        let _ = stop_daemon().await;
        return Err(e);
    }
    Ok(StartOutcome::Started)
}

async fn resume_running_daemon() -> Result<(), DaemonError> {
    match client::send(RemoteCommand::ResumeSession).await {
        Ok(response) if response.ok => Ok(()),
        Ok(response) => Err(DaemonError::ResumeRejected(
            response.reason.unwrap_or_else(|| "rejected".to_string()),
        )),
        Err(e) => Err(DaemonError::Transport(e.human_message())),
    }
}

pub async fn stop_daemon() -> Result<(), DaemonError> {
    let status = current_status().await.map_err(|e| match e {
        ClientError::NoRunningInstance => DaemonError::NotRunning(e.human_message()),
        other => DaemonError::Transport(other.human_message()),
    })?;

    if status.owner_mode != InstanceMode::Daemon {
        return Err(DaemonError::StandaloneOwner);
    }

    match client::send(RemoteCommand::Quit).await {
        Ok(response) if response.ok => Ok(()),
        Ok(response) => Err(DaemonError::StopRejected(
            response.reason.unwrap_or_else(|| "rejected".to_string()),
        )),
        Err(e) => Err(DaemonError::Transport(e.human_message())),
    }
}

fn daemon_error_exit_code(error: &DaemonError) -> i32 {
    match error {
        DaemonError::StandaloneOwner
        | DaemonError::ResumeRejected(_)
        | DaemonError::StopRejected(_) => EXIT_USAGE,
        _ => EXIT_TRANSPORT,
    }
}

async fn current_status() -> Result<StatusSnapshot, ClientError> {
    let response = client::send(RemoteCommand::Status).await?;
    response.status.ok_or(ClientError::MalformedResponse)
}
fn spawn_daemon_process(options: &StartOptions) -> Result<(), DaemonError> {
    let exe = match &options.executable {
        Some(path) => path.clone(),
        None => std::env::current_exe().map_err(|e| {
            DaemonError::ResolveExecutable(format!("could not resolve current exe: {e}"))
        })?,
    };
    let mut cmd = std::process::Command::new(exe);
    process::apply_std_env(&mut cmd, ProcessProfile::Daemon);
    cmd.args(["daemon", "serve"]);
    if options.from_tray {
        cmd.arg("--from-tray");
    }
    if options.resume {
        cmd.arg("--resume");
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Detach into a new session so SIGHUP from the launching shell does not kill the daemon.
        // SAFETY: `pre_exec` runs in the child after fork and before exec; `setsid` is
        // an async-signal-safe syscall and reports failure through errno.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
        // `Stdio::null()` spawns with `bInheritHandles=TRUE`, leaking inherited stdout/stderr pipes
        // into the daemon and hanging callers reading them; clear inherit flags before spawning.
        // SAFETY: `GetStdHandle` returns process-owned pseudo/real handles; invalid or
        // null handles are skipped, and clearing HANDLE_FLAG_INHERIT is best-effort.
        unsafe {
            use windows_sys::Win32::Foundation::{
                HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation,
            };
            use windows_sys::Win32::System::Console::{
                GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
            };
            for kind in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
                let handle = GetStdHandle(kind);
                if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                    let _ = SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0);
                }
            }
        }
    }

    cmd.spawn()
        .map(|_| ())
        .map_err(|e| DaemonError::Spawn(format!("could not start daemon process: {e}")))
}

fn init_daemon_logging() -> Option<tracing_appender::non_blocking::WorkerGuard> {
    let dir = daemon_log_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let guard = crate::logging::init_named(&dir, "daemon.log");
    if guard.is_some() {
        tracing::info!(dir = %dir.display(), prefix = "daemon.log", "daemon logging initialized");
    }
    guard
}

fn daemon_log_dir() -> Option<PathBuf> {
    crate::paths::cache_dir().map(|cache_dir| cache_dir.join("logs"))
}

async fn wait_until_ready() -> Result<(), String> {
    let deadline = Instant::now() + READY_TIMEOUT;
    loop {
        let last_error = match current_status().await {
            Ok(status) if status.owner_mode == InstanceMode::Daemon => return Ok(()),
            Ok(_) => {
                return Err("another YuTuTui! owner appeared while starting daemon".to_string());
            }
            Err(e) => e.human_message(),
        };

        if Instant::now() >= deadline {
            return Err(format!("daemon did not become ready: {last_error}"));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
mod tests;
