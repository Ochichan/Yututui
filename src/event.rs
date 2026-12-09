use std::time::{Duration, Instant};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, ModifierKeyCode, MouseButton,
    MouseEventKind,
};

use crate::{
    app::Msg,
    keymap::{Action, Chord, KeyContext, KeyMap},
};

const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(400);

/// Terminals report macOS Cmd as SUPER or META; accept Ctrl, SUPER, and META everywhere.
const MULTI_SELECT_MODIFIERS: KeyModifiers = KeyModifiers::CONTROL
    .union(KeyModifiers::SUPER)
    .union(KeyModifiers::META);

#[derive(Debug)]
pub struct Translator {
    held_modifiers: KeyModifiers,
    last_left_down: Option<(Instant, u16, u16)>,
    last_right_down: Option<(Instant, u16, u16)>,
    /// Tracks pressed state for terminals that report drag motion as `Moved`.
    left_down: bool,
}

impl Default for Translator {
    fn default() -> Self {
        Self {
            held_modifiers: KeyModifiers::NONE,
            last_left_down: None,
            last_right_down: None,
            left_down: false,
        }
    }
}

impl Translator {
    /// Divides physical mouse cells by per-axis zoom factors before hit-testing and double-click
    /// detection; DECDHL doubles only rows while columns remain logical.
    pub fn translate(&mut self, ev: Event, col_scale: u8, row_scale: u8) -> Option<Msg> {
        self.translate_with_repeat(ev, col_scale, row_scale, |_| false)
    }

    pub fn translate_with_keymap(
        &mut self,
        ev: Event,
        col_scale: u8,
        row_scale: u8,
        keymap: &KeyMap,
    ) -> Option<Msg> {
        self.translate_with_repeat(ev, col_scale, row_scale, |key| {
            matches!(
                keymap.context_action(KeyContext::Player, Chord::new(key.code, key.modifiers)),
                Some(Action::LyricsDelayEarlier | Action::LyricsDelayLater)
            )
        })
    }

    fn translate_with_repeat(
        &mut self,
        ev: Event,
        col_scale: u8,
        row_scale: u8,
        allow_repeat: impl FnOnce(&KeyEvent) -> bool,
    ) -> Option<Msg> {
        let cs = u16::from(col_scale.max(1));
        let rs = u16::from(row_scale.max(1));
        match ev {
            Event::Key(mut k) => {
                if let Some(modifier) = modifier_key(k.code) {
                    self.update_held_modifier(modifier, k.kind);
                    return None;
                }
                if k.kind == KeyEventKind::Release {
                    return None;
                }
                k.modifiers |= self.held_modifiers;
                if k.kind == KeyEventKind::Repeat
                    && !is_autorepeat_nav_key(k.code)
                    && !allow_repeat(&k)
                {
                    return None;
                }
                Some(Msg::Key(k))
            }
            // Merge held modifiers (not all terminals encode Ctrl/Cmd in SGR mouse reports)
            // and clear double-click timing so toggle clicks never chain into a double-click.
            Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) => {
                self.left_down = true;
                if (m.modifiers | self.held_modifiers).intersects(MULTI_SELECT_MODIFIERS) {
                    self.last_left_down = None;
                    Some(Msg::MouseClick {
                        col: m.column / cs,
                        row: m.row / rs,
                        multi: true,
                    })
                } else {
                    Some(self.classify_left_down(m.column / cs, m.row / rs))
                }
            }
            Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Right) => {
                Some(self.classify_right_down(m.column / cs, m.row / rs))
            }
            Event::Mouse(m) if m.kind == MouseEventKind::Drag(MouseButton::Left) => {
                Some(Msg::MouseDrag {
                    col: m.column / cs,
                    row: m.row / rs,
                })
            }
            Event::Mouse(m) if m.kind == MouseEventKind::Moved => {
                let col = m.column / cs;
                let row = m.row / rs;
                if self.left_down {
                    Some(Msg::MouseDrag { col, row })
                } else {
                    Some(Msg::MouseMove { col, row })
                }
            }
            Event::Mouse(m) if m.kind == MouseEventKind::Up(MouseButton::Left) => {
                self.left_down = false;
                Some(Msg::MouseLeftUp)
            }
            // Honour Ctrl from both SGR mouse reports and enhanced-keyboard modifier events.
            Event::Mouse(m) if m.kind == MouseEventKind::ScrollUp => Some(Msg::MouseScroll {
                up: true,
                col: m.column / cs,
                row: m.row / rs,
                ctrl: (m.modifiers | self.held_modifiers).contains(KeyModifiers::CONTROL),
            }),
            Event::Mouse(m) if m.kind == MouseEventKind::ScrollDown => Some(Msg::MouseScroll {
                up: false,
                col: m.column / cs,
                row: m.row / rs,
                ctrl: (m.modifiers | self.held_modifiers).contains(KeyModifiers::CONTROL),
            }),
            Event::Resize(width, height) => {
                // Under DECDHL mouse columns stay logical, but the layout grid scales by max axis.
                let layout_scale = cs.max(rs);
                Some(Msg::TerminalResize {
                    width: width / layout_scale,
                    height: height / layout_scale,
                })
            }
            Event::FocusGained => Some(Msg::Focus(true)),
            Event::FocusLost => {
                // Focus loss can drop pending release events; clear held latches to prevent stuck chords.
                self.held_modifiers = KeyModifiers::NONE;
                self.left_down = false;
                self.last_left_down = None;
                self.last_right_down = None;
                Some(Msg::Focus(false))
            }
            _ => None,
        }
    }

    fn classify_left_down(&mut self, col: u16, row: u16) -> Msg {
        self.classify_left_down_at(Instant::now(), col, row)
    }

    fn classify_left_down_at(&mut self, now: Instant, col: u16, row: u16) -> Msg {
        let is_double = self.last_left_down.is_some_and(|(t, c, r)| {
            c == col && r == row && now.duration_since(t) <= DOUBLE_CLICK_WINDOW
        });
        self.last_left_down = if is_double {
            None
        } else {
            Some((now, col, row))
        };
        if is_double {
            Msg::MouseDoubleClick { col, row }
        } else {
            Msg::MouseClick {
                col,
                row,
                multi: false,
            }
        }
    }

    fn classify_right_down(&mut self, col: u16, row: u16) -> Msg {
        self.classify_right_down_at(Instant::now(), col, row)
    }

    fn classify_right_down_at(&mut self, now: Instant, col: u16, row: u16) -> Msg {
        let is_double = self.last_right_down.is_some_and(|(t, c, r)| {
            c == col && r == row && now.duration_since(t) <= DOUBLE_CLICK_WINDOW
        });
        self.last_right_down = if is_double {
            None
        } else {
            Some((now, col, row))
        };
        if is_double {
            Msg::MouseRightDoubleClick { col, row }
        } else {
            Msg::MouseRightClick { col, row }
        }
    }

    fn update_held_modifier(&mut self, modifier: KeyModifiers, kind: KeyEventKind) {
        match kind {
            KeyEventKind::Press | KeyEventKind::Repeat => self.held_modifiers |= modifier,
            KeyEventKind::Release => self.held_modifiers.remove(modifier),
        }
    }
}

pub(crate) fn is_autorepeat_nav_key(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::Up
            | KeyCode::Down
            | KeyCode::Left
            | KeyCode::Right
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Home
            | KeyCode::End
    )
}

fn modifier_key(code: KeyCode) -> Option<KeyModifiers> {
    let KeyCode::Modifier(code) = code else {
        return None;
    };
    Some(match code {
        ModifierKeyCode::LeftShift | ModifierKeyCode::RightShift => KeyModifiers::SHIFT,
        ModifierKeyCode::LeftControl | ModifierKeyCode::RightControl => KeyModifiers::CONTROL,
        ModifierKeyCode::LeftAlt | ModifierKeyCode::RightAlt => KeyModifiers::ALT,
        // macOS terminals report Cmd via enhanced key events, not SGR mouse reports.
        ModifierKeyCode::LeftSuper | ModifierKeyCode::RightSuper => KeyModifiers::SUPER,
        ModifierKeyCode::LeftMeta | ModifierKeyCode::RightMeta => KeyModifiers::META,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyEvent, KeyEventState};

    fn key(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> Event {
        Event::Key(KeyEvent {
            code,
            modifiers,
            kind,
            state: KeyEventState::NONE,
        })
    }

    #[test]
    fn held_modifiers_are_merged_before_repeat_keymap_matching() {
        let mut input = Translator::default();
        let keymap = KeyMap::default();
        assert!(
            input
                .translate_with_keymap(
                    key(
                        KeyCode::Modifier(ModifierKeyCode::LeftShift),
                        KeyModifiers::NONE,
                        KeyEventKind::Press,
                    ),
                    1,
                    1,
                    &keymap,
                )
                .is_none()
        );

        assert!(matches!(
            input.translate_with_keymap(
                key(
                    KeyCode::Char('z'),
                    KeyModifiers::NONE,
                    KeyEventKind::Repeat,
                ),
                1,
                1,
                &keymap,
            ),
            Some(Msg::Key(k))
                if k.code == KeyCode::Char('z')
                    && k.modifiers.contains(KeyModifiers::SHIFT)
        ));
    }

    #[test]
    fn resize_reports_the_zoom_adjusted_logical_grid() {
        let mut input = Translator::default();
        assert!(matches!(
            input.translate(Event::Resize(80, 24), 2, 2),
            Some(Msg::TerminalResize {
                width: 40,
                height: 12
            })
        ));
        assert!(matches!(
            input.translate(Event::Resize(80, 24), 1, 2),
            Some(Msg::TerminalResize {
                width: 40,
                height: 12
            })
        ));
        assert!(matches!(
            input.translate(Event::Resize(50, 28), 1, 2),
            Some(Msg::TerminalResize {
                width: 25,
                height: 14
            })
        ));
    }

    #[test]
    fn two_quick_presses_at_same_cell_are_a_double_click() {
        let mut t = Translator::default();
        let t0 = Instant::now();
        assert!(matches!(
            t.classify_left_down_at(t0, 10, 5),
            Msg::MouseClick {
                col: 10,
                row: 5,
                multi: false
            }
        ));
        assert!(matches!(
            t.classify_left_down_at(t0 + Duration::from_millis(200), 10, 5),
            Msg::MouseDoubleClick { col: 10, row: 5 }
        ));
        assert!(matches!(
            t.classify_left_down_at(t0 + Duration::from_millis(300), 10, 5),
            Msg::MouseClick { .. }
        ));
    }

    #[test]
    fn focus_loss_resets_right_double_click_detection() {
        let mut t = Translator::default();
        let t0 = Instant::now();
        assert!(matches!(
            t.classify_right_down_at(t0, 10, 5),
            Msg::MouseRightClick { .. }
        ));
        assert!(matches!(
            t.translate(Event::FocusLost, 1, 1),
            Some(Msg::Focus(false))
        ));
        assert!(matches!(
            t.classify_right_down_at(t0 + Duration::from_millis(200), 10, 5),
            Msg::MouseRightClick { .. }
        ));
    }

    #[test]
    fn left_drag_becomes_a_drag_message() {
        let mut t = Translator::default();
        let ev = Event::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Drag(MouseButton::Left),
            column: 7,
            row: 3,
            modifiers: KeyModifiers::NONE,
        });
        assert!(matches!(
            t.translate(ev, 1, 1),
            Some(Msg::MouseDrag { col: 7, row: 3 })
        ));
    }

    #[test]
    fn moved_while_left_button_is_down_becomes_a_drag_message() {
        let mut t = Translator::default();
        let moved = |column, row| {
            Event::Mouse(crossterm::event::MouseEvent {
                kind: MouseEventKind::Moved,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            })
        };
        assert!(matches!(
            t.translate(moved(7, 3), 1, 1),
            Some(Msg::MouseMove { col: 7, row: 3 })
        ));

        assert!(matches!(
            t.translate(
                Event::Mouse(crossterm::event::MouseEvent {
                    kind: MouseEventKind::Down(MouseButton::Left),
                    column: 7,
                    row: 3,
                    modifiers: KeyModifiers::NONE,
                }),
                1,
                1
            ),
            Some(Msg::MouseClick { .. })
        ));
        assert!(matches!(
            t.translate(moved(8, 4), 1, 1),
            Some(Msg::MouseDrag { col: 8, row: 4 })
        ));
        assert!(matches!(
            t.translate(
                Event::Mouse(crossterm::event::MouseEvent {
                    kind: MouseEventKind::Up(MouseButton::Left),
                    column: 8,
                    row: 4,
                    modifiers: KeyModifiers::NONE,
                }),
                1,
                1
            ),
            Some(Msg::MouseLeftUp)
        ));
        assert!(matches!(
            t.translate(moved(9, 5), 1, 1),
            Some(Msg::MouseMove { col: 9, row: 5 })
        ));
    }

    #[test]
    fn ctrl_wheel_is_flagged_for_text_zoom() {
        let mut t = Translator::default();
        let ev = Event::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::ScrollUp,
            column: 4,
            row: 9,
            modifiers: KeyModifiers::CONTROL,
        });
        assert!(matches!(
            t.translate(ev, 1, 1),
            Some(Msg::MouseScroll { ctrl: true, .. })
        ));

        assert!(
            t.translate(
                key(
                    KeyCode::Modifier(ModifierKeyCode::LeftControl),
                    KeyModifiers::CONTROL,
                    KeyEventKind::Press,
                ),
                1,
                1,
            )
            .is_none()
        );
        let ev = Event::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 4,
            row: 9,
            modifiers: KeyModifiers::NONE,
        });
        assert!(matches!(
            t.translate(ev, 1, 1),
            Some(Msg::MouseScroll { ctrl: true, .. })
        ));
    }

    #[test]
    fn held_cmd_key_flags_the_next_click_as_a_toggle() {
        let mut t = Translator::default();
        assert!(
            t.translate(
                key(
                    KeyCode::Modifier(ModifierKeyCode::LeftSuper),
                    KeyModifiers::SUPER,
                    KeyEventKind::Press,
                ),
                1,
                1,
            )
            .is_none()
        );
        let down = Event::Mouse(crossterm::event::MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 3,
            row: 4,
            modifiers: KeyModifiers::NONE,
        });
        assert!(matches!(
            t.translate(down.clone(), 1, 1),
            Some(Msg::MouseClick {
                col: 3,
                row: 4,
                multi: true
            })
        ));
        assert!(
            t.translate(
                key(
                    KeyCode::Modifier(ModifierKeyCode::LeftSuper),
                    KeyModifiers::SUPER,
                    KeyEventKind::Release,
                ),
                1,
                1,
            )
            .is_none()
        );
        assert!(matches!(
            t.translate(down, 1, 1),
            Some(Msg::MouseClick {
                col: 3,
                row: 4,
                multi: false
            })
        ));
    }

    #[test]
    fn right_double_clicks_use_the_zoomed_virtual_grid() {
        let mut t = Translator::default();
        let down = |column, row| {
            Event::Mouse(crossterm::event::MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Right),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            })
        };
        assert!(matches!(
            t.translate(down(9, 5), 2, 2),
            Some(Msg::MouseRightClick { col: 4, row: 2 })
        ));
        assert!(matches!(
            t.translate(down(8, 4), 2, 2),
            Some(Msg::MouseRightDoubleClick { col: 4, row: 2 })
        ));
    }
}
