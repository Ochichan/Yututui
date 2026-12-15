use std::io;
use std::time::Duration;

use reqwest::header::{CONTENT_ENCODING, CONTENT_TYPE};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use tokio::sync::watch;

use crate::playback_target::PlaybackRouteError;

use super::MAX_SAFE_HEADER_BYTES;

const MAX_REQUEST_HEADER_BYTES: usize = 16 * 1024;
const MAX_REQUEST_HEADER_LINE_BYTES: usize = 8 * 1024;
const MAX_REQUEST_HEADERS: usize = 64;
const RESPONSE_HEADER_TIMEOUT: Duration = Duration::from_secs(5);
const TOKEN_BYTES: usize = 32;
const TOKEN_HEX_BYTES: usize = TOKEN_BYTES * 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RequestMethod {
    Head,
    Get,
}

pub(super) struct ParsedRequest {
    pub(super) method: RequestMethod,
    pub(super) token: String,
    pub(super) raw_range: Option<String>,
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn write_cached_headers(
    stream: &mut TcpStream,
    code: u16,
    reason: &'static str,
    start: u64,
    end: u64,
    total: u64,
    content_len: u64,
    content_type: Option<&str>,
    revoked_rx: &mut watch::Receiver<bool>,
    idle_timeout: Duration,
) -> Result<(), ()> {
    let mut header = format!(
        "HTTP/1.1 {code} {reason}\r\nConnection: close\r\nAccept-Ranges: bytes\r\nContent-Length: {content_len}\r\n"
    );
    if code == 206 {
        header.push_str(&format!("Content-Range: bytes {start}-{end}/{total}\r\n"));
    }
    if let Some(ct) = content_type {
        header.push_str("Content-Type: ");
        header.push_str(ct);
        header.push_str("\r\n");
    }
    header.push_str("\r\n");
    write_slice_with_timeout(stream, header.as_bytes(), revoked_rx, idle_timeout).await
}

pub(super) async fn write_slice_with_timeout(
    stream: &mut TcpStream,
    slice: &[u8],
    revoked_rx: &mut watch::Receiver<bool>,
    idle_timeout: Duration,
) -> Result<(), ()> {
    if *revoked_rx.borrow_and_update() {
        return Err(());
    }
    let idle = tokio::time::sleep(idle_timeout);
    tokio::pin!(idle);
    tokio::select! {
        _ = revoked_rx.changed() => Err(()),
        _ = &mut idle => Err(()),
        result = stream.write_all(slice) => result.map_err(|_| ()),
    }
}

/// Resolves when the downstream client closes or resets the TCP connection.
pub(super) async fn wait_downstream_closed(stream: &TcpStream) {
    let mut byte = [0u8; 1];
    loop {
        match stream.peek(&mut byte).await {
            Ok(0) => return,
            Ok(_) => std::future::pending::<()>().await,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        }
    }
}

pub(super) async fn read_request(
    stream: &mut TcpStream,
    expected_port: u16,
) -> Result<ParsedRequest, (u16, &'static str)> {
    let mut bytes = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    loop {
        if bytes.len() >= MAX_REQUEST_HEADER_BYTES {
            return Err((431, "Request Header Fields Too Large"));
        }
        let remaining = MAX_REQUEST_HEADER_BYTES - bytes.len();
        let read_cap = remaining.min(chunk.len());
        let count = stream
            .read(&mut chunk[..read_cap])
            .await
            .map_err(|_| (400, "Bad Request"))?;
        if count == 0 {
            return Err((400, "Bad Request"));
        }
        bytes.extend_from_slice(&chunk[..count]);
        if bytes.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    if !bytes.is_ascii() {
        return Err((400, "Bad Request"));
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| (400, "Bad Request"))?;
    let mut lines = text.split("\r\n");
    let mut req_line = lines
        .next()
        .ok_or((400, "Bad Request"))?
        .split_ascii_whitespace();
    let method = match req_line.next() {
        Some("GET") => RequestMethod::Get,
        Some("HEAD") => RequestMethod::Head,
        Some(_) => return Err((405, "Method Not Allowed")),
        None => return Err((400, "Bad Request")),
    };
    let path = req_line.next().ok_or((400, "Bad Request"))?;
    let version = req_line.next();
    if !matches!(version, Some("HTTP/1.1" | "HTTP/1.0")) || req_line.next().is_some() {
        return Err((400, "Bad Request"));
    }
    let token = path
        .strip_prefix("/stream/")
        .filter(|token| {
            token.len() == TOKEN_HEX_BYTES
                && token.bytes().all(|byte| byte.is_ascii_hexdigit())
                && !path.contains('?')
                && !path.contains('#')
        })
        .ok_or((404, "Not Found"))?
        .to_owned();
    let mut host_seen = false;
    let mut raw_range = None;
    let mut header_count = 0usize;
    for line in lines {
        if line.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_REQUEST_HEADERS || line.len() > MAX_REQUEST_HEADER_LINE_BYTES {
            return Err((431, "Request Header Fields Too Large"));
        }
        let (name, value) = line.split_once(':').ok_or((400, "Bad Request"))?;
        let value = value.trim();
        if name.eq_ignore_ascii_case("host") {
            if host_seen || !host_is_loopback(value, expected_port) {
                return Err((400, "Bad Request"));
            }
            host_seen = true;
        } else if name.eq_ignore_ascii_case("range") {
            if raw_range.is_some() {
                return Err((400, "Bad Request"));
            }
            raw_range = Some(value.to_owned());
        }
    }
    if !host_seen {
        return Err((400, "Bad Request"));
    }
    Ok(ParsedRequest {
        method,
        token,
        raw_range,
    })
}

fn host_is_loopback(value: &str, expected_port: u16) -> bool {
    value
        .split_once(':')
        .is_some_and(|(host, port)| host == "127.0.0.1" && port.parse::<u16>() == Ok(expected_port))
}

pub(super) fn safe_header(
    headers: &reqwest::header::HeaderMap,
    name: reqwest::header::HeaderName,
) -> Option<String> {
    let value = headers.get(name)?.to_str().ok()?;
    (value.len() <= MAX_SAFE_HEADER_BYTES && !value.bytes().any(|b| b.is_ascii_control()))
        .then(|| value.to_owned())
}

pub(super) fn has_non_identity_content_encoding(headers: &reqwest::header::HeaderMap) -> bool {
    headers.get_all(CONTENT_ENCODING).iter().any(|value| {
        value.to_str().map_or(true, |raw| {
            let trimmed = raw.trim();
            !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("identity")
        })
    })
}

pub(super) fn structured_error_content_type(headers: &reqwest::header::HeaderMap) -> bool {
    let Some(ct) = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or(v).trim().to_ascii_lowercase())
    else {
        return false;
    };
    ct == "application/json"
        || ct.ends_with("+json")
        || ct == "application/xml"
        || ct.ends_with("+xml")
        || matches!(ct.as_str(), "text/xml" | "text/html")
}

pub(super) fn is_manifest_content_type(headers: &reqwest::header::HeaderMap) -> bool {
    let Some(ct) = headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or(v).trim().to_ascii_lowercase())
    else {
        return false;
    };
    ct.contains("mpegurl")
        || ct.contains("dash+xml")
        || matches!(ct.as_str(), "audio/x-scpls" | "application/pls+xml")
}

pub(super) async fn write_temporary_redirect(
    mut stream: TcpStream,
    location: &str,
) -> io::Result<()> {
    if location.is_empty() || location.bytes().any(|b| b.is_ascii_control()) {
        return write_empty_response(stream, 502, "Bad Gateway").await;
    }
    let response = format!(
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let _ = tokio::time::timeout(RESPONSE_HEADER_TIMEOUT, async {
        stream.write_all(response.as_bytes()).await?;
        stream.shutdown().await
    })
    .await;
    Ok(())
}

pub(super) async fn write_empty_response(
    mut stream: TcpStream,
    status: u16,
    reason: &'static str,
) -> io::Result<()> {
    let response =
        format!("HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    let _ = tokio::time::timeout(RESPONSE_HEADER_TIMEOUT, async {
        stream.write_all(response.as_bytes()).await?;
        stream.shutdown().await
    })
    .await;
    Ok(())
}

pub(super) fn random_token() -> Result<String, PlaybackRouteError> {
    let mut bytes = [0u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes)
        .map_err(|_| PlaybackRouteError::new("secure_random_unavailable"))?;
    let mut token = String::with_capacity(TOKEN_HEX_BYTES);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for byte in bytes {
        token.push(char::from(HEX[usize::from(byte >> 4)]));
        token.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    Ok(token)
}
