use super::*;

#[test]
fn seek_completion_requires_its_own_reply_and_a_current_file_boundary() {
    use SeekObservation::{CommandReply, PlaybackRestart, Seeking};
    let accepted = CommandReply {
        request_id: 42,
        accepted: true,
    };
    let events = [accepted, PlaybackRestart, Seeking(true), Seeking(false)];
    assert!(!SEEK_LIFECYCLE_DRAIN_GRACE.is_zero());

    // Exercise all four-event histories, including duplicate notifications and missing edges.
    for encoded in 0..4usize.pow(4) {
        let history: [_; 4] = std::array::from_fn(|i| events[(encoded >> (2 * i)) & 3]);
        for (command, expected) in [
            (
                PlayerCmd::interactive_seek(900.0),
                SeekPurpose::Interactive { target_secs: 900.0 },
            ),
            (PlayerCmd::exact_seek(900.0), SeekPurpose::CompletionBarrier),
        ] {
            let purpose = SeekPurpose::for_command(&command).expect("seek must own a flight");
            assert_eq!(purpose, expected);
            let mut active = Some(SeekFlight::new(7, 42, 3, purpose, false));
            let mut first_deadline = None;
            for (index, &event) in history.iter().enumerate() {
                let prefix = &history[..=index];
                for (noise, generation) in [
                    (
                        CommandReply {
                            request_id: 41,
                            accepted: true,
                        },
                        Some(3),
                    ),
                    (
                        CommandReply {
                            request_id: 41,
                            accepted: false,
                        },
                        Some(3),
                    ),
                    (PlaybackRestart, None),
                    (PlaybackRestart, Some(2)),
                    (Seeking(true), None),
                    (Seeking(false), None),
                    (Seeking(true), Some(2)),
                    (Seeking(false), Some(2)),
                ] {
                    assert!(
                        observe_seek_flight(&mut active, noise, generation).is_none(),
                        "{prefix:?} noise {noise:?}"
                    );
                }
                let reply = prefix.contains(&accepted);
                let restart = prefix.contains(&PlaybackRestart);
                let pair = prefix
                    .iter()
                    .position(|e| *e == Seeking(true))
                    .zip(prefix.iter().rposition(|e| *e == Seeking(false)))
                    .is_some_and(|(start, end)| start < end);
                let before = Instant::now();
                let done = observe_seek_flight(&mut active, event, Some(3));
                let after = Instant::now();
                assert_eq!(done.is_some(), reply && restart, "{prefix:?}");
                let flight = done.as_ref().or(active.as_ref()).unwrap();
                assert_eq!(
                    flight.cache_success_proven(),
                    reply && (restart || pair),
                    "{prefix:?}"
                );
                if done.is_some() {
                    assert!(active.is_none());
                    break;
                }
                assert_eq!(
                    flight.settle_deadline.is_some(),
                    reply && pair,
                    "{prefix:?}"
                );
                if let Some(at) = flight.settle_deadline {
                    if let Some(first) = first_deadline {
                        assert_eq!(at, first, "grace extended by {prefix:?}");
                    } else {
                        let bounds = before + SEEK_LIFECYCLE_DRAIN_GRACE
                            ..=after + SEEK_LIFECYCLE_DRAIN_GRACE;
                        assert!(bounds.contains(&at), "grace armed outside {prefix:?}");
                        first_deadline = Some(at);
                    }
                    assert!(!flight.settled(at - Duration::from_nanos(1)));
                    assert!(flight.settled(at));
                }
            }
            if let Some(at) = active.as_ref().and_then(|f| f.settle_deadline) {
                assert!(
                    take_settled_seek_flight(&mut active, at - Duration::from_nanos(1)).is_none()
                );
                assert!(take_settled_seek_flight(&mut active, at).is_some());
                assert!(take_settled_seek_flight(&mut active, at).is_none());
            }
        }
    }
}

#[test]
fn rejected_and_unseekable_replies_release_without_proving_cache_success() {
    use SeekObservation::{PlaybackRestart, Seeking};

    for (accepted, unseekable) in [(false, false), (false, true), (true, true)] {
        for prelude in [
            &[][..],
            &[PlaybackRestart],
            &[Seeking(true), Seeking(false)],
        ] {
            let mut flight = SeekFlight::new(
                4,
                304,
                12,
                SeekPurpose::Interactive { target_secs: 900.0 },
                unseekable,
            );
            for &event in prelude {
                assert!(!flight.observe(event, Some(12)));
            }
            assert!(flight.observe(
                SeekObservation::CommandReply {
                    request_id: 304,
                    accepted
                },
                Some(12)
            ));
            assert_eq!(flight.interactive_target(), Some(900.0));
            assert!(!flight.cache_success_proven());
        }
    }
}

#[test]
fn rejected_recovery_exact_clears_quarantine_and_owned_pause() {
    let (emit, mut rx) = event_sink(8);
    let mut state = DispatchState {
        issued_file_generation: 9,
        active_file_generation: Some(9),
        ..DispatchState::default()
    };
    state.resume.install_dispatching_for_test(
        9,
        VecDeque::from([PlayerCmd::SetProperty {
            name: "pause".to_owned(),
            value: serde_json::Value::Bool(true),
        }]),
    );
    let request = recovery_request(3_600.25, true);
    install_resume_telemetry(&mut state, 9, &request);
    begin_resume_seek_observation(&mut state, 9, 304);
    let mut flight = SeekFlight::new(1, 304, 9, SeekPurpose::CompletionBarrier, false);
    assert!(flight.observe(
        SeekObservation::CommandReply {
            request_id: 304,
            accepted: false,
        },
        Some(9),
    ));

    finish_seek_flight(&emit, &mut state, flight);

    assert!(!state.resume.telemetry_is_some());
    assert!(state.resume.dispatch_generation().is_none());
    assert!(state.resume.commands_is_empty());
    dispatch_incoming(
        r#"{"event":"property-change","name":"time-pos","data":10.0}"#,
        &emit,
        &mut state,
    );
    let (generation, event) = recv_file_event(&mut rx);
    assert_eq!(generation, 9);
    assert!(matches!(event, PlayerEvent::TimePos(10.0)));
}

#[test]
fn seek_timeout_retires_only_the_matching_resume_flight() {
    let (emit, _events) = event_sink(8);
    let (_tx, commands) = tokio::sync::mpsc::channel(1);
    let closing = Arc::new(AtomicBool::new(false));
    for (generation, id, accepted, retired) in [
        (8, 304, false, false),
        (9, 303, false, false),
        (9, 304, false, true),
        (9, 304, true, true),
    ] {
        let mut state = DispatchState::default();
        install_resume_telemetry(&mut state, 9, &recovery_request(120.0, true));
        begin_resume_seek_observation(&mut state, 9, 304);
        let mut flight = SeekFlight::new(1, id, generation, SeekPurpose::CompletionBarrier, false);
        if accepted {
            assert!(!flight.observe(
                SeekObservation::CommandReply {
                    request_id: id,
                    accepted
                },
                Some(generation),
            ));
        }
        let mut pending = Some(flight);
        assert!(matches!(
            actor_handlers::handle_seek_timeout(
                &commands,
                &emit,
                &closing,
                &mut state,
                &mut pending
            ),
            Err(ActorExit::SeekCausalityLost)
        ));
        assert!(pending.is_none());
        assert_eq!(state.resume.source_recovery_matches(9), !retired);
    }
}

#[test]
fn rejected_ordinary_seek_recycles_instead_of_leaving_optimistic_position() {
    let emit: EventSink = std::sync::Arc::new(|_| {});
    let command = PlayerCmd::interactive_seek(900.0);
    let mut state = DispatchState {
        issued_file_generation: 9,
        active_file_generation: Some(9),
        ..DispatchState::default()
    };
    assert_eq!(
        command_terminal_operation(&state, &command, None),
        Some("seek")
    );
    state.pending.insert(
        305,
        PendingCommand {
            label: "seek".to_owned(),
            file_generation: Some(9),
            acknowledgement: None,
            audio_output: None,
            terminal_contract: Some(PendingTerminalContract {
                operation: "seek",
                deadline: Instant::now() + INTERNAL_COMMAND_REPLY_TIMEOUT,
            }),
        },
    );

    dispatch_incoming(
        r#"{"error":"invalid parameter","request_id":305}"#,
        &emit,
        &mut state,
    );

    let failure = state
        .terminal_failure
        .take()
        .expect("seek rejection must be terminal");
    assert!(matches!(
        &failure,
        ActorExit::InternalCommandFailed {
            operation: "seek",
            rejected: true,
        }
    ));
    assert!(matches!(
        terminal_events(failure).as_slice(),
        [PlayerEvent::TransportClosed(reason)]
            if reason.contains("seek was rejected")
    ));
}

#[test]
fn interleaved_fast_completions_still_dispatch_only_first_and_latest_burst_targets() {
    let started = Instant::now();
    let mut gate = InteractiveBurstGate::default();
    let mut validation = None;
    let mut backlog = VecDeque::new();
    let mut wire_targets = Vec::new();

    let first = PlayerCmd::interactive_seek(0.0);
    gate.observe_command(&first, started);
    stage_actor_command(first, &mut validation, &mut backlog);
    assert!(gate.command_ready(backlog.front().expect("first target"), started));
    let first = backlog
        .pop_front()
        .expect("first target dispatches immediately");
    gate.dispatched(&first, started);
    wire_targets.push(0_u64);

    for target in 1_u64..20 {
        let arrived = started + Duration::from_millis(target * 25);
        let command = PlayerCmd::interactive_seek(target as f64);
        gate.observe_command(&command, arrived);
        stage_actor_command(command, &mut validation, &mut backlog);
        assert_eq!(backlog.len(), 1);
        assert!(!gate.command_ready(backlog.front().expect("latest target"), arrived));
    }

    let final_arrival = started + Duration::from_millis(19 * 25);
    assert!(!gate.command_ready(
        backlog.front().expect("latest target"),
        final_arrival + INTERACTIVE_SEEK_TRAILING_DEBOUNCE - Duration::from_millis(1),
    ));
    assert!(gate.command_ready(
        backlog.front().expect("latest target"),
        final_arrival + INTERACTIVE_SEEK_TRAILING_DEBOUNCE,
    ));
    let latest = backlog.pop_front().expect("latest target dispatches");
    assert!(matches!(
        latest,
        PlayerCmd::SeekAbsolute { seconds, .. } if (seconds - 19.0).abs() < f64::EPSILON
    ));
    wire_targets.push(19);
    assert_eq!(wire_targets, [0, 19]);
}

#[test]
fn exact_seek_resets_the_interactive_trailing_gate() {
    let started = Instant::now();
    let mut gate = InteractiveBurstGate::default();
    let first = PlayerCmd::interactive_seek(10.0);
    gate.dispatched(&first, started);

    let exact = PlayerCmd::exact_seek(20.0);
    gate.observe_command(&exact, started + Duration::from_millis(10));
    let next = PlayerCmd::interactive_seek(30.0);
    gate.observe_command(&next, started + Duration::from_millis(20));

    assert!(gate.command_ready(&next, started + Duration::from_millis(20)));
}

#[test]
fn mpv_032_early_file_loaded_proof_survives_legacy_identity_reply() {
    let emit: EventSink = std::sync::Arc::new(|_| {});
    let mut state = DispatchState {
        issued_file_generation: 6,
        ..DispatchState::default()
    };
    state.legacy_loads.push_back(LegacyLoad {
        generation: 6,
        url: "https://media.example/current".to_owned(),
        replied: false,
    });
    assert!(remember_pending_load(&mut state, 61, 6, "loadfile"));
    assert!(remember_pending_load(
        &mut state,
        62,
        6,
        "loadfile identity"
    ));
    let seek = PlayerCmd::interactive_seek(1_800.0);

    dispatch_incoming(r#"{"event":"start-file"}"#, &emit, &mut state);
    dispatch_incoming(r#"{"event":"file-loaded"}"#, &emit, &mut state);
    dispatch_incoming(r#"{"event":"playback-restart"}"#, &emit, &mut state);
    dispatch_incoming(r#"{"error":"success","request_id":61}"#, &emit, &mut state);
    assert!(!command_ready_for_dispatch(&state, &seek));

    dispatch_incoming(
        r#"{"error":"success","request_id":62,"data":[{"filename":"https://media.example/current","current":true,"playing":true}]}"#,
        &emit,
        &mut state,
    );
    assert_eq!(state.file_loaded_generation, Some(6));
    assert_eq!(state.playback_ready_generation, Some(6));
    assert!(command_ready_for_dispatch(&state, &seek));
}

#[test]
fn timed_out_seek_recycles_actor_before_late_a_events_or_b_can_be_observed() {
    let mut timed_out = SeekFlight::new(
        1,
        80,
        8,
        SeekPurpose::Interactive { target_secs: 900.0 },
        false,
    );
    assert!(!timed_out.observe(
        SeekObservation::CommandReply {
            request_id: 80,
            accepted: true,
        },
        Some(8),
    ));

    let events = terminal_events(ActorExit::SeekCausalityLost);
    assert!(matches!(
        events.as_slice(),
        [PlayerEvent::TransportClosed(reason)] if reason.contains("seek completion timed out")
    ));
}

#[test]
fn short_recovery_target_never_accepts_transient_zero_as_resume_proof() {
    let (emit, mut rx) = event_sink(4);
    let request = recovery_request(1.0, false);
    let mut state = DispatchState {
        issued_file_generation: 9,
        active_file_generation: Some(9),
        ..DispatchState::default()
    };
    install_resume_telemetry(&mut state, 9, &request);
    begin_resume_seek_observation(&mut state, 9, 78);

    dispatch_incoming(
        r#"{"event":"property-change","name":"time-pos","data":0.0}"#,
        &emit,
        &mut state,
    );
    complete_resume_telemetry(&emit, &mut state, 9, 78);

    assert!(rx.try_recv().is_err(), "transient zero stays quarantined");
    assert!(resume_position_terminal_deadline(&state).is_some());
    dispatch_incoming(
        r#"{"event":"property-change","name":"time-pos","data":1.0}"#,
        &emit,
        &mut state,
    );
    let (generation, event) = recv_file_event(&mut rx);
    assert_eq!(generation, 9);
    assert!(matches!(event, PlayerEvent::TimePos(1.0)));
    assert!(!state.resume.telemetry_is_some());
}

#[test]
fn dispatched_recovery_keeps_zero_quarantine_across_real_start_file_sequence() {
    let (emit, mut rx) = event_sink(8);
    let request = recovery_request(3_600.25, true);
    let mut state = DispatchState {
        issued_file_generation: 9,
        ..DispatchState::default()
    };
    install_resume_state(&mut state, 9, request.clone());
    state.pending.insert(
        55,
        PendingCommand {
            label: "loadfile".to_owned(),
            file_generation: Some(9),
            acknowledgement: None,
            audio_output: None,
            terminal_contract: None,
        },
    );

    dispatch_incoming(
        r#"{"error":"success","request_id":55,"data":{"playlist_entry_id":42}}"#,
        &emit,
        &mut state,
    );
    dispatch_incoming(
        r#"{"event":"start-file","playlist_entry_id":42}"#,
        &emit,
        &mut state,
    );
    dispatch_incoming(
        r#"{"event":"property-change","name":"time-pos","data":0.0}"#,
        &emit,
        &mut state,
    );
    assert!(rx.try_recv().is_err(), "start-file must not release zero");
    assert_eq!(state.last_confirmed_time, 3_600.25);

    dispatch_incoming(
        r#"{"event":"file-loaded","playlist_entry_id":42}"#,
        &emit,
        &mut state,
    );
    let (loaded_generation, loaded_event) = recv_file_event(&mut rx);
    assert_eq!(loaded_generation, 9);
    assert!(matches!(loaded_event, PlayerEvent::FileLoaded));
    dispatch_incoming(r#"{"event":"playback-restart"}"#, &emit, &mut state);
    let exact = pop_next_actor_command(&mut state, &mut VecDeque::new())
        .expect("correlated recovery releases exact seek");
    assert!(matches!(
        exact,
        PlayerCmd::SeekAbsolute {
            seconds,
            precision: super::super::super::SeekPrecision::Exact, .. } if (seconds - 3_600.25).abs() < f64::EPSILON
    ));

    let mut flight = Some(SeekFlight::new(
        1,
        56,
        9,
        SeekPurpose::CompletionBarrier,
        false,
    ));
    begin_resume_seek_observation(&mut state, 9, 56);
    dispatch_incoming(
        r#"{"event":"property-change","name":"time-pos","data":0.0}"#,
        &emit,
        &mut state,
    );
    dispatch_incoming(
        r#"{"event":"property-change","name":"time-pos","data":3599.0}"#,
        &emit,
        &mut state,
    );
    assert!(
        rx.try_recv().is_err(),
        "target proof waits for exact ACK and lifecycle completion"
    );
    dispatch_incoming(r#"{"error":"success","request_id":56}"#, &emit, &mut state);
    assert!(
        observe_seek_flight(
            &mut flight,
            state.seek_observation.take().expect("seek ACK observation"),
            state.active_file_generation,
        )
        .is_none()
    );
    dispatch_incoming(r#"{"event":"playback-restart"}"#, &emit, &mut state);
    let completed = observe_seek_flight(
        &mut flight,
        state
            .seek_observation
            .take()
            .expect("seek restart observation"),
        state.active_file_generation,
    )
    .expect("ACK plus restart completes exact recovery");
    finish_seek_flight(&emit, &mut state, completed);

    assert!(
        !state.resume.telemetry_is_some(),
        "pre-completion target proof releases at completion"
    );

    let (generation, event) = recv_file_event(&mut rx);
    assert_eq!(generation, 9);
    assert!(matches!(event, PlayerEvent::TimePos(position) if position == 3_599.0));
    assert!(rx.try_recv().is_err());
    assert!(matches!(
        state.resume.front_command(),
        Some(PlayerCmd::SetProperty { name, value })
            if name == "pause" && value == &serde_json::Value::Bool(true)
    ));
}

#[test]
fn replaced_old_end_file_cannot_clear_new_recovery_quarantine() {
    let (emit, mut rx) = event_sink(8);
    let request = recovery_request(3_600.25, false);
    let mut state = DispatchState {
        issued_file_generation: 9,
        active_file_generation: Some(8),
        active_playlist_entry_id: Some(42),
        ..DispatchState::default()
    };
    install_resume_state(&mut state, 9, request.clone());
    state.entry_generations.insert(42, 8);
    state.entry_generations.insert(43, 9);

    dispatch_incoming(
        r#"{"event":"end-file","reason":"stop","playlist_entry_id":42}"#,
        &emit,
        &mut state,
    );
    assert!(state.resume.telemetry_is_some());
    assert!(state.resume.pending_request().is_some());
    dispatch_incoming(
        r#"{"event":"start-file","playlist_entry_id":43}"#,
        &emit,
        &mut state,
    );
    dispatch_incoming(
        r#"{"event":"property-change","name":"time-pos","data":0.0}"#,
        &emit,
        &mut state,
    );

    assert!(rx.try_recv().is_err());
    assert_eq!(state.active_file_generation, Some(9));
    assert_eq!(state.last_confirmed_time, 3_600.25);
    assert!(state.resume.telemetry_is_some());
}

#[test]
fn paused_recovery_exact_holds_under_target_position_until_bounded_failure() {
    let (emit, mut rx) = event_sink(4);
    let request = recovery_request(3_600.25, true);
    let pause_restore = PlayerCmd::SetProperty {
        name: "pause".to_owned(),
        value: serde_json::Value::Bool(true),
    };
    let mut state = DispatchState {
        issued_file_generation: 9,
        active_file_generation: Some(9),
        file_loaded_generation: Some(9),
        playback_ready_generation: Some(9),
        ..DispatchState::default()
    };
    state
        .resume
        .install_dispatching_for_test(9, VecDeque::from([pause_restore]));
    install_resume_telemetry(&mut state, 9, &request);
    begin_resume_seek_observation(&mut state, 9, 90);
    dispatch_incoming(
        r#"{"event":"property-change","name":"time-pos","data":3500.0}"#,
        &emit,
        &mut state,
    );
    assert!(rx.try_recv().is_err());

    let mut flight = SeekFlight::new(1, 90, 9, SeekPurpose::CompletionBarrier, false);
    assert!(!flight.observe(
        SeekObservation::CommandReply {
            request_id: 90,
            accepted: true,
        },
        Some(9),
    ));
    assert!(flight.observe(SeekObservation::PlaybackRestart, Some(9)));
    finish_seek_flight(&emit, &mut state, flight);

    assert!(rx.try_recv().is_err());
    assert!(resume_position_terminal_deadline(&state).is_some());
    assert!(!command_ready_for_dispatch(
        &state,
        state.resume.front_command().expect("pause restore remains")
    ));
    dispatch_incoming(
        r#"{"event":"property-change","name":"time-pos","data":3500.0}"#,
        &emit,
        &mut state,
    );
    assert!(rx.try_recv().is_err());
    assert!(resume_position_terminal_deadline(&state).is_some());
}

#[test]
fn only_a_current_successful_seek_reads_and_forwards_its_landing_once() {
    let (emit, mut rx) = event_sink(8);
    let mut state = DispatchState {
        active_file_generation: Some(7),
        issued_file_generation: 7,
        last_sent_time_sec: Some(60),
        paused: true,
        ..Default::default()
    };
    let flight = || {
        let mut flight = SeekFlight::new(10, 20, 7, SeekPurpose::CompletionBarrier, false);
        flight.prior_epoch = Some(11);
        assert!(!flight.observe(SeekObservation::PlaybackRestart, Some(7)));
        assert!(flight.observe(
            SeekObservation::CommandReply {
                request_id: 20,
                accepted: true
            },
            Some(7)
        ));
        flight
    };
    let mut stale = flight();
    stale.mark_superseded();
    finish_seek_flight(&emit, &mut state, stale);
    assert!(state.seek_landing.is_none());
    let mut rejected = flight();
    rejected.reply_accepted = false;
    finish_seek_flight(&emit, &mut state, rejected);
    assert!(state.seek_landing.is_none());
    for (id, generation, data) in [(21, 8, "60.5"), (22, 7, "null"), (23, 7, "60.375")] {
        state.active_file_generation = Some(7);
        finish_seek_flight(&emit, &mut state, flight());
        state.seek_landing.as_mut().unwrap().request_id = Some(id);
        state.active_file_generation = Some(generation);
        dispatch_incoming(
            r#"{"request_id":999,"error":"success","data":41.0}"#,
            &emit,
            &mut state,
        );
        assert!(state.seek_landing.is_some());
        let reply = format!(r#"{{"request_id":{id},"error":"success","data":{data}}}"#);
        dispatch_incoming(&reply, &emit, &mut state);
        dispatch_incoming(&reply, &emit, &mut state);
        assert!(state.seek_landing.is_none());
        if id == 23 {
            assert!(matches!(
                recv_file_event(&mut rx),
                (
                    7,
                    PlayerEvent::SeekLanded {
                        prior_epoch: 11,
                        seconds: 60.375
                    }
                )
            ));
        }
        assert!(rx.try_recv().is_err());
    }
}

#[test]
fn merged_seek_to_zero_releases_pause_on_the_correlated_position_reply() {
    for (seconds, confirmed) in [(0.0, true), (42.0, false)] {
        let (emit, mut rx) = event_sink(8);
        let mut state = DispatchState {
            active_file_generation: Some(7),
            issued_file_generation: 7,
            last_confirmed_time: 42.0,
            paused: true,
            ..Default::default()
        };
        let mut load = resume::ResumeLoad::from_request(Some(emergency_request(42.0, true)));
        let mut seek = PlayerCmd::interactive_seek(0.0);
        seek.tag_seek(5);
        assert!(load.merge_transport(&seek).is_merged());
        state.resume.install(7, load.into_request().unwrap());
        state.resume.mark_file_loaded(Some(7), true, Some(7));
        let Some(PlayerCmd::SeekAbsolute {
            seconds: 0.0,
            prior_epoch: Some(epoch),
            ..
        }) = state.resume.pop_command()
        else {
            panic!("expected a tagged zero seek")
        };
        assert_eq!(epoch, 5);
        begin_resume_seek_observation(&mut state, 7, 20);
        let mut flight = SeekFlight::new(10, 20, 7, SeekPurpose::CompletionBarrier, false);
        flight.prior_epoch = Some(epoch);
        assert!(!flight.observe(SeekObservation::PlaybackRestart, Some(7)));
        assert!(flight.observe(
            SeekObservation::CommandReply {
                request_id: 20,
                accepted: true
            },
            Some(7)
        ));
        finish_seek_flight(&emit, &mut state, flight);
        let pause_ready = |state: &DispatchState| {
            command_ready_for_dispatch(state, state.resume.front_command().unwrap())
        };
        assert!(!pause_ready(&state));
        assert!(resume_position_terminal_deadline(&state).is_some());
        state.seek_landing.as_mut().unwrap().request_id = Some(21);
        dispatch_incoming(
            &format!(r#"{{"request_id":21,"error":"success","data":{seconds}}}"#),
            &emit,
            &mut state,
        );
        assert_eq!(pause_ready(&state), confirmed);
        assert_eq!(
            resume_position_terminal_deadline(&state).is_none(),
            confirmed
        );
        if confirmed {
            assert_eq!(state.last_confirmed_time, 0.0);
            assert!(matches!(
                recv_file_event(&mut rx),
                (
                    7,
                    PlayerEvent::SeekLanded {
                        prior_epoch: 5,
                        seconds: 0.0
                    }
                )
            ));
            assert!(
                matches!(state.resume.pop_command(), Some(PlayerCmd::SetProperty { name, value })
                if name == "pause" && value.as_bool() == Some(true))
            );
        }
        assert!(rx.try_recv().is_err());
    }
}

#[test]
fn modern_file_loaded_without_entry_id_emits_after_loadfile_correlation() {
    let (emit, mut rx) = event_sink(8);
    let mut state = DispatchState {
        issued_file_generation: 3,
        ..DispatchState::default()
    };
    assert!(remember_pending_load(&mut state, 40, 3, "loadfile"));

    // Modern mpv sends `start-file` with `playlist_entry_id`, then `file-loaded` without one,
    // before the `loadfile` command reply arrives.
    dispatch_incoming(
        r#"{"event":"start-file","playlist_entry_id":9}"#,
        &emit,
        &mut state,
    );
    dispatch_incoming(r#"{"event":"file-loaded"}"#, &emit, &mut state);
    assert!(state.uncorrelated_file_loaded);
    assert!(rx.try_recv().is_err());

    dispatch_incoming(
        r#"{"error":"success","request_id":40,"data":{"playlist_entry_id":9}}"#,
        &emit,
        &mut state,
    );
    assert_eq!(state.file_loaded_generation, Some(3));
    assert!(!state.uncorrelated_file_loaded);
    assert!(matches!(
        recv_file_event(&mut rx),
        (3, PlayerEvent::FileLoaded)
    ));
    assert!(rx.try_recv().is_err());
}

#[test]
fn legacy_replacement_discards_stale_uncorrelated_file_loaded() {
    let (emit, mut rx) = event_sink(8);
    let mut state = DispatchState {
        issued_file_generation: 2,
        ..DispatchState::default()
    };
    state.legacy_loads.push_back(LegacyLoad {
        generation: 1,
        url: "https://media.example/old".to_owned(),
        replied: false,
    });
    state.legacy_loads.push_back(LegacyLoad {
        generation: 2,
        url: "https://media.example/new".to_owned(),
        replied: false,
    });
    assert!(remember_pending_load(&mut state, 70, 1, "loadfile"));
    assert!(remember_pending_load(
        &mut state,
        71,
        1,
        "loadfile identity"
    ));
    assert!(remember_pending_load(&mut state, 72, 2, "loadfile"));
    assert!(remember_pending_load(
        &mut state,
        73,
        2,
        "loadfile identity"
    ));

    // Gen 1 starts and fires file-loaded before its loadfile reply arrives.
    dispatch_incoming(r#"{"event":"start-file"}"#, &emit, &mut state);
    dispatch_incoming(r#"{"event":"file-loaded"}"#, &emit, &mut state);
    assert!(state.uncorrelated_file_loaded);

    // Gen 1 loadfile reply and identity reply arrive while newer Gen 2 is pending -> must clear stale flags.
    dispatch_incoming(r#"{"error":"success","request_id":70}"#, &emit, &mut state);
    dispatch_incoming(
        r#"{"error":"success","request_id":71,"data":[{"filename":"https://media.example/old","current":true,"playing":true}]}"#,
        &emit,
        &mut state,
    );
    assert!(!state.uncorrelated_file_loaded);
    assert!(!state.uncorrelated_load_restart);

    // Gen 2 correlates via reply + identity before its own file-loaded -> must NOT emit fake FileLoaded.
    dispatch_incoming(r#"{"error":"success","request_id":72}"#, &emit, &mut state);
    dispatch_incoming(
        r#"{"error":"success","request_id":73,"data":[{"filename":"https://media.example/new","current":true,"playing":true}]}"#,
        &emit,
        &mut state,
    );
    assert_eq!(state.active_file_generation, Some(2));
    assert_eq!(state.file_loaded_generation, None);
    assert!(rx.try_recv().is_err());

    // Stray idle file-loaded with no active entry must never arm uncorrelated_file_loaded.
    let mut idle = DispatchState::default();
    dispatch_incoming(r#"{"event":"file-loaded"}"#, &emit, &mut idle);
    assert!(!idle.uncorrelated_file_loaded);
}
