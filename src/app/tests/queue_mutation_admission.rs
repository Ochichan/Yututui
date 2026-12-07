use super::*;

#[test]
fn play_now_partial_capacity_and_romanization_commit_only_after_admission() {
    let mut app = app_playing(998, 0);
    app.config.romanized_titles = Some(true);
    app.why_gem.upsert(
        "id500".to_owned(),
        why_gem::streaming_origin_model(crate::streaming::StreamingMode::Balanced),
    );
    let requested = vec![
        Song::remote("cap00000001", "첫 번째", "가수", "3:00"),
        Song::remote("id500", "두 번째", "가수", "3:00"),
        Song::remote("cap00000003", "세 번째", "가수", "3:00"),
    ];
    let before_rev = app.queue.rev();
    let before_epoch = app.playback.position_epoch();

    let mut cmds = app.play_now_many(requested.clone());

    assert_eq!(app.queue.len(), 998);
    assert_eq!(app.queue.rev(), before_rev);
    assert_eq!(app.playback.position_epoch(), before_epoch);
    assert!(
        requested
            .iter()
            .all(|song| app.romanization.cache.entry_for(song).is_none())
    );
    assert!(
        cmds.iter()
            .all(|cmd| !matches!(cmd, Cmd::Persist(PersistCmd::RomanizedTitles)))
    );
    admit_player_transition(&mut app, &mut cmds);

    assert_eq!(app.queue.len(), 999);
    assert_eq!(current(&app), "cap00000001");
    assert!(app.queue.video_ids().any(|id| id == "cap00000001"));
    assert_eq!(app.queue.video_ids().filter(|id| *id == "id500").count(), 1);
    assert!(!app.queue.video_ids().any(|id| id == "cap00000003"));
    assert!(
        app.why_gem.contains("id500"),
        "a cap-rejected duplicate must not erase the existing queue row's provenance"
    );
    assert_ne!(app.queue.rev(), before_rev);
    assert_eq!(app.playback.position_epoch(), before_epoch + 1);
    assert!(
        requested
            .iter()
            .all(|song| app.romanization.cache.entry_for(song).is_some()),
        "legacy semantics romanize the complete request, including cap-truncated songs"
    );
    assert!(
        cmds.iter()
            .any(|cmd| matches!(cmd, Cmd::Persist(PersistCmd::RomanizedTitles)))
    );

    let full_rev = app.queue.rev();
    let rejected = app.play_now(Song::remote("cap00000004", "가득 참", "가수", "3:00"));
    assert!(rejected.is_empty());
    assert_eq!(app.queue.rev(), full_rev);
    assert_eq!(app.status.kind, StatusKind::Error);
}
