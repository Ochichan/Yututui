use std::collections::HashMap;
use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
use tray_icon::menu::MenuEvent;
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use super::native_menu::{
    NativeMenu, toggle_startup_entry, tooltip_for_state, user_event_from_menu_id,
};
use super::tray_log::{
    init_file_logging, install_tray_panic_hook, report_command_error, report_error,
};
use crate::desktop::app::{
    DesktopApp, DesktopEffect, DesktopEvent, DesktopTransition, DesktopWindowEvent, FrontendReplay,
    WindowKind,
};
use crate::desktop::control;
use crate::desktop::executor::{DesktopCommandExecutor, SubmitError};
use crate::desktop::launch;
use crate::desktop::menu_model::{self, MenuAction};
use crate::desktop::panel::{self, DesktopCommandError, PanelCommand, PanelRequest, PanelTheme};
use crate::desktop::platform::panel_window::MiniPlayerPanel;
use crate::desktop::single_instance::{self, Acquire, ActivationIntent};
use crate::desktop::status::{self, PollConfig, PollUpdate};
use crate::desktop::window_state::DesktopState;
use crate::desktop::{bridge, gateway};
use crate::remote::proto::{InstanceMode, RemoteCommand, Topic};

#[path = "macos_geometry.rs"]
mod geometry;

pub(crate) use geometry::work_area_for_point;

const POLL_THREAD_NAME: &str = "yututray-status";
const COMMAND_THREAD_NAME: &str = "yututray-command";
const GEOMETRY_SAVE_DELAY: Duration = Duration::from_millis(500);
const MINI_WEBVIEW_GRACE: Duration = Duration::from_secs(15);

#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub(super) enum UserEvent {
    Status {
        generation: u64,
        update: PollUpdate,
        restart_fallback: bool,
    },
    ShowMiniPlayer,
    Panel {
        generation: u64,
        request: PanelRequest,
    },
    PanelResult {
        generation: u64,
        id: u64,
        error: Option<DesktopCommandError>,
    },
    Menu(MenuAction),
    /// First daemon menu slot; maps to Start or Stop based on state at click time.
    DaemonPrimary,
    Refresh,
    StartupChanged {
        error: Option<String>,
    },
    Gateway(gateway::GatewayEvent),
    Activation(ActivationIntent),
    Quit,
}

pub fn run(
    initial_intent: ActivationIntent,
    secondary_intent: ActivationIntent,
) -> Result<(), Box<dyn Error>> {
    // Held for process lifetime (tao::EventLoop::run diverges, so this never drops early).
    let _instance = match single_instance::acquire()? {
        Acquire::Primary(guard) => Some(guard),
        Acquire::AlreadyRunning => {
            single_instance::signal_activation(secondary_intent)?;
            return Ok(());
        }
    };

    // Bind immediately after primary lock; DeferredActivations buffers intents until tao proxy exists.
    let deferred_activations =
        single_instance::DeferredActivations::<EventLoopProxy<UserEvent>>::new();
    single_instance::spawn_activation_listener({
        let deferred_activations = deferred_activations.clone();
        move |intent| {
            deferred_activations.deliver_or_defer(intent, |proxy, intent| {
                proxy.send_event(UserEvent::Activation(intent)).is_ok()
            })
        }
    })?;

    crate::desktop::persistence::initialize_writer()?;
    let log_guard = init_file_logging();
    install_tray_panic_hook();

    // Run only in primary so concurrent secondaries never race LaunchAgent plist rewrites.
    crate::desktop::startup::self_heal();

    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    event_loop.set_activation_policy(ActivationPolicy::Accessory);
    event_loop.set_dock_visibility(false);

    let proxy = event_loop.create_proxy();
    let rejected = deferred_activations.install(proxy.clone(), |proxy, intent| {
        proxy.send_event(UserEvent::Activation(intent)).is_ok()
    });
    if rejected != 0 {
        tracing::warn!(target: "ytt_desktop", rejected, "queued activations could not reach the event loop");
    }

    MenuEvent::set_event_handler(Some({
        let proxy = proxy.clone();
        move |event: MenuEvent| {
            if let Some(message) = user_event_from_menu_id(event.id()) {
                let _ = proxy.send_event(message);
            }
        }
    }));

    let mut app = TrayApp::new(proxy.clone(), log_guard, initial_intent)?;

    event_loop.run(move |event, target, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => {
                if let Err(e) = app.init(target) {
                    report_error(e);
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::Resumed => app.reconcile_window_placements(),
            Event::UserEvent(UserEvent::Gateway(ev)) => {
                app.handle_gateway(ev);
            }
            Event::UserEvent(UserEvent::Activation(intent)) => {
                app.handle_activation(intent, target);
            }
            Event::UserEvent(UserEvent::Status {
                generation,
                update,
                restart_fallback,
            }) => {
                app.apply_poll_update(generation, update, restart_fallback);
            }
            Event::UserEvent(UserEvent::ShowMiniPlayer) => {
                let _ = app.dispatch_desktop_event(
                    DesktopEvent::WindowVisibility {
                        kind: WindowKind::Mini,
                        visible: true,
                    },
                    target,
                );
            }
            Event::UserEvent(UserEvent::Panel {
                generation,
                request,
            }) => {
                app.handle_panel_request(generation, request, target);
            }
            Event::UserEvent(UserEvent::PanelResult {
                generation,
                id,
                error,
            }) => {
                app.apply_panel_result(generation, id, error.as_ref());
            }
            Event::UserEvent(UserEvent::Refresh) => {
                app.request_status_now();
            }
            Event::UserEvent(UserEvent::StartupChanged { error }) => {
                app.finish_startup_toggle(error.as_deref());
            }
            Event::UserEvent(UserEvent::Quit) => {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::Menu(action)) => {
                app.handle_action(action);
            }
            Event::UserEvent(UserEvent::DaemonPrimary) => {
                app.handle_daemon_primary();
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                app.handle_window_close(window_id, target);
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Focused(focused),
                ..
            } => {
                app.handle_panel_focus(window_id, focused, target);
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Moved(_) | WindowEvent::Resized(_),
                ..
            } => {
                app.handle_geometry_changed(window_id);
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::ScaleFactorChanged { .. },
                ..
            } => app.handle_scale_factor_changed(window_id),
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Destroyed,
                ..
            } => {
                app.handle_window_destroyed(window_id, target);
            }
            Event::LoopDestroyed => {
                app.shutdown();
            }
            _ => {}
        }
        app.process_deadlines(target);
        if !matches!(*control_flow, ControlFlow::Exit)
            && let Some(deadline) = app.next_deadline()
        {
            *control_flow = ControlFlow::WaitUntil(deadline);
        }
    });
}

struct TrayApp {
    proxy: EventLoopProxy<UserEvent>,
    tray: Option<TrayIcon>,
    menu: Option<NativeMenu>,
    panel: Option<MiniPlayerPanel>,
    gateway: Option<gateway::GatewayHandle>,
    desktop_app: DesktopApp,
    last_conn: gateway::ConnState,
    initial_intent: ActivationIntent,
    last_update: PollUpdate,
    resume_available: bool,
    last_menu_signature: menu_model::MenuSignature,
    poll_shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    poll_thread: Option<thread::JoinHandle<()>>,
    poll_done: Option<std::sync::mpsc::Receiver<()>>,
    poll_generation: Arc<AtomicU64>,
    poll_lane: status::PollLane,
    // Dropped in LoopDestroyed because tao::run() diverges; flushes non-blocking logs.
    log_guard: Option<tracing_appender::non_blocking::WorkerGuard>,
    geometry_dirty_at: Option<Instant>,
    command_executor: Option<DesktopCommandExecutor>,
    panel_teardown_at: Option<Instant>,
    panel_gateway_requests: HashMap<u64, (u64, u64)>,
    startup_toggle_pending: bool,
}

impl TrayApp {
    fn new(
        proxy: EventLoopProxy<UserEvent>,
        log_guard: Option<tracing_appender::non_blocking::WorkerGuard>,
        initial_intent: ActivationIntent,
    ) -> Result<Self, Box<dyn Error>> {
        let mut desktop_app = DesktopApp::default();
        let desktop_state = DesktopState::load();
        desktop_app.restore_mini_pinned(desktop_state.mini_pinned);
        let resume_available = crate::session::resume_available();
        Ok(Self {
            proxy,
            tray: None,
            menu: None,
            panel: None,
            gateway: None,
            desktop_app,
            last_conn: gateway::ConnState::Connecting,
            initial_intent,
            last_update: PollUpdate::disconnected_with_resume(
                control::ControlError::NotRunning,
                resume_available,
            ),
            resume_available,
            last_menu_signature: menu_model::MenuSignature::Disconnected { resume_available },
            poll_shutdown: None,
            poll_thread: None,
            poll_done: None,
            poll_generation: Arc::new(AtomicU64::new(0)),
            poll_lane: status::PollLane::default(),
            log_guard,
            geometry_dirty_at: None,
            command_executor: Some(DesktopCommandExecutor::spawn(COMMAND_THREAD_NAME)?),
            panel_teardown_at: None,
            panel_gateway_requests: HashMap::new(),
            startup_toggle_pending: false,
        })
    }

    fn init(&mut self, target: &EventLoopWindowTarget<UserEvent>) -> Result<(), Box<dyn Error>> {
        let menu = NativeMenu::new(&self.last_update.state)?;
        let icon = template_icon()?;
        let tray = TrayIconBuilder::new()
            .with_id("io.github.ochi.yututui.tray")
            .with_menu(Box::new(menu.root.clone()))
            .with_tooltip(tooltip_for_state(&self.last_update.state))
            .with_icon(icon)
            .with_icon_as_template(true)
            .with_menu_on_left_click(true)
            .with_menu_on_right_click(true)
            .build()?;

        self.tray = Some(tray);
        self.menu = Some(menu);
        self.start_gateway();
        self.handle_activation(self.initial_intent, target);
        Ok(())
    }

    fn dispatch_desktop_event(
        &mut self,
        event: DesktopEvent,
        target: &EventLoopWindowTarget<UserEvent>,
    ) -> Option<FrontendReplay> {
        let transition = self.desktop_app.handle_event(event);
        self.apply_desktop_transition(transition, target)
    }

    fn apply_desktop_transition(
        &mut self,
        transition: DesktopTransition,
        target: &EventLoopWindowTarget<UserEvent>,
    ) -> Option<FrontendReplay> {
        let DesktopTransition { effects, replay } = transition;
        let mut failed_window = None;
        for effect in effects {
            match effect {
                DesktopEffect::EnsureTray => debug_assert!(self.tray.is_some()),
                DesktopEffect::EnsureMiniSurface => {
                    if !self.ensure_panel(target) {
                        failed_window = Some(WindowKind::Mini);
                    }
                }
                DesktopEffect::ShowMini => {
                    if !self.show_panel(target) {
                        failed_window = Some(WindowKind::Mini);
                    }
                }
                DesktopEffect::HideMini => self.hide_panel(),
                DesktopEffect::ApplyWindowPolicy {
                    kind: WindowKind::Mini,
                    policy,
                } => {
                    if let Some(panel) = &self.panel {
                        panel.set_pinned(policy.always_on_top);
                    }
                }
            }
        }
        if let Some(kind) = failed_window {
            let correction = self
                .desktop_app
                .handle_event(DesktopEvent::WindowEvent(DesktopWindowEvent::Hidden(kind)));
            let _ = self.apply_desktop_transition(correction, target);
        }
        replay.map(|(_, replay)| replay)
    }

    fn handle_activation(
        &mut self,
        intent: ActivationIntent,
        target: &EventLoopWindowTarget<UserEvent>,
    ) {
        let _ = self.dispatch_desktop_event(DesktopEvent::Activation(intent), target);
    }

    fn handle_action(&mut self, action: MenuAction) {
        match action {
            MenuAction::ShowMiniPlayer => {
                let _ = self.proxy.send_event(UserEvent::ShowMiniPlayer);
            }
            MenuAction::OpenTui => self.open_tui(),
            MenuAction::Refresh => self.request_status_now(),
            MenuAction::QuitTray => {
                let _ = self.proxy.send_event(UserEvent::Quit);
            }
            MenuAction::StartDaemon => self.start_daemon(false),
            MenuAction::ResumeDaemon => self.start_daemon(true),
            MenuAction::StopDaemon => self.stop_daemon(),
            MenuAction::ToggleStartup => self.toggle_startup(),
            action => {
                if let Some(command) = action.remote_command() {
                    self.send_remote(command);
                }
            }
        }
    }

    fn ensure_panel(&mut self, target: &EventLoopWindowTarget<UserEvent>) -> bool {
        self.panel_teardown_at = None;
        if let Some(panel) = &self.panel {
            if !panel.is_pinned() {
                panel.position_near_cursor();
            }
            panel.apply_update(&self.last_update);
            return panel.ensure_surface();
        }

        let state = DesktopState::load();
        let theme = state
            .mini_theme
            .as_deref()
            .and_then(PanelTheme::from_id)
            .unwrap_or(PanelTheme::Default);
        let proxy = self.proxy.clone();
        match MiniPlayerPanel::create(
            target,
            &self.last_update,
            theme,
            state.mini_pinned,
            move |generation, request| {
                let _ = proxy.send_event(UserEvent::Panel {
                    generation,
                    request,
                });
            },
        ) {
            Ok(panel) => {
                if !panel.is_pinned() {
                    panel.position_near_cursor();
                }
                panel.apply_update(&self.last_update);
                self.panel = Some(panel);
                true
            }
            Err(e) => {
                crate::desktop::native_error::show(
                    "YuTuTui! Mini Player",
                    &format!("Could not create the mini player: {e}"),
                );
                report_error(e);
                false
            }
        }
    }

    fn show_panel(&mut self, target: &EventLoopWindowTarget<UserEvent>) -> bool {
        self.ensure_panel(target) && self.panel.as_ref().is_some_and(MiniPlayerPanel::show)
    }

    fn handle_panel_request(
        &mut self,
        generation: u64,
        request: PanelRequest,
        target: &EventLoopWindowTarget<UserEvent>,
    ) {
        if self
            .panel
            .as_ref()
            .is_none_or(|panel| panel.page_generation() != generation)
        {
            return;
        }
        let PanelRequest { id, command } = request;
        let correlated = id.map(|id| (generation, id));
        match command {
            PanelCommand::FrontendReady => {
                let mut transition = self
                    .desktop_app
                    .handle_event(DesktopEvent::FrontendReady(WindowKind::Mini));
                let replay = transition.replay.take();
                if let Some(panel) = &self.panel {
                    panel.mark_frontend_ready();
                    panel.apply_update(&self.last_update);
                }
                debug_assert!(matches!(replay, Some((WindowKind::Mini, _))));
                let _ = self.apply_desktop_transition(transition, target);
                self.complete_panel_request(correlated, None);
            }
            PanelCommand::Hide => {
                self.complete_panel_request(correlated, None);
                let _ = self.dispatch_desktop_event(
                    DesktopEvent::WindowVisibility {
                        kind: WindowKind::Mini,
                        visible: false,
                    },
                    target,
                );
            }
            PanelCommand::Drag => {
                if let Some(panel) = &self.panel {
                    panel.start_drag();
                }
                self.complete_panel_request(correlated, None);
            }
            PanelCommand::SetTheme(theme) => {
                let mut state = DesktopState::load();
                state.mini_theme = Some(theme.id().to_string());
                let error = state.save_checked().err().map(|error| {
                    DesktopCommandError::new("persist_failed", error.to_string(), true)
                });
                if error.is_none()
                    && let Some(panel) = &self.panel
                {
                    panel.set_theme(theme);
                }
                self.complete_panel_request(correlated, error.as_ref());
            }
            PanelCommand::SetExpanded(expanded) => {
                if let Some(panel) = &self.panel {
                    panel.set_expanded(expanded);
                }
                self.complete_panel_request(correlated, None);
            }
            PanelCommand::SetSharedSheet(open) => {
                if let Some(panel) = &self.panel {
                    panel.set_shared_sheet(open);
                }
                self.complete_panel_request(correlated, None);
            }
            PanelCommand::PersistUi(snapshot) => {
                if let Some(panel) = &self.panel {
                    panel.persist_ui(snapshot);
                }
                self.complete_panel_request(correlated, None);
            }
            PanelCommand::SetPinned(pinned) => {
                let mut state = DesktopState::load();
                state.mini_pinned = pinned;
                if let Some(panel) = &self.panel
                    && let Some(placement) = panel.placement()
                {
                    state.mini = Some(crate::desktop::window_state::Point {
                        x: placement.work_area.x + placement.origin.x,
                        y: placement.work_area.y + placement.origin.y,
                    });
                    state.placement_v2.mini = Some(placement);
                }
                let error = state.save_checked().err().map(|error| {
                    DesktopCommandError::new("persist_failed", error.to_string(), true)
                });
                if let Some(error) = error.as_ref() {
                    self.complete_panel_request(correlated, Some(error));
                    return;
                }
                let _ = self.dispatch_desktop_event(DesktopEvent::MiniPinned(pinned), target);
                self.complete_panel_request(correlated, None);
            }
            PanelCommand::ArtworkFailed => {
                if let Some(panel) = &self.panel {
                    panel.artwork_failed();
                }
                self.complete_panel_request(correlated, None);
            }
            PanelCommand::StartDaemon => self.start_daemon_for_panel(false, correlated),
            PanelCommand::ResumeDaemon => self.start_daemon_for_panel(true, correlated),
            PanelCommand::StopDaemon => self.stop_daemon_for_panel(correlated),
            PanelCommand::OpenTui => self.open_tui_for_panel(correlated),
            PanelCommand::Refresh => {
                self.request_status_now();
                self.complete_panel_request(correlated, None);
            }
            command => {
                if let Some(remote) = command.remote_command() {
                    self.send_panel_remote(remote, correlated);
                } else if let Some(action) = command.menu_action() {
                    self.handle_action(action);
                    self.complete_panel_request(correlated, None);
                }
            }
        }
    }

    fn handle_panel_focus(
        &mut self,
        window_id: tao::window::WindowId,
        focused: bool,
        target: &EventLoopWindowTarget<UserEvent>,
    ) {
        if let Some(panel) = &self.panel
            && panel.window_id() == window_id
        {
            let event = if focused {
                DesktopWindowEvent::Focused(WindowKind::Mini)
            } else {
                DesktopWindowEvent::Blurred(WindowKind::Mini)
            };
            let _ = self.dispatch_desktop_event(DesktopEvent::WindowEvent(event), target);
        }
    }

    fn process_deadlines(&mut self, target: &EventLoopWindowTarget<UserEvent>) {
        let now = Instant::now();
        let transition = self
            .desktop_app
            .handle_event_at(DesktopEvent::Deadline, now);
        let _ = self.apply_desktop_transition(transition, target);
        if self.panel_teardown_at.is_some_and(|due| now >= due) {
            self.panel_teardown_at = None;
            if let Some(panel) = &self.panel {
                panel.teardown_webview();
                let _ = self.dispatch_desktop_event(
                    DesktopEvent::FrontendTornDown(WindowKind::Mini),
                    target,
                );
            }
        }
        if self
            .geometry_dirty_at
            .is_some_and(|dirty| now.duration_since(dirty) >= GEOMETRY_SAVE_DELAY)
        {
            self.geometry_dirty_at = None;
            self.persist_geometry();
        }
    }

    fn handle_window_close(
        &mut self,
        window_id: tao::window::WindowId,
        target: &EventLoopWindowTarget<UserEvent>,
    ) {
        if let Some(panel) = &self.panel
            && panel.window_id() == window_id
        {
            let _ = self.dispatch_desktop_event(
                DesktopEvent::WindowVisibility {
                    kind: WindowKind::Mini,
                    visible: false,
                },
                target,
            );
        }
    }

    fn handle_window_destroyed(
        &mut self,
        window_id: tao::window::WindowId,
        target: &EventLoopWindowTarget<UserEvent>,
    ) {
        if self
            .panel
            .as_ref()
            .is_some_and(|panel| panel.window_id() == window_id)
        {
            self.panel = None;
            self.panel_teardown_at = None;
            let _ = self.dispatch_desktop_event(
                DesktopEvent::WindowEvent(DesktopWindowEvent::Hidden(WindowKind::Mini)),
                target,
            );
            let _ = self
                .dispatch_desktop_event(DesktopEvent::FrontendTornDown(WindowKind::Mini), target);
        }
    }
}

include!("tray_runtime.rs");
include!("macos_support.rs");
