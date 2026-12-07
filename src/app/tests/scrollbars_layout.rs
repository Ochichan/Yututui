use super::*;

#[test]
fn dragging_library_scrollbar_moves_the_viewport() {
    let mut app = App::new(100);
    for i in 0..40 {
        app.library_mut().record_play(&Song::remote(
            format!("id{i}"),
            format!("t{i}"),
            "x",
            "0:10",
        ));
    }
    app.mode = Mode::Library;
    app.library_ui.tab = LibraryTab::History;

    let backend = TestBackend::new(80, 20);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| crate::ui::render(f, &app)).unwrap();
    let bar = app
        .hits
        .regions()
        .iter()
        .find(|b| b.target == MouseTarget::Scrollbar(ScrollSurface::Library))
        .map(|b| b.rect)
        .expect("rendered library scrollbar rect");

    app.update(Msg::MouseClick {
        col: bar.x,
        row: bar.y,
        multi: false,
    });
    app.update(Msg::MouseDrag {
        col: bar.x,
        row: bar.y + bar.height - 1,
    });

    assert_eq!(
        app.bridges.library_scroll.offset(),
        app.library_len() - app.bridges.library_scroll.viewport()
    );
}

#[test]
fn dragging_search_scrollbar_moves_the_viewport() {
    let mut app = App::new(100);
    app.mode = Mode::Search;
    app.search.results = songs(40);

    let backend = TestBackend::new(80, 20);
    let mut terminal = Terminal::new(backend).unwrap();
    terminal.draw(|f| crate::ui::render(f, &app)).unwrap();
    let bar = app
        .hits
        .regions()
        .iter()
        .find(|b| b.target == MouseTarget::Scrollbar(ScrollSurface::Search))
        .map(|b| b.rect)
        .expect("rendered search scrollbar rect");

    app.update(Msg::MouseClick {
        col: bar.x,
        row: bar.y,
        multi: false,
    });
    app.update(Msg::MouseDrag {
        col: bar.x,
        row: bar.y + bar.height - 1,
    });

    assert_eq!(
        app.bridges.search_scroll.offset(),
        app.search.results.len() - app.bridges.search_scroll.viewport()
    );
}
