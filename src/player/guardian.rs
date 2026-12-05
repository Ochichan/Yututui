//! A same-binary guardian which makes every mpv lifetime fail closed.
//!
//! The owner first starts `ytt __mpv-guardian` blocked on a private request pipe. Only after
//! Unix process-group ownership or both Windows Job Objects are armed does it send the request.
//! The guardian then owns mpv, a heartbeat lease, and (on POSIX) an mpv-native `fd://` IPC lease.
//! Losing any owner/guardian boundary terminates mpv and every helper it launched.

use std::io::{BufRead, Read};
use std::process::{Child, Stdio};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
#[cfg(any(not(unix), test))]
use std::sync::mpsc::Receiver;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::util::process::{self, ProcessProfile};
use crate::util::process_guard::ChildTreeGuard;

mod protocol;
#[cfg(any(not(unix), test))]
use protocol::LeaseEvent;
pub(crate) use protocol::ProbeOutput;
#[cfg(unix)]
use protocol::install_native_lease_arg;
#[cfg(test)]
use protocol::write_request;
#[cfg(all(unix, test))]
use protocol::write_response_to;
use protocol::{
    GuardianMode, GuardianRequest, GuardianResponse, HEARTBEAT_INTERVAL, HELPER_THREAD_STACK,
    MAX_PROBE_OUTPUT, MAX_PROBE_TIMEOUT, ProtectedChild, RESPONSE_MAX, RuntimeHeartbeatMsg,
    encode_request, heartbeat_writer, new_identity_marker, read_request, read_startup_heartbeat,
    runtime_heartbeat_writer, write_response,
};

const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(3);
#[cfg(any(not(unix), test))]
const CHILD_POLL: Duration = Duration::from_millis(50);
pub(crate) const STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
const PROBE_OUTPUT_JOIN_TIMEOUT: Duration = Duration::from_millis(250);

/// Set only by the hidden guardian's minimal SIGTERM handler. The owner sends SIGTERM instead of
/// killing the guardian so the process which owns mpv always remains alive long enough to reap it.
#[cfg(unix)]
static GUARDIAN_TERMINATION_REQUESTED: AtomicBool = AtomicBool::new(false);
/// Process-lifetime nonblocking self-pipe fds (FD_CLOEXEC) so SIGTERM wakes kqueue/poll immediately.
#[cfg(unix)]
static GUARDIAN_WAKE_READ_FD: AtomicI32 = AtomicI32::new(-1);
#[cfg(unix)]
static GUARDIAN_WAKE_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

/// mpv's input IPC client is bidirectional and may emit events even though the guardian sends no
/// commands. Drain continuously so a long session can never fill the socket buffer and stall mpv.
#[cfg(all(unix, test))]
struct NativeMpvLease {
    control: std::os::unix::net::UnixStream,
    drain: Option<std::thread::JoinHandle<()>>,
}

#[cfg(all(unix, test))]
impl NativeMpvLease {
    fn new(mut stream: std::os::unix::net::UnixStream) -> Result<Self> {
        let control = stream.try_clone().context("clone mpv native IPC lease")?;
        let drain = std::thread::Builder::new()
            .name("ytt-mpv-ipc-drain".to_owned())
            .spawn(move || {
                let mut buf = [0u8; 4096];
                while let Ok(n) = stream.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                }
            })
            .context("start mpv native IPC drain")?;
        Ok(Self {
            control,
            drain: Some(drain),
        })
    }

    fn close(&mut self) {
        let _ = self.control.shutdown(std::net::Shutdown::Both);
        if let Some(drain) = self.drain.take() {
            let _ = drain.join();
        }
    }
}

#[cfg(all(unix, test))]
impl Drop for NativeMpvLease {
    fn drop(&mut self) {
        self.close();
    }
}

/// The private heartbeat writer plus the fixed-capacity kill-all registry slot.
///
/// Dropping this value closes the request pipe. The guardian treats that EOF as an immediate
/// teardown request; its native mpv lease and process-tree guard cover forced guardian death.
pub(crate) struct GuardianLease {
    heartbeat: Option<HeartbeatOwner>,
    registration: Option<super::lifetime::MediaPidRegistration>,
    disk_registration: Option<super::lifetime::DiskLifelineRegistration>,
}

enum HeartbeatOwner {
    Runtime {
        control: mpsc::Sender<RuntimeHeartbeatMsg>,
        writer_thread: std::thread::JoinHandle<()>,
        pulse_task: tokio::task::JoinHandle<()>,
    },
    BoundedProbe {
        stop: mpsc::Sender<()>,
        thread: std::thread::JoinHandle<()>,
    },
}

impl GuardianLease {
    fn new_runtime(
        writer: std::process::ChildStdin,
        request_frame: Vec<u8>,
        registration: super::lifetime::MediaPidRegistration,
    ) -> Result<Self> {
        let runtime = tokio::runtime::Handle::try_current()
            .context("long-lived mpv guardian requires the owner Tokio runtime")?;
        let (control, control_rx) = mpsc::channel();
        let pulse_tx = control.clone();
        let writer_thread = std::thread::Builder::new()
            .name("ytt-mpv-runtime-heartbeat".to_owned())
            .stack_size(HELPER_THREAD_STACK)
            .spawn(move || {
                runtime_heartbeat_writer(writer, request_frame, control_rx, HEARTBEAT_TIMEOUT)
            })
            .context("start runtime-gated mpv heartbeat writer")?;
        let pulse_task = runtime.spawn(async move {
            let mut interval = tokio::time::interval_at(
                tokio::time::Instant::now() + HEARTBEAT_INTERVAL,
                HEARTBEAT_INTERVAL,
            );
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                if pulse_tx.send(RuntimeHeartbeatMsg::Pulse).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            heartbeat: Some(HeartbeatOwner::Runtime {
                control,
                writer_thread,
                pulse_task,
            }),
            registration: Some(registration),
            disk_registration: None,
        })
    }

    /// Probes are already strictly bounded; a tiny OS thread keeps their owner lease alive while
    /// the synchronous caller waits for the guardian response without blocking a runtime worker.
    fn new_probe(
        writer: std::process::ChildStdin,
        request_frame: Vec<u8>,
        registration: super::lifetime::MediaPidRegistration,
    ) -> Result<Self> {
        let (stop, stopped) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("ytt-mpv-probe-heartbeat".to_owned())
            .stack_size(HELPER_THREAD_STACK)
            .spawn(move || heartbeat_writer(writer, request_frame, stopped))
            .context("start bounded mpv probe heartbeat")?;
        Ok(Self {
            heartbeat: Some(HeartbeatOwner::BoundedProbe { stop, thread }),
            registration: Some(registration),
            disk_registration: None,
        })
    }

    fn stop_heartbeat(&mut self) {
        match self.heartbeat.take() {
            Some(HeartbeatOwner::Runtime {
                control,
                writer_thread,
                pulse_task,
            }) => {
                let _ = control.send(RuntimeHeartbeatMsg::Stop);
                // Never let a pathological blocked request write pin owner teardown. Detaching is
                // safe: guardian termination closes the pipe and unblocks the writer independently.
                drop(writer_thread);
                pulse_task.abort();
            }
            Some(HeartbeatOwner::BoundedProbe { stop, thread }) => {
                let _ = stop.send(());
                drop(thread);
            }
            None => {}
        }
    }

    /// Close the private owner pipe and let the guardian terminate mpv and observe its exit.
    pub(crate) fn request_shutdown(&mut self) {
        self.stop_heartbeat();
    }

    /// Emergency fallback: request the stable guardian boundary to stop and retain the exact disk
    /// marker. Unix registration teardown is cooperative SIGTERM; Windows uses its nested Job.
    /// A later startup can prove whether cleanup completed without trusting a reused pid.
    pub(crate) fn hard_kill_preserving_disk(&mut self) {
        self.stop_heartbeat();
        if let Some(registration) = self.registration.take() {
            registration.terminate_now();
        }
        if let Some(disk_registration) = self.disk_registration.take() {
            std::mem::forget(disk_registration);
        }
    }

    /// Guardian completion proves that mpv is no longer live. Remove PID/disk backstops without
    /// sending another kill that could hit a rapidly reused pid. The guardian has already reaped
    /// mpv itself; the owner only needs to reap the guardian.
    pub(crate) fn disarm_after_guardian_exit(&mut self, clean: bool) {
        self.registration = None;
        if clean {
            self.disk_registration = None;
        } else if let Some(disk_registration) = self.disk_registration.take() {
            std::mem::forget(disk_registration);
        }
        self.stop_heartbeat();
    }

    /// Remove every raw-pid hook before an unavoidable direct `wait()` while retaining the disk
    /// marker. Used only if non-reaping guardian observation itself fails on Unix: the owner then
    /// waits synchronously, so the guardian remains mpv's parent even without the emergency slot.
    #[cfg(unix)]
    fn disarm_before_unobserved_wait(&mut self) {
        self.registration = None;
        if let Some(disk_registration) = self.disk_registration.take() {
            std::mem::forget(disk_registration);
        }
        self.stop_heartbeat();
    }
}

impl Drop for GuardianLease {
    fn drop(&mut self) {
        self.hard_kill_preserving_disk();
    }
}

/// Pieces owned by the audio Mpv guard or an overlay OwnedProcessTree.
pub(crate) struct GuardedSpawn {
    child_tree: Option<ChildTreeGuard>,
    child: Option<Child>,
    lease: Option<GuardianLease>,
    pub(crate) mpv_pid: u32,
}

impl GuardedSpawn {
    pub(crate) fn into_parts(mut self) -> (ChildTreeGuard, Child, GuardianLease, u32) {
        (
            self.child_tree.take().expect("guarded child tree"),
            self.child.take().expect("guarded guardian process"),
            self.lease.take().expect("guarded owner lease"),
            self.mpv_pid,
        )
    }
}

impl Drop for GuardedSpawn {
    fn drop(&mut self) {
        let mut lease = self.lease.take();
        if let (Some(lease), Some(child), Some(tree)) =
            (lease.as_mut(), self.child.take(), self.child_tree.as_mut())
        {
            let _ = shutdown_and_reap_guardian(child, tree, lease);
        }
        // Keep the disk backstop until guardian exit/reap has been observed.
        drop(lease);
    }
}

/// Spawn a long-lived mpv behind the same-binary guardian.
pub(crate) fn spawn(program: &str, mut args: Vec<String>, detached: bool) -> Result<GuardedSpawn> {
    let identity_marker = new_identity_marker()?;
    // mpv accepts arbitrary script options even if no matching script is installed. This marker
    // gives next-start recovery a unique command-line identity for audio and IPC-less overlays.
    args.push(format!(
        "--script-opts-append=yututui-lifeline={identity_marker}"
    ));
    let request = GuardianRequest {
        program: program.to_owned(),
        args,
        detached,
        mode: GuardianMode::LongLived,
        windows_inner_job: None,
    };
    let mut pending = start_guardian(request, true)?;
    let response = pending.response(STARTUP_TIMEOUT)?;
    let mpv_pid = match response {
        GuardianResponse::Ready { mpv_pid } => mpv_pid,
        GuardianResponse::Error { message } => bail!("mpv guardian rejected spawn: {message}"),
        GuardianResponse::Probe { .. } => bail!("mpv guardian returned an invalid spawn reply"),
    };

    // The guardian was published before the heartbeat writer sent this request. Atomically replace
    // that temporary `(guardian, guardian)` slot with `(mpv, guardian)`; shutdown racing either
    // side of this CAS wins fail-closed without a spawn-before-registry interval.
    pending
        .lease
        .as_mut()
        .context("guardian lease ownership missing")?
        .registration
        .as_mut()
        .context("guardian process registration missing")?
        .publish_mpv_pid(mpv_pid)
        .context("publish guarded mpv process identity")?;
    pending
        .lease
        .as_mut()
        .context("guardian lease ownership missing")?
        .disk_registration = super::lifetime::register_guarded_lifeline(mpv_pid, &identity_marker)
        .context("persist mpv lifeline registry")?;

    Ok(GuardedSpawn {
        child_tree: Some(
            pending
                .child_tree
                .take()
                .context("guardian tree ownership missing")?,
        ),
        child: Some(
            pending
                .child
                .take()
                .context("guardian process ownership missing")?,
        ),
        lease: Some(
            pending
                .lease
                .take()
                .context("guardian lease ownership missing")?,
        ),
        mpv_pid,
    })
}

/// Run a bounded mpv probe without ever launching an unguarded mpv process.
pub(crate) fn probe(
    program: &str,
    args: Vec<String>,
    timeout: Duration,
    stdout_max: usize,
) -> Result<ProbeOutput> {
    if timeout > MAX_PROBE_TIMEOUT {
        bail!("mpv probe timeout exceeds guardian limit");
    }
    if stdout_max > MAX_PROBE_OUTPUT {
        bail!("mpv probe output limit exceeds guardian limit");
    }
    let request = GuardianRequest {
        program: program.to_owned(),
        args,
        detached: false,
        mode: GuardianMode::Probe {
            timeout_ms: timeout.as_millis().try_into().unwrap_or(u64::MAX),
            stdout_max,
        },
        windows_inner_job: None,
    };
    let mut pending = start_guardian(request, false)?;
    let response = pending.response(timeout.saturating_add(Duration::from_secs(3)))?;
    let result = match response {
        GuardianResponse::Probe {
            exited,
            success,
            stdout,
        } => ProbeOutput {
            exited,
            success,
            stdout,
        },
        GuardianResponse::Error { message } => bail!("mpv guardian probe failed: {message}"),
        GuardianResponse::Ready { .. } => bail!("mpv guardian returned an invalid probe reply"),
    };
    pending.finish_after_response();
    Ok(result)
}

struct PendingGuardian {
    child_tree: Option<ChildTreeGuard>,
    child: Option<Child>,
    lease: Option<GuardianLease>,
    stdout: Option<std::process::ChildStdout>,
}

impl PendingGuardian {
    fn response(&mut self, timeout: Duration) -> Result<GuardianResponse> {
        let stdout = self
            .stdout
            .take()
            .context("mpv guardian response pipe unavailable")?;
        let (sent, received) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("ytt-mpv-guardian-reply".to_owned())
            .stack_size(HELPER_THREAD_STACK)
            .spawn(move || {
                let mut line = Vec::new();
                let mut reader = std::io::BufReader::new(stdout).take((RESPONSE_MAX + 1) as u64);
                let result = reader
                    .read_until(b'\n', &mut line)
                    .map_err(anyhow::Error::from)
                    .and_then(|_| {
                        if line.len() > RESPONSE_MAX || !line.ends_with(b"\n") {
                            bail!("mpv guardian response exceeded its bound or was truncated");
                        }
                        serde_json::from_slice(&line).context("decode mpv guardian response")
                    });
                let _ = sent.send(result);
            })
            .context("start mpv guardian response reader")?;
        match received.recv_timeout(timeout) {
            Ok(response) => response,
            Err(RecvTimeoutError::Timeout) => {
                self.abort();
                bail!("mpv guardian response timed out")
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.abort();
                bail!("mpv guardian response reader stopped")
            }
        }
    }

    fn finish_after_response(&mut self) {
        let mut lease = self.lease.take();
        if let (Some(lease), Some(child), Some(tree)) =
            (lease.as_mut(), self.child.take(), self.child_tree.as_mut())
        {
            let _ = shutdown_and_reap_guardian(child, tree, lease);
        }
        drop(lease);
        self.child = None;
        self.child_tree = None;
    }

    fn abort(&mut self) {
        let mut lease = self.lease.take();
        if let (Some(lease), Some(child), Some(tree)) =
            (lease.as_mut(), self.child.take(), self.child_tree.as_mut())
        {
            let _ = shutdown_and_reap_guardian(child, tree, lease);
        }
        drop(lease);
        self.child = None;
        self.child_tree = None;
    }
}

impl Drop for PendingGuardian {
    fn drop(&mut self) {
        self.abort();
    }
}

fn start_guardian(mut request: GuardianRequest, long_lived: bool) -> Result<PendingGuardian> {
    let exe = std::env::current_exe().context("locate ytt executable for mpv guardian")?;
    let exe = exe
        .to_str()
        .context("ytt executable path is not valid UTF-8")?;
    let mut command = process::std_command(exe, ProcessProfile::Media);
    command
        .arg("__mpv-guardian")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let child = command.spawn().context("start mpv guardian")?;
    let mut protected = ProtectedChild::new(child, ProcessProfile::Media);
    request.windows_inner_job = protected
        .tree()
        .guardian_token()
        .context("arm mpv guardian process tree")?;

    let writer = protected
        .child_mut()
        .stdin
        .take()
        .context("mpv guardian request pipe missing")?;
    let request_frame = encode_request(&request)?;
    // Publish the still-blocked guardian before either heartbeat owner sends the request. The
    // independent terminal watchdog can therefore kill long-lived startup and bounded probes with
    // no spawn-before-registration window. Long-lived Ready later upgrades the low word atomically.
    let guardian_pid = protected.id();
    let registration = super::lifetime::register_live_mpv(guardian_pid, guardian_pid)
        .context("register blocked mpv guardian")?;
    // Start before waiting for either Ready or a completed probe. The guardian begins its timeout
    // as soon as mpv exists, and a slow executable must not look like owner death.
    let lease_result = if long_lived {
        GuardianLease::new_runtime(writer, request_frame, registration)
    } else {
        GuardianLease::new_probe(writer, request_frame, registration)
    };
    let lease = lease_result?;
    let stdout = protected.child_mut().stdout.take();
    let (child_tree, child) = protected.into_parts();
    let pending = PendingGuardian {
        child_tree: Some(child_tree),
        child: Some(child),
        lease: Some(lease),
        stdout,
    };
    Ok(pending)
}

#[cfg(unix)]
unsafe extern "C" fn guardian_sigterm_handler(_signal: libc::c_int) {
    // AtomicBool/AtomicI32 are lock-free on supported Unix targets, and write(2) on a nonblocking
    // self-pipe is POSIX async-signal-safe, waking kqueue/poll without a check-before-wait race.
    GUARDIAN_TERMINATION_REQUESTED.store(true, Ordering::SeqCst);
    let wake_fd = GUARDIAN_WAKE_WRITE_FD.load(Ordering::Acquire);
    if wake_fd >= 0 {
        let byte = 1u8;
        // SAFETY: `wake_fd` is a process-lifetime nonblocking pipe write end installed before the
        // signal handler and never closed during supervision.
        let _ = unsafe { libc::write(wake_fd, (&byte as *const u8).cast(), 1) };
    }
}

#[cfg(unix)]
fn install_guardian_sigterm_handler() -> std::io::Result<()> {
    GUARDIAN_TERMINATION_REQUESTED.store(false, Ordering::SeqCst);
    if GUARDIAN_WAKE_WRITE_FD.load(Ordering::Acquire) < 0 {
        let mut fds = [-1 as libc::c_int; 2];
        // SAFETY: `fds` is a valid 2-element array for pipe(2). Both ends are marked CLOEXEC and
        // O_NONBLOCK before the signal handler is armed so children never inherit them.
        if unsafe { libc::pipe(fds.as_mut_ptr()) } == 0 {
            for fd in fds {
                set_nonblocking_fd(fd);
                // SAFETY: `fd` was just created by pipe(2).
                unsafe {
                    let flags = libc::fcntl(fd, libc::F_GETFD);
                    if flags >= 0 {
                        libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
                    }
                }
            }
            GUARDIAN_WAKE_READ_FD.store(fds[0], Ordering::Release);
            GUARDIAN_WAKE_WRITE_FD.store(fds[1], Ordering::Release);
        }
    }
    // SAFETY: the zeroed action is fully initialized below before registration. The callback has
    // C ABI and static lifetime, and its body is async-signal-safe.
    unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = guardian_sigterm_handler as *const () as usize;
        action.sa_flags = 0;
        if libc::sigemptyset(&mut action.sa_mask) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        if libc::sigaction(libc::SIGTERM, &action, std::ptr::null_mut()) != 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

#[cfg(unix)]
fn guardian_termination_requested() -> bool {
    GUARDIAN_TERMINATION_REQUESTED.load(Ordering::SeqCst)
}

#[cfg(not(unix))]
fn guardian_termination_requested() -> bool {
    false
}

fn ensure_guardian_may_spawn() -> Result<()> {
    if guardian_termination_requested() {
        bail!("mpv guardian termination was requested before spawn");
    }
    Ok(())
}

/// Hidden same-binary command entry. `main` must dispatch this before runtime, persistence, or TUI
/// initialization and exit with the returned status.
pub fn run_cli() -> i32 {
    #[cfg(unix)]
    if let Err(error) = install_guardian_sigterm_handler() {
        let _ = write_response(&GuardianResponse::Error {
            message: format!("install mpv guardian SIGTERM handler: {error}"),
        });
        return 1;
    }
    match run_guardian(std::io::stdin()) {
        Ok(code) => code,
        Err(error) => {
            let _ = write_response(&GuardianResponse::Error {
                message: error.to_string(),
            });
            1
        }
    }
}

#[cfg(unix)]
fn run_guardian(mut input: std::io::Stdin) -> Result<i32> {
    use std::os::fd::AsRawFd;

    let request = read_request(&mut input)?;
    // The request alone is not permission to spawn. The owner must have successfully installed
    // its runtime/probe heartbeat writer and deliver this explicit first pulse.
    read_startup_heartbeat(&mut input)?;
    ensure_guardian_may_spawn()?;

    let mut command = process::std_command(&request.program, ProcessProfile::Media);
    let mut guarded_args = request.args.clone();
    command.stdin(Stdio::null()).stderr(Stdio::null());

    let (mut mpv_lease, inherited_lease) = {
        let (guardian, inherited) =
            std::os::unix::net::UnixStream::pair().context("create mpv native IPC lease")?;
        let fd = inherited.as_raw_fd();
        process::inherit_fd_in_child(&mut command, fd);
        install_native_lease_arg(
            &mut guarded_args,
            &request.mode,
            format!("--input-ipc-client=fd://{fd}"),
        )?;
        (guardian, inherited)
    };
    process::configure_parent_death_signal(&mut command);
    command.args(&guarded_args);
    ensure_guardian_may_spawn()?;

    match request.mode {
        GuardianMode::LongLived => {
            command.stdout(Stdio::null());
            let child = command.spawn().context("spawn protected mpv")?;
            drop(inherited_lease);
            let mut child = ProtectedChild::new(child, ProcessProfile::Media);
            if guardian_termination_requested() {
                child
                    .terminate_and_wait()
                    .context("reap mpv after pre-spawn guardian termination request")?;
                return Ok(0);
            }
            write_response(&GuardianResponse::Ready {
                mpv_pid: child.id(),
            })?;
            let result =
                supervise_unix_event_driven(&mut child, &mut input, &mut mpv_lease, None, None);
            let _ = mpv_lease.shutdown(std::net::Shutdown::Both);
            debug_assert!(child.is_reaped());
            finish_guardian(result, request.windows_inner_job)
        }
        GuardianMode::Probe {
            timeout_ms,
            stdout_max,
        } => {
            command.stdout(Stdio::piped());
            let child = command.spawn().context("spawn protected mpv probe")?;
            drop(inherited_lease);
            let mut child = ProtectedChild::new(child, ProcessProfile::Media);
            if guardian_termination_requested() {
                child
                    .terminate_and_wait()
                    .context("reap mpv probe after pre-spawn guardian termination request")?;
                return Ok(0);
            }
            let mut probe_stdout = child
                .take_stdout()
                .context("mpv probe output pipe missing")?;
            let mut stdout_bytes = Vec::new();
            let timeout = Duration::from_millis(timeout_ms).min(MAX_PROBE_TIMEOUT);
            let result = supervise_unix_event_driven(
                &mut child,
                &mut input,
                &mut mpv_lease,
                Some(timeout),
                Some((&mut probe_stdout, &mut stdout_bytes, stdout_max)),
            );
            if stdout_bytes.len() > stdout_max {
                bail!("mpv probe output exceeded its bound");
            }
            let (exited, success) = match result? {
                Some(success) => (true, success),
                None => (false, false),
            };
            let _ = mpv_lease.shutdown(std::net::Shutdown::Both);
            debug_assert!(child.is_reaped());
            write_response(&GuardianResponse::Probe {
                exited,
                success,
                stdout: stdout_bytes,
            })?;
            Ok(0)
        }
    }
}

#[cfg(unix)]
fn set_nonblocking_fd(fd: std::os::fd::RawFd) {
    // SAFETY: `fd` is an open descriptor owned by the caller for the supervision loop.
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags >= 0 {
            libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
}

/// Single-threaded event-driven Unix guardian supervisor.
///
/// Multiplexes owner heartbeat stdin, mpv's native IPC lease drain, optional probe stdout, and
/// child exit (`pidfd_open`+`poll` on Linux, `kqueue` `EVFILT_PROC` on macOS) in one thread with
/// zero periodic polling — eliminating 20 Hz wakeups and 2–3 auxiliary OS threads per guardian.
#[cfg(unix)]
fn supervise_unix_event_driven(
    child: &mut ProtectedChild,
    owner_stdin: &mut std::io::Stdin,
    mpv_lease: &mut std::os::unix::net::UnixStream,
    timeout: Option<Duration>,
    mut probe_stdout: Option<(&mut std::process::ChildStdout, &mut Vec<u8>, usize)>,
) -> Result<Option<bool>> {
    let result = supervise_unix_event_driven_inner(
        child,
        owner_stdin,
        mpv_lease,
        timeout,
        &mut probe_stdout,
    );
    match result {
        Ok(res) => {
            debug_assert!(child.is_reaped());
            Ok(res)
        }
        Err(error) => {
            if !child.is_reaped()
                && let Err(cleanup_error) = child.terminate_and_wait()
            {
                return Err(anyhow::anyhow!(
                    "{error:#}; protected mpv cleanup also failed: {cleanup_error}"
                ));
            }
            Err(error)
        }
    }
}

#[cfg(unix)]
fn supervise_unix_event_driven_inner(
    child: &mut ProtectedChild,
    owner_stdin: &mut std::io::Stdin,
    mpv_lease: &mut std::os::unix::net::UnixStream,
    timeout: Option<Duration>,
    probe_stdout: &mut Option<(&mut std::process::ChildStdout, &mut Vec<u8>, usize)>,
) -> Result<Option<bool>> {
    use std::os::fd::AsRawFd;

    let stdin_fd = owner_stdin.as_raw_fd();
    let lease_fd = mpv_lease.as_raw_fd();
    let wake_fd = GUARDIAN_WAKE_READ_FD.load(Ordering::Acquire);
    set_nonblocking_fd(stdin_fd);
    set_nonblocking_fd(lease_fd);
    let mut probe_fd = probe_stdout.as_ref().map(|(s, _, _)| s.as_raw_fd());
    if let Some(fd) = probe_fd {
        set_nonblocking_fd(fd);
    }

    #[cfg(target_os = "linux")]
    let pidfd: Option<std::os::fd::OwnedFd> = {
        use std::os::fd::FromRawFd;
        // SAFETY: `child.id()` is our direct unreaped child pid.
        let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, child.id() as libc::pid_t, 0u32) };
        if raw >= 0 {
            // SAFETY: `raw` is a fresh pidfd returned by `pidfd_open` and uniquely owned here.
            Some(unsafe { std::os::fd::OwnedFd::from_raw_fd(raw as libc::c_int) })
        } else {
            None
        }
    };

    #[cfg(target_os = "macos")]
    let kq: Option<std::os::fd::OwnedFd> = {
        use std::os::fd::FromRawFd;
        // SAFETY: `kqueue()` allocates a fresh descriptor closed on OwnedFd drop.
        let raw = unsafe { libc::kqueue() };
        if raw >= 0 {
            // SAFETY: `raw` is a newly created kqueue descriptor uniquely owned here.
            let owned = unsafe { std::os::fd::OwnedFd::from_raw_fd(raw) };
            let empty_ev = libc::kevent {
                ident: 0,
                filter: 0,
                flags: 0,
                fflags: 0,
                data: 0,
                udata: std::ptr::null_mut(),
            };
            let mut changes = [empty_ev; 5];
            changes[0] = libc::kevent {
                ident: child.id() as usize,
                filter: libc::EVFILT_PROC,
                flags: libc::EV_ADD | libc::EV_ONESHOT,
                fflags: libc::NOTE_EXIT,
                ..empty_ev
            };
            changes[1] = libc::kevent {
                ident: stdin_fd as usize,
                filter: libc::EVFILT_READ,
                flags: libc::EV_ADD,
                ..empty_ev
            };
            changes[2] = libc::kevent {
                ident: lease_fd as usize,
                filter: libc::EVFILT_READ,
                flags: libc::EV_ADD,
                ..empty_ev
            };
            let mut n = 3;
            if wake_fd >= 0 {
                changes[n as usize] = libc::kevent {
                    ident: wake_fd as usize,
                    filter: libc::EVFILT_READ,
                    flags: libc::EV_ADD,
                    ..empty_ev
                };
                n += 1;
            }
            if let Some(fd) = probe_fd {
                changes[n as usize] = libc::kevent {
                    ident: fd as usize,
                    filter: libc::EVFILT_READ,
                    flags: libc::EV_ADD,
                    ..empty_ev
                };
                n += 1;
            }
            // SAFETY: all fds and direct child pid are valid for this scope.
            let rc = unsafe {
                libc::kevent(
                    owned.as_raw_fd(),
                    changes.as_ptr(),
                    n,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null(),
                )
            };
            if rc >= 0 { Some(owned) } else { None }
        } else {
            None
        }
    };

    let started = Instant::now();
    let mut heartbeat = Instant::now();
    let mut lease_eof = false;
    let mut scratch = [0u8; 4096];

    enum ProbeDrain {
        Active,
        Eof,
        Overflow,
        ReadError(std::io::Error),
    }

    let drain_probe =
        |probe_stdout: &mut Option<(&mut std::process::ChildStdout, &mut Vec<u8>, usize)>,
         probe_fd: &mut Option<std::os::fd::RawFd>,
         scratch: &mut [u8; 4096]|
         -> ProbeDrain {
            let Some((reader, out, stdout_max)) = probe_stdout.as_mut() else {
                *probe_fd = None;
                return ProbeDrain::Eof;
            };
            let limit = stdout_max.saturating_add(1);
            for _ in 0..16 {
                match reader.read(scratch) {
                    Ok(0) => {
                        *probe_fd = None;
                        return ProbeDrain::Eof;
                    }
                    Ok(n) => {
                        let take = limit.saturating_sub(out.len()).min(n);
                        if take > 0 {
                            out.extend_from_slice(&scratch[..take]);
                        }
                        if out.len() > *stdout_max {
                            *probe_fd = None;
                            return ProbeDrain::Overflow;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        return ProbeDrain::Active;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => {
                        *probe_fd = None;
                        return ProbeDrain::ReadError(e);
                    }
                }
            }
            ProbeDrain::Active
        };

    #[cfg(target_os = "macos")]
    let remove_kq_read = |kq: &Option<std::os::fd::OwnedFd>, fd: std::os::fd::RawFd| {
        if let Some(kq_fd) = kq.as_ref() {
            let ev = libc::kevent {
                ident: fd as usize,
                filter: libc::EVFILT_READ,
                flags: libc::EV_DELETE,
                fflags: 0,
                data: 0,
                udata: std::ptr::null_mut(),
            };
            // SAFETY: `kq_fd` is valid and `EV_DELETE` safely detaches `fd`.
            let _ = unsafe {
                libc::kevent(
                    kq_fd.as_raw_fd(),
                    &ev,
                    1,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null(),
                )
            };
        }
    };

    loop {
        if guardian_termination_requested() {
            child
                .terminate_and_wait()
                .context("reap protected mpv after guardian SIGTERM request")?;
            return Ok(None);
        }

        // Drain owner heartbeat stdin non-blockingly.
        loop {
            let mut hbuf = [0u8; 64];
            match owner_stdin.read(&mut hbuf) {
                Ok(0) => {
                    child
                        .terminate_and_wait()
                        .context("reap protected mpv after owner lease closed")?;
                    return Ok(None);
                }
                Ok(_) => heartbeat = Instant::now(),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    child
                        .terminate_and_wait()
                        .context("reap protected mpv after owner lease error")?;
                    return Ok(None);
                }
            }
        }

        // Drain mpv native IPC lease socket so its send buffer never blocks mpv.
        if !lease_eof {
            loop {
                match mpv_lease.read(&mut scratch) {
                    Ok(0) => {
                        lease_eof = true;
                        #[cfg(target_os = "macos")]
                        remove_kq_read(&kq, lease_fd);
                        break;
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        lease_eof = true;
                        #[cfg(target_os = "macos")]
                        remove_kq_read(&kq, lease_fd);
                        break;
                    }
                }
            }
        }

        // Drain probe stdout non-blockingly if active (bounded per pass; fail fast on overflow).
        if let Some(prev_fd) = probe_fd {
            match drain_probe(probe_stdout, &mut probe_fd, &mut scratch) {
                ProbeDrain::Active => {}
                ProbeDrain::Eof => {
                    #[cfg(target_os = "macos")]
                    remove_kq_read(&kq, prev_fd);
                    #[cfg(not(target_os = "macos"))]
                    let _ = prev_fd;
                }
                ProbeDrain::Overflow => {
                    child
                        .terminate_and_wait()
                        .context("reap protected mpv after probe output overflow")?;
                    bail!("mpv probe output exceeded its bound");
                }
                ProbeDrain::ReadError(err) => {
                    child
                        .terminate_and_wait()
                        .context("reap protected mpv after probe stdout error")?;
                    return Err(err).context("read protected mpv probe output");
                }
            }
        }

        if let Some(success) = process::child_exit_without_reap(child.child())
            .context("poll protected mpv without reaping")?
        {
            let status = child.reap_exited().context("reap protected mpv")?;
            debug_assert_eq!(status.success(), success);
            // Allow a bounded final drain after reap so a normal pipe EOF completes, while an
            // escaped descendant keeping stdout open fails closed instead of returning partial output.
            if probe_fd.is_some() {
                let drain_deadline = Instant::now() + PROBE_OUTPUT_JOIN_TIMEOUT;
                loop {
                    match drain_probe(probe_stdout, &mut probe_fd, &mut scratch) {
                        ProbeDrain::Eof => break,
                        ProbeDrain::Overflow => bail!("mpv probe output exceeded its bound"),
                        ProbeDrain::ReadError(err) => {
                            return Err(err).context("read protected mpv probe output");
                        }
                        ProbeDrain::Active => {
                            let Some(fd) = probe_fd else { break };
                            let rem = drain_deadline.saturating_duration_since(Instant::now());
                            if rem.is_zero() {
                                bail!(
                                    "mpv probe output remained open after the protected process tree exited"
                                );
                            }
                            let mut pfd = libc::pollfd {
                                fd,
                                events: libc::POLLIN,
                                revents: 0,
                            };
                            let wait_ms = rem.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
                            // SAFETY: `pfd.fd` is an open stdout pipe descriptor owned in this scope.
                            let _ = unsafe { libc::poll(&mut pfd, 1, wait_ms) };
                        }
                    }
                }
            }
            return Ok(Some(status.success()));
        }

        let now = Instant::now();
        if let Some(limit) = timeout
            && now.saturating_duration_since(started) >= limit
        {
            child
                .terminate_and_wait()
                .context("reap protected mpv after probe timeout")?;
            return Ok(None);
        }
        if now.saturating_duration_since(heartbeat) >= HEARTBEAT_TIMEOUT {
            child
                .terminate_and_wait()
                .context("reap protected mpv after owner heartbeat timeout")?;
            return Ok(None);
        }

        let mut wait_for =
            HEARTBEAT_TIMEOUT.saturating_sub(now.saturating_duration_since(heartbeat));
        if let Some(limit) = timeout {
            wait_for = wait_for.min(limit.saturating_sub(now.saturating_duration_since(started)));
        }

        #[cfg(target_os = "macos")]
        if let Some(kq_fd) = kq.as_ref() {
            let ts = libc::timespec {
                tv_sec: wait_for.as_secs() as libc::time_t,
                tv_nsec: wait_for.subsec_nanos() as libc::c_long,
            };
            let mut events = [libc::kevent {
                ident: 0,
                filter: 0,
                flags: 0,
                fflags: 0,
                data: 0,
                udata: std::ptr::null_mut(),
            }; 5];
            // SAFETY: valid kqueue fd, event buffer, and timespec.
            let _ = unsafe {
                libc::kevent(
                    kq_fd.as_raw_fd(),
                    std::ptr::null(),
                    0,
                    events.as_mut_ptr(),
                    5,
                    &ts,
                )
            };
            continue;
        }

        let mut fds = [libc::pollfd {
            fd: -1,
            events: libc::POLLIN,
            revents: 0,
        }; 5];
        let mut nfds = 0usize;
        fds[nfds].fd = stdin_fd;
        nfds += 1;
        if !lease_eof {
            fds[nfds].fd = lease_fd;
            nfds += 1;
        }
        if wake_fd >= 0 {
            fds[nfds].fd = wake_fd;
            nfds += 1;
        }
        if let Some(fd) = probe_fd {
            fds[nfds].fd = fd;
            nfds += 1;
        }
        #[cfg(target_os = "linux")]
        let has_pidfd = if let Some(pfd) = pidfd.as_ref() {
            fds[nfds].fd = pfd.as_raw_fd();
            nfds += 1;
            true
        } else {
            false
        };
        #[cfg(not(target_os = "linux"))]
        let has_pidfd = false;

        if !has_pidfd {
            wait_for = wait_for.min(Duration::from_millis(50));
        }
        let wait_ms = wait_for.as_millis().clamp(1, i32::MAX as u128) as libc::c_int;
        // SAFETY: `fds[..nfds]` contains valid open descriptors owned for this call.
        let _ = unsafe { libc::poll(fds.as_mut_ptr(), nfds as libc::nfds_t, wait_ms) };
    }
}

#[cfg(not(unix))]
fn run_guardian(mut input: std::io::Stdin) -> Result<i32> {
    let request = read_request(&mut input)?;
    // The request alone is not permission to spawn. The owner must have successfully installed
    // its runtime/probe heartbeat writer and deliver this explicit first pulse.
    read_startup_heartbeat(&mut input)?;
    let (lease_tx, lease_rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("ytt-mpv-owner-lease".to_owned())
        .spawn(move || read_owner_lease(input, lease_tx))
        .context("start mpv owner-lease reader")?;
    ensure_guardian_may_spawn()?;

    let mut command = process::std_command(&request.program, ProcessProfile::Media);
    command.stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    if request.detached {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        command.creation_flags(DETACHED_PROCESS);
    }

    command.args(&request.args);
    ensure_guardian_may_spawn()?;

    match request.mode {
        GuardianMode::LongLived => {
            command.stdout(Stdio::null());
            let child = command.spawn().context("spawn protected mpv")?;
            let mut child = ProtectedChild::new(child, ProcessProfile::Media);
            if guardian_termination_requested() {
                child
                    .terminate_and_wait()
                    .context("reap mpv after pre-spawn guardian termination request")?;
                return Ok(0);
            }
            write_response(&GuardianResponse::Ready {
                mpv_pid: child.id(),
            })?;
            let result = supervise(&mut child, &lease_rx, None);
            debug_assert!(child.is_reaped());
            finish_guardian(result, request.windows_inner_job)
        }
        GuardianMode::Probe {
            timeout_ms,
            stdout_max,
        } => {
            command.stdout(Stdio::piped());
            let child = command.spawn().context("spawn protected mpv probe")?;
            let mut child = ProtectedChild::new(child, ProcessProfile::Media);
            if guardian_termination_requested() {
                child
                    .terminate_and_wait()
                    .context("reap mpv probe after pre-spawn guardian termination request")?;
                return Ok(0);
            }
            let stdout = child
                .take_stdout()
                .context("mpv probe output pipe missing")?;
            let output = std::thread::Builder::new()
                .name("ytt-mpv-probe-output".to_owned())
                .spawn(move || {
                    let mut bytes = Vec::new();
                    stdout
                        .take((stdout_max.saturating_add(1)) as u64)
                        .read_to_end(&mut bytes)
                        .map(|_| bytes)
                })
                .context("start protected mpv probe output reader")?;
            let timeout = Duration::from_millis(timeout_ms).min(MAX_PROBE_TIMEOUT);
            let result = supervise(&mut child, &lease_rx, Some(timeout));
            let stdout = join_probe_output(output)?;
            if stdout.len() > stdout_max {
                bail!("mpv probe output exceeded its bound");
            }
            let (exited, success) = match result? {
                Some(success) => (true, success),
                None => (false, false),
            };
            debug_assert!(child.is_reaped());
            write_response(&GuardianResponse::Probe {
                exited,
                success,
                stdout,
            })?;
            Ok(0)
        }
    }
}

#[cfg(not(unix))]
fn read_owner_lease(mut input: std::io::Stdin, events: mpsc::Sender<LeaseEvent>) {
    let mut buf = [0u8; 64];
    loop {
        match input.read(&mut buf) {
            Ok(0) | Err(_) => {
                let _ = events.send(LeaseEvent::Closed);
                return;
            }
            Ok(_) => {
                if events.send(LeaseEvent::Heartbeat).is_err() {
                    return;
                }
            }
        }
    }
}

#[cfg(any(not(unix), test))]
fn supervise(
    child: &mut ProtectedChild,
    lease: &Receiver<LeaseEvent>,
    timeout: Option<Duration>,
) -> Result<Option<bool>> {
    supervise_with_termination(child, lease, timeout, guardian_termination_requested)
}

#[cfg(any(not(unix), test))]
fn supervise_with_termination(
    child: &mut ProtectedChild,
    lease: &Receiver<LeaseEvent>,
    timeout: Option<Duration>,
    termination_requested: impl Fn() -> bool,
) -> Result<Option<bool>> {
    let result = supervise_inner(child, lease, timeout, termination_requested);
    match result {
        Ok(result) => {
            debug_assert!(child.is_reaped());
            Ok(result)
        }
        Err(error) => {
            if !child.is_reaped()
                && let Err(cleanup_error) = child.terminate_and_wait()
            {
                return Err(anyhow::anyhow!(
                    "{error:#}; protected mpv cleanup also failed: {cleanup_error}"
                ));
            }
            Err(error)
        }
    }
}

#[cfg(any(not(unix), test))]
fn supervise_inner(
    child: &mut ProtectedChild,
    lease: &Receiver<LeaseEvent>,
    timeout: Option<Duration>,
    termination_requested: impl Fn() -> bool,
) -> Result<Option<bool>> {
    let started = Instant::now();
    let mut heartbeat = Instant::now();
    loop {
        if termination_requested() {
            child
                .terminate_and_wait()
                .context("reap protected mpv after guardian SIGTERM request")?;
            return Ok(None);
        }
        #[cfg(any(unix, windows))]
        if let Some(success) = process::child_exit_without_reap(child.child())
            .context("poll protected mpv without reaping")?
        {
            // Kill any remaining member while the direct child is still an unreaped group leader,
            // then reap it here. Leaving the zombie for PID 1 is not safe in minimal containers
            // whose init process does not reliably reap adopted children. The owner registry sends
            // only cooperative SIGTERM to the still-owned guardian, never to this mpv pid.
            let status = child.reap_exited().context("reap protected mpv")?;
            debug_assert_eq!(status.success(), success);
            return Ok(Some(status.success()));
        }
        if timeout.is_some_and(|limit| started.elapsed() >= limit) {
            child
                .terminate_and_wait()
                .context("reap protected mpv after probe timeout")?;
            return Ok(None);
        }
        if heartbeat.elapsed() >= HEARTBEAT_TIMEOUT {
            child
                .terminate_and_wait()
                .context("reap protected mpv after owner heartbeat timeout")?;
            return Ok(None);
        }
        match lease.recv_timeout(CHILD_POLL) {
            Ok(LeaseEvent::Heartbeat) => heartbeat = Instant::now(),
            Ok(LeaseEvent::Closed) | Err(RecvTimeoutError::Disconnected) => {
                child
                    .terminate_and_wait()
                    .context("reap protected mpv after owner lease closed")?;
                return Ok(None);
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn finish_guardian(result: Result<Option<bool>>, windows_inner_job: Option<u64>) -> Result<i32> {
    if let Err(error) = result {
        #[cfg(windows)]
        if let Some(job) = windows_inner_job {
            // This normally terminates the guardian itself and never returns. If Windows rejects
            // it, the process-tree kill already ran and returning closes the last inner handle.
            let _ = process::terminate_inherited_job(job);
        }
        #[cfg(not(windows))]
        let _ = windows_inner_job;
        return Err(error);
    }
    Ok(0)
}

#[cfg(not(unix))]
fn join_probe_output(output: std::thread::JoinHandle<std::io::Result<Vec<u8>>>) -> Result<Vec<u8>> {
    let deadline = Instant::now() + PROBE_OUTPUT_JOIN_TIMEOUT;
    while !output.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    if !output.is_finished() {
        // A descendant that escaped its process group may retain stdout indefinitely. Detaching
        // the reader is bounded here: this guardian process is about to exit, which tears the
        // thread and its descriptor down even if the escaped writer never closes its copy.
        drop(output);
        bail!("mpv probe output remained open after the protected process tree exited");
    }
    output
        .join()
        .map_err(|_| anyhow::anyhow!("mpv probe output reader panicked"))?
        .context("read protected mpv probe output")
}

pub(crate) fn wait_for_guardian_exit_without_reap(
    child: &Child,
    timeout: Duration,
) -> std::io::Result<Option<bool>> {
    let deadline = Instant::now() + timeout;
    let mut delay = Duration::from_millis(1);
    loop {
        match process::child_exit_without_reap(child)? {
            Some(clean) => return Ok(Some(clean)),
            None if Instant::now() < deadline => {
                std::thread::sleep(delay);
                delay = (delay * 2).min(Duration::from_millis(5));
            }
            None => return Ok(None),
        }
    }
}

/// Unix owner teardown never kills or abandons the guardian: close heartbeat, request cooperative
/// SIGTERM if needed, then wait until the guardian has terminated and reaped mpv. An
/// uninterruptible kernel wait intentionally keeps ytt alive as the guardian's parent rather than
/// delegating either process to an unreliable container PID 1.
#[cfg(unix)]
pub(crate) fn shutdown_and_reap_guardian(
    mut child: Child,
    child_tree: &mut ChildTreeGuard,
    lease: &mut GuardianLease,
) -> Option<std::process::ExitStatus> {
    lease.request_shutdown();
    if let Ok(Some(clean)) = wait_for_guardian_exit_without_reap(&child, Duration::from_millis(500))
    {
        lease.disarm_after_guardian_exit(clean);
        // The guardian pid/process object is still retained, so this cannot target a reused group.
        child_tree.terminate();
        return child.wait().ok();
    }

    let Ok(pid) = libc::pid_t::try_from(child.id()) else {
        lease.disarm_before_unobserved_wait();
        child_tree.release_without_termination();
        return child.wait().ok();
    };
    process::request_process_termination(pid);
    loop {
        match process::child_exit_without_reap(&child) {
            Ok(Some(clean)) => {
                lease.disarm_after_guardian_exit(clean);
                child_tree.terminate();
                return child.wait().ok();
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => {
                tracing::warn!(%error, pid = child.id(), "non-reaping guardian wait failed");
                // Remove every raw pid/group hook before wait releases the process object. The
                // cooperative request and closed heartbeat are already delivered, and this
                // synchronous wait keeps the guardian available to reap mpv for as long as needed.
                lease.disarm_before_unobserved_wait();
                child_tree.release_without_termination();
                return child.wait().ok();
            }
        }
    }
}

/// Windows keeps the bounded hard fallback: the parent-only outer and guardian-only inner Jobs
/// preserve whole-tree ownership even if the guardian itself must be terminated.
#[cfg(windows)]
pub(crate) fn shutdown_and_reap_guardian(
    mut child: Child,
    child_tree: &mut ChildTreeGuard,
    lease: &mut GuardianLease,
) -> Option<std::process::ExitStatus> {
    lease.request_shutdown();
    if let Ok(Some(clean)) = wait_for_guardian_exit_without_reap(&child, Duration::from_millis(500))
    {
        lease.disarm_after_guardian_exit(clean);
        child_tree.terminate();
        return child.wait().ok();
    }

    lease.hard_kill_preserving_disk();
    child_tree.terminate();
    let _ = child.kill();
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        match process::child_exit_without_reap(&child) {
            Ok(Some(_)) => return child.wait().ok(),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Ok(None) | Err(_) => break,
        }
    }

    let pid = child.id();
    tracing::warn!(pid, "mpv guardian exceeded its hard reap deadline");
    let reaper_child = Arc::new(std::sync::Mutex::new(Some(child)));
    let thread_child = Arc::clone(&reaper_child);
    if let Err(error) = std::thread::Builder::new()
        .name("ytt-mpv-guardian-reaper".to_owned())
        .spawn(move || {
            let mut child = thread_child
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some(child) = child.as_mut()
                && let Err(error) = child.wait()
            {
                tracing::warn!(%error, pid, "background mpv guardian reap failed");
            }
        })
    {
        // Thread creation can fail under resource exhaustion. Recover ownership from the closure
        // container and reap synchronously instead of dropping `Child` and leaving a zombie behind.
        tracing::warn!(%error, pid, "failed to start mpv guardian background reaper");
        let mut child = reaper_child
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(child) = child.as_mut()
            && let Err(error) = child.wait()
        {
            tracing::warn!(%error, pid, "synchronous mpv guardian reap failed");
        }
    }
    None
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn shutdown_and_reap_guardian(
    mut child: Child,
    child_tree: &mut ChildTreeGuard,
    lease: &mut GuardianLease,
) -> Option<std::process::ExitStatus> {
    lease.request_shutdown();
    child_tree.terminate();
    child.wait().ok()
}

#[cfg(test)]
mod tests;
