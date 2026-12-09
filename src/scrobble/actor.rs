use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::AtomicU8;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use tokio::sync::mpsc::Receiver;

use super::lastfm::{LastfmClient, SCROBBLE_BATCH_MAX, SessionPoll};
use super::listenbrainz::ListenBrainzClient;
use super::monitor::{ScrobbleAction, ScrobbleMonitor};
use super::queue::{
    OPEN_SUBSONIC_QUEUE_CAP, QUEUE_CAP, QueueDropSummary, QueueEntry, QueueFile, QueueFlushLock,
    compact,
};
use super::service::{ScrobbleError, ScrobbleService, ScrobbleTrack, ServiceKind};
use super::{
    ObservationBatch, PendingCommands, ScrobbleHandle, ScrobbleSettings, ShutdownRequest,
    take_terminal_retry, wait_until_pending_drained,
};
use crate::util::backpressure::{SCROBBLE_CONTROL_QUEUE, SCROBBLE_QUEUE, bounded_channel};
use crate::util::delivery::DeliveryError;

mod open_subsonic_ack;
pub use open_subsonic_ack::OpenSubsonicSubmissionAck;
#[cfg(test)]
use open_subsonic_ack::{MARKER_ACK_IDLE, MARKER_ACK_QUEUED, OpenSubsonicMarkerAckStage};
use open_subsonic_ack::{OpenSubsonicMarkerAckRequest, PendingOpenSubsonicMarkerAcks};

const FLUSH_DEBOUNCE: Duration = Duration::from_secs(2);
const FLUSH_RETRY: Duration = Duration::from_secs(30);
const FLUSH_ON_START: Duration = Duration::from_secs(10);
const BACKOFF_STEPS: [Duration; 3] = [
    Duration::from_secs(60),
    Duration::from_secs(300),
    Duration::from_secs(900),
];
const AUTH_POLL: Duration = Duration::from_secs(5);
const AUTH_BUDGET: Duration = Duration::from_secs(300);
const STALL_NOTICE_EVERY: Duration = Duration::from_secs(3600);
/// Cap backoff when a large `Retry-After` would overflow `Instant + Duration`.
const MAX_SANE_BACKOFF: Duration = Duration::from_secs(3600);
const SHUTDOWN_FLUSH_BUDGET: Duration = Duration::from_secs(1);

pub enum ScrobbleCmd {
    Observe(Box<ObservationBatch>),
    Reconfigure(Box<ScrobbleSettings>),
    AuthStart,
}

// Omit Debug: `AuthDone` carries the session key.
#[allow(
    clippy::large_enum_variant,
    reason = "submission events cross a bounded channel and retaining the full track avoids a second allocation"
)]
pub enum ScrobbleEvent {
    AuthUrl(String),
    AuthDone {
        username: String,
        session_key: String,
    },
    AuthFailed(String),
    SessionInvalid(ServiceKind),
    QueueStalled {
        pending: usize,
    },
    QueueDropped {
        dropped: usize,
    },
    OpenSubsonic {
        event_id: String,
        kind: crate::open_subsonic::OpenSubsonicScrobbleKind,
        track: ScrobbleTrack,
        confirmation: Option<OpenSubsonicSubmissionAck>,
    },
}

type EventSink = Arc<dyn Fn(ScrobbleEvent) + Send + Sync>;

pub fn spawn(
    mut settings: ScrobbleSettings,
    emit: impl Fn(ScrobbleEvent) + Send + Sync + 'static,
) -> ScrobbleHandle {
    let (tx, rx) = bounded_channel(SCROBBLE_QUEUE);
    let (shutdown_tx, shutdown_rx) = bounded_channel(SCROBBLE_CONTROL_QUEUE);
    let pending = Arc::new(PendingCommands::default());
    let queue = if crate::persist::persistence_access().is_read_only() {
        // Secondary read-only process keeps an inert actor so shutdown works without touching durable state.
        settings.lastfm_app = None;
        settings.lastfm = None;
        settings.listenbrainz = None;
        settings.local_files = false;
        None
    } else {
        QueueFile::default_path().map(QueueFile::at)
    };
    let actor_thread = match spawn_actor_thread(
        rx,
        shutdown_rx,
        Arc::clone(&pending),
        settings,
        Arc::new(emit),
        queue,
    ) {
        Ok(actor_thread) => Some(actor_thread),
        Err(error) => {
            tracing::error!(error = %error, "failed to spawn isolated scrobble actor thread");
            None
        }
    };
    ScrobbleHandle::with_pending(tx, shutdown_tx, pending, actor_thread)
}

/// Dedicated OS thread keeps blocking fsync/compaction off the main Tokio runtime.
fn spawn_actor_thread(
    rx: Receiver<ScrobbleCmd>,
    shutdown_rx: Receiver<ShutdownRequest>,
    pending: Arc<PendingCommands>,
    settings: ScrobbleSettings,
    emit: EventSink,
    queue: Option<QueueFile>,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("ytt-scrobble-actor".to_owned())
        .stack_size(512 * 1024)
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    tracing::error!(error = %error, "failed to build scrobble actor runtime");
                    return;
                }
            };
            runtime.block_on(run_actor(rx, shutdown_rx, pending, settings, emit, queue));
        })
}

#[derive(Default)]
struct Health {
    auth_latched: bool,
    backoff_until: Option<Instant>,
    backoff_step: usize,
    invalid_notified: bool,
}

impl Health {
    fn ready(&self, now: Instant) -> bool {
        !self.auth_latched && self.backoff_until.is_none_or(|until| now >= until)
    }

    fn note_success(&mut self) {
        self.backoff_until = None;
        self.backoff_step = 0;
    }

    fn note_error(
        &mut self,
        kind: ServiceKind,
        err: &ScrobbleError,
        now: Instant,
    ) -> Option<ScrobbleEvent> {
        match err {
            ScrobbleError::Auth(_) => {
                self.auth_latched = true;
                if !self.invalid_notified {
                    self.invalid_notified = true;
                    return Some(ScrobbleEvent::SessionInvalid(kind));
                }
                None
            }
            ScrobbleError::RateLimited(after) => {
                let delay = after.unwrap_or(FLUSH_RETRY).max(Duration::from_secs(10));
                self.backoff_until = Some(
                    now.checked_add(delay)
                        .unwrap_or_else(|| now + MAX_SANE_BACKOFF),
                );
                None
            }
            ScrobbleError::Network(_) => {
                let step = BACKOFF_STEPS[self.backoff_step.min(BACKOFF_STEPS.len() - 1)];
                self.backoff_step = (self.backoff_step + 1).min(BACKOFF_STEPS.len() - 1);
                self.backoff_until = Some(now + step);
                None
            }
            ScrobbleError::Invalid(_) => None,
        }
    }

    fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Clone, PartialEq, Eq)]
struct CompactionAck {
    entry_id: String,
    service: ServiceKind,
}

struct PendingCompaction {
    acknowledgements: Vec<CompactionAck>,
    /// Holds the queue lock across rewrite retries so another process cannot resubmit acknowledged entries.
    lock: QueueFlushLock,
}

struct Actor {
    settings: ScrobbleSettings,
    emit: EventSink,
    monitor: ScrobbleMonitor,
    queue: Option<QueueFile>,
    http: Option<reqwest::Client>,
    lastfm: Option<LastfmClient>,
    lastfm_health: Health,
    listenbrainz: Option<ListenBrainzClient>,
    listenbrainz_health: Health,
    auth_task: Option<tokio::task::JoinHandle<()>>,
    next_flush: Option<Instant>,
    last_stall_notice: Option<Instant>,
    pending_appends: VecDeque<QueueEntry>,
    pending_generic_appends: usize,
    pending_open_subsonic_appends: usize,
    pending_append_lock: Option<QueueFlushLock>,
    pending_compaction: Option<PendingCompaction>,
    append_failure_active: bool,
    queue_read_failure_active: bool,
    dropped_total: usize,
    pending_queue_drop_outcome: Option<QueueDropSummary>,
    open_subsonic_ack_tx: tokio::sync::mpsc::Sender<OpenSubsonicMarkerAckRequest>,
    pending_open_subsonic_acks: HashMap<String, PendingOpenSubsonicMarkerAcks>,
    announced_open_subsonic: HashMap<String, Arc<AtomicBool>>,
    love_tasks: HashMap<(String, String), tokio::task::JoinHandle<()>>,
}

fn build_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(format!("yututui/{}", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap_or_default()
}

fn ensure_http_client(http: &mut Option<reqwest::Client>) -> &reqwest::Client {
    http.get_or_insert_with(build_http_client)
}

async fn run_actor(
    mut rx: Receiver<ScrobbleCmd>,
    mut shutdown_rx: Receiver<ShutdownRequest>,
    pending: Arc<PendingCommands>,
    settings: ScrobbleSettings,
    emit: EventSink,
    queue: Option<QueueFile>,
) {
    let (open_subsonic_ack_tx, mut open_subsonic_ack_rx) = bounded_channel(SCROBBLE_CONTROL_QUEUE);
    let mut http = None;
    let lastfm = lastfm_client(&mut http, &settings);
    let listenbrainz = listenbrainz_client(&mut http, &settings);
    let mut actor = Actor {
        lastfm,
        listenbrainz,
        settings,
        emit,
        monitor: ScrobbleMonitor::new(),
        queue,
        http,
        lastfm_health: Health::default(),
        listenbrainz_health: Health::default(),
        auth_task: None,
        next_flush: None,
        last_stall_notice: None,
        pending_appends: VecDeque::new(),
        pending_generic_appends: 0,
        pending_open_subsonic_appends: 0,
        pending_append_lock: None,
        pending_compaction: None,
        append_failure_active: false,
        queue_read_failure_active: false,
        dropped_total: 0,
        pending_queue_drop_outcome: None,
        open_subsonic_ack_tx,
        pending_open_subsonic_acks: HashMap::new(),
        announced_open_subsonic: HashMap::new(),
        love_tasks: HashMap::new(),
    };
    // Replay any existing queue file on start even without external services (may hold OpenSubsonic entries).
    if actor.queue.as_ref().is_some_and(|queue| {
        !matches!(
            std::fs::symlink_metadata(queue.path()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound
        )
    }) {
        actor.schedule_flush(FLUSH_ON_START);
    }

    loop {
        let deadline = actor.next_flush;
        tokio::select! {
            biased;
            shutdown = shutdown_rx.recv() => match shutdown {
                Some(done) => {
                    finish_shutdown(&mut actor, &mut rx, &pending, Some(done)).await;
                    break;
                }
                None => {
                    finish_shutdown(&mut actor, &mut rx, &pending, None).await;
                    break;
                }
            },
            acknowledgement = open_subsonic_ack_rx.recv() => {
                if let Some(event_id) = acknowledgement {
                    actor.confirm_open_subsonic_submission(event_id);
                }
            },
            cmd = rx.recv(), if actor.accepts_command_ingress() => match cmd {
                None => break,
                Some(ScrobbleCmd::Observe(obs)) => {
                    // Commit durable scrobbles before awaiting ephemeral NowPlaying so shutdown only cancels NowPlaying.
                    let now_playing = actor.record_observation_batch(*obs);
                    let mut interrupted = None;
                    for track in now_playing {
                        interrupted = tokio::select! {
                            biased;
                            shutdown = shutdown_rx.recv() => Some(shutdown),
                            () = actor.send_now_playing(track) => None,
                        };
                        if interrupted.is_some() {
                            break;
                        }
                    }
                    match interrupted {
                        Some(Some(done)) => {
                            finish_shutdown(&mut actor, &mut rx, &pending, Some(done)).await;
                            break;
                        }
                        Some(None) => {
                            finish_shutdown(&mut actor, &mut rx, &pending, None).await;
                            break;
                        }
                        None => {}
                    }
                }
                Some(ScrobbleCmd::Reconfigure(settings)) => actor.reconfigure(*settings),
                Some(ScrobbleCmd::AuthStart) => actor.start_auth(),
            },
            _ = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now).into()),
                if deadline.is_some() => {
                    let interrupted = tokio::select! {
                        biased;
                        shutdown = shutdown_rx.recv() => Some(shutdown),
                        result = actor.flush() => {
                            if let Err(error) = result {
                                tracing::debug!(
                                    delivery_outcome = error.reason(),
                                    "scrobble queue flush remains pending"
                                );
                            }
                            None
                        },
                    };
                    match interrupted {
                        Some(Some(done)) => {
                            finish_shutdown(&mut actor, &mut rx, &pending, Some(done)).await;
                            break;
                        }
                        Some(None) => {
                            finish_shutdown(&mut actor, &mut rx, &pending, None).await;
                            break;
                        }
                        None => {}
                    }
                },
        }
    }
}

async fn finish_shutdown(
    actor: &mut Actor,
    rx: &mut Receiver<ScrobbleCmd>,
    pending: &PendingCommands,
    request: Option<ShutdownRequest>,
) {
    let shutdown_started = Instant::now();
    let done = request.map(|request| request.done);
    loop {
        tokio::select! {
            biased;
            result = wait_until_pending_drained(pending) => {
                if let Err(error) = result {
                    tracing::warn!(%error, "scrobble shutdown admission barrier failed");
                }
                break;
            }
            command = rx.recv() => match command {
                Some(command) => record_shutdown_command(actor, command),
                None => break,
            },
        }
    }
    rx.close();
    while let Some(cmd) = rx.recv().await {
        record_shutdown_command(actor, cmd);
    }
    if let Some(observation) = take_terminal_retry(pending) {
        record_shutdown_command(actor, ScrobbleCmd::Observe(observation));
    }

    let remaining = SHUTDOWN_FLUSH_BUDGET.saturating_sub(shutdown_started.elapsed());
    let mut outcome = if remaining.is_zero() {
        Err(DeliveryError::Busy)
    } else {
        match tokio::time::timeout(remaining, actor.flush()).await {
            Ok(result) => result,
            Err(_) => Err(DeliveryError::Busy),
        }
    };
    if outcome.is_ok() && actor.has_pending_durability() {
        outcome = Err(DeliveryError::Saturated);
    }

    let elapsed = shutdown_started.elapsed();
    if let Err(error) = &outcome {
        tracing::warn!(
            elapsed_ms = elapsed.as_millis(),
            delivery_outcome = error.reason(),
            pending_appends = actor.pending_appends.len(),
            append_lock_held = actor.pending_append_lock.is_some(),
            compaction_lock_held = actor.pending_compaction.is_some(),
            "scrobble shutdown could not confirm all queue durability; in-memory appends may be lost on exit"
        );
    } else if elapsed > SHUTDOWN_FLUSH_BUDGET {
        tracing::warn!(
            elapsed_ms = elapsed.as_millis(),
            "scrobble shutdown confirmed durability after its internal budget"
        );
    }
    if let Some(done) = done {
        let _ = done.send(outcome);
    }
}

fn record_shutdown_command(actor: &mut Actor, command: ScrobbleCmd) {
    match command {
        ScrobbleCmd::Observe(obs) => {
            let _now_playing = actor.record_observation_batch(*obs);
        }
        ScrobbleCmd::Reconfigure(settings) => actor.reconfigure(*settings),
        ScrobbleCmd::AuthStart => {}
    }
}

fn lastfm_client(
    http: &mut Option<reqwest::Client>,
    settings: &ScrobbleSettings,
) -> Option<LastfmClient> {
    let app = settings.lastfm_app.as_ref()?;
    let session = settings.lastfm.as_ref()?;
    Some(LastfmClient::new(
        ensure_http_client(http).clone(),
        app.api_key.clone(),
        app.api_secret.clone(),
        Some(session.session_key.clone()),
    ))
}

fn listenbrainz_client(
    http: &mut Option<reqwest::Client>,
    settings: &ScrobbleSettings,
) -> Option<ListenBrainzClient> {
    let session = settings.listenbrainz.as_ref()?;
    Some(ListenBrainzClient::new(
        ensure_http_client(http).clone(),
        session.token.clone(),
        session.api_url.clone(),
    ))
}

fn emit_queue_drop(dropped_total: &mut usize, emit: &EventSink, dropped: usize) {
    *dropped_total = dropped_total.saturating_add(dropped);
    emit(ScrobbleEvent::QueueDropped {
        dropped: *dropped_total,
    });
}

fn publish_queue_drop(dropped_total: &mut usize, emit: &EventSink, dropped: &QueueDropSummary) {
    tracing::warn!(
        generic_dropped = dropped.generic_dropped(),
        open_subsonic_dropped = dropped.open_subsonic_dropped(),
        "scrobble queue exceeded a retention cap; dropped eligible markers"
    );
    emit_queue_drop(dropped_total, emit, dropped.affected_entries());
}

fn announce_open_subsonic_submission(
    emit: &EventSink,
    acknowledgement_tx: &tokio::sync::mpsc::Sender<OpenSubsonicMarkerAckRequest>,
    announced: &mut HashMap<String, Arc<AtomicBool>>,
    entry: &QueueEntry,
) {
    if !entry.open_subsonic_pending
        || !entry.open_subsonic_handoff_started
        || entry.open_subsonic_item.is_none()
    {
        return;
    }
    let (deferred_submission, should_emit) = match announced.entry(entry.id.clone()) {
        std::collections::hash_map::Entry::Vacant(slot) => {
            let signal = Arc::new(AtomicBool::new(false));
            slot.insert(Arc::clone(&signal));
            (signal, true)
        }
        std::collections::hash_map::Entry::Occupied(slot) => {
            let signal = Arc::clone(slot.get());
            let retry = signal.swap(false, Ordering::AcqRel);
            (signal, retry)
        }
    };
    if !should_emit {
        return;
    }
    (emit)(ScrobbleEvent::OpenSubsonic {
        event_id: entry.id.clone(),
        kind: crate::open_subsonic::OpenSubsonicScrobbleKind::Submission,
        track: entry.to_track(),
        confirmation: Some(OpenSubsonicSubmissionAck::with_bridge_marker_state(
            entry.id.clone(),
            acknowledgement_tx.clone(),
            entry.open_subsonic_bridge_durable,
            deferred_submission,
        )),
    });
}

fn prune_announced_open_subsonic(
    announced: &mut HashMap<String, Arc<AtomicBool>>,
    durable_entries: &[QueueEntry],
) {
    let pending = durable_entries
        .iter()
        .filter(|entry| entry.open_subsonic_pending)
        .map(|entry| entry.id.as_str())
        .collect::<HashSet<_>>();
    announced.retain(|event_id, _| pending.contains(event_id.as_str()));
    debug_assert!(announced.len() <= OPEN_SUBSONIC_QUEUE_CAP);
}

impl Actor {
    fn accepts_command_ingress(&self) -> bool {
        self.pending_generic_appends <= QUEUE_CAP
            && self.pending_open_subsonic_appends <= OPEN_SUBSONIC_QUEUE_CAP
    }

    fn record_observation_batch(&mut self, batch: ObservationBatch) -> Vec<ScrobbleTrack> {
        let (first, tail) = batch.into_parts();
        let mut actions = self.monitor.observe(&first, self.settings.local_files);
        if let Some((latest, preserved_credit)) = tail {
            actions.extend(self.monitor.observe_with_preserved_credit(
                &latest,
                self.settings.local_files,
                preserved_credit,
            ));
        }
        self.record_durable_actions(actions)
    }

    fn record_durable_actions(&mut self, actions: Vec<ScrobbleAction>) -> Vec<ScrobbleTrack> {
        let mut now_playing = Vec::new();
        for action in actions {
            match action {
                ScrobbleAction::NowPlaying(track) => {
                    self.emit_open_subsonic_now_playing(&track);
                    now_playing.push(track);
                }
                ScrobbleAction::Scrobble(track) => {
                    self.enqueue_scrobble(track);
                }
                ScrobbleAction::Love {
                    artist,
                    title,
                    love,
                } => self.send_love(artist, title, love),
            }
        }
        now_playing
    }

    fn emit_open_subsonic_now_playing(&self, track: &ScrobbleTrack) {
        if track.open_subsonic_item.is_some() {
            (self.emit)(ScrobbleEvent::OpenSubsonic {
                event_id: super::queue::next_event_id(track.started_unix),
                kind: crate::open_subsonic::OpenSubsonicScrobbleKind::NowPlaying,
                track: track.clone(),
                confirmation: None,
            });
        }
    }

    fn confirm_open_subsonic_submission(&mut self, request: OpenSubsonicMarkerAckRequest) {
        let event_id = request.event_id.clone();
        if !self.pending_open_subsonic_acks.contains_key(&event_id)
            && self.pending_open_subsonic_acks.len() >= OPEN_SUBSONIC_QUEUE_CAP
        {
            tracing::warn!(
                capacity = OPEN_SUBSONIC_QUEUE_CAP,
                "music server acknowledgement hand-off is full; durable marker remains queued"
            );
            request.retry();
        } else {
            self.pending_open_subsonic_acks
                .entry(event_id)
                .or_default()
                .push(request);
        }
        self.schedule_flush(Duration::ZERO);
    }

    async fn send_now_playing(&mut self, track: ScrobbleTrack) {
        let now = Instant::now();
        if let Some(client) = &self.lastfm
            && self.lastfm_health.ready(now)
            && let Err(e) = client.now_playing(&track).await
        {
            tracing::debug!(error = %e, "last.fm now-playing failed");
            if let Some(event) = self.lastfm_health.note_error(ServiceKind::Lastfm, &e, now) {
                (self.emit)(event);
            }
        }
        if let Some(client) = &self.listenbrainz
            && self.listenbrainz_health.ready(now)
            && let Err(e) = client.now_playing(&track).await
        {
            tracing::debug!(error = %e, "listenbrainz playing-now failed");
            if let Some(event) =
                self.listenbrainz_health
                    .note_error(ServiceKind::ListenBrainz, &e, now)
            {
                (self.emit)(event);
            }
        }
    }

    fn enqueue_scrobble(&mut self, mut track: ScrobbleTrack) {
        let mut pending = Vec::new();
        if self.settings.lastfm.is_some() {
            pending.push(ServiceKind::Lastfm);
        }
        if self.settings.listenbrainz.is_some() {
            pending.push(ServiceKind::ListenBrainz);
        }
        let Some(_queue) = &self.queue else { return };
        if pending.is_empty() && track.open_subsonic_item.is_none() {
            return;
        }
        // Last.fm rejects future timestamps.
        let now_unix = crate::signals::unix_now();
        if track.started_unix > now_unix + 60 {
            track.started_unix = now_unix - 1;
        }
        self.retain_pending_append(QueueEntry::from_track(&track, pending));
        let _ = self.retry_pending_appends();
    }

    fn retain_pending_append(&mut self, entry: QueueEntry) {
        if entry.has_pending_delivery() {
            self.pending_generic_appends += usize::from(!entry.pending.is_empty());
            self.pending_open_subsonic_appends += usize::from(entry.open_subsonic_pending);
            self.pending_appends.push_back(entry);
        }
    }

    fn retry_pending_appends(&mut self) -> Result<(), DeliveryError> {
        let generic_excess = self.pending_generic_appends.saturating_sub(QUEUE_CAP);
        let exact_excess = self
            .pending_open_subsonic_appends
            .saturating_sub(OPEN_SUBSONIC_QUEUE_CAP);
        if generic_excess > 0 || exact_excess > 0 {
            if self.pending_append_lock.is_none() {
                let lock = match self
                    .queue
                    .as_ref()
                    .expect("pending appends require a durable queue")
                    .try_lock_result()
                {
                    Ok(Some(lock)) => lock,
                    Ok(None) => {
                        self.note_append_failure(None);
                        return Err(DeliveryError::Busy);
                    }
                    Err(error) => {
                        self.note_append_failure(Some(&error));
                        return Err(DeliveryError::Saturated);
                    }
                };
                self.pending_append_lock = Some(lock);
            }
            let mut dropped = QueueDropSummary::default();
            let generic_ids = self
                .pending_appends
                .iter()
                .filter(|entry| !entry.pending.is_empty())
                .take(generic_excess)
                .map(|entry| entry.id.clone())
                .collect::<HashSet<_>>();
            for entry_id in &generic_ids {
                dropped.note_generic(entry_id);
            }
            let exact_ids = self
                .pending_appends
                .iter()
                .rev()
                .filter(|entry| entry.open_subsonic_pending && !entry.open_subsonic_handoff_started)
                .take(exact_excess)
                .map(|entry| entry.id.clone())
                .collect::<HashSet<_>>();
            for entry_id in &exact_ids {
                dropped.note_open_subsonic(entry_id);
            }
            if generic_ids.len() != generic_excess || exact_ids.len() != exact_excess {
                tracing::error!(
                    generic_excess,
                    generic_eligible = generic_ids.len(),
                    excess = exact_excess,
                    eligible = exact_ids.len(),
                    "protected pending delivery marker cannot be evicted from append memory"
                );
                self.note_append_failure(None);
                return Err(DeliveryError::Saturated);
            }
            let audit = self
                .queue
                .as_ref()
                .expect("pending appends require a durable queue")
                .record_drop_audit_locked(
                    &dropped,
                    crate::signals::unix_now(),
                    self.pending_append_lock
                        .as_ref()
                        .expect("pending overflow audit owns the queue lock"),
                );
            if let Err(error) = audit {
                self.note_append_failure(Some(&error));
                return Err(DeliveryError::Saturated);
            }
            for entry in &mut self.pending_appends {
                if generic_ids.contains(&entry.id) {
                    entry.pending.clear();
                }
                if exact_ids.contains(&entry.id) {
                    entry.open_subsonic_pending = false;
                    entry.open_subsonic_handoff_started = false;
                    entry.open_subsonic_bridge_durable = false;
                }
            }
            self.pending_appends
                .retain(QueueEntry::has_pending_delivery);
            self.pending_generic_appends = self
                .pending_appends
                .iter()
                .filter(|entry| !entry.pending.is_empty())
                .count();
            self.pending_open_subsonic_appends = self
                .pending_appends
                .iter()
                .filter(|entry| entry.open_subsonic_pending)
                .count();
            publish_queue_drop(&mut self.dropped_total, &self.emit, &dropped);
        }

        let mut appended = 0usize;
        while let Some(entry) = self.pending_appends.front().cloned() {
            if self.pending_append_lock.is_none() {
                let lock = match self
                    .queue
                    .as_ref()
                    .expect("pending appends require a durable queue")
                    .try_lock_result()
                {
                    Ok(Some(lock)) => lock,
                    Ok(None) => {
                        self.note_append_failure(None);
                        return Err(DeliveryError::Busy);
                    }
                    Err(error) => {
                        self.note_append_failure(Some(&error));
                        return Err(DeliveryError::Saturated);
                    }
                };
                self.pending_append_lock = Some(lock);
            }
            let result = self
                .queue
                .as_ref()
                .expect("pending appends require a durable queue")
                .append_locked(
                    &entry,
                    self.pending_append_lock
                        .as_ref()
                        .expect("append retry owns queue lock"),
                );
            match result {
                Ok(()) => {
                    let appended_entry = self
                        .pending_appends
                        .pop_front()
                        .expect("the appended entry remains at the queue front");
                    self.pending_generic_appends = self
                        .pending_generic_appends
                        .saturating_sub(usize::from(!appended_entry.pending.is_empty()));
                    self.pending_open_subsonic_appends = self
                        .pending_open_subsonic_appends
                        .saturating_sub(usize::from(appended_entry.open_subsonic_pending));
                    self.pending_append_lock = None;
                    appended += 1;
                }
                Err(error) => {
                    self.note_append_failure(Some(&error));
                    return Err(DeliveryError::Saturated);
                }
            }
        }

        self.pending_append_lock = None;
        if appended > 0 {
            self.schedule_flush(FLUSH_DEBOUNCE);
        }
        if self.append_failure_active {
            self.append_failure_active = false;
            (self.emit)(ScrobbleEvent::QueueStalled { pending: 0 });
        }
        Ok(())
    }

    fn note_append_failure(&mut self, error: Option<&std::io::Error>) {
        if let Some(error) = error {
            tracing::warn!(
                error = %error,
                pending = self.pending_appends.len(),
                lock_held = self.pending_append_lock.is_some(),
                "failed to append scrobble queue entry; retained for retry"
            );
        } else {
            tracing::debug!(
                pending = self.pending_appends.len(),
                "scrobble append waits for queue ownership"
            );
        }
        if !self.append_failure_active {
            self.append_failure_active = true;
            (self.emit)(ScrobbleEvent::QueueStalled {
                pending: self.pending_appends.len(),
            });
        }
        self.schedule_flush(FLUSH_RETRY);
    }

    fn send_love(&mut self, artist: String, title: String, love: bool) {
        let Some(session) = &self.settings.lastfm else {
            return;
        };
        if !session.love_sync {
            return;
        }
        let Some(client) = self.lastfm.clone() else {
            return;
        };
        self.love_tasks.retain(|_, h| !h.is_finished());
        let key = (artist.clone(), title.clone());
        if let Some(prev) = self.love_tasks.remove(&key) {
            prev.abort();
        }
        let handle = tokio::spawn(async move {
            for attempt in 0..3u32 {
                match client.love(&artist, &title, love).await {
                    Ok(()) => return,
                    Err(ScrobbleError::Network(_) | ScrobbleError::RateLimited(_))
                        if attempt < 2 =>
                    {
                        tokio::time::sleep(Duration::from_secs(5 << attempt)).await;
                    }
                    Err(e) => {
                        tracing::info!(error = %e, love, "last.fm love sync failed");
                        return;
                    }
                }
            }
        });
        self.love_tasks.insert(key, handle);
    }

    fn reconfigure(&mut self, settings: ScrobbleSettings) {
        self.settings = settings;
        self.lastfm = lastfm_client(&mut self.http, &self.settings);
        self.listenbrainz = listenbrainz_client(&mut self.http, &self.settings);
        self.lastfm_health.reset();
        self.listenbrainz_health.reset();
        if self.settings.any_active() || !self.pending_appends.is_empty() {
            self.schedule_flush(FLUSH_DEBOUNCE);
        }
    }

    fn start_auth(&mut self) {
        if self.auth_task.as_ref().is_some_and(|t| !t.is_finished()) {
            return;
        }
        let Some(app) = self.settings.lastfm_app.clone() else {
            (self.emit)(ScrobbleEvent::AuthFailed(
                "app credentials missing (scrobble.lastfm.api_key/api_secret)".to_owned(),
            ));
            return;
        };
        let client = LastfmClient::new(
            ensure_http_client(&mut self.http).clone(),
            app.api_key,
            app.api_secret,
            None,
        );
        let emit = Arc::clone(&self.emit);
        self.auth_task = Some(tokio::spawn(async move {
            let token = match client.get_token().await {
                Ok(t) => t,
                Err(e) => {
                    emit(ScrobbleEvent::AuthFailed(e.to_string()));
                    return;
                }
            };
            emit(ScrobbleEvent::AuthUrl(client.auth_url(&token)));
            let deadline = Instant::now() + AUTH_BUDGET;
            loop {
                tokio::time::sleep(AUTH_POLL).await;
                if Instant::now() >= deadline {
                    emit(ScrobbleEvent::AuthFailed(
                        "authorization timed out".to_owned(),
                    ));
                    return;
                }
                match client.get_session(&token).await {
                    Ok(SessionPoll::Pending) => {}
                    Ok(SessionPoll::Granted { key, username }) => {
                        emit(ScrobbleEvent::AuthDone {
                            username,
                            session_key: key,
                        });
                        return;
                    }
                    Err(ScrobbleError::Network(_) | ScrobbleError::RateLimited(_)) => {}
                    Err(e) => {
                        emit(ScrobbleEvent::AuthFailed(e.to_string()));
                        return;
                    }
                }
            }
        }));
    }

    fn schedule_flush(&mut self, after: Duration) {
        let at = Instant::now() + after;
        self.next_flush = Some(self.next_flush.map_or(at, |cur| cur.min(at)));
    }

    fn has_pending_durability(&self) -> bool {
        !self.pending_appends.is_empty()
            || self.pending_append_lock.is_some()
            || self.pending_compaction.is_some()
    }

    async fn flush(&mut self) -> Result<(), DeliveryError> {
        self.next_flush = None;
        if self.pending_compaction.is_some() {
            let retry = {
                let queue = self
                    .queue
                    .as_ref()
                    .expect("pending compaction requires a durable queue");
                let pending = self
                    .pending_compaction
                    .as_mut()
                    .expect("checked pending compaction");
                retry_pending_compaction(queue, &pending.lock, &mut pending.acknowledgements)
            };
            if let Err(error) = retry {
                tracing::warn!(error = %error, "failed to retry acknowledged scrobble compaction");
                self.schedule_flush(FLUSH_RETRY);
                return Err(DeliveryError::Saturated);
            }
            self.pending_compaction = None;
        }

        // Release any retained compaction lock above first; `retry_pending_appends` acquires the same lock.
        self.retry_pending_appends()?;
        debug_assert!(self.pending_appends.is_empty());
        debug_assert!(self.pending_append_lock.is_none());
        let Some(queue) = &self.queue else {
            return if self.has_pending_durability() {
                Err(DeliveryError::Saturated)
            } else {
                Ok(())
            };
        };

        let lock = match queue.try_lock_result() {
            Ok(Some(lock)) => lock,
            Ok(None) => {
                self.schedule_flush(FLUSH_RETRY);
                return Err(DeliveryError::Busy);
            }
            Err(error) => {
                tracing::warn!(error = %error, "failed to acquire scrobble queue lock");
                self.schedule_flush(FLUSH_RETRY);
                return Err(DeliveryError::Saturated);
            }
        };
        let loaded = queue.load();
        if loaded.read_failed {
            if !self.queue_read_failure_active {
                self.queue_read_failure_active = true;
                (self.emit)(ScrobbleEvent::QueueStalled { pending: 1 });
            }
            self.schedule_flush(FLUSH_RETRY);
            return Err(DeliveryError::Saturated);
        }
        if self.queue_read_failure_active {
            self.queue_read_failure_active = false;
            (self.emit)(ScrobbleEvent::QueueStalled { pending: 0 });
        }
        if loaded.corrupt > 0 {
            tracing::warn!(corrupt = loaded.corrupt, "scrobble queue had corrupt lines");
        }
        let mut entries = loaded.entries;
        if let Some(pending) = self.pending_queue_drop_outcome.take()
            && pending.is_installed_in(&entries)
        {
            publish_queue_drop(&mut self.dropped_total, &self.emit, &pending);
        }
        let applying_open_subsonic_acks = !self.pending_open_subsonic_acks.is_empty();
        let mut scope_retirements = QueueDropSummary::default();
        for entry in &entries {
            if entry.open_subsonic_pending
                && self
                    .pending_open_subsonic_acks
                    .get(&entry.id)
                    .is_some_and(|acks| !acks.scope_retired.is_empty())
            {
                scope_retirements.note_scope_retired(&entry.id);
            }
        }
        if !scope_retirements.is_empty()
            && let Err(error) = queue.record_drop_audit_locked(
                &scope_retirements,
                crate::signals::unix_now(),
                &lock,
            )
        {
            tracing::warn!(
                error = %error,
                retired = scope_retirements.scope_retired(),
                "failed to persist retired music-server scope audit; source markers left intact"
            );
            self.schedule_flush(FLUSH_RETRY);
            return Err(DeliveryError::Saturated);
        }
        let invalid_source_ack = entries.iter().any(|entry| {
            entry.open_subsonic_pending
                && !entry.open_subsonic_bridge_durable
                && self
                    .pending_open_subsonic_acks
                    .get(&entry.id)
                    .is_some_and(|acks| {
                        acks.scope_retired.is_empty() && !acks.source_acknowledged.is_empty()
                    })
        });
        if invalid_source_ack {
            for (_, acknowledgements) in self.pending_open_subsonic_acks.drain() {
                acknowledgements.retry();
            }
            tracing::warn!(
                "music server source acknowledgement arrived before its intermediate marker"
            );
            self.schedule_flush(FLUSH_RETRY);
            return Err(DeliveryError::Saturated);
        }
        for entry in &mut entries {
            let Some(acknowledgements) = self.pending_open_subsonic_acks.get(&entry.id) else {
                continue;
            };
            if entry.open_subsonic_pending && !acknowledgements.scope_retired.is_empty() {
                entry.open_subsonic_pending = false;
                entry.open_subsonic_handoff_started = false;
                entry.open_subsonic_bridge_durable = false;
                continue;
            }
            if entry.open_subsonic_pending && !acknowledgements.bridge_queued.is_empty() {
                entry.open_subsonic_handoff_started = true;
                entry.open_subsonic_bridge_durable = true;
            }
            if entry.open_subsonic_pending && !acknowledgements.source_acknowledged.is_empty() {
                entry.open_subsonic_pending = false;
                entry.open_subsonic_handoff_started = false;
                entry.open_subsonic_bridge_durable = false;
            }
        }
        let now_unix = crate::signals::unix_now();
        let (mut entries, capped) = compact(entries, now_unix);
        if !capped.is_empty()
            && let Err(error) = queue.record_drop_audit_locked(&capped, now_unix, &lock)
        {
            tracing::warn!(
                error = %error,
                "failed to persist scrobble retention loss audit; queue left intact"
            );
            self.schedule_flush(FLUSH_RETRY);
            return Err(DeliveryError::Saturated);
        }
        let mut started_handoffs = false;
        for entry in &mut entries {
            if entry.open_subsonic_pending && !entry.open_subsonic_handoff_started {
                entry.open_subsonic_handoff_started = true;
                started_handoffs = true;
            }
        }
        if applying_open_subsonic_acks || !capped.is_empty() || started_handoffs {
            // Persist handoff state before emitting to the bridge so crashes keep compaction protection.
            if let Err(error) = queue.rewrite_locked(&entries, &lock) {
                if !capped.is_empty() {
                    self.pending_queue_drop_outcome = Some(capped.clone());
                }
                tracing::warn!(
                    error = %error,
                    "failed to persist music server playback handoff state"
                );
                self.schedule_flush(FLUSH_RETRY);
                return Err(DeliveryError::Saturated);
            }
            if !capped.is_empty() {
                publish_queue_drop(&mut self.dropped_total, &self.emit, &capped);
            }
            prune_announced_open_subsonic(&mut self.announced_open_subsonic, &entries);
            for (_, acknowledgements) in self.pending_open_subsonic_acks.drain() {
                acknowledgements.mark_durable();
            }
        }
        for entry in &entries {
            announce_open_subsonic_submission(
                &self.emit,
                &self.open_subsonic_ack_tx,
                &mut self.announced_open_subsonic,
                entry,
            );
        }

        if let Some(client) = self.lastfm.clone()
            && self.lastfm_health.ready(Instant::now())
            && let Some(pending) = flush_service(
                &client,
                &mut entries,
                queue,
                &lock,
                &mut self.lastfm_health,
                &self.emit,
            )
            .await
        {
            self.pending_compaction = Some(PendingCompaction {
                acknowledgements: pending,
                lock,
            });
            self.schedule_flush(FLUSH_RETRY);
            return Err(DeliveryError::Saturated);
        }
        if let Some(client) = self.listenbrainz.clone()
            && self.listenbrainz_health.ready(Instant::now())
            && let Some(pending) = flush_service(
                &client,
                &mut entries,
                queue,
                &lock,
                &mut self.listenbrainz_health,
                &self.emit,
            )
            .await
        {
            self.pending_compaction = Some(PendingCompaction {
                acknowledgements: pending,
                lock,
            });
            self.schedule_flush(FLUSH_RETRY);
            return Err(DeliveryError::Saturated);
        }

        if let Err(e) = queue.rewrite_locked(&entries, &lock) {
            tracing::warn!(error = %e, "failed to rewrite scrobble queue");
            self.schedule_flush(FLUSH_RETRY);
            return Err(DeliveryError::Saturated);
        }
        prune_announced_open_subsonic(&mut self.announced_open_subsonic, &entries);
        for (_, acknowledgements) in self.pending_open_subsonic_acks.drain() {
            acknowledgements.mark_durable();
        }
        let exact_pending = entries.iter().any(|entry| entry.open_subsonic_pending);
        let external_pending = entries.iter().any(|entry| !entry.pending.is_empty());
        if exact_pending || (external_pending && self.settings.any_active()) {
            self.schedule_flush(FLUSH_RETRY);
        }
        let pending = entries.len();
        if external_pending && self.settings.any_active() {
            let notice_due = self
                .last_stall_notice
                .is_none_or(|t| t.elapsed() >= STALL_NOTICE_EVERY);
            let all_latched = (self.lastfm.is_none() || self.lastfm_health.auth_latched)
                && (self.listenbrainz.is_none() || self.listenbrainz_health.auth_latched);
            if notice_due && all_latched {
                self.last_stall_notice = Some(Instant::now());
                (self.emit)(ScrobbleEvent::QueueStalled { pending });
            }
        }
        Ok(())
    }
}

async fn flush_service<S: ScrobbleService>(
    service: &S,
    entries: &mut Vec<QueueEntry>,
    queue: &QueueFile,
    lock: &QueueFlushLock,
    health: &mut Health,
    emit: &EventSink,
) -> Option<Vec<CompactionAck>> {
    let kind = service.kind();
    loop {
        let mut chunk_ids = Vec::new();
        let mut tracks = Vec::new();
        for e in entries.iter() {
            if e.pending.contains(&kind) {
                chunk_ids.push(e.id.clone());
                tracks.push(e.to_track());
                if tracks.len() == SCROBBLE_BATCH_MAX {
                    break;
                }
            }
        }
        if tracks.is_empty() {
            health.note_success();
            return None;
        }
        let delivered = match service.scrobble_batch(&tracks).await {
            Ok(()) => true,
            Err(ScrobbleError::Invalid(msg)) => {
                tracing::info!(error = %msg, service = kind.label(), "scrobbles rejected as invalid; dropping");
                true
            }
            Err(e) => {
                tracing::info!(error = %e, service = kind.label(), "scrobble delivery failed; will retry");
                if let Some(event) = health.note_error(kind, &e, Instant::now()) {
                    emit(event);
                }
                false
            }
        };
        if !delivered {
            return None;
        }
        let acknowledgements: Vec<CompactionAck> = chunk_ids
            .iter()
            .map(|entry_id| CompactionAck {
                entry_id: entry_id.clone(),
                service: kind,
            })
            .collect();
        for e in entries.iter_mut() {
            if chunk_ids.contains(&e.id) {
                e.pending.retain(|s| *s != kind);
            }
        }
        entries.retain(QueueEntry::has_pending_delivery);
        if let Err(e) = queue.rewrite_locked(entries, lock) {
            tracing::warn!(error = %e, "failed to compact scrobble queue after chunk");
            return Some(acknowledgements);
        }
    }
}

fn apply_compaction_acks(entries: &mut Vec<QueueEntry>, acknowledgements: &[CompactionAck]) {
    for entry in entries.iter_mut() {
        for acknowledgement in acknowledgements {
            if entry.id == acknowledgement.entry_id {
                entry
                    .pending
                    .retain(|service| *service != acknowledgement.service);
            }
        }
    }
    entries.retain(QueueEntry::has_pending_delivery);
}

fn retry_pending_compaction(
    queue: &QueueFile,
    lock: &QueueFlushLock,
    acknowledgements: &mut Vec<CompactionAck>,
) -> std::io::Result<()> {
    let loaded = queue.load();
    if loaded.read_failed {
        return Err(std::io::Error::other(
            "scrobble queue unreadable during acknowledged compaction retry",
        ));
    }
    let mut entries = loaded.entries;
    apply_compaction_acks(&mut entries, acknowledgements);
    queue.rewrite_locked(&entries, lock)?;
    acknowledgements.clear();
    Ok(())
}

#[cfg(test)]
mod tests;
