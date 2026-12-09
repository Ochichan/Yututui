use std::io;

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncReadExt};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoundedLine {
    Line,
    TooLarge,
    Eof,
}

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

/// Appends into `line` without clearing it; clean EOF returns `Ok(BoundedLine::Eof)`.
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
