use std::time::Duration;

use crate::remote;
use crate::remote::proto::{InstanceFile, RemoteCommand};

pub struct RestartBudget {
    pub quit_ack: Duration,
    pub socket_release: Duration,
    pub process_exit: Duration,
}

impl Default for RestartBudget {
    fn default() -> Self {
        Self {
            quit_ack: Duration::from_secs(3),
            socket_release: Duration::from_secs(10),
            process_exit: Duration::from_secs(15),
        }
    }
}

pub enum RestartResult {
    TookOver {
        remote: Option<Box<remote::RemoteServer>>,
    },
    LostRace,
    OldOwnerStuck,
}

pub async fn restart_into_primary(old: Option<&InstanceFile>) -> RestartResult {
    // Re-read after the chooser delay so the exit wait tracks the current socket owner.
    let fresh = crate::remote::endpoint::read_current_instance().ok();
    restart_with_budget(fresh.as_ref().or(old), RestartBudget::default()).await
}

async fn restart_with_budget(old: Option<&InstanceFile>, budget: RestartBudget) -> RestartResult {
    match tokio::time::timeout(budget.quit_ack, remote::client::send(RemoteCommand::Quit)).await {
        Ok(Ok(_)) | Ok(Err(remote::client::ClientError::NoRunningInstance)) => {}
        Ok(Err(first_error)) => {
            tokio::time::sleep(Duration::from_millis(500)).await;
            match tokio::time::timeout(budget.quit_ack, remote::client::send(RemoteCommand::Quit))
                .await
            {
                Ok(Ok(_)) | Ok(Err(remote::client::ClientError::NoRunningInstance)) => {}
                Ok(Err(_)) | Err(_) => {
                    tracing::warn!(error = ?first_error, "restart: quit request failed twice");
                    return RestartResult::OldOwnerStuck;
                }
            }
        }
        Err(_) => return RestartResult::OldOwnerStuck,
    }

    if !remote::await_primary_release(budget.socket_release).await {
        return RestartResult::OldOwnerStuck;
    }

    // Socket release precedes persistence flush; wait for process exit so the writer lease is released.
    match old.map(|instance| instance.app_pid) {
        Some(pid) => {
            if !await_process_exit(pid, budget.process_exit).await {
                return RestartResult::OldOwnerStuck;
            }
        }
        None => tokio::time::sleep(Duration::from_secs(1)).await,
    }

    match remote::bind_or_detect(false).await {
        remote::BindOutcome::Bound(server) => RestartResult::TookOver {
            remote: Some(server),
        },
        remote::BindOutcome::AlreadyRunning => RestartResult::LostRace,
        remote::BindOutcome::Unavailable => RestartResult::TookOver { remote: None },
    }
}

async fn await_process_exit(pid: u32, deadline: Duration) -> bool {
    poll_until(deadline, Duration::from_millis(250), move || {
        !process_is_alive(pid)
    })
    .await
}

fn process_is_alive(pid: u32) -> bool {
    use sysinfo::{Pid, ProcessesToUpdate, System};
    let mut system = System::new();
    let pid = Pid::from_u32(pid);
    system.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    system.process(pid).is_some()
}

async fn poll_until(
    deadline: Duration,
    interval: Duration,
    mut probe: impl FnMut() -> bool,
) -> bool {
    let end = tokio::time::Instant::now() + deadline;
    loop {
        if probe() {
            return true;
        }
        if tokio::time::Instant::now() >= end {
            return false;
        }
        tokio::time::sleep(interval).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn poll_until_gives_up_at_the_deadline() {
        let hit = poll_until(Duration::from_secs(2), Duration::from_millis(250), || false).await;
        assert!(!hit);
    }

    #[test]
    fn own_process_reads_as_alive() {
        assert!(process_is_alive(std::process::id()));
    }
}
