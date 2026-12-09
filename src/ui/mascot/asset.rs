use crate::theme::ThemeRole;

pub struct MascotAsset {
    pub name: &'static str,
    pub width: u16,
    pub height: u16,
    pub fps: u16,
    pub looped: bool,
    pub frames: &'static [MascotFrame],
    pub fallback: Option<&'static MascotAsset>,
    /// Rectangular color overlays in asset-local coords; first hit wins, unmatched cells use base style.
    pub regions: &'static [MascotRegion],
}

pub struct MascotRegion {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub style: MascotStyle,
    pub bold: bool,
}

impl MascotRegion {
    pub fn contains(&self, x: u16, y: u16) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

pub struct MascotFrame {
    pub hold: u16,
    pub lines: &'static [&'static str],
    pub style: MascotStyle,
}

#[derive(Clone, Copy)]
pub enum MascotStyle {
    Theme(ThemeRole),
    Accent,
    Muted,
    Thinking,
    Error,
}
