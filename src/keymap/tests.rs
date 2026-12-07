use super::*;

fn ev(code: KeyCode, mods: KeyModifiers) -> Chord {
    Chord::from(KeyEvent::new(code, mods))
}

#[test]
fn parse_format_round_trip() {
    for s in [
        "space",
        "ctrl+n",
        "ctrl+q",
        "ctrl+h",
        "ctrl+shift+x",
        "alt+shift+1",
        "L",
        ">",
        "/",
        "?",
        "enter",
        "esc",
        "backtab",
        "f5",
        "capslock",
        "printscreen",
        "media_play_pause",
        "left_shift",
    ] {
        let chord = parse_chord(s).unwrap();
        assert_eq!(
            parse_chord(&chord_to_config(chord)).unwrap(),
            chord,
            "round trip {s}"
        );
    }
}

#[test]
fn korean_2set_keys_normalize_to_qwerty() {
    assert_eq!(
        ev(KeyCode::Char('ㅂ'), KeyModifiers::empty()),
        parse_chord("q").unwrap()
    );
    assert_eq!(
        ev(KeyCode::Char('ㅂ'), KeyModifiers::CONTROL),
        parse_chord("ctrl+q").unwrap()
    );
    assert_eq!(
        ev(
            KeyCode::Char('ㅂ'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT
        ),
        parse_chord("ctrl+shift+q").unwrap()
    );
    assert_eq!(
        ev(KeyCode::Char('ㅃ'), KeyModifiers::CONTROL),
        parse_chord("ctrl+shift+q").unwrap()
    );
    assert_eq!(
        ev(KeyCode::Char('ㄱ'), KeyModifiers::CONTROL),
        parse_chord("ctrl+r").unwrap()
    );
    assert_eq!(
        ev(KeyCode::Char('ㅂ'), KeyModifiers::ALT),
        parse_chord("alt+q").unwrap()
    );
    assert_eq!(
        ev(KeyCode::Char('ㅣ'), KeyModifiers::SHIFT),
        parse_chord("L").unwrap()
    );
    assert_eq!(
        ev(KeyCode::Char('ㅇ'), KeyModifiers::SHIFT),
        parse_chord("D").unwrap()
    );
    assert_eq!(
        ev(KeyCode::Char('ㅆ'), KeyModifiers::empty()),
        parse_chord("T").unwrap()
    );
}

#[test]
fn shifted_korean_2set_keys_without_distinct_jamo_normalize_to_uppercase_qwerty() {
    for (jamo, latin) in [
        ('ㅛ', 'Y'),
        ('ㅕ', 'U'),
        ('ㅑ', 'I'),
        ('ㅁ', 'A'),
        ('ㄴ', 'S'),
        ('ㅇ', 'D'),
        ('ㄹ', 'F'),
        ('ㅎ', 'G'),
        ('ㅗ', 'H'),
        ('ㅓ', 'J'),
        ('ㅏ', 'K'),
        ('ㅣ', 'L'),
        ('ㅋ', 'Z'),
        ('ㅌ', 'X'),
        ('ㅊ', 'C'),
        ('ㅍ', 'V'),
        ('ㅠ', 'B'),
        ('ㅜ', 'N'),
        ('ㅡ', 'M'),
    ] {
        assert_eq!(
            ev(KeyCode::Char(jamo), KeyModifiers::SHIFT),
            Chord::new(KeyCode::Char(latin), KeyModifiers::empty()),
            "{jamo} should normalize to {latin}",
        );
    }
}

#[test]
fn mpv_input_conversion_covers_overlay_defaults_and_named_keys() {
    let km = KeyMap::default();
    for (action, expected) in [
        (Action::VideoTogglePause, "SPACE"),
        (Action::VideoNext, "."),
        (Action::VideoPrev, ","),
        (Action::VideoClose, "q"),
        (Action::VideoToggleFullscreen, "f"),
        (Action::VideoToggleMute, "m"),
    ] {
        let chord = km.chord(KeyContext::MpvOverlay, action).unwrap();
        assert_eq!(chord_to_mpv_input(chord).as_deref(), Some(expected));
    }

    assert_eq!(
        chord_to_mpv_input(parse_chord("esc").unwrap()).as_deref(),
        Some("ESC")
    );
    assert_eq!(
        chord_to_mpv_input(parse_chord("ctrl+alt+right").unwrap()).as_deref(),
        Some("Ctrl+Alt+RIGHT")
    );
    assert_eq!(
        chord_to_mpv_input(parse_chord("shift+tab").unwrap()).as_deref(),
        Some("Shift+TAB")
    );
    assert_eq!(
        chord_to_mpv_input(parse_chord("f12").unwrap()).as_deref(),
        Some("F12")
    );
}

#[test]
fn settings_has_no_standalone_save_binding() {
    let km = KeyMap::default();
    assert_eq!(
        km.action(KeyContext::Settings, parse_chord("s").unwrap()),
        None
    );

    let mut o = BTreeMap::new();
    o.insert("settings.settings_save".to_owned(), "S".to_owned());
    let km = KeyMap::from_overrides(&o);
    assert_eq!(
        km.action(KeyContext::Settings, parse_chord("S").unwrap()),
        None
    );
}

#[test]
fn search_source_menu_tab_can_shadow_common_focus_next() {
    let mut km = KeyMap::default();
    let f7 = parse_chord("f7").unwrap();
    let tab = parse_chord("tab").unwrap();

    km.rebind(KeyContext::SearchInput, Action::ToggleSearchSourceMenu, f7)
        .unwrap();
    assert_eq!(
        km.action(KeyContext::SearchInput, f7),
        Some(Action::ToggleSearchSourceMenu)
    );
    assert_eq!(
        km.action(KeyContext::SearchResults, f7),
        Some(Action::ToggleSearchSourceMenu)
    );
    assert_eq!(
        km.action(KeyContext::SearchInput, tab),
        Some(Action::FocusNext)
    );

    km.reset(KeyContext::SearchInput, Action::ToggleSearchSourceMenu)
        .unwrap();
    assert_eq!(
        km.action(KeyContext::SearchInput, tab),
        Some(Action::ToggleSearchSourceMenu)
    );
    assert_eq!(
        km.action(KeyContext::SearchResults, tab),
        Some(Action::ToggleSearchSourceMenu)
    );
    assert!(
        !km.to_overrides()
            .contains_key("search_input.toggle_search_source_menu")
    );
}

#[test]
fn shuffle_default_is_exposed_on_the_wire() {
    let km = KeyMap::default();
    assert_eq!(
        km.wire_bindings()
            .get("player.toggle_shuffle")
            .map(String::as_str),
        Some("x")
    );
}

#[test]
fn lyric_delay_bindings_are_editable_and_exposed_on_the_wire() {
    let km = KeyMap::default();
    for (action, id, chord) in [
        (Action::LyricsDelayEarlier, "lyrics_delay_earlier", "z"),
        (Action::LyricsDelayLater, "lyrics_delay_later", "Z"),
    ] {
        assert_eq!(Action::from_id(id), Some(action));
        assert_ne!(action.human_label(), "?");
        assert!(editable_entries().contains(&(KeyContext::Player, action)));
        assert_eq!(km.chord(KeyContext::Player, action), parse_chord(chord));
        assert_eq!(
            km.wire_bindings()
                .get(&format!("player.{id}"))
                .map(String::as_str),
            Some(chord)
        );

        let wire = wire_actions()
            .into_iter()
            .find(|entry| entry.context == "player" && entry.id == id)
            .expect("lyric delay action should be in the wire catalog");
        assert_eq!(wire.default_chord, chord);
        assert_ne!(wire.label, "?");
    }
}

#[test]
fn legacy_z_bindings_win_in_player_common_and_global_contexts() {
    for (override_key, context, existing_action) in [
        (
            "player.open_library",
            KeyContext::Player,
            Action::OpenLibrary,
        ),
        ("common.back", KeyContext::Common, Action::Back),
        ("global.toggle_help", KeyContext::Global, Action::ToggleHelp),
    ] {
        for (chord, delay_action, other_delay, other_chord) in [
            (
                "z",
                Action::LyricsDelayEarlier,
                Action::LyricsDelayLater,
                "Z",
            ),
            (
                "Z",
                Action::LyricsDelayLater,
                Action::LyricsDelayEarlier,
                "z",
            ),
        ] {
            let mut overrides = BTreeMap::new();
            overrides.insert(override_key.to_owned(), chord.to_owned());
            let km = KeyMap::from_overrides(&overrides);
            let claimed = match context {
                KeyContext::Global => km.global_action(parse_chord(chord).unwrap()),
                _ => km.context_action(context, parse_chord(chord).unwrap()),
            };

            assert_eq!(claimed, Some(existing_action), "{override_key} on {chord}");
            assert_eq!(km.chord(KeyContext::Player, delay_action), None);
            assert_eq!(
                km.chord(KeyContext::Player, other_delay),
                parse_chord(other_chord)
            );

            let saved = km.to_overrides();
            assert_eq!(
                saved
                    .get(&format!("player.{}", delay_action.id()))
                    .map(String::as_str),
                Some("")
            );
            assert_eq!(saved.get(override_key).map(String::as_str), Some(chord));
            let restored = KeyMap::from_overrides(&saved);
            assert_eq!(restored.chord(KeyContext::Player, delay_action), None);
        }
    }
}

#[test]
fn unknown_overrides_are_ignored() {
    let mut o = BTreeMap::new();
    o.insert("bogus.thing".to_owned(), "x".to_owned());
    o.insert(
        "player.toggle_pause".to_owned(),
        "not a real chord!!".to_owned(),
    );
    // Falls back to defaults; doesn't panic.
    let km = KeyMap::from_overrides(&o);
    assert_eq!(
        km.action(KeyContext::Player, parse_chord("space").unwrap()),
        Some(Action::TogglePause)
    );
}
