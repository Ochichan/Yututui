use super::*;
use crate::queue::{QueueMutationPlan, QueueReplacementDraft};

mod queue_removal;
mod why_gem;

#[derive(Clone, Copy)]
enum TrackMove {
    Next { auto: bool },
    Previous,
    Stay,
    MoveTo { cursor: usize },
}

#[derive(Clone, Copy)]
enum CursorTransition {
    Stay,
    MoveTo { cursor: usize },
}

impl CursorTransition {
    fn from_cursors(expected: usize, target: usize) -> Self {
        if expected == target {
            Self::Stay
        } else {
            Self::MoveTo { cursor: target }
        }
    }

    fn target(self, expected: usize) -> usize {
        match self {
            Self::Stay => expected,
            Self::MoveTo { cursor } => cursor,
        }
    }
}

#[derive(Clone, Default)]
pub(in crate::app) struct TrackPostCommit {
    pub(in crate::app) close_queue_popup: bool,
    pub(in crate::app) queue_removal_cursor: Option<usize>,
    pub(in crate::app) force_autoplay_extend: bool,
    pub(in crate::app) player_mode: bool,
    pub(in crate::app) romanize_songs: Vec<Song>,
    pub(in crate::app) persist_playback_modes: bool,
    pub(in crate::app) clear_heal_video_id: Option<String>,
    pub(in crate::app) error_skip: bool,
    pub(in crate::app) mode_switch: Option<super::mode_transition::ModeSwitchPlan>,
    pub(in crate::app) why_gem: Option<super::why_gem::WhyGemCommit>,
    pub(in crate::app) recommendation_queued: Option<why_gem::RecommendationQueuedCommit>,
    pub(in crate::app) taste: Option<crate::streaming::TasteEdit>,
    pub(in crate::app) detached_refill: Option<Song>,
}

#[derive(Clone, Default)]
pub(in crate::app) struct QueueReplacementOptions {
    pub(in crate::app) player_mode: bool,
    pub(in crate::app) romanize_all: bool,
    pub(in crate::app) persist_playback_modes: bool,
    pub(in crate::app) force_autoplay_extend: bool,
    /// None clears provenance on replacement; Some installs per-video models on admission.
    pub(in crate::app) why_gem: Option<Vec<super::why_gem::WhyGemPick>>,
}

#[derive(Clone)]
pub(in crate::app) struct PreparedTrackLoad {
    pub(in crate::app) song: Song,
    pub(in crate::app) destination: crate::playback_target::PlaybackDestination,
    pub(in crate::app) prefetched_url: Option<String>,
    pub(in crate::app) invalid_prefetch: Option<(String, String)>,
}

impl PreparedTrackLoad {
    pub(in crate::app) fn as_playback_load(&self) -> crate::player::PlaybackLoad {
        crate::player::PlaybackLoad::from_destination(
            self.destination.clone(),
            crate::player::MediaSourceContext::from_live(self.song.is_radio_station()),
        )
    }
}

#[derive(Clone)]
pub(in crate::app) struct SkippedCandidate {
    pub(in crate::app) song: Song,
    pub(in crate::app) reason: SkippedReason,
}

#[derive(Clone)]
pub(in crate::app) enum SkippedReason {
    UnplayableYoutube(String),
    InvalidUrl(String),
}

#[derive(Clone)]
enum TrackTransitionKind {
    Load {
        cursor: CursorTransition,
        load: Box<PreparedTrackLoad>,
    },
    End {
        /// Some when invalid candidates were exhausted; None leaves cursor unchanged on normal queue end.
        target_cursor: Option<usize>,
    },
}

#[derive(Clone)]
enum VideoFollowUp {
    Continue { status: String, video_url: String },
    AudioFallback,
    QueueEnded,
}

#[derive(Clone)]
pub struct TrackTransitionPlan {
    expected_queue_rev: u64,
    expected_cursor: usize,
    expected_video_id: Option<String>,
    mutation: Option<QueueMutationPlan>,
    recorder: Option<crate::recorder::RecorderTransitionPlan>,
    kind: TrackTransitionKind,
    outgoing: Option<bool>,
    listening_reason: crate::listening::ListeningLoadReason,
    skipped: Vec<SkippedCandidate>,
    status_after_commit: Option<(StatusKind, String)>,
    video_follow_up: Option<VideoFollowUp>,
    post_commit: TrackPostCommit,
}

impl TrackTransitionPlan {
    fn target_song(&self) -> Option<&Song> {
        match &self.kind {
            TrackTransitionKind::Load { load, .. } => Some(&load.song),
            TrackTransitionKind::End { .. } => None,
        }
    }

    fn is_load(&self) -> bool {
        matches!(self.kind, TrackTransitionKind::Load { .. })
    }
}

impl App {
    /// Preflight guard before admitting deferred startup/restart batches to mpv.
    pub(crate) fn track_transition_is_current(&self, plan: &TrackTransitionPlan) -> bool {
        let target_cursor = match &plan.kind {
            TrackTransitionKind::Load { cursor, .. } => Some(cursor.target(plan.expected_cursor)),
            TrackTransitionKind::End { target_cursor } => *target_cursor,
        };
        let queue_matches = plan.mutation.as_ref().map_or_else(
            || {
                self.queue.planned_transition_matches(
                    plan.expected_queue_rev,
                    plan.expected_cursor,
                    plan.expected_video_id.as_deref(),
                    target_cursor,
                )
            },
            |mutation| self.queue.mutation_matches(mutation),
        );
        queue_matches
            && plan
                .post_commit
                .clear_heal_video_id
                .as_deref()
                .is_none_or(|video_id| self.heal.pending_video_id.as_deref() == Some(video_id))
            && plan
                .post_commit
                .mode_switch
                .as_ref()
                .is_none_or(|mode| self.mode_switch_is_current(mode))
            && plan
                .recorder
                .as_ref()
                .is_some_and(|recorder| self.recorder_transition_is_current(recorder))
    }

    pub(crate) fn reject_track_transition(&mut self, plan: &TrackTransitionPlan) {
        if (plan.post_commit.error_skip || plan.post_commit.clear_heal_video_id.is_some())
            && self.track_transition_is_current(plan)
        {
            self.playback.request_quality.record_explicit_failure();
        }
        if plan
            .post_commit
            .recommendation_queued
            .as_ref()
            .is_some_and(|commit| commit.streaming_refill)
        {
            self.cancel_pending_streaming_recommendation();
        }
        let Some(mode_switch) = plan.post_commit.mode_switch.as_ref() else {
            return;
        };
        if let Some(token) = mode_switch.local_intent_token()
            && self.local_mode.pending_intent_token == Some(token)
        {
            self.local_mode.pending_intent_token = None;
        }
        if let Some(token) = mode_switch.local_import_search_confirmation_token()
            && self
                .local_mode
                .pending_import_search
                .as_ref()
                .is_some_and(|pending| pending.confirmation_token == token)
        {
            self.local_mode.pending_import_search = None;
        }
    }

    /// Advances without recording an outgoing signal; playback errors are not dislikes.
    #[cfg(test)]
    pub(in crate::app) fn advance(&mut self, auto: bool) -> Vec<Cmd> {
        self.prepare_track_transition(TrackMove::Next { auto }, None, TrackPostCommit::default())
    }

    pub(in crate::app) fn advance_after_error(&mut self) -> Vec<Cmd> {
        let cmds = self.prepare_track_transition(
            TrackMove::Next { auto: false },
            None,
            TrackPostCommit {
                error_skip: true,
                ..TrackPostCommit::default()
            },
        );
        if !cmds
            .iter()
            .any(|cmd| matches!(cmd, Cmd::PlayerControl(PlayerControl::Intent(_))))
        {
            self.playback.request_quality.record_explicit_failure();
        }
        cmds
    }

    pub(in crate::app) fn advance_with_outgoing(&mut self, auto: bool, full: bool) -> Vec<Cmd> {
        self.prepare_track_transition(
            TrackMove::Next { auto },
            Some(full),
            TrackPostCommit::default(),
        )
    }

    pub(in crate::app) fn previous_track(&mut self) -> Vec<Cmd> {
        self.prepare_track_transition(TrackMove::Previous, None, TrackPostCommit::default())
    }

    pub(in crate::app) fn stay_on_current_track(&mut self) -> Vec<Cmd> {
        self.prepare_track_transition(TrackMove::Stay, None, TrackPostCommit::default())
    }

    pub(in crate::app) fn resume_current_track(&mut self) -> Vec<Cmd> {
        self.prepare_track_transition(
            TrackMove::Stay,
            None,
            TrackPostCommit {
                force_autoplay_extend: self.autoplay_streaming,
                ..TrackPostCommit::default()
            },
        )
    }

    pub(in crate::app) fn reload_healed_track(&mut self, video_id: String) -> Vec<Cmd> {
        self.prepare_track_transition(
            TrackMove::Stay,
            None,
            TrackPostCommit {
                clear_heal_video_id: Some(video_id),
                ..TrackPostCommit::default()
            },
        )
    }

    pub(in crate::app) fn move_to_queue_track(&mut self, cursor: usize) -> Vec<Cmd> {
        self.prepare_track_transition(
            TrackMove::MoveTo { cursor },
            None,
            TrackPostCommit {
                close_queue_popup: true,
                ..TrackPostCommit::default()
            },
        )
    }

    fn prepare_track_transition(
        &mut self,
        movement: TrackMove,
        outgoing: Option<bool>,
        post_commit: TrackPostCommit,
    ) -> Vec<Cmd> {
        let expected_queue_rev = self.queue.rev();
        let expected_cursor = self.queue.cursor_pos();
        let expected_video_id = self.queue.current().map(|song| song.video_id.clone());
        let listening_reason = match movement {
            TrackMove::Next { auto: true } => crate::listening::ListeningLoadReason::Automatic,
            _ => crate::listening::ListeningLoadReason::Deliberate,
        };
        let first_cursor = match movement {
            TrackMove::Next { auto } => self.queue.plan_next_cursor(expected_cursor, auto),
            TrackMove::Previous => self.queue.plan_prev_cursor(expected_cursor),
            TrackMove::Stay => self
                .queue
                .song_at_cursor(expected_cursor)
                .map(|_| expected_cursor),
            TrackMove::MoveTo { cursor } => self.queue.plan_goto_cursor(cursor),
        };

        let Some(mut cursor) = first_cursor else {
            if matches!(movement, TrackMove::Stay | TrackMove::MoveTo { .. }) {
                return Vec::new();
            }
            return self.track_transition_intent(TrackTransitionPlan {
                expected_queue_rev,
                expected_cursor,
                expected_video_id,
                mutation: None,
                recorder: None,
                kind: TrackTransitionKind::End {
                    target_cursor: None,
                },
                outgoing,
                listening_reason,
                skipped: Vec::new(),
                status_after_commit: None,
                video_follow_up: None,
                post_commit,
            });
        };

        let mut skipped = Vec::new();
        let mut last_cursor = cursor;
        // Bounded to one pass so repeat-all cannot loop forever on an all-invalid queue.
        for _ in 0..self.queue.len() {
            let Some(song) = self.queue.song_at_cursor(cursor).cloned() else {
                break;
            };
            match self.prepare_track_load(song.clone()) {
                Ok(load) => {
                    return self.track_transition_intent(TrackTransitionPlan {
                        expected_queue_rev,
                        expected_cursor,
                        expected_video_id,
                        mutation: None,
                        recorder: None,
                        kind: TrackTransitionKind::Load {
                            cursor: CursorTransition::from_cursors(expected_cursor, cursor),
                            load: Box::new(load),
                        },
                        outgoing,
                        listening_reason,
                        skipped,
                        status_after_commit: None,
                        video_follow_up: None,
                        post_commit,
                    });
                }
                Err(reason) => skipped.push(SkippedCandidate { song, reason }),
            }
            last_cursor = cursor;
            let Some(next) = self.queue.plan_next_cursor(cursor, false) else {
                break;
            };
            cursor = next;
        }

        self.track_transition_intent(TrackTransitionPlan {
            expected_queue_rev,
            expected_cursor,
            expected_video_id,
            mutation: None,
            recorder: None,
            kind: TrackTransitionKind::End {
                target_cursor: Some(last_cursor),
            },
            outgoing,
            listening_reason,
            skipped,
            status_after_commit: None,
            video_follow_up: None,
            post_commit,
        })
    }

    /// Preparation advances only a cloned queue RNG; live state commits on PlayerCommit::Track.
    pub(in crate::app) fn replace_queue_and_load(
        &mut self,
        songs: Vec<Song>,
        start: usize,
        shuffle_override: Option<bool>,
        options: QueueReplacementOptions,
    ) -> Vec<Cmd> {
        let romanize_songs = if options.romanize_all {
            songs.clone()
        } else {
            Vec::new()
        };
        let mutation = self.queue.prepare_replacement(QueueReplacementDraft::new(
            songs,
            start,
            shuffle_override,
        ));
        self.prepare_queue_mutation_track_transition(
            mutation,
            TrackPostCommit {
                force_autoplay_extend: options.force_autoplay_extend,
                player_mode: options.player_mode,
                romanize_songs,
                persist_playback_modes: options.persist_playback_modes,
                why_gem: Some(options.why_gem.map_or(
                    super::why_gem::WhyGemCommit::Clear,
                    super::why_gem::WhyGemCommit::Replace,
                )),
                ..TrackPostCommit::default()
            },
            None,
        )
    }

    /// Non-empty restores emit Stop before Load; empty restores already emit Stop.
    pub(in crate::app) fn load_mode_switch_queue(
        &mut self,
        mutation: QueueMutationPlan,
        mode_switch: super::mode_transition::ModeSwitchPlan,
    ) -> Vec<Cmd> {
        let release_video_pause = mode_switch.releases_video_pause();
        let mut cmds = self.prepare_queue_mutation_track_transition(
            mutation,
            TrackPostCommit {
                mode_switch: Some(mode_switch),
                why_gem: Some(super::why_gem::WhyGemCommit::Clear),
                ..TrackPostCommit::default()
            },
            None,
        );
        let intent = cmds.iter_mut().find_map(|cmd| match cmd {
            Cmd::PlayerControl(PlayerControl::Intent(intent)) => Some(intent),
            _ => None,
        });
        let intent = intent.expect("mode switch must produce one track intent");
        intent.label = "mode_switch";
        if let Some(load_at) = intent
            .commands
            .iter()
            .position(|command| matches!(command, PlayerCmd::Load(_)))
        {
            intent.commands.insert(load_at, PlayerCmd::Stop);
        }
        if release_video_pause {
            // mpv pause state survives Stop/loadfile; release overlay pause in the same batch.
            intent.commands.push(PlayerCmd::SetProperty {
                name: "pause".to_owned(),
                value: serde_json::Value::Bool(false),
            });
        }
        cmds
    }

    fn track_transition_intent(&self, mut plan: TrackTransitionPlan) -> Vec<Cmd> {
        let recorder = self.prepare_recorder_teardown();
        let mut commands = Vec::with_capacity(5);
        commands.extend(self.recorder_transition_commands(&recorder));
        self.push_ab_loop_clear_if_set(&mut commands);
        debug_assert!(plan.recorder.is_none());
        plan.recorder = Some(recorder);
        match &plan.kind {
            TrackTransitionKind::Load { load, .. } => {
                let incoming = load.as_playback_load();
                let handoff = crate::crossfade::handoff_for_advance(
                    crate::crossfade::AdvanceCause::from_outgoing(plan.outgoing),
                    self.playback.loaded.as_ref(),
                    self.playback.duration,
                    &incoming,
                    self.audio.local_crossfade,
                    self.audio.overlap_support,
                    self.video.proc.is_some(),
                );
                commands.push(PlayerCmd::Load(incoming.with_handoff(handoff)));
                if let Some(af) = self.track_audio_filter() {
                    commands.push(PlayerCmd::SetAudioFilter(af));
                }
                commands.push(PlayerCmd::SetProperty {
                    name: "pause".to_owned(),
                    value: serde_json::Value::Bool(false),
                });
            }
            TrackTransitionKind::End { .. } => commands.push(PlayerCmd::Stop),
        }
        vec![Cmd::PlayerControl(PlayerControl::Intent(Box::new(
            PlayerIntent::batch(
                "track_transition",
                commands,
                PlayerCommit::Track(Box::new(plan)),
            ),
        )))]
    }

    /// Appends video pause after recorder-clear -> Load -> AF in the same ordered batch.
    pub(in crate::app) fn attach_video_track_follow_up(
        &mut self,
        cmds: &mut [Cmd],
        status: &str,
    ) -> bool {
        let target = cmds.iter().find_map(|cmd| match cmd {
            Cmd::PlayerControl(PlayerControl::Intent(intent)) => match &intent.commit {
                PlayerCommit::Track(plan) => plan.target_song().cloned(),
                _ => None,
            },
            _ => None,
        });
        let video_url = target.as_ref().and_then(|song| {
            self.recover_youtube_id(song)
                .map(|id| format!("https://www.youtube.com/watch?v={id}"))
        });

        let Some(intent) = cmds.iter_mut().find_map(|cmd| match cmd {
            Cmd::PlayerControl(PlayerControl::Intent(intent))
                if matches!(intent.commit, PlayerCommit::Track(_)) =>
            {
                Some(intent)
            }
            _ => None,
        }) else {
            return false;
        };
        let PlayerCommit::Track(plan) = &mut intent.commit else {
            unreachable!("track intent changed after matching")
        };
        plan.video_follow_up = Some(if !plan.is_load() {
            VideoFollowUp::QueueEnded
        } else if let Some(video_url) = video_url {
            intent.commands.push(PlayerCmd::SetProperty {
                name: "pause".to_owned(),
                value: serde_json::Value::Bool(true),
            });
            VideoFollowUp::Continue {
                status: status.to_owned(),
                video_url,
            }
        } else {
            VideoFollowUp::AudioFallback
        });
        true
    }

    pub(in crate::app) fn attach_track_commit_status(
        cmds: &mut [Cmd],
        kind: StatusKind,
        text: String,
    ) {
        if let Some(plan) = cmds.iter_mut().find_map(|cmd| match cmd {
            Cmd::PlayerControl(PlayerControl::Intent(intent)) => match &mut intent.commit {
                PlayerCommit::Track(plan) => Some(plan),
                _ => None,
            },
            _ => None,
        }) {
            plan.status_after_commit = Some((kind, text));
        }
    }

    pub(in crate::app) fn commit_track_transition(
        &mut self,
        plan: TrackTransitionPlan,
    ) -> Vec<Cmd> {
        let TrackTransitionPlan {
            expected_queue_rev,
            expected_cursor,
            expected_video_id,
            mut mutation,
            recorder,
            kind,
            outgoing,
            listening_reason,
            skipped,
            status_after_commit,
            video_follow_up,
            mut post_commit,
        } = plan;

        let target_cursor = match &kind {
            TrackTransitionKind::Load { cursor, .. } => Some(cursor.target(expected_cursor)),
            TrackTransitionKind::End { target_cursor } => *target_cursor,
        };
        // Check stale-plan guard before any mutation (including record_outgoing).
        if let Some(plan) = mutation.as_ref() {
            self.queue.validate_mutation(plan);
        } else {
            self.queue.validate_planned_transition(
                expected_queue_rev,
                expected_cursor,
                expected_video_id.as_deref(),
                target_cursor,
            );
        }
        if let Some(video_id) = post_commit.clear_heal_video_id.as_deref() {
            assert_eq!(
                self.heal.pending_video_id.as_deref(),
                Some(video_id),
                "self-heal marker changed before track-load commit"
            );
        }
        if let Some(plan) = post_commit.mode_switch.as_ref() {
            self.validate_mode_switch(plan);
        }
        let recorder = recorder.expect("track transition must carry recorder teardown");
        self.validate_recorder_transition(&recorder);
        let mut effects = if matches!(&kind, TrackTransitionKind::Load { .. }) {
            self.snapshot_listening_progress()
        } else {
            Vec::new()
        };
        if let Some(full) = outgoing {
            effects.extend(self.record_outgoing(full));
        }
        effects.extend(self.commit_recorder_transition(recorder));
        if let Some(plan) = post_commit.mode_switch.as_ref() {
            self.commit_mode_switch_before_track(plan);
        }

        let mut completed_heal = false;
        match kind {
            TrackTransitionKind::Load { cursor, load } => {
                let target_cursor = cursor.target(expected_cursor);
                if let Some(plan) = mutation.take() {
                    debug_assert_eq!(plan.cursor_pos(), target_cursor);
                    self.queue.commit_mutation(plan);
                } else {
                    self.queue.commit_planned_cursor(
                        expected_queue_rev,
                        expected_cursor,
                        expected_video_id.as_deref(),
                        target_cursor,
                    );
                }
                self.log_skipped_candidates(&skipped);
                let healed_video_id = post_commit.clear_heal_video_id.take();
                let is_internal_retry = healed_video_id.is_some() && skipped.is_empty();
                if post_commit.error_skip || (healed_video_id.is_some() && !skipped.is_empty()) {
                    self.playback.request_quality.record_unexpected_skip();
                }
                let start_paused = matches!(video_follow_up, Some(VideoFollowUp::Continue { .. }));
                effects.extend(self.commit_prepared_track_load(
                    *load,
                    listening_reason,
                    is_internal_retry,
                    start_paused,
                ));
                if let Some(video_id) = healed_video_id {
                    debug_assert_eq!(
                        self.heal.pending_video_id.as_deref(),
                        Some(video_id.as_str())
                    );
                    completed_heal = is_internal_retry;
                }
                // Any committed load settles or supersedes in-flight heals so late resolver replies cannot restart old tracks.
                self.heal.pending_video_id = None;
                self.heal.pending_is_load_retry = false;
            }
            TrackTransitionKind::End { target_cursor } => {
                if let Some(plan) = mutation.take() {
                    self.queue.commit_mutation(plan);
                } else if let Some(target_cursor) = target_cursor {
                    self.queue.commit_planned_cursor(
                        expected_queue_rev,
                        expected_cursor,
                        expected_video_id.as_deref(),
                        target_cursor,
                    );
                }
                self.log_skipped_candidates(&skipped);
                let had_heal = post_commit.clear_heal_video_id.take().is_some();
                if post_commit.error_skip || had_heal {
                    self.playback.request_quality.record_explicit_failure();
                }
                effects.extend(self.commit_playback_cleared());
                if !skipped.is_empty() {
                    self.status.kind = StatusKind::Error;
                    self.status.text = t!(
                        "No playable track remains in the queue",
                        "대기열에 재생할 수 있는 곡이 없습니다",
                        "キューに再生できる曲がありません"
                    )
                    .to_owned();
                }
                if !(post_commit.force_autoplay_extend || post_commit.detached_refill.is_some()) {
                    effects.extend(self.maybe_autoplay_extend());
                }
            }
        }

        self.commit_why_gem_post_commit(&mut post_commit);
        self.reconcile_why_gem();

        if post_commit.close_queue_popup {
            self.queue_popup.open = false;
            self.queue_popup.cursor = self.queue.cursor_pos();
            self.queue_popup.anchor = self.queue_popup.cursor;
        }
        if let Some(cursor) = post_commit.queue_removal_cursor {
            self.commit_queue_removal_ui(cursor);
        }
        if let Some(edit) = post_commit.taste.take() {
            let _ = self.streaming.taste.apply(edit);
        }
        if let Some(seed) = post_commit.detached_refill.take() {
            effects.extend(self.force_autoplay_extend_from(&seed));
        } else if post_commit.force_autoplay_extend {
            effects.extend(self.force_autoplay_extend());
        }
        if post_commit.player_mode {
            self.mode = Mode::Player;
        }
        if post_commit.persist_playback_modes {
            effects.push(self.save_playback_modes_cmd());
        }
        if !post_commit.romanize_songs.is_empty() {
            effects.extend(self.request_romanization_for_songs(&post_commit.romanize_songs));
        }
        if let Some(plan) = post_commit.mode_switch.take() {
            effects.extend(self.commit_mode_switch_after_track(plan));
        }

        if let Some((kind, text)) = status_after_commit {
            self.status.kind = kind;
            self.status.text = text;
            // Consume cookie notice only after the healed reload is admitted.
            if completed_heal {
                self.heal.cookies_rejected_unshown = false;
            }
        }

        match video_follow_up {
            Some(VideoFollowUp::Continue { status, video_url }) => {
                self.playback.paused = true;
                self.video.paused_audio = true;
                self.status.kind = StatusKind::Info;
                self.status.text = status;
                effects.push(Cmd::VideoLoad(video_url));
            }
            Some(VideoFollowUp::AudioFallback) => {
                self.close_video();
                self.video.paused_audio = false;
                self.status.kind = StatusKind::Info;
                self.status.text = t!(
                    "This track is local-only — continuing with audio",
                    "로컬 전용 트랙이라 소리로 이어서 재생해요",
                    "ローカル専用の曲のため音声で続けて再生します"
                )
                .to_owned();
            }
            Some(VideoFollowUp::QueueEnded) => {
                self.close_video();
                self.video.paused_audio = false;
                self.status.kind = StatusKind::Info;
                self.status.text =
                    t!("Queue ended", "큐가 끝났어요", "キューが終了しました").to_owned();
            }
            None => {}
        }
        self.dirty = true;
        effects
    }
}
