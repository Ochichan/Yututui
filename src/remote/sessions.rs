use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use interprocess::local_socket::tokio::Stream;
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::sync::{Notify, mpsc};
use tokio::time::timeout;

use super::proto::{
    ClientFrame, ClientOp, HelloAck, HelloRequest, InstanceMode, PROTOCOL_VERSION,
    REMOTE_MAX_TOPICS, RemoteResponse, ServerFrame, Topic,
};
use super::requests::{CommandDeduper, RequestKey};
use super::server::{ReadLineOutcome, RemoteEvent, RemoteReply, read_bounded_line_buf};
use super::{WireSettlement, WireSettlements};

mod writer;
pub(crate) use writer::SessionLine;
use writer::{OutboundBudget, WriterTask, frame_line, run_session_writer};

pub(crate) const MAX_SESSIONS: usize = 8;
pub(crate) const SESSION_MAX_FRAME_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy)]
pub(crate) struct SessionTuning {
    pub idle_timeout: Duration,
    pub max_queued_items: usize,
    pub max_queued_bytes: usize,
    pub reply_timeout: Duration,
    pub playback_reply_timeout: Duration,
    pub personal_export_reply_timeout: Duration,
    pub manual_sync_reply_timeout: Duration,
    pub write_timeout: Duration,
    #[cfg(test)]
    pub wire_write_delay: Duration,
}

impl Default for SessionTuning {
    fn default() -> Self {
        Self {
            idle_timeout: Duration::from_secs(60),
            max_queued_items: 256,
            max_queued_bytes: 8 * 1024 * 1024,
            reply_timeout: Duration::from_secs(2),
            playback_reply_timeout: Duration::from_secs(20),
            personal_export_reply_timeout: Duration::from_secs(5 * 60),
            manual_sync_reply_timeout: Duration::from_secs(10 * 60),
            write_timeout: Duration::from_secs(2),
            #[cfg(test)]
            wire_write_delay: Duration::ZERO,
        }
    }
}

impl SessionTuning {
    fn command_reply_timeout(self, command: &super::proto::RemoteCommand) -> Duration {
        use super::proto::RemoteCommand;

        match command {
            RemoteCommand::ExportPersonalData { .. } => self.personal_export_reply_timeout,
            RemoteCommand::SyncNow | RemoteCommand::SyncRevokeDevice { .. } => {
                self.manual_sync_reply_timeout
            }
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
            | RemoteCommand::Listening { .. } => self.playback_reply_timeout,
            _ => self.reply_timeout,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloseReason {
    SlowConsumer,
    IdleTimeout,
    ClientGone,
    BadFrame,
    ShuttingDown,
}

impl CloseReason {
    fn goodbye(self) -> Option<&'static str> {
        match self {
            CloseReason::SlowConsumer => Some("slow_consumer"),
            CloseReason::IdleTimeout => Some("idle_timeout"),
            CloseReason::BadFrame => Some("bad_request"),
            CloseReason::ShuttingDown => Some("shutting_down"),
            CloseReason::ClientGone => None,
        }
    }
}

/// First-writer-wins close signal waking both reader and writer halves on hub eviction.
#[derive(Default)]
struct SessionClose {
    closed: std::sync::atomic::AtomicBool,
    reason: Mutex<Option<CloseReason>>,
    notify: Notify,
}

impl SessionClose {
    fn request(&self, reason: CloseReason) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        *self.reason.lock().unwrap_or_else(|e| e.into_inner()) = Some(reason);
        self.notify.notify_waiters();
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    async fn cancelled(&self) -> CloseReason {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if let Some(reason) = *self.reason.lock().unwrap_or_else(|e| e.into_inner()) {
                return reason;
            }
            notified.await;
        }
    }
}

pub(crate) struct RemoteSessionHandle {
    line_tx: mpsc::Sender<SessionLine>,
    budget: Arc<OutboundBudget>,
    subscriptions: Mutex<std::collections::HashSet<Topic>>,
    queue_base: Option<Mutex<Option<Arc<super::proto::QueueModel>>>>,
    current_page: Mutex<Option<String>>,
    subscribe_admission: Mutex<SubscribeAdmission>,
    seq: AtomicU64,
    close: Arc<SessionClose>,
}

#[derive(Clone, Default)]
struct SubscribeAdmission {
    revision: u64,
    page_id: Option<String>,
}

struct SessionRegistry {
    sessions: HashMap<u64, Arc<RemoteSessionHandle>>,
    owner_admission_open: bool,
    shutting_down: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegisterError {
    SessionsFull,
    ShuttingDown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SubscribeIngress {
    Accepted,
    Busy,
    ShuttingDown,
    StalePage,
}

#[derive(Clone)]
pub struct RemoteSessionRef {
    pub(crate) session_id: u64,
    pub(crate) handle: Arc<RemoteSessionHandle>,
}

#[derive(Clone, Debug)]
pub struct RemoteSessionScope {
    session_id: u64,
    page_id: Option<String>,
}

impl RemoteSessionScope {
    pub(crate) fn new(session: RemoteSessionRef, page_id: Option<String>) -> Self {
        Self {
            session_id: session.session_id,
            page_id,
        }
    }

    pub fn session_id(&self) -> u64 {
        self.session_id
    }

    pub fn page_id(&self) -> Option<&str> {
        self.page_id.as_deref()
    }

    #[cfg(test)]
    pub(crate) fn for_test(session_id: u64, page_id: Option<&str>) -> Self {
        Self {
            session_id,
            page_id: page_id.map(str::to_owned),
        }
    }
}

impl std::fmt::Debug for RemoteSessionRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RemoteSessionRef")
            .field("session_id", &self.session_id)
            .finish()
    }
}

impl RemoteSessionRef {
    pub(crate) fn accepts_queue_deltas(&self) -> bool {
        self.handle.queue_base.is_some()
    }

    pub(crate) fn queue_base(&self) -> Option<Arc<super::proto::QueueModel>> {
        self.handle
            .queue_base
            .as_ref()?
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(crate) fn set_queue_base(&self, model: Arc<super::proto::QueueModel>) {
        if let Some(base) = &self.handle.queue_base {
            *base.lock().unwrap_or_else(|e| e.into_inner()) = Some(model);
        }
    }

    /// Commit page transition only when owner ingress accepts so `server_busy` never advances generation.
    pub(crate) fn admit_subscribe<F>(&self, page_id: Option<&str>, emit: F) -> SubscribeIngress
    where
        F: FnOnce() -> Option<bool>,
    {
        self.handle.admit_subscribe(page_id, emit)
    }

    pub(crate) fn apply_subscribe<R, F>(
        &self,
        page_id: Option<&str>,
        topics: &[Topic],
        apply: F,
    ) -> Option<R>
    where
        F: FnOnce(&[Topic]) -> R,
    {
        self.handle.apply_subscribe(page_id, topics, apply)
    }

    pub(crate) fn unsubscribe_if_current(&self, page_id: Option<&str>, topics: &[Topic]) -> bool {
        self.handle.unsubscribe_if_current(page_id, topics)
    }
}

/// Exactly-once reply gate; enqueues Reply before completing retained outcome.
#[derive(Clone)]
struct DirectSessionReply {
    inner: Arc<DirectSessionReplyInner>,
}

struct DirectSessionReplyInner {
    hub: Arc<RemoteSessionHub>,
    session: RemoteSessionRef,
    frame_id: u64,
    completed: std::sync::atomic::AtomicBool,
    settlement: Mutex<Option<WireSettlement>>,
}

impl DirectSessionReply {
    fn new(
        hub: Arc<RemoteSessionHub>,
        session: RemoteSessionRef,
        frame_id: u64,
        settlement: Option<WireSettlement>,
    ) -> Self {
        Self {
            inner: Arc::new(DirectSessionReplyInner {
                hub,
                session,
                frame_id,
                completed: std::sync::atomic::AtomicBool::new(false),
                settlement: Mutex::new(settlement),
            }),
        }
    }

    fn complete(&self, response: RemoteResponse) -> bool {
        if self
            .inner
            .completed
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }

        let frame = ServerFrame::Reply {
            id: self.inner.frame_id,
            resp: response,
        };
        let settlement = self
            .inner
            .settlement
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        match settlement {
            Some(settlement) => {
                self.inner
                    .hub
                    .send_tracked_raw_to(&self.inner.session, &frame, settlement)
            }
            None => self.inner.hub.send_raw_to(&self.inner.session, &frame),
        }
    }
}

#[cfg(test)]
pub(crate) fn test_register(
    tuning: SessionTuning,
) -> (
    Arc<RemoteSessionHub>,
    RemoteSessionRef,
    mpsc::Receiver<SessionLine>,
) {
    let hub = Arc::new(RemoteSessionHub::new(
        InstanceMode::StandaloneTui,
        vec!["events-v8".to_string()],
        tuning,
    ));
    let (session_id, handle, rx) = hub.register().expect("fresh hub has room");
    (
        Arc::clone(&hub),
        RemoteSessionRef { session_id, handle },
        rx,
    )
}

#[cfg(test)]
pub(crate) fn test_command_reply(
    hub: Arc<RemoteSessionHub>,
    session: RemoteSessionRef,
    frame_id: u64,
) -> RemoteReply {
    let direct_reply = DirectSessionReply::new(hub, session, frame_id, None);
    RemoteReply::direct(move |response| direct_reply.complete(response))
}

pub struct RemoteSessionHub {
    next_id: AtomicU64,
    registry: Mutex<SessionRegistry>,
    shutdown_notify: Notify,
    quiesce_notify: Notify,
    settlements: WireSettlements,
    pub(crate) requests: CommandDeduper,
    tuning: SessionTuning,
    pub(crate) owner_mode: InstanceMode,
    pub(crate) capabilities: Vec<String>,
}

impl RemoteSessionHub {
    pub(crate) fn new(
        owner_mode: InstanceMode,
        capabilities: Vec<String>,
        tuning: SessionTuning,
    ) -> Self {
        Self {
            next_id: AtomicU64::new(1),
            registry: Mutex::new(SessionRegistry {
                sessions: HashMap::new(),
                owner_admission_open: true,
                shutting_down: false,
            }),
            shutdown_notify: Notify::new(),
            quiesce_notify: Notify::new(),
            settlements: WireSettlements::default(),
            requests: CommandDeduper::default(),
            tuning,
            owner_mode,
            capabilities,
        }
    }

    #[cfg(test)]
    fn register(
        &self,
    ) -> Result<(u64, Arc<RemoteSessionHandle>, mpsc::Receiver<SessionLine>), RegisterError> {
        self.register_client(false)
    }

    fn register_client(
        &self,
        queue_deltas: bool,
    ) -> Result<(u64, Arc<RemoteSessionHandle>, mpsc::Receiver<SessionLine>), RegisterError> {
        let mut registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        if registry.shutting_down || !registry.owner_admission_open {
            return Err(RegisterError::ShuttingDown);
        }
        if registry.sessions.len() >= MAX_SESSIONS {
            return Err(RegisterError::SessionsFull);
        }
        let (line_tx, line_rx) = mpsc::channel(self.tuning.max_queued_items.max(1));
        let handle = Arc::new(RemoteSessionHandle {
            line_tx,
            budget: Arc::new(OutboundBudget::new(
                self.tuning.max_queued_items,
                self.tuning.max_queued_bytes,
            )),
            subscriptions: Mutex::new(std::collections::HashSet::new()),
            queue_base: queue_deltas.then(|| Mutex::new(None)),
            current_page: Mutex::new(None),
            subscribe_admission: Mutex::new(SubscribeAdmission::default()),
            seq: AtomicU64::new(0),
            close: Arc::new(SessionClose::default()),
        });
        // Never wrap session IDs: reusing an ID could alias retained index entries.
        let id = self
            .next_id
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                next.checked_add(1)
            })
            .map_err(|_| RegisterError::SessionsFull)?;
        registry.sessions.insert(id, Arc::clone(&handle));
        Ok((id, handle, line_rx))
    }

    fn unregister(&self, id: u64) {
        self.registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sessions
            .remove(&id);
    }

    pub(crate) fn any_subscribed(&self, topic: Topic) -> bool {
        self.registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sessions
            .values()
            .any(|handle| handle.subscribed(topic))
    }

    pub(crate) fn is_shutting_down(&self) -> bool {
        self.registry
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .shutting_down
    }

    pub(crate) fn owner_admission_is_open(&self) -> bool {
        let registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        registry.owner_admission_open && !registry.shutting_down
    }

    /// Shares the registry lock with token creation so no settlement starts after quiesce returns.
    pub(crate) fn quiesce_owner_admission(&self) -> bool {
        let changed = {
            let mut registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
            let changed = registry.owner_admission_open;
            registry.owner_admission_open = false;
            changed
        };
        if changed {
            self.quiesce_notify.notify_waiters();
        }
        changed
    }

    pub(crate) async fn wait_for_owner_quiesce(&self) {
        loop {
            let notified = self.quiesce_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if !self.owner_admission_is_open() {
                return;
            }
            notified.await;
        }
    }

    pub(crate) async fn wait_for_shutdown(&self) {
        loop {
            let notified = self.shutdown_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.is_shutting_down() {
                return;
            }
            notified.await;
        }
    }

    pub(crate) fn run_if_owner_admission_open<T>(&self, action: impl FnOnce() -> T) -> Option<T> {
        let registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        (registry.owner_admission_open && !registry.shutting_down).then(action)
    }

    /// Linearizes settlement token creation against quiesce under the registry lock.
    pub(crate) fn admit_tracked<T>(&self, action: impl FnOnce(WireSettlement) -> T) -> Option<T> {
        let registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        if registry.shutting_down || !registry.owner_admission_open {
            return None;
        }
        Some(action(self.settlements.begin()))
    }

    pub(crate) async fn wait_for_wire_settlements(&self) -> bool {
        let budget = self
            .tuning
            .write_timeout
            .max(super::RESPONSE_WRITE_TIMEOUT)
            .saturating_add(Duration::from_millis(250));
        let settled = self.settlements.wait_for_idle(budget).await;
        if !settled {
            let active = self.settlements.active();
            tracing::warn!(
                active,
                ?budget,
                "remote shutdown timed out waiting for accepted replies to flush"
            );
        }
        settled
    }

    #[cfg(test)]
    pub(crate) fn active_wire_settlements(&self) -> usize {
        self.settlements.active()
    }

    #[cfg(test)]
    pub(crate) fn wire_write_delay(&self) -> Duration {
        self.tuning.wire_write_delay
    }

    /// Non-blocking fan-out; overflowing sessions are evicted with `slow_consumer`.
    pub(crate) fn broadcast(&self, topic: Topic, payload: &Arc<Vec<u8>>) {
        for session in self.subscribers(topic) {
            self.send_event_to(&session, topic, payload);
        }
    }

    pub(crate) fn subscribers(&self, topic: Topic) -> Vec<RemoteSessionRef> {
        let registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
        registry
            .sessions
            .iter()
            .filter(|(_, handle)| handle.subscribed(topic))
            .map(|(&session_id, handle)| RemoteSessionRef {
                session_id,
                handle: Arc::clone(handle),
            })
            .collect()
    }

    pub(crate) fn send_queue_update(
        &self,
        session: &RemoteSessionRef,
        payload: &Arc<Vec<u8>>,
        model: Option<&Arc<super::proto::QueueModel>>,
    ) {
        // Fan-out can race Unsubscribe. Keep admission and baseline advancement in the
        // same critical section, then release subscriptions before taking the registry.
        let sent = {
            let subscriptions = session
                .handle
                .subscriptions
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if !subscriptions.contains(&Topic::Queue) {
                return;
            }
            let sent = session.handle.push_event(Topic::Queue, payload);
            if sent && let Some(model) = model {
                session.set_queue_base(Arc::clone(model));
            }
            sent
        };
        if !sent {
            self.evict(session.session_id, &session.handle);
        }
    }

    pub(crate) fn send_event_to(
        &self,
        session: &RemoteSessionRef,
        topic: Topic,
        payload: &Arc<Vec<u8>>,
    ) -> bool {
        if session.handle.push_event(topic, payload) {
            true
        } else {
            self.evict(session.session_id, &session.handle);
            false
        }
    }

    pub(crate) fn send_raw_to(&self, session: &RemoteSessionRef, frame: &ServerFrame) -> bool {
        if session
            .handle
            .try_send_line(SessionLine::Raw(frame_line(frame)))
        {
            true
        } else {
            self.evict(session.session_id, &session.handle);
            false
        }
    }

    pub(crate) fn send_tracked_raw_to(
        &self,
        session: &RemoteSessionRef,
        frame: &ServerFrame,
        settlement: WireSettlement,
    ) -> bool {
        if session.handle.try_send_line(SessionLine::TrackedRaw {
            bytes: frame_line(frame),
            _settlement: settlement,
        }) {
            true
        } else {
            self.evict(session.session_id, &session.handle);
            false
        }
    }

    pub(crate) fn shutdown_all(&self) {
        let (all, first_shutdown): (Vec<Arc<RemoteSessionHandle>>, bool) = {
            let mut registry = self.registry.lock().unwrap_or_else(|e| e.into_inner());
            let first_shutdown = !registry.shutting_down;
            registry.owner_admission_open = false;
            registry.shutting_down = true;
            let drained = registry.sessions.values().cloned().collect();
            registry.sessions.clear();
            (drained, first_shutdown)
        };
        for handle in all {
            handle.request_close(CloseReason::ShuttingDown);
        }
        if first_shutdown {
            self.quiesce_notify.notify_waiters();
            self.shutdown_notify.notify_waiters();
        }
    }

    fn evict(&self, id: u64, handle: &RemoteSessionHandle) {
        handle.request_close(CloseReason::SlowConsumer);
        self.unregister(id);
    }
}

impl RemoteSessionHandle {
    fn clear_queue_base(&self) {
        if let Some(base) = &self.queue_base {
            *base.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    fn try_send_line(&self, line: SessionLine) -> bool {
        self.budget.try_send(&self.line_tx, &self.close, line)
    }

    fn push_event(&self, topic: Topic, payload: &Arc<Vec<u8>>) -> bool {
        let Ok(previous) = self
            .seq
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |sequence| {
                sequence.checked_add(1)
            })
        else {
            return false;
        };
        let seq = previous + 1;
        let prefix = format!(
            "{{\"frame\":\"event\",\"seq\":{seq},\"topic\":\"{}\",\"event\":",
            topic.wire_str()
        )
        .into_bytes();
        self.try_send_line(SessionLine::Event {
            #[cfg(test)]
            topic,
            prefix,
            payload: Arc::clone(payload),
        })
    }

    fn request_close(&self, reason: CloseReason) {
        self.budget.request_close(&self.close, reason);
    }

    pub(crate) fn subscribed(&self, topic: Topic) -> bool {
        self.subscriptions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&topic)
    }

    fn admit_subscribe<F>(&self, page_id: Option<&str>, emit: F) -> SubscribeIngress
    where
        F: FnOnce() -> Option<bool>,
    {
        // Hold admission lock through the non-blocking send so concurrent owners never see a rolled-back page.
        let mut admission = self
            .subscribe_admission
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if page_id.is_none() && admission.page_id.is_some() {
            return SubscribeIngress::StalePage;
        }
        let Some(revision) = admission.revision.checked_add(1) else {
            return SubscribeIngress::Busy;
        };
        let result = emit();
        if result == Some(true) {
            admission.revision = revision;
            if let Some(page_id) = page_id {
                admission.page_id = Some(page_id.to_owned());
            }
        }
        match result {
            Some(true) => SubscribeIngress::Accepted,
            Some(false) => SubscribeIngress::Busy,
            None => SubscribeIngress::ShuttingDown,
        }
    }

    /// Lock order (subscriptions -> applied_page -> admitted_page) matches pushes and keeps subscribe atomic.
    fn apply_subscribe<R, F>(&self, page_id: Option<&str>, topics: &[Topic], apply: F) -> Option<R>
    where
        F: FnOnce(&[Topic]) -> R,
    {
        let mut subscriptions = self.subscriptions.lock().unwrap_or_else(|e| e.into_inner());
        let mut current_page = self.current_page.lock().unwrap_or_else(|e| e.into_inner());
        let admission = self
            .subscribe_admission
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if admission.page_id.as_deref() != page_id {
            return None;
        }
        match page_id {
            Some(page_id) if current_page.as_deref() != Some(page_id) => {
                subscriptions.clear();
                self.clear_queue_base();
                *current_page = Some(page_id.to_owned());
            }
            None if current_page.is_some() => return None,
            _ => {}
        }
        let newly_added = topics
            .iter()
            .copied()
            .filter(|topic| subscriptions.insert(*topic))
            .collect::<Vec<_>>();
        Some(apply(&newly_added))
    }

    fn unsubscribe_if_current(&self, page_id: Option<&str>, topics: &[Topic]) -> bool {
        let mut subscriptions = self.subscriptions.lock().unwrap_or_else(|e| e.into_inner());
        let current_page = self.current_page.lock().unwrap_or_else(|e| e.into_inner());
        let admission = self
            .subscribe_admission
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if current_page.as_deref() != page_id || admission.page_id.as_deref() != page_id {
            return false;
        }
        for topic in topics {
            if subscriptions.remove(topic) && *topic == Topic::Queue {
                self.clear_queue_base();
            }
        }
        true
    }

    fn page_is_current(&self, page_id: Option<&str>) -> bool {
        self.subscribe_admission
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .page_id
            .as_deref()
            == page_id
    }
}

pub(crate) async fn run_session(
    mut reader: BufReader<tokio::io::ReadHalf<Stream>>,
    mut write_half: tokio::io::WriteHalf<Stream>,
    hello: HelloRequest,
    token: &str,
    hub: Arc<RemoteSessionHub>,
    emit: Arc<dyn Fn(RemoteEvent) -> bool + Send + Sync>,
) -> io::Result<()> {
    let tuning = hub.tuning;

    let reject = |reason: &str| HelloAck {
        ok: false,
        version: PROTOCOL_VERSION,
        session_id: 0,
        capabilities: Vec::new(),
        owner_mode: hub.owner_mode,
        reason: Some(reason.to_string()),
    };
    let version_ok =
        hello.hello.min_version <= PROTOCOL_VERSION && hello.version >= PROTOCOL_VERSION;
    let ack = if hello.token != token {
        Some(reject("bad_token"))
    } else if !version_ok {
        Some(reject("bad_version"))
    } else {
        None
    };
    if let Some(ack) = ack {
        write_ack(&mut write_half, &ack, tuning.write_timeout).await?;
        return Ok(());
    }
    let (session_id, handle, line_rx) = match hub.register_client(hello.hello.queue_deltas) {
        Ok(registered) => registered,
        Err(RegisterError::SessionsFull) => {
            write_ack(
                &mut write_half,
                &reject("sessions_full"),
                tuning.write_timeout,
            )
            .await?;
            return Ok(());
        }
        Err(RegisterError::ShuttingDown) => {
            write_ack(
                &mut write_half,
                &reject("shutting_down"),
                tuning.write_timeout,
            )
            .await?;
            return Ok(());
        }
    };
    let ack = HelloAck {
        ok: true,
        version: PROTOCOL_VERSION,
        session_id,
        capabilities: hub.capabilities.clone(),
        owner_mode: hub.owner_mode,
        reason: None,
    };
    if write_ack(&mut write_half, &ack, tuning.write_timeout)
        .await
        .is_err()
    {
        handle.request_close(CloseReason::ClientGone);
        hub.unregister(session_id);
        return Ok(());
    }

    let budget = Arc::clone(&handle.budget);
    let writer_close = Arc::clone(&handle.close);
    let mut writer = WriterTask {
        handle: tokio::spawn(run_session_writer(
            write_half,
            line_rx,
            budget,
            writer_close,
            tuning.write_timeout,
            #[cfg(test)]
            tuning.wire_write_delay,
        )),
    };

    let mut line = Vec::with_capacity(256);
    let close_reason = loop {
        // Keep writer alive after quiesce for tracked replies; full shutdown wakes after wire settlement.
        if !hub.owner_admission_is_open() {
            hub.wait_for_shutdown().await;
            break CloseReason::ShuttingDown;
        }
        line.clear();
        let read = tokio::select! {
            biased;
            reason = handle.close.cancelled() => break reason,
            read = timeout(
                tuning.idle_timeout,
                read_bounded_line_buf(&mut reader, &mut line, SESSION_MAX_FRAME_BYTES),
            ) => read,
        };
        let frame: ClientFrame = match read {
            Err(_) => break CloseReason::IdleTimeout,
            Ok(Err(_)) => break CloseReason::ClientGone,
            Ok(Ok(ReadLineOutcome::TooLarge)) => break CloseReason::BadFrame,
            Ok(Ok(ReadLineOutcome::Line)) => {
                let Ok(text) = std::str::from_utf8(&line) else {
                    break CloseReason::BadFrame;
                };
                match serde_json::from_slice(text.trim().as_bytes()) {
                    Ok(frame) => frame,
                    Err(_) => break CloseReason::BadFrame,
                }
            }
        };
        if hub.is_shutting_down() {
            break CloseReason::ShuttingDown;
        }

        let ClientFrame {
            id: frame_id,
            request_id,
            page_id,
            op,
        } = frame;
        let reply_err = |reason: &str| {
            Some(ServerFrame::Reply {
                id: frame_id,
                resp: RemoteResponse::err(reason),
            })
        };
        let reply = match op {
            ClientOp::Ping => Some(ServerFrame::Pong { id: frame_id }),
            ClientOp::Subscribe { topics } => {
                if page_id
                    .as_deref()
                    .is_some_and(|page_id| !super::requests::valid_page_id(page_id))
                {
                    reply_err("bad_page_id")
                } else if topics.len() > REMOTE_MAX_TOPICS {
                    reply_err("too_many_topics")
                } else {
                    let session = RemoteSessionRef {
                        session_id,
                        handle: Arc::clone(&handle),
                    };
                    let event_page_id = page_id.clone();
                    match session.admit_subscribe(page_id.as_deref(), || {
                        hub.admit_tracked(|settlement| {
                            emit(RemoteEvent::SessionSubscribe {
                                session: session.clone(),
                                frame_id,
                                page_id: event_page_id,
                                topics,
                                settlement,
                            })
                        })
                    }) {
                        SubscribeIngress::Accepted => None,
                        SubscribeIngress::Busy => reply_err("server_busy"),
                        SubscribeIngress::StalePage => reply_err("stale_page"),
                        SubscribeIngress::ShuttingDown => reply_err("shutting_down"),
                    }
                }
            }
            ClientOp::Unsubscribe { topics } => {
                if page_id
                    .as_deref()
                    .is_some_and(|page_id| !super::requests::valid_page_id(page_id))
                {
                    reply_err("bad_page_id")
                } else if topics.len() > REMOTE_MAX_TOPICS {
                    reply_err("too_many_topics")
                } else {
                    let session = RemoteSessionRef {
                        session_id,
                        handle: Arc::clone(&handle),
                    };
                    if session.unsubscribe_if_current(page_id.as_deref(), &topics) {
                        Some(ServerFrame::Reply {
                            id: frame_id,
                            resp: RemoteResponse::ok("unsubscribed".to_string()),
                        })
                    } else {
                        reply_err("stale_page")
                    }
                }
            }
            ClientOp::Command(command) => {
                if page_id
                    .as_deref()
                    .is_some_and(|page_id| !super::requests::valid_page_id(page_id))
                {
                    reply_err("bad_page_id")
                } else if !handle.page_is_current(page_id.as_deref()) {
                    reply_err("stale_page")
                } else if let Err(err) = command.validate() {
                    reply_err(err.reason())
                } else {
                    let origin = RemoteSessionScope::new(
                        RemoteSessionRef {
                            session_id,
                            handle: Arc::clone(&handle),
                        },
                        page_id,
                    );
                    let reply_timeout = tuning.command_reply_timeout(&command);
                    let session = RemoteSessionRef {
                        session_id,
                        handle: Arc::clone(&handle),
                    };
                    let request_key = if let Some(request_id) = request_id {
                        RequestKey::stable(request_id)
                    } else {
                        Some(RequestKey::Session {
                            session_id,
                            frame_id,
                        })
                    };
                    if let Some(request_key) = request_key {
                        if let Some(settlement) = hub.admit_tracked(std::convert::identity) {
                            let direct_reply = DirectSessionReply::new(
                                Arc::clone(&hub),
                                session,
                                frame_id,
                                Some(settlement),
                            );
                            let owner_command = command.clone();
                            let owner_origin = origin.clone();
                            let hub_for_admission = Arc::clone(&hub);
                            let emit_for_admission = Arc::clone(&emit);
                            let direct_for_owner = direct_reply.clone();
                            let execution = hub.requests.execute_with_replay_proof(
                                request_key,
                                &command,
                                reply_timeout,
                                move |retained_reply| {
                                    hub_for_admission
                                        .run_if_owner_admission_open(|| {
                                            let direct = direct_for_owner.clone();
                                            let reply = RemoteReply::direct(move |response| {
                                                let sent = direct.complete(response.clone());
                                                let retained =
                                                    retained_reply.send(response).is_ok();
                                                sent || retained
                                            });
                                            emit_for_admission(RemoteEvent::SessionCommand {
                                                command: owner_command,
                                                origin: owner_origin,
                                                reply,
                                            })
                                        })
                                        .unwrap_or(false)
                                },
                            );
                            tokio::pin!(execution);
                            let outcome = tokio::select! {
                                biased;
                                reason = handle.close.cancelled() => break reason,
                                outcome = &mut execution => outcome,
                            };
                            let _ = direct_reply.complete(outcome.response);
                        } else {
                            let _ =
                                DirectSessionReply::new(Arc::clone(&hub), session, frame_id, None)
                                    .complete(RemoteResponse::err("shutting_down"));
                        }
                    } else {
                        let _ = DirectSessionReply::new(Arc::clone(&hub), session, frame_id, None)
                            .complete(RemoteResponse::err("bad_request_id"));
                    }
                    None
                }
            }
        };

        if let Some(reply) = reply {
            let line = SessionLine::Raw(frame_line(&reply));
            if !handle.try_send_line(line) {
                break CloseReason::SlowConsumer;
            }
        }
    };

    handle.request_close(close_reason);
    hub.unregister(session_id);
    drop(handle);
    if timeout(tuning.write_timeout.saturating_mul(3), &mut writer.handle)
        .await
        .is_err()
    {
        writer.handle.abort();
        let _ = (&mut writer.handle).await;
    }
    Ok(())
}

async fn write_ack<W: tokio::io::AsyncWrite + Unpin>(
    write: &mut W,
    ack: &HelloAck,
    write_timeout: Duration,
) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(ack).unwrap_or_else(|_| b"{\"ok\":false}".to_vec());
    bytes.push(b'\n');
    match timeout(write_timeout, async {
        write.write_all(&bytes).await?;
        write.flush().await
    })
    .await
    {
        Ok(result) => result,
        Err(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "remote Hello Ack write timed out",
        )),
    }
}

#[cfg(test)]
#[path = "sessions/tests.rs"]
mod tests;
