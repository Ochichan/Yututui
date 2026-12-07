use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

use crate::app::App;
use crate::theme::ThemeRole as R;

use super::asset::{MascotAsset, MascotStyle};

pub fn render(
    frame: &mut Frame,
    app: &App,
    area: Rect,
    asset: &'static MascotAsset,
) -> Option<Rect> {
    let asset = if app.retro_mode() {
        asset.fallback.unwrap_or(asset)
    } else {
        asset
    };

    if asset.frames.is_empty() || area.width < asset.width || area.height < asset.height {
        return None;
    }

    let rect = Rect {
        x: area.x + area.width.saturating_sub(asset.width) / 2,
        y: area.y + area.height.saturating_sub(asset.height) / 2,
        width: asset.width,
        height: asset.height,
    };
    // Rows are written straight into the buffer (no widget clipping), so refuse any rect
    // that hangs off the frame instead of indexing outside it.
    if rect.intersection(frame.area()) != rect {
        return None;
    }
    let frame_data = &asset.frames[current_frame_index(app, asset)];
    let base = resolve_style(app, frame_data.style);
    // Paint only each row's inked span: the margin cells stay untouched so a mascot placed
    // beside text never erases it. Interior blanks still paint, clearing whatever sits
    // under the art's body. Only ASCII spaces count as margin so byte and cell offsets agree;
    // column == char index is guaranteed by the single-width-glyph asset test.
    let buf = frame.buffer_mut();
    let has_regions = !asset.regions.is_empty();
    for (y, line) in frame_data.lines.iter().enumerate() {
        let trimmed = line.trim_end_matches(' ');
        let inked = trimmed.trim_start_matches(' ');
        if inked.is_empty() {
            continue;
        }
        let lead = (trimmed.len() - inked.len()) as u16;
        let row_y = rect.y + y as u16;
        let max_cols = usize::from(asset.width - lead);
        if !has_regions {
            buf.set_stringn(rect.x + lead, row_y, inked, max_cols, base);
            continue;
        }
        for (x, ch) in inked.chars().take(max_cols).enumerate() {
            let ax = lead + x as u16;
            let style = asset
                .regions
                .iter()
                .find(|region| region.contains(ax, y as u16))
                .map_or(base, |region| {
                    let s = resolve_style(app, region.style);
                    if region.bold {
                        s.add_modifier(Modifier::BOLD)
                    } else {
                        s
                    }
                });
            if let Some(cell) = buf.cell_mut((rect.x + ax, row_y)) {
                cell.set_char(ch);
                cell.set_style(style);
            }
        }
    }
    Some(rect)
}

fn resolve_style(app: &App, style: MascotStyle) -> Style {
    match style {
        MascotStyle::Theme(role) => app.theme.style(role),
        MascotStyle::Accent => app.theme.style(R::Accent),
        MascotStyle::Muted => app.theme.style(R::TextMuted),
        MascotStyle::Thinking => app.theme.style(R::AiThinking),
        MascotStyle::Error => app.theme.style(R::AiError),
    }
}

pub fn current_frame_index(app: &App, asset: &MascotAsset) -> usize {
    frame_index_for_tick(app.anim_frame(), app.animation_tick_fps(), asset)
}

pub fn frame_index_for_tick(anim_frame: u64, tick_fps: u16, asset: &MascotAsset) -> usize {
    if asset.frames.is_empty() {
        return 0;
    }

    let total_hold: u64 = asset
        .frames
        .iter()
        .map(|frame| u64::from(frame.hold.max(1)))
        .sum();
    if total_hold == 0 {
        return 0;
    }

    let tick_fps = u64::from(tick_fps.max(1));
    let asset_fps = u64::from(asset.fps.max(1));
    let mut t = anim_frame.saturating_mul(asset_fps) / tick_fps;
    if asset.looped {
        t %= total_hold;
    } else {
        t = t.min(total_hold.saturating_sub(1));
    }

    for (idx, frame) in asset.frames.iter().enumerate() {
        let hold = u64::from(frame.hold.max(1));
        if t < hold {
            return idx;
        }
        t = t.saturating_sub(hold);
    }
    asset.frames.len().saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::app::App;
    use crate::ui::mascot::asset::MascotFrame;

    static TEST_FRAMES: [MascotFrame; 3] = [
        MascotFrame {
            hold: 1,
            lines: &["."],
            style: MascotStyle::Accent,
        },
        MascotFrame {
            hold: 2,
            lines: &["+"],
            style: MascotStyle::Accent,
        },
        MascotFrame {
            hold: 1,
            lines: &["#"],
            style: MascotStyle::Accent,
        },
    ];

    static ONCE: MascotAsset = MascotAsset {
        name: "test_once",
        width: 1,
        height: 1,
        fps: 3,
        looped: false,
        frames: &TEST_FRAMES,
        fallback: None,
        regions: &[],
    };

    #[test]
    fn frame_index_respects_looped_false() {
        assert_eq!(frame_index_for_tick(99, 3, &ONCE), 2);
    }

    #[test]
    fn regions_render_with_their_own_colors() {
        use crate::ui::mascot::generated::cat_laptop::CAT_LAPTOP_IDLE;

        let mut app = App::new(100);
        let backend = TestBackend::new(30, 20);
        let mut terminal = Terminal::new(backend).unwrap();
        let area = Rect {
            x: 0,
            y: 0,
            width: 30,
            height: 20,
        };
        terminal
            .draw(|frame| {
                assert!(render(frame, &app, area, &CAT_LAPTOP_IDLE).is_some());
            })
            .unwrap();

        // The asset centers in the 30x20 area: origin (3, 2). A cell inside the cat-head
        // region (asset 15,4 -> buffer 18,6) must differ in style from one inside the
        // laptop region (asset 10,9 -> buffer 13,11) — proof the span splitting works.
        let buffer = terminal.backend().buffer();
        let cat = buffer[(18u16, 6u16)].style();
        let laptop = buffer[(13u16, 11u16)].style();
        assert_ne!(cat, laptop, "region colors should differ");
        app.dirty = false;
    }
}
