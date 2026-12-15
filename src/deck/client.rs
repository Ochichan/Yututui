use std::io;
use std::time::Duration;

use interprocess::local_socket::GenericFilePath;
use interprocess::local_socket::tokio::Stream;
use interprocess::local_socket::tokio::prelude::*;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc;
use tokio::time::{Instant, interval_at, timeout};

use crate::daemon::{DaemonError, StartOptions, start_daemon};
use crate::remote::endpoint::{self, CurrentInstanceError};
use crate::remote::proto::{
    ClientFrame, ClientOp, HelloAck, HelloBody, HelloRequest, InstanceMode,
    MAX_ONESHOT_REPLY_BYTES, PROTOCOL_VERSION, PushEvent, RemoteCommand, ServerFrame, Topic,
};

const CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
const IO_TIMEOUT: Duration = Duration::from_secs(2);
const PING_INTERVAL: Duration = Duration::from_secs(15);
const BACKOFF_MIN: Duration = Duration::from_millis(250);
const BACKOFF_MAX: Duration = Duration::from_secs(2);
const SEEK_REFRESH_DELAYS: [Duration; 3] = [
    Duration::from_millis(350),
    Duration::from_millis(1_000),
    Duration::from_millis(2_000),
];
const SEEK_LANDING_DELTA_MS: u64 = 2_000;
const MAX_HANDSHAKE_BYTES: usize = MAX_ONESHOT_REPLY_BYTES;
// Matches the owner's 8 MiB session writer budget so large 999-track QueueSnapshots fit.
const MAX_FRAME_BYTES: usize = 8 * 1024 * 1024;
const EVENT_CHANNEL_CAPACITY: usize = 64;
const CONTROL_CHANNEL_CAPACITY: usize = 16;
const SUBSCRIBE_ID: u64 = 1;
// After subscription, odd IDs identify internal probes even after a newer seek retires them.
const PROBE_BIT: u64 = 1;

#[derive(Debug, Clone)]
pub enum DeckClientEvent {
    Connecting,
    StartingDaemon,
    Online {
        owner_mode: InstanceMode,
    },
    Offline {
        reason: String,
    },
    Push(PushEvent),
    PositionRefresh {
        track_id: Option<String>,
        elapsed_ms: Option<u64>,
        duration_ms: Option<u64>,
        paused: bool,
        position_epoch: u64,
    },
    CommandError(String),
}

#[derive(Debug)]
pub(super) enum DeckControl {
    Command(RemoteCommand),
    StartDaemon { resume: bool },
    Reconnect,
    Shutdown,
}

#[cfg(test)]
pub(super) async fn test_send_command(tx: &mpsc::Sender<DeckControl>, cmd: RemoteCommand) {
    tx.send(DeckControl::Command(cmd)).await.unwrap();
}

#[derive(Clone)]
pub struct DeckClientHandle {
    control_tx: mpsc::Sender<DeckControl>,
}

impl DeckClientHandle {
    pub fn send_command(&self, cmd: RemoteCommand) -> bool {
        self.control_tx.try_send(DeckControl::Command(cmd)).is_ok()
    }

    pub fn start_daemon(&self, resume: bool) -> bool {
        self.control_tx
            .try_send(DeckControl::StartDaemon { resume })
            .is_ok()
    }

    pub fn reconnect(&self) -> bool {
        self.control_tx.try_send(DeckControl::Reconnect).is_ok()
    }

    pub fn shutdown(&self) {
        let _ = self.control_tx.try_send(DeckControl::Shutdown);
    }
}

pub fn spawn_client(
    auto_start: bool,
    resume: bool,
) -> (
    DeckClientHandle,
    mpsc::Receiver<DeckClientEvent>,
    tokio::task::JoinHandle<()>,
) {
    let (event_tx, event_rx) = mpsc::channel(EVENT_CHANNEL_CAPACITY);
    let (control_tx, control_rx) = mpsc::channel(CONTROL_CHANNEL_CAPACITY);
    let task = tokio::spawn(run_client_loop(auto_start, resume, control_rx, event_tx));
    (DeckClientHandle { control_tx }, event_rx, task)
}

async fn run_client_loop(
    auto_start_initial: bool,
    resume_initial: bool,
    mut control_rx: mpsc::Receiver<DeckControl>,
    event_tx: mpsc::Sender<DeckClientEvent>,
) {
    let mut pending_auto_start = auto_start_initial;
    let mut backoff = BACKOFF_MIN;
    let mut announce_connecting = true;
    let mut shown_offline_reason: Option<String> = None;
    let mut sticky_error: Option<String> = None;

    loop {
        if announce_connecting {
            announce_connecting = false;
            if event_tx.send(DeckClientEvent::Connecting).await.is_err() {
                return;
            }
        }

        match connect_current_instance().await {
            Ok((stream, token)) => {
                pending_auto_start = false;
                backoff = BACKOFF_MIN;
                sticky_error = None;
                let keep_going =
                    run_duplex_session(stream, token, &mut control_rx, &event_tx).await;
                if !keep_going {
                    return;
                }
                let reason = "disconnected".to_owned();
                shown_offline_reason = Some(reason.clone());
                if event_tx
                    .send(DeckClientEvent::Offline { reason })
                    .await
                    .is_err()
                {
                    return;
                }
            }
            Err(ConnectFailure::NotRunning(reason)) => {
                if pending_auto_start {
                    pending_auto_start = false;
                    match launch_daemon_and_report(resume_initial, &mut control_rx, &event_tx).await
                    {
                        LaunchOutcome::Ready => {
                            sticky_error = None;
                            shown_offline_reason = None;
                            announce_connecting = true;
                            backoff = BACKOFF_MIN;
                            continue;
                        }
                        LaunchOutcome::Failed(err_reason) => {
                            sticky_error = Some(err_reason.clone());
                            shown_offline_reason = Some(err_reason);
                        }
                        LaunchOutcome::Shutdown => return,
                    }
                } else {
                    let effective = sticky_error.clone().unwrap_or(reason);
                    if shown_offline_reason.as_deref() != Some(effective.as_str()) {
                        shown_offline_reason = Some(effective.clone());
                        if event_tx
                            .send(DeckClientEvent::Offline { reason: effective })
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                }
            }
            Err(ConnectFailure::Fatal(reason)) => {
                pending_auto_start = false;
                sticky_error = None;
                if shown_offline_reason.as_deref() != Some(reason.as_str()) {
                    shown_offline_reason = Some(reason.clone());
                    if event_tx
                        .send(DeckClientEvent::Offline { reason })
                        .await
                        .is_err()
                    {
                        return;
                    }
                }
            }
        }

        let sleep = tokio::time::sleep(backoff);
        tokio::pin!(sleep);
        backoff = (backoff * 2).min(BACKOFF_MAX);

        loop {
            tokio::select! {
                biased;
                ctrl = control_rx.recv() => match ctrl {
                    Some(DeckControl::Shutdown) | None => return,
                    Some(DeckControl::Reconnect) => {
                        backoff = BACKOFF_MIN;
                        sticky_error = None;
                        shown_offline_reason = None;
                        announce_connecting = true;
                        break;
                    }
                    Some(DeckControl::StartDaemon { resume }) => {
                        backoff = BACKOFF_MIN;
                        sticky_error = None;
                        shown_offline_reason = None;
                        match launch_daemon_and_report(resume, &mut control_rx, &event_tx).await {
                            LaunchOutcome::Ready => {
                                announce_connecting = true;
                                break;
                            }
                            LaunchOutcome::Failed(err_reason) => {
                                sticky_error = Some(err_reason.clone());
                                shown_offline_reason = Some(err_reason);
                                sleep.as_mut().reset(Instant::now() + BACKOFF_MAX);
                            }
                            LaunchOutcome::Shutdown => return,
                        }
                    }
                    Some(DeckControl::Command(_)) => {
                        if event_tx
                            .send(DeckClientEvent::CommandError("player is offline".to_owned()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                },
                _ = &mut sleep => break,
            }
        }
    }
}

enum LaunchOutcome {
    Ready,
    Failed(String),
    Shutdown,
}

async fn launch_daemon_and_report(
    resume: bool,
    control_rx: &mut mpsc::Receiver<DeckControl>,
    event_tx: &mpsc::Sender<DeckClientEvent>,
) -> LaunchOutcome {
    if event_tx
        .send(DeckClientEvent::StartingDaemon)
        .await
        .is_err()
    {
        return LaunchOutcome::Shutdown;
    }
    let options = StartOptions {
        resume,
        from_tray: false,
        executable: None,
    };
    let start_fut = start_daemon(options);
    tokio::pin!(start_fut);
    loop {
        tokio::select! {
            biased;
            ctrl = control_rx.recv() => match ctrl {
                Some(DeckControl::Shutdown) | None => return LaunchOutcome::Shutdown,
                Some(_) => {}
            },
            res = &mut start_fut => {
                return match res {
                    Ok(_) | Err(DaemonError::StandaloneOwner) => LaunchOutcome::Ready,
                    Err(error) => {
                        let reason = error.to_string();
                        if event_tx
                            .send(DeckClientEvent::Offline {
                                reason: reason.clone(),
                            })
                            .await
                            .is_err()
                        {
                            LaunchOutcome::Shutdown
                        } else {
                            LaunchOutcome::Failed(reason)
                        }
                    }
                };
            }
        }
    }
}

enum ConnectFailure {
    NotRunning(String),
    Fatal(String),
}

async fn connect_current_instance() -> Result<(Stream, String), ConnectFailure> {
    let instance = endpoint::read_current_instance().map_err(|err| match err {
        CurrentInstanceError::NotFound => {
            ConnectFailure::NotRunning("no running player".to_owned())
        }
        other => ConnectFailure::Fatal(other.to_string()),
    })?;
    if instance.protocol_version < PROTOCOL_VERSION {
        return Err(ConnectFailure::Fatal(format!(
            "owner protocol v{} is older than v{PROTOCOL_VERSION}",
            instance.protocol_version
        )));
    }
    if !instance.capabilities.iter().any(|cap| cap == "events-v8") {
        return Err(ConnectFailure::Fatal(
            "running owner does not advertise events-v8".to_owned(),
        ));
    }
    let name = instance
        .endpoint
        .as_str()
        .to_fs_name::<GenericFilePath>()
        .map_err(|_| ConnectFailure::Fatal("malformed remote socket path".to_owned()))?;
    let stream = timeout(CONNECT_TIMEOUT, Stream::connect(name))
        .await
        .map_err(|_| ConnectFailure::NotRunning("connect timed out".to_owned()))?
        .map_err(|_| ConnectFailure::NotRunning("no running player".to_owned()))?;
    Ok((stream, instance.token))
}

#[derive(Clone, Copy, PartialEq)]
enum SeekConfirmation {
    Any,
    Reply(u64),
    NextSnapshotEpoch,
    Epoch(u64),
}

/// Returns `true` to allow outer reconnection, or `false` on explicit shutdown / receiver close.
pub(crate) async fn run_duplex_session<S>(
    stream: S,
    token: String,
    control_rx: &mut mpsc::Receiver<DeckControl>,
    event_tx: &mpsc::Sender<DeckClientEvent>,
) -> bool
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (read_half, mut write_half) = tokio::io::split(stream);
    let mut reader = BufReader::new(read_half);

    let hello = HelloRequest {
        version: PROTOCOL_VERSION,
        token,
        hello: HelloBody {
            queue_deltas: true,
            client: "ytt-deck".to_owned(),
            min_version: PROTOCOL_VERSION,
        },
    };
    if write_json_line(&mut write_half, &hello, IO_TIMEOUT)
        .await
        .is_err()
    {
        return true;
    }

    let ack = match timeout(
        IO_TIMEOUT,
        read_json_line::<_, HelloAck>(&mut reader, MAX_HANDSHAKE_BYTES),
    )
    .await
    {
        Ok(Ok(ack)) if ack.ok && ack.capabilities.iter().any(|c| c == "events-v8") => ack,
        _ => return true,
    };

    let subscribe = ClientFrame {
        id: SUBSCRIBE_ID,
        request_id: None,
        page_id: None,
        op: ClientOp::Subscribe {
            topics: vec![Topic::Player, Topic::Queue, Topic::Lyrics, Topic::System],
        },
    };
    if write_json_line(&mut write_half, &subscribe, IO_TIMEOUT)
        .await
        .is_err()
    {
        return true;
    }

    let mut next_id = SUBSCRIBE_ID + 1;
    let mut allocate_id = || {
        let id = next_id;
        next_id = next_id.wrapping_add(2).max(SUBSCRIBE_ID + 1);
        id
    };
    let mut subscribed = false;
    let subscribe_deadline = tokio::time::sleep(IO_TIMEOUT);
    tokio::pin!(subscribe_deadline);
    let mut initial_events: Vec<PushEvent> = Vec::new();
    let mut queue_version = None;
    let mut ping_timer = interval_at(Instant::now() + PING_INTERVAL, PING_INTERVAL);
    ping_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut pending_ping: Option<u64> = None;
    let mut pong_deadline: Option<Instant> = None;
    let mut status_refresh_id: Option<u64> = None;
    let mut seek_refresh_stage: Option<usize> = None;
    let mut seek_refresh_at: Option<Instant> = None;
    let mut seek_baseline_ms: Option<u64> = None;
    let mut last_player_video: Option<String> = None;
    let mut last_player_epoch: Option<u64> = None;
    let mut confirmation = SeekConfirmation::Any;
    let mut last_player_elapsed: Option<u64> = None;
    let mut line_buf = Vec::with_capacity(2048);

    loop {
        let distant = Instant::now() + Duration::from_secs(24 * 60 * 60);
        let next_pong = pong_deadline.unwrap_or(distant);
        let next_seek_refresh = seek_refresh_at.unwrap_or(distant);
        tokio::select! {
            biased;
            ctrl = control_rx.recv() => match ctrl {
                Some(DeckControl::Shutdown) | None => return false,
                Some(DeckControl::Reconnect) => return true,
                Some(DeckControl::StartDaemon { .. }) => {}
                Some(DeckControl::Command(cmd)) => {
                    let is_seek = matches!(
                        cmd,
                        RemoteCommand::SeekBack
                            | RemoteCommand::SeekForward
                            | RemoteCommand::SeekTo { .. }
                    );
                    let id = allocate_id();
                    let frame = ClientFrame {
                        id,
                        request_id: None,
                        page_id: None,
                        op: ClientOp::Command(cmd),
                    };
                    if write_json_line(&mut write_half, &frame, IO_TIMEOUT).await.is_err() {
                        return true;
                    }
                    if is_seek {
                        confirmation = SeekConfirmation::Reply(id);
                        status_refresh_id = None;
                        seek_baseline_ms = last_player_elapsed;
                        seek_refresh_stage = Some(0);
                        seek_refresh_at = Some(Instant::now() + SEEK_REFRESH_DELAYS[0]);
                    }
                }
            },
            _ = &mut subscribe_deadline, if !subscribed => {
                return true;
            }
            _ = tokio::time::sleep_until(next_pong), if pong_deadline.is_some() => {
                return true;
            }
            _ = tokio::time::sleep_until(next_seek_refresh), if subscribed && seek_refresh_at.is_some() => {
                seek_refresh_at = None;
                let id = allocate_id() | PROBE_BIT;
                let frame = ClientFrame {
                    id,
                    request_id: None,
                    page_id: None,
                    op: ClientOp::Command(RemoteCommand::Status),
                };
                if write_json_line(&mut write_half, &frame, IO_TIMEOUT).await.is_err() {
                    return true;
                }
                status_refresh_id = Some(id);
            }
            _ = ping_timer.tick(), if subscribed => {
                if pending_ping.is_some() {
                    continue;
                }
                let id = allocate_id();
                let frame = ClientFrame {
                    id,
                    request_id: None,
                    page_id: None,
                    op: ClientOp::Ping,
                };
                if write_json_line(&mut write_half, &frame, IO_TIMEOUT).await.is_err() {
                    return true;
                }
                pending_ping = Some(id);
                pong_deadline = Some(Instant::now() + IO_TIMEOUT);
            }
            read_res = read_bounded_line(&mut reader, &mut line_buf, MAX_FRAME_BYTES) => {
                let Ok(len) = read_res else {
                    return true;
                };
                if len == 0 {
                    return true;
                }
                let parsed = serde_json::from_slice::<ServerFrame>(&line_buf);
                line_buf.clear();
                let Ok(frame) = parsed else {
                    return true;
                };
                match frame {
                    ServerFrame::Event { topic, event, .. } => {
                        // Reconnect from the socket task itself, even when the command lane is full.
                        match &event {
                            PushEvent::QueueSnapshot { model } if topic == Topic::Queue => {
                                queue_version = Some((model.rev, model.items.len()));
                            }
                            PushEvent::QueueDelta { delta } if topic == Topic::Queue => {
                                queue_version = queue_version.and_then(|base| delta.advance(base));
                                if queue_version.is_none() {
                                    return true;
                                }
                            }
                            PushEvent::QueueSnapshot { .. } | PushEvent::QueueDelta { .. } => return true,
                            _ => {}
                        }
                        let shutting_down = matches!(event, PushEvent::ShuttingDown);
                        if let PushEvent::PlayerSnapshot { model } = &event {
                            let video = model.track.as_ref().map(|t| t.video_id.clone());
                            // Standalone relative seeks can bump `position_epoch` before mpv reports
                            // the landed position; schedule bounded authoritative Status retries.
                            if let SeekConfirmation::Epoch(expected) = confirmation
                                && model.owner_mode == InstanceMode::StandaloneTui
                                && model.position_epoch != expected
                                && super::state::refresh_is_current(
                                    video.as_deref(), model.position_epoch, last_player_video.as_deref(), expected,
                                )
                            {
                                confirmation = SeekConfirmation::Any;
                            }
                            if confirmation == SeekConfirmation::NextSnapshotEpoch
                                && last_player_epoch != Some(model.position_epoch)
                            {
                                confirmation = SeekConfirmation::Any;
                            }
                            if video != last_player_video
                                || (model.seek_landed && model.elapsed_ms.is_some()
                                    && (confirmation == SeekConfirmation::Any
                                        || confirmation == SeekConfirmation::Epoch(model.position_epoch)))
                            {
                                confirmation = SeekConfirmation::Any;
                                status_refresh_id = None;
                                seek_refresh_stage = None;
                                seek_refresh_at = None;
                                seek_baseline_ms = None;
                            } else if model.owner_mode == InstanceMode::StandaloneTui
                                && video.is_some()
                                && last_player_epoch.is_some_and(|prev| prev != model.position_epoch)
                            {
                                status_refresh_id = None;
                                seek_baseline_ms = model.elapsed_ms;
                                seek_refresh_stage = Some(0);
                                seek_refresh_at = Some(Instant::now() + SEEK_REFRESH_DELAYS[0]);
                            }
                            last_player_video = video;
                            last_player_epoch = Some(model.position_epoch);
                            last_player_elapsed = model.elapsed_ms;
                        }
                        if !subscribed {
                            if shutting_down {
                                return true;
                            }
                            initial_events.push(event);
                            continue;
                        }
                        if event_tx.send(DeckClientEvent::Push(event)).await.is_err() {
                            return false;
                        }
                        if shutting_down {
                            return true;
                        }
                    }
                    ServerFrame::Reply { id, resp } => {
                        if id == SUBSCRIBE_ID && !subscribed {
                            if !resp.ok {
                                return true;
                            }
                            subscribed = true;
                            if event_tx
                                .send(DeckClientEvent::Online {
                                    owner_mode: ack.owner_mode,
                                })
                                .await
                                .is_err()
                            {
                                return false;
                            }
                            for event in initial_events.drain(..) {
                                if event_tx.send(DeckClientEvent::Push(event)).await.is_err() {
                                    return false;
                                }
                            }
                            continue;
                        }
                        if status_refresh_id == Some(id) {
                            status_refresh_id = None;
                            if resp.ok
                                && let Some(status) = resp.status
                            {
                                if !last_player_epoch.is_some_and(|epoch| {
                                    super::state::refresh_is_current(
                                        status.track_id.as_deref(),
                                        status.position_epoch,
                                        last_player_video.as_deref(),
                                        epoch,
                                    )
                                }) {
                                    continue;
                                }
                                let landed = match (seek_baseline_ms, status.elapsed_ms) {
                                    (Some(base), Some(cur)) => {
                                        cur.abs_diff(base) >= SEEK_LANDING_DELTA_MS
                                    }
                                    (None, Some(_)) => true,
                                    _ => false,
                                };
                                last_player_elapsed = status.elapsed_ms;
                                if landed {
                                    seek_refresh_stage = None;
                                    seek_refresh_at = None;
                                    seek_baseline_ms = None;
                                } else if let Some(stage) = seek_refresh_stage {
                                    let next_stage = stage + 1;
                                    if let Some(delay) = SEEK_REFRESH_DELAYS.get(next_stage) {
                                        seek_refresh_stage = Some(next_stage);
                                        seek_refresh_at = Some(Instant::now() + *delay);
                                    } else {
                                        seek_refresh_stage = None;
                                        seek_refresh_at = None;
                                        seek_baseline_ms = None;
                                    }
                                }
                                if event_tx
                                    .send(DeckClientEvent::PositionRefresh {
                                        track_id: status.track_id,
                                        elapsed_ms: status.elapsed_ms,
                                        duration_ms: status.duration_ms,
                                        paused: status.paused,
                                        position_epoch: status.position_epoch,
                                    })
                                    .await
                                    .is_err()
                                {
                                    return false;
                                }
                            }
                            continue;
                        }
                        if id & PROBE_BIT != 0 {
                            continue;
                        }
                        if confirmation == SeekConfirmation::Reply(id) {
                            // Relative seeks on standalone owners can return only a message.
                            // The reply precedes the corresponding player snapshot.
                            confirmation = match (resp.ok, &resp.status) {
                                (true, Some(status)) => SeekConfirmation::Epoch(status.position_epoch),
                                (true, None) => SeekConfirmation::NextSnapshotEpoch,
                                (false, _) => SeekConfirmation::Any,
                            };
                        }
                        if !resp.ok
                            && let Some(err) = resp.message.or(resp.reason)
                            && event_tx.send(DeckClientEvent::CommandError(err)).await.is_err()
                        {
                            return false;
                        }
                    }
                    ServerFrame::Pong { id } => {
                        if pending_ping == Some(id) {
                            pending_ping = None;
                            pong_deadline = None;
                        }
                    }
                    ServerFrame::Goodbye { .. } => return true,
                }
            }
        }
    }
}

async fn write_json_line<W, T>(writer: &mut W, value: &T, limit: Duration) -> io::Result<()>
where
    W: AsyncWrite + Unpin,
    T: serde::Serialize,
{
    let mut encoded =
        serde_json::to_vec(value).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    encoded.push(b'\n');
    timeout(limit, async {
        writer.write_all(&encoded).await?;
        writer.flush().await
    })
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "deck socket write timed out"))?
}

async fn read_json_line<R, T>(reader: &mut BufReader<R>, max_bytes: usize) -> io::Result<T>
where
    R: AsyncRead + Unpin,
    T: serde::de::DeserializeOwned,
{
    let mut buf = Vec::with_capacity(512);
    let len = read_bounded_line(reader, &mut buf, max_bytes).await?;
    if len == 0 {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "deck socket closed before handshake reply",
        ));
    }
    serde_json::from_slice(&buf).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

/// Accumulates into `buf` without clearing on entry so `tokio::select!` cancellation preserves partial frames.
async fn read_bounded_line<R>(
    reader: &mut BufReader<R>,
    buf: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<usize>
where
    R: AsyncRead + Unpin,
{
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(0);
        }
        if let Some(newline_idx) = available.iter().position(|&b| b == b'\n') {
            let chunk = &available[..=newline_idx];
            if buf.len().saturating_add(chunk.len()) > max_bytes {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "deck socket frame exceeded limit",
                ));
            }
            buf.extend_from_slice(&available[..newline_idx]);
            if buf.last() == Some(&b'\r') {
                buf.pop();
            }
            let consumed = newline_idx + 1;
            reader.consume(consumed);
            return Ok(buf.len().max(1));
        }
        if buf.len().saturating_add(available.len()) > max_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "deck socket frame exceeded limit",
            ));
        }
        let n = available.len();
        buf.extend_from_slice(available);
        reader.consume(n);
    }
}
