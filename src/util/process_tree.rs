use std::process::{Child, ExitStatus};

use super::process::ProcessProfile;
use super::process_guard::ChildTreeGuard;

const REAP_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(500);
const REAP_POLL: std::time::Duration = std::time::Duration::from_millis(5);

pub struct OwnedProcessTree {
    // Declare before `child` so automatic drop runs ChildTreeGuard while Windows process handle is live.
    tree: ChildTreeGuard,
    child: Option<Child>,
    guardian_lease: Option<crate::player::guardian::GuardianLease>,
    pid: u32,
    exit_status: Option<ExitStatus>,
}

impl OwnedProcessTree {
    pub fn new(child: Child, profile: ProcessProfile) -> Self {
        let tree = ChildTreeGuard::for_std(&child, profile);
        let pid = child.id();
        Self {
            tree,
            child: Some(child),
            guardian_lease: None,
            pid,
            exit_status: None,
        }
    }

    pub(crate) fn new_guarded(guarded: crate::player::guardian::GuardedSpawn) -> Self {
        let (tree, child, lease, pid) = guarded.into_parts();
        Self {
            tree,
            child: Some(child),
            guardian_lease: Some(lease),
            pid,
            exit_status: None,
        }
    }

    pub fn id(&self) -> u32 {
        self.pid
    }

    pub fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        if self.exit_status.is_some() {
            return Ok(self.exit_status);
        }
        let Some(child) = self.child.as_ref() else {
            return Ok(None);
        };

        let Some(clean) = super::process::child_exit_without_reap(child)? else {
            return Ok(None);
        };
        if let Some(lease) = self.guardian_lease.as_mut() {
            lease.disarm_after_guardian_exit(clean);
        }
        // Terminate group before `wait()` releases the direct child's pid.
        self.tree.terminate();
        let status = self
            .child
            .as_mut()
            .expect("observed child remains owned")
            .wait()?;
        self.exit_status = Some(status);
        self.child = None;
        Ok(Some(status))
    }

    pub fn terminate_and_wait(&mut self) {
        if let Some(mut lease) = self.guardian_lease.take() {
            self.terminate_guarded(&mut lease);
            return;
        }

        // Terminate even if child was already reaped so detached descendants cannot escape.
        self.tree.terminate();
        let Some(mut child) = self.child.take() else {
            return;
        };

        match child.try_wait() {
            Ok(Some(status)) => {
                self.exit_status = Some(status);
                return;
            }
            Ok(None) => {}
            Err(error) => {
                tracing::debug!(%error, pid = self.pid, "failed to poll owned child");
            }
        }
        if let Err(error) = child.kill() {
            tracing::debug!(%error, pid = self.pid, "owned child was already unavailable");
        }
        let deadline = std::time::Instant::now() + REAP_TIMEOUT;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.exit_status = Some(status);
                    return;
                }
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(REAP_POLL);
                }
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(%error, pid = self.pid, "failed to reap owned child");
                    return;
                }
            }
        }

        // Hand slow-exiting child to a reaper thread so close/shutdown never blocks unboundedly.
        tracing::warn!(
            pid = self.pid,
            "owned child exceeded the bounded reap deadline"
        );
        let pid = self.pid;
        let reaper_child = std::sync::Arc::new(std::sync::Mutex::new(Some(child)));
        let thread_child = std::sync::Arc::clone(&reaper_child);
        if let Err(error) = std::thread::Builder::new()
            .name("ytt-child-reaper".to_owned())
            .spawn(move || {
                let mut child = thread_child
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take();
                if let Some(child) = child.as_mut()
                    && let Err(error) = child.wait()
                {
                    tracing::warn!(%error, pid, "background child reap failed");
                }
            })
        {
            tracing::warn!(%error, pid, "failed to start background child reaper");
            let mut child = reaper_child
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some(child) = child.as_mut()
                && let Err(error) = child.wait()
            {
                tracing::warn!(%error, pid, "synchronous child reap failed");
            }
        }
    }

    fn terminate_guarded(&mut self, lease: &mut crate::player::guardian::GuardianLease) {
        let Some(child) = self.child.take() else {
            return;
        };
        self.exit_status =
            crate::player::guardian::shutdown_and_reap_guardian(child, &mut self.tree, lease);
    }
}

impl Drop for OwnedProcessTree {
    fn drop(&mut self) {
        self.terminate_and_wait();
    }
}
