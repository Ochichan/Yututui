use super::*;

fn test_player(capacity: usize) -> (PlayerRuntime, tokio::sync::mpsc::Receiver<PlayerCmd>) {
    let (tx, rx) = tokio::sync::mpsc::channel(capacity);
    (
        PlayerRuntime {
            handle: PlayerHandle::test_handle(tx),
            _guard: None,
        },
        rx,
    )
}

pub(super) fn install_test_player(
    engine: &mut DaemonEngine,
) -> tokio::sync::mpsc::Receiver<PlayerCmd> {
    let (player, rx) = test_player(8);
    engine.player = Some(player);
    rx
}

pub(super) fn queue_test_player_start(
    engine: &mut DaemonEngine,
) -> tokio::sync::mpsc::Receiver<PlayerCmd> {
    let (player, rx) = test_player(8);
    engine.test_player_starts.push_back(player);
    rx
}

pub(super) async fn recv_player_command(
    rx: &mut tokio::sync::mpsc::Receiver<PlayerCmd>,
) -> PlayerCmd {
    tokio::time::timeout(Duration::from_secs(1), rx.recv())
        .await
        .expect("player command timed out")
        .expect("player command lane closed")
}

#[tokio::test]
async fn stop_cache_emergency_retires_actor_without_replaying_queue_current() {
    let mut engine = super::tests::engine_with_queue(&["stopped"]);
    engine.loaded_video_id = None;
    engine.playback.seed_time_pos(None);
    let old_rx = install_test_player(&mut engine);
    assert!(
        engine
            .player
            .as_ref()
            .expect("old player")
            .handle
            .send(PlayerCmd::Stop)
            .is_ok()
    );

    let effects = engine
        .handle_player_event(PlayerEvent::CacheEmergency {
            file_generation: 0,
            position_secs: 3_600.25,
            paused: true,
            reason: crate::player::long_form_seek::CacheReason::DisableFailed,
        })
        .await;

    assert!(effects.is_empty());
    assert!(old_rx.is_closed());
    assert!(engine.player.is_none());
    assert_eq!(engine.transport_recovery, TransportRecoveryState::Armed);
    assert_eq!(engine.loaded_video_id, None);
}

#[tokio::test]
async fn shutdown_suppression_prevents_a_queued_transport_terminal_from_replacing_player() {
    let mut engine = super::tests::engine_with_queue(&["seed"]);
    engine.loaded_video_id = Some("seed".to_owned());
    let old_rx = install_test_player(&mut engine);
    let _unused_replacement_rx = queue_test_player_start(&mut engine);

    // The external latch is handled before the already-queued TransportClosed owner event.
    engine.suppress_transport_recovery_for_shutdown();
    let effects = engine
        .handle_player_event(PlayerEvent::TransportClosed("signal kill".to_owned()))
        .await;

    assert!(effects.is_empty());
    assert!(old_rx.is_closed());
    assert!(engine.player.is_none());
    assert_eq!(engine.transport_recovery, TransportRecoveryState::Shutdown);
    assert_eq!(
        engine.test_player_starts.len(),
        1,
        "the queued replacement must remain unused during shutdown"
    );
}

#[tokio::test]
async fn closed_replacement_startup_is_retried_once_then_becomes_inert() {
    let mut engine = super::tests::engine_with_queue(&["seed"]);
    engine.loaded_video_id = Some("seed".to_owned());
    let _old_rx = install_test_player(&mut engine);

    let (first_closed, first_rx) = test_player(1);
    drop(first_rx);
    engine.test_player_starts.push_back(first_closed);
    let effects = engine
        .handle_player_event(PlayerEvent::TransportClosed("first".to_owned()))
        .await;
    let generation = match effects.as_slice() {
        [EngineEffect::TransportRecoveryRetry { generation, .. }] => *generation,
        _ => panic!("closed replacement setup must schedule exactly one retry"),
    };
    assert!(engine.player.is_none());
    assert!(matches!(
        &engine.transport_recovery,
        TransportRecoveryState::Recovering(recovery)
            if recovery.generation == generation && recovery.attempts == 1
    ));

    let (second_closed, second_rx) = test_player(1);
    drop(second_rx);
    engine.test_player_starts.push_back(second_closed);
    assert!(
        engine
            .attempt_transport_recovery(generation)
            .await
            .is_empty()
    );
    assert!(engine.player.is_none());
    assert!(matches!(
        &engine.transport_recovery,
        TransportRecoveryState::Recovering(recovery)
            if recovery.generation == generation && recovery.attempts == 2
    ));

    let exhausted = engine.transport_recovery.clone();
    assert!(
        engine
            .attempt_transport_recovery(generation)
            .await
            .is_empty()
    );
    assert_eq!(engine.transport_recovery, exhausted);
    assert!(engine.player.is_none());
}

#[tokio::test(flavor = "current_thread")]
async fn replacement_close_while_retry_is_pending_disarms_the_recovery_generation() {
    let mut engine = super::tests::engine_with_queue(&["seed"]);
    engine.loaded_video_id = Some("seed".to_owned());
    engine.playback.paused = true;
    let _old_rx = install_test_player(&mut engine);

    let (tx, replacement_rx) = tokio::sync::mpsc::channel(1);
    let handle = PlayerHandle::test_handle(tx);
    assert!(handle.send(PlayerCmd::Stop).is_ok(), "fill actor lane");
    for _ in 0..crate::player::pending::PLAYER_PENDING_MAX - 3 {
        assert!(
            handle.send(PlayerCmd::Stop).is_ok(),
            "leave setup capacity but saturate the recovery batch"
        );
    }
    engine.test_player_starts.push_back(PlayerRuntime {
        handle,
        _guard: None,
    });

    let effects = engine
        .handle_player_event(PlayerEvent::TransportClosed("first".to_owned()))
        .await;
    let generation = match effects.as_slice() {
        [EngineEffect::TransportRecoveryRetry { generation, .. }] => *generation,
        _ => panic!("failed first restore must schedule one retry"),
    };
    assert!(engine.player.is_some());
    assert!(matches!(
        &engine.transport_recovery,
        TransportRecoveryState::Recovering(recovery)
            if recovery.generation == generation && recovery.attempts == 1
    ));
    drop(replacement_rx);

    let _unused_second_replacement = queue_test_player_start(&mut engine);
    assert!(
        engine
            .handle_player_event(PlayerEvent::TransportClosed(
                "replacement died before retry".to_owned(),
            ))
            .await
            .is_empty()
    );
    assert!(engine.player.is_none());
    assert_eq!(engine.transport_recovery, TransportRecoveryState::Disarmed);
    assert_eq!(
        engine.test_player_starts.len(),
        1,
        "a replacement terminal must not consume another player start"
    );

    assert!(
        engine
            .attempt_transport_recovery(generation)
            .await
            .is_empty()
    );
    assert!(engine.player.is_none());
    assert_eq!(engine.test_player_starts.len(), 1);
}

#[tokio::test]
async fn replacement_that_closes_before_progress_cannot_enter_a_restart_loop() {
    let mut engine = super::tests::engine_with_queue(&["seed"]);
    engine.loaded_video_id = Some("seed".to_owned());
    engine.playback.paused = false;
    let _old_rx = install_test_player(&mut engine);
    let _replacement_rx = queue_test_player_start(&mut engine);

    let effects = engine
        .handle_player_event(PlayerEvent::TransportClosed("first".to_owned()))
        .await;
    assert!(effects.is_empty());
    let first_generation = engine.transport_recovery_generation;
    assert!(engine.player.is_some());
    assert_eq!(engine.transport_recovery, TransportRecoveryState::Disarmed);

    let effects = engine
        .handle_player_event(PlayerEvent::TransportClosed("replacement died".to_owned()))
        .await;
    assert!(effects.is_empty());
    assert!(engine.player.is_none());
    assert_eq!(engine.transport_recovery, TransportRecoveryState::Disarmed);
    assert!(engine.test_player_starts.is_empty());

    // A stale scheduled retry is inert too; it cannot recreate the replacement.
    assert!(
        engine
            .attempt_transport_recovery(first_generation)
            .await
            .is_empty()
    );
    assert!(engine.player.is_none());
}
