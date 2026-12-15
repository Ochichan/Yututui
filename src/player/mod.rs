mod audio;
pub mod backend;
pub(crate) mod cache_budget;
pub(crate) mod cache_runtime;
pub mod cache_support;
pub(crate) mod decks;
pub(crate) mod diagnostics;
pub mod guardian;
pub mod ipc;
pub mod lifetime;
pub mod long_form_seek;
pub mod mpv;
mod mpv_probe_cache;
pub(crate) mod pending;
pub mod proto;
pub(crate) mod range_cache;
pub mod recovery;
pub mod video;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use anyhow::{Context, Result};
use serde_json::Value;
use tokio::sync::mpsc::{self, Sender};

use crate::util::delivery::{DeliveryError, DeliveryReceipt, DeliveryResult};
use crate::util::process_guard::ChildTreeGuard;

pub use audio::AudioDevice;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SeekPrecision {
    InteractiveFast,
    Exact,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub title: String,
    pub start_secs: f64,
}

/// mpv omits `chapter-list` on chapterless tracks; return empty when stored for another track.
pub fn chapters_for_track<'a>(
    list: &'a [Chapter],
    stored_for: Option<&str>,
    loaded: Option<&str>,
) -> &'a [Chapter] {
    match stored_for {
        Some(stored_for) if Some(stored_for) != loaded => &[],
        _ => list,
    }
}

/// Uses mpv's literal `"no"` to clear bounds because mpv preserves A-B loops across `loadfile`.
pub fn ab_loop_commands(state: yututui_core::ab_loop::AbLoopState) -> Vec<PlayerCmd> {
    let (a, b) = state.mpv_bounds();
    let prop = |name: &str, bound: Option<f64>| PlayerCmd::SetProperty {
        name: name.to_owned(),
        value: match bound {
            Some(secs) => serde_json::Value::from(secs),
            None => serde_json::Value::String("no".to_owned()),
        },
    };
    vec![prop("ab-loop-a", a), prop("ab-loop-b", b)]
}

pub mod chapter_policy {
    pub const MAX_CHAPTERS: usize = 200;
    pub const MIN_CHAPTER_SECS: f64 = 1.0;
}

/// Owner-known live/VOD flag since mpv cannot distinguish finite DVR/radio streams from VOD.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MediaSourceContext {
    OnDemand,
    Live,
}

impl MediaSourceContext {
    pub const fn from_live(live: bool) -> Self {
        if live { Self::Live } else { Self::OnDemand }
    }

    pub const fn is_live(self) -> bool {
        matches!(self, Self::Live)
    }
}

#[derive(Clone, Eq, PartialEq)]
pub struct PlaybackLoad {
    destination: crate::playback_target::PlaybackDestination,
    source_context: MediaSourceContext,
    handoff: crate::crossfade::TrackHandoff,
    reserved_file_generation: Option<u64>,
}

impl PlaybackLoad {
    pub fn new(url: impl Into<String>, source_context: MediaSourceContext) -> Self {
        Self::from_destination(
            crate::playback_target::PlaybackDestination::direct(url),
            source_context,
        )
    }

    pub fn from_destination(
        destination: crate::playback_target::PlaybackDestination,
        source_context: MediaSourceContext,
    ) -> Self {
        Self {
            destination,
            source_context,
            handoff: crate::crossfade::TrackHandoff::Cut,
            reserved_file_generation: None,
        }
    }

    pub fn with_handoff(mut self, handoff: crate::crossfade::TrackHandoff) -> Self {
        self.handoff = handoff;
        self
    }

    pub(crate) fn with_reserved_file_generation(mut self, generation: u64) -> Self {
        self.reserved_file_generation = Some(generation);
        self
    }

    pub(crate) const fn reserved_file_generation(&self) -> Option<u64> {
        self.reserved_file_generation
    }

    pub fn url(&self) -> &str {
        self.destination
            .direct_target()
            .unwrap_or("<credentialed-playback>")
    }

    pub fn as_str(&self) -> &str {
        self.url()
    }

    pub const fn destination(&self) -> &crate::playback_target::PlaybackDestination {
        &self.destination
    }

    pub const fn source_context(&self) -> MediaSourceContext {
        self.source_context
    }

    pub const fn handoff(&self) -> crate::crossfade::TrackHandoff {
        self.handoff
    }
}

impl std::fmt::Debug for PlaybackLoad {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PlaybackLoad")
            .field("destination", &self.destination)
            .field("source_context", &self.source_context)
            .field("handoff", &self.handoff)
            .field("reserved_file_generation", &self.reserved_file_generation)
            .finish()
    }
}

impl std::ops::Deref for PlaybackLoad {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.url()
    }
}

impl PartialEq<str> for PlaybackLoad {
    fn eq(&self, other: &str) -> bool {
        self.destination.direct_target() == Some(other)
    }
}

impl PartialEq<&str> for PlaybackLoad {
    fn eq(&self, other: &&str) -> bool {
        self.destination.direct_target() == Some(*other)
    }
}

#[derive(Clone)]
pub enum PlayerCmd {
    Load(PlaybackLoad),
    LoadWithResume(recovery::LoadWithResume),
    Stop,
    CyclePause,
    SeekRelative(f64, Option<u64>),
    SeekAbsolute {
        seconds: f64,
        precision: SeekPrecision,
        prior_epoch: Option<u64>,
    },
    SetLongFormSeekOptimization(crate::config::LongFormSeekOptimization),
    SetVolume(i64),
    SetAudioFilter(String),
    AfCommand {
        label: String,
        param: String,
        value: String,
    },
    SetProperty {
        name: String,
        value: Value,
    },
    RefreshAudioDevices,
    SelectAudioDevice {
        correlation_id: u64,
        device: Option<String>,
    },
    ReplayAudioDevice {
        device: Option<String>,
    },
    TrackedProperty(TrackedProperty),
    SetOverlap(bool),
}

#[derive(Clone)]
pub struct TrackedProperty {
    pub(crate) name: String,
    pub(crate) value: Value,
    pub(crate) acknowledgement: crate::util::command_barrier::CommandBarrierSignal,
}

impl PlayerCmd {
    pub fn load(url: impl Into<String>, source_context: MediaSourceContext) -> Self {
        Self::Load(PlaybackLoad::new(url, source_context))
    }

    fn with_reserved_file_generation(self, generation: u64) -> Self {
        match self {
            Self::Load(load) => Self::Load(load.with_reserved_file_generation(generation)),
            Self::LoadWithResume(resume) => {
                Self::LoadWithResume(resume.with_reserved_file_generation(generation))
            }
            other => other,
        }
    }

    pub fn load_destination(
        destination: crate::playback_target::PlaybackDestination,
        source_context: MediaSourceContext,
    ) -> Self {
        Self::Load(PlaybackLoad::from_destination(destination, source_context))
    }

    pub(crate) fn tag_seek(&mut self, epoch: u64) {
        match self {
            Self::SeekAbsolute {
                precision: SeekPrecision::InteractiveFast,
                prior_epoch,
                ..
            }
            | Self::SeekRelative(_, prior_epoch) => *prior_epoch = Some(epoch),
            _ => {}
        }
    }

    pub fn interactive_seek(seconds: f64) -> Self {
        Self::SeekAbsolute {
            seconds,
            precision: SeekPrecision::InteractiveFast,
            prior_epoch: None,
        }
    }

    pub fn exact_seek(seconds: f64) -> Self {
        Self::SeekAbsolute {
            seconds,
            precision: SeekPrecision::Exact,
            prior_epoch: None,
        }
    }

    pub(crate) fn is_interactive_seek(&self) -> bool {
        matches!(
            self,
            Self::SeekAbsolute {
                precision: SeekPrecision::InteractiveFast,
                ..
            }
        )
    }

    fn is_coalescing_barrier(&self) -> bool {
        matches!(
            self,
            Self::SeekAbsolute {
                precision: SeekPrecision::Exact,
                ..
            } | Self::Load(_)
                | Self::LoadWithResume(_)
                | Self::Stop
                | Self::CyclePause
                | Self::SetLongFormSeekOptimization(_)
                | Self::SetAudioFilter(_)
                | Self::SetProperty { .. }
                | Self::RefreshAudioDevices
                | Self::SelectAudioDevice { .. }
                | Self::ReplayAudioDevice { .. }
                | Self::TrackedProperty(_)
                | Self::SetOverlap(_)
        )
    }

    fn invalidates_file_generation(&self) -> bool {
        matches!(self, Self::Load(_) | Self::LoadWithResume(_) | Self::Stop)
    }

    fn admitted_media_expected(&self) -> Option<bool> {
        match self {
            Self::Load(_) | Self::LoadWithResume(_) => Some(true),
            Self::Stop => Some(false),
            _ => None,
        }
    }

    pub(crate) fn tracked_property(
        name: String,
        value: Value,
        barrier: &crate::util::command_barrier::CommandBarrier,
    ) -> Self {
        Self::TrackedProperty(TrackedProperty {
            name,
            value,
            acknowledgement: barrier.signal(),
        })
    }

    #[cfg(test)]
    pub(crate) fn property(&self) -> Option<(&str, &Value)> {
        match self {
            Self::SetProperty { name, value } => Some((name, value)),
            Self::TrackedProperty(tracked) => Some((&tracked.name, &tracked.value)),
            _ => None,
        }
    }
}

pub enum PlayerEvent {
    TimePos(f64),
    SeekLanded {
        prior_epoch: u64,
        seconds: f64,
    },
    Duration(Option<f64>),
    Paused(bool),
    Seekable(Option<bool>),
    Buffering(bool),
    Volume(f64),
    Metadata(Value),
    CacheTime(Option<f64>),
    AudioCodec(Option<String>),
    FileFormat(Option<String>),
    Chapters(Vec<Chapter>),
    FileLoaded,
    AudioDeviceList(Vec<AudioDevice>),
    AudioDeviceRefreshFailed(String),
    AudioDeviceChanged(Option<String>),
    CurrentAudioOutput(Option<String>),
    AudioDeviceSelectionResult {
        correlation_id: u64,
        device: Option<String>,
        result: std::result::Result<(), String>,
    },
    Eof,
    Error(String),
    TransportClosed(String),
    /// Process-wide cache recycle trigger; delivered unscoped so newer Load/Stop cannot drop it.
    CacheEmergency {
        file_generation: u64,
        position_secs: f64,
        paused: bool,
        reason: long_form_seek::CacheReason,
    },
    /// Process-wide cache reset failure during replacement; replay destination RAM-only without old position.
    CacheReplacementEmergency {
        reason: long_form_seek::CacheReason,
    },
    OverlapUnavailable(crate::crossfade::OverlapBlocker),
    FileScoped {
        file_generation: u64,
        event: Box<PlayerEvent>,
    },
}

impl PlayerEvent {
    pub(crate) fn file_scoped(file_generation: u64, event: Self) -> Self {
        debug_assert!(!matches!(event, Self::FileScoped { .. }));
        Self::FileScoped {
            file_generation,
            event: Box::new(event),
        }
    }

    pub fn file_generation(&self) -> Option<u64> {
        match self {
            Self::FileScoped {
                file_generation, ..
            } => Some(*file_generation),
            _ => None,
        }
    }

    pub(crate) fn unscoped(&self) -> &Self {
        match self {
            Self::FileScoped { event, .. } => event,
            _ => self,
        }
    }

    pub(crate) fn into_unscoped(self) -> Self {
        match self {
            Self::FileScoped { event, .. } => *event,
            event => event,
        }
    }
}

pub(crate) type EventSink = Arc<dyn Fn(PlayerEvent) + Send + Sync>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct LongFormSeekRuntimeStatus {
    pub status: long_form_seek::CacheStatus,
    pub last_failure: Option<long_form_seek::CacheReason>,
    pub last_cleanup_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SyncedLongFormSeekStatus {
    pub projected: long_form_seek::CacheStatus,
    pub runtime: LongFormSeekRuntimeStatus,
}

pub(crate) struct SharedLongFormSeekStatus {
    runtime: LongFormSeekRuntimeStatus,
    history: Arc<Mutex<LongFormSeekHistory>>,
    changed_tx: tokio::sync::watch::Sender<u64>,
}

#[derive(Default)]
struct LongFormSeekHistory {
    last_failure: Option<long_form_seek::CacheReason>,
    last_cleanup_ms: Option<u64>,
    cleanup_started: Option<(u64, std::time::Instant)>,
}

impl SharedLongFormSeekStatus {
    #[cfg(test)]
    fn new(status: long_form_seek::CacheStatus) -> Self {
        Self::with_history(status, Arc::new(Mutex::new(LongFormSeekHistory::default())))
    }

    fn for_owner_process(status: long_form_seek::CacheStatus) -> Self {
        static HISTORY: std::sync::OnceLock<Arc<Mutex<LongFormSeekHistory>>> =
            std::sync::OnceLock::new();
        Self::with_history(
            status,
            Arc::clone(
                HISTORY.get_or_init(|| Arc::new(Mutex::new(LongFormSeekHistory::default()))),
            ),
        )
    }

    pub(crate) fn isolated(status: long_form_seek::CacheStatus) -> Self {
        Self::with_history(status, Arc::new(Mutex::new(LongFormSeekHistory::default())))
    }

    fn with_history(
        status: long_form_seek::CacheStatus,
        history: Arc<Mutex<LongFormSeekHistory>>,
    ) -> Self {
        let (last_failure, last_cleanup_ms) = {
            let history = history
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (history.last_failure, history.last_cleanup_ms)
        };
        let (changed_tx, _) = tokio::sync::watch::channel(0u64);
        Self {
            runtime: LongFormSeekRuntimeStatus {
                status,
                last_failure,
                last_cleanup_ms,
            },
            history,
            changed_tx,
        }
    }

    fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.changed_tx.subscribe()
    }

    fn update(&mut self, status: long_form_seek::CacheStatus) {
        let mut history = self
            .history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if runtime_cache_failure(status.reason) {
            history.last_failure = Some(status.reason);
        }
        if status.effective == long_form_seek::CacheEffectiveState::DisablePending
            && status.reason == long_form_seek::CacheReason::MediaClosed
            && let Some(generation) = status.file_generation
        {
            history
                .cleanup_started
                .get_or_insert((generation, std::time::Instant::now()));
        }
        if let Some((generation, started)) = history.cleanup_started
            && status.file_generation != Some(generation)
        {
            history.last_cleanup_ms =
                Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX));
            history.cleanup_started = None;
        }
        self.runtime = LongFormSeekRuntimeStatus {
            status,
            last_failure: history.last_failure,
            last_cleanup_ms: history.last_cleanup_ms,
        };
        let next = self.changed_tx.borrow().wrapping_add(1);
        let _ = self.changed_tx.send(next);
    }
}

fn runtime_cache_failure(reason: long_form_seek::CacheReason) -> bool {
    matches!(
        reason,
        long_form_seek::CacheReason::CacheRootUnavailable
            | long_form_seek::CacheReason::InsufficientFreeSpace
            | long_form_seek::CacheReason::UnsafeRateBound
            | long_form_seek::CacheReason::InvalidRangeState
            | long_form_seek::CacheReason::ProbeFailed
            | long_form_seek::CacheReason::WriteBudgetExhausted
            | long_form_seek::CacheReason::PropertyRejected
            | long_form_seek::CacheReason::PropertyTimeout
            | long_form_seek::CacheReason::PropertyVerificationFailed
            | long_form_seek::CacheReason::DisableFailed
    )
}

pub struct PlayerHandle {
    tx: Sender<PlayerCmd>,
    pending: Arc<Mutex<PlayerPending>>,
    intentional_close: Arc<AtomicBool>,
    admitted_file_generation: Arc<AtomicU64>,
    expected_media_generation: Arc<AtomicU64>,
    file_generation_tx: tokio::sync::watch::Sender<u64>,
    route_revocations: Arc<RouteRevocationRegistry>,
    long_form_seek_status: Arc<Mutex<SharedLongFormSeekStatus>>,
}

#[derive(Default)]
struct RouteRevocationRegistry {
    state: Mutex<RouteRevocationState>,
}

#[derive(Default)]
struct RouteRevocationState {
    latest_admitted_generation: u64,
    routes: HashMap<u64, crate::playback_target::PlaybackRouteRevocationHandle>,
}

impl RouteRevocationRegistry {
    fn install(
        &self,
        file_generation: u64,
        revocation: crate::playback_target::PlaybackRouteRevocationHandle,
    ) -> bool {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.latest_admitted_generation != file_generation {
            drop(state);
            revocation.revoke();
            return false;
        }
        if let Some(previous) = state.routes.insert(file_generation, revocation) {
            previous.revoke();
        }
        true
    }

    fn revoke(&self, file_generation: u64) {
        if let Some(revocation) = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .routes
            .remove(&file_generation)
        {
            revocation.revoke();
        }
    }

    fn revoke_all(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for revocation in state.routes.values() {
            revocation.revoke();
        }
        state.routes.clear();
    }

    fn advance_generation(&self, generation: u64) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.latest_admitted_generation = generation;
        for revocation in state.routes.values() {
            revocation.revoke();
        }
        state.routes.clear();
    }

    fn rebase(&self, previous: u64, generation: u64) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(revocation) = state.routes.remove(&previous)
            && let Some(replaced) = state.routes.insert(generation, revocation)
        {
            replaced.revoke();
        }
    }
}

#[derive(Clone, Copy)]
struct FileAdmission {
    previous_generation: u64,
    previous_expected_media_generation: u64,
    generation: u64,
}

impl PlayerHandle {
    pub fn send(&self, cmd: PlayerCmd) -> DeliveryResult {
        let interactive = cmd.is_interactive_seek();
        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pending.closed || self.tx.is_closed() {
            pending.mark_closed();
            return Err(DeliveryError::Closed);
        }
        let admission =
            self.begin_file_admission(cmd.admitted_media_expected().map(|value| (1, value)));
        let cmd = match admission.as_ref() {
            Some(admission) => cmd.with_reserved_file_generation(admission.generation),
            None => cmd,
        };
        if pending.drainer_running || !pending.cmds.is_empty() {
            return match pending.push(cmd) {
                Ok(coalesced) => {
                    drop(pending);
                    self.publish_file_generation(admission);
                    if interactive {
                        diagnostics::interactive_admitted(1, u64::from(coalesced));
                    }
                    Ok(receipt_for_pending(coalesced))
                }
                Err(error) => {
                    self.rollback_file_generation(admission);
                    Err(error)
                }
            };
        }

        match self.tx.try_send(cmd) {
            Ok(()) => {
                drop(pending);
                self.publish_file_generation(admission);
                if interactive {
                    diagnostics::interactive_admitted(1, 0);
                }
                Ok(DeliveryReceipt::Enqueued)
            }
            Err(mpsc::error::TrySendError::Full(cmd)) => {
                let handle = match tokio::runtime::Handle::try_current() {
                    Ok(handle) => handle,
                    Err(_) => {
                        self.rollback_file_generation(admission);
                        return Err(DeliveryError::Busy);
                    }
                };
                let coalesced = match pending.push(cmd) {
                    Ok(coalesced) => coalesced,
                    Err(error) => {
                        self.rollback_file_generation(admission);
                        return Err(error);
                    }
                };
                pending.drainer_running = true;
                drop(pending);
                handle.spawn(drain_player_queue(
                    self.tx.clone(),
                    Arc::clone(&self.pending),
                ));
                self.publish_file_generation(admission);
                if interactive {
                    diagnostics::interactive_admitted(1, u64::from(coalesced));
                }
                Ok(receipt_for_pending(coalesced))
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                self.rollback_file_generation(admission);
                pending.mark_closed();
                Err(DeliveryError::Closed)
            }
        }
    }

    /// Multi-command batches stage under the pending lock so partial prefixes never leak before capacity is verified.
    pub fn send_batch(&self, mut cmds: Vec<PlayerCmd>) -> DeliveryResult {
        match cmds.len() {
            0 => return Err(DeliveryError::Busy),
            1 => return self.send(cmds.pop().expect("batch length was checked")),
            _ => {}
        }

        let interactive_count = cmds.iter().filter(|cmd| cmd.is_interactive_seek()).count() as u64;

        let mut pending = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if pending.closed || self.tx.is_closed() {
            pending.mark_closed();
            return Err(DeliveryError::Closed);
        }

        let admission_shape = cmds.iter().fold(None, |shape, cmd| {
            cmd.admitted_media_expected()
                .map_or(shape, |expects_media| {
                    let count = shape.map_or(1, |(count, _)| count + 1);
                    Some((count, expects_media))
                })
        });
        let staged = pending.stage_batch(cmds)?;
        let needs_drainer = !pending.drainer_running && !staged.cmds.is_empty();
        let runtime = if needs_drainer {
            Some(tokio::runtime::Handle::try_current().map_err(|_| DeliveryError::Busy)?)
        } else {
            None
        };

        let admission = self.begin_file_admission(admission_shape);
        let mut assigned = admission
            .as_ref()
            .map(|admission| {
                admission
                    .generation
                    .wrapping_sub(admission_shape.map_or(0, |(count, _)| count.saturating_sub(1)))
            })
            .unwrap_or(0);
        let prefix_len = pending.cmds.len();
        pending.cmds = staged
            .cmds
            .into_iter()
            .enumerate()
            .map(|(index, cmd)| {
                if index < prefix_len || !cmd.invalidates_file_generation() {
                    return cmd;
                }
                let generation = assigned;
                assigned = assigned.wrapping_add(1);
                cmd.with_reserved_file_generation(generation)
            })
            .collect();
        self.publish_file_generation(admission);
        if needs_drainer {
            pending.drainer_running = true;
        }
        drop(pending);

        if let Some(runtime) = runtime {
            runtime.spawn(drain_player_queue(
                self.tx.clone(),
                Arc::clone(&self.pending),
            ));
        }
        diagnostics::interactive_admitted(
            interactive_count,
            u64::from(matches!(staged.receipt, DeliveryReceipt::Coalesced { .. })),
        );
        Ok(staged.receipt)
    }

    pub fn load(
        &self,
        url: impl Into<String>,
        source_context: MediaSourceContext,
    ) -> DeliveryResult {
        self.send(PlayerCmd::load(url, source_context))
    }

    pub fn current_file_generation(&self) -> u64 {
        self.admitted_file_generation.load(Ordering::Acquire)
    }

    /// Projects `Probing`/`NoMedia` when an admitted generation is ahead of the actor's physical media.
    pub fn long_form_seek_status(&self) -> long_form_seek::CacheStatus {
        let mut status = self
            .long_form_seek_status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .runtime
            .status;
        let admitted = self.current_file_generation();
        let expects_media =
            self.expected_media_generation.load(Ordering::Acquire) == admitted && admitted != 0;
        if expects_media && status.file_generation != Some(admitted) {
            status.effective = long_form_seek::CacheEffectiveState::Probing;
            status.reason = long_form_seek::CacheReason::AwaitingMediaFacts;
            status.file_generation = Some(admitted);
            status.file_cache_bytes = 0;
            status.peak_file_cache_bytes = 0;
        } else if !expects_media && status.file_generation.is_some() {
            status.effective = long_form_seek::CacheEffectiveState::NoMedia;
            status.reason = long_form_seek::CacheReason::NoMedia;
            status.file_generation = None;
            status.file_cache_bytes = 0;
            status.peak_file_cache_bytes = 0;
        }
        status
    }

    pub(crate) fn long_form_seek_runtime_status(&self) -> LongFormSeekRuntimeStatus {
        self.long_form_seek_status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .runtime
    }

    pub(crate) fn synced_long_form_seek_status(&self) -> SyncedLongFormSeekStatus {
        SyncedLongFormSeekStatus {
            projected: self.long_form_seek_status(),
            runtime: self.long_form_seek_runtime_status(),
        }
    }

    pub(crate) fn long_form_seek_watch(&self) -> tokio::sync::watch::Receiver<u64> {
        self.long_form_seek_status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .subscribe()
    }

    pub fn event_is_current(&self, event: &PlayerEvent) -> bool {
        event
            .file_generation()
            .is_none_or(|generation| generation == self.current_file_generation())
    }

    fn begin_file_admission(&self, shape: Option<(u64, bool)>) -> Option<FileAdmission> {
        let (count, expects_media) = shape?;
        let previous_generation = self.admitted_file_generation.load(Ordering::Acquire);
        let previous_expected_media_generation =
            self.expected_media_generation.load(Ordering::Acquire);
        let generation = previous_generation.wrapping_add(count);
        self.expected_media_generation.store(
            if expects_media { generation } else { 0 },
            Ordering::Release,
        );
        self.admitted_file_generation
            .store(generation, Ordering::Release);
        Some(FileAdmission {
            previous_generation,
            previous_expected_media_generation,
            generation,
        })
    }

    fn rollback_file_generation(&self, admission: Option<FileAdmission>) {
        if let Some(admission) = admission {
            self.admitted_file_generation
                .store(admission.previous_generation, Ordering::Release);
            self.expected_media_generation.store(
                admission.previous_expected_media_generation,
                Ordering::Release,
            );
        }
    }

    fn publish_file_generation(&self, admission: Option<FileAdmission>) {
        if let Some(admission) = admission {
            self.file_generation_tx.send_replace(admission.generation);
            self.route_revocations
                .advance_generation(admission.generation);
        }
    }

    #[cfg(test)]
    pub(crate) fn test_handle(tx: Sender<PlayerCmd>) -> Self {
        let (file_generation_tx, _) = tokio::sync::watch::channel(0);
        Self {
            tx,
            pending: Arc::new(Mutex::new(PlayerPending::default())),
            intentional_close: Arc::new(AtomicBool::new(false)),
            admitted_file_generation: Arc::new(AtomicU64::new(0)),
            expected_media_generation: Arc::new(AtomicU64::new(0)),
            file_generation_tx,
            route_revocations: Arc::new(RouteRevocationRegistry::default()),
            long_form_seek_status: Arc::new(Mutex::new(SharedLongFormSeekStatus::new(
                long_form_seek::CacheStatus {
                    requested: crate::config::LongFormSeekOptimization::Off,
                    effective: long_form_seek::CacheEffectiveState::NoMedia,
                    reason: long_form_seek::CacheReason::NoMedia,
                    file_generation: None,
                    policy_revision: 0,
                    file_cache_bytes: 0,
                    peak_file_cache_bytes: 0,
                },
            ))),
        }
    }

    #[cfg(test)]
    pub(crate) fn test_set_long_form_seek_runtime(
        &self,
        status: long_form_seek::CacheStatus,
        last_failure: Option<long_form_seek::CacheReason>,
        last_cleanup_ms: Option<u64>,
    ) {
        let mut shared = self
            .long_form_seek_status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        shared.runtime = LongFormSeekRuntimeStatus {
            status,
            last_failure,
            last_cleanup_ms,
        };
    }
}

impl Drop for PlayerHandle {
    fn drop(&mut self) {
        // Mark intentional close before drainer clones drop so EOF is not reported as a crash.
        self.intentional_close.store(true, Ordering::Release);
        self.pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .mark_closed();
        self.route_revocations.revoke_all();
    }
}

fn receipt_for_pending(coalesced: bool) -> DeliveryReceipt {
    if coalesced {
        DeliveryReceipt::Coalesced {
            replaced_existing: true,
            evicted_oldest: false,
        }
    } else {
        DeliveryReceipt::Deferred
    }
}

const PLAYER_PENDING_MAX: usize = pending::PLAYER_PENDING_MAX;

#[derive(Default)]
struct PlayerPending {
    cmds: VecDeque<PlayerCmd>,
    drainer_running: bool,
    closed: bool,
}

impl PlayerPending {
    fn mark_closed(&mut self) {
        self.cmds.clear();
        self.drainer_running = false;
        self.closed = true;
    }

    fn push(&mut self, cmd: PlayerCmd) -> std::result::Result<bool, DeliveryError> {
        pending::push_pending_command(&mut self.cmds, cmd, PLAYER_PENDING_MAX, DeliveryError::Busy)
    }

    fn stage_batch(
        &self,
        cmds: Vec<PlayerCmd>,
    ) -> std::result::Result<pending::StagedPlayerCommands, DeliveryError> {
        pending::stage_pending_batch(&self.cmds, cmds, PLAYER_PENDING_MAX, DeliveryError::Busy)
    }
}

async fn drain_player_queue(tx: Sender<PlayerCmd>, pending: Arc<Mutex<PlayerPending>>) {
    loop {
        let permit = match tx.reserve().await {
            Ok(permit) => permit,
            Err(_) => {
                let mut pending = pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                pending.mark_closed();
                return;
            }
        };
        let cmd = {
            let mut pending = pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match pending.cmds.pop_front() {
                Some(cmd) => Some(cmd),
                None => {
                    pending.drainer_running = false;
                    None
                }
            }
        };
        match cmd {
            Some(cmd) => permit.send(cmd),
            None => {
                drop(permit);
                return;
            }
        }
    }
}

pub struct Mpv {
    // Terminate child_tree before reaping child so the borrowed Windows process handle stays valid.
    child_tree: ChildTreeGuard,
    child: Option<std::process::Child>,
    guardian_lease: Option<guardian::GuardianLease>,
    #[cfg_attr(windows, allow(dead_code))]
    ipc_path: String,
}

impl Drop for Mpv {
    fn drop(&mut self) {
        let mut lease = self.guardian_lease.take();
        match (lease.as_mut(), self.child.take()) {
            (Some(lease), Some(child)) => {
                let _ = guardian::shutdown_and_reap_guardian(child, &mut self.child_tree, lease);
            }
            (None, Some(mut child)) => {
                self.child_tree.terminate();
                let _ = child.kill();
                let _ = std::thread::Builder::new()
                    .name("ytt-unguarded-child-reaper".to_owned())
                    .spawn(move || {
                        let _ = child.wait();
                    });
            }
            (_, None) => {}
        }
        drop(lease);
        #[cfg(unix)]
        {
            let _ = std::fs::remove_file(&self.ipc_path);
        }
    }
}

impl Mpv {
    pub(super) fn from_guarded(guarded: guardian::GuardedSpawn, ipc_path: String) -> Self {
        let (child_tree, child, guardian_lease, _mpv_pid) = guarded.into_parts();
        Self {
            child_tree,
            child: Some(child),
            guardian_lease: Some(guardian_lease),
            ipc_path,
        }
    }
}

pub async fn spawn<F>(
    emit: F,
    data_dir: Option<PathBuf>,
    cookies_file: Option<PathBuf>,
    gapless: bool,
    audio: crate::config::AudioRuntimeConfig,
    overlap_enabled: bool,
) -> Result<(PlayerHandle, Mpv)>
where
    F: Fn(PlayerEvent) + Send + Sync + 'static,
{
    spawn_with_route_provider(
        emit,
        data_dir,
        cookies_file,
        gapless,
        audio,
        overlap_enabled,
        crate::playback_target::PlaybackRouteProviderHandle::disabled(),
    )
    .await
}

pub async fn spawn_with_route_provider<F>(
    emit: F,
    data_dir: Option<PathBuf>,
    cookies_file: Option<PathBuf>,
    gapless: bool,
    audio: crate::config::AudioRuntimeConfig,
    overlap_enabled: bool,
    route_provider: crate::playback_target::PlaybackRouteProviderHandle,
) -> Result<(PlayerHandle, Mpv)>
where
    F: Fn(PlayerEvent) + Send + Sync + 'static,
{
    let ipc_path = mpv::ipc_path()?;
    // Only mutation-owning processes pass data_dir; read-only instances must not write packet cache.
    let writable_cache_root = data_dir.as_ref().and_then(|_| crate::paths::cache_dir());
    let environment_args = std::env::var("YTM_MPV_EXTRA").ok();
    let _ = tokio::task::spawn_blocking(|| mpv::warm_startup_probes(false)).await;
    let cache_support = cache_support::prepare_cache_support(
        &audio.mpv,
        writable_cache_root.as_deref(),
        environment_args.as_deref(),
        mpv::flag_supported,
    );
    let guarded = mpv::spawn(
        &ipc_path,
        cookies_file.as_deref(),
        gapless,
        &audio.mpv,
        &cache_support.spawn_args,
    )?;
    let standby_cache_args = cache_support.spawn_args.clone();
    let cache_runtime = cache_runtime::CacheRuntime::for_owner_process(
        cache_support,
        audio.mpv.long_form_seek_optimization,
    );
    let long_form_seek_status = Arc::new(Mutex::new(SharedLongFormSeekStatus::for_owner_process(
        cache_runtime.status(),
    )));
    // Construct Mpv before the first cancellable await so abort or connect errors still reap the guardian.
    let (child_tree, child, guardian_lease, _mpv_pid) = guarded.into_parts();
    let mpv = Mpv {
        child_tree,
        child: Some(child),
        guardian_lease: Some(guardian_lease),
        ipc_path: ipc_path.clone(),
    };

    let conn = ipc::connect_retry(&ipc_path)
        .await
        .context("could not connect to the mpv IPC endpoint")?;

    let emit: EventSink = Arc::new(emit);
    let (owner_tx, owner_rx) =
        crate::util::backpressure::bounded_channel(crate::util::backpressure::PLAYER_CMD_QUEUE);
    let (lead_tx, lead_rx) =
        crate::util::backpressure::bounded_channel(crate::util::backpressure::PLAYER_CMD_QUEUE);
    let intentional_close = Arc::new(AtomicBool::new(false));
    let admitted_file_generation = Arc::new(AtomicU64::new(0));
    let expected_media_generation = Arc::new(AtomicU64::new(0));
    let (file_generation_tx, file_generation_rx) = tokio::sync::watch::channel(0);
    let route_revocations = Arc::new(RouteRevocationRegistry::default());
    let (proof_tx, proof_rx) = tokio::sync::mpsc::channel(8);
    let gate = decks::EventGate::with_proof(Arc::clone(&admitted_file_generation), Some(proof_tx));
    let primary_sink = gate.sink(false, Arc::clone(&emit));
    let stream_resolver = if mpv::explicit_ytdl_format_requested(
        &audio.mpv.extra_args,
        environment_args.as_deref(),
    ) {
        crate::playback_target::DirectStreamResolverHandle::disabled()
    } else {
        crate::innertube::stream_resolver_handle()
    };
    let range_cache_bypassed_by_mpv_args = cache_support::has_custom_http_or_tls_args(
        &audio.mpv.extra_args,
        environment_args.as_deref(),
    );
    tokio::spawn(ipc::run_actor(ipc::ActorInput {
        conn,
        cmd_rx: lead_rx,
        emit: primary_sink,
        intentional_close: Arc::clone(&intentional_close),
        file_generation_rx: file_generation_rx.clone(),
        route_provider,
        route_revocations: Arc::clone(&route_revocations),
        stream_resolver,
        cache_runtime,
        cache_status: Arc::clone(&long_form_seek_status),
        range_cache_bypassed_by_mpv_args,
    }));
    tokio::spawn(decks::run_conductor(decks::ConductorInput {
        cmd_rx: owner_rx,
        lead_tx,
        emit,
        audio: audio.mpv,
        overlap_enabled,
        cookies_file,
        standby_cache_args,
        gate,
        intentional_close: Arc::clone(&intentional_close),
        file_generation_rx,
        proof_rx,
    }));

    Ok((
        PlayerHandle {
            tx: owner_tx,
            pending: Arc::new(Mutex::new(PlayerPending::default())),
            intentional_close,
            admitted_file_generation,
            expected_media_generation,
            file_generation_tx,
            route_revocations,
            long_form_seek_status,
        },
        mpv,
    ))
}

#[cfg(test)]
mod tests;
