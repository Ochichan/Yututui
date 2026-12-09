use crate::app::App;
use crate::keymap::{Action, KeyContext, write_chord_for_display};
use crate::queue::Repeat;

/// All states must keep equal display width per mode so the centered status line does not shift.
pub(super) fn rating_glyph(liked: bool, disliked: bool, retro: bool) -> &'static str {
    match (retro, liked, disliked) {
        (false, true, _) => "👍",
        (false, false, true) => "👎",
        (false, false, false) => "🤔",
        (true, true, _) => "+",
        (true, false, true) => "-",
        (true, false, false) => "?",
    }
}

/// Both states share display width so the centered status line does not shift.
pub(super) fn shuffle_glyph(on: bool, retro: bool) -> &'static str {
    match (retro, on) {
        (false, true) => "🔀",
        (false, false) => "✗ ",
        (true, true) => "v",
        (true, false) => "x",
    }
}

pub(super) fn write_player_action_key_label(
    app: &App,
    action: Action,
    retro: bool,
    out: &mut impl std::fmt::Write,
) {
    match app.keymap.chord(KeyContext::Player, action) {
        Some(chord) => write_chord_for_display(chord, retro, out),
        None => {
            let _ = out.write_str("—");
        }
    }
}

/// All states share display width within each display mode.
pub(super) fn repeat_glyph(mode: Repeat, retro: bool) -> &'static str {
    match (retro, mode) {
        (false, Repeat::Off) => "✗ ",
        (false, Repeat::All) => "🔁",
        (false, Repeat::One) => "🔂",
        (true, Repeat::Off) => "x",
        (true, Repeat::All) => "∞",
        (true, Repeat::One) => "1",
    }
}

pub(super) fn live_sync_glyph(synced: Option<bool>, retro: bool) -> &'static str {
    match (retro, synced) {
        (false, Some(true)) => "✓ ",
        (false, Some(false)) => "✗ ",
        (false, None) => "· ",
        (true, Some(true)) => "v",
        (true, Some(false)) => "x",
        (true, None) => "-",
    }
}

pub(super) fn resync_glyph(retro: bool) -> &'static str {
    if retro { "»" } else { "🔄" }
}
