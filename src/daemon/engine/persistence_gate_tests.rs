use super::persistence_gate::{fail_recovery_for_test, fail_store_saves_for_test};
use super::tests::{engine_with_queue, install_accepting_player};
use super::*;
use crate::persist::{StartupRecoveryError, StartupRecoveryFailure, StoreKind};

fn recovery_error() -> StartupRecoveryError {
    StartupRecoveryError {
        store: StoreKind::Config,
        failure: StartupRecoveryFailure::LockFailure {
            kind: std::io::ErrorKind::WouldBlock,
            error: "injected recovery ownership loss".to_owned(),
        },
    }
}

#[tokio::test(flavor = "current_thread")]
async fn normalize_apply_reaches_no_player_before_persistence_admission() {
    let _guard = fail_recovery_for_test(recovery_error());
    let mut engine = engine_with_queue(&["seed"]);
    let mut player_rx = install_accepting_player(&mut engine);

    let (response, shutdown, effects) = engine
        .handle_remote(RemoteCommand::SetSetting {
            change: RemoteSettingChange::Normalize { value: true },
        })
        .await;

    assert_eq!(response.reason.as_deref(), Some("persistence_unavailable"));
    assert!(!shutdown);
    assert!(effects.is_empty());
    assert!(player_rx.try_recv().is_err());
    assert_eq!(engine.config.normalize, None);
}

#[tokio::test(flavor = "current_thread")]
async fn normalize_apply_reports_unconfirmed_durability_after_live_admission() {
    let _guard = fail_store_saves_for_test(StoreKind::Config);
    let mut engine = engine_with_queue(&["seed"]);
    let mut player_rx = install_accepting_player(&mut engine);

    let (response, shutdown, effects) = engine
        .handle_remote(RemoteCommand::SetSetting {
            change: RemoteSettingChange::Normalize { value: true },
        })
        .await;

    assert_eq!(response.reason.as_deref(), Some("durability_unconfirmed"));
    assert!(!shutdown);
    assert!(effects.is_empty());
    assert_eq!(engine.config.normalize, Some(true));
    assert!(matches!(
        player_rx.try_recv(),
        Ok(PlayerCmd::SetAudioFilter(_))
    ));
}

#[tokio::test(flavor = "current_thread")]
async fn read_only_whitelist_continues_while_recovery_is_unavailable() {
    let _guard = fail_recovery_for_test(recovery_error());
    let _save_guard = fail_store_saves_for_test(StoreKind::Session);
    let mut engine = engine_with_queue(&[]);
    engine.last_error = Some("mpv transport closed".to_owned());

    let (status, shutdown, effects) = engine.handle_remote(RemoteCommand::Status).await;
    assert!(status.ok);
    assert!(!shutdown);
    assert!(effects.is_empty());
    assert_eq!(engine.last_error.as_deref(), Some("mpv transport closed"));
    assert!(engine.remote_persistence_error.is_some());

    let (quit, shutdown, effects) = engine.handle_remote(RemoteCommand::Quit).await;
    assert!(quit.ok);
    assert!(shutdown);
    assert!(effects.is_empty());
    assert_eq!(engine.last_error.as_deref(), Some("mpv transport closed"));
    assert!(
        engine
            .remote_persistence_error
            .as_deref()
            .is_some_and(|error| error.contains("injected recovery ownership loss"))
    );
    assert!(!engine.remote_persistence_write_failed);
}

#[tokio::test(flavor = "current_thread")]
async fn resume_rechecks_recovery_after_loading_before_mutating_queue_or_player() {
    let _guard = fail_recovery_for_test(recovery_error());
    let mut engine = engine_with_queue(&["seed"]);
    engine.last_error = Some("mpv transport closed".to_owned());
    let before = engine.status();

    let response = engine.resume_session().await;

    assert!(!response.ok);
    assert_eq!(response.reason.as_deref(), Some("persistence_unavailable"));
    assert_eq!(engine.status(), before);
    assert_eq!(engine.last_error.as_deref(), Some("mpv transport closed"));
    assert!(
        engine
            .remote_persistence_error
            .as_deref()
            .is_some_and(|error| error.contains("injected recovery ownership loss"))
    );
}
