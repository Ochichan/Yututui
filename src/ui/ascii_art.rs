//! Retro-mode ASCII-art renderer; avoids half-block truecolor cells flattened by the retro scrubber.

use std::cell::RefCell;
use std::collections::HashMap;

use image::DynamicImage;
use image::imageops::FilterType;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Color;

const RAMP: &[u8] = b" .:-=+*#%@";

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    AlbumArt,
    AboutIcon,
}

struct Cached {
    id: String,
    width: u16,
    height: u16,
    cells: Vec<(char, Color)>,
}

thread_local! {
    static CACHE: RefCell<HashMap<Slot, Cached>> = RefCell::new(HashMap::new());
}

pub fn render_image(frame: &mut Frame, slot: Slot, id: &str, img: &DynamicImage, rect: Rect) {
    render_cached(frame, slot, id, rect, || {
        Some(build(img, rect.width, rect.height))
    });
}

pub fn render_png(frame: &mut Frame, slot: Slot, id: &str, png: &[u8], rect: Rect) {
    render_cached(frame, slot, id, rect, || {
        image::load_from_memory(png)
            .ok()
            .map(|img| build(&img, rect.width, rect.height))
    });
}

fn render_cached(
    frame: &mut Frame,
    slot: Slot,
    id: &str,
    rect: Rect,
    source: impl FnOnce() -> Option<Vec<(char, Color)>>,
) {
    if rect.width == 0 || rect.height == 0 {
        return;
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        let stale = cache
            .get(&slot)
            .is_none_or(|c| c.id != id || c.width != rect.width || c.height != rect.height);
        if stale {
            let Some(cells) = source() else {
                return;
            };
            cache.insert(
                slot,
                Cached {
                    id: id.to_owned(),
                    width: rect.width,
                    height: rect.height,
                    cells,
                },
            );
        }
        let cells = &cache.get(&slot).expect("inserted above").cells;
        let buf = frame.buffer_mut();
        for y in 0..rect.height {
            for x in 0..rect.width {
                let (ch, color) = cells[usize::from(y) * usize::from(rect.width) + usize::from(x)];
                if ch == ' ' {
                    continue;
                }
                if let Some(cell) = buf.cell_mut((rect.x + x, rect.y + y)) {
                    cell.set_char(ch).set_fg(color);
                }
            }
        }
    });
}

fn build(img: &DynamicImage, w: u16, h: u16) -> Vec<(char, Color)> {
    let rgba = img
        .resize_exact(u32::from(w), u32::from(h), FilterType::Triangle)
        .to_rgba8();
    let lumas: Vec<f32> = rgba
        .pixels()
        .map(|p| {
            let a = f32::from(p[3]) / 255.0;
            (0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])) / 255.0
                * a
        })
        .collect();
    let mut sorted = lumas.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let lo = sorted[sorted.len() * 5 / 100];
    let hi = sorted[(sorted.len() * 95 / 100).min(sorted.len() - 1)];
    let span = (hi - lo).max(0.05);

    rgba.pixels()
        .zip(&lumas)
        .map(|(p, &luma)| {
            let t = ((luma - lo) / span).clamp(0.0, 1.0);
            let idx = (t * (RAMP.len() - 1) as f32).round() as usize;
            (
                RAMP[idx.min(RAMP.len() - 1)] as char,
                ansi_color(p[0], p[1], p[2], t),
            )
        })
        .collect()
}

/// Maps a sample to the nearest ANSI-16 hue; never returns `Color::Black` so glyphs stay visible.
fn ansi_color(r: u8, g: u8, b: u8, luma: f32) -> Color {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    if max.saturating_sub(min) < 32 || max == 0 {
        return if luma > 0.8 {
            Color::White
        } else if luma > 0.4 {
            Color::Gray
        } else {
            Color::DarkGray
        };
    }
    let scale = 255.0 / f32::from(max);
    let (rs, gs, bs) = (
        f32::from(r) * scale,
        f32::from(g) * scale,
        f32::from(b) * scale,
    );
    const HUES: [((f32, f32, f32), Color, Color); 6] = [
        ((255.0, 85.0, 85.0), Color::Red, Color::LightRed),
        ((85.0, 255.0, 85.0), Color::Green, Color::LightGreen),
        ((255.0, 255.0, 85.0), Color::Yellow, Color::LightYellow),
        ((85.0, 85.0, 255.0), Color::Blue, Color::LightBlue),
        ((255.0, 85.0, 255.0), Color::Magenta, Color::LightMagenta),
        ((85.0, 255.0, 255.0), Color::Cyan, Color::LightCyan),
    ];
    let dist = |x: (f32, f32, f32)| (rs - x.0).powi(2) + (gs - x.1).powi(2) + (bs - x.2).powi(2);
    let mut best = (
        dist((255.0, 255.0, 255.0)),
        if luma > 0.6 {
            Color::White
        } else {
            Color::Gray
        },
    );
    for &(ref_pt, normal, bright) in &HUES {
        let d = dist(ref_pt);
        if d < best.0 {
            best = (d, if luma > 0.55 { bright } else { normal });
        }
    }
    best.1
}
