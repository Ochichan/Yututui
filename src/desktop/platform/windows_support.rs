#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub(super) enum UserEvent {
    Status {
        generation: u64,
        update: PollUpdate,
        restart_fallback: bool,
    },
    ShowMenu,
    ShowMiniPlayer(Option<(f64, f64)>),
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

impl WindowsTrayApp {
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
            let command_error = DesktopCommandError::new(
                match error {
                    SubmitError::Full => "backpressure",
                    SubmitError::Closed => "closed",
                },
                error.to_string(),
                matches!(error, SubmitError::Full),
            );
            self.complete_panel_request(request, Some(&command_error));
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
            let command_error = DesktopCommandError::new(
                match error {
                    SubmitError::Full => "backpressure",
                    SubmitError::Closed => "closed",
                },
                error.to_string(),
                matches!(error, SubmitError::Full),
            );
            self.complete_panel_request(request, Some(&command_error));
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

fn tray_click_coalesce() -> Duration {
    // Match Control Panel double-click interval so Click + DoubleClick collapse to one toggle.
    Duration::from_millis(u64::from(system_double_click_time()))
}

fn set_app_user_model_id() {
    let app_id = APP_ID
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect::<Vec<_>>();
    let hr = set_process_app_id(&app_id);
    if hr < 0 {
        report_error(format_args!(
            "could not set AppUserModelID (HRESULT {hr:#x})"
        ));
    }
}

fn app_icon() -> Result<Icon, Box<dyn Error>> {
    let entry = find_ico_entry(ICO_BYTES, 32)
        .or_else(|| find_ico_entry(ICO_BYTES, 48))
        .or_else(|| find_ico_entry(ICO_BYTES, 256))
        .ok_or("yututui.ico has no usable tray icon image")?;
    let image = image::load_from_memory(&ICO_BYTES[entry.offset..entry.end()])?.to_rgba8();
    let (width, height) = image.dimensions();
    Ok(Icon::from_rgba(image.into_raw(), width, height)?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct IcoEntry {
    width: u32,
    height: u32,
    bytes: usize,
    offset: usize,
}

impl IcoEntry {
    fn end(self) -> usize {
        self.offset + self.bytes
    }
}

fn ico_entries(bytes: &[u8]) -> Result<Vec<IcoEntry>, &'static str> {
    if bytes.len() < 6 {
        return Err("ICO header is too short");
    }
    let reserved = u16::from_le_bytes([bytes[0], bytes[1]]);
    let kind = u16::from_le_bytes([bytes[2], bytes[3]]);
    let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    if reserved != 0 || kind != 1 || count == 0 {
        return Err("invalid ICO header");
    }
    let dir_len = 6usize
        .checked_add(count.checked_mul(16).ok_or("ICO entry count overflows")?)
        .ok_or("ICO directory overflows")?;
    if bytes.len() < dir_len {
        return Err("ICO directory is truncated");
    }

    let mut entries = Vec::with_capacity(count);
    for index in 0..count {
        let base = 6 + index * 16;
        let width = if bytes[base] == 0 {
            256
        } else {
            bytes[base] as u32
        };
        let height = if bytes[base + 1] == 0 {
            256
        } else {
            bytes[base + 1] as u32
        };
        let bytes_len = u32::from_le_bytes([
            bytes[base + 8],
            bytes[base + 9],
            bytes[base + 10],
            bytes[base + 11],
        ]) as usize;
        let offset = u32::from_le_bytes([
            bytes[base + 12],
            bytes[base + 13],
            bytes[base + 14],
            bytes[base + 15],
        ]) as usize;
        let end = offset
            .checked_add(bytes_len)
            .ok_or("ICO image range overflows")?;
        if end > bytes.len() {
            return Err("ICO image range is outside the file");
        }
        entries.push(IcoEntry {
            width,
            height,
            bytes: bytes_len,
            offset,
        });
    }
    Ok(entries)
}

fn find_ico_entry(bytes: &[u8], size: u32) -> Option<IcoEntry> {
    ico_entries(bytes)
        .ok()?
        .into_iter()
        .find(|entry| entry.width == size && entry.height == size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ico_resource_has_tray_and_shortcut_sizes() {
        let sizes = ico_entries(ICO_BYTES)
            .unwrap()
            .into_iter()
            .map(|entry| entry.width)
            .collect::<Vec<_>>();
        for expected in [16, 20, 24, 32, 40, 48, 64, 128, 256] {
            assert!(
                sizes.contains(&expected),
                "missing {expected}x{expected} icon in yututui.ico; found {sizes:?}"
            );
        }
    }

    #[test]
    fn app_icon_decodes_from_ico() {
        assert!(app_icon().is_ok());
    }
}
