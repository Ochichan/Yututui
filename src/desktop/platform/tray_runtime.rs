// Both native hosts include these methods on their own TrayApp. Window creation,
// pointer anchors and event-loop callbacks stay in the platform modules.
impl TrayApp {
    fn start_gateway(&mut self) {
        if self.gateway.is_some() {
            return;
        }
        let proxy = self.proxy.clone();
        self.gateway = Some(gateway::spawn(move |ev| {
            let _ = proxy.send_event(UserEvent::Gateway(ev));
        }));
    }

    fn handle_gateway(&mut self, ev: gateway::GatewayEvent) {
        match ev {
            gateway::GatewayEvent::Connection(state) => {
                let disconnected = match &state {
                    gateway::ConnState::Connecting => {
                        Some(control::ControlError::Transport("connecting".to_string()))
                    }
                    gateway::ConnState::Offline { reason } => {
                        Some(control::ControlError::Transport(reason.clone()))
                    }
                    gateway::ConnState::Online { .. } => None,
                };
                self.desktop_app.set_connection(&state);
                self.last_conn = state;
                if !matches!(self.last_conn, gateway::ConnState::Online { .. }) {
                    let error = DesktopCommandError::new(
                        "offline",
                        "The player connection was interrupted",
                        true,
                    );
                    let pending = self
                        .panel_gateway_requests
                        .drain()
                        .map(|(_, request)| request)
                        .collect::<Vec<_>>();
                    for (generation, request_id) in pending {
                        self.apply_panel_result(generation, request_id, Some(&error));
                    }
                }
                match &self.last_conn {
                    gateway::ConnState::Offline { reason } if reason == "no_v8" => {
                        self.start_polling();
                    }
                    // v7 polling applies only to no_v8; cancel on any other transition.
                    _ => self.stop_polling(),
                }
                if let Some(error) = disconnected {
                    self.apply_update(PollUpdate::disconnected_with_resume(
                        error,
                        self.resume_available,
                    ));
                }
            }
            gateway::GatewayEvent::Frame(env) => self.handle_gateway_frame(env, None),
            gateway::GatewayEvent::PageFrame {
                envelope: env,
                source_generation,
            } => self.handle_gateway_frame(env, source_generation),
            gateway::GatewayEvent::Push {
                sequence,
                topic,
                event,
                envelope: _,
            } => {
                if self.desktop_app.apply_push(sequence, topic, *event) {
                    self.apply_snapshot_locale();
                    if let Some(status) = self.desktop_app.status_projection() {
                        self.apply_update(PollUpdate::connected(status));
                    }
                }
            }
        }
    }

    fn handle_gateway_frame(&mut self, env: bridge::InEnvelope, source_generation: Option<u64>) {
        if source_generation.is_none() && gateway::is_native_request_id(env.id) {
            self.handle_native_command_result(env);
        }
    }

    fn apply_snapshot_locale(&mut self) {
        let Some(settings) = &self.desktop_app.snapshot().settings else {
            return;
        };
        let language = if settings.ui.language == "ko" {
            crate::i18n::Language::Korean
        } else {
            crate::i18n::Language::English
        };
        if crate::i18n::current() != language {
            crate::i18n::set_language(language);
            self.last_menu_signature = menu_model::MenuSignature::Disconnected {
                resume_available: !self.resume_available,
            };
        }
    }

    fn handle_native_command_result(&mut self, env: bridge::InEnvelope) {
        let panel_request = env
            .id
            .and_then(|gateway_id| self.panel_gateway_requests.remove(&gateway_id));
        if panel_request.is_some_and(|(generation, _)| {
            self.panel
                .as_ref()
                .is_none_or(|panel| panel.page_generation() != generation)
        }) {
            // Drop stale-generation results so a gen-1 error cannot toast over a rebuilt gen-2 page.
            return;
        }
        match env.kind {
            bridge::InKind::Res => {
                // v8 pushes are authoritative; response statuses can lag behind accepted pushes.
                self.complete_panel_request(panel_request, None);
            }
            bridge::InKind::Err => {
                let reason = env
                    .payload
                    .as_ref()
                    .and_then(|payload| {
                        payload
                            .get("reason")
                            .or_else(|| payload.get("code"))
                            .and_then(|value| value.as_str())
                    })
                    .unwrap_or("rejected")
                    .to_string();
                let update = PollUpdate {
                    state: self.last_update.state.clone(),
                    error: Some(control::ControlError::Rejected(reason.clone())),
                };
                let command_error = panel::command_error_from_control(
                    update.error.as_ref().expect("rejection error was set"),
                );
                if panel_request.is_none() {
                    report_command_error(&command_error.display_message);
                }
                self.apply_update(update);
                self.complete_panel_request(panel_request, Some(&command_error));
                if reason == "stale_rev"
                    && let Some(gateway) = &self.gateway
                {
                    let _ = gateway.refresh_topic(Topic::Queue);
                }
            }
            _ => self.complete_panel_request(panel_request, None),
        }
    }

    fn start_polling(&mut self) {
        if self.poll_shutdown.is_some() {
            return;
        }
        let generation = self.next_poll_generation();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel();
        self.poll_shutdown = Some(shutdown_tx);
        let proxy = self.proxy.clone();
        let poll_lane = self.poll_lane.clone();
        let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
        let builder = thread::Builder::new().name(POLL_THREAD_NAME.to_string());
        match builder.spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    report_error(format_args!("could not start status runtime: {e}"));
                    let _ = done_tx.send(());
                    return;
                }
            };
            rt.block_on(async move {
                let shutdown = async {
                    let _ = shutdown_rx.await;
                };
                status::run_until_shutdown_with_lane(
                    PollConfig::default(),
                    poll_lane,
                    move |update| {
                        let _ = proxy.send_event(UserEvent::Status {
                            generation,
                            update,
                            restart_fallback: false,
                        });
                    },
                    shutdown,
                )
                .await;
            });
            let _ = done_tx.send(());
        }) {
            Ok(thread) => {
                self.poll_thread = Some(thread);
                self.poll_done = Some(done_rx);
            }
            Err(e) => {
                self.poll_shutdown = None;
                self.poll_done = None;
                report_error(format_args!("could not start status polling thread: {e}"));
            }
        }
    }

    fn stop_polling(&mut self) {
        self.next_poll_generation();
        if let Some(tx) = self.poll_shutdown.take() {
            let _ = tx.send(());
        }
        let stopped = self
            .poll_done
            .take()
            .is_none_or(|done| done.recv_timeout(Duration::from_secs(2)).is_ok());
        if stopped {
            if let Some(thread) = self.poll_thread.take()
                && thread.join().is_err()
            {
                report_error("status polling thread panicked during shutdown");
            }
        } else {
            report_error("status polling thread did not stop before deadline");
            self.poll_thread.take();
        }
    }

    fn apply_poll_update(&mut self, generation: u64, update: PollUpdate, restart_fallback: bool) {
        if generation != self.poll_generation.load(Ordering::Acquire) {
            return;
        }
        if !matches!(self.last_conn, gateway::ConnState::Online { .. }) {
            self.apply_update(update);
        }
        if restart_fallback
            && matches!(
                self.last_conn,
                gateway::ConnState::Offline { ref reason } if reason == "no_v8"
            )
        {
            self.stop_polling();
            self.start_polling();
        }
    }

    fn next_poll_generation(&self) -> u64 {
        self.poll_generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    fn apply_update(&mut self, update: PollUpdate) {
        update
            .state
            .update_known_resume_available(&mut self.resume_available);
        let signature = menu_model::menu_signature(&update.state);
        if signature != self.last_menu_signature {
            if let Some(menu) = &self.menu {
                menu.apply_state(&update.state);
            }
            if let Some(tray) = &self.tray {
                let _ = tray.set_tooltip(Some(tooltip_for_state(&update.state)));
            }
            self.last_menu_signature = signature;
        }
        if let Some(panel) = &self.panel {
            panel.apply_update(&update);
        }
        self.last_update = update;
    }

    fn request_status_now(&self) {
        if self
            .gateway
            .as_ref()
            .is_some_and(gateway::GatewayHandle::is_online)
        {
            return;
        }
        let restart_fallback = matches!(
            self.last_conn,
            gateway::ConnState::Offline { ref reason } if reason == "no_v8"
        );
        let proxy = self.proxy.clone();
        self.submit_command(move |generation| async move {
            let update = status::poll_once_exclusive().await;
            let _ = proxy.send_event(UserEvent::Status {
                generation,
                update,
                restart_fallback,
            });
        });
    }

    fn handle_daemon_primary(&self) {
        let daemon_owner = self
            .last_update
            .state
            .status()
            .is_some_and(|status| status.owner_mode == InstanceMode::Daemon);
        if daemon_owner {
            self.stop_daemon();
        } else {
            self.start_daemon(false);
        }
    }

    fn complete_panel_request(
        &self,
        request: Option<(u64, u64)>,
        error: Option<&DesktopCommandError>,
    ) {
        if let (Some((generation, id)), Some(panel)) = (request, &self.panel)
            && panel.page_generation() == generation
        {
            panel.apply_command_result(id, error);
        }
    }

    fn apply_panel_result(&self, generation: u64, id: u64, error: Option<&DesktopCommandError>) {
        if let Some(panel) = &self.panel
            && panel.page_generation() == generation
        {
            panel.apply_command_result(id, error);
        }
    }

    fn persist_geometry(&self) {
        let mut state = DesktopState::load();
        if let Some(panel) = &self.panel
            && panel.is_pinned()
            && let Some(placement) = panel.placement()
        {
            state.mini = Some(crate::desktop::window_state::Point {
                x: placement.work_area.x + placement.origin.x,
                y: placement.work_area.y + placement.origin.y,
            });
            state.placement_v2.mini = Some(placement);
        }
        state.save();
    }

    fn hide_panel(&mut self) {
        if let Some(panel) = &self.panel {
            panel.hide();
            self.panel_teardown_at = if DesktopState::load().keep_webview_alive {
                None
            } else {
                Some(Instant::now() + MINI_WEBVIEW_GRACE)
            };
        }
    }

    fn handle_geometry_changed(&mut self, window_id: tao::window::WindowId) {
        if let Some(panel) = &self.panel
            && panel.window_id() == window_id
            && panel.is_pinned()
            && !panel.consume_programmatic_geometry_event()
        {
            self.geometry_dirty_at = Some(Instant::now());
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        let blur = self.desktop_app.mini_dismiss_deadline();
        let geometry = self
            .geometry_dirty_at
            .map(|dirty| dirty + GEOMETRY_SAVE_DELAY);
        [blur, geometry, self.panel_teardown_at]
            .into_iter()
            .flatten()
            .min()
    }

    fn send_remote(&self, command: RemoteCommand) {
        if let Some(gateway) = &self.gateway
            && gateway.is_online()
        {
            if let Err(error) = gateway.send_remote(command) {
                report_command_error(format_args!(
                    "could not queue desktop command: {}",
                    error.code()
                ));
            }
            return;
        }
        if !matches!(
            self.last_conn,
            gateway::ConnState::Offline { ref reason } if reason == "no_v8"
        ) {
            report_command_error("player is offline");
            return;
        }
        let proxy = self.proxy.clone();
        self.submit_command(move |generation| async move {
            if let Err(e) = control::send_remote(command).await {
                report_command_error(e);
            }
            let update = status::poll_once_exclusive().await;
            let _ = proxy.send_event(UserEvent::Status {
                generation,
                update,
                restart_fallback: true,
            });
        });
    }

    fn send_panel_remote(&mut self, command: RemoteCommand, request: Option<(u64, u64)>) {
        if let Some(gateway) = &self.gateway
            && gateway.is_online()
        {
            match gateway.send_remote(command) {
                Ok(gateway_id) => {
                    if let Some(request) = request {
                        self.panel_gateway_requests.insert(gateway_id, request);
                    }
                }
                Err(error) => {
                    let error = DesktopCommandError::new(
                        error.code(),
                        format!("Could not queue command: {}", error.code()),
                        true,
                    );
                    self.complete_panel_request(request, Some(&error));
                }
            }
            return;
        }
        if !matches!(
            self.last_conn,
            gateway::ConnState::Offline { ref reason } if reason == "no_v8"
        ) {
            let error = DesktopCommandError::new("offline", "Player is offline", true);
            self.complete_panel_request(request, Some(&error));
            return;
        }
        let proxy = self.proxy.clone();
        self.submit_panel_command(request, move |generation| async move {
            let result = control::send_remote(command).await;
            if let Some((page_generation, id)) = request {
                let error = result.as_ref().err().map(panel::command_error_from_control);
                let _ = proxy.send_event(UserEvent::PanelResult {
                    generation: page_generation,
                    id,
                    error,
                });
            }
            let update = status::poll_once_exclusive().await;
            let _ = proxy.send_event(UserEvent::Status {
                generation,
                update,
                restart_fallback: true,
            });
        });
    }

    fn start_daemon_for_panel(&self, resume: bool, request: Option<(u64, u64)>) {
        let proxy = self.proxy.clone();
        self.submit_panel_lifecycle_command(request, move |_| async move {
            let result = control::start_daemon(resume).await;
            if let Some((page_generation, id)) = request {
                let error = result.as_ref().err().map(panel::command_error_from_control);
                let _ = proxy.send_event(UserEvent::PanelResult {
                    generation: page_generation,
                    id,
                    error,
                });
            }
            let _ = proxy.send_event(UserEvent::Refresh);
        });
    }

    fn stop_daemon_for_panel(&self, request: Option<(u64, u64)>) {
        let proxy = self.proxy.clone();
        self.submit_panel_lifecycle_command(request, move |_| async move {
            let result = control::stop_daemon().await;
            if let Some((page_generation, id)) = request {
                let error = result.as_ref().err().map(panel::command_error_from_control);
                let _ = proxy.send_event(UserEvent::PanelResult {
                    generation: page_generation,
                    id,
                    error,
                });
            }
            let _ = proxy.send_event(UserEvent::Refresh);
        });
    }

    fn start_daemon(&self, resume: bool) {
        let proxy = self.proxy.clone();
        self.submit_lifecycle_command(move |_| async move {
            if let Err(e) = control::start_daemon(resume).await {
                report_command_error(e);
            }
            let _ = proxy.send_event(UserEvent::Refresh);
        });
    }

    fn toggle_startup(&mut self) {
        if self.startup_toggle_pending {
            return;
        }
        self.startup_toggle_pending = true;
        if let Some(menu) = &self.menu {
            menu.set_startup_pending(true);
        }
        let proxy = self.proxy.clone();
        let submit = self
            .command_executor
            .as_ref()
            .ok_or(SubmitError::Closed)
            .and_then(|executor| {
                executor.submit_lifecycle(move || async move {
                    let error = tokio::task::spawn_blocking(|| {
                        toggle_startup_entry().err().map(|error| error.to_string())
                    })
                    .await
                    .unwrap_or_else(|error| Some(format!("startup worker failed: {error}")));
                    let _ = proxy.send_event(UserEvent::StartupChanged { error });
                })
            });
        if let Err(error) = submit {
            self.finish_startup_toggle(Some(&error.to_string()));
        }
    }

    fn finish_startup_toggle(&mut self, error: Option<&str>) {
        self.startup_toggle_pending = false;
        if let Some(error) = error {
            report_error(format_args!("could not update login startup: {error}"));
            crate::desktop::native_error::show(
                "YuTuTui! Desktop",
                &format!("Could not update login startup: {error}"),
            );
        }
        if let Some(menu) = &self.menu {
            menu.apply_startup_status();
        }
    }

    fn stop_daemon(&self) {
        let proxy = self.proxy.clone();
        self.submit_lifecycle_command(move |_| async move {
            if let Err(e) = control::stop_daemon().await {
                report_command_error(e);
            }
            let _ = proxy.send_event(UserEvent::Refresh);
        });
    }

    fn reconcile_window_placements(&mut self) {
        let mut persist = false;
        if let Some(panel) = &self.panel {
            let changed = panel.reconcile_live_placement();
            persist |= changed && panel.is_pinned();
        }
        if persist {
            self.geometry_dirty_at = Some(Instant::now());
        }
    }

    fn handle_scale_factor_changed(&mut self, window_id: tao::window::WindowId) {
        if let Some(panel) = &self.panel
            && panel.window_id() == window_id
        {
            panel.reconcile_live_placement();
            if panel.is_pinned() {
                self.geometry_dirty_at = Some(Instant::now());
            }
        }
    }

    fn open_tui(&self) {
        let proxy = self.proxy.clone();
        self.submit_lifecycle_command(move |_| async move {
            match tokio::task::spawn_blocking(launch::open_tui).await {
                Ok(Ok(_)) => {
                    let _ = proxy.send_event(UserEvent::Refresh);
                }
                Ok(Err(error)) => report_command_error(error),
                Err(error) => {
                    report_command_error(format_args!("terminal launch worker failed: {error}"));
                }
            }
        });
    }

    fn open_tui_for_panel(&self, request: Option<(u64, u64)>) {
        let proxy = self.proxy.clone();
        self.submit_panel_lifecycle_command(request, move |_| async move {
            let error = match tokio::task::spawn_blocking(launch::open_tui).await {
                Ok(Ok(_)) => {
                    let _ = proxy.send_event(UserEvent::Refresh);
                    None
                }
                Ok(Err(error)) => Some(error.to_string()),
                Err(error) => Some(format!("terminal launch worker failed: {error}")),
            };
            if let Some((generation, id)) = request {
                let error =
                    error.map(|message| DesktopCommandError::new("launch_failed", message, true));
                let _ = proxy.send_event(UserEvent::PanelResult {
                    generation,
                    id,
                    error,
                });
            }
        });
    }

    fn submit_command<F, Fut>(&self, make_future: F)
    where
        F: FnOnce(u64) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + 'static,
    {
        let result = self
            .command_executor
            .as_ref()
            .ok_or(SubmitError::Closed)
            .and_then(|executor| {
                executor.submit_with_generation(Arc::clone(&self.poll_generation), make_future)
            });
        if let Err(error) = result {
            report_command_error(format_args!("could not queue desktop command: {error}"));
        }
    }

    fn submit_panel_command<F, Fut>(&self, request: Option<(u64, u64)>, make_future: F)
    where
        F: FnOnce(u64) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + 'static,
    {
        let result = self
            .command_executor
            .as_ref()
            .ok_or(SubmitError::Closed)
            .and_then(|executor| {
                executor.submit_with_generation(Arc::clone(&self.poll_generation), make_future)
            });
        if let Err(error) = result {
            report_error(format_args!("could not queue panel command: {error}"));
            self.complete_panel_request(request, Some(&submission_error(error)));
        }
    }

    fn submit_lifecycle_command<F, Fut>(&self, make_future: F)
    where
        F: FnOnce(u64) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + 'static,
    {
        let result = self
            .command_executor
            .as_ref()
            .ok_or(SubmitError::Closed)
            .and_then(|executor| {
                executor.submit_lifecycle_with_generation(
                    Arc::clone(&self.poll_generation),
                    make_future,
                )
            });
        if let Err(error) = result {
            report_command_error(format_args!("could not queue lifecycle command: {error}"));
        }
    }

    fn submit_panel_lifecycle_command<F, Fut>(&self, request: Option<(u64, u64)>, make_future: F)
    where
        F: FnOnce(u64) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + 'static,
    {
        let result = self
            .command_executor
            .as_ref()
            .ok_or(SubmitError::Closed)
            .and_then(|executor| {
                executor.submit_lifecycle_with_generation(
                    Arc::clone(&self.poll_generation),
                    make_future,
                )
            });
        if let Err(error) = result {
            report_error(format_args!(
                "could not queue panel lifecycle command: {error}"
            ));
            self.complete_panel_request(request, Some(&submission_error(error)));
        }
    }

    fn shutdown(&mut self) {
        self.persist_geometry();
        self.stop_polling();
        self.gateway.take();
        self.command_executor.take();
        // Flush logs before exit; muda/tray-icon handlers live in set-once cells.
        drop(self.log_guard.take());
    }
}

fn submission_error(error: SubmitError) -> DesktopCommandError {
    DesktopCommandError::new(
        match error {
            SubmitError::Full => "backpressure",
            SubmitError::Closed => "closed",
        },
        error.to_string(),
        matches!(error, SubmitError::Full),
    )
}
