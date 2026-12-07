//! Shared low-level async I/O helpers.
//!
//! One canonical bounded line reader for every newline-framed control stream we consume
//! (the remote one-shot/session protocol and the mpv JSON IPC socket). Byte-at-a-time so a
//! hostile or buggy peer can never make us buffer more than the cap before a `\n` arrives;
//! cheap in practice because every caller wraps the stream in a `BufReader`, so each read
//! is a buffer copy, not a syscall.

use std::io;

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt};

/// Outcome of [`read_bounded_line`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundedLine {
    /// A full `\n`-terminated line was appended to the buffer (the `\n` is included).
    Line,
    /// The buffer reached `max_bytes` before a newline arrived — treat the peer as
    /// misbehaving and tear the connection down. The buffer holds the oversized prefix.
    TooLarge,
    /// The stream hit EOF before a newline (zero or more bytes may already be buffered).
    Eof,
}

/// Fast buffered variant of [`read_bounded_line`]: scans `fill_buf()` slices for `\n`
/// directly instead of polling one byte per iteration, while preserving the exact
/// `max_bytes + 1` cap and leaving any post-newline bytes intact in the `BufReader`.
pub async fn read_bounded_line_buf<R: AsyncBufRead + Unpin>(
    reader: &mut R,
    line: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<BoundedLine> {
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(BoundedLine::Eof);
        }
        let budget = max_bytes.saturating_add(1).saturating_sub(line.len());
        if budget == 0 {
            return Ok(BoundedLine::TooLarge);
        }
        let scan_len = available.len().min(budget);
        if let Some(pos) = available[..scan_len].iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            line.extend_from_slice(&available[..take]);
            reader.consume(take);
            return Ok(if line.len() > max_bytes {
                BoundedLine::TooLarge
            } else {
                BoundedLine::Line
            });
        }
        line.extend_from_slice(&available[..scan_len]);
        reader.consume(scan_len);
        if line.len() > max_bytes {
            return Ok(BoundedLine::TooLarge);
        }
    }
}

/// Read one `\n`-terminated line into `line`, refusing to grow it past `max_bytes`.
///
/// `line` is NOT cleared — callers reuse the allocation and clear between reads. Returns an
/// `io::Error` only for a genuine transport error; a clean EOF is [`BoundedLine::Eof`], not
/// an error, so each caller decides whether EOF is normal (mpv closing) or fatal (a remote
/// peer vanishing mid-request).
pub async fn read_bounded_line<R: AsyncRead + Unpin>(
    reader: &mut R,
    line: &mut Vec<u8>,
    max_bytes: usize,
) -> io::Result<BoundedLine> {
    let mut byte = [0u8; 1];
    loop {
        let n = reader.read(&mut byte).await?;
        if n == 0 {
            return Ok(BoundedLine::Eof);
        }
        line.push(byte[0]);
        if line.len() > max_bytes {
            return Ok(BoundedLine::TooLarge);
        }
        if byte[0] == b'\n' {
            return Ok(BoundedLine::Line);
        }
    }
}
