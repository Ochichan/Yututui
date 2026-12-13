use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use crossterm::event::Event;
use tokio::sync::mpsc;

use crate::config::Config;
use crate::i18n;
use crate::persist::PersistenceAccess;
use crate::terminal_runtime::{self, InteractiveSignals};
use crate::theme::{ThemeConfig, ThemePreset};
use crate::tui;
use crate::zoom::ZoomHandle;

use super::DeckOptions;
use super::artwork::DeckArtwork;
use super::client::{DeckClientEvent, spawn_client};
use super::input::{DeckAction, handle_event};
use super::state::{DeckState, ToastKind};
use super::ui::{self, DeckHitMap};

const FAST_TICK_INTERVAL: Duration = Duration::from_millis(66);
const CLOCK_TICK_INTERVAL: Duration = Duration::from_secs(1);
const INPUT_POLL_SLICE: Duration = Duration::from_millis(80);
const INPUT_CHANNEL_CAPACITY: usize = 64;

pub async fn run(options: DeckOptions, persistence_access: PersistenceAccess) -> Result<()> {
    let cfg = Config::load();
    i18n::set_language(cfg.effective_language());
    let mouse = cfg.effective_mouse();
    let mut theme = cfg.theme.clone();
    if let Some(name) = options.theme_override.as_deref()
        && let Some(preset) = ThemePreset::from_id(name)
    {
        theme = ThemeConfig::default();
        theme.set_preset(preset);
    }

    let signals = InteractiveSignals::install()?;
    signals.set_mouse(mouse);
    let shutdown = signals.shutdown_latch();

    tui::preflight_interactive_terminal()?;
    let startup_deadline = Instant::now() + terminal_runtime::STARTUP_OUTPUT_TIMEOUT;
    let picker = if options.show_art {
        match terminal_runtime::build_art_picker_with_access_until_bounded(
            &persistence_access,
            startup_deadline,
            shutdown.clone(),
            signals.query_cancellation(),
        )
        .await
        {
            Ok(picker) => Some(picker),
            Err(_) if signals.shutdown_requested() => {
                signals.shutdown().await;
                return Ok(());
            }
            Err(_) => Some(ratatui_image::picker::Picker::halfblocks()),
        }
    } else {
        None
    };

    if signals.shutdown_requested() {
        signals.shutdown().await;
        return Ok(());
    }

    let zoom = ZoomHandle::default();
    let (mut terminal, _keyboard_mode) = match tui::init_until(mouse, zoom, startup_deadline) {
        Ok(initialized) => initialized,
        Err(_) if signals.shutdown_requested() => {
            signals.shutdown().await;
            return Ok(());
        }
        Err(error) => {
            signals.shutdown().await;
            return Err(error.into());
        }
    };

    let (client_handle, mut client_rx, client_task) =
        spawn_client(options.auto_start, options.resume);
    let mut input = match spawn_input_reader() {
        Ok(input) => input,
        Err(err) => {
            client_handle.shutdown();
            let _ = tokio::time::timeout(Duration::from_millis(400), client_task).await;
            drop(terminal);
            let _ = tui::restore(mouse);
            signals.shutdown().await;
            return Err(err.into());
        }
    };

    let mut state = DeckState::new(theme, options.show_art, options.show_visualizer);
    let mut artwork = DeckArtwork::new(picker);
    let mut hits = DeckHitMap::default();
    let mut dirty = true;
    let mut clear_before = false;
    let mut run_result: Result<()> = Ok(());

    loop {
        if signals.shutdown_requested() {
            break;
        }
        let now = Instant::now();
        if dirty {
            artwork.sync_target(
                state.show_art,
                state.current_track().and_then(|t| t.artwork.as_ref()),
            );
            if let Err(err) = tui::draw_frame(&mut terminal, true, clear_before, |frame| {
                ui::render(frame, &state, &mut artwork, &mut hits, now);
            }) {
                if !is_terminal_closed(&err) {
                    run_result = Err(err.into());
                }
                break;
            }
            dirty = false;
            clear_before = false;
        }

        let next_tick = if state.wants_fast_tick() {
            Some(FAST_TICK_INTERVAL)
        } else if state.wants_clock_tick(now) {
            Some(CLOCK_TICK_INTERVAL)
        } else {
            None
        };
        let sleep_dur = next_tick.unwrap_or(Duration::from_secs(3600));
        let timer = tokio::time::sleep(sleep_dur);
        tokio::pin!(timer);

        tokio::select! {
            biased;
            _ = shutdown.wait() => break,
            maybe_input = input.rx.recv() => match maybe_input {
                None => break,
                Some(Err(err)) => {
                    if !is_terminal_closed(&err) {
                        run_result = Err(err.into());
                    }
                    break;
                }
                Some(Ok(event)) => {
                    if matches!(event, Event::Resize(_, _)) {
                        clear_before = true;
                    }
                    match handle_event(event, &mut state, &hits) {
                        DeckAction::None => {}
                        DeckAction::Quit => break,
                        DeckAction::Redraw => {
                            dirty = true;
                        }
                        DeckAction::Command(cmd) => {
                            if !client_handle.send_command(cmd) {
                                state.set_toast(
                                    "command queue busy",
                                    ToastKind::Error,
                                    Instant::now(),
                                );
                            }
                            dirty = true;
                        }
                        DeckAction::StartDaemon { resume } => {
                            let now = Instant::now();
                            if client_handle.start_daemon(resume) {
                                state.set_starting_daemon();
                                state.set_toast(
                                    if resume {
                                        "resuming daemon…"
                                    } else {
                                        "starting daemon…"
                                    },
                                    ToastKind::Info,
                                    now,
                                );
                            } else {
                                state.set_toast("command queue busy", ToastKind::Error, now);
                            }
                            dirty = true;
                        }
                        DeckAction::Reconnect => {
                            let now = Instant::now();
                            if client_handle.reconnect() {
                                state.set_connecting();
                            } else {
                                state.set_toast("command queue busy", ToastKind::Error, now);
                            }
                            dirty = true;
                        }
                        DeckAction::ArtDisabled => {
                            state.set_toast(
                                "artwork disabled by --no-art",
                                ToastKind::Info,
                                Instant::now(),
                            );
                            dirty = true;
                        }
                    }
                }
            },
            maybe_client = client_rx.recv() => match maybe_client {
                None => break,
                Some(event) => {
                    let now = Instant::now();
                    match event {
                        DeckClientEvent::Connecting => state.set_connecting(),
                        DeckClientEvent::StartingDaemon => state.set_starting_daemon(),
                        DeckClientEvent::Online { owner_mode } => state.set_online(owner_mode),
                        DeckClientEvent::Offline { reason } => state.set_offline(reason),
                        DeckClientEvent::Push(push) => {
                            if !state.apply_push_event(push, now) && client_handle.reconnect() {
                                state.set_connecting();
                            }
                        }
                        DeckClientEvent::PositionRefresh {
                            track_id,
                            elapsed_ms,
                            duration_ms,
                            paused,
                            position_epoch,
                        } => state.apply_position_refresh(
                            track_id.as_deref(),
                            elapsed_ms,
                            duration_ms,
                            paused,
                            position_epoch,
                            now,
                        ),
                        DeckClientEvent::CommandError(err) => {
                            state.set_toast(err, ToastKind::Error, now);
                        }
                    }
                    dirty = true;
                }
            },
            maybe_art = artwork.recv() => {
                if let Some(decoded) = maybe_art && artwork.apply_decoded(decoded) {
                    dirty = true;
                }
            }
            _ = &mut timer, if next_tick.is_some() => {
                state.tick_animation(Instant::now());
                dirty = true;
            }
        }
    }

    input.stop.store(true, Ordering::Release);
    // Close and drop the receiver before join so a full-channel `blocking_send` unblocks immediately.
    input.rx.close();
    drop(input.rx);
    client_handle.shutdown();
    let _ = tokio::time::timeout(Duration::from_millis(400), client_task).await;
    drop(terminal);
    let restored = tui::restore(mouse);
    let _ = input.thread.join();
    signals.shutdown().await;

    match (run_result, restored) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(err), _) => Err(err),
        (Ok(()), Err(restore_err)) if is_terminal_closed(&restore_err) => Ok(()),
        (Ok(()), Err(restore_err)) => Err(restore_err.into()),
    }
}

struct InputReader {
    stop: Arc<AtomicBool>,
    rx: mpsc::Receiver<io::Result<Event>>,
    thread: std::thread::JoinHandle<()>,
}

fn spawn_input_reader() -> io::Result<InputReader> {
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = Arc::clone(&stop);
    let (tx, rx) = mpsc::channel(INPUT_CHANNEL_CAPACITY);
    let thread = std::thread::Builder::new()
        .name("ytt-deck-input".to_owned())
        .stack_size(256 * 1024)
        .spawn(move || {
            while !thread_stop.load(Ordering::Acquire) {
                match crossterm::event::poll(INPUT_POLL_SLICE) {
                    Ok(true) => match crossterm::event::read() {
                        Ok(event) => {
                            if tx.blocking_send(Ok(event)).is_err() {
                                break;
                            }
                        }
                        Err(err) => {
                            let _ = tx.blocking_send(Err(err));
                            break;
                        }
                    },
                    Ok(false) => {}
                    Err(err) => {
                        let _ = tx.blocking_send(Err(err));
                        break;
                    }
                }
            }
        })?;
    Ok(InputReader { stop, rx, thread })
}

fn is_terminal_closed(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::UnexpectedEof
            | io::ErrorKind::BrokenPipe
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::NotConnected
    ) || is_terminal_closed_errno(err)
}

#[cfg(unix)]
fn is_terminal_closed_errno(err: &io::Error) -> bool {
    matches!(err.raw_os_error(), Some(libc::EIO | libc::ENXIO))
}

#[cfg(not(unix))]
fn is_terminal_closed_errno(_err: &io::Error) -> bool {
    false
}
