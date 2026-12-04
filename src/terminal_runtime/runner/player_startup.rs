use std::time::Duration;

use anyhow::Result;

use crate::playback_target::PlaybackRouteProviderHandle;
use crate::player::PlayerHandle;
use crate::runtime::RuntimeEvent;
use crate::{config, player, runtime};

type PlayerReadyResult = Result<(PlayerHandle, player::Mpv), String>;
const PLAYER_START_TIMEOUT: Duration = Duration::from_secs(
    player::guardian::STARTUP_TIMEOUT.as_secs() + player::ipc::MPV_IPC_CONNECT_TIMEOUT.as_secs(),
);

pub(super) const IDLE_MPV_RETIRE_AFTER: Duration = Duration::from_millis(1_500);

pub(super) struct PlayerStartup {
    pub(super) ready_rx: Option<tokio::sync::oneshot::Receiver<PlayerReadyResult>>,
    pub(super) task: Option<tokio::task::JoinHandle<()>>,
}

impl PlayerStartup {
    pub(super) fn idle() -> Self {
        Self {
            ready_rx: None,
            task: None,
        }
    }

    pub(super) async fn recv(
        &mut self,
    ) -> std::result::Result<PlayerReadyResult, tokio::sync::oneshot::error::RecvError> {
        let result = self
            .ready_rx
            .as_mut()
            .expect("player startup receiver is consumed only once")
            .await;
        self.ready_rx = None;
        result
    }

    pub(super) async fn join_finished(&mut self) {
        if let Some(task) = self.task.take()
            && let Err(error) = task.await
            && !error.is_cancelled()
        {
            tracing::warn!(%error, "player startup task failed unexpectedly");
        }
    }

    /// Close the result slot first, then abort and reap the producer. A startup which has already
    /// created mpv cannot leave its `(handle, guard)` buffered in an unpolled oneshot during the
    /// slower actor and persistence shutdown which follows owner-loop exit.
    pub(super) async fn cancel_and_join(&mut self) {
        if let Some(mut ready_rx) = self.ready_rx.take() {
            ready_rx.close();
            drop(ready_rx);
        }
        if let Some(task) = self.task.take() {
            task.abort();
            match task.await {
                Ok(()) => {}
                Err(error) if error.is_cancelled() => {}
                Err(error) => tracing::warn!(%error, "player startup task failed during shutdown"),
            }
        }
    }
}

impl Drop for PlayerStartup {
    fn drop(&mut self) {
        if let Some(ready_rx) = self.ready_rx.as_mut() {
            ready_rx.close();
        }
        if let Some(task) = self.task.as_ref() {
            task.abort();
        }
    }
}

pub(super) fn spawn_player_startup<F>(future: F) -> PlayerStartup
where
    F: std::future::Future<Output = PlayerReadyResult> + Send + 'static,
{
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(async move {
        let result = future.await;
        if ready_tx.send(result).is_err() {
            // Closing/replacing the result slot is the cancellation boundary for obsolete work.
            // Dropping the rejected value also retires its handle/guard in the safe order.
            tracing::debug!("player startup completed after its readiness slot was closed");
        }
    });
    PlayerStartup {
        ready_rx: Some(ready_rx),
        task: Some(task),
    }
}

pub(super) fn app_allows_idle_mpv_retire(
    app: &crate::app::App,
    handles: &runtime::RuntimeHandles,
) -> bool {
    handles.player_is_live()
        && !handles.has_pending_player_intents()
        && !app.has_loaded_media()
        && !app.recorder_active()
        && app.overlays.audio_output_picker.is_none()
        && app.audio_devices.pending.is_none()
        && !app.audio_devices.loading
}

pub(super) fn live_player_runtime(
    app: &crate::app::App,
    base: &config::PlayerRuntimeConfig,
) -> config::PlayerRuntimeConfig {
    let mut cfg = app.config.player_runtime(base.cookies_file.clone());
    cfg.overlap_enabled = !app.audio.local_crossfade.is_off();
    cfg
}

pub(super) fn spawn_audio_player(
    worker_tx: runtime::RuntimeSender,
    data_dir: Option<std::path::PathBuf>,
    cfg: &config::PlayerRuntimeConfig,
    shutdown: player::lifetime::ShutdownLatch,
    route_provider: PlaybackRouteProviderHandle,
) -> PlayerStartup {
    let cookies_file = cfg.cookies_file.clone();
    let gapless = cfg.gapless;
    let audio = cfg.audio.clone();
    let overlap_enabled = cfg.overlap_enabled;
    spawn_player_startup(async move {
        if shutdown.is_triggered() {
            return Err(
                "player startup suppressed because terminal shutdown already won".to_owned(),
            );
        }
        match tokio::time::timeout(
            PLAYER_START_TIMEOUT,
            player::spawn_with_route_provider(
                runtime::sink(worker_tx, RuntimeEvent::Player),
                data_dir,
                cookies_file,
                gapless,
                audio,
                overlap_enabled,
                route_provider,
            ),
        )
        .await
        {
            Ok(result) => result.map_err(|error| format!("{error:#}")),
            Err(_) => Err(format!(
                "player startup timed out after {} seconds",
                PLAYER_START_TIMEOUT.as_secs()
            )),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::{guardian, ipc};

    #[test]
    fn outer_player_start_timeout_covers_guardian_and_ipc_connect() {
        assert!(
            PLAYER_START_TIMEOUT >= guardian::STARTUP_TIMEOUT + ipc::MPV_IPC_CONNECT_TIMEOUT,
            "PLAYER_START_TIMEOUT ({:?}) is shorter than guardian::STARTUP_TIMEOUT ({:?}) + ipc::MPV_IPC_CONNECT_TIMEOUT ({:?})",
            PLAYER_START_TIMEOUT,
            guardian::STARTUP_TIMEOUT,
            ipc::MPV_IPC_CONNECT_TIMEOUT
        );
    }
}
