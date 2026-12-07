use super::*;

fn admit_mouse_seek(app: &mut App, cmds: &[Cmd]) {
    app.admit_player_intents_for_test(cmds);
}

#[test]
fn click_off_seekbar_is_ignored() {
    let mut app = app_playing(1, 0);
    app.playback.duration = Some(200.0);
    app.hits.set_seekbar_rect(Rect {
        x: 0,
        y: 5,
        width: 100,
        height: 1,
    });
    assert!(
        app.update(Msg::MouseClick {
            col: 50,
            row: 9,
            multi: false
        })
        .is_empty()
    ); // wrong row
    assert!(
        app.update(Msg::MouseClick {
            col: 200,
            row: 5,
            multi: false
        })
        .is_empty()
    ); // past the bar
}

#[test]
fn click_does_nothing_outside_player_mode() {
    // Legacy Top layout: no docked box on other screens, so a stale seekbar rect must
    // not take clicks there. (In the default Bottom layout the docked bar makes this
    // click live everywhere — covered in `docked_bar`.)
    let mut app = app_playing(1, 0);
    app.config.player_bar_position = Some(crate::config::PlayerBarPosition::Top);
    app.playback.duration = Some(200.0);
    app.hits.set_seekbar_rect(Rect {
        x: 0,
        y: 5,
        width: 100,
        height: 1,
    });
    app.mode = Mode::Search;
    assert!(
        app.update(Msg::MouseClick {
            col: 50,
            row: 5,
            multi: false
        })
        .is_empty()
    );
}

#[test]
fn drag_on_seekbar_updates_preview_and_commits_only_the_final_cell() {
    let mut app = app_playing(1, 0);
    app.playback.duration = Some(200.0);
    app.hits.set_seekbar_rect(Rect {
        x: 0,
        y: 5,
        width: 100,
        height: 1,
    });
    let epoch = app.playback.position_epoch();
    let press = app.update(Msg::MouseClick {
        col: 25,
        row: 5,
        multi: false,
    });
    assert!(press.is_empty());
    assert!(app.update(Msg::MouseDrag { col: 75, row: 9 }).is_empty());
    assert!(
        app.seekbar_preview_target()
            .is_some_and(|target| (target - 150.0).abs() < 1.0)
    );
    assert!(app.update(Msg::MouseDrag { col: 75, row: 9 }).is_empty());
    assert!(app.update(Msg::MouseDrag { col: 250, row: 5 }).is_empty());
    let cmds = app.update(Msg::MouseLeftUp);
    match cmds.as_slice() {
        [cmd] => match cmd.player_command() {
            Some(PlayerCmd::SeekAbsolute {
                seconds,
                precision: crate::player::SeekPrecision::InteractiveFast,
            }) => assert!((*seconds - 198.0).abs() < 1.0),
            _ => panic!("expected a clamped SeekAbsolute"),
        },
        _ => panic!("expected a clamped SeekAbsolute"),
    }
    admit_mouse_seek(&mut app, &cmds);
    assert_eq!(app.playback.position_epoch(), epoch + 1);
    assert!(
        app.update(Msg::MouseDrag { col: 10, row: 5 }).is_empty(),
        "no scrub after release"
    );
}

#[test]
fn rejected_seekbar_release_clears_preview_without_false_position() {
    let mut app = app_playing(1, 0);
    app.playback.duration = Some(200.0);
    app.hits.set_seekbar_rect(Rect {
        x: 0,
        y: 5,
        width: 100,
        height: 1,
    });

    assert!(
        app.update(Msg::MouseClick {
            col: 25,
            row: 5,
            multi: false,
        })
        .is_empty()
    );
    let first = app.update(Msg::MouseLeftUp);
    assert!(matches!(
        first.as_slice(),
        [cmd] if matches!(cmd.player_command(), Some(PlayerCmd::SeekAbsolute { seconds, .. }) if (*seconds - 50.0).abs() < 1.0)
    ));

    app.settle_mouse_seek_admission(false);
    assert_eq!(app.seekbar_preview_target(), None);
    assert_eq!(app.playback.time_pos(), None);
    assert!(app.update(Msg::MouseDrag { col: 25, row: 9 }).is_empty());
}

#[test]
fn duration_or_focus_change_cancels_scrub_without_seek() {
    let mut app = app_playing(1, 0);
    app.playback.duration = Some(200.0);
    app.hits.set_seekbar_rect(Rect {
        x: 0,
        y: 5,
        width: 100,
        height: 1,
    });
    assert!(
        app.update(Msg::MouseClick {
            col: 25,
            row: 5,
            multi: false
        })
        .is_empty()
    );
    assert!(app.seekbar_preview_target().is_some());
    assert!(app.update(PlayerMsg::Duration(None)).is_empty());
    assert_eq!(app.seekbar_preview_target(), None);
    assert!(app.update(Msg::MouseLeftUp).is_empty());

    app.playback.duration = Some(200.0);
    assert!(
        app.update(Msg::MouseClick {
            col: 25,
            row: 5,
            multi: false
        })
        .is_empty()
    );
    assert!(app.update(Msg::Focus(false)).is_empty());
    assert_eq!(app.seekbar_preview_target(), None);
    assert!(app.update(Msg::MouseLeftUp).is_empty());
}

#[test]
fn click_next_button_loads_next_track() {
    let mut app = app_playing(3, 0);
    app.register_mouse_button(
        Rect {
            x: 0,
            y: 1,
            width: 8,
            height: 1,
        },
        MouseTarget::Player(Action::NextTrack),
    );
    let mut cmds = app.update(Msg::MouseClick {
        col: 3,
        row: 1,
        multi: false,
    });
    admit_player_transition(&mut app, &mut cmds);
    assert_eq!(current(&app), "id1");
    assert_loads_video(&cmds, "id1");
}

#[test]
fn click_help_button_opens_cheatsheet() {
    let mut app = app_playing(1, 0);
    app.register_mouse_button(
        Rect {
            x: 0,
            y: 9,
            width: 16,
            height: 1,
        },
        MouseTarget::Global(Action::ToggleHelp),
    );
    assert!(
        app.update(Msg::MouseClick {
            col: 4,
            row: 9,
            multi: false
        })
        .is_empty()
    );
    assert!(app.overlays.help_visible);
}

#[test]
fn click_mouse_help_button_opens_mouse_cheatsheet() {
    let mut app = app_playing(1, 0);
    app.register_mouse_button(
        Rect {
            x: 18,
            y: 9,
            width: 8,
            height: 1,
        },
        MouseTarget::MouseHelp,
    );
    assert!(
        app.update(Msg::MouseClick {
            col: 20,
            row: 9,
            multi: false
        })
        .is_empty()
    );
    assert!(app.overlays.mouse_help_visible);
    assert!(!app.overlays.help_visible);
}

#[test]
fn esc_closes_mouse_help_overlay() {
    let mut app = app_playing(1, 0);
    app.overlays.mouse_help_visible = true;
    assert!(app.update(Msg::Key(key(KeyCode::Esc))).is_empty());
    assert!(!app.overlays.mouse_help_visible);
}

#[test]
fn click_closes_help_overlays_before_buttons() {
    type Overlay = (&'static str, fn(&mut App), fn(&App) -> bool);
    let cases: [Overlay; 2] = [
        (
            "click_closes_help_overlay_before_buttons",
            |app| app.overlays.help_visible = true,
            |app| app.overlays.help_visible,
        ),
        (
            "click_closes_mouse_help_overlay_before_buttons",
            |app| app.overlays.mouse_help_visible = true,
            |app| app.overlays.mouse_help_visible,
        ),
    ];
    for (label, open, is_open) in cases {
        let mut app = app_playing(1, 0);
        open(&mut app);
        app.playback.volume = 40;
        app.register_mouse_button(
            Rect {
                x: 0,
                y: 1,
                width: 8,
                height: 1,
            },
            MouseTarget::Player(Action::VolUp),
        );
        assert!(
            app.update(Msg::MouseClick {
                col: 3,
                row: 1,
                multi: false
            })
            .is_empty(),
            "{label}"
        );
        assert!(!is_open(&app), "{label}");
        assert_eq!(app.playback.volume, 40, "{label}");
    }
}
