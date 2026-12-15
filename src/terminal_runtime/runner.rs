use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use ratatui_image::thread::ResizeRequest;
use tokio::time::MissedTickBehavior;

use crate::app::{self, App, Cmd, Msg};
use crate::runtime::RuntimeEvent;
use crate::{
    ai, api, artwork, config, download, event, logging, lyrics, media, notify, persist, player,
    remote, resolver, runtime, scrobble, tools, tui, update, zoom,
};

use super::art::log_art_picker;
use super::persistence_shutdown::flush_owner_persistence;
use super::persistent_startup::{PersistentStartupState, TerminalStartupState};
use super::startup::StartupTrace;

mod async_startup;
mod buffered_events;
mod perf_stats;
mod player_startup;
mod recorder_status;
mod runtime_paths;
mod teardown;
#[cfg(test)]
mod teardown_tests;
mod terminal_events;
mod terminal_output;
use async_startup::{AsyncStartup, apply_startup_outcome};
use buffered_events::BufferedWorkerEvents;
use perf_stats::PerfStats;
#[cfg(test)]
use player_startup::spawn_player_startup;
use player_startup::{
    IDLE_MPV_RETIRE_AFTER, PlayerStartup, app_allows_idle_mpv_retire, live_player_runtime,
    spawn_audio_player,
};
#[cfg(test)]
use recorder_status::recorder_capacity_blocked_status;
use runtime_paths::{TerminalRuntimePaths, resolve as terminal_runtime_paths};
use teardown::{LiveOwnerTeardown, complete_owner_teardown};
pub use terminal_events::StartupOwnerProbe;
use terminal_events::TerminalEventWorker;
use terminal_output::{draw_app_frame, draw_full_app_frame, finish_draw_cycle};

fn anim_tick_period(fps: u16) -> Duration {
    Duration::from_millis((1000 / u64::from(fps.max(1))).max(1))
}

/// Start one full period out (`interval_at`) so FPS changes do not fire an immediate extra frame.
fn anim_interval(fps: u16) -> tokio::time::Interval {
    let period = anim_tick_period(fps);
    anim_interval_at(tokio::time::Instant::now() + period, fps)
}

fn anim_interval_at(first_tick: tokio::time::Instant, fps: u16) -> tokio::time::Interval {
    let mut tick = tokio::time::interval_at(first_tick, anim_tick_period(fps));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    tick
}

fn owner_exit_requested(app: &App, shutdown: &player::lifetime::ShutdownLatch) -> bool {
    app.should_quit || shutdown.is_triggered()
}

fn beginner_profile_persistable(
    persistence_read_only: bool,
    config_destination_available: bool,
) -> bool {
    !persistence_read_only && config_destination_available
}

/// Rebuild only on logical FPS changes to preserve the timer grid across inactive periods.
fn sync_animation_interval(
    app: &mut App,
    anim_fps: &mut u16,
    anim_tick: &mut tokio::time::Interval,
) -> bool {
    let new_fps = app.animation_tick_fps();
    if new_fps == *anim_fps {
        return false;
    }
    *anim_fps = new_fps;
    app.reset_animation_cadence();
    *anim_tick = anim_interval(new_fps);
    true
}

const IME_SCRUB_PERIOD: Duration = Duration::from_millis(80);

/// Event-armed burst (`IME_SCRUB_BURST_TICKS` * 80 ms) to scrub preedit ghosts without idle wakeups.
fn ime_scrub_interval() -> tokio::time::Interval {
    let mut interval = tokio::time::interval(IME_SCRUB_PERIOD);
    interval.set_missed_tick_behavior(MissedTickBehavior::Skip);
    interval
}

/// Max ready input events drained per turn before drawing.
const MAX_COALESCED_LOCAL_INPUTS: usize = 16;

fn is_coalesceable_local_msg(msg: &Msg) -> bool {
    match msg {
        Msg::MouseMove { .. } | Msg::MouseDrag { .. } | Msg::MouseScroll { ctrl: false, .. } => {
            true
        }
        Msg::Key(key) => {
            key.modifiers.is_empty()
                && matches!(
                    key.code,
                    crossterm::event::KeyCode::Up
                        | crossterm::event::KeyCode::Down
                        | crossterm::event::KeyCode::PageUp
                        | crossterm::event::KeyCode::PageDown
                )
        }
        _ => false,
    }
}

fn drain_coalesced_local_inputs(
    first: &Msg,
    try_next: &mut impl FnMut() -> Option<crossterm::event::Event>,
    translator: &mut event::Translator,
    scale: (u8, u8),
    app: &mut App,
    deferred_local_msg: &mut Option<Msg>,
) -> Vec<Msg> {
    if !is_coalesceable_local_msg(first) || deferred_local_msg.is_some() {
        return Vec::new();
    }
    let mut batch = Vec::new();
    for _ in 0..MAX_COALESCED_LOCAL_INPUTS {
        let Some(ev) = try_next() else {
            break;
        };
        app.arm_ime_scrub_burst();
        let Some(next_msg) = translator.translate_with_keymap(ev, scale.0, scale.1, &app.keymap)
        else {
            continue;
        };
        if is_coalesceable_local_msg(&next_msg) {
            batch.push(next_msg);
        } else {
            *deferred_local_msg = Some(next_msg);
            break;
        }
    }
    batch
}

/// Coalesce only adjacent time/cache pairs; skipping intervening messages would break ordering.
fn take_adjacent_player_progress_pair(
    first: &Msg,
    pending: &mut BufferedWorkerEvents,
    mut player_is_current: impl FnMut(&crate::player::PlayerEvent) -> bool,
) -> Option<Msg> {
    let first_is_time = matches!(first, Msg::Player(app::PlayerMsg::TimePos(_)));
    let first_is_cache = matches!(first, Msg::Player(app::PlayerMsg::CacheTime(_)));
    if !first_is_time && !first_is_cache {
        return None;
    }

    let next = pending.pop_current(&mut player_is_current)?;
    let complementary = match &next {
        RuntimeEvent::Player(event) => {
            matches!(event.unscoped(), crate::player::PlayerEvent::CacheTime(_)) && first_is_time
                || matches!(event.unscoped(), crate::player::PlayerEvent::TimePos(_))
                    && first_is_cache
        }
        RuntimeEvent::App(Msg::Player(app::PlayerMsg::CacheTime(_))) => first_is_time,
        RuntimeEvent::App(Msg::Player(app::PlayerMsg::TimePos(_))) => first_is_cache,
        _ => false,
    };
    if complementary {
        Some(next.into())
    } else {
        pending.push_front(next);
        None
    }
}

/// Progress turns feed the 1 Hz scrobbler without running OS/remote projections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ObserverPlan {
    project_state: bool,
    drive_scrobble_heartbeat: bool,
}

impl ObserverPlan {
    const INERT: Self = Self {
        project_state: false,
        drive_scrobble_heartbeat: false,
    };
    const PROGRESS: Self = Self {
        project_state: false,
        drive_scrobble_heartbeat: true,
    };
    const PROJECTED: Self = Self {
        project_state: true,
        drive_scrobble_heartbeat: true,
    };

    fn for_messages(first: &Msg, paired: Option<&Msg>) -> Self {
        let progress = |msg: &Msg| {
            matches!(
                msg,
                Msg::Player(app::PlayerMsg::TimePos(_)) | Msg::Player(app::PlayerMsg::CacheTime(_))
            )
        };
        if progress(first) && paired.is_none_or(progress) {
            Self::PROGRESS
        } else if paired.is_none()
            && matches!(first, Msg::AnimTick | Msg::StatusTick | Msg::LyricsTick)
        {
            Self::INERT
        } else {
            Self::PROJECTED
        }
    }
}

fn ime_scrub_state_requires_full_draw(
    reducer_turn_unrendered: bool,
    dirty: bool,
    clear_before_draw_pending: bool,
    radio_stream_active: bool,
) -> bool {
    reducer_turn_unrendered || dirty || clear_before_draw_pending || radio_stream_active
}

fn ime_scrub_requires_full_draw(app: &App, reducer_turn_unrendered: bool) -> bool {
    // Do not turn the 80 ms IME scrub clock into extra full animation frames.
    ime_scrub_state_requires_full_draw(
        reducer_turn_unrendered,
        app.dirty,
        app.clear_before_draw_pending(),
        // Live-radio rendering reads `cache_time_at` even outside dedicated Radio mode.
        app.current_is_radio_stream(),
    ) || !app.ime_scrub_local_projection_fresh()
}

/// Track unrendered turns except skipped animation ticks so IME scrub cannot bypass animation cadence.
fn arm_unrendered_reducer_turn(reducer_turn_unrendered: &mut bool, msg: &Msg) {
    if !matches!(msg, Msg::AnimTick) {
        *reducer_turn_unrendered = true;
    }
}

#[cfg(windows)]
fn is_transient_terminal_draw_error(error: &std::io::Error) -> bool {
    // Recoverable Win32 console errors during Windows Terminal window/taskbar transitions.
    matches!(error.raw_os_error(), Some(6 | 87 | 995))
}

#[cfg(not(windows))]
fn is_transient_terminal_draw_error(_: &std::io::Error) -> bool {
    false
}

fn capture_owner_io_result<T>(
    result: std::io::Result<T>,
    owner_error: &mut Option<anyhow::Error>,
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            debug_assert!(owner_error.is_none(), "owner loop keeps the first error");
            if owner_error.is_none() {
                *owner_error = Some(error.into());
            }
            None
        }
    }
}

struct TerminalBackgroundTasks {
    terminal_events: TerminalEventWorker,
    art_resize: crate::util::background_task::BackgroundTask,
    ytdlp_maintainer: crate::util::background_task::BackgroundTask,
    update_check: crate::util::background_task::BackgroundTask,
}

impl TerminalBackgroundTasks {
    async fn shutdown(&mut self) -> Option<std::io::Error> {
        let (terminal_error, _, _, _) = tokio::join!(
            self.terminal_events.shutdown(),
            self.art_resize.shutdown(),
            self.ytdlp_maintainer.shutdown(),
            self.update_check.shutdown(),
        );
        terminal_error
    }
}

async fn finish_interrupted_startup(
    app: &App,
    persist: &persist::PersistHandle,
    terminal_error: Option<std::io::Error>,
) -> Result<()> {
    match (terminal_error, flush_owner_persistence(app, persist).await) {
        (None, Ok(())) => Ok(()),
        (None, Err(persistence_error)) => Err(persistence_error),
        (Some(terminal_error), Ok(())) => Err(terminal_error.into()),
        (Some(terminal_error), Err(persistence_error)) => Err(anyhow::Error::from(terminal_error)
            .context(format!(
                "persistence shutdown also failed: {persistence_error:#}"
            ))),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn run(
    terminal: &mut tui::AppTerminal,
    startup_state: TerminalStartupState,
    art_picker: Option<ratatui_image::picker::Picker>,
    remote: Option<remote::RemoteServer>,
    mut startup: StartupTrace,
    zoom: zoom::ZoomHandle,
    current_version: &'static str,
    owner_probe: StartupOwnerProbe,
) -> Result<()> {
    let TerminalStartupState {
        config: cfg,
        persistent,
        persistence_access,
        keyboard_input_mode,
        shutdown,
    } = startup_state;
    if shutdown.is_triggered() {
        return Ok(());
    }
    let persistence_read_only = persistence_access.is_read_only();
    let TerminalRuntimePaths {
        data_dir,
        writable_data_dir: player_registry_dir,
        writable_cache_dir,
        recorder_temp_dir,
    } = terminal_runtime_paths(persistence_read_only);
    let _log_guard = writable_cache_dir.as_deref().and_then(|dir| {
        std::fs::create_dir_all(dir).ok()?;
        logging::init(dir)
    });
    startup.mark("logging_init_called");
    startup.enable_logging();
    if let Some(dir) = &player_registry_dir {
        let _ = std::fs::create_dir_all(dir);
        player::lifetime::reap_orphans(dir);
    }
    startup.mark("dirs_ready");

    let notifier = notify::Notifier::detect();

    // Install after `tui::init` so panics also kill mpv under `panic = "abort"`.
    player::lifetime::install_panic_hook();
    let cookie = cfg.effective_cookie();
    // Omit nonexistent cookie paths or yt-dlp errors instead of falling back to anonymous playback.
    let (cookies_file, cookies_warning) =
        cfg.cookies_file_for_external_tools_with_warning(data_dir.as_deref());
    let player_runtime = cfg.player_runtime(cookies_file.clone());
    let download_runtime = cfg.download_runtime(cookies_file.clone());
    let ai_runtime = cfg.ai_runtime();
    startup.mark("cookies_resolved");

    let mut app = App::new(player_runtime.volume);
    app.terminal_keyboard_mode = keyboard_input_mode;
    if player_runtime.cookies_file.is_some() {
        app.arm_cookie_check();
    }
    if let Some(warning) = cookies_warning {
        app.status.text = warning;
    }
    // Defer temp wipe and `mpv --version` probe until after `tools::init` selects the mpv binary.
    if let Some(temp_dir) = recorder_temp_dir.as_ref() {
        app.recorder.temp_dir = temp_dir.clone();
    }
    // Wire zoom before `apply_config` restores the persisted scale.
    app.zoom = zoom.clone();
    app.art.picker = art_picker;
    log_art_picker(app.art.picker.as_ref());
    let PersistentStartupState {
        personal_state,
        personal_state_device_id,
        library,
        session_cache,
        signals,
        download_store,
        playlists: loaded_playlists,
        playlist_repair,
        station,
        romanization,
        deferred_config_persist,
    } = persistent;
    app.personal_state.replace_ledger(personal_state);
    app.personal_state.device_id = personal_state_device_id;
    app.library = Arc::new(library);
    app.signals = Arc::new(signals);
    app.download_store = download_store;
    // Persist count-repaired playlists once so startup does not repeat repairs.
    app.playlists = Arc::new(loaded_playlists);
    if playlist_repair.changed() {
        tracing::warn!(?playlist_repair, "playlists file was repaired on load");
        if playlist_repair.truncated() && app.status.text.is_empty() {
            app.status.kind = app::StatusKind::Info;
            app.status.text = format!(
                "{} ({} {}, {} {})",
                crate::t!(
                    "Saved playlists repaired",
                    "저장된 플레이리스트를 정리했어요",
                    "保存済みプレイリストを修復しました"
                ),
                playlist_repair.playlists_removed,
                crate::t!("lists removed", "개 목록 제거", "件のリストを削除"),
                playlist_repair.songs_removed,
                crate::t!("tracks removed", "곡 제거", "曲を削除")
            );
        }
    }
    app.station = station;
    app.apply_station_profile();
    app.romanization.cache = romanization;

    if let Some(reason) = persistence_access.read_only_reason() {
        tracing::warn!(%reason, "secondary player is running with read-only persistence");
        app.status.kind = app::StatusKind::Error;
        app.status.text = match crate::i18n::current() {
            crate::i18n::Language::Korean => {
                format!("보조 인스턴스 — 변경사항이 저장되지 않습니다: {reason}")
            }
            crate::i18n::Language::Japanese => {
                format!("セカンダリインスタンス — 変更は保存されません: {reason}")
            }
            _ => format!("Secondary instance — changes are not saved: {reason}"),
        };
        // Keep startup warning persistent without arming toast expiry.
        app.dirty = true;
    }

    // Start persistence only after all startup loads pass preflight.
    let persist = persist::spawn();
    persist::install_panic_flush(persist.pending());
    app.apply_config(&cfg);
    let session_commands = app.restore_startup_session(&session_cache);
    startup.mark("app_state_loaded");

    if shutdown.is_triggered() {
        return finish_interrupted_startup(&app, &persist, None).await;
    }
    let mut perf = PerfStats::from_env();
    match draw_app_frame(terminal, &mut app, &mut perf, None) {
        Ok(rendered) => {
            if rendered {
                finish_draw_cycle(&mut app);
            }
        }
        Err(error) => {
            let error = (!shutdown.is_triggered()).then_some(error);
            return finish_interrupted_startup(&app, &persist, error).await;
        }
    }
    startup.mark("first_draw");
    if shutdown.is_triggered() {
        return finish_interrupted_startup(&app, &persist, None).await;
    }
    if std::env::var_os("YTM_EXIT_AFTER_FIRST_DRAW").is_some() {
        startup.mark("exit_after_first_draw");
        flush_owner_persistence(&app, &persist).await?;
        return Ok(());
    }

    // Prove terminal client liveness before spawning any mpv process or probe.
    let (mut events, mut terminal_event_worker, terminal_output) =
        match terminal_events::start(shutdown.clone(), owner_probe) {
            Ok(source) => source,
            Err(error) => {
                let error = (!shutdown.was_triggered_by_signal()).then_some(error);
                return finish_interrupted_startup(&app, &persist, error).await;
            }
        };
    startup.mark("terminal_liveness_ready");

    if shutdown.is_triggered() {
        let terminal_error = terminal_event_worker
            .shutdown()
            .await
            .or_else(|| events.take_failure());
        return finish_interrupted_startup(&app, &persist, terminal_error).await;
    }

    let (worker_tx, mut worker_rx) = runtime::channel(crate::util::backpressure::OWNER_EVENT_QUEUE);
    persist.set_event_sink(runtime::sink(worker_tx.clone(), RuntimeEvent::Persist));

    app.prepare_beginner_onboarding(beginner_profile_persistable(
        persistence_read_only,
        config::config_path().is_some(),
    ));

    let (art_resize_tx, mut art_resize_rx) = crate::util::backpressure::bounded_channel::<
        ResizeRequest,
    >(crate::util::backpressure::ART_RESIZE_QUEUE);
    app.set_art_resize_tx(art_resize_tx);
    let art_resize_msg_tx = worker_tx.clone();
    let art_resize_task =
        crate::util::background_task::BackgroundTask::spawn("artwork resize worker", async move {
            while let Some(mut request) = art_resize_rx.recv().await {
                while let Ok(newer) = art_resize_rx.try_recv() {
                    request = newer;
                }
                match crate::util::blocking::spawn_cpu(move || request.resize_encode()).await {
                    Ok(Ok(response)) => {
                        runtime::emit_callback_observed(
                            &art_resize_msg_tx,
                            RuntimeEvent::ArtworkResized(response),
                        );
                    }
                    Ok(Err(e)) => tracing::warn!(error = ?e, "artwork resize failed"),
                    Err(e) => tracing::warn!(error = ?e, "artwork resize task failed"),
                }
            }
        });

    // Defer maintainer/update check until `AsyncStartup` finishes yt-dlp selection.
    let mut terminal_background = TerminalBackgroundTasks {
        terminal_events: terminal_event_worker,
        art_resize: art_resize_task,
        ytdlp_maintainer: crate::util::background_task::BackgroundTask::disabled(
            "managed yt-dlp maintainer (pending startup)",
        ),
        update_check: crate::util::background_task::BackgroundTask::disabled(
            "update check (pending startup)",
        ),
    };

    if shutdown.is_triggered() {
        player::lifetime::kill_mpv_now();
        let terminal_error = terminal_background
            .shutdown()
            .await
            .or_else(|| events.take_failure());
        return finish_interrupted_startup(&app, &persist, terminal_error).await;
    }

    let open_subsonic_routes = crate::playback_target::PlaybackRouteProviderSlot::default();
    let eager_mpv_start =
        cfg.effective_autoplay_on_start() || std::env::var_os("YTM_PLAY_URL").is_some();
    let mut player_startup = PlayerStartup::idle();
    let mut player_ready_pending = false;
    let mut idle_mpv_retire_at: Option<Instant> = None;
    startup.mark("mpv_spawned");

    let api_handle = api::spawn(cookie, runtime::sink(worker_tx.clone(), RuntimeEvent::Api));
    startup.mark("api_spawned");

    let lyrics_handle = lyrics::spawn(runtime::sink(worker_tx.clone(), RuntimeEvent::Lyrics));

    let sponsorblock_handle =
        crate::sponsorblock::spawn(runtime::sink(worker_tx.clone(), |event| {
            RuntimeEvent::App(Msg::Player(app::PlayerMsg::SponsorBlock(event)))
        }));

    let artwork_handle = artwork::spawn(runtime::sink(worker_tx.clone(), RuntimeEvent::Artwork));

    let download_tx = worker_tx.clone();
    let download_handle = download::spawn(
        move |event| runtime::emit(&download_tx, RuntimeEvent::Download(event)),
        download_runtime.dir.clone(),
        download_runtime.cookies_file.clone(),
        download_runtime.max_concurrent,
    );

    let resolver_handle = resolver::spawn(
        runtime::sink(worker_tx.clone(), RuntimeEvent::Resolver),
        player_runtime.cookies_file.clone(),
    );

    let ai_handle = ai_runtime.key.as_deref().and_then(|key| {
        ai::spawn(
            key,
            ai_runtime.model,
            runtime::sink(worker_tx.clone(), RuntimeEvent::Ai),
        )
    });
    app.ai.available = ai_runtime.assistant_enabled && ai_handle.is_some();

    let scrobble_handle = scrobble::spawn(
        cfg.scrobble_settings(),
        runtime::sink(worker_tx.clone(), RuntimeEvent::Scrobble),
    );

    let mut handles = runtime::RuntimeHandles::new(
        worker_tx.clone(),
        api_handle,
        lyrics_handle,
        sponsorblock_handle,
        artwork_handle,
        download_handle,
        resolver_handle,
        ai_handle,
        scrobble_handle,
        persist.clone(),
        open_subsonic_routes.clone(),
    );
    tools::init_mpv_program(&cfg.tools);
    let mut seeded_ytdlp_pin = if eager_mpv_start {
        tools::seed_cached_selection(&cfg.tools);
        tools::ytdlp_selection().and_then(|sel| sel.pin_for_mpv().map(std::path::Path::to_path_buf))
    } else {
        None
    };
    let mut innertube_prewarmed = false;
    if eager_mpv_start {
        crate::innertube::prewarm();
        innertube_prewarmed = true;
    }
    if eager_mpv_start && crate::deps::on_path(&tools::mpv_program()) {
        let initial_runtime = live_player_runtime(&app, &player_runtime);
        player_startup = spawn_audio_player(
            worker_tx.clone(),
            player_registry_dir.clone(),
            &initial_runtime,
            shutdown.clone(),
            open_subsonic_routes.handle(),
        );
        player_ready_pending = true;
    } else {
        handles.enable_lazy_player();
    }
    for command in session_commands {
        handles.dispatch(&mut app, command);
    }
    if let Some(data_root) = data_dir.clone() {
        let _ = handles.spawn_open_subsonic_reload(
            0,
            crate::open_subsonic::OpenSubsonicPaths::for_data_root(data_root),
        );
    }
    let network_changes = crate::sync::NetworkChangeWatch::start();

    let automatic_sync_active = !persistence_read_only
        && app.personal_state.device_id.is_some()
        && crate::sync::SyncPaths::current()
            .ok()
            .and_then(|paths| crate::sync::service::read_status(&paths).ok())
            .is_some_and(|status| status.configured);
    if automatic_sync_active {
        for command in app.enable_automatic_sync() {
            handles.dispatch(&mut app, command);
        }
    }

    if let Some(cmd) = app.take_beginner_startup_persist() {
        handles.dispatch(&mut app, cmd);
    } else if deferred_config_persist && !persistence_read_only {
        let config = Box::new(app.config.clone());
        handles.dispatch(&mut app, Cmd::Persist(app::PersistCmd::Config(config)));
    }

    let recorder_rx = recorder_temp_dir
        .is_some()
        .then(|| {
            handles.start_recorder_recovery(
                app.recorder.temp_dir.clone(),
                cfg.effective_recording_dir(),
            )
        })
        .flatten();
    let mut async_startup = AsyncStartup::spawn(
        cfg.tools.clone(),
        download_runtime.dir.clone(),
        persistence_read_only,
        shutdown.clone(),
        persist.clone(),
        recorder_rx,
    );
    let autoplay_on_start = cfg.effective_autoplay_on_start();
    let tools_cfg = cfg.tools.clone();
    let update_check_enabled = cfg.update_check_enabled;
    startup.mark("recorder_ready");

    let media_cmd_tx = worker_tx.clone();
    let media_art_tx = worker_tx.clone();
    let mut media = media::MediaSession::new_cancellable(
        cfg.effective_media_controls(),
        move |cmd, callback_cancellation| {
            let event = RuntimeEvent::App(Msg::Media(cmd));
            #[cfg(windows)]
            {
                // SMTC runs on a dedicated thread without a busy-return path; block until admitted or generation cancels.
                runtime::ingress::emit_callback_result_until(
                    &media_cmd_tx,
                    event,
                    callback_cancellation,
                )
            }
            #[cfg(not(windows))]
            {
                if callback_cancellation.is_cancelled() {
                    return Err(crate::util::delivery::DeliveryError::Closed);
                }
                // MPRIS returns busy over D-Bus; macOS runs on the owner thread where blocking would self-deadlock.
                runtime::emit(&media_cmd_tx, event)
            }
        },
        move |ready| {
            runtime::emit_callback_observed(
                &media_art_tx,
                RuntimeEvent::App(Msg::MediaArtworkReady(ready)),
            );
        },
    );
    media.publish(app.media_snapshot());
    // macOS delivers remote-command callbacks via the main run loop; pump while active.
    let mut media_pump = tokio::time::interval(Duration::from_millis(100));
    media_pump.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let mut translator = event::Translator::default();
    let mut ime_scrub = ime_scrub_interval();

    let mut recording_tick = tokio::time::interval(Duration::from_secs(1));
    recording_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut sleep_tick = tokio::time::interval(Duration::from_secs(1));
    sleep_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    // Retries a saturated terminal pause/stop snapshot after playback heartbeats cease.
    let mut scrobble_retry_tick = tokio::time::interval(Duration::from_millis(250));
    scrobble_retry_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut anim_fps = app.animation_tick_fps();
    let mut anim_tick = anim_interval(anim_fps);
    // Start control server and publish descriptor right before the reducer loop.
    let (mut publisher, mut remote_guard) = match remote {
        Some(server) => {
            let (guard, hub) = server.start(runtime::remote_sink(worker_tx.clone()));
            (Some(remote::publish::Publisher::new(hub)), Some(guard))
        }
        None => (None, None),
    };

    let mut pending_worker_events = BufferedWorkerEvents::default();
    let mut pending_shutdown_events: VecDeque<RuntimeEvent> = VecDeque::new();
    let mut deferred_local_msg: Option<Msg> = None;
    let mut long_form_seek_rx: Option<tokio::sync::watch::Receiver<u64>> = None;
    let mut owner_error = None;
    let mut reducer_turn_unrendered = app.dirty;

    enum OwnerTurnInput {
        Local(Msg),
        NetworkReconnect,
        BufferedWorker(RuntimeEvent),
        Worker(RuntimeEvent),
    }

    macro_rules! draw_or_break {
        ($label:lifetime) => {
            if capture_owner_io_result(
                terminal_output.run_io(|deadline| {
                    draw_full_app_frame(
                        terminal,
                        &mut app,
                        &mut perf,
                        &mut reducer_turn_unrendered,
                        deadline,
                    )
                }),
                &mut owner_error,
            )
            .is_none()
            {
                break $label;
            }
        };
    }

    'owner: while !app.should_quit {
        if shutdown.is_triggered() {
            handles.begin_player_shutdown(&mut app);
            break;
        }
        if app.dirty {
            draw_or_break!('owner);
            perf.maybe_log(&app);
            if app.dirty {
                continue;
            }
        }

        let waiting_for_connectivity = app.automatic_sync_waiting_for_connectivity();
        if !waiting_for_connectivity && let Some(network_changes) = network_changes.as_ref() {
            network_changes.park();
        }
        if app_allows_idle_mpv_retire(&app, &handles) {
            idle_mpv_retire_at.get_or_insert_with(|| Instant::now() + IDLE_MPV_RETIRE_AFTER);
        } else {
            idle_mpv_retire_at = None;
        }
        let input = if let Some(pending) =
            pending_worker_events.pop_current(|event| handles.player_event_is_current(event))
        {
            // Drain buffered batch before new input so a queued terminal event cannot reduce against a newer Next.
            OwnerTurnInput::BufferedWorker(pending)
        } else if let Some(local) = deferred_local_msg.take() {
            OwnerTurnInput::Local(local)
        } else {
            let now = Instant::now();
            let status_deadline = app.status_tick_deadline_at(now);
            let lyrics_deadline = app.next_lyrics_deadline_at(now);
            tokio::select! {
                biased;
                _ = shutdown.wait() => {
                    handles.begin_player_shutdown(&mut app);
                    break 'owner;
                },
                _ = crate::sync::NetworkChangeWatch::changed_or_pending(
                    network_changes.as_ref()
                ), if waiting_for_connectivity => OwnerTurnInput::NetworkReconnect,
                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(
                    media.retry_deadline().unwrap_or_else(Instant::now)
                )), if media.retry_deadline().is_some() => {
                    media.publish(app.media_snapshot());
                    continue;
                },
                maybe = events.recv() => match maybe {
                    Some(ev) => {
                        app.arm_ime_scrub_burst();
                        let (cs, rs) = zoom.mouse_scale();
                        match translator.translate_with_keymap(ev, cs, rs, &app.keymap) {
                            Some(m) => OwnerTurnInput::Local(m),
                            None => continue,
                        }
                    }
                    None => {
                        let error = events.take_failure().unwrap_or_else(|| {
                            std::io::Error::new(
                                std::io::ErrorKind::BrokenPipe,
                                "terminal input worker stopped unexpectedly",
                            )
                        });
                        if owner_error.is_none() {
                            owner_error = Some(error.into());
                        }
                        shutdown.trigger();
                        player::lifetime::kill_mpv_now();
                        handles.begin_player_shutdown(&mut app);
                        break 'owner;
                    }
                },
                Some(event) = worker_rx.recv() => {
                    if let RuntimeEvent::Player(player_event) = &event
                        && !handles.player_event_is_current(player_event)
                    {
                        continue;
                    }
                    if event.is_telemetry_wake() {
                        pending_worker_events.extend(worker_tx.drain_coalesced());
                        continue;
                    } else {
                        OwnerTurnInput::Worker(event)
                    }
                },
                outcome = async_startup.recv(), if async_startup.is_pending() => {
                    if shutdown.is_triggered() {
                        handles.begin_player_shutdown(&mut app);
                        break 'owner;
                    }
                    if let Some(outcome) = outcome {
                        for cmd in apply_startup_outcome(
                            &mut app,
                            outcome,
                            &tools_cfg,
                            persistence_read_only,
                        ) {
                            handles.dispatch(&mut app, cmd);
                        }
                    }
                    startup.mark("deps_checked");
                    crate::util::process::trim_allocator_memory();
                    if !persistence_read_only {
                        terminal_background.ytdlp_maintainer = tools::ytdlp::spawn_maintainer(
                            tools_cfg.clone(),
                            runtime::sink(worker_tx.clone(), RuntimeEvent::Tools),
                        );
                        terminal_background.update_check = update::spawn_update_check(
                            current_version,
                            update_check_enabled,
                            runtime::sink(worker_tx.clone(), RuntimeEvent::Update),
                        );
                    }
                    if autoplay_on_start {
                        for cmd in app.update(Msg::Autoplay) {
                            handles.dispatch(&mut app, cmd);
                        }
                    }
                    // Recycle pre-warmed idle mpv if async tool selection picked a different yt-dlp binary.
                    let settled_ytdlp_pin = tools::ytdlp_selection()
                        .and_then(|sel| sel.pin_for_mpv().map(std::path::Path::to_path_buf));
                    let mut ytdlp_pin_changed = false;
                    if settled_ytdlp_pin != seeded_ytdlp_pin {
                        if player_ready_pending
                            && !handles.has_pending_player_intents()
                            && !app.has_loaded_media()
                        {
                            player_startup.cancel_and_join().await;
                            player_ready_pending = false;
                            ytdlp_pin_changed = true;
                        } else if app_allows_idle_mpv_retire(&app, &handles) {
                            let long_form_before = app.playback.long_form_seek_runtime;
                            if handles.retire_idle_player(&app) {
                                long_form_seek_rx = None;
                                sync_long_form_seek_and_publish(
                                    &handles,
                                    &mut app,
                                    long_form_before,
                                    publisher.as_mut(),
                                );
                            }
                            ytdlp_pin_changed = true;
                        }
                    }
                    if !player_ready_pending
                        && !handles.player_is_live()
                        && (eager_mpv_start
                            || handles.needs_lazy_player_start()
                            || ytdlp_pin_changed)
                        && crate::deps::on_path(&tools::mpv_program())
                    {
                        handles.mark_lazy_player_starting();
                        let lazy_runtime = live_player_runtime(&app, &player_runtime);
                        player_startup = spawn_audio_player(
                            worker_tx.clone(),
                            player_registry_dir.clone(),
                            &lazy_runtime,
                            shutdown.clone(),
                            open_subsonic_routes.handle(),
                        );
                        player_ready_pending = true;
                    }
                    if app.dirty {
                        reducer_turn_unrendered = true;
                        draw_or_break!('owner);
                        perf.maybe_log(&app);
                    }
                    continue;
                },
                result = player_startup.recv(), if player_ready_pending => {
                    if shutdown.is_triggered() {
                        handles.begin_player_shutdown(&mut app);
                        break 'owner;
                    }
                    player_ready_pending = false;
                    let result = result.unwrap_or_else(|_| {
                        Err("player startup task stopped before reporting readiness".to_owned())
                    });
                    player_startup.join_finished().await;
                    if shutdown.is_triggered() {
                        // Drop late startup result if shutdown won the race.
                        handles.begin_player_shutdown(&mut app);
                        drop(result);
                        break 'owner;
                    }
                    let long_form_before = app.playback.long_form_seek_runtime;
                    handles.handle_player_ready(result, &mut app);
                    long_form_seek_rx = handles.long_form_seek_watch();
                    sync_long_form_seek_and_publish(
                        &handles,
                        &mut app,
                        long_form_before,
                        publisher.as_mut(),
                    );
                    reducer_turn_unrendered = true;
                    if app.dirty {
                        draw_or_break!('owner);
                        perf.maybe_log(&app);
                    }
                    continue;
                },
                _ = ime_scrub.tick(), if app.should_scrub_ime_preedit() => {
                    app.consume_ime_scrub_tick();
                    let fast_succeeded = if ime_scrub_requires_full_draw(
                        &app,
                        reducer_turn_unrendered,
                    ) {
                        false
                    } else {
                        match terminal_output.run_io(|deadline| {
                            tui::scrub_ime_preedit_until(
                                terminal,
                                app.synchronized_draw_active(),
                                deadline,
                            )
                        }) {
                            Ok(tui::ImeScrubResult::Fast) => {
                                perf.record_ime_fast_scrub();
                                true
                            }
                            Ok(tui::ImeScrubResult::Resized) => false,
                            Err(error) => {
                                tracing::warn!(
                                    error = %error,
                                    "IME terminal scrub failed; retrying with a full draw"
                                );
                                false
                            }
                        }
                    };
                    if !fast_succeeded {
                        draw_or_break!('owner);
                    }
                    perf.maybe_log(&app);
                    continue;
                },
                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(
                    app.automatic_sync_deadline().unwrap_or_else(Instant::now)
                )), if app.automatic_sync_deadline().is_some() => OwnerTurnInput::Local(Msg::AutomaticSyncTick),
                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(
                    status_deadline.unwrap_or(now)
                )), if status_deadline.is_some() => OwnerTurnInput::Local(Msg::StatusTick),
                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(
                    lyrics_deadline.unwrap_or(now)
                )), if lyrics_deadline.is_some() => OwnerTurnInput::Local(Msg::LyricsTick),
                _ = anim_tick.tick(), if app.animation_active() => OwnerTurnInput::Local(Msg::AnimTick),
                _ = recording_tick.tick(), if app.recorder_active() => OwnerTurnInput::Local(Msg::RecordingTick),
                _ = sleep_tick.tick(), if app.sleep_timer_active() => OwnerTurnInput::Local(Msg::SleepTick),
                _ = scrobble_retry_tick.tick(), if handles.scrobble_retry_needed() => {
                    let snapshot = app.media_snapshot();
                    if let Err(error) = handles.scrobble_observe(&snapshot) {
                        tracing::debug!(%error, "scrobble terminal snapshot remains pending");
                    }
                    continue;
                },
                _ = media_pump.tick(), if media.wants_pump() => {
                    media.pump();
                    continue;
                },
                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(
                    idle_mpv_retire_at.unwrap_or_else(Instant::now)
                )), if idle_mpv_retire_at.is_some() => {
                    idle_mpv_retire_at = None;
                    if app_allows_idle_mpv_retire(&app, &handles) {
                        let long_form_before = app.playback.long_form_seek_runtime;
                        if handles.retire_idle_player(&app) {
                            long_form_seek_rx = None;
                            sync_long_form_seek_and_publish(
                                &handles,
                                &mut app,
                                long_form_before,
                                publisher.as_mut(),
                            );
                        }
                    }
                    continue;
                },
                changed = wait_long_form_seek_change(&mut long_form_seek_rx), if long_form_seek_rx.is_some() => {
                    if !changed {
                        long_form_seek_rx = None;
                    }
                    let long_form_before = app.playback.long_form_seek_runtime;
                    sync_long_form_seek_and_publish(
                        &handles,
                        &mut app,
                        long_form_before,
                        publisher.as_mut(),
                    );
                    continue;
                },
            }
        };

        if shutdown.is_triggered() {
            match input {
                OwnerTurnInput::BufferedWorker(event) => pending_worker_events.push_front(event),
                OwnerTurnInput::Worker(event) => pending_shutdown_events.push_back(event),
                OwnerTurnInput::Local(_) | OwnerTurnInput::NetworkReconnect => {}
            }
            handles.begin_player_shutdown(&mut app);
            break;
        }

        let msg = match input {
            OwnerTurnInput::Local(msg) => msg,
            OwnerTurnInput::NetworkReconnect => {
                for command in app.note_webdav_connectivity() {
                    handles.dispatch(&mut app, command);
                }
                continue;
            }
            // Keep `SessionSubscribe` as `RuntimeEvent` past the shutdown check so pre-close requests settle.
            OwnerTurnInput::Worker(RuntimeEvent::Remote(
                remote::server::RemoteEvent::SessionSubscribe {
                    session,
                    frame_id,
                    page_id,
                    topics,
                    settlement,
                },
            )) => {
                let long_form_before = app.playback.long_form_seek_runtime;
                sync_long_form_seek_and_publish(
                    &handles,
                    &mut app,
                    long_form_before,
                    publisher.as_mut(),
                );
                if let Some(publisher) = publisher.as_mut() {
                    publisher.handle_tracked_subscribe(
                        &app.core_view(),
                        &session,
                        page_id.as_deref(),
                        frame_id,
                        &topics,
                        settlement,
                    );
                }
                continue;
            }
            OwnerTurnInput::BufferedWorker(RuntimeEvent::OpenSubsonicReloaded {
                generation,
                result,
            })
            | OwnerTurnInput::Worker(RuntimeEvent::OpenSubsonicReloaded { generation, result }) => {
                handles.install_open_subsonic_runtime(generation, result);
                handles.maintain_open_subsonic_bridge(&app);
                continue;
            }
            OwnerTurnInput::BufferedWorker(RuntimeEvent::OpenSubsonicBridge(import))
            | OwnerTurnInput::Worker(RuntimeEvent::OpenSubsonicBridge(import)) => {
                handles.apply_open_subsonic_bridge_import(&mut app, import);
                handles.maintain_open_subsonic_bridge(&app);
                continue;
            }
            OwnerTurnInput::BufferedWorker(RuntimeEvent::Scrobble(
                crate::scrobble::ScrobbleEvent::OpenSubsonic {
                    event_id,
                    kind,
                    track,
                    confirmation,
                },
            ))
            | OwnerTurnInput::Worker(RuntimeEvent::Scrobble(
                crate::scrobble::ScrobbleEvent::OpenSubsonic {
                    event_id,
                    kind,
                    track,
                    confirmation,
                },
            )) => {
                handles.queue_open_subsonic_scrobble(event_id, kind, track, confirmation);
                continue;
            }
            OwnerTurnInput::BufferedWorker(mut event) | OwnerTurnInput::Worker(mut event) => {
                if let RuntimeEvent::Player(player_event) = &mut event {
                    handles.reconcile_cache_safety_event(player_event);
                }
                if let RuntimeEvent::Persist(
                    crate::persist::PersistEvent::PersonalStateCommitted { state_identity, .. },
                ) = &event
                {
                    handles.note_open_subsonic_personal_state_commit(&app, state_identity);
                }
                event.into()
            }
        };

        let paired_progress =
            take_adjacent_player_progress_pair(&msg, &mut pending_worker_events, |event| {
                handles.player_event_is_current(event)
            });
        let coalesced_local = drain_coalesced_local_inputs(
            &msg,
            &mut || events.try_recv().ok(),
            &mut translator,
            zoom.mouse_scale(),
            &mut app,
            &mut deferred_local_msg,
        );
        let observer_plan = ObserverPlan::for_messages(&msg, paired_progress.as_ref());

        let resized_artwork = matches!(&msg, Msg::ArtworkResized(_))
            || matches!(&paired_progress, Some(Msg::ArtworkResized(_)));
        // Skip fingerprints on progress turns; seeks bump `position_epoch` via a separate message.
        let media_before = observer_plan.project_state.then(|| app.media_fingerprint());
        let long_form_before = app.playback.long_form_seek_runtime;
        arm_unrendered_reducer_turn(&mut reducer_turn_unrendered, &msg);
        for msg in std::iter::once(msg)
            .chain(paired_progress)
            .chain(coalesced_local)
        {
            if shutdown.is_triggered() {
                handles.begin_player_shutdown(&mut app);
                break 'owner;
            }
            if matches!(&msg, Msg::Remote(..)) {
                handles.sync_long_form_seek_status(&mut app);
            }
            let cmds = app.update(msg);
            if !innertube_prewarmed && app.mode == app::Mode::Search {
                crate::innertube::prewarm();
                innertube_prewarmed = true;
            }
            if owner_exit_requested(&app, &shutdown) {
                // Retire player before dispatching other commands from the Quit turn.
                handles.begin_player_shutdown(&mut app);
                break 'owner;
            }
            for cmd in cmds {
                if shutdown.is_triggered() {
                    handles.begin_player_shutdown(&mut app);
                    break 'owner;
                }
                // Handle OSC notifications here (owns stdout) before drawing so they never interleave a frame.
                if let Cmd::DesktopNotify { title, body } = cmd {
                    if capture_owner_io_result(
                        terminal_output.run_io_for(
                            crate::terminal_policy::NOTIFICATION_OUTPUT_TIMEOUT,
                            |deadline| notifier.emit_until(&title, &body, deadline),
                        ),
                        &mut owner_error,
                    )
                    .is_none()
                    {
                        handles.begin_player_shutdown(&mut app);
                        break 'owner;
                    }
                    continue;
                }
                handles.dispatch(&mut app, cmd);
            }
        }
        if !innertube_prewarmed && app.mode == app::Mode::Search {
            crate::innertube::prewarm();
            innertube_prewarmed = true;
        }
        if owner_exit_requested(&app, &shutdown) {
            // Revoke pending replacement before spawn if Quit/signal shared this turn with TransportClosed.
            handles.begin_player_shutdown(&mut app);
            break;
        }
        if handles.take_player_restart_request() {
            player_startup.cancel_and_join().await;
            if seeded_ytdlp_pin.is_none() && tools::ytdlp_selection().is_none() {
                tools::seed_cached_selection(&app.config.tools);
                seeded_ytdlp_pin = tools::ytdlp_selection()
                    .and_then(|sel| sel.pin_for_mpv().map(std::path::Path::to_path_buf));
            }
            // Re-seed live crossfade setting since `SetOverlap` is only sent on toggles.
            let respawn_runtime = live_player_runtime(&app, &player_runtime);
            player_startup = spawn_audio_player(
                worker_tx.clone(),
                player_registry_dir.clone(),
                &respawn_runtime,
                shutdown.clone(),
                open_subsonic_routes.handle(),
            );
            player_ready_pending = true;
        } else if !player_ready_pending && handles.needs_lazy_player_start() {
            if seeded_ytdlp_pin.is_none() && tools::ytdlp_selection().is_none() {
                tools::seed_cached_selection(&app.config.tools);
                seeded_ytdlp_pin = tools::ytdlp_selection()
                    .and_then(|sel| sel.pin_for_mpv().map(std::path::Path::to_path_buf));
            }
            handles.mark_lazy_player_starting();
            let lazy_runtime = live_player_runtime(&app, &player_runtime);
            player_startup = spawn_audio_player(
                worker_tx.clone(),
                player_registry_dir.clone(),
                &lazy_runtime,
                shutdown.clone(),
                open_subsonic_routes.handle(),
            );
            player_ready_pending = true;
        }
        handles.maintain_open_subsonic_bridge(&app);
        if resized_artwork {
            perf.record_art_resize();
        }

        let _fps_changed = sync_animation_interval(&mut app, &mut anim_fps, &mut anim_tick);

        // Draw before OS/remote bookkeeping to minimize keypress-to-frame latency.
        if app.dirty {
            draw_or_break!('owner);
        }

        // Reconcile media controls every turn; re-enabling forces a full snapshot.
        let media_enabled = app.config.effective_media_controls();
        let media_enabled_changed = media.set_enabled(media_enabled);
        let media_enable_publish_due = media_enabled_changed && media_enabled;
        let media_changed = media_before.is_some_and(|before| before != app.media_fingerprint());
        let scrobble_due = observer_plan.drive_scrobble_heartbeat
            && app.media_scrobble_heartbeat_active()
            && handles.scrobble_heartbeat_due();
        let publish_due = media_changed || media_enable_publish_due || media.retry_due();
        if scrobble_due || publish_due {
            let snapshot = app.media_snapshot();
            if (media_changed || scrobble_due)
                && let Err(error) = handles.scrobble_observe(&snapshot)
            {
                let message = if error == crate::util::delivery::DeliveryError::Busy {
                    "Scrobble delivery is busy; retrying the current playback state.".to_owned()
                } else {
                    format!("Scrobble delivery unavailable: {}.", error.reason())
                };
                app.set_status_error(message);
            }
            if publish_due {
                media.publish(snapshot);
            }
        }
        handles.sync_long_form_seek_status(&mut app);
        let long_form_changed = long_form_before != app.playback.long_form_seek_runtime;
        if (observer_plan != ObserverPlan::INERT || long_form_changed)
            && let Some(publisher) = publisher.as_mut()
            && publisher.should_observe(media_changed || media_enabled_changed || long_form_changed)
        {
            publisher.observe(&app.core_view());
        }
        perf.maybe_log(&app);
    }

    // Trigger shutdown before actor joins so terminal heartbeats cannot manufacture a quit failure.
    shutdown.trigger();
    async_startup.cancel_and_join().await;

    // Preserve primary terminal failure even if the biased shutdown branch won `select!`.
    owner_error = teardown::prefer_terminal_failure(owner_error, events.take_failure());

    let mut teardown = LiveOwnerTeardown {
        app: &mut app,
        handles: &mut handles,
        player_startup: &mut player_startup,
        terminal_background: &mut terminal_background,
        media: &mut media,
        publisher: publisher.as_ref(),
        remote_guard: remote_guard.as_mut(),
        persist: &persist,
        pending_worker_events: &mut pending_worker_events,
        pending_shutdown_events: &mut pending_shutdown_events,
        worker_rx: &mut worker_rx,
    };
    complete_owner_teardown(&mut teardown, owner_error).await
}

async fn wait_long_form_seek_change(rx: &mut Option<tokio::sync::watch::Receiver<u64>>) -> bool {
    match rx.as_mut() {
        Some(rx) => rx.changed().await.is_ok(),
        None => std::future::pending().await,
    }
}

fn sync_long_form_seek_and_publish(
    handles: &runtime::RuntimeHandles,
    app: &mut App,
    before: Option<player::SyncedLongFormSeekStatus>,
    publisher: Option<&mut remote::publish::Publisher>,
) {
    handles.sync_long_form_seek_status(app);
    if before != app.playback.long_form_seek_runtime
        && let Some(publisher) = publisher
        && publisher.should_observe(true)
    {
        publisher.observe(&app.core_view());
    }
}

#[cfg(test)]
mod tests;
