use super::*;

#[test]
fn g_enters_ai_from_player_and_library() {
    let mut app = app_playing(1, 0);
    app.update(Msg::Key(key(KeyCode::Char('g'))));
    assert_eq!(app.mode, Mode::Ai);
    assert_eq!(app.ai.focus, AiFocus::Input);
    // And from the library view.
    let mut app = app_playing(1, 0);
    app.update(Msg::Key(key(KeyCode::Char('l'))));
    app.update(Msg::Key(key(KeyCode::Char('g'))));
    assert_eq!(app.mode, Mode::Ai);
}

#[test]
fn ai_submit_without_key_shows_onboarding_error() {
    let mut app = app_playing(1, 0); // ai_available defaults to false
    app.update(Msg::Key(key(KeyCode::Char('g'))));
    for c in "play jazz".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }
    let cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    assert!(ask_ai(&cmds).is_none(), "no AskAi without a key");
    assert!(!app.ai.thinking);
    // Transcript holds the user prompt plus an error line.
    let error = app.ai.messages.last().unwrap();
    assert_eq!(error.role, AiRole::Error);
    assert_eq!(
        error.text,
        "No Gemini API key. Add one under Settings > DJ Gem or set GEMINI_API_KEY."
    );
    assert!(
        app.ai
            .messages
            .iter()
            .any(|m| m.role == AiRole::User && m.text == "play jazz")
    );
}

#[test]
fn ai_submit_with_key_emits_ask_and_sets_thinking() {
    let mut app = app_playing(1, 0);
    app.ai.available = true;
    app.update(Msg::Key(key(KeyCode::Char('g'))));
    for c in "play lofi".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }
    let cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    assert_eq!(ask_ai(&cmds), Some("play lofi"));
    assert!(app.ai.thinking);
    assert!(app.ai.input.is_empty());
    // A second submit while thinking is ignored (no duplicate request).
    for c in "more".chars() {
        app.update(Msg::Key(key(KeyCode::Char(c))));
    }
    let cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    assert!(ask_ai(&cmds).is_none());
}

#[test]
fn ai_play_tracks_on_empty_queue_starts_playback() {
    let mut app = App::new(100);
    assert!(app.queue.is_empty());
    let mut cmds = app.update(AiMsg::PlayTracks(songs(3)));
    assert!(
        app.queue.is_empty(),
        "preparation must not replace the queue"
    );
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(current(&app), "id0");
    assert_loads_video(&cmds, "id0");
}

#[test]
fn highlighted_ai_suggestion_replaces_from_the_selected_row_only_after_admission() {
    let mut app = app_playing(2, 0);
    app.mode = Mode::Ai;
    app.ai.suggestions = songs(4);
    app.ai.suggestions_selected = 2;
    let before = serde_json::to_value(app.queue.snapshot()).unwrap();
    let before_rev = app.queue.rev();

    let mut cmds = app.play_ai_suggestion();
    assert_eq!(serde_json::to_value(app.queue.snapshot()).unwrap(), before);
    assert_eq!(app.queue.rev(), before_rev);
    assert_eq!(app.mode, Mode::Ai);

    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(current(&app), "id2");
    assert_eq!(app.queue.len(), 4);
    assert_ne!(app.queue.rev(), before_rev);
    assert_eq!(app.mode, Mode::Ai);
    assert_loads_video(&cmds, "id2");
}

#[test]
fn ai_enqueue_reports_count_and_extends() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(2, 0); // queue has id0, id1
    app.update(AiMsg::Enqueue(songs(3)));
    assert_eq!(app.queue.len(), 5);
    assert!(app.status.text.contains("Queued"));
}

#[test]
fn ai_error_clears_thinking() {
    let mut app = app_playing(1, 0);
    app.ai.thinking = true;
    app.update(AiMsg::Error("boom".to_owned()));
    assert!(!app.ai.thinking);
    assert_eq!(app.ai.messages.last().unwrap().role, AiRole::Error);
}

#[test]
fn ai_transcript_scrolls_history_and_new_chat_snaps_to_latest() {
    let mut app = App::new(100);
    app.mode = Mode::Ai;
    for i in 0..30 {
        app.ai.messages.push(AiMessage {
            role: AiRole::Ai,
            text: format!("message {i}"),
        });
    }

    let backend = TestBackend::new(80, 18);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| crate::ui::render(f, &app)).unwrap();
    let viewport = app.bridges.ai_transcript_scroll.viewport();
    let content_len = app.bridges.ai_transcript_copy_lines.borrow().len();
    assert!(content_len > viewport, "transcript should overflow");
    assert_eq!(
        app.bridges.ai_transcript_scroll.offset(),
        content_len - viewport,
        "first render should show the newest chat"
    );
    let row = app
        .hits
        .regions()
        .iter()
        .find_map(|b| match b.target {
            MouseTarget::AiTranscriptRow(_) => Some(b.rect),
            _ => None,
        })
        .expect("rendered transcript row");

    app.update(Msg::MouseScroll {
        up: true,
        col: row.x,
        row: row.y,
        ctrl: false,
    });
    assert!(
        app.bridges.ai_transcript_scroll.offset() < content_len - viewport,
        "wheel up should move to older chat"
    );

    app.update(AiMsg::Chat("fresh answer".to_owned()));
    terminal.draw(|f| crate::ui::render(f, &app)).unwrap();
    let content_len = app.bridges.ai_transcript_copy_lines.borrow().len();
    assert_eq!(
        app.bridges.ai_transcript_scroll.offset(),
        content_len - app.bridges.ai_transcript_scroll.viewport(),
        "new chat should snap back to the latest line"
    );
}

#[test]
fn dragging_ai_transcript_rows_copies_selection() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = App::new(100);
    app.mode = Mode::Ai;
    app.ai.messages.push(AiMessage {
        role: AiRole::User,
        text: "play jazz".to_owned(),
    });
    app.ai.messages.push(AiMessage {
        role: AiRole::Ai,
        text: "queued something mellow".to_owned(),
    });

    let backend = TestBackend::new(80, 18);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| crate::ui::render(f, &app)).unwrap();
    let rows: Vec<Rect> = app
        .hits
        .regions()
        .iter()
        .filter_map(|b| match b.target {
            MouseTarget::AiTranscriptRow(_) => Some(b.rect),
            _ => None,
        })
        .collect();
    assert!(rows.len() >= 2, "need at least two transcript rows");

    app.update(Msg::MouseClick {
        col: rows[0].x,
        row: rows[0].y,
        multi: false,
    });
    app.update(Msg::MouseDrag {
        col: rows[1].x,
        row: rows[1].y,
    });
    app.update(Msg::MouseLeftUp);

    assert_eq!(app.status.kind, StatusKind::Info);
    assert_eq!(
        app.status.text,
        t!(
            "✓ Chat selection copied to clipboard",
            "✓ 선택한 채팅이 클립보드에 복사됐어요",
            "✓ 選択したチャットをクリップボードにコピーしました"
        )
    );
}

#[test]
fn clicking_ai_model_label_cycles_model_live_and_persists() {
    let mut app = App::new(100);
    app.mode = Mode::Ai;
    app.ai.model = crate::ai::GeminiModel::FlashLite;
    app.config.gemini_model = crate::ai::GeminiModel::FlashLite;
    let next = app.ai.model.cycled(true);

    let cmds = click_target(&mut app, MouseTarget::AiModel);

    assert_eq!(app.ai.model, next);
    assert_eq!(app.config.gemini_model, next);
    assert_eq!(save_config(&cmds).unwrap().gemini_model, next);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::SetAiModel(model) if *model == next)),
        "click should hot-swap the running DJ Gem actor"
    );
    assert_eq!(app.status.kind, StatusKind::Info);
    assert!(app.status.text.contains(next.label()));
}

#[test]
fn ai_suggestion_rows_are_clickable_choices() {
    let mut app = App::new(100);
    app.mode = Mode::Ai;
    app.ai.messages.push(AiMessage {
        role: AiRole::User,
        text: "hide onboarding art".to_owned(),
    });
    app.ai.suggestions = songs(4);

    let backend = TestBackend::new(80, 20);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| crate::ui::render(f, &app)).unwrap();
    let row = app
        .hits
        .regions()
        .iter()
        .find_map(|b| match b.target {
            MouseTarget::AiSuggestionRow(2) => Some(b.rect),
            _ => None,
        })
        .expect("rendered DJ Gem suggestion row");

    app.update(Msg::MouseClick {
        col: row.x,
        row: row.y,
        multi: false,
    });
    assert_eq!(app.ai.focus, AiFocus::Suggestions);
    assert_eq!(app.ai.suggestions_selected, 2);
}

#[test]
fn ai_streaming_circuit_breaker_disables_after_repeated_empties() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(1, 0);
    app.autoplay_streaming = true;
    for _ in 0..AUTOPLAY_MAX_FAILURES {
        app.extend_queue_from_streaming(Vec::new()); // an autoplay refill resolved nothing
    }
    assert!(
        !app.autoplay_streaming,
        "streaming disabled after repeated empty extends"
    );
    assert!(app.status.text.contains("Autoplay stopped"));
}

#[test]
fn ai_streaming_hands_a_local_shortlist_to_the_reranker() {
    let mut app = app_playing(1, 0); // current id0 is already in history
    let current = app.queue.current().cloned().unwrap();
    app.library_mut()
        .record_play(&Song::remote("prev2", "previous two", "artist b", "0:10"));
    app.library_mut()
        .record_play(&Song::remote("prev1", "previous one", "artist a", "0:10"));
    app.library_mut().record_play(&current); // current can be present in history; don't duplicate it.
    app.ai.available = true;
    app.autoplay_streaming = true;
    app.streaming.pending = true;
    app.streaming.pending_pool_request_id = Some(1);

    // The fetched pool flows through the local engine; a diverse shortlist goes to the DJ Gem.
    let cmds = app.update(StreamingMsg::Results {
        request_id: 1,
        seed_video_id: "id0".to_owned(),
        candidates: vec![
            (
                Song::remote("cand1", "Track One", "band one", "3:00"),
                CandidateSource::WatchPlaylist,
            ),
            (
                Song::remote("cand2", "Track Two", "band two", "3:10"),
                CandidateSource::YtdlpStreaming,
            ),
            (
                Song::remote("cand3", "Track Three", "band three", "3:20"),
                CandidateSource::WatchPlaylist,
            ),
        ],
    });

    let (seed_id, prompt) = ai_rerank(&cmds).expect("a DJ Gem rerank command");
    assert_eq!(seed_id, "id0");
    assert!(
        cmds.iter()
            .any(|cmd| matches!(cmd, Cmd::AiRerank { request_id: 1, .. }))
    );
    // Compact protocol header + candidate pack.
    assert!(prompt.contains("TASK|streaming_next"));
    assert!(prompt.contains("CANDS"));
    // Recent session context (current + the two previous tracks).
    assert!(prompt.contains("- Current: t0 — a"));
    assert!(prompt.contains("- Previous 1: previous one — artist a"));
    assert!(prompt.contains("- Previous 2: previous two — artist b"));
    // Candidates appear by title under opaque cids; the raw video ids stay hidden so the
    // model can't read rank off them.
    assert!(prompt.contains("Track One"));
    assert!(prompt.contains("Track Two"));
    assert!(
        !prompt.contains("cand1"),
        "raw video ids must not leak into the pack"
    );
    assert!(app.ai.thinking, "the rerank is in flight");
    assert!(
        app.streaming.pending_rerank.is_some(),
        "shortlist + local pick stashed for validation"
    );
    assert_eq!(
        app.streaming
            .pending_rerank
            .as_ref()
            .map(|pending| pending.request_id),
        Some(1)
    );
    assert!(!app.streaming.pending, "the pool fetch is done");
}

#[test]
fn ai_result_cache_replays_an_identical_refill_without_a_second_call() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(1, 0); // current id0
    app.ai.available = true;
    app.autoplay_streaming = true;
    // Force the call through the gate so this exercises the cache, not the smart gate.
    app.config.streaming.ai.ambiguity_gap = 1.0;
    app.streaming.pending = true;
    app.streaming.pending_pool_request_id = Some(1);

    let src = CandidateSource::YtdlpStreaming;
    let candidates = vec![
        (Song::remote("cand1", "Track One", "band one", "3:00"), src),
        (Song::remote("cand2", "Track Two", "band two", "3:10"), src),
        (
            Song::remote("cand3", "Track Three", "band three", "3:20"),
            src,
        ),
    ];

    // First refill misses the cache → a DJ Gem call goes out, the rerank is stashed, and (on the DJ Gem
    // path) the queue is left untouched, so the next refill recomputes the *same* cache key.
    let cmds = app.update(StreamingMsg::Results {
        request_id: 1,
        seed_video_id: "id0".to_owned(),
        candidates: candidates.clone(),
    });
    assert!(ai_rerank(&cmds).is_some(), "first refill spends a call");
    let pending = app
        .streaming
        .pending_rerank
        .as_ref()
        .expect("rerank stashed");
    let key = pending.cache_key;
    let cached_id = pending.cid_map[0].video_id.clone(); // a real shortlist track

    // Seed the cache as if that rerank had resolved to `cached_id`, then clear the in-flight flags
    // (queue/history untouched → the next identical refill keys to the same entry).
    app.ai_cache_store(
        key,
        vec![why_gem::WhyGemPick::new(
            cached_id.clone(),
            why_gem::dj_gem_origin_model(),
        )],
    );
    app.streaming.pending_rerank = None;
    app.ai.thinking = false;
    app.streaming.pending = false;
    app.streaming.pending_pool_request_id = None;
    app.streaming.last_extend = None;

    // Second identical refill hits the cache → no call; the cached ordering is enqueued directly.
    app.streaming.pending = true;
    app.streaming.pending_pool_request_id = Some(2);
    let cmds = app.update(StreamingMsg::Results {
        request_id: 2,
        seed_video_id: "id0".to_owned(),
        candidates,
    });
    assert!(
        ai_rerank(&cmds).is_none(),
        "cache hit: no second DJ Gem call"
    );
    assert!(
        !app.ai.thinking,
        "cache hit never marks the assistant as thinking"
    );
    assert!(
        app.streaming.pending_rerank.is_none(),
        "cache hit stashes nothing to validate"
    );
    assert!(
        app.queue.contains_video_id(&cached_id),
        "cached ordering enqueued"
    );
    assert!(
        app.why_gem_for(&cached_id).is_some(),
        "cache hit restores per-track provenance"
    );
}

#[test]
fn ai_set_station_profile_applies_mode_and_avoids_artists() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(1, 0); // current id0

    let cmds = app.update(AiMsg::SetStationProfile {
        query: "rainy day".to_owned(),
        explore: Some("tight".to_owned()),
        avoid_artists: vec!["Nickelback".to_owned()],
    });

    // The explore level drives the live engine mode, and the profile is stashed for persistence.
    assert_eq!(
        app.config.streaming.mode,
        crate::streaming::StreamingMode::Focused
    );
    assert_eq!(
        app.station.active.as_ref().expect("station stashed").query,
        "rainy day"
    );
    // Both the station and the (now-mode-changed) config are persisted.
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::StationProfile)))
    );
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Config(_))))
    );

    // The avoided artist flows into the station state every refill reads.
    let st = app.build_station_state("id0");
    let want = crate::signals::normalize_artist("Nickelback");
    assert!(
        st.banned_artist_keys.contains(&want),
        "avoided artist is banned in refills"
    );
}

#[test]
fn station_patch_folds_feedback_into_avoid_list_and_clears_inflight() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(1, 0);
    app.station.active = Some(crate::station::StationProfile::from_intent(
        "late night",
        Some("wide"),
        &[],
    ));
    app.streaming.feedback_in_flight = true;

    let cmds = app.update(AiMsg::StationPatch {
        down_artists: vec!["Nickelback".to_owned()],
        boost_artists: vec![],
    });

    // The in-flight guard always clears so the next streak can fire again.
    assert!(
        !app.streaming.feedback_in_flight,
        "in-flight guard cleared on patch"
    );
    // The down-voted artist is now avoided in every refill, and the change is persisted.
    let want = crate::signals::normalize_artist("Nickelback");
    assert!(
        app.station
            .active
            .as_ref()
            .unwrap()
            .avoid_artist_keys
            .contains(&want)
    );
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::StationProfile)))
    );
}

#[test]
fn feedback_summary_fires_once_per_skip_streak_when_gated_open() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(1, 0);
    app.ai.available = true;
    app.station.active = Some(crate::station::StationProfile::from_intent(
        "drive",
        Some("balanced"),
        &[],
    ));
    // A trailing skip streak at the trigger threshold (FEEDBACK_STREAK = 3).
    for _ in 0..3 {
        app.record_session_event("some artist", Outcome::QuickSkip, 0.05);
    }

    // First call past the gate: dispatches a summary and arms the in-flight guard.
    let cmd = app.maybe_summarize_feedback();
    assert!(
        matches!(cmd, Some(Cmd::SummarizeFeedback { .. })),
        "streak + active station → summary"
    );
    assert!(app.streaming.feedback_in_flight);
    // A second call while one is in flight is a no-op (single-flight).
    assert!(
        app.maybe_summarize_feedback().is_none(),
        "in-flight guard suppresses duplicates"
    );
}

#[test]
fn streaming_ai_picks_require_the_exact_same_seed_generation() {
    let mut app = app_playing(2, 0);
    app.ai.available = true;
    app.autoplay_streaming = true;
    app.ai.thinking = true;
    app.streaming.pending_rerank = Some(PendingRerank {
        request_id: 2,
        seed_video_id: "current-seed".to_owned(),
        mode: crate::streaming::StreamingMode::Balanced,
        shortlist: vec![Song::remote("s1", "S1", "a", "3:00")],
        local_pick: vec![Song::remote("s1", "S1", "a", "3:00")],
        cid_map: vec![crate::streaming::PackedCand {
            cid: "c1".to_owned(),
            video_id: "s1".to_owned(),
        }],
        cache_key: 0,
    });

    // An older result for the same seed must not consume the newer in-flight rerank.
    app.update(StreamingMsg::AiPicks {
        request_id: 1,
        seed_video_id: "current-seed".to_owned(),
        picks: vec![AiPick {
            cid: "c1".to_owned(),
            role: None,
            reasons: vec![],
        }],
        conf: None,
    });
    assert!(
        app.streaming.pending_rerank.is_some(),
        "stale result leaves the current rerank intact"
    );
    assert!(
        app.ai.thinking,
        "stale result leaves the current spinner intact"
    );
    app.update(AiMsg::Thinking(false));
    assert!(
        app.ai.thinking,
        "a canceled generation's trailing telemetry cannot hide the current spinner"
    );
    assert!(!app.queue.contains_video_id("s1"));
}

#[test]
fn metadata_preflight_requires_the_exact_same_seed_generation() {
    let mut app = app_playing(2, 0);
    app.autoplay_streaming = true;
    app.streaming.pending = true;
    app.streaming.pending_why_gem = Some(why_gem::PendingWhyGemBatch {
        request_id: 52,
        seed_video_id: "id0".to_owned(),
        mode: crate::streaming::StreamingMode::Balanced,
        detailed: vec![why_gem::WhyGemPick::new(
            "new",
            crate::remote::proto::WhyGemModel {
                slot: "bridge".to_owned(),
                reasons: vec!["tr".to_owned()],
                confidence: serde_json::Number::from_f64(0.8),
            },
        )],
    });

    app.update(StreamingMsg::Preflighted {
        request_id: 51,
        seed_video_id: "id0".to_owned(),
        songs: vec![Song::remote("old", "Old", "Artist", "3:00")],
    });

    assert!(
        app.streaming.pending,
        "stale response must not settle live work"
    );
    assert_eq!(
        app.streaming
            .pending_why_gem
            .as_ref()
            .map(|pending| pending.request_id),
        Some(52)
    );
    assert!(!app.queue.contains_video_id("old"));

    app.update(StreamingMsg::Preflighted {
        request_id: 52,
        seed_video_id: "id0".to_owned(),
        songs: vec![Song::remote("new", "New", "Artist", "3:00")],
    });

    assert!(!app.streaming.pending);
    assert!(app.streaming.pending_why_gem.is_none());
    assert!(app.queue.contains_video_id("new"));
    assert_eq!(
        app.why_gem_for("new").map(|model| model.slot.as_str()),
        Some("bridge")
    );
}

#[test]
fn why_gem_records_final_rerank_per_track_and_targets_the_queue_selection() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(2, 0); // queue id0 (current), id1
    app.ai.available = true;
    app.autoplay_streaming = true;
    app.ai.thinking = true;
    app.streaming.pending_rerank = Some(PendingRerank {
        request_id: 1,
        seed_video_id: "id0".to_owned(),
        mode: crate::streaming::StreamingMode::Balanced,
        shortlist: vec![
            Song::remote("s1", "First Song", "Artist One", "3:00"),
            Song::remote("s2", "Second Song", "Artist Two", "3:00"),
        ],
        local_pick: vec![Song::remote("s2", "Second Song", "Artist Two", "3:00")],
        cid_map: vec![
            crate::streaming::PackedCand {
                cid: "c1".to_owned(),
                video_id: "s1".to_owned(),
            },
            crate::streaming::PackedCand {
                cid: "c2".to_owned(),
                video_id: "s2".to_owned(),
            },
        ],
        cache_key: 0,
    });

    app.update(StreamingMsg::AiPicks {
        request_id: 1,
        seed_video_id: "id0".to_owned(),
        picks: vec![
            AiPick {
                cid: "c1".to_owned(),
                role: Some("bridge".to_owned()),
                reasons: vec!["tr".to_owned(), "u".to_owned()],
            },
            AiPick {
                cid: "c2".to_owned(),
                role: Some("core".to_owned()),
                reasons: vec!["co".to_owned()],
            },
        ],
        conf: Some(0.75),
    });

    let first = app.why_gem_for("s1").expect("final first pick recorded");
    assert_eq!(first.slot, "bridge");
    assert_eq!(first.reasons, ["tr", "u"]);
    assert_eq!(
        first
            .confidence
            .as_ref()
            .and_then(serde_json::Number::as_f64),
        Some(0.75)
    );
    let second = app.why_gem_for("s2").expect("final second pick recorded");
    assert_eq!(second.slot, "core");

    // With Queue open, `w` targets its selected row rather than the current track.
    app.open_queue_popup();
    app.queue_popup.cursor = app
        .queue
        .ordered_iter()
        .position(|song| song.video_id == "s1")
        .expect("s1 is queued");
    app.update(Msg::Key(key(KeyCode::Char('w'))));
    assert_eq!(
        app.overlays.why_gem_video_id.as_deref(),
        Some("s1"),
        "w opens the selected row's card"
    );
    app.update(Msg::Key(key(KeyCode::Char('w'))));
    assert!(
        app.overlays.why_gem_video_id.is_none(),
        "w again dismisses it"
    );
}

#[test]
fn why_gem_without_provenance_shows_a_note_not_an_overlay() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(2, 0);
    app.status.text.clear();
    assert!(app.why_gem.is_empty());

    app.update(Msg::Key(key(KeyCode::Char('w'))));
    assert!(
        app.overlays.why_gem_video_id.is_none(),
        "no overlay opens without provenance for the contextual track"
    );
    assert!(
        !app.status.text.is_empty(),
        "a transient note is shown instead"
    );
}

#[test]
fn streaming_error_uses_circuit_breaker() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = app_playing(1, 0);
    app.autoplay_streaming = true;

    for _ in 0..AUTOPLAY_MAX_FAILURES {
        app.streaming.pending = true;
        app.streaming.pending_pool_request_id = Some(1);
        app.update(StreamingMsg::Error {
            request_id: 1,
            seed_video_id: "id0".to_owned(),
            error: "yt-dlp failed".to_owned(),
        });
    }

    assert!(!app.streaming.pending);
    assert!(!app.autoplay_streaming);
    assert!(app.status.text.contains("Autoplay stopped"));
}

#[test]
fn ai_create_and_play_playlist_roundtrip() {
    let mut app = App::new(100);
    let cmds = app.update(AiMsg::CreatePlaylist("Focus".to_owned()));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Playlists)))
    );
    let cmds = app.update(AiMsg::AddToPlaylist {
        playlist: "Focus".to_owned(),
        songs: songs(2),
    });
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Playlists)))
    );
    assert_eq!(app.playlists.find("Focus").unwrap().songs.len(), 2);
    let mut cmds = app.update(AiMsg::PlayPlaylist("Focus".to_owned()));
    assert!(
        app.queue.is_empty(),
        "preparation must not replace the queue"
    );
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(current(&app), "id0");
    assert_loads_video(&cmds, "id0");
}
