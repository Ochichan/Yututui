use std::time::Duration;

pub mod args;
pub mod client;
pub mod endpoint;
pub mod proto;
pub mod publish;
pub(crate) mod requests;
pub mod server;
mod sessions;
mod settlement;
pub mod watch;

pub use sessions::{RemoteSessionHub, RemoteSessionRef, RemoteSessionScope};
#[cfg(test)]
pub(crate) use sessions::{SessionLine, SessionTuning, test_command_reply, test_register};

pub use server::{BindOutcome, RemoteReply, RemoteServer, await_primary_release, bind_or_detect};
pub(crate) use settlement::{WireSettlement, WireSettlements};

const QUICK_REPLY_TIMEOUT: Duration = Duration::from_secs(2);
const PLAYBACK_REPLY_TIMEOUT: Duration = Duration::from_secs(20);
const PERSONAL_EXPORT_REPLY_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const MANUAL_SYNC_REPLY_TIMEOUT: Duration = Duration::from_secs(10 * 60);
pub(crate) const RESPONSE_WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const SHUTDOWN_REPLY_GRACE: Duration = Duration::from_millis(50);

pub const PERSONAL_EXPORT_CAPABILITY: &str = "personal-export-v1";
pub const PERSONAL_STATE_V2_CAPABILITY: &str = "personal-state-v2";
pub const WEB_DAV_SYNC_CAPABILITY: &str = "webdav-sync-v1";
pub const OPEN_SUBSONIC_CAPABILITY: &str = "opensubsonic-v1";

pub const LONG_FORM_SEEK_OPTIMIZATION_CAPABILITY: &str = "long-form-seek-optimization-v1";

pub const CHAPTER_JUMP_CAPABILITY: &str = "chapter-jump-v1";

pub const AB_LOOP_CAPABILITY: &str = "ab-loop-v1";

/// Bounded wait for socket tasks to flush settled pre-close replies before latching the hub.
pub(crate) async fn await_shutdown_reply_grace() {
    tokio::time::sleep(SHUTDOWN_REPLY_GRACE).await;
}

pub(crate) fn reply_timeout_for(command: &proto::RemoteCommand) -> Duration {
    use proto::RemoteCommand;

    match command {
        RemoteCommand::Next
        | RemoteCommand::Prev
        | RemoteCommand::TogglePause
        | RemoteCommand::Play { .. }
        | RemoteCommand::Enqueue { .. }
        | RemoteCommand::QueuePlay { .. }
        | RemoteCommand::QueueRemove { .. }
        | RemoteCommand::QueuePlayIfRevision { .. }
        | RemoteCommand::QueueRemoveIfRevision { .. }
        | RemoteCommand::ResumeSession
        | RemoteCommand::Ban { .. }
        | RemoteCommand::Listening { .. } => PLAYBACK_REPLY_TIMEOUT,
        RemoteCommand::ExportPersonalData { .. } => PERSONAL_EXPORT_REPLY_TIMEOUT,
        RemoteCommand::SyncNow | RemoteCommand::SyncRevokeDevice { .. } => {
            MANUAL_SYNC_REPLY_TIMEOUT
        }
        _ => QUICK_REPLY_TIMEOUT,
    }
}
