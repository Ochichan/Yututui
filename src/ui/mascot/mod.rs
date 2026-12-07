pub mod asset;
pub mod generated;
pub mod render;

use ratatui::Frame;
use ratatui::layout::Rect;

use crate::app::App;

/// Draw the DJ Gem start-screen mascot inside `bounds` (the strip from the reserved top band
/// down to the transcript's bottom edge, full view width). The left `TEXT_W` columns stay
/// clear for the onboarding text; the largest Momoring size that fits the rest is used, so
/// the mascot never spills over the input box or the docked player.
pub fn render_dj_gem(frame: &mut Frame, app: &App, bounds: Rect) {
    // Widest onboarding headline (JA/EN, 55 cells) plus the transcript's 2-cell left pad.
    const TEXT_W: u16 = 57;

    let max_w = bounds.width.saturating_sub(TEXT_W);
    let max_h = bounds.height;
    let asset = if app.ai.thinking {
        &generated::dj_gem::DJ_GEM_THINKING
    } else {
        let Some((idle, working)) = generated::momoring::LADDER
            .iter()
            .find(|(idle, _)| idle.width <= max_w && idle.height <= max_h)
        else {
            return;
        };
        if app.ai_mascot_active() {
            *working
        } else {
            *idle
        }
    };
    if asset.width > max_w || asset.height > max_h {
        return;
    }

    let free_w = bounds.width - asset.width;
    let area = Rect {
        x: bounds.x + (free_w * 3 / 4).max(TEXT_W),
        y: bounds.y,
        width: asset.width,
        height: asset.height,
    };
    render::render(frame, app, area, asset);
}

#[cfg(test)]
mod tests {
    use unicode_width::UnicodeWidthChar;

    use super::generated;

    #[test]
    fn asset_glyphs_are_single_width() {
        for asset in generated::all_assets() {
            for frame in asset.frames {
                for line in frame.lines {
                    for ch in line.chars() {
                        assert_eq!(
                            UnicodeWidthChar::width(ch),
                            Some(1),
                            "{} {ch:?}",
                            asset.name
                        );
                    }
                }
            }
        }
    }
}
