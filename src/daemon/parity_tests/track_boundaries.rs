use crate::app::{Cmd, Msg};
use crate::player::PlayerCmd;
use crate::remote::proto::{AbLoopModel, RemoteCommand};
use crate::remote::publish::player_model;
use tokio::sync::oneshot;
use yututui_core::ab_loop::AbLoopAction;

use super::harness::{admit_app_player_intents, app_apply, assert_parity, hermetic_pair};

fn loop_write(command: &PlayerCmd) -> Option<&'static str> {
    match command {
        PlayerCmd::SetProperty { name, value } if name == "ab-loop-a" && value == "no" => {
            Some("A off")
        }
        PlayerCmd::SetProperty { name, value } if name == "ab-loop-b" && value == "no" => {
            Some("B off")
        }
        PlayerCmd::SetProperty { name, .. }
            if matches!(name.as_str(), "ab-loop-a" | "ab-loop-b") =>
        {
            Some("bound set")
        }
        PlayerCmd::Load(_) | PlayerCmd::LoadWithResume(_) => Some("load"),
        _ => None,
    }
}

// PB-08. mpv keeps both properties across loadfile, even when only A was set.
#[tokio::test]
async fn ordinary_track_changes_clear_both_loop_bounds_before_loading_in_both_owners() {
    for active in [false, true] {
        for action in [
            RemoteCommand::Next,
            RemoteCommand::QueuePlay { position: 3 },
            RemoteCommand::QueueRemove { position: 1 },
        ] {
            let (mut app, mut engine) = hermetic_pair();
            app.install_seek_parity_state("b", 30.0, 225.0);
            let mut player = engine.install_seek_parity_player("b", 30.0, 225.0);
            let setup = [
                AbLoopAction::SetA {
                    seconds: Some(12.5),
                },
                AbLoopAction::SetB {
                    seconds: Some(45.25),
                },
            ];
            for action in setup.into_iter().take(if active { 2 } else { 1 }) {
                let cmd = RemoteCommand::AbLoop { action };
                assert!(app_apply(&mut app, cmd.clone()).ok);
                assert!(engine.handle_remote(cmd).await.0.ok);
                for _ in 0..2 {
                    let _ = super::recv_parity_player_command(&mut player).await;
                }
            }
            let expected = Some(AbLoopModel {
                a_ms: 12_500,
                b_ms: active.then_some(45_250),
            });
            assert_eq!(player_model(&app.core_view()).ab_loop, expected);
            assert_eq!(player_model(&engine.core_view()).ab_loop, expected);

            let (tx, mut rx) = oneshot::channel();
            let commands = app.update(Msg::Remote(action.clone(), tx.into()));
            let app_writes = commands
                .iter()
                .flat_map(Cmd::player_commands)
                .filter_map(loop_write)
                .collect::<Vec<_>>();
            admit_app_player_intents(&mut app, commands);
            assert!(rx.try_recv().unwrap().ok);
            assert!(engine.handle_remote(action.clone()).await.0.ok);
            let mut daemon_writes = Vec::new();
            while daemon_writes.last() != Some(&"load") {
                let command = super::recv_parity_player_command(&mut player).await;
                if let Some(write) = loop_write(&command) {
                    daemon_writes.push(write);
                }
            }
            while let Ok(command) = player.try_recv() {
                if let Some(write) = loop_write(&command) {
                    daemon_writes.push(write);
                }
            }
            for writes in [app_writes, daemon_writes] {
                assert_eq!(
                    writes,
                    ["A off", "B off", "load"],
                    "active={active} {action:?}"
                );
            }
            assert_parity("ordinary track change", &app, &engine);
            for model in [
                player_model(&app.core_view()),
                player_model(&engine.core_view()),
            ] {
                assert_ne!(model.track.unwrap().video_id, "b", "{action:?}");
                assert_eq!(model.ab_loop, None, "active={active} {action:?}");
            }
        }
    }
}
