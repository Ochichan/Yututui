use std::cell::RefCell;
use std::convert::Infallible;
use std::io::{self, Write};
use std::sync::atomic::AtomicU8;
use std::sync::{Arc, Mutex};

use ratatui::backend::{Backend, ClearType, CrosstermBackend, TestBackend, WindowSize};
use ratatui::buffer::Cell;
use ratatui::layout::{Position, Rect, Size};
use ratatui::widgets::Paragraph;
use ratatui::{Terminal, TerminalOptions, Viewport};

use super::{
    ACTIVE_KEYBOARD_KITTY, ACTIVE_KEYBOARD_NONE, ACTIVE_KEYBOARD_WIN32, DISABLE_WIN32_INPUT,
    ENABLE_WIN32_INPUT, ImeScrubResult, disable_keyboard_input_with,
    draw_frame_after_explicit_clear, draw_frame_inner, draw_frame_with_output,
    scrub_ime_preedit_with_output, select_keyboard_input_mode, write_win32_input_sequence,
};
#[cfg(unix)]
use super::{enable_kitty_keyboard_with_state, restore_terminal_state_with, run_bounded_restore};
use crate::terminal_keyboard::{KeyboardInputMode, KeyboardInputPlan};
use crate::zoom::{ZoomBackend, ZoomHandle, ZoomMode};

// Asserts the Kitty push/pop bytes directly. On Windows the console, not the writer, decides
// between ANSI bytes and the winapi fallback, and the legacy console reports the pop as
// Unsupported, so those byte assertions only describe Unix behavior.
#[cfg(unix)]
#[test]
fn failed_keyboard_enable_flush_keeps_the_marker_for_restore() {
    struct FlushFailWriter {
        bytes: Vec<u8>,
        fail_flush: bool,
    }
    impl Write for FlushFailWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.bytes.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            if self.fail_flush {
                Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "synthetic flush deadline",
                ))
            } else {
                Ok(())
            }
        }
    }
    let active = AtomicU8::new(ACTIVE_KEYBOARD_NONE);
    let mut output = FlushFailWriter {
        bytes: Vec::new(),
        fail_flush: true,
    };
    assert!(!enable_kitty_keyboard_with_state(&active, &mut output));
    assert_eq!(
        active.load(std::sync::atomic::Ordering::Acquire),
        ACTIVE_KEYBOARD_KITTY
    );

    output.fail_flush = false;
    disable_keyboard_input_with(&active, &mut output).unwrap();
    let bytes = String::from_utf8(output.bytes).unwrap();
    assert!(bytes.contains("\x1b[>7u"), "missing Kitty push: {bytes:?}");
    assert!(bytes.contains("\x1b[<1u"), "missing Kitty pop: {bytes:?}");
}

#[cfg(unix)]
#[test]
fn concurrent_keyboard_cleanup_claim_prevents_a_duplicate_kitty_pop() {
    struct BlockingWriter {
        bytes: Arc<Mutex<Vec<u8>>>,
        entered: Option<std::sync::mpsc::SyncSender<()>>,
        release: std::sync::mpsc::Receiver<()>,
    }

    impl Write for BlockingWriter {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if let Some(entered) = self.entered.take() {
                entered.send(()).unwrap();
                self.release.recv().unwrap();
            }
            self.bytes.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let keyboard = Arc::new(AtomicU8::new(ACTIVE_KEYBOARD_KITTY));
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let (entered_tx, entered_rx) = std::sync::mpsc::sync_channel(1);
    let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
    let worker_keyboard = Arc::clone(&keyboard);
    let worker_bytes = Arc::clone(&bytes);
    let worker = std::thread::spawn(move || {
        disable_keyboard_input_with(
            worker_keyboard.as_ref(),
            &mut BlockingWriter {
                bytes: worker_bytes,
                entered: Some(entered_tx),
                release: release_rx,
            },
        )
    });

    entered_rx.recv().unwrap();
    let mut takeover_output = Vec::new();
    let takeover = disable_keyboard_input_with(keyboard.as_ref(), &mut takeover_output)
        .expect_err("a takeover must wait for the claimed cleanup command");
    assert_eq!(takeover.kind(), io::ErrorKind::WouldBlock);
    assert!(takeover_output.is_empty());

    release_tx.send(()).unwrap();
    worker.join().unwrap().unwrap();
    assert_eq!(*bytes.lock().unwrap(), b"\x1b[<1u");
    assert_eq!(
        keyboard.load(std::sync::atomic::Ordering::Acquire),
        ACTIVE_KEYBOARD_NONE
    );
}

#[cfg(unix)]
#[test]
fn restore_reports_output_failure_but_still_attempts_raw_mode_and_later_controls() {
    struct FailingWriter {
        attempts: usize,
    }

    impl Write for FailingWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            self.attempts += 1;
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "synthetic bounded restore timeout",
            ))
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let keyboard = AtomicU8::new(ACTIVE_KEYBOARD_KITTY);
    let mut output = FailingWriter { attempts: 0 };
    let mut raw_mode_attempted = false;
    let error = restore_terminal_state_with(&keyboard, &mut output, true, true, || {
        raw_mode_attempted = true;
        Ok(())
    })
    .unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(raw_mode_attempted);
    assert_eq!(
        keyboard.load(std::sync::atomic::Ordering::Acquire),
        ACTIVE_KEYBOARD_KITTY,
        "a failed control write must preserve the cleanup obligation"
    );
    assert!(
        output.attempts >= 6,
        "restore stopped after its first failed control write"
    );
}

#[cfg(unix)]
#[test]
fn raw_mode_restore_cannot_hold_the_caller_past_its_wall_clock_budget() {
    // The contract is that the caller returns without waiting for the worker, so the two
    // durations only need to be far enough apart to tell those cases apart. They used to be
    // 200 ms and a 150 ms assertion, which left 50 ms for thread spawn plus a channel wait to
    // land in — under load on a shared CI runner that slipped and failed the test. Keep the
    // budget small and move the worker far away instead: passing still proves the caller did
    // not wait for it, with room for a scheduler that is not paying attention.
    const WORKER: std::time::Duration = std::time::Duration::from_secs(4);
    const CALLER_LIMIT: std::time::Duration = std::time::Duration::from_secs(2);

    let started = std::time::Instant::now();
    let error = run_bounded_restore(
        "synthetic blocked raw-mode restore",
        std::time::Duration::from_millis(25),
        || {
            std::thread::sleep(WORKER);
            Ok(())
        },
    )
    .unwrap_err();

    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(
        started.elapsed() < CALLER_LIMIT,
        "bounded restore waited for its blocked worker: returned after {:?}",
        started.elapsed()
    );
}

#[test]
fn native_and_legacy_plans_do_not_run_unnecessary_protocol_operations() {
    let calls = RefCell::new(0);
    let native = select_keyboard_input_mode(
        KeyboardInputPlan::for_test(true, true, true),
        || {
            *calls.borrow_mut() += 1;
            true
        },
        || {
            *calls.borrow_mut() += 1;
            true
        },
        || {
            *calls.borrow_mut() += 1;
            true
        },
    );
    assert_eq!(native, KeyboardInputMode::Native);
    assert_eq!(*calls.borrow(), 0);

    let legacy = select_keyboard_input_mode(
        KeyboardInputPlan::for_test(false, false, false),
        || {
            *calls.borrow_mut() += 1;
            true
        },
        || {
            *calls.borrow_mut() += 1;
            true
        },
        || {
            *calls.borrow_mut() += 1;
            true
        },
    );
    assert_eq!(legacy, KeyboardInputMode::Legacy);
    assert_eq!(*calls.borrow(), 0);
}

#[test]
fn keyboard_protocol_cleanup_emits_the_matching_inverse_once() {
    // The legacy Windows console has no progressive-enhancement support, so popping the Kitty
    // flags is reported as Unsupported there. The cleanup contract under test is the state
    // transition and the WIN32 inverse below, both of which still have to hold.
    fn expect_cleanup(result: io::Result<()>) {
        match result {
            Ok(()) => {}
            Err(error) if cfg!(windows) && error.kind() == io::ErrorKind::Unsupported => {}
            Err(error) => panic!("unexpected keyboard cleanup failure: {error}"),
        }
    }

    let kitty = AtomicU8::new(ACTIVE_KEYBOARD_KITTY);
    let mut kitty_output = Vec::new();
    expect_cleanup(disable_keyboard_input_with(&kitty, &mut kitty_output));
    expect_cleanup(disable_keyboard_input_with(&kitty, &mut kitty_output));
    assert_eq!(
        kitty.load(std::sync::atomic::Ordering::Relaxed),
        ACTIVE_KEYBOARD_NONE
    );
    // On Windows the console — not the writer — decides between ANSI bytes and the winapi
    // fallback (`Command::is_ansi_code_supported`), so a headless runner captures nothing.
    #[cfg(not(windows))]
    assert_eq!(kitty_output, b"\x1b[<1u");
    #[cfg(windows)]
    assert!(kitty_output.is_empty() || kitty_output == b"\x1b[<1u");

    let win32 = AtomicU8::new(ACTIVE_KEYBOARD_WIN32);
    let mut win32_output = Vec::new();
    disable_keyboard_input_with(&win32, &mut win32_output).unwrap();
    disable_keyboard_input_with(&win32, &mut win32_output).unwrap();
    assert_eq!(
        win32.load(std::sync::atomic::Ordering::Relaxed),
        ACTIVE_KEYBOARD_NONE
    );
    assert_eq!(win32_output, DISABLE_WIN32_INPUT);
}

#[test]
fn win32_input_mode_uses_dec_private_mode_9001() {
    let mut output = Vec::new();
    write_win32_input_sequence(&mut output, ENABLE_WIN32_INPUT).unwrap();
    write_win32_input_sequence(&mut output, DISABLE_WIN32_INPUT).unwrap();
    assert_eq!(output, b"\x1b[?9001h\x1b[?9001l");
}

/// Shared byte sink: the terminal backend and synchronized-update writer use clones so tests
/// observe their real interleaving in one stream.
#[derive(Clone, Default)]
struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

impl CaptureWriter {
    fn clear(&self) {
        self.0.lock().unwrap().clear();
    }

    fn bytes(&self) -> Vec<u8> {
        self.0.lock().unwrap().clone()
    }
}

impl Write for CaptureWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct IoTestBackend {
    inner: TestBackend,
    draw_calls: usize,
    clear_calls: usize,
    flush_calls: usize,
}

impl IoTestBackend {
    fn new(width: u16, height: u16) -> Self {
        Self {
            inner: TestBackend::new(width, height),
            draw_calls: 0,
            clear_calls: 0,
            flush_calls: 0,
        }
    }

    fn resize(&mut self, width: u16, height: u16) {
        self.inner.resize(width, height);
    }

    fn reset_operations(&mut self) {
        self.draw_calls = 0;
        self.clear_calls = 0;
        self.flush_calls = 0;
    }

    fn into_io<T>(result: Result<T, Infallible>) -> io::Result<T> {
        match result {
            Ok(value) => Ok(value),
            Err(error) => match error {},
        }
    }
}

impl Backend for IoTestBackend {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        self.draw_calls += 1;
        Self::into_io(self.inner.draw(content))
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        Self::into_io(self.inner.hide_cursor())
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        Self::into_io(self.inner.show_cursor())
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        Self::into_io(self.inner.get_cursor_position())
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        Self::into_io(self.inner.set_cursor_position(position))
    }

    fn clear(&mut self) -> io::Result<()> {
        self.clear_calls += 1;
        Self::into_io(self.inner.clear())
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        self.clear_calls += 1;
        Self::into_io(self.inner.clear_region(clear_type))
    }

    fn size(&self) -> io::Result<Size> {
        Self::into_io(self.inner.size())
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        Self::into_io(self.inner.window_size())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_calls += 1;
        Self::into_io(self.inner.flush())
    }
}

fn capture_terminal(percent: u16) -> (Terminal<ZoomBackend<CaptureWriter>>, CaptureWriter) {
    let sink = CaptureWriter::default();
    let zoom = ZoomHandle::default();
    zoom.set_mode(ZoomMode::Osc66);
    zoom.set(percent);
    let backend = ZoomBackend::new(CrosstermBackend::new(sink.clone()), zoom);
    let terminal = Terminal::with_options(
        backend,
        TerminalOptions {
            viewport: Viewport::Fixed(Rect::new(0, 0, 5, 1)),
        },
    )
    .unwrap();
    (terminal, sink)
}

fn render_text(frame: &mut ratatui::Frame, text: &'static str) {
    frame.render_widget(Paragraph::new(text), frame.area());
}

#[test]
fn ime_fast_path_matches_unchanged_full_draw_bytes_with_and_without_sync() {
    for (percent, synchronized) in [100, 200]
        .into_iter()
        .flat_map(|percent| [false, true].map(move |synchronized| (percent, synchronized)))
    {
        let (mut full, full_sink) = capture_terminal(percent);
        let mut full_output = full_sink.clone();
        draw_frame_with_output(&mut full, &mut full_output, false, false, |frame| {
            render_text(frame, "abc");
        })
        .unwrap();
        full_sink.clear();
        draw_frame_with_output(&mut full, &mut full_output, synchronized, false, |frame| {
            render_text(frame, "abc")
        })
        .unwrap();
        let expected = full_sink.bytes();

        let (mut fast, fast_sink) = capture_terminal(percent);
        let mut fast_output = fast_sink.clone();
        draw_frame_with_output(&mut fast, &mut fast_output, false, false, |frame| {
            render_text(frame, "abc");
        })
        .unwrap();
        fast_sink.clear();
        assert_eq!(
            scrub_ime_preedit_with_output(&mut fast, &mut fast_output, synchronized, false,)
                .unwrap(),
            ImeScrubResult::Fast
        );
        let actual = fast_sink.bytes();

        assert!(!expected.is_empty());
        assert_eq!(
            actual, expected,
            "percent={percent}, synchronized={synchronized}"
        );
    }
}

#[test]
fn resize_is_reported_without_output_before_synced_full_draw_autoresizes() {
    let mut terminal = Terminal::new(IoTestBackend::new(5, 1)).unwrap();
    draw_frame_inner(&mut terminal, |frame| render_text(frame, "abc")).unwrap();
    terminal.backend_mut().resize(7, 2);
    terminal.backend_mut().reset_operations();
    let area_before = terminal.get_frame().area();
    let mut output = Vec::new();

    assert_eq!(
        scrub_ime_preedit_with_output(&mut terminal, &mut output, true, true).unwrap(),
        ImeScrubResult::Resized
    );
    assert!(output.is_empty());
    assert_eq!(terminal.get_frame().area(), area_before);
    assert_eq!(terminal.backend().draw_calls, 0);
    assert_eq!(terminal.backend().clear_calls, 0);
    assert_eq!(terminal.backend().flush_calls, 0);

    draw_frame_with_output(&mut terminal, &mut output, true, false, |frame| {
        render_text(frame, "changed")
    })
    .unwrap();
    assert_eq!(terminal.get_frame().area(), Rect::new(0, 0, 7, 2));
    assert_eq!(terminal.backend().clear_calls, 1);
    assert!(terminal.backend().draw_calls > 0);
    assert!(terminal.backend().flush_calls > 0);
    assert_eq!(output, b"\x1b[?2026h\x1b[?2026l");
}

struct CursorQueryPanicBackend(TestBackend);

impl Backend for CursorQueryPanicBackend {
    type Error = Infallible;

    fn draw<'a, I>(&mut self, content: I) -> Result<(), Self::Error>
    where
        I: Iterator<Item = (u16, u16, &'a Cell)>,
    {
        self.0.draw(content)
    }

    fn hide_cursor(&mut self) -> Result<(), Self::Error> {
        self.0.hide_cursor()
    }

    fn show_cursor(&mut self) -> Result<(), Self::Error> {
        self.0.show_cursor()
    }

    fn get_cursor_position(&mut self) -> Result<Position, Self::Error> {
        panic!("cursor position must not be queried")
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> Result<(), Self::Error> {
        self.0.set_cursor_position(position)
    }

    fn clear(&mut self) -> Result<(), Self::Error> {
        self.0.clear()
    }

    fn clear_region(&mut self, clear_type: ClearType) -> Result<(), Self::Error> {
        self.0.clear_region(clear_type)
    }

    fn size(&self) -> Result<Size, Self::Error> {
        self.0.size()
    }

    fn window_size(&mut self) -> Result<WindowSize, Self::Error> {
        self.0.window_size()
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        self.0.flush()
    }
}

#[test]
fn explicit_clear_draw_does_not_query_cursor_position() {
    let backend = CursorQueryPanicBackend(TestBackend::new(5, 1));
    let mut terminal = ratatui::Terminal::new(backend).unwrap();

    draw_frame_after_explicit_clear(&mut terminal, |frame| {
        frame.render_widget(Paragraph::new("abc"), frame.area());
    })
    .unwrap();

    terminal.backend().0.assert_buffer_lines(["abc  "]);
}
