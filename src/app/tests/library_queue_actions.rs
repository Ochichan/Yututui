use super::*;

#[test]
fn enqueue_next_setting_inserts_after_the_current_track() {
    let mut app = app_playing(3, 0);
    app.config.enqueue_next = Some(true);
    app.library_mut()
        .record_play(&Song::remote("lib9", "Lib Nine", "Z", "3:00"));
    app.mode = Mode::Library;
    app.library_ui.tab = LibraryTab::History;
    app.library_ui.selected = 0;

    let cmds = app.update(Msg::Key(key(KeyCode::Char('\\'))));

    assert_no_load(&cmds);
    assert_eq!(app.prefetch.loaded_video_id.as_deref(), Some("id0"));
    let ids: Vec<&str> = app
        .queue
        .ordered()
        .iter()
        .map(|s| s.video_id.as_str())
        .collect();
    assert_eq!(ids, vec!["id0", "lib9", "id1", "id2"]);
    assert_eq!(app.status.kind, StatusKind::Info);
}
