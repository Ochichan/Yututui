use super::*;

#[test]
fn rejected_import_admission_settles_and_records_the_exact_session_row() {
    let session_id = "sp2yt-runtime-rejected-import";
    let claim = crate::transfer::artifact_identity::test_import_claim(
        session_id,
        "row-00004",
        4,
        "shared-video",
    );
    crate::transfer::session::ImportSession {
        session_id: session_id.to_owned(),
        session_instance_id: claim.session_instance_id.clone(),
        rows: vec![crate::transfer::session::ImportSessionRow {
            row_id: "row-00004".to_owned(),
            source_order: 4,
            status: crate::transfer::session::ImportSessionRowStatus::Matched,
            selected_key: Some("shared-video".to_owned()),
            download_claim: Some(claim.clone()),
            ..crate::transfer::session::ImportSessionRow::default()
        }],
        ..crate::transfer::session::ImportSession::default()
    }
    .save()
    .unwrap();
    let mut app = App::new(100);
    let context = crate::download::ImportDownloadContext {
        session_id: session_id.to_owned(),
        row_id: "row-00004".to_owned(),
        source_order: 4,
        video_id: "shared-video".to_owned(),
        claim,
    };
    let tracking_key = context.tracking_key();
    app.downloads
        .active
        .insert(tracking_key.clone(), crate::app::DownloadState::Running(0));

    let follow_ups = recover_download_admission(
        &mut app,
        crate::download::DownloadStartError {
            video_id: context.video_id.clone(),
            tracking_key: tracking_key.clone(),
            import_context: Some(Box::new(context)),
        },
    );

    assert!(follow_ups.is_empty());
    assert_eq!(
        app.downloads.active.get(&tracking_key),
        Some(&crate::app::DownloadState::Failed)
    );
    assert!(!app.downloads.active.contains_key("shared-video"));
    let session = crate::transfer::session::ImportSession::load(session_id).unwrap();
    assert_eq!(session.rows[0].errors.len(), 1);
    assert!(session.rows[0].errors[0].contains("queue is full"));
    assert!(session.rows[0].download_claim.is_none());
    let _ = crate::transfer::session::ImportSession::delete_record(session_id);
}

#[test]
fn read_only_import_rejection_settles_the_import_tracking_key() {
    let mut app = App::new(100);
    let song = crate::api::Song::remote("shared-video", "Title", "Artist", "1:00")
        .with_import_session(Some("sp2yt-read-only-import".to_owned()), Some(2));
    let tracking_key = crate::download::import_download_tracking_key("sp2yt-read-only-import", 2);
    app.downloads
        .active
        .insert(tracking_key.clone(), crate::app::DownloadState::Running(0));
    let command = Cmd::Download(crate::app::DownloadCmd::Start(Box::new(song)));

    let follow_ups = super::super::read_only::reject_mutation(
        &mut app,
        &command,
        "downloads",
        "test writer lease",
    );

    assert!(follow_ups.is_empty());
    assert_eq!(
        app.downloads.active.get(&tracking_key),
        Some(&crate::app::DownloadState::Failed)
    );
    assert!(!app.downloads.active.contains_key("shared-video"));
}
