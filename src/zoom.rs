//! Whole-UI text zoom backend using Kitty OSC 66 or VT100 DECDHL (`ESC # 3`/`ESC # 4`).

use std::cell::Cell as StateCell;
use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU16, Ordering};
use std::time::{Duration, Instant};

use crossterm::cursor::MoveTo;
use crossterm::queue;
use crossterm::style::{
    Attribute as CAttribute, Color as CColor, Colors as CColors, SetAttribute, SetBackgroundColor,
    SetColors, SetForegroundColor, SetUnderlineColor,
};
use ratatui::backend::{Backend, ClearType, CrosstermBackend, IntoCrossterm, WindowSize};
use ratatui::buffer::Cell;
use ratatui::layout::{Position, Size};
use ratatui::style::{Color, Modifier};
use unicode_width::UnicodeWidthStr;

use crate::terminal_policy::CPR_TOTAL_TIMEOUT as ZOOM_CPR_MAX;

const DECDWL_CLEANUP_RESERVE: Duration = Duration::from_millis(50);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomMode {
    None,
    Osc66,
    Decdhl,
}

impl ZoomMode {
    pub fn levels(self) -> &'static [u16] {
        match self {
            ZoomMode::None => &[100],
            ZoomMode::Osc66 => LEVELS,
            ZoomMode::Decdhl => &[100, 200],
        }
    }

    pub fn big_percent(self) -> u16 {
        match self {
            ZoomMode::Decdhl => 200,
            _ => 150,
        }
    }
}

pub const LEVELS: &[u16] = &[100, 125, 150, 175, 200, 250, 300];

/// Returns `(cell_scale, optional_glyph_fraction)`; OSC 66 `n/d` changes glyph size only, not `s`-cell advance.
pub fn zoom_params(percent: u16) -> (u16, Option<(u16, u16)>) {
    match snap(percent) {
        125 => (2, Some((5, 8))),
        150 => (2, Some((3, 4))),
        175 => (2, Some((7, 8))),
        200 => (2, None),
        250 => (3, Some((5, 6))),
        300 => (3, None),
        _ => (1, None),
    }
}

/// Snaps to nearest supported level; ties break upward so 150% maps to 200% on DECDHL.
pub fn snap(percent: u16) -> u16 {
    snap_in(LEVELS, percent)
}

fn snap_in(levels: &[u16], percent: u16) -> u16 {
    levels
        .iter()
        .copied()
        .min_by_key(|l| (l.abs_diff(percent), u16::MAX - l))
        .unwrap_or(100)
}

pub fn step(percent: u16, up: bool) -> u16 {
    step_in(LEVELS, percent, up)
}

fn step_in(levels: &[u16], percent: u16, up: bool) -> u16 {
    let current = snap_in(levels, percent);
    let idx = levels.iter().position(|&l| l == current).unwrap_or(0);
    let idx = if up {
        (idx + 1).min(levels.len() - 1)
    } else {
        idx.saturating_sub(1)
    };
    levels[idx]
}

#[derive(Clone, Debug)]
pub struct ZoomHandle {
    percent: Arc<AtomicU16>,
    mode: Arc<AtomicU8>,
}

impl Default for ZoomHandle {
    fn default() -> Self {
        Self {
            percent: Arc::new(AtomicU16::new(100)),
            mode: Arc::new(AtomicU8::new(0)),
        }
    }
}

impl ZoomHandle {
    pub fn percent(&self) -> u16 {
        self.percent.load(Ordering::Relaxed)
    }

    pub fn mode(&self) -> ZoomMode {
        match self.mode.load(Ordering::Relaxed) {
            1 => ZoomMode::Osc66,
            2 => ZoomMode::Decdhl,
            _ => ZoomMode::None,
        }
    }

    pub fn set_mode(&self, mode: ZoomMode) {
        let raw = match mode {
            ZoomMode::None => 0,
            ZoomMode::Osc66 => 1,
            ZoomMode::Decdhl => 2,
        };
        self.mode.store(raw, Ordering::Relaxed);
        self.set(self.percent());
    }

    pub fn supported(&self) -> bool {
        self.mode() != ZoomMode::None
    }

    pub fn scale(&self) -> u8 {
        match self.mode() {
            ZoomMode::Osc66 => zoom_params(self.percent()).0 as u8,
            ZoomMode::Decdhl if self.percent() > 100 => 2,
            _ => 1,
        }
    }

    /// Per-axis `(col_scale, row_scale)`: DECDHL doubles rows only while columns stay logical.
    pub fn mouse_scale(&self) -> (u8, u8) {
        let s = self.scale();
        match self.mode() {
            ZoomMode::Decdhl if self.percent() > 100 => (1, s),
            _ => (s, s),
        }
    }

    pub fn set(&self, percent: u16) -> u16 {
        let percent = snap_in(self.mode().levels(), percent);
        self.percent.store(percent, Ordering::Relaxed);
        percent
    }

    pub fn step(&self, up: bool) -> u16 {
        step_in(self.mode().levels(), self.percent(), up)
    }

    pub fn max_percent(&self) -> u16 {
        self.mode().levels().last().copied().unwrap_or(100)
    }
}

/// Run in raw/alt-screen mode before the event worker starts (probes read CPR from stdin).
/// Order: `YTM_TUI_TEXT_SIZING` override, OSC 66, `WT_SESSION` -> DECDHL, then DECDWL autowrap probe.
pub fn detect_mode() -> ZoomMode {
    detect_mode_with_output(&mut io::stdout())
}

pub fn detect_mode_with_output(output: &mut impl Write) -> ZoomMode {
    detect_mode_with_output_deadline(output, None)
}

#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn detect_mode_with_output_until(
    output: &mut impl Write,
    deadline: Instant,
) -> ZoomMode {
    detect_mode_with_output_deadline(output, Some(deadline))
}

fn detect_mode_with_output_deadline(
    output: &mut impl Write,
    deadline: Option<Instant>,
) -> ZoomMode {
    if remaining_probe_time(deadline).is_some_and(|remaining| remaining.is_zero()) {
        return ZoomMode::None;
    }
    match std::env::var("YTM_TUI_TEXT_SIZING").ok().as_deref() {
        Some("0" | "false" | "False" | "FALSE" | "off" | "Off" | "OFF") => return ZoomMode::None,
        Some("dhl" | "DHL" | "decdhl") => return ZoomMode::Decdhl,
        _ => {}
    }
    if should_probe_osc66() && probe_osc66_with_output(output, deadline) {
        return ZoomMode::Osc66;
    }
    if remaining_probe_time(deadline).is_some_and(|remaining| remaining.is_zero()) {
        return ZoomMode::None;
    }
    if std::env::var_os("WT_SESSION").is_some_and(|value| !value.is_empty()) {
        return ZoomMode::Decdhl;
    }
    if should_probe_decdwl() && probe_decdwl_with_output(output, deadline) {
        return ZoomMode::Decdhl;
    }
    ZoomMode::None
}

/// Emits a 2x OSC 66 space and checks whether cursor advances by 2 columns on the same row.
pub fn probe_osc66() -> bool {
    probe_osc66_with_output(&mut io::stdout(), None)
}

fn probe_osc66_with_output(output: &mut impl Write, deadline: Option<Instant>) -> bool {
    let mut probe = || -> io::Result<bool> {
        require_probe_time(deadline)?;
        // Home cursor so the 2-row probe block cannot scroll at the bottom row.
        output.write_all(b"\x1b[H")?;
        output.flush()?;
        let before = cursor_position_with_output(output, deadline)?;
        output.write_all(b"\x1b]66;s=2; \x1b\\")?;
        output.flush()?;
        let after = cursor_position_with_output(output, deadline)?;
        Ok(after.1 == before.1 && after.0 == before.0 + 2)
    };
    probe().unwrap_or(false)
}

/// Gated to CPR-responsive families to avoid 2s timeouts; skips screen/tmux multiplexers.
fn should_probe_osc66() -> bool {
    if matches!(
        std::env::var("YTM_TUI_TEXT_SIZING").ok().as_deref(),
        Some("1" | "true" | "True" | "TRUE" | "on" | "On" | "ON")
    ) {
        return true;
    }
    let term = std::env::var("TERM").unwrap_or_default().to_lowercase();
    let term_program = std::env::var("TERM_PROGRAM")
        .unwrap_or_default()
        .to_lowercase();
    if term.starts_with("screen") || term.starts_with("tmux") {
        return false;
    }
    term.contains("kitty")
        || term.contains("ghostty")
        || term.contains("wezterm")
        || term_program.contains("ghostty")
        || term_program.contains("wezterm")
}

/// Probes DECDWL autowrap at half-width (`ESC # 6`); catches renderers like Apple Terminal that ignore line renditions.
fn probe_decdwl_with_output(output: &mut impl Write, deadline: Option<Instant>) -> bool {
    let mut probe = || -> io::Result<bool> {
        require_probe_time(deadline)?;
        let (cols, _) = crossterm::terminal::size()?;
        if cols < 8 {
            return Ok(false);
        }
        let query_deadline = deadline.map(|deadline| {
            deadline
                .checked_sub(DECDWL_CLEANUP_RESERVE)
                .unwrap_or(deadline)
        });
        let result = (|| {
            output.write_all(b"\x1b[?7h\x1b[H\x1b#6")?;
            let fill = usize::from(cols / 2) + 1;
            output.write_all(&vec![b' '; fill])?;
            output.flush()?;
            cursor_position_with_output(output, query_deadline)
        })();
        // Always reset row 1 to single-width and clear even if CPR fails; reserve tail budget for cleanup.
        let cleanup = output
            .write_all(b"\x1b[H\x1b#5\x1b[2J\x1b[H")
            .and_then(|_| output.flush());
        match result {
            Ok(after) => {
                cleanup?;
                Ok(after.1 > 0)
            }
            Err(error) => {
                let _ = cleanup;
                Err(error)
            }
        }
    };
    probe().unwrap_or(false)
}

fn cursor_position_with_output(
    output: &mut impl Write,
    deadline: Option<Instant>,
) -> io::Result<(u16, u16)> {
    let timeout = remaining_probe_time(deadline)
        .unwrap_or(ZOOM_CPR_MAX)
        .min(ZOOM_CPR_MAX);
    if timeout.is_zero() {
        return Err(expired_probe_error());
    }
    match crossterm::cursor::probe_position_with(output, timeout)? {
        crossterm::cursor::CursorPositionProbe::Position(column, row) => Ok((column, row)),
        crossterm::cursor::CursorPositionProbe::DeferredForPendingInput => Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "text-zoom cursor probe deferred while terminal input is incomplete",
        )),
        crossterm::cursor::CursorPositionProbe::DeferredForRecentInput => Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "text-zoom cursor probe deferred after recent terminal input",
        )),
        _ => Err(io::Error::other(
            "terminal returned an unknown cursor-position probe outcome",
        )),
    }
}

fn remaining_probe_time(deadline: Option<Instant>) -> Option<Duration> {
    deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()))
}

fn require_probe_time(deadline: Option<Instant>) -> io::Result<()> {
    if remaining_probe_time(deadline).is_some_and(|remaining| remaining.is_zero()) {
        Err(expired_probe_error())
    } else {
        Ok(())
    }
}

fn expired_probe_error() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "text-zoom probe had no remaining startup budget",
    )
}

/// Skip Windows (WT uses WT_SESSION; conhost lacks CPR) and screen/tmux multiplexers.
fn should_probe_decdwl() -> bool {
    if cfg!(windows) {
        return false;
    }
    let term = std::env::var("TERM").unwrap_or_default().to_lowercase();
    !(term.is_empty() || term == "dumb" || term.starts_with("screen") || term.starts_with("tmux"))
}

/// Scales virtual cells by `s`; cells containing ESC (`ratatui-image` anchors) pass through unwrapped.
pub struct ZoomBackend<W: Write> {
    inner: CrosstermBackend<W>,
    zoom: ZoomHandle,
    physical_rows: StateCell<u16>,
    prefetched_size: StateCell<Option<Size>>,
    dhl_active: bool,
    prepared_physical_rows: u16,
    touched_dhl_rows: u16,
    in_sync_frame: bool,
    run_scratch: String,
}

impl<W: Write> ZoomBackend<W> {
    pub fn new(inner: CrosstermBackend<W>, zoom: ZoomHandle) -> Self {
        Self {
            inner,
            zoom,
            physical_rows: StateCell::new(0),
            prefetched_size: StateCell::new(None),
            dhl_active: false,
            prepared_physical_rows: 0,
            touched_dhl_rows: 0,
            in_sync_frame: false,
            run_scratch: String::new(),
        }
    }

    fn query_size(&self) -> io::Result<Size> {
        let s = self.scale();
        let size = self.inner.size()?;
        self.physical_rows.set(size.height);
        Ok(Size {
            width: size.width / s,
            height: size.height / s,
        })
    }

    pub(crate) fn prefetch_size(&self) -> io::Result<Size> {
        let size = self.query_size()?;
        self.prefetched_size.set(Some(size));
        Ok(size)
    }

    pub(crate) fn clear_prefetched_size(&self) {
        self.prefetched_size.set(None);
    }

    pub(crate) fn begin_synchronized_frame(&mut self) -> io::Result<()> {
        queue!(
            &mut self.inner,
            crossterm::terminal::BeginSynchronizedUpdate
        )?;
        self.in_sync_frame = true;
        Ok(())
    }

    pub(crate) fn write_raw_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.inner.write_all(bytes)
    }

    pub(crate) fn end_synchronized_frame(&mut self) -> io::Result<()> {
        self.in_sync_frame = false;
        let queued = queue!(&mut self.inner, crossterm::terminal::EndSynchronizedUpdate);
        let flushed = Backend::flush(&mut self.inner);
        queued.and(flushed)
    }

    fn scale(&self) -> u16 {
        u16::from(self.zoom.scale())
    }

    /// Writes raw OSC 66 bytes via `CrosstermBackend`'s `io::Write` forwarding.
    fn flush_run(
        &mut self,
        run: &mut String,
        x: u16,
        y: u16,
        s: u16,
        frac: Option<(u16, u16)>,
    ) -> io::Result<()> {
        if run.is_empty() {
            return Ok(());
        }
        queue!(&mut self.inner, MoveTo(x * s, y * s))?;
        match frac {
            Some((n, d)) => write!(&mut self.inner, "\x1b]66;s={s}:n={n}:d={d};{run}\x1b\\")?,
            None => write!(&mut self.inner, "\x1b]66;s={s};{run}\x1b\\")?,
        }
        run.clear();
        Ok(())
    }

    fn queue_style(
        &mut self,
        fg: Color,
        bg: Color,
        underline: Color,
        modifier: Modifier,
    ) -> io::Result<()> {
        let w = &mut self.inner;
        queue!(w, SetAttribute(CAttribute::Reset))?;
        for (m, attr) in [
            (Modifier::BOLD, CAttribute::Bold),
            (Modifier::DIM, CAttribute::Dim),
            (Modifier::ITALIC, CAttribute::Italic),
            (Modifier::UNDERLINED, CAttribute::Underlined),
            (Modifier::SLOW_BLINK, CAttribute::SlowBlink),
            (Modifier::RAPID_BLINK, CAttribute::RapidBlink),
            (Modifier::REVERSED, CAttribute::Reverse),
            (Modifier::CROSSED_OUT, CAttribute::CrossedOut),
            (Modifier::HIDDEN, CAttribute::Hidden),
        ] {
            if modifier.contains(m) {
                queue!(w, SetAttribute(attr))?;
            }
        }
        queue!(
            w,
            SetColors(CColors::new(fg.into_crossterm(), bg.into_crossterm()))
        )?;
        if underline != Color::Reset {
            queue!(w, SetUnderlineColor(underline.into_crossterm()))?;
        }
        Ok(())
    }
}

impl<W: Write> ZoomBackend<W> {
    /// Prime all row pairs with DECDHL renditions so Konsole and image anchors do not inherit single-width rows.
    fn prepare_dhl_rows(&mut self) -> io::Result<()> {
        let physical_rows = self.physical_rows.get();
        let needs_prepare = !self.dhl_active || physical_rows != self.prepared_physical_rows;
        self.dhl_active = true;
        if !needs_prepare {
            return Ok(());
        }

        let paired_rows = physical_rows / 2 * 2;
        for row in 0..paired_rows {
            queue!(&mut self.inner, MoveTo(0, row))?;
            write!(
                &mut self.inner,
                "{}",
                if row % 2 == 0 { "\x1b#3" } else { "\x1b#4" }
            )?;
        }
        self.prepared_physical_rows = physical_rows;
        self.touched_dhl_rows = self.touched_dhl_rows.max(paired_rows);
        Ok(())
    }

    fn assert_dhl_pair(&mut self, y: u16) -> io::Result<()> {
        let top = y.saturating_mul(2);
        for (row, sequence) in [(top, "\x1b#3"), (top.saturating_add(1), "\x1b#4")] {
            queue!(&mut self.inner, MoveTo(0, row))?;
            write!(&mut self.inner, "{sequence}")?;
        }
        self.touched_dhl_rows = self.touched_dhl_rows.max(top.saturating_add(2));
        Ok(())
    }

    /// Reset persistent DECDHL renditions (`ESC # 5`) and clear once when leaving DECDHL.
    fn reset_dhl_rows(&mut self) -> io::Result<()> {
        if !self.dhl_active {
            return Ok(());
        }

        let rows = self
            .physical_rows
            .get()
            .max(self.prepared_physical_rows)
            .max(self.touched_dhl_rows);
        for row in 0..rows {
            queue!(&mut self.inner, MoveTo(0, row))?;
            write!(&mut self.inner, "\x1b#5")?;
        }
        write!(&mut self.inner, "\x1b[2J\x1b[H")?;
        self.dhl_active = false;
        self.prepared_physical_rows = 0;
        self.touched_dhl_rows = 0;
        Ok(())
    }

    /// Writes identical text to top (`ESC # 3`) and bottom (`ESC # 4`) rows; Konsole requires matching halves, and `x` is logical.
    fn flush_run_dhl(&mut self, run: &mut String, x: u16, y: u16) -> io::Result<()> {
        if run.is_empty() {
            return Ok(());
        }
        for (half, sequence) in [(0, "\x1b#3"), (1, "\x1b#4")] {
            let row = y.saturating_mul(2).saturating_add(half);
            queue!(&mut self.inner, MoveTo(0, row))?;
            write!(&mut self.inner, "{sequence}")?;
            queue!(&mut self.inner, MoveTo(x, row))?;
            write!(&mut self.inner, "{run}")?;
        }
        self.touched_dhl_rows = self
            .touched_dhl_rows
            .max(y.saturating_mul(2).saturating_add(2));
        run.clear();
        Ok(())
    }

    fn draw_dhl<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        let mut run = std::mem::take(&mut self.run_scratch);
        run.clear();
        let mut run_pos: (u16, u16) = (0, 0);
        let mut next: Option<(u16, u16)> = None;
        let mut style: Option<(Color, Color, Color, Modifier)> = None;

        for (x, y, cell) in content {
            let sym = cell.symbol();
            // Forward raw image-protocol anchors once at logical x, physical 2*y.
            if sym.contains('\u{1b}') {
                let (rx, ry) = run_pos;
                self.flush_run_dhl(&mut run, rx, ry)?;
                self.assert_dhl_pair(y)?;
                queue!(&mut self.inner, MoveTo(x, y.saturating_mul(2)))?;
                write!(&mut self.inner, "{sym}")?;
                style = None;
                next = None;
                continue;
            }

            let cell_style = (cell.fg, cell.bg, cell.underline_color, cell.modifier);
            if style != Some(cell_style) || next != Some((x, y)) {
                let (rx, ry) = run_pos;
                self.flush_run_dhl(&mut run, rx, ry)?;
                if style != Some(cell_style) {
                    self.queue_style(cell.fg, cell.bg, cell.underline_color, cell.modifier)?;
                    style = Some(cell_style);
                }
                run_pos = (x, y);
            }
            run.push_str(sym);
            next = Some((x + sym.width().max(1) as u16, y));
        }
        let (rx, ry) = run_pos;
        let flushed = self.flush_run_dhl(&mut run, rx, ry);
        self.run_scratch = run;
        flushed?;

        queue!(
            &mut self.inner,
            SetForegroundColor(CColor::Reset),
            SetBackgroundColor(CColor::Reset),
            SetUnderlineColor(CColor::Reset),
            SetAttribute(CAttribute::Reset),
        )
    }
}

impl<W: Write> Backend for ZoomBackend<W> {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        if self.scale() <= 1 {
            self.reset_dhl_rows()?;
            return self.inner.draw(content);
        }
        if self.zoom.mode() == ZoomMode::Decdhl {
            self.prepare_dhl_rows()?;
            return self.draw_dhl(content);
        }
        self.reset_dhl_rows()?;
        let (s, frac) = zoom_params(self.zoom.percent());

        let mut run = std::mem::take(&mut self.run_scratch);
        run.clear();
        let mut run_pos: (u16, u16) = (0, 0);
        let mut next: Option<(u16, u16)> = None;
        let mut style: Option<(Color, Color, Color, Modifier)> = None;

        for (x, y, cell) in content {
            let sym = cell.symbol();
            // Pass raw escape-bearing image anchors through without OSC 66 wrapping.
            if sym.contains('\u{1b}') {
                let (rx, ry) = run_pos;
                self.flush_run(&mut run, rx, ry, s, frac)?;
                queue!(&mut self.inner, MoveTo(x * s, y * s))?;
                write!(&mut self.inner, "{sym}")?;
                style = None;
                next = None;
                continue;
            }

            let cell_style = (cell.fg, cell.bg, cell.underline_color, cell.modifier);
            if style != Some(cell_style) || next != Some((x, y)) {
                let (rx, ry) = run_pos;
                self.flush_run(&mut run, rx, ry, s, frac)?;
                if style != Some(cell_style) {
                    self.queue_style(cell.fg, cell.bg, cell.underline_color, cell.modifier)?;
                    style = Some(cell_style);
                }
                run_pos = (x, y);
            }
            run.push_str(sym);
            // Advance by display width because ratatui diff skips wide-glyph continuation cells.
            next = Some((x + sym.width().max(1) as u16, y));
        }
        let (rx, ry) = run_pos;
        let flushed = self.flush_run(&mut run, rx, ry, s, frac);
        self.run_scratch = run;
        flushed?;

        queue!(
            &mut self.inner,
            SetForegroundColor(CColor::Reset),
            SetBackgroundColor(CColor::Reset),
            SetUnderlineColor(CColor::Reset),
            SetAttribute(CAttribute::Reset),
        )
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        if self.in_sync_frame {
            queue!(&mut self.inner, crossterm::cursor::Hide)
        } else {
            self.inner.hide_cursor()
        }
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        self.inner.show_cursor()
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        let s = self.scale();
        let p = self.inner.get_cursor_position()?;
        // DECDHL addresses columns logically; scale rows only.
        if self.zoom.mode() == ZoomMode::Decdhl {
            return Ok(Position { x: p.x, y: p.y / s });
        }
        Ok(Position {
            x: p.x / s,
            y: p.y / s,
        })
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        let s = self.scale();
        let p: Position = position.into();
        if self.zoom.mode() == ZoomMode::Decdhl {
            return self.inner.set_cursor_position(Position {
                x: p.x,
                y: p.y.saturating_mul(s),
            });
        }
        self.inner.set_cursor_position(Position {
            x: p.x.saturating_mul(s),
            y: p.y.saturating_mul(s),
        })
    }

    fn clear(&mut self) -> io::Result<()> {
        self.inner.clear()
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        self.inner.clear_region(clear_type)
    }

    fn append_lines(&mut self, n: u16) -> io::Result<()> {
        self.inner.append_lines(n)
    }

    fn size(&self) -> io::Result<Size> {
        if let Some(size) = self.prefetched_size.take() {
            return Ok(size);
        }
        self.query_size()
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        let s = self.scale();
        let mut ws = self.inner.window_size()?;
        self.physical_rows.set(ws.columns_rows.height);
        ws.columns_rows.width /= s;
        ws.columns_rows.height /= s;
        Ok(ws)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.in_sync_frame {
            Ok(())
        } else {
            Backend::flush(&mut self.inner)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[derive(Clone, Default)]
    struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for CaptureWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn backend_with_percent(percent: u16) -> (ZoomBackend<CaptureWriter>, CaptureWriter) {
        let zoom = ZoomHandle::default();
        zoom.set_mode(ZoomMode::Osc66);
        zoom.set(percent);
        let sink = CaptureWriter::default();
        let backend = ZoomBackend::new(CrosstermBackend::new(sink.clone()), zoom);
        (backend, sink)
    }

    fn drawn_bytes(sink: &CaptureWriter) -> String {
        String::from_utf8(sink.0.lock().unwrap().clone()).unwrap()
    }

    fn clear_drawn_bytes(sink: &CaptureWriter) {
        sink.0.lock().unwrap().clear();
    }

    fn cell(sym: &str) -> Cell {
        let mut c = Cell::default();
        c.set_symbol(sym);
        c
    }

    #[test]
    fn expired_zoom_probe_budget_writes_nothing() {
        let mut output = Vec::new();

        assert!(!probe_osc66_with_output(&mut output, Some(Instant::now())));
        assert!(output.is_empty());
    }

    #[test]
    fn steps_walk_the_level_ladder_and_saturate() {
        let up: Vec<u16> = LEVELS.iter().map(|&l| step(l, true)).collect();
        assert_eq!(up, vec![125, 150, 175, 200, 250, 300, 300]);
        let down: Vec<u16> = LEVELS.iter().map(|&l| step(l, false)).collect();
        assert_eq!(down, vec![100, 100, 125, 150, 175, 200, 250]);
    }

    #[test]
    fn fractional_levels_emit_the_glyph_fraction() {
        let (mut backend, sink) = backend_with_percent(150);
        let a = cell("a");
        backend.draw([(0u16, 0u16, &a)].into_iter()).unwrap();
        backend.flush().unwrap();
        let out = drawn_bytes(&sink);
        assert!(
            out.contains("\x1b]66;s=2:n=3:d=4;a\x1b\\"),
            "150% = 3/4 glyphs on a 2x grid: {out:?}"
        );

        let (mut backend, sink) = backend_with_percent(250);
        let a = cell("a");
        backend.draw([(0u16, 0u16, &a)].into_iter()).unwrap();
        backend.flush().unwrap();
        let out = drawn_bytes(&sink);
        assert!(
            out.contains("\x1b]66;s=3:n=5:d=6;a\x1b\\"),
            "250% = 5/6 glyphs on a 3x grid: {out:?}"
        );
    }

    #[test]
    fn escape_bearing_cells_pass_through_unwrapped() {
        let (mut backend, sink) = backend_with_percent(200);
        let anchor = cell("\x1b_Gi=1\x1b\\");
        backend.draw([(1u16, 1u16, &anchor)].into_iter()).unwrap();
        backend.flush().unwrap();
        let out = drawn_bytes(&sink);
        assert!(out.contains("\x1b_Gi=1\x1b\\"));
        assert!(
            !out.contains("\x1b]66;s=2;\x1b_G"),
            "image anchors must not be OSC-wrapped: {out:?}"
        );
    }

    fn dhl_backend() -> (ZoomBackend<CaptureWriter>, CaptureWriter, ZoomHandle) {
        let zoom = ZoomHandle::default();
        zoom.set_mode(ZoomMode::Decdhl);
        zoom.set(200);
        let sink = CaptureWriter::default();
        let backend = ZoomBackend::new(CrosstermBackend::new(sink.clone()), zoom.clone());
        (backend, sink, zoom)
    }

    #[test]
    fn decdhl_cursor_maps_logical_columns_and_doubled_rows() {
        let (mut backend, sink, _) = dhl_backend();
        backend
            .set_cursor_position(Position { x: 5, y: 3 })
            .unwrap();
        backend.flush().unwrap();
        let out = drawn_bytes(&sink);
        assert!(
            out.contains("\x1b[7;6H"),
            "row doubles, column stays logical: {out:?}"
        );
    }

    #[test]
    fn mouse_scale_is_per_axis_and_matches_the_cursor_geometry() {
        let zoom = ZoomHandle::default();
        assert_eq!(zoom.mouse_scale(), (1, 1));
        zoom.set_mode(ZoomMode::Osc66);
        zoom.set(200);
        assert_eq!(zoom.mouse_scale(), (2, 2));
        zoom.set_mode(ZoomMode::Decdhl);
        zoom.set(200);
        assert_eq!(zoom.mouse_scale(), (1, 2));
        zoom.set(100);
        assert_eq!(zoom.mouse_scale(), (1, 1));
    }

    #[test]
    fn decdhl_raw_image_anchor_is_emitted_once_on_a_primed_pair() {
        let (mut backend, sink, _) = dhl_backend();
        let raw = "\x1bPqSIXEL\x1b\\";
        let anchor = cell(raw);

        backend.draw([(3u16, 2u16, &anchor)].into_iter()).unwrap();
        backend.flush().unwrap();
        let out = drawn_bytes(&sink);

        assert_eq!(out.matches(raw).count(), 1, "raw protocol bytes: {out:?}");
        assert!(out.contains("\x1b[5;1H\x1b#3"), "top row primed: {out:?}");
        assert!(
            out.contains("\x1b[6;1H\x1b#4"),
            "bottom row primed: {out:?}"
        );
        assert!(
            out.contains(&format!("\x1b[5;4H{raw}")),
            "anchor lands at logical x / physical y: {out:?}"
        );
    }

    #[test]
    fn leaving_decdhl_resets_each_row_then_clears_exactly_once() {
        let (mut backend, sink, zoom) = dhl_backend();
        backend.physical_rows.set(6);
        let a = cell("a");
        backend.draw([(0u16, 0u16, &a)].into_iter()).unwrap();
        backend.flush().unwrap();

        clear_drawn_bytes(&sink);
        zoom.set(100);
        let n = cell("n");
        backend.draw([(0u16, 0u16, &n)].into_iter()).unwrap();
        backend.flush().unwrap();
        let reset = drawn_bytes(&sink);
        assert_eq!(
            reset.matches("\x1b#5").count(),
            6,
            "reset every row: {reset:?}"
        );
        assert!(reset.contains("\x1b[2J\x1b[H"), "clear and home: {reset:?}");

        clear_drawn_bytes(&sink);
        backend.draw([(1u16, 0u16, &n)].into_iter()).unwrap();
        backend.flush().unwrap();
        let steady = drawn_bytes(&sink);
        assert!(!steady.contains("\x1b#5"), "reset is one-shot: {steady:?}");
        assert!(
            !steady.contains("\x1b[2J\x1b[H"),
            "clear is one-shot: {steady:?}"
        );
    }

    #[test]
    fn virtual_size_divides_by_scale() {
        let (mut backend, sink) = backend_with_percent(300);
        backend
            .set_cursor_position(Position { x: 5, y: 3 })
            .unwrap();
        backend.flush().unwrap();
        let out = drawn_bytes(&sink);
        assert!(
            out.contains("\x1b[10;16H"),
            "cursor must map to the scaled grid: {out:?}"
        );
    }
}
