use std::sync::Arc;

use tokio::sync::oneshot;

use crate::api::Song;
use crate::app::{App, Cmd, Msg, PlayerControl};
use crate::config::Config;
use crate::library::Library;
use crate::queue::{Queue, QueueSnapshot, Repeat};
use crate::remote::proto::{
    InstanceMode, PlayerModel, QueueModel, RemoteCommand, RemoteResponse, RemoteSettingChange,
    ToggleState,
};
use crate::remote::publish;
use crate::signals::Signals;
use crate::station::StationStore;
use crate::util::delivery::DeliveryReceipt;

use super::super::engine::{DaemonEngine, EngineState};

pub(super) const RNG_SEED: u64 = 20260703;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CommandParityClass {
    SharedStableEpoch,
    SharedMayRebase,
    StandaloneRejected,
    BothOwnerLoopIntercepted,
    OwnerSpecific,
}

pub(super) fn command_parity_class(command: &RemoteCommand) -> CommandParityClass {
    use CommandParityClass::{
        BothOwnerLoopIntercepted, OwnerSpecific, SharedMayRebase, SharedStableEpoch,
        StandaloneRejected,
    };

    match command {
        RemoteCommand::Next
        | RemoteCommand::Prev
        | RemoteCommand::TogglePause
        | RemoteCommand::SeekBack
        | RemoteCommand::SeekForward
        | RemoteCommand::SeekTo { .. }
        | RemoteCommand::Chapter { .. }
        | RemoteCommand::AbLoop { .. }
        | RemoteCommand::QueuePlay { .. }
        | RemoteCommand::QueueRemove { .. }
        | RemoteCommand::QueuePlayIfRevision { .. }
        | RemoteCommand::QueueRemoveIfRevision { .. }
        | RemoteCommand::ResumeSession
        | RemoteCommand::Ban { .. } => SharedMayRebase,
        RemoteCommand::VolumeUp
        | RemoteCommand::VolumeDown
        | RemoteCommand::SetVolume { .. }
        | RemoteCommand::ToggleShuffle
        | RemoteCommand::CycleRepeat
        | RemoteCommand::Streaming { .. }
        | RemoteCommand::Sleep { .. }
        | RemoteCommand::Status
        | RemoteCommand::QueueMove { .. }
        | RemoteCommand::QueueClearUpcoming { .. } => SharedStableEpoch,
        RemoteCommand::SetSetting { change } => match change {
            RemoteSettingChange::AutoplayStreaming { .. }
            | RemoteSettingChange::StreamingMode { .. }
            | RemoteSettingChange::StreamingSource { .. }
            | RemoteSettingChange::Speed { .. }
            | RemoteSettingChange::SeekSeconds { .. }
            | RemoteSettingChange::Normalize { .. }
            | RemoteSettingChange::Gapless { .. }
            | RemoteSettingChange::LocalCrossfade { .. }
            | RemoteSettingChange::AiEnabled { .. } => SharedStableEpoch,
            RemoteSettingChange::RadioMode { .. } => OwnerSpecific,
        },
        RemoteCommand::ExportPersonalData { .. }
        | RemoteCommand::SyncNow
        | RemoteCommand::SyncRevokeDevice { .. } => BothOwnerLoopIntercepted,
        RemoteCommand::Quit | RemoteCommand::Listening { .. } => OwnerSpecific,
        RemoteCommand::Play { .. } | RemoteCommand::Enqueue { .. } => StandaloneRejected,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct PositionEpochs {
    app: u64,
    daemon: u64,
}

impl PositionEpochs {
    pub(super) fn capture(app: &App, engine: &DaemonEngine) -> Self {
        Self {
            app: app.core_view().position_epoch,
            daemon: engine.core_view().position_epoch,
        }
    }

    pub(super) fn assert_delta(self, step: &str, after: Self, expected: u64) {
        assert_eq!(
            after.app,
            self.app.wrapping_add(expected),
            "App position_epoch delta diverged after {step}"
        );
        assert_eq!(
            after.daemon,
            self.daemon.wrapping_add(expected),
            "daemon position_epoch delta diverged after {step}"
        );
    }
}

pub(super) fn song(id: &str) -> Song {
    Song::remote(id, format!("title-{id}"), format!("artist-{id}"), "3:45")
}

pub(super) fn seed_snapshot() -> QueueSnapshot {
    let mut queue = Queue::default();
    queue.set(vec![song("a"), song("b"), song("c"), song("d")], 1);
    queue.snapshot()
}

/// Silence test-sandbox saves so concurrent store writes do not trigger `durability_unconfirmed`.
fn silence_engine_persistence(engine: &mut DaemonEngine) {
    engine.silence_remote_persistence_for_test();
}

pub(super) fn hermetic_pair() -> (App, DaemonEngine) {
    let snap = seed_snapshot();

    let mut engine = DaemonEngine::with_state(
        EngineState {
            config: Config::default(),
            station: StationStore::default(),
            library: Library::default(),
            playlists: crate::playlists::Playlists::default(),
            signals: Signals::default(),
        },
        Arc::new(|_event| {}),
    );
    silence_engine_persistence(&mut engine);
    engine.restore_queue_snapshot(snap.clone(), RNG_SEED);

    let mut app = App::new(Config::default().volume);
    app.queue.restore_snapshot(snap);
    app.queue.seed_rng(RNG_SEED);
    app.playback.paused = true;

    (app, engine)
}

pub(super) fn hermetic_pair_from_config(
    config: Config,
    snap: QueueSnapshot,
) -> (App, DaemonEngine) {
    let mut engine = DaemonEngine::with_state(
        EngineState {
            config: config.clone(),
            station: StationStore::default(),
            library: Library::default(),
            playlists: crate::playlists::Playlists::default(),
            signals: Signals::default(),
        },
        Arc::new(|_event| {}),
    );
    silence_engine_persistence(&mut engine);
    engine.restore_queue_snapshot(snap.clone(), RNG_SEED);

    let mut app = App::new(config.volume);
    app.apply_config(&config);
    app.queue.restore_snapshot(snap);
    app.queue.seed_rng(RNG_SEED);
    app.playback.paused = true;

    (app, engine)
}

pub(super) fn admit_app_player_intents(app: &mut App, commands: Vec<Cmd>) {
    let _ = admit_app_player_intents_collect(app, commands);
}

pub(super) fn admit_app_player_intents_collect(app: &mut App, commands: Vec<Cmd>) -> Vec<Cmd> {
    let mut pending = std::collections::VecDeque::from(commands);
    let mut effects = Vec::new();
    while let Some(command) = pending.pop_front() {
        match command {
            Cmd::PlayerControl(PlayerControl::Intent(intent)) => {
                pending.extend(crate::runtime::player_delivery::settle_player_intent(
                    app,
                    *intent,
                    Ok(DeliveryReceipt::Enqueued),
                ));
            }
            effect => effects.push(effect),
        }
    }
    effects
}

pub(super) fn app_apply(app: &mut App, command: RemoteCommand) -> RemoteResponse {
    app_apply_with_cmds(app, command).0
}

pub(super) fn app_apply_with_cmds(
    app: &mut App,
    command: RemoteCommand,
) -> (RemoteResponse, Vec<Cmd>) {
    let (tx, mut rx) = oneshot::channel();
    let commands = app.update(Msg::Remote(command, tx.into()));
    let commands = admit_app_player_intents_collect(app, commands);
    (
        rx.try_recv()
            .expect("remote reply is ready after accepted player intents settle"),
        commands,
    )
}

fn models_of(view: &publish::CoreView<'_>) -> (PlayerModel, QueueModel) {
    (publish::player_model(view), publish::queue_model(view))
}

fn normalize(player: &mut PlayerModel, queue: &mut QueueModel) {
    player.owner_mode = InstanceMode::StandaloneTui;
    player.position_epoch = 0;
    player.elapsed_ms = None;
    // Rev counters are process-wide and differ across two live queues in one test.
    queue.rev = 0;
}

pub(super) fn assert_accepted(
    step: &str,
    app: &App,
    engine: &DaemonEngine,
    app_resp: &RemoteResponse,
    engine_resp: &RemoteResponse,
) {
    if app_resp.ok && engine_resp.ok {
        return;
    }
    let app_queue = app.core_view().queue;
    let engine_queue = engine.core_view().queue;
    panic!(
        "{step}: both owners had to accept.\n  \
         App:    ok={} reason={:?} queue rev={} len={}\n  \
         daemon: ok={} reason={:?} queue rev={} len={}",
        app_resp.ok,
        app_resp.reason,
        app_queue.rev(),
        app_queue.len(),
        engine_resp.ok,
        engine_resp.reason,
        engine_queue.rev(),
        engine_queue.len(),
    );
}

pub(super) fn assert_parity(step: &str, app: &App, engine: &DaemonEngine) {
    let (mut app_player, mut app_queue) = models_of(&app.core_view());
    let (mut daemon_player, mut daemon_queue) = models_of(&engine.core_view());
    normalize(&mut app_player, &mut app_queue);
    normalize(&mut daemon_player, &mut daemon_queue);
    assert_eq!(
        app_player, daemon_player,
        "PlayerModel diverged after {step}"
    );
    assert_eq!(app_queue, daemon_queue, "QueueModel diverged after {step}");
}

pub(super) async fn engine_with_modes(repeat: Repeat, streaming: bool) -> DaemonEngine {
    let (_, mut engine) = hermetic_pair();
    if streaming {
        let (response, shutdown, _) = engine
            .handle_remote(RemoteCommand::Streaming {
                state: ToggleState::On,
            })
            .await;
        assert!(response.ok && !shutdown, "test setup must enable streaming");
    }
    let mut snapshot = seed_snapshot();
    snapshot.repeat = repeat;
    engine.restore_queue_snapshot(snapshot, RNG_SEED);
    engine
}

#[cfg(test)]
mod persistence_isolation_tests {
    use super::*;

    #[tokio::test]
    async fn a_silenced_engine_survives_a_session_save_failure() {
        let _fail =
            crate::daemon::engine::fail_store_saves_for_test(crate::persist::StoreKind::Session);

        let (_app, mut engine) = hermetic_pair();
        let (response, _shutdown, _effects) = engine
            .handle_remote(RemoteCommand::QueueRemove { position: 0 })
            .await;

        assert!(response.ok, "{response:?}");
        assert_ne!(
            response.reason.as_deref(),
            Some("durability_unconfirmed"),
            "the parity engine still persisted, so a failed save rewrote its response"
        );
    }
}
