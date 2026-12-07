use super::*;

fn app_on_manual_search_import_row(session_id: &str) -> App {
    super::local_import::save_ambiguous_import_job(session_id);

    let mut app = super::local_import::app_with_local_deck_index(Vec::new());
    app.update(Msg::Key(key(KeyCode::Char('9'))));
    app.local_mode.ui.filter_query = session_id.to_owned();
    let open = double_click_target(&mut app, MouseTarget::LocalRow(0));
    assert!(open.is_empty());
    app.local_mode.ui.filter_query.clear();
    app
}

fn replace_manual_search_metadata(session_id: &str, title: String, artists: Vec<String>) {
    let mut session = crate::transfer::session::ImportSession::load(session_id)
        .expect("load manual-search import session");
    let row = session.rows.first_mut().expect("manual-search row");
    row.title = title;
    row.artists = artists;
    session.save().expect("save manual-search import session");
}

fn search_cmd_count(cmds: &[Cmd]) -> usize {
    cmds.iter()
        .filter(|cmd| matches!(cmd, Cmd::Search(SearchCmd::Query { .. })))
        .count()
}

#[test]
fn stale_cancelled_exit_cannot_consume_or_clear_a_new_search_confirmation() {
    let mut app = app_on_manual_search_import_row("sp2yt-local-manual-search-aba");
    assert!(app.update(Msg::Key(key(KeyCode::Char('s')))).is_empty());
    let stale_exit = app.update(Msg::Key(key(KeyCode::Enter)));

    assert!(app.update(Msg::Key(key(KeyCode::Esc))).is_empty());
    assert!(app.update(Msg::Key(key(KeyCode::Char('s')))).is_empty());
    assert!(app.local_import_search_pending());
    assert_eq!(app.local_mode.pending_confirm, Some(LocalModeConfirm::Exit));

    assert_rejected_before_send(&mut app, stale_exit);
    assert!(app.local_dedicated_mode);
    assert!(app.local_import_search_pending());
    assert_eq!(app.local_mode.pending_confirm, Some(LocalModeConfirm::Exit));

    let mut current_exit = app.update(Msg::Key(key(KeyCode::Enter)));
    admit_player_transition(&mut app, &mut current_exit);
    assert!(!app.local_dedicated_mode);
    assert_eq!(search_cmd_count(&current_exit), 1);
}

#[test]
fn local_import_manual_search_rejects_invalid_query_before_exit_confirmation() {
    for (session_id, title) in [
        (
            "sp2yt-local-manual-search-control",
            "unsafe\nquery".to_owned(),
        ),
        (
            "sp2yt-local-manual-search-long",
            "x".repeat(crate::util::query::MAX_SEARCH_QUERY_BYTES + 1),
        ),
    ] {
        let mut app = app_on_manual_search_import_row(session_id);
        replace_manual_search_metadata(session_id, title, Vec::new());

        assert!(app.update(Msg::Key(key(KeyCode::Char('s')))).is_empty());
        assert!(app.local_dedicated_mode);
        assert_eq!(app.mode, Mode::Library);
        assert!(app.local_mode.pending_confirm.is_none());
        assert!(!app.local_import_search_pending());
        assert_eq!(app.status.kind, StatusKind::Error);
    }
}

#[test]
fn local_import_manual_search_requires_youtube_before_exit_confirmation() {
    let mut app = app_on_manual_search_import_row("sp2yt-local-manual-search-youtube-disabled");
    app.config.search.youtube = false;
    app.config.search.soundcloud = true;

    assert!(app.update(Msg::Key(key(KeyCode::Char('s')))).is_empty());
    assert!(app.local_dedicated_mode);
    assert_eq!(app.mode, Mode::Library);
    assert!(app.local_mode.pending_confirm.is_none());
    assert!(!app.local_import_search_pending());
    assert_eq!(app.status.kind, StatusKind::Error);
    assert!(app.status.text.contains("YouTube"));
}

#[test]
fn local_import_manual_search_admission_rejection_clears_continuation() {
    use crate::util::delivery::DeliveryError;

    for (session_id, error) in [
        ("sp2yt-local-manual-search-busy", DeliveryError::Busy),
        ("sp2yt-local-manual-search-closed", DeliveryError::Closed),
    ] {
        let mut app = app_on_manual_search_import_row(session_id);
        assert!(app.update(Msg::Key(key(KeyCode::Char('s')))).is_empty());
        let exit = app.update(Msg::Key(key(KeyCode::Enter)));
        assert_eq!(search_cmd_count(&exit), 0);

        let rejected = reject_player_transition(&mut app, exit, error);
        assert_eq!(search_cmd_count(&rejected), 0);
        assert!(app.local_dedicated_mode);
        assert_eq!(app.mode, Mode::Library);
        assert_eq!(app.local_mode.pending_confirm, Some(LocalModeConfirm::Exit));
        assert!(!app.local_import_search_pending());

        let mut retry = app.update(Msg::Key(key(KeyCode::Enter)));
        admit_player_transition(&mut app, &mut retry);
        assert!(!app.local_dedicated_mode);
        assert_eq!(search_cmd_count(&retry), 0);
        assert_ne!(app.mode, Mode::Search);
    }
}
