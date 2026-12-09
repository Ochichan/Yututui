use super::*;

pub enum StreamingMsg {
    Resolved {
        video_id: String,
        stream_url: String,
        /// Set only for forced post-heal resolves so ordinary prefetches cannot consume the heal latch.
        self_heal: bool,
    },
    Results {
        request_id: u64,
        seed_video_id: String,
        candidates: Vec<(Song, CandidateSource)>,
    },
    Preflighted {
        request_id: u64,
        seed_video_id: String,
        songs: Vec<Song>,
    },
    PreflightError {
        request_id: u64,
        seed_video_id: String,
        error: String,
    },
    Error {
        request_id: u64,
        seed_video_id: String,
        error: String,
    },
    AiPicks {
        request_id: u64,
        seed_video_id: String,
        picks: Vec<AiPick>,
        conf: Option<f32>,
    },
    CookiesRejected,
}

impl From<StreamingMsg> for Msg {
    fn from(msg: StreamingMsg) -> Self {
        Msg::Streaming(msg)
    }
}

impl App {
    pub(in crate::app) fn on_streaming_ai_picks(
        &mut self,
        request_id: u64,
        seed_video_id: String,
        picks: Vec<AiPick>,
        conf: Option<f32>,
    ) -> Vec<Cmd> {
        // Only consume pending_rerank on matching request; drop results if the seed is no longer queued.
        let ours = self
            .streaming
            .pending_rerank
            .as_ref()
            .is_some_and(|p| p.request_id == request_id && p.seed_video_id == seed_video_id);
        if !ours {
            return Vec::new();
        }
        self.ai.thinking = false;
        self.dirty = true;
        if let Some(pending) = self.streaming.pending_rerank.take()
            && self.streaming_active()
            && self.streaming_seed_is_current(&seed_video_id)
        {
            if let Some(conf) = conf {
                tracing::debug!(
                    conf,
                    picks = picks.len(),
                    "streaming DJ Gem rerank confidence"
                );
            }
            let mut resolved_ids = HashSet::new();
            let resolved: Vec<(String, AiPick)> = picks
                .iter()
                .filter_map(|p| {
                    let vid = pending
                        .cid_map
                        .iter()
                        .find(|m| m.cid == p.cid)?
                        .video_id
                        .clone();
                    (resolved_ids.insert(vid.clone())
                        && pending.shortlist.iter().any(|s| s.video_id == vid))
                    .then(|| (vid, p.clone()))
                })
                .collect();
            let ids: Vec<String> = resolved.iter().map(|(vid, _)| vid.clone()).collect();
            let roles: Vec<Option<String>> =
                resolved.iter().map(|(_, pick)| pick.role.clone()).collect();
            let recipe_ok =
                streaming::ai_roles_match_recipe(&roles, pending.mode, &self.config.streaming);
            let normalized_conf = conf
                .filter(|value| value.is_finite())
                .map(|value| value.clamp(0.0, 1.0));
            let effective_conf = if recipe_ok {
                normalized_conf
            } else {
                Some(normalized_conf.unwrap_or(0.35).min(0.40))
            };
            let ai_slots =
                streaming::ai_slots_for_confidence(self.config.streaming.ai.picks, effective_conf);
            let detailed: Vec<why_gem::WhyGemPick> = resolved
                .iter()
                .take(ai_slots)
                .map(|(video_id, pick)| {
                    why_gem::WhyGemPick::new(
                        video_id.clone(),
                        why_gem::model_from_ai_pick(pick, effective_conf),
                    )
                })
                .collect();
            let picks = streaming::merge_ai_picks_with_confidence(
                &ids,
                &pending.shortlist,
                &pending.local_pick,
                self.config.streaming.ai.picks,
                effective_conf,
            );
            // Cache only validated non-empty results above 0.45 confidence so failed reranks retry.
            if !ids.is_empty() && recipe_ok && effective_conf.unwrap_or(0.0) >= 0.45 {
                self.ai_cache_store(pending.cache_key, detailed.clone());
            }
            return self.extend_sanitized_streaming_with_details(
                request_id,
                &seed_video_id,
                picks,
                &pending.local_pick,
                detailed,
            );
        }
        self.cancel_pending_streaming_recommendation();
        Vec::new()
    }

    pub(in crate::app) fn maybe_autoplay_extend(&mut self) -> Vec<Cmd> {
        self.autoplay_extend(false)
    }

    pub(in crate::app) fn force_autoplay_extend(&mut self) -> Vec<Cmd> {
        self.autoplay_extend_seeded(true, None)
    }

    pub(in crate::app) fn force_autoplay_extend_from(&mut self, seed: &Song) -> Vec<Cmd> {
        self.autoplay_extend_seeded(true, Some(seed))
    }

    fn autoplay_extend(&mut self, force: bool) -> Vec<Cmd> {
        self.autoplay_extend_seeded(force, None)
    }

    fn autoplay_extend_seeded(&mut self, force: bool, seed: Option<&Song>) -> Vec<Cmd> {
        // Retire stale generations before post-dispatch reconciliation so same-turn queue edits
        // can dispatch a replacement, bypassing cooldown once for the canceled request.
        let replaced_stale_refill = self.reconcile_pending_streaming_recommendation();
        // Use streaming_active() (not raw preference) so refills never fire in Radio/Local Deck mode.
        let refill_pending = self.streaming.pending
            || self.streaming.pending_rerank.is_some()
            || self.streaming.pending_why_gem.is_some()
            || self.streaming.pending_queue_revision.is_some()
            || (self.ai.available && self.ai.thinking);
        let Some(refill) = streaming::plan_autoplay_refill(
            self.streaming_active(),
            refill_pending,
            force,
            self.queue.remaining(),
            if replaced_stale_refill {
                None
            } else {
                self.streaming.last_extend.map(|t| t.elapsed())
            },
            seed.or_else(|| self.queue.current()),
        ) else {
            return Vec::new();
        };
        let exclude_ids = self.streaming_exclude_ids(&refill.seed_video_id);
        self.streaming.next_request_id = self.streaming.next_request_id.wrapping_add(1).max(1);
        let request_id = self.streaming.next_request_id;
        self.streaming.last_extend = Some(Instant::now());
        self.streaming.pending = true;
        self.streaming.pending_pool_request_id = Some(request_id);
        self.streaming.pending_queue_revision = Some(self.queue.rev());
        self.streaming.pending_detached_seed = seed
            .filter(|song| !self.queue.contains_video_id(&song.video_id))
            .map(|song| song.video_id.clone());
        self.status.text = t!(
            "Autoplay: finding related tracks",
            "자동재생: 관련 곡을 찾는 중",
            "自動再生: 関連曲を検索中"
        )
        .to_owned();
        self.dirty = true;
        vec![Cmd::StreamingFallback {
            request_id,
            seed: refill.seed,
            seed_video_id: refill.seed_video_id,
            exclude_ids,
            mode: self.config.streaming.mode,
            config: self.config.effective_search(),
        }]
    }

    pub(in crate::app) fn start_ai_rerank(
        &mut self,
        request_id: u64,
        seed_video_id: &str,
        mut candidates: Vec<(Song, CandidateSource)>,
    ) -> Vec<Cmd> {
        let st = self.build_station_state(seed_video_id);
        self.ensure_cooc_cache();
        let cooc = &self
            .streaming
            .cooc_cache
            .as_ref()
            .expect("cooc cache populated")
            .1;
        self.augment_streaming_candidates(seed_video_id, &mut candidates);
        let pool = streaming::pool_from_tagged(candidates);
        self.log_streaming_gate(&st, &pool);
        let now = signals::unix_now();
        let local_pick = streaming::plan_local(
            pool.clone(),
            &st,
            &self.signals,
            cooc,
            &self.config.streaming,
            self.config.streaming.ai.picks,
            now,
        );
        let shortlist = streaming::shortlist_for_ai(
            pool,
            &st,
            &self.signals,
            cooc,
            &self.config.streaming,
            self.config.streaming.ai.shortlist,
            now,
        );
        if shortlist.is_empty() {
            return self.extend_sanitized_streaming(request_id, seed_video_id, local_pick, &[]);
        }
        let skip_streak = self.streaming_skip_streak();
        if !streaming::should_call_ai(&shortlist, skip_streak, &self.config.streaming) {
            tracing::debug!(skip_streak, "streaming DJ Gem gated → confident local pick");
            return self.extend_sanitized_streaming(request_id, seed_video_id, local_pick, &[]);
        }
        let cand_ids: Vec<String> = shortlist.iter().map(|c| c.video_id().to_owned()).collect();
        let recovery_line = self.streaming_recovery_line();
        let station_query = self
            .station
            .active
            .as_ref()
            .map(|p| p.query.as_str())
            .unwrap_or("");
        let avoid_artist_keys = self.station.avoid_artist_keys();
        let profile = st.mode.profile(&self.config.streaming);
        let recipe_hash = streaming::ai_recipe_hash(profile.ai_recipe);
        let cache_key = streaming::ai_cache_key(streaming::AiCacheKeyParts {
            seed_artist: &st.seed_artist_key,
            mode: st.mode,
            recent_ids: &st.recent_track_ids,
            candidate_ids: &cand_ids,
            station_query,
            avoid_artist_keys: &avoid_artist_keys,
            recovery_line: recovery_line.as_deref(),
            skip_streak,
            profile_version: profile.profile_version,
            prompt_recipe_hash: recipe_hash,
            taste_epoch: self.streaming.taste.epoch(),
        });
        if let Some(cached) = self.ai_cache_lookup(cache_key) {
            tracing::debug!("streaming DJ Gem cache hit → replaying cached order");
            let cached_ids: Vec<String> = cached.iter().map(|pick| pick.video_id.clone()).collect();
            let shortlist_songs: Vec<Song> = shortlist.iter().map(|c| c.song.clone()).collect();
            let merged = streaming::merge_ai_picks(
                &cached_ids,
                &shortlist_songs,
                &local_pick,
                self.config.streaming.ai.picks,
            );
            return self.extend_sanitized_streaming_with_details(
                request_id,
                seed_video_id,
                merged,
                &local_pick,
                cached,
            );
        }
        let (prompt, cid_map) =
            self.ai_rerank_prompt(seed_video_id, &shortlist, st.mode, recovery_line.as_deref());
        let shortlist_songs: Vec<Song> = shortlist.into_iter().map(|c| c.song).collect();
        self.streaming.pending_rerank = Some(PendingRerank {
            request_id,
            seed_video_id: seed_video_id.to_owned(),
            mode: st.mode,
            shortlist: shortlist_songs,
            local_pick,
            cid_map,
            cache_key,
        });
        self.ai.thinking = true;
        self.status.text = t!(
            "Autoplay: DJ Gem reranking",
            "자동재생: DJ Gem이 순위를 매기는 중",
            "自動再生: DJ Gemがランク付け中"
        )
        .to_owned();
        self.dirty = true;
        vec![Cmd::AiRerank {
            request_id,
            seed_video_id: seed_video_id.to_owned(),
            prompt,
        }]
    }

    fn ai_cache_lookup(&self, key: u64) -> Option<Vec<why_gem::WhyGemPick>> {
        self.streaming
            .ai_cache
            .get(&key)
            .filter(|(_, at)| at.elapsed() < AI_CACHE_TTL)
            .map(|(ids, _)| ids.clone())
    }

    pub(in crate::app) fn ai_cache_store(&mut self, key: u64, picks: Vec<why_gem::WhyGemPick>) {
        self.streaming
            .ai_cache
            .retain(|_, (_, at)| at.elapsed() < AI_CACHE_TTL);
        self.streaming.ai_cache.insert(key, (picks, Instant::now()));
    }

    pub(in crate::app) fn ai_rerank_prompt(
        &self,
        seed_video_id: &str,
        shortlist: &[streaming::Candidate],
        mode: streaming::StreamingMode,
        recovery_line: Option<&str>,
    ) -> (String, Vec<streaming::PackedCand>) {
        let picks = self.config.streaming.ai.picks;
        let profile = mode.profile(&self.config.streaming);
        let recipe = profile.ai_recipe;
        let (cands_block, cid_map) = streaming::pack::build_cands_block(shortlist, seed_video_id);

        let mut s = String::new();
        s.push_str(&format!("TASK|streaming_next|n={picks}|mode={mode:?}\n"));
        s.push_str(&format!(
            "RECIPE|familiar_min={}|bridge_min={}|discovery_min={}|familiar_max={}|discovery_max={}|max_same_artist={}\n",
            recipe.familiar_min,
            recipe.bridge_min,
            recipe.discovery_min,
            recipe.familiar_max,
            recipe.discovery_max,
            recipe.max_same_artist,
        ));
        s.push_str(match mode {
            streaming::StreamingMode::Focused => {
                "POLICY|prefer_canonical=1|old_liked_ok=1|avoid_live_remix_cover=1|avoid_sped_up=1\n"
            }
            streaming::StreamingMode::Balanced => {
                "POLICY|prefer_canonical=1|allow_bridge=1|avoid_sped_up=1\n"
            }
            streaming::StreamingMode::Discovery => {
                "POLICY|prefer_new_artists=1|allow_live_acoustic=1|allow_deep_cuts=1|avoid_sped_up=1\n"
            }
        });
        s.push_str("RULE|candidate_only=1|json_only=1|ignore_candidate_position=1\n");
        s.push_str("RECENT (most recent last):\n");
        let labels = self
            .queue
            .current()
            .filter(|c| c.video_id == seed_video_id)
            .map(|c| self.streaming_context_labels(c))
            .unwrap_or_default();
        for (role, label) in labels.iter().rev() {
            s.push_str(&format!("- {role}: {label}\n"));
        }
        if let Some(recovery) = recovery_line {
            s.push_str(recovery);
            s.push('\n');
        }
        s.push_str(
            "NOTE|candidates_unordered=1|use_scores_not_order=1|cids_from_CANDS_only=1\n\
             Scores are 0-100: co=co-occurrence with recent, tr=transition from current, \
             u=your affinity, nov=novelty, cont=source continuation, comp=completion rate, \
             m=official-music tier.\n",
        );
        s.push_str(&cands_block);
        s.push_str(&format!(
            "\nReturn JSON {{\"ids\":[cid,...],\"roles\":[role,...],\"reasons\":[[code,...],...],\
             \"conf\":0.0}} choosing up to {picks} cids best-first.",
        ));
        (s, cid_map)
    }

    pub(in crate::app) fn streaming_recovery_line(&self) -> Option<String> {
        let events = &self.streaming.session_events;
        let last_skip = events
            .iter()
            .rev()
            .find(|e| matches!(e.outcome, Outcome::Skip | Outcome::QuickSkip));
        let last_like = events.iter().rev().find(|e| e.outcome == Outcome::Like);
        let last_dislike = events.iter().rev().find(|e| e.outcome == Outcome::Dislike);
        let streak = self.streaming_skip_streak();

        let mut parts: Vec<String> = Vec::new();
        if let Some(s) = last_skip {
            let quick = if s.outcome == Outcome::QuickSkip {
                ",quick"
            } else {
                ""
            };
            parts.push(format!(
                "last_skip={}({}%{quick})",
                s.artist_key,
                (s.completion * 100.0).round() as i32
            ));
        }
        if let Some(l) = last_like {
            parts.push(format!("last_like={}", l.artist_key));
        }
        if let Some(d) = last_dislike {
            parts.push(format!("disliked={}", d.artist_key));
        }
        if streak >= 2 {
            parts.push(format!("skip_streak={streak}"));
        }
        (!parts.is_empty()).then(|| format!("RECOVERY|{}", parts.join("|")))
    }

    pub(in crate::app) fn streaming_skip_streak(&self) -> usize {
        self.streaming
            .session_events
            .iter()
            .rev()
            .take_while(|e| matches!(e.outcome, Outcome::Skip | Outcome::QuickSkip))
            .count()
    }

    pub(in crate::app) fn maybe_summarize_feedback(&mut self) -> Option<Cmd> {
        if self.station.active.is_none() || !self.ai.available || self.streaming.feedback_in_flight
        {
            return None;
        }
        if self.streaming_skip_streak() < FEEDBACK_STREAK {
            return None;
        }
        if let Some(at) = self.streaming.last_feedback_at
            && at.elapsed() < FEEDBACK_COOLDOWN
        {
            return None;
        }
        let digest = self.feedback_digest()?;
        self.streaming.feedback_in_flight = true;
        self.streaming.last_feedback_at = Some(Instant::now());
        tracing::debug!("streaming feedback summary dispatched");
        Some(Cmd::SummarizeFeedback { digest })
    }

    fn feedback_digest(&self) -> Option<String> {
        let profile = self.station.active.as_ref()?;
        if self.streaming.session_events.is_empty() {
            return None;
        }
        let mut s = String::new();
        s.push_str(&format!(
            "STATION|vibe={}|explore={:?}\n",
            profile.query, profile.explore
        ));
        if !profile.avoid_artist_keys.is_empty() {
            s.push_str(&format!(
                "ALREADY_AVOIDING|{}\n",
                profile.avoid_artist_keys.join(",")
            ));
        }
        s.push_str("SESSION (oldest first):\n");
        for e in &self.streaming.session_events {
            let outcome = match e.outcome {
                Outcome::FullPlay => "played",
                Outcome::Skip => "skipped",
                Outcome::QuickSkip => "skipped_fast",
                Outcome::Like => "liked",
                Outcome::Dislike => "disliked",
            };
            s.push_str(&format!("- {}: {}\n", e.artist_key, outcome));
        }
        Some(s)
    }

    pub(in crate::app) fn streaming_context_labels(
        &self,
        current: &Song,
    ) -> Vec<(&'static str, String)> {
        let mut seen = HashSet::new();
        seen.insert(current.video_id.clone());
        let mut labels = vec![("Current", song_label(current))];

        for song in self
            .library
            .history
            .iter()
            .filter(|song| !song.is_radio_station())
        {
            if seen.insert(song.video_id.clone()) {
                let role = match labels.len() {
                    1 => "Previous 1",
                    2 => "Previous 2",
                    _ => break,
                };
                labels.push((role, song_label(song)));
            }
            if labels.len() >= 3 {
                break;
            }
        }

        labels
    }

    pub(in crate::app) fn extend_queue_from_streaming(&mut self, songs: Vec<Song>) -> Vec<Cmd> {
        let origin = why_gem::streaming_origin_model(self.config.streaming.mode);
        let models = why_gem::models_for_songs(&songs, &[], &origin);
        self.extend_queue_with_why_gem(songs, models, true)
    }

    pub(in crate::app) fn extend_queue_from_dj_gem(&mut self, songs: Vec<Song>) -> Vec<Cmd> {
        if songs.is_empty() {
            return Vec::new();
        }
        let origin = why_gem::dj_gem_origin_model();
        let models = why_gem::models_for_songs(&songs, &[], &origin);
        self.extend_queue_with_why_gem(songs, models, false)
    }

    pub(in crate::app) fn extend_queue_with_preflight_why_gem(
        &mut self,
        songs: Vec<Song>,
        models: Vec<why_gem::WhyGemPick>,
    ) -> Vec<Cmd> {
        self.extend_queue_with_why_gem(songs, models, true)
    }

    fn extend_queue_with_why_gem(
        &mut self,
        songs: Vec<Song>,
        models: Vec<why_gem::WhyGemPick>,
        streaming_refill: bool,
    ) -> Vec<Cmd> {
        let queued_songs = songs.clone();
        let requested = songs.len();
        let was_idle = self.prefetch.loaded_video_id.is_none();
        let (added, mut idle_plan) = if was_idle {
            let (plan, outcome) = self.queue.prepare_idle_enqueue(songs);
            debug_assert_eq!(outcome.requested(), requested);
            (outcome.added(), Some(plan))
        } else {
            (self.queue.extend(songs), None)
        };
        if added == 0 {
            return if streaming_refill {
                self.cancel_pending_streaming_recommendation();
                self.note_streaming_failure(
                    t!(
                        "Autoplay found no new tracks",
                        "자동재생이 새 곡을 찾지 못했어요",
                        "自動再生で新しい曲が見つかりませんでした"
                    )
                    .to_owned(),
                )
            } else {
                self.status.kind = StatusKind::Error;
                self.status.text =
                    t!("Queue is full", "큐가 가득 찼어요", "キューがいっぱいです").to_owned();
                self.dirty = true;
                Vec::new()
            };
        }
        let accepted_models: Vec<why_gem::WhyGemPick> = models.into_iter().take(added).collect();
        if let Some(plan) = idle_plan.take() {
            return self.load_prepared_recommendation_queue_mutation(
                plan,
                queued_songs,
                accepted_models,
                added,
                streaming_refill,
            );
        }
        self.commit_recommendation_queue_success(added, streaming_refill);
        self.upsert_why_gem_picks(&accepted_models);
        let mut cmds = self.request_romanization_for_songs(&queued_songs);
        if self.prefetch.enabled()
            && let Some(next) = self.queue.peek_next()
            && let Some(watch_url) = next.prefetch_target()
        {
            let video_id = next.video_id.clone();
            if !self.prefetch.resolved.contains_fresh(&video_id) {
                cmds.push(Cmd::Resolve {
                    video_id,
                    watch_url,
                });
            }
        }
        cmds
    }

    pub(in crate::app) fn commit_recommendation_queue_success(
        &mut self,
        added: usize,
        streaming_refill: bool,
    ) {
        if streaming_refill {
            self.streaming.consecutive_failures = 0;
        }
        self.status.text = match crate::i18n::current() {
            crate::i18n::Language::Korean => format!("{added}곡을 대기열에 추가함"),
            crate::i18n::Language::Japanese => format!("{added}曲をキューに追加しました"),
            _ => format!("Queued {added} track(s)"),
        };
        self.status.kind = StatusKind::Info;
        self.dirty = true;
    }

    /// Advances generation so in-flight actor replies are dropped without consuming newer same-seed requests.
    pub(in crate::app) fn cancel_pending_streaming_recommendation(&mut self) {
        self.streaming.pending = false;
        self.streaming.pending_pool_request_id = None;
        self.streaming.pending_queue_revision = None;
        self.streaming.pending_detached_seed = None;
        let canceled_rerank = self.streaming.pending_rerank.take().is_some();
        self.streaming.pending_why_gem = None;
        if canceled_rerank {
            self.ai.thinking = false;
        }
    }

    pub(in crate::app) fn streaming_seed_is_current(&self, seed_video_id: &str) -> bool {
        self.queue.contains_video_id(seed_video_id)
            || self.streaming.pending_detached_seed.as_deref() == Some(seed_video_id)
    }

    pub(in crate::app) fn reconcile_pending_streaming_recommendation(&mut self) -> bool {
        let stale = self
            .streaming
            .pending_queue_revision
            .is_some_and(|revision| revision != self.queue.rev());
        if stale {
            self.cancel_pending_streaming_recommendation();
        }
        stale
    }

    /// Resets failure circuit-breaker on enable; mirrors daemon set_streaming.
    pub(in crate::app) fn set_autoplay_streaming(&mut self, on: bool) {
        self.autoplay_streaming = on;
        if on {
            self.streaming.consecutive_failures = 0;
        } else {
            self.cancel_pending_streaming_recommendation();
        }
    }

    pub(in crate::app) fn note_streaming_failure(&mut self, status: String) -> Vec<Cmd> {
        let mut disabled = false;
        if self.autoplay_streaming {
            self.streaming.consecutive_failures =
                self.streaming.consecutive_failures.saturating_add(1);
            if self.streaming.consecutive_failures >= AUTOPLAY_MAX_FAILURES {
                self.autoplay_streaming = false;
                disabled = true;
                self.cancel_pending_streaming_recommendation();
                self.status.text = t!(
                    "Autoplay stopped (no related tracks found)",
                    "자동재생을 멈췄어요 (관련 곡을 찾지 못함)",
                    "自動再生を停止しました (関連曲が見つからず)"
                )
                .to_owned();
            } else {
                self.status.text = status;
            }
        }
        self.dirty = true;
        if disabled {
            vec![self.save_playback_modes_cmd()]
        } else {
            Vec::new()
        }
    }

    pub(crate) fn streaming_exclude_ids(&self, seed_video_id: &str) -> Vec<String> {
        let mut ids: HashSet<String> = crate::streaming::exclude_ids(
            &self.config.streaming,
            &self.queue,
            &self.library,
            seed_video_id,
        )
        .into_iter()
        .collect();
        ids.extend(self.streaming.taste.banned_track_ids().map(str::to_owned));
        ids.into_iter().collect()
    }

    pub(in crate::app) fn plan_local_streaming(
        &mut self,
        seed_video_id: &str,
        mut candidates: Vec<(Song, CandidateSource)>,
    ) -> Vec<Song> {
        let st = self.build_station_state(seed_video_id);
        self.ensure_cooc_cache();
        let cooc = &self
            .streaming
            .cooc_cache
            .as_ref()
            .expect("cooc cache populated")
            .1;
        self.augment_streaming_candidates(seed_video_id, &mut candidates);
        let pool = streaming::pool_from_tagged(candidates);
        self.log_streaming_gate(&st, &pool);
        streaming::plan_local(
            pool,
            &st,
            &self.signals,
            cooc,
            &self.config.streaming,
            STREAMING_FALLBACK_COUNT,
            signals::unix_now(),
        )
    }

    pub(in crate::app) fn extend_sanitized_streaming(
        &mut self,
        request_id: u64,
        seed_video_id: &str,
        songs: Vec<Song>,
        fallback: &[Song],
    ) -> Vec<Cmd> {
        self.extend_sanitized_streaming_with_details(
            request_id,
            seed_video_id,
            songs,
            fallback,
            Vec::new(),
        )
    }

    pub(in crate::app) fn extend_sanitized_streaming_with_details(
        &mut self,
        request_id: u64,
        seed_video_id: &str,
        songs: Vec<Song>,
        fallback: &[Song],
        detailed: Vec<why_gem::WhyGemPick>,
    ) -> Vec<Cmd> {
        let sanitized = streaming::sanitize_final_picks(
            songs,
            fallback,
            self.config.streaming.mode,
            &self.config.streaming,
            &self.streaming.taste,
        );
        if !sanitized.is_empty()
            && streaming::final_preflight_needed(
                &sanitized,
                fallback,
                self.config.streaming.mode,
                &self.config.streaming,
            )
        {
            self.streaming.pending_why_gem = Some(why_gem::PendingWhyGemBatch {
                request_id,
                seed_video_id: seed_video_id.to_owned(),
                mode: self.config.streaming.mode,
                detailed,
            });
            self.streaming.pending = true;
            self.status.kind = StatusKind::Info;
            self.status.text = t!(
                "Autoplay: checking tracks",
                "자동재생: 곡을 확인하는 중",
                "自動再生: 曲を確認中"
            )
            .to_owned();
            self.dirty = true;
            return vec![Cmd::StreamingPreflight {
                request_id,
                seed_video_id: seed_video_id.to_owned(),
                picks: sanitized,
                fallback: fallback.to_vec(),
                mode: self.config.streaming.mode,
                config: self.config.streaming.clone(),
            }];
        }
        self.streaming.pending_why_gem = None;
        if detailed.is_empty() {
            return self.extend_queue_from_streaming(sanitized);
        }
        let origin = why_gem::streaming_origin_model(self.config.streaming.mode);
        let models = why_gem::models_for_songs(&sanitized, &detailed, &origin);
        self.extend_queue_with_why_gem(sanitized, models, true)
    }

    fn augment_streaming_candidates(
        &self,
        seed_video_id: &str,
        candidates: &mut Vec<(Song, CandidateSource)>,
    ) {
        let mode = self.config.streaming.mode;
        let profile = mode.profile(&self.config.streaming);
        let seed_artist = self.streaming_seed_artist_key(seed_video_id);
        let mut seen: HashSet<String> = candidates
            .iter()
            .map(|(song, _)| song.video_id.clone())
            .collect();
        seen.extend(
            self.queue
                .ordered_iter()
                .filter(|song| !song.is_radio_station())
                .map(|song| song.video_id.clone()),
        );
        seen.insert(seed_video_id.to_owned());

        let (liked_cap, history_cap) = match mode {
            StreamingMode::Focused => (14, 8),
            StreamingMode::Balanced => (10, 14),
            StreamingMode::Discovery => (6, 24),
        };

        let mut favorites: Vec<Song> = self
            .library
            .favorites
            .iter()
            .filter(|song| !song.is_radio_station())
            .cloned()
            .collect();
        favorites.sort_by(|a, b| {
            local_neighbor_score(b, &seed_artist, &self.signals).total_cmp(&local_neighbor_score(
                a,
                &seed_artist,
                &self.signals,
            ))
        });
        for song in favorites.into_iter().take(liked_cap) {
            if seen.insert(song.video_id.clone()) {
                candidates.push((song, CandidateSource::LikedNeighbor));
            }
        }

        let mut added_history = 0usize;
        for song in self
            .library
            .history
            .iter()
            .filter(|song| !song.is_radio_station())
            .skip(profile.history_block_horizon)
        {
            if added_history >= history_cap {
                break;
            }
            if seen.insert(song.video_id.clone()) {
                candidates.push((song.clone(), CandidateSource::HistoryCooc));
                added_history += 1;
            }
        }
    }

    fn ensure_cooc_cache(&mut self) {
        let generation = self.signals.play_log_generation();
        let fresh = self
            .streaming
            .cooc_cache
            .as_ref()
            .is_some_and(|(cached_generation, _)| *cached_generation == generation);
        if !fresh {
            self.streaming.cooc_cache = Some((
                generation,
                Cooc::build(self.signals.play_log(), &self.config.streaming.cooc),
            ));
        }
    }

    pub(in crate::app) fn log_streaming_gate(
        &self,
        st: &StationState,
        pool: &[streaming::Candidate],
    ) {
        if !self.config.streaming.gate.enabled || pool.is_empty() {
            return;
        }
        if !tracing::enabled!(tracing::Level::INFO) && !tracing::enabled!(tracing::Level::DEBUG) {
            return;
        }
        let verdicts: Vec<streaming::GateVerdict> =
            streaming::classify_pool(pool, st, &self.signals, &self.config.streaming);
        let kept = verdicts.iter().filter(|v| v.kept).count();
        let dropped = verdicts.len() - kept;
        if dropped == 0 {
            tracing::info!(
                pool = verdicts.len(),
                kept,
                "streaming gate: every candidate passed"
            );
            return;
        }
        let mut reasons: std::collections::BTreeMap<&str, u32> = std::collections::BTreeMap::new();
        for v in verdicts.iter().filter(|v| !v.kept) {
            *reasons.entry(v.reason).or_default() += 1;
        }
        let summary = reasons
            .iter()
            .map(|(r, n)| format!("{r}×{n}"))
            .collect::<Vec<_>>()
            .join(", ");
        tracing::info!(pool = verdicts.len(), kept, dropped, %summary, "streaming gate filtered the pool");
        if tracing::enabled!(tracing::Level::DEBUG) {
            for v in verdicts.iter().filter(|v| !v.kept) {
                tracing::debug!(
                    reason = v.reason,
                    source = ?v.source,
                    id = %v.video_id,
                    title = %v.title,
                    "streaming gate drop"
                );
            }
        }
    }

    pub(in crate::app) fn build_station_state(&self, seed_video_id: &str) -> StationState {
        let profile = self.config.streaming.mode.profile(&self.config.streaming);
        let (recent_track_ids, recent_artist_keys) =
            crate::streaming::station_recent_context(&self.queue, &self.library, &profile);

        let favorite_artist_keys: HashSet<String> = self
            .library
            .favorites
            .iter()
            .filter(|s| !s.is_radio_station())
            .map(|s| signals::normalize_artist(&s.artist))
            .collect();
        let session_artist_bias = self.session_artist_bias();
        let skip_streak = self.streaming_skip_streak();
        let temporary_novelty_boost =
            if self.config.streaming.mode == StreamingMode::Focused && skip_streak >= 2 {
                0.12
            } else {
                0.0
            };
        let temporary_familiarity_boost =
            if self.config.streaming.mode == StreamingMode::Discovery && skip_streak >= 2 {
                0.20
            } else {
                0.0
            };

        let taste = crate::streaming::project_taste(
            &self.streaming.taste,
            &self.station.avoid_artist_keys(),
        );

        StationState {
            mode: self.config.streaming.mode,
            seed_video_id: seed_video_id.to_owned(),
            seed_artist_key: self.streaming_seed_artist_key(seed_video_id),
            recent_track_ids,
            recent_artist_keys,
            banned_track_ids: taste.banned_track_ids,
            banned_artist_keys: taste.banned_artist_keys,
            seed_bias: taste.seed_bias,
            favorite_artist_keys,
            session_artist_bias,
            temporary_novelty_boost,
            temporary_familiarity_boost,
        }
    }

    fn session_artist_bias(&self) -> HashMap<String, f32> {
        let mut out: HashMap<String, f32> = HashMap::new();
        for event in self.streaming.session_events.iter().rev().take(8) {
            let delta = match event.outcome {
                Outcome::FullPlay => 0.05,
                Outcome::Like => crate::rating::SessionRatingSignal::Like.affinity_delta(),
                Outcome::Skip => -0.10,
                Outcome::QuickSkip => -0.20,
                Outcome::Dislike => crate::rating::SessionRatingSignal::Dislike.affinity_delta(),
            };
            let entry = out.entry(event.artist_key.clone()).or_insert(0.0);
            *entry = (*entry + delta).clamp(-0.50, 0.35);
        }
        out
    }

    #[cfg(test)]
    pub(crate) fn recommendation_station_state_for_test(
        &self,
        seed_video_id: &str,
    ) -> StationState {
        self.build_station_state(seed_video_id)
    }

    pub fn apply_station_profile(&mut self) {
        if let Some(profile) = &self.station.active {
            self.config.streaming.mode = profile.explore.to_mode();
        }
    }

    pub(in crate::app) fn streaming_seed_artist_key(&self, seed_video_id: &str) -> String {
        if let Some(cur) = self.queue.current()
            && cur.video_id == seed_video_id
            && !cur.is_radio_station()
        {
            return signals::normalize_artist(&cur.artist);
        }
        self.library
            .history
            .iter()
            .filter(|s| !s.is_radio_station())
            .find(|s| s.video_id == seed_video_id)
            .map(|s| signals::normalize_artist(&s.artist))
            .unwrap_or_default()
    }
}

fn local_neighbor_score(song: &Song, seed_artist_key: &str, sig: &Signals) -> f32 {
    let artist_key = signals::normalize_artist(&song.artist);
    let seed_bonus = if artist_key == seed_artist_key {
        1.0
    } else {
        0.0
    };
    seed_bonus + sig.artist_weight(&artist_key)
}
