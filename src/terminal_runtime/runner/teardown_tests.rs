use std::collections::VecDeque;

use super::teardown::{
    OwnerIngressDrain, OwnerTeardown, complete_owner_teardown, prefer_terminal_failure,
};
use super::*;

#[derive(Default)]
struct RecordingTeardown {
    steps: Vec<&'static str>,
    background_outcomes: VecDeque<runtime::BackgroundShutdown>,
    ingress_drain: OwnerIngressDrain,
    fail_scrobble: bool,
    fail_open_subsonic: bool,
    terminal_background_error: Option<std::io::Error>,
}

impl OwnerTeardown for RecordingTeardown {
    fn quiesce_remote(&mut self) {
        self.steps.push("remote_quiesce");
    }

    fn seal_playback_observation(&mut self) {
        self.steps.push("final_observation");
    }

    fn retire_player(&mut self) {
        self.steps.push("player");
    }

    fn deactivate_media(&mut self) {
        self.steps.push("media");
    }

    async fn shutdown_scrobble_with_owner_pump(&mut self) -> (OwnerIngressDrain, Result<()>) {
        self.steps.push("scrobble");
        let result = if self.fail_scrobble {
            Err(anyhow::anyhow!("injected scrobble durability failure"))
        } else {
            Ok(())
        };
        (OwnerIngressDrain::default(), result)
    }

    fn pump_open_subsonic(&mut self) -> Result<()> {
        self.steps.push("open_subsonic");
        if self.fail_open_subsonic {
            Err(anyhow::anyhow!("injected music server durability failure"))
        } else {
            Ok(())
        }
    }

    fn close_ingress(&mut self) {
        self.steps.push("ingress");
    }

    async fn drain_owner_ingress(&mut self) -> OwnerIngressDrain {
        self.steps.push("ingress_drain");
        self.ingress_drain
    }

    async fn await_remote_reply_flush(&mut self) {
        self.steps.push("remote_reply_flush");
    }

    async fn shutdown_remote(&mut self) {
        self.steps.push("remote");
    }

    async fn reap_player_startup(&mut self) {
        self.steps.push("startup");
    }

    fn close_video(&mut self) {
        self.steps.push("video");
    }

    async fn shutdown_terminal_background(&mut self) -> Option<std::io::Error> {
        self.steps.push("terminal_background");
        self.terminal_background_error.take()
    }

    async fn shutdown_resolver(&mut self) {
        self.steps.push("resolver");
    }

    async fn shutdown_runtime_background(&mut self) -> runtime::BackgroundShutdown {
        self.steps.push("runtime_background");
        self.background_outcomes
            .pop_front()
            .unwrap_or(runtime::BackgroundShutdown::Drained)
    }

    async fn shutdown_transfer(&mut self) {
        self.steps.push("transfer");
    }

    async fn shutdown_downloads(&mut self) {
        self.steps.push("downloads");
    }

    async fn finalize_runtime_background(&mut self) {
        self.steps.push("runtime_finalize");
    }

    async fn flush_persistence(&mut self) -> Result<()> {
        self.steps.push("persistence");
        Ok(())
    }
}

#[tokio::test]
async fn owner_draw_error_runs_the_full_barrier_before_returning_the_original_error() {
    let mut owner_error = None;
    let injected = std::io::Error::new(
        std::io::ErrorKind::BrokenPipe,
        "injected owner-loop draw failure",
    );

    assert!(capture_owner_io_result(Err::<bool, _>(injected), &mut owner_error).is_none());
    let mut teardown = RecordingTeardown::default();
    let returned = complete_owner_teardown(&mut teardown, owner_error)
        .await
        .expect_err("injected owner-loop error must be returned after teardown");

    assert_eq!(
        teardown.steps,
        [
            "remote_quiesce",
            "final_observation",
            "player",
            "media",
            "scrobble",
            "ingress",
            "ingress_drain",
            "open_subsonic",
            "remote_reply_flush",
            "remote",
            "startup",
            "video",
            "terminal_background",
            "resolver",
            "runtime_background",
            "transfer",
            "downloads",
            "runtime_finalize",
            "persistence",
        ]
    );
    let returned_io = returned
        .downcast_ref::<std::io::Error>()
        .expect("the original I/O error type is preserved");
    assert_eq!(returned_io.kind(), std::io::ErrorKind::BrokenPipe);
    assert_eq!(returned_io.to_string(), "injected owner-loop draw failure");
}

#[tokio::test]
async fn scrobble_durability_failure_is_returned_after_the_full_barrier() {
    let mut teardown = RecordingTeardown {
        fail_scrobble: true,
        ..Default::default()
    };

    let error = complete_owner_teardown(&mut teardown, None)
        .await
        .expect_err("an unconfirmed scrobble frontier cannot look like a clean terminal exit");
    assert!(
        error
            .to_string()
            .contains("injected scrobble durability failure")
    );
    assert!(
        teardown.steps.iter().position(|step| *step == "scrobble")
            < teardown.steps.iter().position(|step| *step == "ingress")
    );
}

#[tokio::test]
async fn open_subsonic_nonblocking_pump_runs_after_final_drain_and_failure_remains_fatal() {
    let mut teardown = RecordingTeardown {
        fail_open_subsonic: true,
        ..Default::default()
    };

    let error = complete_owner_teardown(&mut teardown, None)
        .await
        .expect_err("an unconfirmed server bridge frontier cannot look like a clean exit");
    assert!(
        error
            .to_string()
            .contains("injected music server durability failure")
    );
    let drain = teardown
        .steps
        .iter()
        .position(|step| *step == "ingress_drain")
        .unwrap();
    let open_subsonic = teardown
        .steps
        .iter()
        .position(|step| *step == "open_subsonic")
        .unwrap();
    let persistence = teardown
        .steps
        .iter()
        .position(|step| *step == "persistence")
        .unwrap();
    assert!(drain < open_subsonic && open_subsonic < persistence);
}

#[tokio::test]
async fn late_terminal_join_failure_is_returned_without_hiding_the_owner_failure() {
    let mut teardown = RecordingTeardown {
        terminal_background_error: Some(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "terminal input worker join timed out",
        )),
        ..Default::default()
    };
    let owner_error = anyhow::anyhow!("original owner failure");

    let error = complete_owner_teardown(&mut teardown, Some(owner_error))
        .await
        .expect_err("both failures must survive the ownership barrier");
    let rendered = format!("{error:#}");
    assert!(rendered.contains("original owner failure"));
    assert!(rendered.contains("terminal input worker join timed out"));
}

#[test]
fn terminal_cancellation_cause_stays_typed_and_owner_io_is_secondary() {
    let owner = anyhow::Error::from(std::io::Error::new(
        std::io::ErrorKind::Interrupted,
        "bounded owner write was cancelled",
    ));
    let terminal = std::io::Error::new(std::io::ErrorKind::BrokenPipe, "terminal client detached");

    let merged = prefer_terminal_failure(Some(owner), Some(terminal)).unwrap();
    let typed = merged
        .downcast_ref::<std::io::Error>()
        .expect("terminal cause remains the top-level typed I/O error");
    assert_eq!(typed.kind(), std::io::ErrorKind::BrokenPipe);
    assert!(typed.to_string().starts_with("terminal client detached"));
    assert!(
        typed
            .to_string()
            .contains("bounded owner write was cancelled")
    );
}
