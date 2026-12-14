use super::*;

#[derive(Clone)]
pub struct SourceRecoveryPlan {
    expected_queue_rev: u64,
    expected_cursor: usize,
    expected_video_id: String,
    expected_loaded_video_id: Option<String>,
    logical_generation: u64,
    origin_file_generation: u64,
    ticket: crate::player::recovery::RecoveryTicket,
    position_secs: f64,
    paused: bool,
}

#[derive(Clone)]
pub struct PrefetchWatchRetryPlan {
    expected_queue_rev: u64,
    expected_cursor: usize,
    expected_video_id: String,
    expected_loaded_video_id: Option<String>,
}

#[derive(Clone)]
pub struct RadioLiveSeekPlan {
    expected_queue_rev: u64,
    expected_cursor: usize,
    expected_video_id: String,
    expected_paused: bool,
    expected_video_paused_audio: bool,
    target: f64,
    attempted_at: Instant,
}

impl App {
    /// Called on ordinary admitted loads only; source-recovery reloads stay in the same episode.
    pub(in crate::app) fn begin_source_logical_item(&mut self) {
        self.prefetch.source_logical_generation =
            self.prefetch.source_logical_generation.wrapping_add(1);
        self.prefetch.source_file_generation = self.prefetch.source_file_generation.wrapping_add(1);
        self.prefetch
            .source_recovery
            .begin_logical_item(self.prefetch.source_logical_generation);
    }

    pub(in crate::app) fn supersede_source_recovery(&mut self) {
        self.prefetch.source_recovery.supersede_transport();
    }

    pub(in crate::app) fn source_recovery_intent(&mut self, error: &str) -> Option<Vec<Cmd>> {
        let failure = crate::player::recovery::classify_source_failure(error)?;
        let position_secs = self
            .playback
            .time_pos()
            .filter(|position| position.is_finite() && *position > 0.0)?;
        let song = self.queue.current()?;
        if song.is_radio_station()
            || self.prefetch.loaded_video_id.as_deref() != Some(song.video_id.as_str())
        {
            return None;
        }
        let watch_url = song.prefetch_target()?;
        let expected_video_id = song.video_id.clone();
        let logical_generation = self.prefetch.source_logical_generation;
        let origin_file_generation = self.prefetch.source_file_generation;
        let ticket = self.prefetch.source_recovery.begin_ticket(
            error,
            logical_generation,
            origin_file_generation,
        )?;
        crate::player::diagnostics::source_recovery_attempt(failure.id());
        let plan = SourceRecoveryPlan {
            expected_queue_rev: self.queue.rev(),
            expected_cursor: self.queue.cursor_pos(),
            expected_video_id,
            expected_loaded_video_id: self.prefetch.loaded_video_id.clone(),
            logical_generation,
            origin_file_generation,
            ticket,
            position_secs,
            paused: self.playback.paused,
        };
        let request = crate::player::recovery::LoadWithResume::source_recovery(
            watch_url,
            position_secs,
            plan.paused,
            crate::player::MediaSourceContext::OnDemand,
            ticket,
        );
        Some(self.player_intent(
            "source_recovery",
            PlayerCmd::LoadWithResume(request),
            PlayerCommit::SourceRecovery(Box::new(plan)),
        ))
    }

    pub(in crate::app) fn source_recovery_is_current(&self, plan: &SourceRecoveryPlan) -> bool {
        self.queue.planned_transition_matches(
            plan.expected_queue_rev,
            plan.expected_cursor,
            Some(&plan.expected_video_id),
            Some(plan.expected_cursor),
        ) && self.prefetch.loaded_video_id == plan.expected_loaded_video_id
            && self.prefetch.source_logical_generation == plan.logical_generation
            && self.prefetch.source_file_generation == plan.origin_file_generation
            && self.prefetch.source_recovery.accepts_ticket(
                plan.ticket,
                plan.logical_generation,
                plan.origin_file_generation,
            )
    }

    pub(in crate::app) fn commit_source_recovery(&mut self, plan: SourceRecoveryPlan) -> Vec<Cmd> {
        self.queue.validate_planned_transition(
            plan.expected_queue_rev,
            plan.expected_cursor,
            Some(&plan.expected_video_id),
            Some(plan.expected_cursor),
        );
        assert_eq!(
            self.prefetch.loaded_video_id, plan.expected_loaded_video_id,
            "loaded track changed before source-recovery commit"
        );
        assert!(
            self.prefetch.source_recovery.accepts_ticket(
                plan.ticket,
                plan.logical_generation,
                plan.origin_file_generation,
            ),
            "source-recovery correlation changed before commit"
        );
        assert!(self.prefetch.source_recovery.finish_ticket(plan.ticket));
        crate::player::diagnostics::source_recovery_outcome(
            crate::player::diagnostics::SourceRecoveryOutcome::AdmissionAccepted,
        );
        self.playback
            .request_quality
            .record_internal_retry(true, plan.paused);
        self.prefetch.source_file_generation = self.prefetch.source_file_generation.wrapping_add(1);

        // Publish saved position directly with one epoch bump and no transient zero.
        self.playback.clock.jump(
            Discontinuity::SourceRecovery,
            Some(plan.position_secs),
            Some(Instant::now()),
        );
        self.playback.paused = plan.paused;
        self.playback.cache_time = None;
        self.playback.cache_time_at = None;

        if self.prefetch.last_load_prefetched {
            self.prefetch.record_direct_url_failure();
        }
        self.prefetch.resolved.remove(&plan.expected_video_id);
        self.prefetch
            .watch_retry_attempted
            .insert(plan.expected_video_id.clone());
        self.prefetch.last_load_prefetched = false;
        self.status.kind = StatusKind::Info;
        self.status.text = t!(
            "Stream changed; resuming from the last position",
            "스트림이 변경되어 마지막 위치에서 다시 재생합니다",
            "ストリームが変わったため前回の位置から再開します"
        )
        .to_owned();
        self.dirty = true;
        Vec::new()
    }

    pub(crate) fn reject_source_recovery(&mut self, plan: &SourceRecoveryPlan) {
        let is_current = self.source_recovery_is_current(plan);
        self.prefetch
            .source_recovery
            .cancel_unadmitted_ticket(plan.ticket);
        if is_current {
            self.playback.request_quality.record_explicit_failure();
        }
        crate::player::diagnostics::source_recovery_outcome(
            crate::player::diagnostics::SourceRecoveryOutcome::AdmissionRejected,
        );
    }

    pub(crate) fn reject_prefetch_watch_retry(&mut self, plan: &PrefetchWatchRetryPlan) {
        if self.prefetch_watch_retry_is_current(plan) {
            self.playback.request_quality.record_explicit_failure();
        }
    }

    pub(in crate::app) fn prefetch_watch_retry_intent(
        &self,
        video_id: String,
        watch_url: String,
    ) -> Vec<Cmd> {
        let plan = PrefetchWatchRetryPlan {
            expected_queue_rev: self.queue.rev(),
            expected_cursor: self.queue.cursor_pos(),
            expected_video_id: video_id,
            expected_loaded_video_id: self.prefetch.loaded_video_id.clone(),
        };
        self.player_intent(
            "prefetch_watch_retry",
            PlayerCmd::load(
                watch_url,
                crate::player::MediaSourceContext::from_live(
                    self.queue.current().is_some_and(Song::is_radio_station),
                ),
            ),
            PlayerCommit::PrefetchWatchRetry(Box::new(plan)),
        )
    }

    pub(in crate::app) fn commit_prefetch_watch_retry(
        &mut self,
        plan: PrefetchWatchRetryPlan,
    ) -> Vec<Cmd> {
        self.queue.validate_planned_transition(
            plan.expected_queue_rev,
            plan.expected_cursor,
            Some(&plan.expected_video_id),
            Some(plan.expected_cursor),
        );
        assert_eq!(
            self.prefetch.loaded_video_id, plan.expected_loaded_video_id,
            "loaded track changed before prefetch retry commit"
        );
        assert!(
            self.prefetch.last_load_prefetched,
            "prefetch retry committed after its failed-load marker was cleared"
        );

        let prefetch_paused = self.prefetch.record_direct_url_failure();
        self.prefetch.resolved.remove(&plan.expected_video_id);
        self.prefetch
            .watch_retry_attempted
            .insert(plan.expected_video_id.clone());
        self.prefetch.last_load_prefetched = false;
        self.begin_source_logical_item();
        self.playback
            .request_quality
            .record_internal_retry(false, false);
        self.reset_progress();
        self.status.kind = StatusKind::Info;
        self.status.text = if prefetch_paused {
            t!(
                "Prefetched streams are being rejected — pausing prefetch and retrying this track",
                "미리 받은 스트림이 반복 거부됨 — 프리페치를 쉬고 같은 곡을 다시 시도",
                "先読みストリームが拒否され続けています — 先読みを休止して同じ曲を再試行"
            )
            .to_owned()
        } else {
            t!(
                "Prefetched stream was rejected — retrying this track",
                "미리 받은 스트림이 거부됨 — 같은 곡을 다시 시도",
                "先読みストリームが拒否されました — 同じ曲を再試行"
            )
            .to_owned()
        };
        tracing::info!(
            video_id = %plan.expected_video_id,
            prefetch_paused,
            "retrying failed prefetched stream via watch URL"
        );
        self.dirty = true;
        Vec::new()
    }

    pub(in crate::app) fn prefetch_watch_retry_is_current(
        &self,
        plan: &PrefetchWatchRetryPlan,
    ) -> bool {
        self.queue.planned_transition_matches(
            plan.expected_queue_rev,
            plan.expected_cursor,
            Some(&plan.expected_video_id),
            Some(plan.expected_cursor),
        ) && self.prefetch.loaded_video_id == plan.expected_loaded_video_id
            && self.prefetch.last_load_prefetched
    }

    /// Commit attempt timestamp with the seek so a rejected press cannot trigger false reconnect escalation.
    pub(in crate::app) fn radio_live_seek_intent(&self, target: f64) -> Vec<Cmd> {
        let Some(song) = self.queue.current() else {
            return Vec::new();
        };
        let plan = RadioLiveSeekPlan {
            expected_queue_rev: self.queue.rev(),
            expected_cursor: self.queue.cursor_pos(),
            expected_video_id: song.video_id.clone(),
            expected_paused: self.playback.paused,
            expected_video_paused_audio: self.video.paused_audio,
            target,
            attempted_at: Instant::now(),
        };
        vec![Cmd::PlayerControl(PlayerControl::Intent(Box::new(
            PlayerIntent::batch(
                "radio_live_seek",
                vec![
                    PlayerCmd::SetProperty {
                        name: "pause".to_owned(),
                        value: serde_json::Value::Bool(false),
                    },
                    PlayerCmd::exact_seek(target),
                ],
                PlayerCommit::RadioLiveSeek(Box::new(plan)),
            ),
        )))]
    }

    pub(in crate::app) fn commit_radio_live_seek(&mut self, plan: RadioLiveSeekPlan) -> Vec<Cmd> {
        debug_assert!(plan.target.is_finite() && plan.target >= 0.0);
        self.queue.validate_planned_transition(
            plan.expected_queue_rev,
            plan.expected_cursor,
            Some(&plan.expected_video_id),
            Some(plan.expected_cursor),
        );
        assert_eq!(
            self.playback.paused, plan.expected_paused,
            "pause state changed before live-seek commit"
        );
        assert_eq!(
            self.video.paused_audio, plan.expected_video_paused_audio,
            "video pause ownership changed before live-seek commit"
        );

        self.playback.paused = false;
        self.video.paused_audio = false;
        // Keep last reported playhead so a second press detects an unseekable live cache and reconnects.
        self.playback.clock.mark_discontinuity(Discontinuity::Seek);
        self.radio_resync_at = Some(plan.attempted_at);
        self.status.kind = StatusKind::Info;
        self.status.text = t!(
            "Re-synced to live",
            "실시간으로 다시 맞췄어요",
            "ライブに再同期しました"
        )
        .to_owned();
        self.dirty = true;
        Vec::new()
    }

    pub(in crate::app) fn radio_live_seek_is_current(&self, plan: &RadioLiveSeekPlan) -> bool {
        self.queue.planned_transition_matches(
            plan.expected_queue_rev,
            plan.expected_cursor,
            Some(&plan.expected_video_id),
            Some(plan.expected_cursor),
        ) && self.playback.paused == plan.expected_paused
            && self.video.paused_audio == plan.expected_video_paused_audio
    }

    pub(in crate::app) fn reconnect_radio_to_live(&mut self) -> Vec<Cmd> {
        let mut cmds = self.stay_on_current_track();
        Self::attach_track_commit_status(
            &mut cmds,
            StatusKind::Info,
            t!(
                "Reconnected to the live stream",
                "라이브 스트림에 다시 연결했어요",
                "ライブストリームに再接続しました"
            )
            .to_owned(),
        );
        cmds
    }
}
