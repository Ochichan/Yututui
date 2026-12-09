use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use crate::remote::proto::{RemoteCommand, ToggleState};

use super::state::{ConnStatus, DeckState, LowerDrawer};
use super::ui::{DeckHitMap, DeckHitTarget};

#[derive(Debug, Clone, PartialEq)]
pub enum DeckAction {
    None,
    Quit,
    Command(RemoteCommand),
    StartDaemon { resume: bool },
    Reconnect,
    ArtDisabled,
    Redraw,
}

pub fn handle_event(event: Event, state: &mut DeckState, hits: &DeckHitMap) -> DeckAction {
    match event {
        Event::Key(key) => handle_key(key, state, hits),
        Event::Mouse(mouse) => handle_mouse(mouse, state, hits),
        Event::Resize(_, _) => DeckAction::Redraw,
        Event::FocusGained => {
            state.focused = true;
            DeckAction::Redraw
        }
        Event::FocusLost => {
            state.focused = false;
            DeckAction::None
        }
        Event::Paste(_) => DeckAction::None,
    }
}

fn is_repeatable_key(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::Char('+' | '=' | '-' | '[' | ']' | 'h' | 'l' | 'j' | 'k')
            | KeyCode::Up
            | KeyCode::Down
    )
}

fn handle_key(key: KeyEvent, state: &mut DeckState, hits: &DeckHitMap) -> DeckAction {
    match key.kind {
        KeyEventKind::Release => return DeckAction::None,
        KeyEventKind::Repeat if !is_repeatable_key(key.code) => return DeckAction::None,
        KeyEventKind::Press | KeyEventKind::Repeat => {}
    }

    if key.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(key.code, KeyCode::Char('c' | 'q' | 'C' | 'Q'))
    {
        return DeckAction::Quit;
    }

    let up_next_visible = state.drawer == LowerDrawer::UpNext && hits.drawer_rect.is_some();

    match key.code {
        KeyCode::Char('q' | 'Q') | KeyCode::Esc => DeckAction::Quit,
        KeyCode::Char('s') if matches!(state.conn, ConnStatus::Offline { .. }) => {
            DeckAction::StartDaemon { resume: false }
        }
        KeyCode::Char('r') if matches!(state.conn, ConnStatus::Offline { .. }) => {
            DeckAction::StartDaemon { resume: true }
        }
        KeyCode::Char('r') if !state.is_online() => DeckAction::Reconnect,
        KeyCode::Char(' ' | 'p') => DeckAction::Command(RemoteCommand::TogglePause),
        KeyCode::Char('n' | '>') | KeyCode::Right => DeckAction::Command(RemoteCommand::Next),
        KeyCode::Char('b' | '<') | KeyCode::Left => DeckAction::Command(RemoteCommand::Prev),
        KeyCode::Char('[' | 'h') => DeckAction::Command(RemoteCommand::SeekBack),
        KeyCode::Char(']' | 'l') => DeckAction::Command(RemoteCommand::SeekForward),
        KeyCode::Char('+' | '=') => DeckAction::Command(RemoteCommand::VolumeUp),
        KeyCode::Char('-') => DeckAction::Command(RemoteCommand::VolumeDown),
        KeyCode::Char('z') => DeckAction::Command(RemoteCommand::ToggleShuffle),
        KeyCode::Char('R') => DeckAction::Command(RemoteCommand::CycleRepeat),
        KeyCode::Char('a') => DeckAction::Command(RemoteCommand::Streaming {
            state: ToggleState::Toggle,
        }),
        KeyCode::Char('v') => {
            state.show_visualizer = !state.show_visualizer;
            DeckAction::Redraw
        }
        KeyCode::Char('c') => {
            if !state.art_allowed {
                return DeckAction::ArtDisabled;
            }
            state.show_art = !state.show_art;
            DeckAction::Redraw
        }
        KeyCode::Tab => {
            state.drawer = state.drawer.next();
            DeckAction::Redraw
        }
        KeyCode::Char('j') | KeyCode::Down if up_next_visible => {
            state.move_up_next(1);
            DeckAction::Redraw
        }
        KeyCode::Char('k') | KeyCode::Up if up_next_visible => {
            state.move_up_next(-1);
            DeckAction::Redraw
        }
        KeyCode::Enter if up_next_visible => {
            if let Some((position, rev)) = state.selected_up_next_queue_index() {
                DeckAction::Command(RemoteCommand::QueuePlayIfRevision {
                    position,
                    expected_rev: rev,
                })
            } else {
                DeckAction::None
            }
        }
        _ => DeckAction::None,
    }
}

fn handle_mouse(mouse: MouseEvent, state: &mut DeckState, hits: &DeckHitMap) -> DeckAction {
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            let Some(region) = hits.hit_test(mouse.column, mouse.row) else {
                return DeckAction::None;
            };
            match region.target {
                DeckHitTarget::Prev => DeckAction::Command(RemoteCommand::Prev),
                DeckHitTarget::PlayPause => DeckAction::Command(RemoteCommand::TogglePause),
                DeckHitTarget::Next => DeckAction::Command(RemoteCommand::Next),
                DeckHitTarget::VolumeDown => DeckAction::Command(RemoteCommand::VolumeDown),
                DeckHitTarget::VolumeUp => DeckAction::Command(RemoteCommand::VolumeUp),
                DeckHitTarget::Shuffle => DeckAction::Command(RemoteCommand::ToggleShuffle),
                DeckHitTarget::Repeat => DeckAction::Command(RemoteCommand::CycleRepeat),
                DeckHitTarget::Streaming => DeckAction::Command(RemoteCommand::Streaming {
                    state: ToggleState::Toggle,
                }),
                DeckHitTarget::DrawerToggle => {
                    state.drawer = state.drawer.next();
                    DeckAction::Redraw
                }
                DeckHitTarget::QueueItem { queue_index, rev } => {
                    DeckAction::Command(RemoteCommand::QueuePlayIfRevision {
                        position: queue_index,
                        expected_rev: rev,
                    })
                }
                DeckHitTarget::SeekBar => {
                    let Some(duration_ms) = state.duration_ms().filter(|&d| d > 0) else {
                        return DeckAction::None;
                    };
                    let width = region.rect.width.max(1);
                    let rel = mouse.column.saturating_sub(region.rect.x).min(width - 1);
                    let ratio = f64::from(rel) / f64::from(width.saturating_sub(1).max(1));
                    let target_ms = (duration_ms as f64 * ratio).round() as u64;
                    DeckAction::Command(RemoteCommand::SeekTo { ms: target_ms })
                }
                DeckHitTarget::StartDaemon => DeckAction::StartDaemon { resume: false },
                DeckHitTarget::ResumeDaemon => DeckAction::StartDaemon { resume: true },
                DeckHitTarget::Quit => DeckAction::Quit,
            }
        }
        MouseEventKind::ScrollUp => {
            if let Some(drawer) = hits.drawer_rect
                && state.drawer == LowerDrawer::UpNext
                && mouse.column >= drawer.left()
                && mouse.column < drawer.right()
                && mouse.row >= drawer.top()
                && mouse.row < drawer.bottom()
            {
                state.move_up_next(-1);
                return DeckAction::Redraw;
            }
            DeckAction::Command(RemoteCommand::VolumeUp)
        }
        MouseEventKind::ScrollDown => {
            if let Some(drawer) = hits.drawer_rect
                && state.drawer == LowerDrawer::UpNext
                && mouse.column >= drawer.left()
                && mouse.column < drawer.right()
                && mouse.row >= drawer.top()
                && mouse.row < drawer.bottom()
            {
                state.move_up_next(1);
                return DeckAction::Redraw;
            }
            DeckAction::Command(RemoteCommand::VolumeDown)
        }
        _ => DeckAction::None,
    }
}
