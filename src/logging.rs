//! Non-blocking file tracing; never write to stdout/stderr while the TUI owns the terminal.

use std::path::Path;
use std::str::FromStr;
use std::sync::OnceLock;

use tracing_appender::non_blocking::{ErrorCounter, NonBlocking, NonBlockingBuilder, WorkerGuard};
use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::prelude::*;

/// Overrides upstream's 128,000-line default so diagnostic bursts stay bounded and lossy.
const BUFFERED_LINES_LIMIT: usize = 512;

static DROPPED_LINES: OnceLock<ErrorCounter> = OnceLock::new();

pub fn init(dir: &Path) -> Option<WorkerGuard> {
    init_named(dir, "yututui.log")
}

pub fn init_named(dir: &Path, file_name: &str) -> Option<WorkerGuard> {
    let appender = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix(file_name)
        .max_log_files(7)
        .build(dir)
        .ok()?;
    let (writer, guard) = non_blocking_writer(appender);
    let error_counter = writer.error_counter();

    let filter = std::env::var("RUST_LOG")
        .ok()
        .and_then(|raw| Targets::from_str(&raw).ok())
        .unwrap_or_else(|| Targets::new().with_default(LevelFilter::INFO));

    let layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        .with_target(false)
        .with_filter(filter);
    let ok = tracing_subscriber::registry()
        .with(layer)
        .try_init()
        .is_ok();

    if ok {
        let _ = DROPPED_LINES.set(error_counter);
        Some(guard)
    } else {
        None
    }
}

pub fn dropped_lines() -> usize {
    DROPPED_LINES.get().map_or(0, ErrorCounter::dropped_lines)
}

fn non_blocking_writer<T>(writer: T) -> (NonBlocking, WorkerGuard)
where
    T: std::io::Write + Send + 'static,
{
    NonBlockingBuilder::default()
        .buffered_lines_limit(BUFFERED_LINES_LIMIT)
        .lossy(true)
        .finish(writer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::{Arc, Condvar, Mutex, mpsc};
    use std::time::Duration;

    struct StalledWriter {
        entered: mpsc::SyncSender<()>,
        released: Arc<(Mutex<bool>, Condvar)>,
    }

    impl Write for StalledWriter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let _ = self.entered.try_send(());
            let (lock, ready) = &*self.released;
            let mut released = lock.lock().unwrap();
            while !*released {
                released = ready.wait(released).unwrap();
            }
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn stalled_writer_drops_after_bounded_queue_without_blocking_producer() {
        let (entered_tx, entered_rx) = mpsc::sync_channel(1);
        let released = Arc::new((Mutex::new(false), Condvar::new()));
        let (mut writer, guard) = non_blocking_writer(StalledWriter {
            entered: entered_tx,
            released: Arc::clone(&released),
        });
        let dropped = writer.error_counter();

        writer.write_all(b"worker-stalls-here\n").unwrap();
        entered_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("logging worker entered the stalled sink");
        for _ in 0..=BUFFERED_LINES_LIMIT {
            writer.write_all(b"queued\n").unwrap();
        }
        assert_eq!(dropped.dropped_lines(), 1);

        let (lock, ready) = &*released;
        *lock.lock().unwrap() = true;
        ready.notify_all();
        drop(guard);
    }
}
