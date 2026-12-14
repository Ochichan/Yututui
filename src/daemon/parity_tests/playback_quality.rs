use yututui_core::playback_outcome::PlaybackQualityCounters;

use crate::app::{App, Msg, PlayerMsg, StreamingMsg};
use crate::daemon::engine::{DaemonEngine, EngineEffect};
use crate::media::MediaCommand;
use crate::player::PlayerEvent;
use crate::remote::proto::RemoteCommand;

use super::harness::*;

fn normalize_latency(mut counters: PlaybackQualityCounters) -> PlaybackQualityCounters {
    counters.first_progress_total_ms = 0;
    counters.first_progress_max_ms = 0;
    counters
}

fn assert_quality_parity(step: &str, app: &App, engine: &DaemonEngine) {
    assert!(
        app.playback.check_playback_quality_invariants(),
        "{step}: App violated PB-01/recovery conservation"
    );
    assert!(
        engine.check_playback_quality_invariants(),
        "{step}: DaemonEngine violated PB-01/recovery conservation"
    );
    assert_eq!(
        normalize_latency(app.playback.playback_quality_counters()),
        normalize_latency(engine.playback_quality_counters()),
        "{step}: App and DaemonEngine playback quality counters diverged"
    );
}

async fn start_track_both(
    app: &mut App,
    engine: &mut DaemonEngine,
    position: usize,
) -> tokio::sync::mpsc::Receiver<crate::player::PlayerCmd> {
    let rx = engine.queue_transport_recovery_parity_player();
    let (app_resp, app_cmds) = app_apply_with_cmds(app, RemoteCommand::QueuePlay { position });
    assert!(app_resp.ok, "App QueuePlay must succeed: {app_resp:?}");
    admit_app_player_intents(app, app_cmds);
    let (engine_resp, shutdown, _) = engine
        .handle_remote(RemoteCommand::QueuePlay { position })
        .await;
    assert!(!shutdown);
    assert!(
        engine_resp.ok,
        "Daemon QueuePlay must succeed: {engine_resp:?}"
    );
    rx
}

#[tokio::test]
async fn file_loaded_then_error_records_false_success_and_unexpected_skip_identically() {
    let (mut app, mut engine) = hermetic_pair();
    let _rx = start_track_both(&mut app, &mut engine, 0).await;
    assert_quality_parity("after initial load", &app, &engine);
    assert_eq!(app.playback.playback_quality_counters().user_requests, 1);

    let _ = app.update(PlayerMsg::FileLoaded);
    let _ = engine.handle_player_event(PlayerEvent::FileLoaded).await;
    assert_quality_parity("after file-loaded before progress", &app, &engine);
    assert_eq!(
        app.playback.playback_quality_counters().confirmed_progress,
        0
    );

    // Fatal non-recoverable error skips to track 1 in both owners.
    let app_cmds = app.update(PlayerMsg::Error("audio decoder failed".to_owned()));
    admit_app_player_intents(&mut app, app_cmds);
    let _ = engine
        .handle_player_event(PlayerEvent::Error("audio decoder failed".to_owned()))
        .await;
    assert_quality_parity("after fatal skip", &app, &engine);

    let c = app.playback.playback_quality_counters();
    assert_eq!(c.user_requests, 2);
    assert_eq!(c.total_attempts, 2);
    assert_eq!(c.unexpected_skip, 1);
    assert_eq!(c.false_success, 1);
    assert_eq!(c.confirmed_progress, 0);

    // Track 1 makes confirmed progress.
    let _ = app.update(PlayerMsg::FileLoaded);
    let _ = engine.handle_player_event(PlayerEvent::FileLoaded).await;
    let _ = app.update(PlayerMsg::TimePos(1.2));
    let _ = engine.handle_player_event(PlayerEvent::TimePos(1.2)).await;
    assert_quality_parity("after second track confirmed progress", &app, &engine);
    assert_eq!(
        app.playback.playback_quality_counters().confirmed_progress,
        1
    );
}

#[tokio::test]
async fn midtrack_source_recovery_and_relapse_match_in_both_owners() {
    const SOURCE_403: &str = "http error 403 forbidden";
    let (mut app, mut engine) = hermetic_pair();
    let _rx = start_track_both(&mut app, &mut engine, 1).await;

    let _ = app.update(PlayerMsg::FileLoaded);
    let _ = engine.handle_player_event(PlayerEvent::FileLoaded).await;
    let _ = app.update(PlayerMsg::TimePos(90.5));
    let _ = engine.handle_player_event(PlayerEvent::TimePos(90.5)).await;
    assert_quality_parity("confirmed initial track", &app, &engine);

    // First mid-track 403 triggers position-preserving source recovery.
    let app_cmds = app.update(PlayerMsg::Error(SOURCE_403.to_owned()));
    admit_app_player_intents(&mut app, app_cmds);
    let _ = engine
        .handle_player_event(PlayerEvent::Error(SOURCE_403.to_owned()))
        .await;
    assert_quality_parity("first midtrack recovery admitted", &app, &engine);
    let c = app.playback.playback_quality_counters();
    assert_eq!(c.user_requests, 1);
    assert_eq!(c.total_attempts, 2);
    assert_eq!(c.midtrack_recoveries, 1);
    assert_eq!(c.midtrack_recoveries_confirmed, 0);
    assert_eq!(c.recovery_relapse, 0);

    // Confirm recovery progress.
    let _ = app.update(PlayerMsg::FileLoaded);
    let _ = engine.handle_player_event(PlayerEvent::FileLoaded).await;
    let _ = app.update(PlayerMsg::TimePos(91.0));
    let _ = engine.handle_player_event(PlayerEvent::TimePos(91.0)).await;
    assert_quality_parity("first midtrack recovery confirmed", &app, &engine);
    assert_eq!(
        app.playback
            .playback_quality_counters()
            .midtrack_recoveries_confirmed,
        1
    );

    // Immediate second 403 within the 10s relapse window exhausts per-item source recovery,
    // records recovery_relapse, and advances to the next track identically in both owners.
    let app_cmds = app.update(PlayerMsg::Error(SOURCE_403.to_owned()));
    admit_app_player_intents(&mut app, app_cmds);
    let _ = engine
        .handle_player_event(PlayerEvent::Error(SOURCE_403.to_owned()))
        .await;
    assert_quality_parity("immediate relapse after recovery", &app, &engine);
    let c = app.playback.playback_quality_counters();
    assert_eq!(c.recovery_relapse, 1);
    assert_eq!(c.midtrack_recoveries, 1);
    assert_eq!(c.midtrack_recoveries_confirmed, 1);
    assert_eq!(c.user_requests, 2);
    assert_eq!(c.total_attempts, 3);
}

#[tokio::test]
async fn paused_midtrack_recovery_confirms_only_on_real_evidence_in_both_owners() {
    const SOURCE_ERR: &str = "connection reset while reading source";
    let (mut app, mut engine) = hermetic_pair();
    let _rx = start_track_both(&mut app, &mut engine, 1).await;

    let _ = app.update(PlayerMsg::TimePos(45.0));
    let _ = engine.handle_player_event(PlayerEvent::TimePos(45.0)).await;
    let _ = app.update(PlayerMsg::Paused(true));
    let _ = engine.handle_player_event(PlayerEvent::Paused(true)).await;

    let app_cmds = app.update(PlayerMsg::Error(SOURCE_ERR.to_owned()));
    admit_app_player_intents(&mut app, app_cmds);
    let _ = engine
        .handle_player_event(PlayerEvent::Error(SOURCE_ERR.to_owned()))
        .await;
    assert_quality_parity("paused recovery admitted", &app, &engine);

    // Stale/unmatched SeekLanded (confirm_seek == false) must NOT confirm paused recovery.
    let app_epoch = app.playback.position_epoch();
    let (_, engine_epoch) = engine.seek_parity_projection();
    let _ = app.update(PlayerMsg::SeekLanded {
        prior_epoch: app_epoch,
        seconds: 45.0,
    });
    let _ = engine
        .handle_player_event(PlayerEvent::SeekLanded {
            prior_epoch: engine_epoch,
            seconds: 45.0,
        })
        .await;
    assert_quality_parity("stale SeekLanded ignored", &app, &engine);
    assert_eq!(
        app.playback
            .playback_quality_counters()
            .midtrack_recoveries_confirmed,
        0
    );

    // Real paused source_recovery confirms on FileLoaded + TimePos(45.0).
    let _ = app.update(PlayerMsg::FileLoaded);
    let _ = engine.handle_player_event(PlayerEvent::FileLoaded).await;
    let _ = app.update(PlayerMsg::TimePos(45.0));
    let _ = engine.handle_player_event(PlayerEvent::TimePos(45.0)).await;
    assert_quality_parity(
        "paused recovery confirmed by FileLoaded+TimePos",
        &app,
        &engine,
    );
    let c = app.playback.playback_quality_counters();
    assert_eq!(c.midtrack_recoveries, 1);
    assert_eq!(c.midtrack_recoveries_confirmed, 1);
    assert_eq!(c.explicit_failure, 0);
}

#[tokio::test]
async fn paused_merged_seek_confirms_via_matching_seek_landed_in_both_owners() {
    const SOURCE_ERR: &str = "connection reset while reading source";
    let (mut app, mut engine) = hermetic_pair();
    let _rx = start_track_both(&mut app, &mut engine, 1).await;

    let _ = app.update(PlayerMsg::TimePos(45.0));
    let _ = engine.handle_player_event(PlayerEvent::TimePos(45.0)).await;
    let _ = app.update(PlayerMsg::Paused(true));
    let _ = engine.handle_player_event(PlayerEvent::Paused(true)).await;

    let app_cmds = app.update(PlayerMsg::Error(SOURCE_ERR.to_owned()));
    admit_app_player_intents(&mut app, app_cmds);
    let _ = engine
        .handle_player_event(PlayerEvent::Error(SOURCE_ERR.to_owned()))
        .await;

    // Issue an interactive seek while paused recovery is active so both clocks enter Pending seek.
    let prior_app_epoch = app.playback.position_epoch();
    let (_, prior_engine_epoch) = engine.seek_parity_projection();
    let (app_resp, seek_cmds) = app_apply_with_cmds(&mut app, RemoteCommand::SeekTo { ms: 60_000 });
    assert!(app_resp.ok);
    admit_app_player_intents(&mut app, seek_cmds);
    let (engine_resp, _, _) = engine
        .handle_remote(RemoteCommand::SeekTo { ms: 60_000 })
        .await;
    assert!(engine_resp.ok);

    let _ = app.update(PlayerMsg::SeekLanded {
        prior_epoch: prior_app_epoch,
        seconds: 60.0,
    });
    let _ = engine
        .handle_player_event(PlayerEvent::SeekLanded {
            prior_epoch: prior_engine_epoch,
            seconds: 60.0,
        })
        .await;
    assert_quality_parity(
        "paused recovery confirmed by valid SeekLanded",
        &app,
        &engine,
    );
    let c = app.playback.playback_quality_counters();
    assert_eq!(c.midtrack_recoveries, 1);
    assert_eq!(c.midtrack_recoveries_confirmed, 1);
}

#[tokio::test]
async fn pause_during_load_and_zero_pos_before_file_loaded_match_in_both_owners() {
    let (mut app, mut engine) = hermetic_pair();
    let _rx = start_track_both(&mut app, &mut engine, 0).await;

    // User pauses before FileLoaded arrives; then TimePos(0.0) arrives BEFORE FileLoaded.
    let (app_resp, pause_cmds) = app_apply_with_cmds(&mut app, RemoteCommand::TogglePause);
    assert!(app_resp.ok);
    admit_app_player_intents(&mut app, pause_cmds);
    let (engine_resp, _, _) = engine.handle_remote(RemoteCommand::TogglePause).await;
    assert!(engine_resp.ok);
    assert_quality_parity("paused before file-loaded", &app, &engine);

    let _ = app.update(PlayerMsg::TimePos(0.0));
    let _ = engine.handle_player_event(PlayerEvent::TimePos(0.0)).await;
    assert_eq!(app.playback.playback_quality_counters().paused_restore, 0);

    let _ = app.update(PlayerMsg::FileLoaded);
    let _ = engine.handle_player_event(PlayerEvent::FileLoaded).await;
    assert_quality_parity(
        "settled paused restore on FileLoaded after TimePos(0.0)",
        &app,
        &engine,
    );
    let c = app.playback.playback_quality_counters();
    assert_eq!(c.user_requests, 1);
    assert_eq!(c.paused_restore, 1);
    assert_eq!(c.confirmed_progress, 0);
}

#[tokio::test]
async fn unloaded_eof_records_failure_and_loaded_short_eof_confirms_in_both_owners() {
    let (mut app, mut engine) = hermetic_pair();
    // Start on last track (index 3) so unloaded EOF settles as ExplicitFailure.
    let _rx = start_track_both(&mut app, &mut engine, 3).await;
    let app_cmds = app.update(PlayerMsg::Eof);
    admit_app_player_intents(&mut app, app_cmds);
    let _ = engine.handle_player_event(PlayerEvent::Eof).await;
    assert_quality_parity("unloaded EOF on last track", &app, &engine);
    let c = app.playback.playback_quality_counters();
    assert_eq!(c.user_requests, 1);
    assert_eq!(c.explicit_failure, 1);
    assert_eq!(c.confirmed_progress, 0);

    // Loaded short (<1s) track ending cleanly in EOF confirms progress.
    let _rx = start_track_both(&mut app, &mut engine, 3).await;
    let _ = app.update(PlayerMsg::FileLoaded);
    let _ = engine.handle_player_event(PlayerEvent::FileLoaded).await;
    let app_cmds = app.update(PlayerMsg::Eof);
    admit_app_player_intents(&mut app, app_cmds);
    let _ = engine.handle_player_event(PlayerEvent::Eof).await;
    assert_quality_parity("loaded short EOF on last track", &app, &engine);
    let c = app.playback.playback_quality_counters();
    assert_eq!(c.user_requests, 2);
    assert_eq!(c.explicit_failure, 1);
    assert_eq!(c.confirmed_progress, 1);
}

#[tokio::test]
async fn stop_clears_pending_heal_so_late_resolve_cannot_fabricate_midtrack_recovery() {
    let generic_err = crate::player::recovery::GENERIC_LOADING_FAILURE;
    let (mut app, mut engine) = hermetic_pair();
    let _rx = start_track_both(&mut app, &mut engine, 0).await;

    let _ = app.update(PlayerMsg::Error(generic_err.to_owned()));
    let _ = engine
        .handle_player_event(PlayerEvent::Error(generic_err.to_owned()))
        .await;

    let stop_cmds = app.update(Msg::Media(MediaCommand::Stop));
    admit_app_player_intents(&mut app, stop_cmds);
    let _ = engine.handle_media(MediaCommand::Stop).await;
    assert_quality_parity("stopped during pending heal", &app, &engine);

    // Late self-heal resolve must be ignored in both owners.
    let late_app_cmds = app.update(Msg::Streaming(StreamingMsg::Resolved {
        video_id: "a".to_owned(),
        stream_url: "https://media.example/late-a".to_owned(),
        self_heal: true,
    }));
    assert!(late_app_cmds.is_empty());
    let _ = engine
        .handle_resolve_retry(
            "a".to_owned(),
            Some("https://media.example/late-a".to_owned()),
            false,
        )
        .await;
    assert_quality_parity("after late resolve following stop", &app, &engine);
    let c = app.playback.playback_quality_counters();
    assert_eq!(c.user_requests, 1);
    assert_eq!(c.user_cancelled, 1);
    assert_eq!(c.midtrack_recoveries, 0);
}

#[tokio::test]
async fn user_cancel_and_internal_load_retry_preserve_pb01_in_both_owners() {
    let generic_err = crate::player::recovery::GENERIC_LOADING_FAILURE;
    let (mut app, mut engine) = hermetic_pair();
    let _rx = start_track_both(&mut app, &mut engine, 0).await;

    // Generic loading failure triggers an internal retry without adding a new user request.
    let app_cmds = app.update(PlayerMsg::Error(generic_err.to_owned()));
    assert!(
        app_cmds
            .iter()
            .any(|cmd| matches!(cmd, crate::app::Cmd::ResolveForSelfHeal { .. }))
    );
    let engine_effects = engine
        .handle_player_event(PlayerEvent::Error(generic_err.to_owned()))
        .await;
    assert!(
        engine_effects
            .iter()
            .any(|effect| matches!(effect, EngineEffect::ResolveRetry { .. }))
    );

    let reload_cmds = app.update(Msg::Streaming(StreamingMsg::Resolved {
        video_id: "a".to_owned(),
        stream_url: "https://media.example/direct-a".to_owned(),
        self_heal: true,
    }));
    admit_app_player_intents(&mut app, reload_cmds);
    let _ = engine
        .handle_resolve_retry(
            "a".to_owned(),
            Some("https://media.example/direct-a".to_owned()),
            false,
        )
        .await;
    assert_quality_parity("after generic load retry reload", &app, &engine);
    let c = app.playback.playback_quality_counters();
    assert_eq!(c.user_requests, 1);
    assert_eq!(c.total_attempts, 2);
    assert_eq!(c.user_cancelled, 0);

    // User stops before progress -> settles as UserCancelled, never failure.
    let stop_cmds = app.update(Msg::Media(MediaCommand::Stop));
    admit_app_player_intents(&mut app, stop_cmds);
    let (shutdown, stop_effects) = engine.handle_media(MediaCommand::Stop).await;
    assert!(!shutdown);
    assert!(stop_effects.is_empty());
    assert_quality_parity("after user stop during retry", &app, &engine);
    let c = app.playback.playback_quality_counters();
    assert_eq!(c.user_requests, 1);
    assert_eq!(c.total_attempts, 2);
    assert_eq!(c.user_cancelled, 1);
    assert_eq!(c.explicit_failure, 0);
    assert_eq!(c.unexpected_skip, 0);
}

#[tokio::test]
async fn terminal_error_without_next_track_records_explicit_failure_in_both_owners() {
    let (mut app, mut engine) = hermetic_pair();
    // Play last track (index 3, no next track).
    let _rx = start_track_both(&mut app, &mut engine, 3).await;
    let _ = app.update(PlayerMsg::FileLoaded);
    let _ = engine.handle_player_event(PlayerEvent::FileLoaded).await;

    let app_cmds = app.update(PlayerMsg::Error("fatal decode error".to_owned()));
    assert!(app_cmds.is_empty());
    let _ = engine
        .handle_player_event(PlayerEvent::Error("fatal decode error".to_owned()))
        .await;
    assert_quality_parity("after explicit failure on last track", &app, &engine);
    let c = app.playback.playback_quality_counters();
    assert_eq!(c.user_requests, 1);
    assert_eq!(c.explicit_failure, 1);
    assert_eq!(c.false_success, 1);
    assert_eq!(c.unexpected_skip, 0);
    assert_eq!(c.user_cancelled, 0);
}
