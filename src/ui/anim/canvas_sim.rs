use std::cell::RefCell;
use std::sync::OnceLock;

use ratatui::layout::Rect;
use ratatui::style::Color;

use super::canvas::{CanvasWriter, reset_scratch_vec, resize_scratch_vec_preserving};
use super::{ease_out_cubic, hash32, lerp_color};
use crate::app::App;
use crate::theme::ThemeRole as R;

const FIREWORK_PALETTE: [R; 5] = [R::Accent, R::AccentAlt, R::Success, R::Warning, R::Error];
const FIREWORK_PARTICLE_COUNT: usize = 24;

#[derive(Clone, Copy, Debug, Default)]
struct FireworkParticle {
    burn_roll: u64,
    angle_cos: f64,
    angle_sin: f64,
}

impl FireworkParticle {
    fn new(seed: u32, particle: u64) -> Self {
        let burn_roll = u64::from(hash32(particle * 53 + u64::from(seed))) % 100;
        let jitter = f64::from(hash32(particle * 31 + u64::from(seed)) % 100) / 700.0;
        let angle =
            (particle as f64 / FIREWORK_PARTICLE_COUNT as f64 + jitter) * std::f64::consts::TAU;
        // Keep separate cos/sin calls; `sin_cos` can differ by 1 ULP across targets.
        let angle_cos = angle.cos();
        let angle_sin = angle.sin();
        Self {
            burn_roll,
            angle_cos,
            angle_sin,
        }
    }
}

#[derive(Default)]
struct FireworkLauncherCache {
    valid: bool,
    seed: u32,
    particles: [FireworkParticle; FIREWORK_PARTICLE_COUNT],
}

#[derive(Default)]
struct FireworkScratch {
    launchers: [FireworkLauncherCache; 2],
}

thread_local! {
    // Boxed lazily to keep both particle tables out of every thread's static TLS block.
    static FIREWORK_SCRATCH: RefCell<Option<Box<FireworkScratch>>> = const { RefCell::new(None) };
}

pub(super) fn fireworks(canvas: &mut CanvasWriter<'_>, app: &App, zone: Rect, f: u64) {
    let w = i64::from(zone.width);
    let h = i64::from(zone.height);
    if w < 16 || h < 6 {
        return;
    }
    let retro = app.retro_mode();
    let period = 130u64;
    FIREWORK_SCRATCH.with(|slot| {
        let mut slot = slot.borrow_mut();
        let scratch = slot.get_or_insert_with(|| Box::new(FireworkScratch::default()));
        for launcher in 0..2u64 {
            let lf = f + launcher * (period / 2);
            let cycle = lf / period;
            let t = (lf % period) as i64;
            let seed = hash32(cycle.wrapping_mul(97) + launcher * 41);
            let launch_x = 2 + i64::from(seed % (zone.width.saturating_sub(4)).max(1) as u32);
            let apex_y = 1 + i64::from(hash32(u64::from(seed) + 11) % ((h / 3).max(1) as u32));
            let climb = (h - apex_y).max(1);
            let color = app
                .theme
                .color(FIREWORK_PALETTE[(seed as usize / 7) % FIREWORK_PALETTE.len()]);

            if t < climb {
                let y = h - 1 - t;
                let x = launch_x + ((t / 5) % 2) - ((t / 7) % 2);
                for k in 0..3i64 {
                    let yy = y + k;
                    if yy >= h || x < 0 || x >= w {
                        continue;
                    }
                    let (g, c) = match k {
                        0 => {
                            if retro {
                                ('^', Color::Rgb(255, 255, 220))
                            } else {
                                ('▲', Color::Rgb(255, 255, 220))
                            }
                        }
                        1 => ('|', color),
                        _ => ('.', app.theme.color(R::TextSubtle)),
                    };
                    canvas.put_fg(
                        (i64::from(zone.left()) + x) as u16,
                        (i64::from(zone.top()) + yy) as u16,
                        g,
                        c,
                    );
                }
                continue;
            }

            let bt = (t - climb) as f64 / (period as f64 - climb as f64);
            let spread = ease_out_cubic(bt);
            let radius = 2.0 + spread * (w.min(h * 2) as f64 * 0.28);
            let cache = &mut scratch.launchers[launcher as usize];
            if !cache.valid || cache.seed != seed {
                cache.valid = true;
                cache.seed = seed;
                for (particle, descriptor) in cache.particles.iter_mut().enumerate() {
                    *descriptor = FireworkParticle::new(seed, particle as u64);
                }
            }
            for descriptor in &cache.particles {
                if bt > 0.5 && descriptor.burn_roll < ((bt - 0.5) * 220.0) as u64 {
                    continue;
                }
                let droop = spread * spread * 2.5;
                let x = launch_x as f64 + descriptor.angle_cos * radius;
                let y = apex_y as f64 + descriptor.angle_sin * radius * 0.45 + droop;
                if x < 0.0 || x >= w as f64 || y < 0.0 || y >= h as f64 {
                    continue;
                }
                let (glyph, bright) = if bt < 0.25 {
                    (if retro { '*' } else { '✦' }, 1.0)
                } else if bt < 0.6 {
                    ('*', 0.75)
                } else {
                    ('.', 0.4)
                };
                let c = lerp_color(
                    app.theme.color(R::TextSubtle),
                    color,
                    bright * (1.0 - bt * 0.5),
                );
                canvas.put_fg(
                    (i64::from(zone.left()) + x as i64) as u16,
                    (i64::from(zone.top()) + y as i64) as u16,
                    glyph,
                    c,
                );
            }
        }
    });
}

#[derive(Default)]
struct LifeScratch {
    width: u16,
    height: u16,
    age: Vec<u8>,
    next: Vec<u8>,
    last_step: u64,
    epoch: u64,
}

thread_local! {
    static LIFE_SCRATCH: RefCell<LifeScratch> = RefCell::new(LifeScratch::default());
}

const LIFE_STEP_FRAMES: u64 = 4;

pub(super) fn life(canvas: &mut CanvasWriter<'_>, app: &App, zone: Rect, f: u64) {
    let w = usize::from(zone.width);
    let h = usize::from(zone.height);
    if w < 8 || h < 6 {
        return;
    }
    let young = app.theme.color(R::Accent);
    let old = app.theme.color(R::GaugeFilled);
    let age_colors = [young, lerp_color(young, old, 0.5), old];
    let glyphs: [char; 3] = if app.retro_mode() {
        ['#', 'x', '.']
    } else {
        ['▓', '▒', '░']
    };

    LIFE_SCRATCH.with(|scratch| {
        let mut scratch = scratch.borrow_mut();
        let s = &mut *scratch;
        let cells = w * h;
        let geometry_changed = s.width != zone.width || s.height != zone.height;
        if geometry_changed || f < s.last_step {
            s.width = zone.width;
            s.height = zone.height;
            if geometry_changed {
                reset_scratch_vec(&mut s.age, cells);
                reset_scratch_vec(&mut s.next, cells);
            }
            s.age.resize(cells, 0);
            s.age.fill(0);
            s.next.resize(cells, 0);
            s.next.fill(0);
            s.epoch = s.epoch.wrapping_add(1);
            s.last_step = f;
            let epoch = s.epoch;
            seed_life(&mut s.age, w, h, epoch);
        }

        let mut steps = ((f - s.last_step) / LIFE_STEP_FRAMES).min(3);
        if steps > 0 {
            s.last_step = f;
        }
        while steps > 0 {
            steps -= 1;
            let LifeScratch { age, next, .. } = &mut *s;
            let mut alive = 0usize;
            for y in 0..h {
                let prev_y = if y == 0 { h - 1 } else { y - 1 } * w;
                let row_y = y * w;
                let next_y = if y + 1 == h { 0 } else { y + 1 } * w;
                let prev_row = &age[prev_y..prev_y + w];
                let curr_row = &age[row_y..row_y + w];
                let next_row = &age[next_y..next_y + w];
                let out_row = &mut next[row_y..row_y + w];

                let step_edge = |x: usize, prev_x: usize, next_x: usize| -> (u8, usize) {
                    let n = u8::from(prev_row[prev_x] > 0)
                        + u8::from(prev_row[x] > 0)
                        + u8::from(prev_row[next_x] > 0)
                        + u8::from(curr_row[prev_x] > 0)
                        + u8::from(curr_row[next_x] > 0)
                        + u8::from(next_row[prev_x] > 0)
                        + u8::from(next_row[x] > 0)
                        + u8::from(next_row[next_x] > 0);
                    let cur = curr_row[x];
                    if n == 3 || (cur > 0 && n == 2) {
                        (cur.saturating_add(1).max(1), 1)
                    } else {
                        (0, 0)
                    }
                };

                let (v0, a0) = step_edge(0, w - 1, if w > 1 { 1 } else { 0 });
                out_row[0] = v0;
                alive += a0;

                if w > 2 {
                    for (((p, c), b), out) in prev_row
                        .windows(3)
                        .zip(curr_row.windows(3))
                        .zip(next_row.windows(3))
                        .zip(&mut out_row[1..w - 1])
                    {
                        let n = u8::from(p[0] > 0)
                            + u8::from(p[1] > 0)
                            + u8::from(p[2] > 0)
                            + u8::from(c[0] > 0)
                            + u8::from(c[2] > 0)
                            + u8::from(b[0] > 0)
                            + u8::from(b[1] > 0)
                            + u8::from(b[2] > 0);
                        let cur = c[1];
                        let lives = n == 3 || (cur > 0 && n == 2);
                        *out = if lives {
                            alive += 1;
                            cur.saturating_add(1).max(1)
                        } else {
                            0
                        };
                    }
                }

                if w > 1 {
                    let (vl, al) = step_edge(w - 1, w - 2, 0);
                    out_row[w - 1] = vl;
                    alive += al;
                }
            }
            std::mem::swap(age, next);
            if alive * 50 < cells {
                s.epoch = s.epoch.wrapping_add(1);
                let epoch = s.epoch;
                s.age.fill(0);
                seed_life(&mut s.age, w, h, epoch);
            }
        }

        for y in 0..h {
            let abs_y = zone.top() + y as u16;
            let row_off = y * w;
            let (spans, span_count) = canvas.visible_spans(zone, abs_y);
            for span in &spans[..span_count] {
                let row_cells = canvas.visible_row_slice_mut(abs_y, *span);
                let x_start = usize::from(span.start - zone.left());
                for (dx, cell) in row_cells.iter_mut().enumerate() {
                    let a = s.age[row_off + x_start + dx];
                    if a == 0 {
                        continue;
                    }
                    let (g, color) = match a {
                        1..=2 => (glyphs[0], age_colors[0]),
                        3..=8 => (glyphs[1], age_colors[1]),
                        _ => (glyphs[2], age_colors[2]),
                    };
                    cell.set_char(g);
                    cell.fg = color;
                }
            }
        }
    });
}

fn seed_life(age: &mut [u8], w: usize, h: usize, epoch: u64) {
    for y in 0..h {
        for x in 0..w {
            if hash32(((y * w + x) as u64) ^ epoch.wrapping_mul(0x9E37)) % 100 < 28 {
                age[y * w + x] = 1;
            }
        }
    }
    const GLIDER: [(usize, usize); 5] = [(1, 0), (2, 1), (0, 2), (1, 2), (2, 2)];
    for g in 0..(w / 40 + 1) {
        let ox = (hash32(epoch + g as u64 * 7) as usize) % w.saturating_sub(4).max(1);
        let oy = (hash32(epoch + g as u64 * 13 + 3) as usize) % h.saturating_sub(4).max(1);
        for (dx, dy) in GLIDER {
            age[(oy + dy) * w + (ox + dx)] = 1;
        }
    }
}

/// Packed cells: `(palette_index << 4) | (glyph_index + 1)`, `0` = empty.
#[derive(Default)]
struct PipesScratch {
    width: u16,
    height: u16,
    cells: Vec<u8>,
    /// `(x, y, dir)` with dir `0=up, 1=right, 2=down, 3=left`.
    heads: Vec<(u16, u16, u8)>,
    filled: usize,
    last_f: u64,
    epoch: u64,
}

thread_local! {
    static PIPES_SCRATCH: RefCell<PipesScratch> = RefCell::new(PipesScratch::default());
}

const PIPE_GLYPHS: [char; 6] = ['│', '─', '┌', '┐', '└', '┘'];
const PIPE_GLYPHS_RETRO: [char; 6] = ['|', '-', '+', '+', '+', '+'];
const PIPE_PALETTE: [R; 5] = [R::Accent, R::AccentAlt, R::Success, R::Warning, R::Error];

pub(super) fn pipes(canvas: &mut CanvasWriter<'_>, app: &App, zone: Rect, f: u64) {
    let w = usize::from(zone.width);
    let h = usize::from(zone.height);
    if w < 10 || h < 5 {
        return;
    }
    let retro = app.retro_mode();
    let glyphs = if retro {
        &PIPE_GLYPHS_RETRO
    } else {
        &PIPE_GLYPHS
    };
    let colors = PIPE_PALETTE.map(|role| app.theme.color(role));

    PIPES_SCRATCH.with(|scratch| {
        let mut scratch = scratch.borrow_mut();
        let s = &mut *scratch;
        let cells = w * h;
        let clogged = s.filled * 10 >= cells * 6;
        let geometry_changed = s.width != zone.width || s.height != zone.height;
        if geometry_changed || f < s.last_f || clogged {
            s.width = zone.width;
            s.height = zone.height;
            if geometry_changed {
                reset_scratch_vec(&mut s.cells, cells);
            }
            s.cells.resize(cells, 0);
            s.cells.fill(0);
            s.filled = 0;
            s.epoch = s.epoch.wrapping_add(1);
            let epoch = s.epoch;
            let pipe_count = (w / 24 + 2).min(5);
            if geometry_changed {
                reset_scratch_vec(&mut s.heads, pipe_count);
            } else {
                s.heads.clear();
                s.heads.reserve(pipe_count);
            }
            for i in 0..pipe_count {
                let seed = hash32(epoch.wrapping_mul(31) + i as u64);
                s.heads.push((
                    (seed as usize % w) as u16,
                    (hash32(u64::from(seed) + 7) as usize % h) as u16,
                    (seed % 4) as u8,
                ));
            }
        }

        let advances = (f.saturating_sub(s.last_f)).min(2);
        s.last_f = f;
        for advance in 0..advances {
            let PipesScratch {
                cells: board,
                heads,
                filled,
                epoch,
                ..
            } = &mut *s;
            for (pi, head) in heads.iter_mut().enumerate() {
                let (x, y, dir) = *head;
                // Mix in `advance` so multi-step catch-up frames do not repeat the same turn.
                let r = hash32(f.wrapping_mul(7) ^ advance ^ (*epoch << 8) ^ (pi as u64 * 131));
                let new_dir = if r.is_multiple_of(5) {
                    if r.is_multiple_of(2) {
                        (dir + 1) % 4
                    } else {
                        (dir + 3) % 4
                    }
                } else {
                    dir
                };
                let glyph_idx = match (dir, new_dir) {
                    (d, n) if d == n => {
                        if d % 2 == 0 {
                            0
                        } else {
                            1
                        }
                    }
                    (0, 1) | (3, 2) => 2,
                    (0, 3) | (1, 2) => 3,
                    (2, 1) | (3, 0) => 4,
                    _ => 5,
                };
                let idx = usize::from(y) * w + usize::from(x);
                if board[idx] == 0 {
                    *filled += 1;
                }
                board[idx] = ((pi as u8 % PIPE_PALETTE.len() as u8) << 4) | (glyph_idx as u8 + 1);
                let (nx, ny) = match new_dir {
                    0 => (x, y.checked_sub(1).unwrap_or(zone.height - 1)),
                    1 => (if x + 1 >= zone.width { 0 } else { x + 1 }, y),
                    2 => (x, if y + 1 >= zone.height { 0 } else { y + 1 }),
                    _ => (x.checked_sub(1).unwrap_or(zone.width - 1), y),
                };
                *head = (nx, ny, new_dir);
            }
        }

        for y in 0..h {
            let abs_y = zone.top() + y as u16;
            let (spans, span_count) = canvas.visible_spans(zone, abs_y);
            for span in &spans[..span_count] {
                for abs_x in span.start..span.end {
                    let x = usize::from(abs_x - zone.left());
                    let v = s.cells[y * w + x];
                    if v == 0 {
                        continue;
                    }
                    let color = colors[usize::from(v >> 4) % colors.len()];
                    let g = glyphs[usize::from((v & 0x0F) - 1).min(glyphs.len() - 1)];
                    canvas.put_visible_fg(abs_x, abs_y, g, color);
                }
            }
        }
    });
}

const PLASMA_GLYPH_STRS: [&str; 4] = [" ", "░", "▒", "▓"];

#[derive(Default)]
struct PlasmaScratch {
    col_wave: Vec<f64>,
    row_wave: Vec<f64>,
    diag_wave: Vec<f64>,
    ramp_key: Option<(Color, Color, Color)>,
    ramp: [Color; 16],
}

thread_local! {
    static PLASMA_SCRATCH: RefCell<PlasmaScratch> = RefCell::new(PlasmaScratch::default());
}

pub(super) fn plasma(canvas: &mut CanvasWriter<'_>, app: &App, zone: Rect, f: u64) {
    let w = usize::from(zone.width);
    let h = usize::from(zone.height);
    if w < 4 || h < 2 {
        return;
    }
    let bg = app.theme.color(R::Background);
    let mid = app.theme.color(R::Accent);
    let hot = app.theme.color(R::AccentAlt);

    PLASMA_SCRATCH.with(|scratch| {
        let mut scratch = scratch.borrow_mut();
        let ramp_key = (bg, mid, hot);
        if scratch.ramp_key != Some(ramp_key) {
            scratch.ramp = std::array::from_fn(|i| {
                let v = i as f64 / 15.0;
                if v < 0.5 {
                    lerp_color(bg, mid, v * 2.0)
                } else {
                    lerp_color(mid, hot, (v - 0.5) * 2.0)
                }
            });
            scratch.ramp_key = Some(ramp_key);
        }
        let ramp = scratch.ramp;

        if scratch.col_wave.len() != w {
            reset_scratch_vec(&mut scratch.col_wave, w);
        }
        if scratch.row_wave.len() != h {
            reset_scratch_vec(&mut scratch.row_wave, h);
        }
        if scratch.diag_wave.len() != w + h {
            reset_scratch_vec(&mut scratch.diag_wave, w + h);
        }
        scratch.col_wave.resize(w, 0.0);
        scratch.row_wave.resize(h, 0.0);
        scratch.diag_wave.resize(w + h, 0.0);
        let t = f as f64;
        for (x, value) in scratch.col_wave.iter_mut().enumerate() {
            *value = (x as f64 * 0.30 + t * 0.055).sin();
        }
        for (y, value) in scratch.row_wave.iter_mut().enumerate() {
            *value = (y as f64 * 0.55 - t * 0.038).sin();
        }
        for (d, value) in scratch.diag_wave.iter_mut().enumerate() {
            *value = (d as f64 * 0.21 + t * 0.024).sin();
        }

        let col_wave = scratch.col_wave.as_slice();
        let row_wave = scratch.row_wave.as_slice();
        let diag_wave = scratch.diag_wave.as_slice();
        for (y, &row_w) in row_wave.iter().enumerate() {
            let abs_y = zone.top() + y as u16;
            let (spans, span_count) = canvas.visible_spans(zone, abs_y);
            let diag_row = &diag_wave[y..y + w];
            for span in &spans[..span_count] {
                let x0 = usize::from(span.start - zone.left());
                let x1 = usize::from(span.end - zone.left());
                let cells = canvas.visible_row_slice_mut(abs_y, *span);
                for ((cell, &col_w), &diag_w) in cells
                    .iter_mut()
                    .zip(&col_wave[x0..x1])
                    .zip(&diag_row[x0..x1])
                {
                    // Keep exact addition order so floating-point rounding stays bit-identical.
                    let v = (col_w + row_w + diag_w + 3.0) / 6.0;
                    let bucket = (v * 3.999) as usize;
                    if bucket == 0 {
                        continue;
                    }
                    let ci = ((v * 15.999) as usize).min(15);
                    cell.set_symbol(PLASMA_GLYPH_STRS[bucket]);
                    cell.fg = ramp[ci];
                }
            }
        }
    });
}

const DONUT_LUM: &[u8; 12] = b".,-~:;=!*#$@";

#[derive(Default)]
struct DonutScratch {
    zbuf: Vec<f64>,
    out: Vec<u8>,
}

thread_local! {
    static DONUT_SCRATCH: RefCell<DonutScratch> = RefCell::new(DonutScratch::default());
}

fn donut_trig_steps() -> &'static [(f64, f64)] {
    static STEPS: OnceLock<Vec<(f64, f64)>> = OnceLock::new();
    STEPS.get_or_init(|| {
        let mut steps = Vec::new();
        let mut angle = 0.0f64;
        while angle < std::f64::consts::TAU {
            steps.push(angle.sin_cos());
            angle += 0.06;
        }
        steps
    })
}

pub(super) fn donut(canvas: &mut CanvasWriter<'_>, app: &App, zone: Rect, f: u64) {
    let w = i32::from(zone.width);
    let h = i32::from(zone.height);
    if w < 8 || h < 5 {
        return;
    }
    let (sa, ca) = (f as f64 * 0.04).sin_cos();
    let (sb, cb) = (f as f64 * 0.02).sin_cos();
    let cells = (w * h) as usize;
    let k1 = (f64::from(w) * 0.32).min(f64::from(h) * 0.62);
    let k2 = 5.0;
    let steps = donut_trig_steps();
    let base = app.theme.color(R::Accent);
    let bright = app.theme.color(R::AccentAlt);
    let colors: [Color; 12] = std::array::from_fn(|ci| {
        let t = ci as f64 / (DONUT_LUM.len() - 1) as f64;
        lerp_color(base, bright, t)
    });

    DONUT_SCRATCH.with(|scratch| {
        let mut scratch = scratch.borrow_mut();
        if scratch.zbuf.len() != cells {
            resize_scratch_vec_preserving(&mut scratch.zbuf, cells, 0.0);
            resize_scratch_vec_preserving(&mut scratch.out, cells, 0);
        } else {
            scratch.zbuf.fill(0.0);
            scratch.out.fill(0);
        }

        let sa_sb = sa * sb;
        let sa_cb = sa * cb;
        let half_w = f64::from(w) / 2.0;
        let half_h = f64::from(h) / 2.0;

        for &(st, ct) in steps {
            let circle_x = 2.0 + ct;
            let circle_y = st;
            let cy_ca_sb = circle_y * ca * sb;
            let cy_ca_cb = circle_y * ca * cb;
            let ca_cx = ca * circle_x;
            let cy_sa = circle_y * sa;
            let ca_ct = ca * ct;
            let sa_st = sa * st;
            let ca_st = ca * st;
            let ct_sa = ct * sa;
            for &(sp, cp) in steps {
                let x = circle_x * (cb * cp + sa_sb * sp) - cy_ca_sb;
                let y = circle_x * (sb * cp - sa_cb * sp) + cy_ca_cb;
                let z = k2 + ca_cx * sp + cy_sa;
                let ooz = 1.0 / z;
                let xp = (half_w + k1 * ooz * x) as i32;
                let yp = (half_h - k1 * ooz * y * 0.5) as i32;
                if xp >= 0 && xp < w && yp >= 0 && yp < h {
                    let idx = (xp + yp * w) as usize;
                    if ooz > scratch.zbuf[idx] {
                        let lum = cp * ct * sb - ca_ct * sp - sa_st + cb * (ca_st - ct_sa * sp);
                        scratch.zbuf[idx] = ooz;
                        let li = if lum > 0.0 { (lum * 8.0) as usize } else { 0 };
                        scratch.out[idx] = (li.min(DONUT_LUM.len() - 1) + 1) as u8;
                    }
                }
            }
        }

        for yy in 0..h {
            let abs_y = zone.top() + yy as u16;
            let row_off = (yy * w) as usize;
            let (spans, span_count) = canvas.visible_spans(zone, abs_y);
            for span in &spans[..span_count] {
                let row_cells = canvas.visible_row_slice_mut(abs_y, *span);
                let x_start = usize::from(span.start - zone.left());
                for (dx, cell) in row_cells.iter_mut().enumerate() {
                    let v = scratch.out[row_off + x_start + dx];
                    if v != 0 {
                        let ci = (v as usize - 1).min(DONUT_LUM.len() - 1);
                        cell.set_char(DONUT_LUM[ci] as char);
                        cell.fg = colors[ci];
                    }
                }
            }
        }
    });
}
