use std::collections::BTreeMap;

use super::*;

const TEXT_EDIT_BINDINGS: [(Action, &str, &str); 6] = [
    (Action::DeleteChar, "delete_char", "backspace"),
    (Action::DeleteWord, "delete_word", "ctrl+backspace"),
    (Action::MoveCursorLeft, "move_cursor_left", "left"),
    (Action::MoveCursorRight, "move_cursor_right", "right"),
    (
        Action::MoveCursorWordLeft,
        "move_cursor_word_left",
        "ctrl+left",
    ),
    (
        Action::MoveCursorWordRight,
        "move_cursor_word_right",
        "ctrl+right",
    ),
];

const MIGRATED_TEXT_EDIT_BINDINGS: [(Action, &str); 5] = [
    (Action::DeleteWord, "ctrl+backspace"),
    (Action::MoveCursorLeft, "left"),
    (Action::MoveCursorRight, "right"),
    (Action::MoveCursorWordLeft, "ctrl+left"),
    (Action::MoveCursorWordRight, "ctrl+right"),
];

#[test]
fn text_edit_defaults_are_exposed_on_the_wire() {
    let km = KeyMap::default();
    for (action, id, chord) in TEXT_EDIT_BINDINGS {
        assert_eq!(Action::from_id(id), Some(action));
        assert_ne!(action.human_label(), "?");
        assert!(editable_entries().contains(&(KeyContext::Common, action)));
        assert_eq!(
            km.wire_bindings()
                .get(&format!("common.{id}"))
                .map(String::as_str),
            Some(chord)
        );
        let wire = wire_actions()
            .into_iter()
            .find(|entry| entry.context == "common" && entry.id == id)
            .expect("text-edit action should be in the wire catalog");
        assert_eq!(wire.default_chord, chord);
        assert_ne!(wire.label, "?");
    }
}

#[test]
fn legacy_text_edit_chord_claims_are_preserved() {
    for (action, chord) in MIGRATED_TEXT_EDIT_BINDINGS {
        for override_key in [
            "player.open_library",
            "common.back",
            "global.toggle_help",
            "search_input.select_all",
            "ai_input.select_all",
        ] {
            let mut overrides = BTreeMap::new();
            overrides.insert(override_key.to_owned(), chord.to_owned());
            let km = KeyMap::from_overrides(&overrides);
            assert_eq!(
                km.chord(KeyContext::Common, action),
                None,
                "{override_key} on {chord}"
            );
            let saved = km.to_overrides();
            assert_eq!(
                saved
                    .get(&format!("common.{}", action.id()))
                    .map(String::as_str),
                Some("")
            );
            let restored = KeyMap::from_overrides(&saved);
            assert_eq!(restored.chord(KeyContext::Common, action), None);
        }
    }
}
