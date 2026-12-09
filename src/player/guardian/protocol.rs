//! Pure-safe wire protocol, child guard, and heartbeat helpers for the same-binary mpv guardian.

use std::io::{Read, Write};
use std::process::Child;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::util::process::ProcessProfile;
use crate::util::process_guard::ChildTreeGuard;

pub(super) const REQUEST_MAX: usize = 1024 * 1024;
pub(super) const RESPONSE_MAX: usize = 4 * 1024 * 1024;
pub(super) const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(1);
pub(super) const MAX_PROBE_TIMEOUT: Duration = Duration::from_secs(30);
pub(super) const MAX_PROBE_OUTPUT: usize = 1024 * 1024;
pub(super) const HELPER_THREAD_STACK: usize = 256 * 1024;

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct GuardianRequest {
    pub(super) program: String,
    pub(super) args: Vec<String>,
    pub(super) detached: bool,
    pub(super) mode: GuardianMode,
    /// A handle valid in the guardian process. Windows requires the guardian-only inner Job;
    /// Unix uses a private fd lease instead and leaves this empty.
    pub(super) windows_inner_job: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub(super) enum GuardianMode {
    LongLived,
    Probe { timeout_ms: u64, stdout_max: usize },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub(super) enum GuardianResponse {
    Ready {
        mpv_pid: u32,
    },
    Probe {
        #[serde(default)]
        exited: bool,
        success: bool,
        stdout: Vec<u8>,
    },
    Error {
        message: String,
    },
}

#[cfg(any(not(unix), test))]
#[cfg_attr(all(unix, test), allow(dead_code))]
#[derive(Debug)]
pub(super) enum LeaseEvent {
    Heartbeat,
    Closed,
}

#[derive(Debug)]
pub(super) enum RuntimeHeartbeatMsg {
    Pulse,
    Stop,
}

/// Own a spawned child from the instant it exists until its status has been synchronously reaped.
///
/// Every error after `Command::spawn` unwinds through this guard. That includes a broken Ready
/// response pipe, a failed output reader, and an unexpected supervision error: none may hand an
/// exited mpv (or a blocked guardian during owner-side bootstrap) to container PID 1.
pub(super) struct ProtectedChild {
    // Terminate the group/Job before the Child handle can be dropped.
    tree: Option<ChildTreeGuard>,
    child: Option<Child>,
}

impl ProtectedChild {
    pub(super) fn new(child: Child, profile: ProcessProfile) -> Self {
        let tree = ChildTreeGuard::for_std(&child, profile);
        Self {
            tree: Some(tree),
            child: Some(child),
        }
    }

    pub(super) fn id(&self) -> u32 {
        self.child.as_ref().expect("protected child").id()
    }

    pub(super) fn child(&self) -> &Child {
        self.child.as_ref().expect("protected child")
    }

    pub(super) fn child_mut(&mut self) -> &mut Child {
        self.child.as_mut().expect("protected child")
    }

    pub(super) fn tree(&self) -> &ChildTreeGuard {
        self.tree.as_ref().expect("protected child tree")
    }

    pub(super) fn take_stdout(&mut self) -> Option<std::process::ChildStdout> {
        self.child_mut().stdout.take()
    }

    pub(super) fn into_parts(mut self) -> (ChildTreeGuard, Child) {
        (
            self.tree.take().expect("protected child tree"),
            self.child.take().expect("protected child"),
        )
    }

    pub(super) fn reap_exited(&mut self) -> std::io::Result<std::process::ExitStatus> {
        if let Some(tree) = self.tree.as_mut() {
            // The direct child still owns its pid/process object, so killing its group/Job here
            // cannot target a reused generation and also removes any helper it left behind.
            tree.terminate();
        }
        let status = self.child_mut().wait()?;
        self.child = None;
        Ok(status)
    }

    pub(super) fn terminate_and_wait(&mut self) -> std::io::Result<std::process::ExitStatus> {
        if let Some(tree) = self.tree.as_mut() {
            tree.terminate();
        }
        let child = self.child_mut();
        let _ = child.kill();
        let status = child.wait()?;
        self.child = None;
        Ok(status)
    }

    pub(super) fn is_reaped(&self) -> bool {
        self.child.is_none()
    }
}

impl Drop for ProtectedChild {
    fn drop(&mut self) {
        if self.child.is_some()
            && let Err(error) = self.terminate_and_wait()
        {
            tracing::warn!(%error, "failed to reap protected child during error cleanup");
        }
    }
}

/// Bounded output from a probe executed under the same guardian boundary as playback.
///
/// Only [`ProbeOutput::Exited`] carries a success bit. A timeout or lease teardown is
/// [`ProbeOutput::Incomplete`] and must not be written to the probe cache.
pub(crate) enum ProbeOutput {
    Exited { success: bool, stdout: Vec<u8> },
    Incomplete { stdout: Vec<u8> },
}

impl ProbeOutput {
    /// `success` is kept only when `exited` is true. The guardian wire still sends both.
    pub(crate) fn from_response(exited: bool, success: bool, stdout: Vec<u8>) -> Self {
        if exited {
            Self::Exited { success, stdout }
        } else {
            Self::Incomplete { stdout }
        }
    }

    /// `Some` only when the process exited on its own. `None` is not a negative result
    /// and must not be written to the probe cache.
    pub(crate) fn decided_success(&self) -> Option<bool> {
        match self {
            Self::Exited { success, .. } => Some(*success),
            Self::Incomplete { .. } => None,
        }
    }

    pub(crate) fn into_stdout(self) -> Vec<u8> {
        match self {
            Self::Exited { stdout, .. } | Self::Incomplete { stdout } => stdout,
        }
    }
}

pub(super) fn new_identity_marker() -> Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).context("generate mpv lifeline identity")?;
    let mut marker = String::with_capacity(bytes.len() * 2);
    use std::fmt::Write as _;
    for byte in bytes {
        write!(&mut marker, "{byte:02x}").expect("writing to String cannot fail");
    }
    Ok(marker)
}

pub(super) fn runtime_heartbeat_writer(
    mut writer: impl Write,
    request_frame: Vec<u8>,
    control: Receiver<RuntimeHeartbeatMsg>,
    stale_timeout: Duration,
) {
    if writer
        .write_all(&request_frame)
        .and_then(|_| writer.write_all(&[0xA5]))
        .and_then(|_| writer.flush())
        .is_err()
    {
        return;
    }
    // Event-driven: wakes only when the Tokio pulse task delivers a heartbeat (1 Hz) or when
    // the stale timeout expires (meaning Tokio froze), eliminating 10 Hz polling.
    loop {
        match control.recv_timeout(stale_timeout) {
            Ok(RuntimeHeartbeatMsg::Pulse) => {
                if writer
                    .write_all(&[0xA5])
                    .and_then(|_| writer.flush())
                    .is_err()
                {
                    return;
                }
            }
            Ok(RuntimeHeartbeatMsg::Stop)
            | Err(RecvTimeoutError::Timeout)
            | Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

pub(super) fn heartbeat_writer(
    mut writer: std::process::ChildStdin,
    request_frame: Vec<u8>,
    stopped: Receiver<()>,
) {
    if writer
        .write_all(&request_frame)
        .and_then(|_| writer.flush())
        .is_err()
    {
        return;
    }
    loop {
        if writer
            .write_all(&[0xA5])
            .and_then(|_| writer.flush())
            .is_err()
        {
            return;
        }
        match stopped.recv_timeout(HEARTBEAT_INTERVAL) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => return,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
pub(super) fn write_request(writer: &mut impl Write, request: &GuardianRequest) -> Result<()> {
    let frame = encode_request(request)?;
    writer.write_all(&frame)?;
    writer.flush()?;
    Ok(())
}

pub(super) fn encode_request(request: &GuardianRequest) -> Result<Vec<u8>> {
    let bytes = serde_json::to_vec(request).context("encode mpv guardian request")?;
    if bytes.len() > REQUEST_MAX {
        bail!("mpv guardian request is too large");
    }
    let len: u32 = bytes
        .len()
        .try_into()
        .context("mpv guardian request length overflow")?;
    let mut frame = Vec::with_capacity(4 + bytes.len());
    frame.extend_from_slice(&len.to_le_bytes());
    frame.extend_from_slice(&bytes);
    Ok(frame)
}

pub(super) fn read_request(reader: &mut impl Read) -> Result<GuardianRequest> {
    let mut len = [0u8; 4];
    reader.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > REQUEST_MAX {
        bail!("mpv guardian request exceeds its bound");
    }
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes)?;
    let request: GuardianRequest =
        serde_json::from_slice(&bytes).context("decode mpv guardian request")?;
    if request.program.is_empty() || request.args.len() > 4096 {
        bail!("invalid mpv guardian spawn request");
    }
    #[cfg(windows)]
    if request.windows_inner_job.is_none() {
        bail!("mpv guardian has no inner Job Object");
    }
    if let GuardianMode::Probe {
        timeout_ms,
        stdout_max,
        ..
    } = &request.mode
        && (*timeout_ms == 0
            || Duration::from_millis(*timeout_ms) > MAX_PROBE_TIMEOUT
            || *stdout_max > MAX_PROBE_OUTPUT)
    {
        bail!("mpv guardian probe limits are invalid");
    }
    Ok(request)
}

pub(super) fn write_response(response: &GuardianResponse) -> Result<()> {
    let mut stdout = std::io::stdout().lock();
    write_response_to(&mut stdout, response)?;
    Ok(())
}

pub(super) fn write_response_to(
    writer: &mut impl Write,
    response: &GuardianResponse,
) -> Result<()> {
    serde_json::to_writer(&mut *writer, response).context("encode mpv guardian response")?;
    writer.write_all(b"\n")?;
    writer.flush()?;
    Ok(())
}

#[cfg(unix)]
pub(super) fn install_native_lease_arg(
    args: &mut Vec<String>,
    mode: &GuardianMode,
    lease_arg: String,
) -> Result<()> {
    if args.iter().any(|arg| arg == "--") {
        bail!("mpv lifetime protection unavailable: bare -- can bypass the native IPC lease");
    }
    match mode {
        GuardianMode::LongLived => {
            if args
                .iter()
                .any(|arg| matches!(arg.as_str(), "--version" | "-V" | "--help" | "-h"))
            {
                bail!(
                    "mpv lifetime protection unavailable: early-exit option cannot be used for playback"
                );
            }
            // Last-option-wins prevents user/config arguments from replacing the safety client.
            args.push(lease_arg);
        }
        GuardianMode::Probe { .. } => {
            // mpv short-circuits option parsing at --version. Insert immediately before it so an
            // old build fails the capability probe instead of silently ignoring the lease.
            let index = args
                .iter()
                .position(|arg| matches!(arg.as_str(), "--version" | "-V" | "--help" | "-h"))
                .unwrap_or(args.len());
            args.insert(index, lease_arg);
        }
    }
    Ok(())
}

pub(super) fn read_startup_heartbeat(reader: &mut impl Read) -> Result<()> {
    let mut first_heartbeat = [0u8; 1];
    reader
        .read_exact(&mut first_heartbeat)
        .context("mpv guardian owner did not send the startup heartbeat")?;
    if first_heartbeat != [0xA5] {
        bail!("mpv guardian owner sent an invalid startup heartbeat");
    }
    Ok(())
}

#[cfg(test)]
mod probe_output_tests {
    use super::ProbeOutput;

    #[test]
    fn a_timeout_has_no_success_bit_to_cache() {
        // 60a0b42f^ stored `out.success` unconditionally. The guardian had already
        // turned a timeout into `success: false`, so the cache learned "unsupported".
        assert_eq!(
            ProbeOutput::from_response(false, false, Vec::new()).decided_success(),
            None
        );
        assert_eq!(
            ProbeOutput::from_response(false, true, b"mpv 0.39".to_vec()).decided_success(),
            None
        );
        assert_eq!(
            ProbeOutput::from_response(true, false, Vec::new()).decided_success(),
            Some(false)
        );
        assert_eq!(
            ProbeOutput::from_response(true, true, Vec::new()).decided_success(),
            Some(true)
        );
    }
}
