use ratatui::layout::Rect;

/// Decided per frame from the rendered grid because text zoom rescales it without a resize event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiTier {
    #[default]
    Full,
    Mini,
}

/// Minimum height for bordered chrome, fixed input/dock/footer rows, and one content row.
pub const MINI_MIN_H: u16 = 14;
/// Minimum width for the tight transport strip (up to 28 cells with Korean label) plus borders.
pub const MINI_MIN_W: u16 = 32;

pub fn tier(area: Rect) -> UiTier {
    if area.height < MINI_MIN_H || area.width < MINI_MIN_W {
        UiTier::Mini
    } else {
        UiTier::Full
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(w: u16, h: u16) -> Rect {
        Rect {
            x: 0,
            y: 0,
            width: w,
            height: h,
        }
    }

    #[test]
    fn tier_thresholds_are_pinned() {
        assert_eq!(tier(size(32, 14)), UiTier::Full);
        assert_eq!(tier(size(31, 14)), UiTier::Mini);
        assert_eq!(tier(size(32, 13)), UiTier::Mini);
        assert_eq!(tier(size(80, 24)), UiTier::Full);
        assert_eq!(tier(size(28, 8)), UiTier::Mini);
    }
}
