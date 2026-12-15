use std::io;
use std::net::IpAddr;
use std::time::Duration;

use futures::StreamExt as _;
use reqwest::header::{
    ACCEPT_ENCODING, ACCEPT_RANGES, CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE,
    IF_RANGE, LOCATION, RANGE,
};
use tokio::io::AsyncWriteExt as _;
use tokio::net::TcpStream;
use tokio::sync::watch;

use super::server::{FetchError, ProxyInner, RouteInner};
use super::wire::{
    RequestMethod, is_manifest_content_type, safe_header, wait_downstream_closed,
    write_cached_headers, write_slice_with_timeout, write_temporary_redirect,
};
use super::{ParsedContentRange, is_valid_content_range_header};

const MAX_REDIRECTS: usize = 5;
const INITIAL_BODY_CAP_BYTES: usize = 64 * 1024;

/// Connect-time DNS resolver that enforces the public-destination IP policy on every upstream
/// connection and redirect hop, closing DNS-rebinding TOCTOU windows.
pub(super) struct PublicDestinationResolver;

impl reqwest::dns::Resolve for PublicDestinationResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let resolved = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)?;
            let mut addrs = Vec::new();
            for addr in resolved {
                if crate::playback_target::is_blocked_playable_ip(addr.ip()) {
                    return Err(Box::new(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "blocked non-public upstream IP",
                    ))
                        as Box<dyn std::error::Error + Send + Sync>);
                }
                addrs.push(addr);
            }
            if addrs.is_empty() {
                return Err(Box::new(io::Error::new(
                    io::ErrorKind::NotFound,
                    "upstream host resolved to no addresses",
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            let iter: reqwest::dns::Addrs = Box::new(addrs.into_iter());
            Ok(iter)
        })
    }
}

fn literal_ip_is_blocked(url: &reqwest::Url) -> bool {
    let Some(host) = url.host_str() else {
        return true;
    };
    let trimmed = host.trim_end_matches('.');
    let ip_str = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    ip_str
        .parse::<IpAddr>()
        .is_ok_and(crate::playback_target::is_blocked_playable_ip)
}

pub(super) async fn send_upstream_request(
    inner: &ProxyInner,
    route: &RouteInner,
    method: reqwest::Method,
    range: Option<String>,
    if_range: Option<&str>,
    downstream: &TcpStream,
    revoked_rx: &mut watch::Receiver<bool>,
) -> Result<reqwest::Response, FetchError> {
    if *revoked_rx.borrow_and_update() {
        return Err(FetchError::Revoked);
    }
    let mut url = route.upstream_url().clone();
    if !inner.config().allow_loopback_upstream && literal_ip_is_blocked(&url) {
        return Err(FetchError::Gateway);
    }
    for _ in 0..=MAX_REDIRECTS {
        if *revoked_rx.borrow_and_update() {
            return Err(FetchError::Revoked);
        }
        route.record_upstream_request();
        let mut req = inner
            .client()
            .request(method.clone(), url.clone())
            .header(ACCEPT_ENCODING, "identity");
        if let Some(range) = &range {
            req = req.header(RANGE, range.as_str());
        }
        if let Some(if_range) = if_range {
            req = req.header(IF_RANGE, if_range);
        }
        let send = req.send();
        tokio::pin!(send);
        let timeout = tokio::time::sleep(inner.config().upstream_timeout);
        tokio::pin!(timeout);
        let response = tokio::select! {
            _ = revoked_rx.changed() => return Err(FetchError::Revoked),
            _ = wait_downstream_closed(downstream) => return Err(FetchError::ClientClosed),
            _ = &mut timeout => return Err(FetchError::Timeout),
            result = &mut send => result.map_err(|_| FetchError::Gateway)?,
        };
        if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            return Ok(response);
        }
        let Some(location) = response
            .headers()
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
        else {
            return Err(FetchError::Gateway);
        };
        let next = url.join(location).map_err(|_| FetchError::Gateway)?;
        if inner.config().allow_loopback_upstream {
            if !matches!(next.scheme(), "http" | "https")
                || !next.username().is_empty()
                || next.password().is_some()
                || !next.host_str().is_some_and(|h| {
                    matches!(
                        h.trim_end_matches('.').to_ascii_lowercase().as_str(),
                        "127.0.0.1" | "localhost" | "::1" | "[::1]"
                    )
                })
            {
                return Err(FetchError::Gateway);
            }
            url = next;
        } else {
            let validate = crate::playback_target::validate_single_hop_destination(next.as_str());
            tokio::pin!(validate);
            url = tokio::select! {
                _ = revoked_rx.changed() => return Err(FetchError::Revoked),
                _ = wait_downstream_closed(downstream) => return Err(FetchError::ClientClosed),
                _ = &mut timeout => return Err(FetchError::Timeout),
                result = &mut validate => result.map_err(|_| FetchError::Gateway)?,
            };
        }
    }
    Err(FetchError::Gateway)
}

pub(super) async fn read_exact_upstream_body(
    response: reqwest::Response,
    expected_len: u64,
    downstream: &TcpStream,
    revoked_rx: &mut watch::Receiver<bool>,
    idle_timeout: Duration,
) -> Result<Vec<u8>, FetchError> {
    if *revoked_rx.borrow_and_update() {
        return Err(FetchError::Revoked);
    }
    let cap = usize::try_from(expected_len).map_err(|_| FetchError::Gateway)?;
    let mut out = Vec::with_capacity(cap.min(INITIAL_BODY_CAP_BYTES));
    let mut stream = response.bytes_stream();
    loop {
        let idle = tokio::time::sleep(idle_timeout);
        tokio::pin!(idle);
        tokio::select! {
            _ = revoked_rx.changed() => return Err(FetchError::Revoked),
            _ = wait_downstream_closed(downstream) => return Err(FetchError::ClientClosed),
            _ = &mut idle => return Err(FetchError::Timeout),
            chunk = stream.next() => match chunk {
                Some(Ok(bytes)) => {
                    if out.len().saturating_add(bytes.len()) > cap {
                        return Err(FetchError::Gateway);
                    }
                    out.extend_from_slice(&bytes);
                }
                Some(Err(_)) => return Err(FetchError::Gateway),
                None => break,
            }
        }
    }
    if out.len() as u64 != expected_len {
        return Err(FetchError::Gateway);
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn write_direct_partial_body(
    mut stream: TcpStream,
    cr: ParsedContentRange,
    content_type: Option<&str>,
    body: &[u8],
    route: &RouteInner,
    revoked_rx: &mut watch::Receiver<bool>,
    idle_timeout: Duration,
) -> io::Result<()> {
    if write_cached_headers(
        &mut stream,
        206,
        "Partial Content",
        cr.start,
        cr.end,
        cr.total,
        body.len() as u64,
        content_type,
        revoked_rx,
        idle_timeout,
    )
    .await
    .is_err()
    {
        return Ok(());
    }
    if write_slice_with_timeout(&mut stream, body, revoked_rx, idle_timeout)
        .await
        .is_ok()
    {
        route.record_served_bytes(body.len() as u64);
    }
    let _ = stream.shutdown().await;
    Ok(())
}

pub(super) async fn forward_upstream_response(
    mut downstream: TcpStream,
    upstream: reqwest::Response,
    method: RequestMethod,
    route: &RouteInner,
    revoked_rx: &mut watch::Receiver<bool>,
    body_idle_timeout: Duration,
) -> io::Result<()> {
    let status = upstream.status();
    if status.is_success() && is_manifest_content_type(upstream.headers()) {
        let target = upstream.url().as_str().to_owned();
        drop(upstream);
        return write_temporary_redirect(downstream, &target).await;
    }
    let code = status.as_u16();
    let reason = status.canonical_reason().unwrap_or("Unknown");
    let omit_body = method == RequestMethod::Head || matches!(code, 204 | 304 | 416);
    let mut header = format!("HTTP/1.1 {code} {reason}\r\nConnection: close\r\n");
    if let Some(ct) = safe_header(upstream.headers(), CONTENT_TYPE) {
        header.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    if let Some(ce) = safe_header(upstream.headers(), CONTENT_ENCODING) {
        header.push_str(&format!("Content-Encoding: {ce}\r\n"));
    }
    if code == 416 {
        header.push_str("Content-Length: 0\r\n");
    } else if let Some(cl) =
        safe_header(upstream.headers(), CONTENT_LENGTH).filter(|v| v.parse::<u64>().is_ok())
    {
        header.push_str(&format!("Content-Length: {cl}\r\n"));
    }
    if let Some(cr) = safe_header(upstream.headers(), CONTENT_RANGE)
        .filter(|value| is_valid_content_range_header(value))
    {
        header.push_str(&format!("Content-Range: {cr}\r\n"));
    }
    if safe_header(upstream.headers(), ACCEPT_RANGES)
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("bytes"))
    {
        header.push_str("Accept-Ranges: bytes\r\n");
    }
    header.push_str("\r\n");
    if write_slice_with_timeout(
        &mut downstream,
        header.as_bytes(),
        revoked_rx,
        body_idle_timeout,
    )
    .await
    .is_err()
    {
        return Ok(());
    }
    if omit_body {
        let _ = downstream.shutdown().await;
        return Ok(());
    }
    let mut body = upstream.bytes_stream();
    loop {
        let idle = tokio::time::sleep(body_idle_timeout);
        tokio::pin!(idle);
        tokio::select! {
            changed = revoked_rx.changed() => {
                if changed.is_err() || *revoked_rx.borrow_and_update() {
                    return Ok(());
                }
            }
            _ = &mut idle => return Ok(()),
            chunk = body.next() => match chunk {
                Some(Ok(chunk)) => {
                    route.record_origin_bytes(chunk.len() as u64);
                    if write_slice_with_timeout(
                        &mut downstream,
                        &chunk,
                        revoked_rx,
                        body_idle_timeout,
                    )
                    .await
                    .is_err()
                    {
                        return Ok(());
                    }
                    route.record_served_bytes(chunk.len() as u64);
                }
                Some(Err(_)) => return Ok(()),
                None => {
                    let _ = downstream.shutdown().await;
                    return Ok(());
                }
            }
        }
    }
}
