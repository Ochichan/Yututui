use super::*;

#[test]
fn tab_opens_search_source_menu_and_cycles_source() {
    let mut app = App::new(100);
    app.update(Msg::Key(key(KeyCode::Char('s'))));

    let cmds = app.update(Msg::Key(key(KeyCode::Tab)));
    assert!(cmds.is_empty());
    assert!(app.dropdowns.search_source_open);
    assert_eq!(app.search.source, SearchSource::Youtube);

    let cmds = app.update(Msg::Key(key(KeyCode::Down)));
    assert!(app.dropdowns.search_source_open);
    assert_eq!(app.search.source, SearchSource::SoundCloud);
    assert!(matches!(
        cmds.as_slice(),
        [Cmd::Persist(PersistCmd::Config(cfg))] if cfg.search.source == SearchSource::SoundCloud
    ));

    let cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    assert!(cmds.is_empty());
    assert!(!app.dropdowns.search_source_open);
}

#[test]
fn shift_tab_toggles_search_focus_between_input_and_results() {
    let mut app = App::new(100);
    app.mode = Mode::Search;
    app.search.results = songs(1);
    app.search.focus = SearchFocus::Results;
    app.update(Msg::Key(key(KeyCode::BackTab)));
    assert_eq!(app.search.focus, SearchFocus::Input);

    app.update(Msg::Key(key(KeyCode::BackTab)));
    assert_eq!(app.search.focus, SearchFocus::Results);
}
