use tokio::sync::mpsc::Receiver;
use yututui_core::ab_loop::AbLoopAction;

use crate::app::{App, Msg};
use crate::daemon::engine::DaemonEngine;
use crate::player::{PlayerCmd, SeekPrecision};
use crate::remote::proto::{AbLoopModel, RemoteCommand, RemoteResponse};

use super::harness::{PositionEpochs, admit_app_player_intents, assert_parity, hermetic_pair};

#[derive(Debug, PartialEq)]
enum Sent {
    SetAbA(serde_json::Value),
    SetAbB(serde_json::Value),
    Seek(f64, SeekPrecision),
    Other,
}

fn summarize(command: &PlayerCmd) -> Sent {
    match command {
        PlayerCmd::SetProperty { name, value } if name == "ab-loop-a" => {
            Sent::SetAbA(value.clone())
        }
        PlayerCmd::SetProperty { name, value } if name == "ab-loop-b" => {
            Sent::SetAbB(value.clone())
        }
        PlayerCmd::SeekAbsolute {
            seconds, precision, ..
        } => Sent::Seek(*seconds, *precision),
        _ => Sent::Other,
    }
}

struct Outcome {
    app_reply: RemoteResponse,
    engine_reply: RemoteResponse,
    app_cmds: Vec<Sent>,
    engine_cmds: Vec<Sent>,
}

async fn send_ab(
    app: &mut App,
    engine: &mut DaemonEngine,
    engine_player: &mut Receiver<PlayerCmd>,
    action: AbLoopAction,
) -> Outcome {
    let command = RemoteCommand::AbLoop { action };
    let (reply_tx, mut reply_rx) = tokio::sync::oneshot::channel();
    let commands = app.update(Msg::Remote(command.clone(), reply_tx.into()));
    let app_cmds = commands
        .iter()
        .flat_map(crate::app::Cmd::player_commands)
        .map(summarize)
        .collect();
    admit_app_player_intents(app, commands);
    let app_reply = reply_rx.try_recv().expect("App ab_loop reply");
    let (engine_reply, shutdown, effects) = engine.handle_remote(command).await;
    assert!(!shutdown);
    assert!(effects.is_empty());
    let mut engine_cmds = Vec::new();
    for _ in 0..8 {
        tokio::task::yield_now().await;
        while let Ok(command) = engine_player.try_recv() {
            engine_cmds.push(summarize(&command));
        }
    }
    Outcome {
        app_reply,
        engine_reply,
        app_cmds,
        engine_cmds,
    }
}

#[tokio::test]
async fn ab_loop_cycle_and_explicit_seek_stay_in_parity() {
    let (mut app, mut engine) = hermetic_pair();
    app.install_seek_parity_state("b", 30.0, 240.0);
    let mut engine_player = engine.install_seek_parity_player("b", 30.0, 240.0);
    let epochs = PositionEpochs::capture(&app, &engine);

    let set_a = send_ab(
        &mut app,
        &mut engine,
        &mut engine_player,
        AbLoopAction::Cycle,
    )
    .await;
    assert!(set_a.app_reply.ok && set_a.engine_reply.ok);
    let expected_a = vec![
        Sent::SetAbA(serde_json::Value::from(30.0)),
        Sent::SetAbB(serde_json::Value::String("no".to_owned())),
    ];
    assert_eq!(set_a.app_cmds, expected_a);
    assert_eq!(set_a.engine_cmds, expected_a);
    epochs.assert_delta("set A", PositionEpochs::capture(&app, &engine), 0);
    assert_parity("set A", &app, &engine);
    assert_eq!(
        crate::remote::publish::player_model(&engine.core_view()).ab_loop,
        Some(AbLoopModel {
            a_ms: 30_000,
            b_ms: None
        })
    );

    app.install_seek_parity_state("b", 60.0, 240.0);
    engine.set_seek_parity_position(60.0);
    let epochs = PositionEpochs::capture(&app, &engine);
    let set_b = send_ab(
        &mut app,
        &mut engine,
        &mut engine_player,
        AbLoopAction::SetB {
            seconds: Some(45.0),
        },
    )
    .await;
    assert!(set_b.app_reply.ok && set_b.engine_reply.ok);
    let expected_b = vec![
        Sent::SetAbA(serde_json::Value::from(30.0)),
        Sent::SetAbB(serde_json::Value::from(45.0)),
        Sent::Seek(30.0, SeekPrecision::Exact),
    ];
    assert_eq!(set_b.app_cmds, expected_b);
    assert_eq!(set_b.engine_cmds, expected_b);
    epochs.assert_delta(
        "set B behind playhead",
        PositionEpochs::capture(&app, &engine),
        1,
    );
    assert_parity("set B active", &app, &engine);
    assert_eq!(
        set_b.engine_reply.status.as_ref().and_then(|s| s.ab_loop),
        Some(AbLoopModel {
            a_ms: 30_000,
            b_ms: Some(45_000)
        })
    );

    let epochs = PositionEpochs::capture(&app, &engine);
    let cleared = send_ab(
        &mut app,
        &mut engine,
        &mut engine_player,
        AbLoopAction::Cycle,
    )
    .await;
    assert!(cleared.app_reply.ok && cleared.engine_reply.ok);
    let expected_clear = vec![
        Sent::SetAbA(serde_json::Value::String("no".to_owned())),
        Sent::SetAbB(serde_json::Value::String("no".to_owned())),
    ];
    assert_eq!(cleared.app_cmds, expected_clear);
    assert_eq!(cleared.engine_cmds, expected_clear);
    epochs.assert_delta("clear", PositionEpochs::capture(&app, &engine), 0);
    assert_parity("cleared", &app, &engine);
    assert_eq!(
        crate::remote::publish::player_model(&engine.core_view()).ab_loop,
        None
    );
}

#[tokio::test]
async fn ab_loop_refusals_match_across_owners() {
    let (mut app, mut engine) = hermetic_pair();
    app.install_seek_parity_state("b", 15.0, 180.0);
    let mut engine_player = engine.install_seek_parity_player("b", 15.0, 180.0);
    let epochs = PositionEpochs::capture(&app, &engine);

    let missing_a = send_ab(
        &mut app,
        &mut engine,
        &mut engine_player,
        AbLoopAction::SetB {
            seconds: Some(30.0),
        },
    )
    .await;
    for reply in [&missing_a.app_reply, &missing_a.engine_reply] {
        assert!(!reply.ok);
        assert_eq!(reply.reason.as_deref(), Some("ab_loop_missing_a"));
    }
    assert!(missing_a.app_cmds.is_empty() && missing_a.engine_cmds.is_empty());
    epochs.assert_delta("missing A", PositionEpochs::capture(&app, &engine), 0);

    let _ = send_ab(
        &mut app,
        &mut engine,
        &mut engine_player,
        AbLoopAction::Cycle,
    )
    .await;
    app.install_seek_parity_state("b", 15.2, 180.0);
    engine.set_seek_parity_position(15.2);
    let too_short = send_ab(
        &mut app,
        &mut engine,
        &mut engine_player,
        AbLoopAction::Cycle,
    )
    .await;
    for reply in [&too_short.app_reply, &too_short.engine_reply] {
        assert!(!reply.ok);
        assert_eq!(reply.reason.as_deref(), Some("ab_loop_too_short"));
    }
    assert!(too_short.app_cmds.is_empty() && too_short.engine_cmds.is_empty());
    assert_parity("after refusal", &app, &engine);
}

#[tokio::test]
async fn ab_loop_auto_wrap_bumps_position_epoch_in_both_owners() {
    let (mut app, mut engine) = hermetic_pair();
    app.install_seek_parity_state("b", 30.0, 240.0);
    let mut engine_player = engine.install_seek_parity_player("b", 30.0, 240.0);

    let _ = send_ab(
        &mut app,
        &mut engine,
        &mut engine_player,
        AbLoopAction::SetA {
            seconds: Some(30.0),
        },
    )
    .await;
    let _ = send_ab(
        &mut app,
        &mut engine,
        &mut engine_player,
        AbLoopAction::SetB {
            seconds: Some(45.0),
        },
    )
    .await;

    let epochs = PositionEpochs::capture(&app, &engine);
    let _ = app.update(Msg::Player(crate::app::PlayerMsg::TimePos(44.6)));
    let _ = engine
        .handle_player_event(crate::player::PlayerEvent::TimePos(44.6))
        .await;
    epochs.assert_delta(
        "forward tick inside loop",
        PositionEpochs::capture(&app, &engine),
        0,
    );

    let epochs = PositionEpochs::capture(&app, &engine);
    let _ = app.update(Msg::Player(crate::app::PlayerMsg::TimePos(30.1)));
    let _ = engine
        .handle_player_event(crate::player::PlayerEvent::TimePos(30.1))
        .await;
    epochs.assert_delta(
        "automatic A-B loop wrap",
        PositionEpochs::capture(&app, &engine),
        1,
    );
    assert_parity("after automatic wrap", &app, &engine);
}

#[cfg(feature = "desktop")]
#[tokio::test]
async fn both_owners_preserve_ab_loop_values_through_desktop_projection_and_replay() {
    use crate::desktop::app::{DesktopApp, DesktopEvent, WindowKind};
    use crate::remote::proto::{PushEvent, Topic};
    use crate::remote::publish::player_model;

    let (mut app, mut engine) = hermetic_pair();
    app.install_seek_parity_state("b", 30.0, 240.0);
    let mut player = engine.install_seek_parity_player("b", 30.0, 240.0);
    let mut clients = [DesktopApp::default(), DesktopApp::default()];
    let point = AbLoopModel {
        a_ms: 12_500,
        b_ms: None,
    };
    let active = AbLoopModel {
        b_ms: Some(45_250),
        ..point
    };
    for (sequence, action, expected) in [
        (
            1,
            AbLoopAction::SetA {
                seconds: Some(12.5),
            },
            Some(point),
        ),
        (
            2,
            AbLoopAction::SetB {
                seconds: Some(45.25),
            },
            Some(active),
        ),
        (3, AbLoopAction::Clear, None),
    ] {
        let outcome = send_ab(&mut app, &mut engine, &mut player, action).await;
        assert!(outcome.app_reply.ok && outcome.engine_reply.ok);
        for (client, model) in clients.iter_mut().zip([
            player_model(&app.core_view()),
            player_model(&engine.core_view()),
        ]) {
            let owner = model.owner_mode;
            let event = PushEvent::PlayerSnapshot {
                model: Box::new(model),
            };
            let wire = serde_json::to_vec(&event).unwrap();
            let decoded = serde_json::from_slice(&wire).unwrap();
            assert!(client.apply_push(sequence, Topic::Player, decoded));
            let status = client
                .status_projection()
                .expect("status after player push");
            assert_eq!(status.ab_loop, expected, "{owner:?} status at {sequence}");
            let ready = client.handle_event(DesktopEvent::FrontendReady(WindowKind::Mini));
            let (_, replay) = ready.replay.expect("mini player replay");
            assert_eq!(replay.snapshot.sequence, sequence);
            assert_eq!(
                replay.snapshot.player.unwrap().ab_loop,
                expected,
                "{owner:?} replay at {sequence}"
            );
            let _ = client.handle_event(DesktopEvent::FrontendTornDown(WindowKind::Mini));
        }
    }
}
