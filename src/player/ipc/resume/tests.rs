use super::*;

fn request() -> LoadWithResume {
    LoadWithResume::emergency(
        "https://example.invalid/recovery".to_owned(),
        42.0,
        true,
        crate::player::MediaSourceContext::OnDemand,
    )
}

#[test]
fn paused_restore_keeps_the_latest_seek_epoch_before_and_after_file_loaded() {
    let mut load = ResumeLoad::from_request(Some(request()));
    assert!(
        load.merge_transport(&PlayerCmd::SeekRelative(2.0, Some(8)))
            .is_merged()
    );
    let mut resume = ResumeCoordinator::default();
    resume.install(7, load.into_request().unwrap());
    assert!(resume.merge_pending_command(&PlayerCmd::SeekRelative(3.0, Some(9))));
    assert!(resume.telemetry_is_prepared_for(7, 47.0));
    resume.mark_file_loaded(Some(7), true, Some(7));
    assert!(matches!(
        resume.front_command(),
        Some(PlayerCmd::SeekAbsolute {
            seconds: 47.0,
            precision: crate::player::SeekPrecision::Exact,
            prior_epoch: Some(9),
        })
    ));
    assert!(resume.merge_dispatching_command(&PlayerCmd::SeekRelative(1.0, Some(10)), 0.0));
    assert!(matches!(
        resume.pop_command(),
        Some(PlayerCmd::SeekAbsolute {
            seconds: 48.0,
            precision: crate::player::SeekPrecision::Exact,
            prior_epoch: Some(10),
        })
    ));
    assert!(resume.merge_dispatching_command(&PlayerCmd::SeekRelative(-5.0, Some(11)), 0.0));
    assert!(matches!(
        resume.pop_command(),
        Some(PlayerCmd::SeekAbsolute {
            seconds: 43.0,
            precision: crate::player::SeekPrecision::Exact,
            prior_epoch: Some(11),
        })
    ));
    assert!(
        matches!(resume.pop_command(), Some(PlayerCmd::SetProperty {name, value})
        if name == "pause" && value.as_bool() == Some(true))
    );
}

fn source_recovery_request(position_secs: f64) -> LoadWithResume {
    let mut planner = crate::player::recovery::RecoveryPlanner::default();
    let ticket = planner
        .begin_ticket("HTTP error 403 Forbidden", 11, 7)
        .expect("fixture is recoverable");
    LoadWithResume::source_recovery(
        "https://example.invalid/recovery".to_owned(),
        position_secs,
        true,
        crate::player::MediaSourceContext::OnDemand,
        ticket,
    )
}

#[test]
fn recovery_confirmation_uses_the_final_target_and_both_event_orders_once() {
    use std::time::Duration;

    for (buffered, position) in [(true, 47.125), (false, 46.875)] {
        let mut resume = ResumeCoordinator::default();
        resume.install(8, source_recovery_request(42.0));
        assert!(resume.merge_pending_command(&PlayerCmd::SeekRelative(5.0, Some(1))));
        resume.begin_seek_observation(8, 19);
        let ResumeTelemetryPhase::AwaitingSeekReply { dispatched_at, .. } =
            resume.telemetry.as_ref().unwrap().phase
        else {
            panic!("missing seek observation");
        };
        let deadline = dispatched_at + Duration::from_secs(1);
        assert!(matches!(
            resume.observe_position(Some(7), 47.0, 0.25),
            PositionDisposition::Forward
        ));
        assert!(matches!(
            resume.complete_seek_observation(8, 18, deadline),
            TelemetryCompletion::Ignored
        ));
        let confirmation = if buffered {
            assert!(matches!(
                resume.observe_position(Some(8), position, 0.25),
                PositionDisposition::Hold
            ));
            let TelemetryCompletion::Completed(confirmed) =
                resume.complete_seek_observation(8, 19, deadline)
            else {
                panic!("buffered position should settle the seek");
            };
            confirmed
        } else {
            assert!(matches!(
                resume.complete_seek_observation(8, 19, deadline),
                TelemetryCompletion::AwaitingPosition
            ));
            assert!(matches!(
                resume.observe_position(Some(8), 42.0, 0.25),
                PositionDisposition::Hold
            ));
            let PositionDisposition::Completed(confirmed) =
                resume.observe_position(Some(8), position, 0.25)
            else {
                panic!("correlated position should settle the seek");
            };
            confirmed
        };
        assert_eq!(
            confirmation.outcome_at(dispatched_at + Duration::from_millis(83)),
            Some(SourceRecoveryOutcome::ResumeDispatched {
                confirmation_ms: 83,
                position_error_ms: 125,
            })
        );
        assert!(matches!(
            resume.observe_position(Some(8), position, 0.25),
            PositionDisposition::Forward
        ));
        assert!(matches!(
            resume.complete_seek_observation(8, 19, deadline),
            TelemetryCompletion::Ignored
        ));
    }
}

#[test]
fn emergency_restore_does_not_count_as_source_recovery() {
    let mut resume = ResumeCoordinator::default();
    resume.install(8, request());
    resume.begin_seek_observation(8, 19);
    resume.complete_seek_observation(8, 19, Instant::now());
    let PositionDisposition::Completed(confirmed) =
        resume.observe_position(Some(8), 42.0, 0.25)
    else {
        panic!("expected a completed restore");
    };
    assert_eq!(confirmed.outcome_at(Instant::now()), None);
}

#[test]
fn legacy_file_loaded_without_generation_waits_for_correlation_and_dispatches_once() {
    let mut coordinator = ResumeCoordinator::default();
    coordinator.install(8, request());

    coordinator.mark_file_loaded(None, true, None);
    coordinator.mark_file_loaded(None, true, None);

    assert!(matches!(
        &coordinator.stage,
        ResumeStage::AwaitingCorrelation(_)
    ));
    assert_eq!(coordinator.command_count(), 0);

    coordinator.release_if_correlated(Some(8));
    coordinator.release_if_correlated(Some(8));
    coordinator.mark_file_loaded(None, true, Some(8));

    assert_eq!(coordinator.dispatch_generation(), Some(8));
    assert_eq!(coordinator.command_count(), 2);
}

#[test]
fn staged_resume_ownership_transitions_once_without_dropping_request() {
    let mut load = ResumeLoad::from_request(Some(request()));

    assert!(load.is_restore_owned());
    assert_eq!(
        load.merge_transport(&PlayerCmd::SetVolume(25)),
        ResumeMerge::NotMerged
    );
    assert_eq!(
        load.merge_transport(&PlayerCmd::CyclePause),
        ResumeMerge::MergedOwned(ResumePurpose::Other)
    );
    assert!(!load.is_restore_owned());
    assert_eq!(
        load.merge_transport(&PlayerCmd::CyclePause),
        ResumeMerge::Merged
    );
    assert_eq!(load.into_request(), Some(request()));
}

#[test]
fn cancellation_reports_only_owned_source_recovery_and_preserves_in_flight_telemetry() {
    let mut owned = ResumeCoordinator::default();
    owned.install(8, source_recovery_request(0.0));
    assert!(!owned.telemetry_is_some());
    assert!(matches!(
        owned.cancel_if_owned(),
        ResumeCancellation::Owned(ResumePurpose::SourceRecovery)
    ));
    assert!(!owned.telemetry_is_some());
    assert!(!owned.is_awaiting_boundary());
    assert_eq!(owned.dispatch_generation(), None);

    let mut other = ResumeCoordinator::default();
    other.install(8, request());
    assert!(matches!(
        other.cancel_if_owned(),
        ResumeCancellation::Owned(ResumePurpose::Other)
    ));

    let mut in_flight = ResumeCoordinator::default();
    in_flight.install(8, source_recovery_request(42.0));
    in_flight.mark_file_loaded(Some(8), true, Some(8));
    in_flight.finish_dispatch();
    assert!(in_flight.source_recovery_matches(8));
    assert!(matches!(
        in_flight.cancel_if_owned(),
        ResumeCancellation::NotOwned
    ));
    assert!(in_flight.source_recovery_matches(8));
}
