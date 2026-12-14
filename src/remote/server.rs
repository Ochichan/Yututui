use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[cfg(target_os = "linux")]
use std::os::unix::fs::OpenOptionsExt;
#[cfg(unix)]
use std::os::unix::fs::{FileTypeExt, MetadataExt};

use interprocess::local_socket::tokio::Listener;
use interprocess::local_socket::tokio::Stream;
use interprocess::local_socket::tokio::prelude::*;
use interprocess::local_socket::{GenericFilePath, ListenerOptions};
#[cfg(test)]
use tokio::io::BufReader;
use tokio::sync::oneshot;
use tokio::task::{JoinError, JoinSet};
use tokio::time::timeout;

use super::WireSettlement;
use super::endpoint;
#[cfg(all(test, unix))]
use super::proto::PROTOCOL_VERSION_V7;
use super::proto::{
    HelloRequest, HostTerminalHint, InstanceFile, InstanceMode, PROTOCOL_VERSION,
    RETAINED_REQUEST_OUTCOMES_CAPABILITY, RemoteCommand, RemoteRequest, RemoteResponse, Topic,
};
use super::sessions::{RemoteSessionHub, RemoteSessionRef, SessionTuning, run_session};

mod endpoint_lease;
mod one_shot;

use endpoint_lease::EndpointLease;
use one_shot::{
    TrackedRemoteResponse, build_tracked_response, write_response, write_tracked_response,
};
#[cfg(all(test, unix))]
use one_shot::{build_response, write_response_to};

const PROBE_TIMEOUT: Duration = Duration::from_millis(300);
const READ_TIMEOUT: Duration = Duration::from_millis(500);
const MAX_REQUEST_BYTES: usize = 4 * 1024;
/// Caps pre-handshake connections; slots release on one-shot reply or session handoff.
const PREHANDSHAKE_MAX: usize = 32;
/// Smaller cap for the first line (`RemoteRequest` or `HelloRequest`); later session frames use 256 KiB.
const PREHANDSHAKE_MAX_LINE: usize = 32 * 1024;
const MAX_CONSECUTIVE_ACCEPT_ERRORS: u32 = 16;

pub enum BindOutcome {
    AlreadyRunning,
    Bound(Box<RemoteServer>),
    Unavailable,
}

pub enum RemoteEvent {
    Command(RemoteCommand, RemoteReply),
    SessionCommand {
        command: RemoteCommand,
        origin: super::RemoteSessionScope,
        reply: RemoteReply,
    },
    SessionSubscribe {
        session: RemoteSessionRef,
        frame_id: u64,
        page_id: Option<String>,
        topics: Vec<Topic>,
        settlement: WireSettlement,
    },
}

/// Session replies enqueue synchronously inside `send()`, ordering `Reply` before same-turn pushes.
pub struct RemoteReply(RemoteReplyInner);

enum RemoteReplyInner {
    OneShot(oneshot::Sender<RemoteResponse>),
    Direct(Box<dyn FnOnce(RemoteResponse) -> bool + Send>),
}

impl RemoteReply {
    pub fn send(self, response: RemoteResponse) -> bool {
        match self.0 {
            RemoteReplyInner::OneShot(reply) => reply.send(response).is_ok(),
            RemoteReplyInner::Direct(reply) => reply(response),
        }
    }

    pub(crate) fn direct(reply: impl FnOnce(RemoteResponse) -> bool + Send + 'static) -> Self {
        Self(RemoteReplyInner::Direct(Box::new(reply)))
    }
}

impl From<oneshot::Sender<RemoteResponse>> for RemoteReply {
    fn from(reply: oneshot::Sender<RemoteResponse>) -> Self {
        Self(RemoteReplyInner::OneShot(reply))
    }
}

pub(crate) type EventSink = Arc<dyn Fn(RemoteEvent) -> bool + Send + Sync>;

pub struct RemoteServer {
    listener: Option<Listener>,
    token: Arc<str>,
    endpoint: String,
    owns_instance_file: bool,
    mode: InstanceMode,
    capabilities: Vec<String>,
    host_terminal: Option<HostTerminalHint>,
}

impl RemoteServer {
    pub fn with_instance_metadata(mut self, mode: InstanceMode, capabilities: Vec<String>) -> Self {
        self.mode = mode;
        self.capabilities = capabilities;
        self
    }

    pub fn with_host_terminal(mut self, hint: HostTerminalHint) -> Self {
        self.host_terminal = Some(hint);
        self
    }

    /// Spawn accept loop before publishing descriptor so clients never see an unserviced endpoint.
    pub fn start<F>(mut self, emit: F) -> (InstanceGuard, Arc<RemoteSessionHub>)
    where
        F: Fn(RemoteEvent) -> bool + Send + Sync + 'static,
    {
        #[cfg(unix)]
        let socket_identity = match socket_file_identity(&self.endpoint) {
            Ok(identity) => Some(identity),
            Err(error) => {
                tracing::warn!(%error, "remote: could not capture bound socket identity");
                None
            }
        };
        let listener = self
            .listener
            .take()
            .expect("a remote server can only be started once");
        let endpoint = std::mem::take(&mut self.endpoint);
        let hub = Arc::new(RemoteSessionHub::new(
            self.mode,
            self.capabilities.clone(),
            SessionTuning::default(),
        ));
        let endpoint_lease = Arc::new(EndpointLease::new(
            endpoint,
            #[cfg(unix)]
            socket_identity,
        ));
        let serve_task = spawn_accept_owner(
            listener,
            Arc::clone(&self.token),
            Arc::new(emit),
            Arc::clone(&hub),
            Arc::clone(&endpoint_lease),
        );
        let advertisement = self.owns_instance_file.then(|| InstanceFile {
            app_pid: std::process::id(),
            endpoint: endpoint_lease.socket().to_string(),
            token: self.token.to_string(),
            created_unix: now_unix(),
            mode: self.mode,
            protocol_version: PROTOCOL_VERSION,
            capabilities: self.capabilities.clone(),
            host_terminal: self.host_terminal.clone(),
        });
        endpoint_lease.publish_instance(advertisement);
        (
            InstanceGuard {
                endpoint_lease,
                hub: Arc::clone(&hub),
                serve_task: Some(serve_task),
            },
            hub,
        )
    }
}

impl Drop for RemoteServer {
    fn drop(&mut self) {
        let Some(listener) = self.listener.take() else {
            return;
        };
        #[cfg(unix)]
        let identity = socket_file_identity(&self.endpoint).ok();
        // Close listener before unlinking its socket.
        drop(listener);
        #[cfg(unix)]
        if let Err(error) = remove_socket_file_if_matches(&self.endpoint, identity.as_ref()) {
            tracing::warn!(%error, "remote: failed to release unstarted socket endpoint");
        }
    }
}

struct PublishedInstance {
    path: PathBuf,
    identity: InstanceFile,
}

#[cfg(unix)]
#[derive(Debug)]
struct SocketFileIdentity {
    device: u64,
    inode: u64,
    change_seconds: i64,
    change_nanoseconds: i64,
    // Keep old inode allocated until cleanup finishes to prevent immediate Linux inode reuse.
    #[cfg(target_os = "linux")]
    _generation_guard: std::fs::File,
}

#[cfg(unix)]
impl PartialEq for SocketFileIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.device == other.device
            && self.inode == other.inode
            && self.change_seconds == other.change_seconds
            && self.change_nanoseconds == other.change_nanoseconds
    }
}

#[cfg(unix)]
impl Eq for SocketFileIdentity {}

#[cfg(unix)]
fn socket_file_identity(path: &str) -> io::Result<SocketFileIdentity> {
    #[cfg(target_os = "linux")]
    let (metadata, generation_guard) = {
        let generation_guard = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path)?;
        let metadata = generation_guard.metadata()?;
        (metadata, generation_guard)
    };
    #[cfg(not(target_os = "linux"))]
    let metadata = std::fs::symlink_metadata(path)?;
    if !metadata.file_type().is_socket() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "remote endpoint is not a socket",
        ));
    }
    Ok(SocketFileIdentity {
        device: metadata.dev(),
        inode: metadata.ino(),
        // Include ctime alongside dev/ino to prevent ABA collisions on reused Linux socket inodes.
        change_seconds: metadata.ctime(),
        change_nanoseconds: metadata.ctime_nsec(),
        #[cfg(target_os = "linux")]
        _generation_guard: generation_guard,
    })
}

#[cfg(unix)]
fn remove_socket_file_if_matches(
    path: &str,
    expected: Option<&SocketFileIdentity>,
) -> io::Result<bool> {
    let Some(expected) = expected else {
        return Ok(false);
    };
    let current = match socket_file_identity(path) {
        Ok(current) => current,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    if &current != expected {
        return Ok(false);
    }
    match std::fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

pub struct InstanceGuard {
    endpoint_lease: Arc<EndpointLease>,
    hub: Arc<RemoteSessionHub>,
    serve_task: Option<tokio::task::JoinHandle<()>>,
}

impl InstanceGuard {
    pub fn quiesce_owner_admission(&self) {
        self.hub.quiesce_owner_admission();
    }

    /// Unlink descriptor and socket while the listener owns the path so a successor cannot be deleted.
    pub fn release_endpoint(&mut self) {
        self.endpoint_lease.release();
    }

    pub fn accept_owner_failed(&self) -> bool {
        self.endpoint_lease.accept_owner_failed()
    }

    pub async fn shutdown(&mut self) {
        self.release_endpoint();
        self.hub.shutdown_all();
        let result = match self.serve_task.as_mut() {
            Some(serve_task) => serve_task.await,
            None => return,
        };
        // Retain handle across await so future cancellation still aborts the accept task in `Drop`.
        self.serve_task.take();
        match result {
            Ok(()) => {}
            Err(error) if error.is_cancelled() => {}
            Err(error) => tracing::warn!(%error, "remote: accept owner failed during shutdown"),
        }
    }
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        self.release_endpoint();
        self.hub.shutdown_all();
        if let Some(serve_task) = self.serve_task.take() {
            serve_task.abort();
        }
    }
}

async fn probe_alive(endpoint_name: &str) -> bool {
    let Ok(name) = endpoint_name.to_fs_name::<GenericFilePath>() else {
        return false;
    };
    matches!(
        timeout(PROBE_TIMEOUT, Stream::connect(name)).await,
        Ok(Ok(_))
    )
}

/// Disable `interprocess` reclaim-on-drop so `InstanceGuard` is the sole unlinker.
fn bind(endpoint_name: &str) -> io::Result<Listener> {
    let name = endpoint_name.to_fs_name::<GenericFilePath>()?;
    ListenerOptions::new()
        .name(name)
        .reclaim_name(false)
        .create_tokio()
}

pub async fn bind_or_detect(new_instance: bool) -> BindOutcome {
    if new_instance {
        let ep = match endpoint::alt_socket_endpoint(std::process::id()) {
            Ok(ep) => ep,
            Err(e) => {
                tracing::warn!(error = %e, "remote: could not resolve runtime dir; no remote control");
                return BindOutcome::Unavailable;
            }
        };
        #[cfg(unix)]
        let _ = std::fs::remove_file(&ep);
        return match bind(&ep) {
            Ok(listener) => BindOutcome::Bound(Box::new(RemoteServer {
                listener: Some(listener),
                token: Arc::from(""),
                endpoint: ep,
                owns_instance_file: false,
                mode: InstanceMode::StandaloneTui,
                capabilities: secondary_capabilities(),
                host_terminal: None,
            })),
            Err(e) => {
                tracing::warn!(error = %e, "remote: secondary instance could not bind; no remote control");
                BindOutcome::Unavailable
            }
        };
    }

    let ep = match endpoint::socket_endpoint() {
        Ok(ep) => ep,
        Err(e) => {
            tracing::warn!(error = %e, "remote: could not resolve runtime dir; no remote control");
            return BindOutcome::Unavailable;
        }
    };
    if probe_alive(&ep).await {
        return BindOutcome::AlreadyRunning;
    }
    let legacy_ep = endpoint::legacy_primary_endpoint_for_probe();
    if legacy_ep != ep && probe_alive(&legacy_ep).await {
        return BindOutcome::AlreadyRunning;
    }
    #[cfg(unix)]
    let _ = std::fs::remove_file(&ep);

    let listener = match bind(&ep) {
        Ok(l) => l,
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
            // Lost bind race: re-probe before unlinking so we never displace a live server.
            if probe_alive(&ep).await {
                return BindOutcome::AlreadyRunning;
            }
            #[cfg(unix)]
            let _ = std::fs::remove_file(&ep);
            match bind(&ep) {
                Ok(l) => l,
                Err(e) => {
                    tracing::warn!(error = %e, "remote: could not bind control socket; no remote control");
                    return BindOutcome::Unavailable;
                }
            }
        }
        Err(e) => {
            tracing::warn!(error = %e, "remote: could not bind control socket; no remote control");
            return BindOutcome::Unavailable;
        }
    };

    // Descriptor publication is deferred to `RemoteServer::start` after the accept loop spawns.
    let token = match endpoint::gen_token() {
        Ok(token) => token,
        Err(e) => {
            tracing::warn!(error = %e, "remote: could not generate control token; no remote control");
            return BindOutcome::Unavailable;
        }
    };
    BindOutcome::Bound(Box::new(RemoteServer {
        listener: Some(listener),
        token: Arc::from(token.as_str()),
        endpoint: ep,
        owns_instance_file: true,
        mode: InstanceMode::StandaloneTui,
        capabilities: default_capabilities(),
        host_terminal: None,
    }))
}

pub async fn await_primary_release(deadline: Duration) -> bool {
    let Ok(ep) = endpoint::socket_endpoint() else {
        return false;
    };
    let legacy_ep = endpoint::legacy_primary_endpoint_for_probe();
    let end = tokio::time::Instant::now() + deadline;
    loop {
        let live = probe_alive(&ep).await || (legacy_ep != ep && probe_alive(&legacy_ep).await);
        if !live {
            return true;
        }
        if tokio::time::Instant::now() >= end {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

fn default_capabilities() -> Vec<String> {
    vec![
        "remote-control".to_string(),
        "status".to_string(),
        "queue-control".to_string(),
        super::PERSONAL_EXPORT_CAPABILITY.to_string(),
        super::PERSONAL_STATE_V2_CAPABILITY.to_string(),
        super::WEB_DAV_SYNC_CAPABILITY.to_string(),
        super::OPEN_SUBSONIC_CAPABILITY.to_string(),
        super::CHAPTER_JUMP_CAPABILITY.to_string(),
        super::AB_LOOP_CAPABILITY.to_string(),
        super::LONG_FORM_SEEK_OPTIMIZATION_CAPABILITY.to_string(),
        RETAINED_REQUEST_OUTCOMES_CAPABILITY.to_string(),
        "events-v8".to_string(),
    ]
}

fn secondary_capabilities() -> Vec<String> {
    default_capabilities()
        .into_iter()
        .filter(|capability| {
            capability != super::WEB_DAV_SYNC_CAPABILITY
                && capability != super::OPEN_SUBSONIC_CAPABILITY
        })
        .collect()
}

#[cfg(test)]
#[test]
fn every_owner_kind_advertises_chapter_jump() {
    assert!(default_capabilities().contains(&super::CHAPTER_JUMP_CAPABILITY.to_string()));
    assert!(secondary_capabilities().contains(&super::CHAPTER_JUMP_CAPABILITY.to_string()));
    assert!(
        default_capabilities().contains(&super::LONG_FORM_SEEK_OPTIMIZATION_CAPABILITY.to_string())
    );
    assert!(
        secondary_capabilities()
            .contains(&super::LONG_FORM_SEEK_OPTIMIZATION_CAPABILITY.to_string())
    );
}

fn now_unix() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AcceptLoopExit {
    Quiesced,
    Shutdown,
    RepeatedErrors,
}

#[derive(Clone, Copy)]
enum AcceptFaults {
    None,
    #[cfg(all(test, unix))]
    FailNext(u32),
}

impl AcceptFaults {
    fn next_error(&mut self) -> Option<io::Error> {
        #[cfg(all(test, unix))]
        if let Self::FailNext(remaining) = self
            && *remaining > 0
        {
            *remaining -= 1;
            return Some(io::Error::other("injected accept failure"));
        }
        None
    }
}

fn spawn_accept_owner(
    listener: Listener,
    token: Arc<str>,
    emit: EventSink,
    hub: Arc<RemoteSessionHub>,
    endpoint_lease: Arc<EndpointLease>,
) -> tokio::task::JoinHandle<()> {
    spawn_accept_owner_with_faults(
        listener,
        token,
        emit,
        hub,
        endpoint_lease,
        AcceptFaults::None,
    )
}

fn spawn_accept_owner_with_faults(
    listener: Listener,
    token: Arc<str>,
    emit: EventSink,
    hub: Arc<RemoteSessionHub>,
    endpoint_lease: Arc<EndpointLease>,
    faults: AcceptFaults,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if serve_loop(&listener, token, emit, hub, faults).await == AcceptLoopExit::RepeatedErrors {
            endpoint_lease.mark_accept_owner_failed();
        }
    })
}

#[cfg(test)]
pub(crate) async fn serve(
    listener: Listener,
    token: Arc<str>,
    emit: EventSink,
    hub: Arc<RemoteSessionHub>,
) {
    let _ = serve_loop(&listener, token, emit, hub, AcceptFaults::None).await;
}

async fn serve_loop(
    listener: &Listener,
    token: Arc<str>,
    emit: EventSink,
    hub: Arc<RemoteSessionHub>,
    mut faults: AcceptFaults,
) -> AcceptLoopExit {
    // Bail after consecutive accept errors to avoid spinning a wedged listener.
    let mut errors: u32 = 0;
    let gate = Arc::new(tokio::sync::Semaphore::new(PREHANDSHAKE_MAX));
    let mut connections = JoinSet::new();
    let exit = loop {
        reap_connection_tasks(&mut connections);
        let accepted = if let Some(error) = faults.next_error() {
            Err(error)
        } else {
            tokio::select! {
                biased;
                _ = hub.wait_for_shutdown() => break AcceptLoopExit::Shutdown,
                _ = hub.wait_for_owner_quiesce() => break AcceptLoopExit::Quiesced,
                accepted = listener.accept() => accepted,
            }
        };
        let conn = match accepted {
            Ok(c) => {
                errors = 0;
                c
            }
            Err(e) => {
                errors += 1;
                tracing::warn!(error = %e, errors, "remote: accept failed");
                if errors >= MAX_CONSECUTIVE_ACCEPT_ERRORS {
                    tracing::warn!("remote: too many accept failures; stopping the control server");
                    break AcceptLoopExit::RepeatedErrors;
                }
                continue;
            }
        };
        let Ok(permit) = Arc::clone(&gate).try_acquire_owned() else {
            tracing::debug!("remote: pre-handshake connection cap reached; dropping connection");
            drop(conn);
            continue;
        };
        let emit = emit.clone();
        let token = token.clone();
        let connection_hub = Arc::clone(&hub);
        // Linearize task spawn against the hub shutdown latch so no task escapes the JoinSet.
        if hub
            .run_if_owner_admission_open(|| {
                connections.spawn(async move {
                    if let Err(e) = handle_conn(conn, &token, emit, connection_hub, permit).await {
                        tracing::debug!(error = %e, "remote: connection ended with error");
                    }
                });
            })
            .is_none()
        {
            break AcceptLoopExit::Quiesced;
        }
    };
    // Quiesce keeps accepted writers alive until wire settlement; listener failure shuts down immediately.
    match exit {
        AcceptLoopExit::Quiesced => hub.wait_for_shutdown().await,
        AcceptLoopExit::RepeatedErrors => hub.shutdown_all(),
        AcceptLoopExit::Shutdown => {}
    }
    abort_and_join_connection_tasks(&mut connections).await;
    exit
}

fn reap_connection_tasks(connections: &mut JoinSet<()>) {
    while let Some(result) = connections.try_join_next() {
        log_connection_task_result(result);
    }
}

async fn abort_and_join_connection_tasks(connections: &mut JoinSet<()>) {
    connections.abort_all();
    while let Some(result) = connections.join_next().await {
        log_connection_task_result(result);
    }
}

fn log_connection_task_result(result: Result<(), JoinError>) {
    if let Err(error) = result
        && !error.is_cancelled()
    {
        tracing::warn!(%error, "remote: connection task failed");
    }
}

/// Shared `BufReader` carries pipelined bytes into `run_session` on `HelloRequest` upgrade.
async fn handle_conn(
    conn: Stream,
    token: &str,
    emit: EventSink,
    hub: Arc<RemoteSessionHub>,
    permit: tokio::sync::OwnedSemaphorePermit,
) -> io::Result<()> {
    let (read_half, mut write_half) = tokio::io::split(conn);
    let mut reader = tokio::io::BufReader::with_capacity(4096, read_half);
    let mut line = Vec::with_capacity(256);
    match timeout(
        READ_TIMEOUT,
        read_bounded_line_buf(&mut reader, &mut line, PREHANDSHAKE_MAX_LINE),
    )
    .await
    {
        Ok(Ok(ReadLineOutcome::Line)) => {}
        Ok(Ok(ReadLineOutcome::TooLarge)) => {
            write_response(&mut write_half, &RemoteResponse::err("bad_request")).await?;
            return Ok(());
        }
        _ => return Ok(()),
    }

    let text = match std::str::from_utf8(&line) {
        Ok(s) => s.trim(),
        Err(_) => {
            write_response(&mut write_half, &RemoteResponse::err("bad_request")).await?;
            return Ok(());
        }
    };

    if let Ok(req) = serde_json::from_slice::<RemoteRequest>(text.as_bytes()) {
        // Enforce the 4 KiB one-shot limit after reading into the larger pre-handshake buffer.
        let tracked = if line.len() > MAX_REQUEST_BYTES {
            TrackedRemoteResponse::untracked(RemoteResponse::err("bad_request"))
        } else {
            build_tracked_response(req, token, &emit, &hub).await
        };
        write_tracked_response(&mut write_half, tracked, &hub).await?;
        return Ok(());
    }
    if let Ok(hello) = serde_json::from_slice::<HelloRequest>(text.as_bytes()) {
        drop(permit);
        return run_session(reader, write_half, hello, token, hub, emit).await;
    }
    write_response(&mut write_half, &RemoteResponse::err("bad_request")).await?;
    Ok(())
}

pub(crate) enum ReadLineOutcome {
    Line,
    TooLarge,
}

pub(crate) async fn read_bounded_line_buf<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    line: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<ReadLineOutcome> {
    match crate::util::io::read_bounded_line_buf(reader, line, max_bytes).await? {
        crate::util::io::BoundedLine::Line => Ok(ReadLineOutcome::Line),
        crate::util::io::BoundedLine::TooLarge => Ok(ReadLineOutcome::TooLarge),
        crate::util::io::BoundedLine::Eof => {
            Err(io::Error::new(io::ErrorKind::UnexpectedEof, "remote EOF"))
        }
    }
}

#[cfg(test)]
fn test_hub() -> Arc<RemoteSessionHub> {
    test_hub_with(SessionTuning::default())
}

#[cfg(test)]
fn test_hub_with(tuning: SessionTuning) -> Arc<RemoteSessionHub> {
    Arc::new(RemoteSessionHub::new(
        InstanceMode::StandaloneTui,
        vec!["events-v8".to_string()],
        tuning,
    ))
}

#[cfg(all(test, unix))]
mod one_shot_tests;

/// Runs on Windows named pipes as well as Unix sockets; do not cfg(unix)-gate.
#[cfg(test)]
mod session_socket_tests;

#[cfg(test)]
#[path = "server/lifecycle_tests.rs"]
mod lifecycle_tests;
#[cfg(test)]
mod shutdown_settlement_tests;
#[cfg(all(test, unix))]
#[path = "server/startup_cleanup_tests.rs"]
mod startup_cleanup_tests;
#[cfg(test)]
mod subscribe_pressure_tests;
