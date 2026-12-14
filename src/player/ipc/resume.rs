use std::collections::VecDeque;
use std::time::Instant;

use super::super::diagnostics::SourceRecoveryOutcome;
use super::super::recovery::LoadWithResume;
use super::PlayerCmd;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ResumePurpose {
    SourceRecovery,
    Other,
}

impl ResumePurpose {
    fn from_request(request: &LoadWithResume) -> Self {
        if request.is_source_recovery() {
            Self::SourceRecovery
        } else {
            Self::Other
        }
    }

    pub(super) const fn is_source_recovery(self) -> bool {
        matches!(self, Self::SourceRecovery)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum ResumeLoad {
    #[default]
    None,
    RestoreOwned(LoadWithResume),
    UserTransportMerged(LoadWithResume),
}

impl ResumeLoad {
    pub(super) fn from_request(request: Option<LoadWithResume>) -> Self {
        request.map_or(Self::None, Self::RestoreOwned)
    }

    pub(super) const fn request(&self) -> Option<&LoadWithResume> {
        match self {
            Self::RestoreOwned(request) | Self::UserTransportMerged(request) => Some(request),
            Self::None => None,
        }
    }

    pub(super) const fn owned_request(&self) -> Option<&LoadWithResume> {
        match self {
            Self::RestoreOwned(request) => Some(request),
            Self::None | Self::UserTransportMerged(_) => None,
        }
    }

    pub(super) const fn is_some(&self) -> bool {
        !matches!(self, Self::None)
    }

    pub(super) const fn is_restore_owned(&self) -> bool {
        matches!(self, Self::RestoreOwned(_))
    }

    pub(super) fn merge_transport(&mut self, command: &PlayerCmd) -> ResumeMerge {
        let current = std::mem::take(self);
        match current {
            Self::RestoreOwned(mut request) => {
                if merge_pending_request(&mut request, command) {
                    let purpose = ResumePurpose::from_request(&request);
                    *self = Self::UserTransportMerged(request);
                    ResumeMerge::MergedOwned(purpose)
                } else {
                    *self = Self::RestoreOwned(request);
                    ResumeMerge::NotMerged
                }
            }
            Self::UserTransportMerged(mut request) => {
                let merged = merge_pending_request(&mut request, command);
                *self = Self::UserTransportMerged(request);
                if merged {
                    ResumeMerge::Merged
                } else {
                    ResumeMerge::NotMerged
                }
            }
            Self::None => {
                *self = Self::None;
                ResumeMerge::NotMerged
            }
        }
    }

    pub(super) fn into_request(self) -> Option<LoadWithResume> {
        match self {
            Self::RestoreOwned(request) | Self::UserTransportMerged(request) => Some(request),
            Self::None => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ResumeMerge {
    NotMerged,
    Merged,
    MergedOwned(ResumePurpose),
}

impl ResumeMerge {
    pub(super) const fn is_merged(self) -> bool {
        !matches!(self, Self::NotMerged)
    }
}

#[derive(Clone, Debug)]
pub(super) enum ResumeTelemetryPhase {
    Prepared,
    AwaitingSeekReply {
        request_id: u64,
        dispatched_at: Instant,
        buffered_near_target: Option<f64>,
    },
    AwaitingPosition {
        dispatched_at: Instant,
        deadline: Instant,
    },
}

#[derive(Clone, Debug)]
struct ResumeTelemetry {
    file_generation: u64,
    target_secs: f64,
    purpose: ResumePurpose,
    phase: ResumeTelemetryPhase,
}

impl ResumeTelemetry {
    fn new(file_generation: u64, target_secs: f64, purpose: ResumePurpose) -> Self {
        Self {
            file_generation,
            target_secs,
            purpose,
            phase: ResumeTelemetryPhase::Prepared,
        }
    }

    fn reset_target(&mut self, target_secs: f64) {
        self.target_secs = target_secs;
        self.phase = ResumeTelemetryPhase::Prepared;
    }
}

#[derive(Clone, Debug)]
struct PendingResume {
    file_generation: u64,
    request: LoadWithResume,
}

#[derive(Clone, Default)]
enum ResumeStage {
    #[default]
    Idle,
    AwaitingFileLoaded(PendingResume),
    AwaitingCorrelation(PendingResume),
    Dispatching {
        file_generation: u64,
        commands: VecDeque<PlayerCmd>,
    },
}

#[derive(Default)]
pub(super) struct ResumeCoordinator {
    stage: ResumeStage,
    telemetry: Option<ResumeTelemetry>,
}

pub(super) enum ResumeCancellation {
    NotOwned,
    Owned(ResumePurpose),
}

pub(super) enum TelemetryCompletion {
    Ignored,
    AwaitingPosition,
    Completed(ResumeConfirmation),
}

pub(super) enum PositionDisposition {
    Forward,
    Hold,
    Completed(ResumeConfirmation),
}

// A matching position and completed seek can arrive in either order, even while paused.
// They confirm the restore target, not subsequent playback or audio output.
pub(super) struct ResumeConfirmation {
    pub(super) position: f64,
    target_secs: f64,
    purpose: ResumePurpose,
    dispatched_at: Instant,
}

impl ResumeConfirmation {
    fn outcome_at(&self, now: Instant) -> Option<SourceRecoveryOutcome> {
        self.purpose
            .is_source_recovery()
            .then(|| SourceRecoveryOutcome::ResumeDispatched {
                confirmation_ms: u64::try_from(
                    now.saturating_duration_since(self.dispatched_at)
                        .as_millis(),
                )
                .unwrap_or(u64::MAX),
                position_error_ms: ((self.position - self.target_secs).abs() * 1000.0).round()
                    as u64,
            })
    }

    pub(super) fn record(&self) {
        if let Some(outcome) = self.outcome_at(Instant::now()) {
            super::super::diagnostics::source_recovery_outcome(outcome);
        }
    }
}

impl ResumeCoordinator {
    pub(super) fn install(&mut self, file_generation: u64, request: LoadWithResume) {
        self.install_telemetry(file_generation, &request);
        self.stage = ResumeStage::AwaitingFileLoaded(PendingResume {
            file_generation,
            request,
        });
    }

    pub(super) fn install_telemetry(&mut self, file_generation: u64, request: &LoadWithResume) {
        self.telemetry = Self::prepared_telemetry(file_generation, request);
    }

    fn prepared_telemetry(
        file_generation: u64,
        request: &LoadWithResume,
    ) -> Option<ResumeTelemetry> {
        (request.position_secs > 0.0 || request.seek_prior_epoch.is_some()).then(|| {
            ResumeTelemetry::new(
                file_generation,
                request.position_secs,
                ResumePurpose::from_request(request),
            )
        })
    }

    pub(super) fn reset_post_load(&mut self) {
        self.telemetry = None;
        if matches!(self.stage, ResumeStage::Dispatching { .. }) {
            self.stage = ResumeStage::Idle;
        }
    }

    pub(super) fn reset_post_load_preserving(&mut self, preserve_generation: Option<u64>) {
        if self
            .telemetry
            .as_ref()
            .is_some_and(|telemetry| Some(telemetry.file_generation) != preserve_generation)
        {
            self.telemetry = None;
        }
        if matches!(
            &self.stage,
            ResumeStage::Dispatching {
                file_generation,
                ..
            } if Some(*file_generation) != preserve_generation
        ) {
            self.stage = ResumeStage::Idle;
        }
    }

    pub(super) fn cancel_if_owned(&mut self) -> ResumeCancellation {
        if matches!(self.stage, ResumeStage::Idle) {
            return ResumeCancellation::NotOwned;
        }
        let source_recovery = self
            .pending_request()
            .is_some_and(LoadWithResume::is_source_recovery)
            || self
                .telemetry
                .as_ref()
                .is_some_and(|telemetry| telemetry.purpose.is_source_recovery());
        self.stage = ResumeStage::Idle;
        self.telemetry = None;
        ResumeCancellation::Owned(if source_recovery {
            ResumePurpose::SourceRecovery
        } else {
            ResumePurpose::Other
        })
    }

    pub(super) fn rebase_file_generation(&mut self, previous: u64, generation: u64) {
        match &mut self.stage {
            ResumeStage::AwaitingFileLoaded(pending)
            | ResumeStage::AwaitingCorrelation(pending)
                if pending.file_generation == previous =>
            {
                pending.file_generation = generation;
            }
            ResumeStage::Dispatching {
                file_generation, ..
            } if *file_generation == previous => *file_generation = generation,
            ResumeStage::Idle
            | ResumeStage::AwaitingFileLoaded(_)
            | ResumeStage::AwaitingCorrelation(_)
            | ResumeStage::Dispatching { .. } => {}
        }
        if let Some(telemetry) = self
            .telemetry
            .as_mut()
            .filter(|telemetry| telemetry.file_generation == previous)
        {
            telemetry.file_generation = generation;
        }
    }

    pub(super) fn mark_file_loaded(
        &mut self,
        event_generation: Option<u64>,
        active_entry_matches: bool,
        active_generation: Option<u64>,
    ) {
        let stage = std::mem::take(&mut self.stage);
        self.stage = match stage {
            ResumeStage::AwaitingFileLoaded(pending) => {
                let event_matches = event_generation == Some(pending.file_generation)
                    || (event_generation.is_none() && active_entry_matches);
                if !event_matches {
                    ResumeStage::AwaitingFileLoaded(pending)
                } else if active_generation == Some(pending.file_generation) {
                    Self::dispatching(pending)
                } else {
                    ResumeStage::AwaitingCorrelation(pending)
                }
            }
            ResumeStage::AwaitingCorrelation(pending) => {
                let event_matches = event_generation == Some(pending.file_generation)
                    || (event_generation.is_none() && active_entry_matches);
                if event_matches && active_generation == Some(pending.file_generation) {
                    Self::dispatching(pending)
                } else {
                    ResumeStage::AwaitingCorrelation(pending)
                }
            }
            stage => stage,
        };
    }

    pub(super) fn release_if_correlated(&mut self, active_generation: Option<u64>) {
        let stage = std::mem::take(&mut self.stage);
        self.stage = match stage {
            ResumeStage::AwaitingCorrelation(pending)
                if active_generation == Some(pending.file_generation) =>
            {
                Self::dispatching(pending)
            }
            stage => stage,
        };
    }

    fn dispatching(pending: PendingResume) -> ResumeStage {
        let mut commands = VecDeque::new();
        if pending.request.position_secs > 0.0 || pending.request.seek_prior_epoch.is_some() {
            commands.push_back(resume_seek(
                pending.request.position_secs,
                pending.request.seek_prior_epoch,
            ));
        }
        commands.push_back(PlayerCmd::SetProperty {
            name: "pause".to_owned(),
            value: serde_json::Value::Bool(pending.request.paused),
        });
        ResumeStage::Dispatching {
            file_generation: pending.file_generation,
            commands,
        }
    }

    pub(super) fn cancel_pending_for_generation(&mut self, generation: Option<u64>) {
        let should_cancel = match &self.stage {
            ResumeStage::AwaitingFileLoaded(pending)
            | ResumeStage::AwaitingCorrelation(pending) => {
                generation.is_none_or(|generation| generation == pending.file_generation)
            }
            ResumeStage::Idle | ResumeStage::Dispatching { .. } => false,
        };
        if should_cancel {
            self.stage = ResumeStage::Idle;
        }
    }

    pub(super) fn is_awaiting_boundary(&self) -> bool {
        matches!(
            self.stage,
            ResumeStage::AwaitingFileLoaded(_) | ResumeStage::AwaitingCorrelation(_)
        )
    }

    pub(super) fn pending_request(&self) -> Option<&LoadWithResume> {
        match &self.stage {
            ResumeStage::AwaitingFileLoaded(pending)
            | ResumeStage::AwaitingCorrelation(pending) => Some(&pending.request),
            ResumeStage::Idle | ResumeStage::Dispatching { .. } => None,
        }
    }

    pub(super) fn merge_pending_command(&mut self, command: &PlayerCmd) -> bool {
        let (ResumeStage::AwaitingFileLoaded(pending) | ResumeStage::AwaitingCorrelation(pending)) =
            &mut self.stage
        else {
            return false;
        };
        if !merge_pending_request(&mut pending.request, command) {
            return false;
        }
        if matches!(
            command,
            PlayerCmd::SeekAbsolute { .. } | PlayerCmd::SeekRelative(..)
        ) {
            self.telemetry = Self::prepared_telemetry(pending.file_generation, &pending.request);
        }
        true
    }

    pub(super) fn merge_dispatching_command(
        &mut self,
        command: &PlayerCmd,
        last_confirmed_time: f64,
    ) -> bool {
        let (file_generation, commands) = match &mut self.stage {
            ResumeStage::Dispatching {
                file_generation,
                commands,
            } => (*file_generation, commands),
            ResumeStage::Idle
            | ResumeStage::AwaitingFileLoaded(_)
            | ResumeStage::AwaitingCorrelation(_) => return false,
        };
        match command {
            PlayerCmd::CyclePause | PlayerCmd::SetProperty { .. } => {
                let explicit = match command {
                    PlayerCmd::CyclePause => None,
                    PlayerCmd::SetProperty { name, value } if name == "pause" => {
                        let Some(paused) = value.as_bool() else {
                            return false;
                        };
                        Some(paused)
                    }
                    _ => return false,
                };
                commands.iter_mut().any(|queued| {
                    let PlayerCmd::SetProperty { name, value } = queued else {
                        return false;
                    };
                    if name != "pause" {
                        return false;
                    }
                    let Some(paused) = value.as_bool() else {
                        return false;
                    };
                    *value = serde_json::Value::Bool(explicit.unwrap_or(!paused));
                    true
                })
            }
            PlayerCmd::SeekAbsolute { prior_epoch, .. }
            | PlayerCmd::SeekRelative(_, prior_epoch) => {
                let queued_target = commands.iter().find_map(|queued| match queued {
                    PlayerCmd::SeekAbsolute { seconds, .. } => Some(*seconds),
                    _ => None,
                });
                let current_target = queued_target
                    .or_else(|| {
                        self.telemetry
                            .as_ref()
                            .filter(|telemetry| telemetry.file_generation == file_generation)
                            .map(|telemetry| telemetry.target_secs)
                    })
                    .unwrap_or(last_confirmed_time);
                let target = match command {
                    PlayerCmd::SeekAbsolute { seconds, .. } => {
                        crate::playback_policy::norm_position(*seconds)
                    }
                    PlayerCmd::SeekRelative(delta, _) => {
                        crate::playback_policy::norm_position(current_target + delta)
                    }
                    _ => unreachable!("post-load seek match is exhaustive"),
                };
                let seek = resume_seek(target, *prior_epoch);
                if let Some(queued) = commands
                    .iter_mut()
                    .find(|queued| matches!(queued, PlayerCmd::SeekAbsolute { .. }))
                {
                    *queued = seek;
                } else {
                    let before_pause = commands
                        .iter()
                        .position(|queued| {
                            matches!(queued, PlayerCmd::SetProperty { name, .. } if name == "pause")
                        })
                        .unwrap_or(commands.len());
                    commands.insert(before_pause, seek);
                }
                if let Some(telemetry) = self
                    .telemetry
                    .as_mut()
                    .filter(|telemetry| telemetry.file_generation == file_generation)
                {
                    telemetry.reset_target(target);
                } else {
                    self.telemetry = Some(ResumeTelemetry::new(
                        file_generation,
                        target,
                        ResumePurpose::Other,
                    ));
                }
                true
            }
            _ => false,
        }
    }

    pub(super) fn front_command(&self) -> Option<&PlayerCmd> {
        match &self.stage {
            ResumeStage::Dispatching { commands, .. } => commands.front(),
            ResumeStage::Idle
            | ResumeStage::AwaitingFileLoaded(_)
            | ResumeStage::AwaitingCorrelation(_) => None,
        }
    }

    #[cfg(test)]
    pub(super) fn back_command(&self) -> Option<&PlayerCmd> {
        match &self.stage {
            ResumeStage::Dispatching { commands, .. } => commands.back(),
            ResumeStage::Idle
            | ResumeStage::AwaitingFileLoaded(_)
            | ResumeStage::AwaitingCorrelation(_) => None,
        }
    }

    pub(super) fn pop_command(&mut self) -> Option<PlayerCmd> {
        match &mut self.stage {
            ResumeStage::Dispatching { commands, .. } => commands.pop_front(),
            ResumeStage::Idle
            | ResumeStage::AwaitingFileLoaded(_)
            | ResumeStage::AwaitingCorrelation(_) => None,
        }
    }

    #[cfg(test)]
    pub(super) fn commands_is_empty(&self) -> bool {
        self.front_command().is_none()
    }

    #[cfg(test)]
    pub(super) fn command_count(&self) -> usize {
        match &self.stage {
            ResumeStage::Dispatching { commands, .. } => commands.len(),
            ResumeStage::Idle
            | ResumeStage::AwaitingFileLoaded(_)
            | ResumeStage::AwaitingCorrelation(_) => 0,
        }
    }

    pub(super) fn dispatch_generation(&self) -> Option<u64> {
        match self.stage {
            ResumeStage::Dispatching {
                file_generation, ..
            } => Some(file_generation),
            ResumeStage::Idle
            | ResumeStage::AwaitingFileLoaded(_)
            | ResumeStage::AwaitingCorrelation(_) => None,
        }
    }

    pub(super) fn finish_dispatch(&mut self) {
        if matches!(self.stage, ResumeStage::Dispatching { .. }) {
            self.stage = ResumeStage::Idle;
        }
    }

    fn clear_dispatch_for_generation(&mut self, file_generation: u64) {
        if self.dispatch_generation() == Some(file_generation) {
            self.stage = ResumeStage::Idle;
        }
    }

    pub(super) fn begin_seek_observation(&mut self, file_generation: u64, request_id: u64) {
        if let Some(telemetry) = self
            .telemetry
            .as_mut()
            .filter(|telemetry| telemetry.file_generation == file_generation)
        {
            telemetry.phase = ResumeTelemetryPhase::AwaitingSeekReply {
                request_id,
                dispatched_at: Instant::now(),
                buffered_near_target: None,
            };
        }
    }

    pub(super) fn complete_seek_observation(
        &mut self,
        file_generation: u64,
        request_id: u64,
        deadline: Instant,
    ) -> TelemetryCompletion {
        let Some(telemetry) = self
            .telemetry
            .as_mut()
            .filter(|telemetry| telemetry.file_generation == file_generation)
        else {
            return TelemetryCompletion::Ignored;
        };
        let ResumeTelemetryPhase::AwaitingSeekReply {
            request_id: expected_request_id,
            dispatched_at,
            buffered_near_target,
        } = &mut telemetry.phase
        else {
            return TelemetryCompletion::Ignored;
        };
        if *expected_request_id != request_id {
            return TelemetryCompletion::Ignored;
        }
        if let Some(position) = buffered_near_target.take() {
            let confirmation = ResumeConfirmation {
                position,
                target_secs: telemetry.target_secs,
                purpose: telemetry.purpose,
                dispatched_at: *dispatched_at,
            };
            self.telemetry = None;
            TelemetryCompletion::Completed(confirmation)
        } else {
            telemetry.phase = ResumeTelemetryPhase::AwaitingPosition {
                deadline,
                dispatched_at: *dispatched_at,
            };
            TelemetryCompletion::AwaitingPosition
        }
    }

    pub(super) fn observe_position(
        &mut self,
        active_file_generation: Option<u64>,
        position: f64,
        floor_tolerance_secs: f64,
    ) -> PositionDisposition {
        let Some(telemetry) = self.telemetry.as_mut() else {
            return PositionDisposition::Forward;
        };
        if active_file_generation.is_some()
            && active_file_generation != Some(telemetry.file_generation)
        {
            return PositionDisposition::Forward;
        }
        let near_target = (telemetry.target_secs == 0.0 || position > 0.0)
            && (position - telemetry.target_secs).abs() <= floor_tolerance_secs;
        match &mut telemetry.phase {
            ResumeTelemetryPhase::Prepared => PositionDisposition::Hold,
            ResumeTelemetryPhase::AwaitingSeekReply {
                buffered_near_target,
                ..
            } => {
                if near_target {
                    *buffered_near_target = Some(position);
                }
                PositionDisposition::Hold
            }
            ResumeTelemetryPhase::AwaitingPosition { .. } if !near_target => {
                PositionDisposition::Hold
            }
            ResumeTelemetryPhase::AwaitingPosition { dispatched_at, .. } => {
                let confirmation = ResumeConfirmation {
                    position,
                    target_secs: telemetry.target_secs,
                    purpose: telemetry.purpose,
                    dispatched_at: *dispatched_at,
                };
                self.telemetry = None;
                PositionDisposition::Completed(confirmation)
            }
        }
    }

    pub(super) fn terminal_deadline(&self) -> Option<Instant> {
        match self.telemetry.as_ref().map(|telemetry| &telemetry.phase) {
            Some(ResumeTelemetryPhase::AwaitingPosition { deadline, .. }) => Some(*deadline),
            Some(
                ResumeTelemetryPhase::Prepared | ResumeTelemetryPhase::AwaitingSeekReply { .. },
            )
            | None => None,
        }
    }

    pub(super) fn pause_waits_for_position(&self) -> bool {
        matches!(
            (&self.stage, &self.telemetry),
            (
                ResumeStage::Dispatching {
                    file_generation: dispatch_generation,
                    ..
                },
                Some(ResumeTelemetry {
                    file_generation: telemetry_generation,
                    phase: ResumeTelemetryPhase::AwaitingPosition { .. },
                    ..
                })
            ) if dispatch_generation == telemetry_generation
        )
    }

    pub(super) fn reject_seek_observation(
        &mut self,
        file_generation: u64,
        request_id: u64,
    ) -> Option<ResumePurpose> {
        let rejected = self.telemetry.take_if(|telemetry| {
            telemetry.file_generation == file_generation
                && matches!(telemetry.phase, ResumeTelemetryPhase::AwaitingSeekReply {
                    request_id: expected, ..
                } if expected == request_id)
        })?;
        self.clear_dispatch_for_generation(file_generation);
        Some(rejected.purpose)
    }

    pub(super) fn source_recovery_matches(&self, file_generation: u64) -> bool {
        self.telemetry.as_ref().is_some_and(|telemetry| {
            telemetry.file_generation == file_generation && telemetry.purpose.is_source_recovery()
        })
    }

    pub(super) fn telemetry_is_source_recovery(&self) -> bool {
        self.telemetry
            .as_ref()
            .is_some_and(|telemetry| telemetry.purpose.is_source_recovery())
    }

    pub(super) fn telemetry_target_for_generation(&self, file_generation: u64) -> Option<f64> {
        self.telemetry
            .as_ref()
            .filter(|telemetry| telemetry.file_generation == file_generation)
            .map(|telemetry| telemetry.target_secs)
    }

    #[cfg(test)]
    pub(super) fn telemetry_is_some(&self) -> bool {
        self.telemetry.is_some()
    }

    #[cfg(test)]
    pub(super) fn telemetry_is_prepared_for(&self, file_generation: u64, target_secs: f64) -> bool {
        self.telemetry.as_ref().is_some_and(|telemetry| {
            telemetry.file_generation == file_generation
                && (telemetry.target_secs - target_secs).abs() < f64::EPSILON
                && matches!(telemetry.phase, ResumeTelemetryPhase::Prepared)
        })
    }

    #[cfg(test)]
    pub(super) fn install_dispatching_for_test(
        &mut self,
        file_generation: u64,
        commands: VecDeque<PlayerCmd>,
    ) {
        self.stage = ResumeStage::Dispatching {
            file_generation,
            commands,
        };
    }
}

fn resume_seek(seconds: f64, prior_epoch: Option<u64>) -> PlayerCmd {
    PlayerCmd::SeekAbsolute {
        seconds,
        precision: crate::player::SeekPrecision::Exact,
        prior_epoch,
    }
}

pub(super) fn merge_pending_request(request: &mut LoadWithResume, command: &PlayerCmd) -> bool {
    match command {
        PlayerCmd::CyclePause => {
            request.paused = !request.paused;
            true
        }
        PlayerCmd::SetProperty { name, value } if name == "pause" => {
            value.as_bool().is_some_and(|paused| {
                request.paused = paused;
                true
            })
        }
        PlayerCmd::SeekAbsolute {
            seconds,
            prior_epoch,
            ..
        } => {
            request.seek_prior_epoch = *prior_epoch;
            request.position_secs = crate::playback_policy::norm_position(*seconds);
            true
        }
        PlayerCmd::SeekRelative(delta, prior_epoch) => {
            request.seek_prior_epoch = *prior_epoch;
            request.position_secs =
                crate::playback_policy::norm_position(request.position_secs + delta);
            true
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests;
