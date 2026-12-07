use super::*;

fn recorder_scratch(name: &str) -> std::path::PathBuf {
    let mut random = [0u8; 8];
    getrandom::fill(&mut random).unwrap();
    let suffix = random
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    std::env::temp_dir().join(format!(
        "yututui-app-recorder-{name}-{}-{suffix}",
        std::process::id()
    ))
}

#[test]
fn shutdown_reissues_only_unaccepted_save_with_its_exact_snapshot() {
    use crate::recorder::RecordingState;
    use crate::recorder::job::{RecorderEvent, RecorderJob};

    let mut app = recording_app(crate::recorder::RecordingMode::Everything);
    feed_title(&mut app, "A - One");
    feed_title(&mut app, "B - Two");
    backdate_current(&mut app, 60);
    let requested = feed_title(&mut app, "C - Three");
    let (id, final_dir, automatic, bypass_limits) = requested
        .iter()
        .find_map(|effect| match effect {
            Cmd::Recorder(RecorderJob::Save {
                id,
                final_dir,
                automatic,
                bypass_limits,
                ..
            }) => Some((*id, final_dir.clone(), *automatic, *bypass_limits)),
            _ => None,
        })
        .expect("boundary emits an unaccepted Save");
    assert_eq!(
        app.recorder.history.front().unwrap().state,
        RecordingState::SaveRequested
    );
    app.config.recording.track_directory = Some("/tmp/changed-after-reducer".into());

    let shutdown = app.settle_recorder_owner_shutdown();
    assert!(shutdown.iter().any(|effect| matches!(
        effect,
        Cmd::Recorder(RecorderJob::Save {
            id: retry_id,
            final_dir: retry_dir,
            automatic: retry_automatic,
            bypass_limits: retry_bypass,
            ..
        }) if *retry_id == id
            && retry_dir == &final_dir
            && *retry_automatic == automatic
            && *retry_bypass == bypass_limits
    )));

    app.on_recorder_event(RecorderEvent::SaveAccepted { id });
    assert_eq!(
        app.recorder.history.front().unwrap().state,
        RecordingState::SavePending
    );
    assert!(
        app.settle_recorder_owner_shutdown()
            .iter()
            .all(|effect| !matches!(
                effect,
                Cmd::Recorder(RecorderJob::Save { id: retry_id, .. }) if *retry_id == id
            ))
    );
}

#[test]
fn deferred_save_crosses_acceptance_state_and_shutdown_never_duplicates_it() {
    use crate::recorder::RecordingState;
    use crate::recorder::job::{RecorderEvent, RecorderJob};

    let mut app = recording_app(crate::recorder::RecordingMode::Everything);
    feed_title(&mut app, "A - One");
    feed_title(&mut app, "B - Two");
    backdate_current(&mut app, 60);
    feed_title(&mut app, "C - Three");
    let id = app.recorder.history.front().unwrap().id;
    assert_eq!(
        app.recorder.history.front().unwrap().state,
        RecordingState::SaveRequested
    );

    app.on_recorder_event(RecorderEvent::SaveDeferred {
        id,
        error: "injected post-acceptance deferral".to_owned(),
    });

    let track = app.recorder.history.front().unwrap();
    assert_eq!(track.state, RecordingState::SavePending);
    assert!(track.save_request.is_none());
    assert!(
        app.settle_recorder_owner_shutdown()
            .iter()
            .all(|effect| !matches!(
                effect,
                Cmd::Recorder(RecorderJob::Save { id: retry_id, .. }) if *retry_id == id
            )),
        "a deferred accepted journal is the sole retry owner"
    );
}

#[test]
fn orderly_shutdown_reclaims_active_and_decide_history_without_quarantine() {
    use crate::recorder::RecordingState;
    use crate::recorder::job::{RecorderJob, recover_pending, run};

    let root = recorder_scratch("orderly-shutdown-cleanup");
    let temp_dir = root.join("temp");
    let final_dir = root.join("final");
    let mut app = recording_app(crate::recorder::RecordingMode::Decide);
    app.recorder.temp_dir = temp_dir.clone();
    app.config.recording.track_directory = Some(final_dir.clone());
    feed_title(&mut app, "A - One");
    feed_title(&mut app, "B - Two");
    backdate_current(&mut app, 60);
    feed_title(&mut app, "C - Three");

    let history_source = app.recorder.history.front().unwrap().temp_path.clone();
    let active_source = app.recorder.current.as_ref().unwrap().temp_path.clone();
    assert_eq!(
        app.recorder.history.front().unwrap().state,
        RecordingState::Recorded
    );
    std::fs::create_dir_all(history_source.parent().unwrap()).unwrap();
    std::fs::write(&history_source, b"completed Decide bytes").unwrap();
    std::fs::write(&active_source, b"incomplete active bytes").unwrap();

    let shutdown = app.settle_recorder_owner_shutdown();
    assert!(app.recorder.current.is_none());
    assert!(app.recorder.history.is_empty());
    let mut discarded = 0;
    for effect in shutdown {
        if let Cmd::Recorder(job @ RecorderJob::Discard { .. }) = effect {
            discarded += 1;
            assert!(run(job).is_none());
        }
    }
    assert_eq!(discarded, 2);
    assert!(!history_source.exists());
    assert!(!active_source.exists());
    drop(app);

    let report = recover_pending(&temp_dir, &final_dir);
    assert!(!report.admission_uncertain, "{:?}", report.warnings);
    assert_eq!(report.pending, 0);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let _ = std::fs::remove_dir_all(root);
}
