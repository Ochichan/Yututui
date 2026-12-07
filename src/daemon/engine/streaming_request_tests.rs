use super::*;

fn song(id: &str) -> Song {
    Song::remote(id, format!("title-{id}"), "artist", "3:00")
}

fn fallback_request_id(effects: &[EngineEffect]) -> u64 {
    match effects {
        [EngineEffect::StreamingFallback { request_id, .. }] => *request_id,
        other => panic!("expected one streaming fallback, got {other:?}"),
    }
}

#[tokio::test]
async fn api_streaming_events_extend_clear_pending_and_trip_circuit_breaker() {
    let mut engine = tests::engine_with_queue(&["seed"]);
    engine.loaded_video_id = Some("seed".to_owned());
    engine.streaming = true;
    engine.consecutive_streaming_failures = 2;

    let request_id = fallback_request_id(&engine.force_autoplay_extend());
    engine
        .pending_streaming_request
        .as_mut()
        .expect("request is pending")
        .stage = StreamingRequestStage::Preflight;
    let effects = engine
        .handle_api_event(ApiEvent::StreamingPreflighted {
            request_id,
            seed_video_id: "seed".to_owned(),
            songs: vec![song("fresh-a"), song("fresh-b")],
        })
        .await;
    assert!(effects.is_empty());
    assert!(!engine.streaming_pending);
    assert_eq!(engine.consecutive_streaming_failures, 0);
    assert!(engine.queue.contains_video_id("fresh-a"));

    let request_id = fallback_request_id(&engine.force_autoplay_extend());
    let effects = engine
        .handle_api_event(ApiEvent::StreamingResults {
            request_id,
            seed_video_id: "not-in-queue".to_owned(),
            candidates: vec![(song("ignored"), CandidateSource::YtdlpStreaming)],
        })
        .await;
    assert!(effects.is_empty());
    assert!(
        engine.streaming_pending,
        "wrong seed must not consume the request"
    );
    assert!(!engine.queue.contains_video_id("ignored"));
    engine.cancel_pending_streaming_request();

    for idx in 0..AUTOPLAY_MAX_FAILURES {
        engine.streaming = true;
        let request_id = fallback_request_id(&engine.force_autoplay_extend());
        engine
            .handle_api_event(ApiEvent::StreamingError {
                request_id,
                seed_video_id: "seed".to_owned(),
                error: format!("failure-{idx}"),
            })
            .await;
    }
    assert!(!engine.streaming);
    assert_eq!(engine.config.autoplay_streaming, Some(false));
    assert!(
        engine
            .last_error
            .as_deref()
            .unwrap_or_default()
            .contains("autoplay streaming failed")
    );

    for inert in [
        ApiEvent::TrackResolved {
            seq: 1,
            result: Ok(Vec::new()),
        },
        ApiEvent::SearchError {
            request_id: 1,
            source: crate::search_source::SearchSource::Youtube,
            error: "offline".to_owned(),
        },
        ApiEvent::PlaylistTracksError {
            title: "mix".to_owned(),
            error: "private".to_owned(),
        },
    ] {
        assert!(engine.handle_api_event(inert).await.is_empty());
    }
}

#[tokio::test]
async fn idle_autoplay_refill_does_not_apply_a_saved_resume_point() {
    let mut engine = tests::engine_with_queue(&[]);
    assert!(engine.enable_listening_records().ok);
    let mut pick = song("idle-auto");
    pick.duration = "30:00".to_owned();
    pick.duration_secs = Some(1_800);
    let track =
        crate::listening::portable_track(&pick, engine.config.listening_local_scope.as_deref());
    let device_id = crate::personal_state::listening_device_id(
        &engine.personal_state,
        engine.personal_state_device_id.as_ref(),
    )
    .unwrap();
    engine
        .commit_listening_change(crate::listening::ListeningOperation::SetResume {
            point: crate::listening::ResumePoint {
                track,
                position_ms: 120_000,
                provenance: crate::listening::ResumeProvenance {
                    playback_session_id: engine.listening.playback_session_id().to_owned(),
                    device_id,
                },
            },
        })
        .unwrap();
    let _player_rx = tests::install_accepting_player(&mut engine);

    assert!(engine.extend_queue_from_picks(vec![pick]).await.is_empty());
    assert!(!engine.listening.has_pending_seek());
}
