use std::collections::HashMap;
use std::io;
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use reqwest::header::{ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_TYPE};
use tokio::io::AsyncWriteExt as _;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinHandle;

use crate::playback_target::{
    PlaybackRouteError, PlaybackRouteLease, PlaybackRouteRevocation, RoutedPlayback,
};

#[cfg(test)]
use super::RangeCacheStatsSnapshot;
use super::upstream::{
    PublicDestinationResolver, forward_upstream_response, read_exact_upstream_body,
    send_upstream_request, write_direct_partial_body,
};
use super::wire::{
    RequestMethod, has_non_identity_content_encoding, is_manifest_content_type, random_token,
    read_request, safe_header, structured_error_content_type, wait_downstream_closed,
    write_cached_headers, write_empty_response, write_slice_with_timeout,
};
use super::{
    BlockLruCache, HttpByteRange, ParsedContentRange, ParsedRangeHeader, RangeCacheConfig,
    RangeCacheStats, StreamValidator, parse_content_range_header, parse_http_range_header,
};

const MAX_ACTIVE_ROUTES: usize = 64;
const MAX_CONNECTIONS: usize = 16;
const MAX_BUSY_RESPONSES: usize = 8;
const MAX_VALIDATOR_INVALIDATIONS: u64 = 2;
const REQUEST_HEADER_TIMEOUT: Duration = Duration::from_secs(5);
const PROXY_USER_AGENT: &str = concat!("yututui/", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Debug)]
struct StreamMeta {
    total_len: u64,
    validator: StreamValidator,
    content_type: Option<String>,
    final_url: String,
}

impl StreamMeta {
    fn matches(&self, other: &Self) -> bool {
        self.total_len == other.total_len
            && self.validator == other.validator
            && self.final_url == other.final_url
    }
}

enum RouteMode {
    Unprobed,
    Cached {
        meta: StreamMeta,
        cache: BlockLruCache,
    },
    Passthrough,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RouteAdmission {
    WaitingUntil(tokio::time::Instant),
    Admitted,
}

pub(super) struct RouteInner {
    upstream_url: reqwest::Url,
    token: String,
    revoked: AtomicBool,
    revoked_tx: watch::Sender<bool>,
    admission: Mutex<RouteAdmission>,
    fetch_lock: tokio::sync::Mutex<()>,
    mode: Mutex<RouteMode>,
    routes: Weak<Mutex<HashMap<String, Arc<RouteInner>>>>,
    stats: Arc<RangeCacheStats>,
    route_stats: RangeCacheStats,
}

impl RouteInner {
    fn new(
        upstream_url: reqwest::Url,
        token: String,
        unused_ttl: Duration,
        routes: Weak<Mutex<HashMap<String, Arc<RouteInner>>>>,
        stats: Arc<RangeCacheStats>,
    ) -> Self {
        let (revoked_tx, _) = watch::channel(false);
        Self {
            upstream_url,
            token,
            revoked: AtomicBool::new(false),
            revoked_tx,
            admission: Mutex::new(RouteAdmission::WaitingUntil(
                tokio::time::Instant::now() + unused_ttl,
            )),
            fetch_lock: tokio::sync::Mutex::new(()),
            mode: Mutex::new(RouteMode::Unprobed),
            routes,
            stats,
            route_stats: RangeCacheStats::default(),
        }
    }

    pub(super) fn upstream_url(&self) -> &reqwest::Url {
        &self.upstream_url
    }

    /// Pure expiry check that never locks `self.routes` (safe to call while holding the routes table lock).
    fn is_expired(&self) -> bool {
        if self.revoked.load(Ordering::Acquire) {
            return true;
        }
        matches!(
            *self
                .admission
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            RouteAdmission::WaitingUntil(deadline) if tokio::time::Instant::now() >= deadline
        )
    }

    /// Pure admission check/transition that never locks `self.routes` (caller drops table lock before revoking).
    fn try_admit(&self) -> bool {
        if self.revoked.load(Ordering::Acquire) {
            return false;
        }
        let mut admission = self
            .admission
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if self.revoked.load(Ordering::Acquire) {
            return false;
        }
        match *admission {
            RouteAdmission::Admitted => true,
            RouteAdmission::WaitingUntil(deadline) if tokio::time::Instant::now() < deadline => {
                *admission = RouteAdmission::Admitted;
                true
            }
            RouteAdmission::WaitingUntil(_) => false,
        }
    }

    fn revoke_detached(&self) {
        if !self.revoked.swap(true, Ordering::AcqRel) {
            self.revoked_tx.send_replace(true);
            {
                let mut mode = self
                    .mode
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let RouteMode::Cached { cache, .. } = &mut *mode {
                    cache.clear();
                }
            }
            let summary = self.route_stats.snapshot();
            if summary.served_bytes > 0 || summary.origin_bytes > 0 {
                tracing::info!(
                    origin_bytes = summary.origin_bytes,
                    served_bytes = summary.served_bytes,
                    cache_hit_bytes = summary.cache_hit_bytes,
                    upstream_requests = summary.upstream_requests,
                    cache_hits = summary.cache_hits,
                    cache_misses = summary.cache_misses,
                    evictions = summary.evictions,
                    validator_invalidations = summary.validator_invalidations,
                    "http range block cache route closed"
                );
            }
        }
    }

    fn subscribe(&self) -> watch::Receiver<bool> {
        self.revoked_tx.subscribe()
    }

    #[cfg(test)]
    fn cached_bytes(&self) -> usize {
        let mode = self
            .mode
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match &*mode {
            RouteMode::Cached { cache, .. } => cache.cached_bytes(),
            RouteMode::Unprobed | RouteMode::Passthrough => 0,
        }
    }

    pub(super) fn record_origin_bytes(&self, n: u64) {
        self.stats.add_origin_bytes(n);
        self.route_stats.add_origin_bytes(n);
    }

    pub(super) fn record_served_bytes(&self, n: u64) {
        self.stats.add_served_bytes(n);
        self.route_stats.add_served_bytes(n);
    }

    fn record_cache_hit(&self, bytes: u64) {
        self.stats.inc_cache_hits();
        self.stats.add_cache_hit_bytes(bytes);
        self.route_stats.inc_cache_hits();
        self.route_stats.add_cache_hit_bytes(bytes);
    }

    fn record_cache_miss(&self) {
        self.stats.inc_cache_misses();
        self.route_stats.inc_cache_misses();
    }

    pub(super) fn record_upstream_request(&self) {
        self.stats.inc_upstream_requests();
        self.route_stats.inc_upstream_requests();
    }

    fn record_evictions(&self, n: u64) {
        self.stats.add_evictions(n);
        self.route_stats.add_evictions(n);
    }

    fn record_validator_invalidation(&self) -> u64 {
        self.stats.inc_validator_invalidations();
        self.route_stats.inc_validator_invalidations();
        self.route_stats.snapshot().validator_invalidations
    }

    fn record_passthrough(&self) {
        self.stats.inc_passthrough_routes();
        self.route_stats.inc_passthrough_routes();
    }
}

impl PlaybackRouteRevocation for RouteInner {
    fn revoke(&self) {
        self.revoke_detached();
        if let Some(table) = self.routes.upgrade() {
            let mut routes = table
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            routes.remove(&self.token);
        }
    }
}

pub(super) struct ProxyInner {
    port: u16,
    config: RangeCacheConfig,
    client: reqwest::Client,
    routes: Arc<Mutex<HashMap<String, Arc<RouteInner>>>>,
    stats: Arc<RangeCacheStats>,
    closed: AtomicBool,
}

impl ProxyInner {
    pub(super) fn config(&self) -> RangeCacheConfig {
        self.config
    }

    pub(super) fn client(&self) -> &reqwest::Client {
        &self.client
    }

    fn mint_route(&self, upstream_url: &str) -> Result<RoutedPlayback, PlaybackRouteError> {
        if self.closed.load(Ordering::Acquire) {
            return Err(PlaybackRouteError::new("range_cache_unavailable"));
        }
        let parsed = reqwest::Url::parse(upstream_url)
            .map_err(|_| PlaybackRouteError::new("invalid_upstream_url"))?;
        if !matches!(parsed.scheme(), "http" | "https")
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            return Err(PlaybackRouteError::new("invalid_upstream_url"));
        }
        let mut expired = Vec::new();
        let result = {
            let mut routes = self
                .routes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            routes.retain(|_, route| {
                if route.is_expired() {
                    expired.push(Arc::clone(route));
                    false
                } else {
                    true
                }
            });
            if routes.len() >= MAX_ACTIVE_ROUTES {
                Err(PlaybackRouteError::new("range_cache_capacity_reached"))
            } else {
                let mut minted = Err(PlaybackRouteError::new("range_cache_token_collision"));
                for _ in 0..4 {
                    let token = match random_token() {
                        Ok(token) => token,
                        Err(err) => {
                            minted = Err(err);
                            break;
                        }
                    };
                    if routes.contains_key(&token) {
                        continue;
                    }
                    let route = Arc::new(RouteInner::new(
                        parsed.clone(),
                        token.clone(),
                        self.config.unused_route_ttl,
                        Arc::downgrade(&self.routes),
                        Arc::clone(&self.stats),
                    ));
                    routes.insert(token.clone(), Arc::clone(&route));
                    let revocation: Arc<dyn PlaybackRouteRevocation> = route;
                    minted =
                        RoutedPlayback::new(self.port, token, PlaybackRouteLease::new(revocation));
                    break;
                }
                minted
            }
        };
        for route in expired {
            route.revoke_detached();
        }
        result
    }

    fn find_route(&self, token: &str) -> Option<Arc<RouteInner>> {
        let expired = {
            let mut routes = self
                .routes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let route = routes.get(token).cloned()?;
            if route.try_admit() {
                return Some(route);
            }
            routes.remove(token);
            route
        };
        expired.revoke_detached();
        None
    }

    fn revoke_all(&self) {
        self.closed.store(true, Ordering::Release);
        let drained: Vec<Arc<RouteInner>> = {
            let mut routes = self
                .routes
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            routes.drain().map(|(_, route)| route).collect()
        };
        for route in drained {
            route.revoke_detached();
        }
    }

    #[cfg(test)]
    fn active_cached_bytes(&self) -> usize {
        let routes = self
            .routes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        routes.values().map(|route| route.cached_bytes()).sum()
    }
}

#[derive(Clone)]
pub(crate) struct RangeCacheHandle {
    inner: Arc<ProxyInner>,
}

impl RangeCacheHandle {
    pub(crate) fn mint_route(
        &self,
        upstream_url: &str,
    ) -> Result<RoutedPlayback, PlaybackRouteError> {
        self.inner.mint_route(upstream_url)
    }

    #[cfg(test)]
    pub(crate) fn stats_snapshot(&self) -> RangeCacheStatsSnapshot {
        self.inner.stats.snapshot()
    }

    #[cfg(test)]
    pub(crate) fn active_cached_bytes(&self) -> usize {
        self.inner.active_cached_bytes()
    }

    #[cfg(test)]
    pub(crate) fn inspect_route(&self, proxy_url: &str) -> Option<RouteInspector> {
        let token = proxy_url.rsplit('/').next()?;
        let routes = self
            .inner
            .routes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        routes.get(token).cloned().map(RouteInspector)
    }
}

#[cfg(test)]
pub(crate) struct RouteInspector(Arc<RouteInner>);

#[cfg(test)]
impl RouteInspector {
    pub(crate) fn cached_bytes(&self) -> usize {
        self.0.cached_bytes()
    }
}

pub(crate) struct RangeCacheGuard {
    inner: Arc<ProxyInner>,
    shutdown_tx: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
}

impl RangeCacheGuard {
    #[cfg(test)]
    pub(crate) async fn shutdown(mut self) {
        self.inner.revoke_all();
        self.shutdown_tx.send_replace(true);
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for RangeCacheGuard {
    fn drop(&mut self) {
        self.inner.revoke_all();
        self.shutdown_tx.send_replace(true);
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

pub(crate) async fn start(
    config: RangeCacheConfig,
) -> io::Result<(RangeCacheHandle, RangeCacheGuard)> {
    if config.block_size == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "range cache block_size must be non-zero",
        ));
    }
    let mut builder = reqwest::Client::builder()
        .user_agent(PROXY_USER_AGENT)
        .no_gzip()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(config.upstream_timeout);
    if config.allow_loopback_upstream {
        builder = builder.no_proxy();
    } else {
        builder = builder.dns_resolver(Arc::new(PublicDestinationResolver));
    }
    let client = builder
        .build()
        .map_err(|e| io::Error::other(format!("range cache HTTP client init failed: {e}")))?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let port = listener.local_addr()?.port();
    let inner = Arc::new(ProxyInner {
        port,
        config,
        client,
        routes: Arc::new(Mutex::new(HashMap::new())),
        stats: Arc::new(RangeCacheStats::default()),
        closed: AtomicBool::new(false),
    });
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let task = tokio::spawn(run_accept_loop(listener, Arc::clone(&inner), shutdown_rx));
    Ok((
        RangeCacheHandle {
            inner: Arc::clone(&inner),
        },
        RangeCacheGuard {
            inner,
            shutdown_tx,
            task: Some(task),
        },
    ))
}

async fn run_accept_loop(
    listener: TcpListener,
    inner: Arc<ProxyInner>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let permits = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let busy_permits = Arc::new(Semaphore::new(MAX_BUSY_RESPONSES));
    loop {
        tokio::select! {
            changed = shutdown_rx.changed() => {
                if changed.is_err() || *shutdown_rx.borrow() {
                    return;
                }
            }
            accepted = listener.accept() => {
                let Ok((stream, peer)) = accepted else {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                };
                if !peer.ip().is_loopback() {
                    continue;
                }
                let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else {
                    if let Ok(busy_permit) = Arc::clone(&busy_permits).try_acquire_owned() {
                        tokio::spawn(async move {
                            let _busy_permit = busy_permit;
                            let _ = write_empty_response(stream, 503, "Service Unavailable").await;
                        });
                    }
                    continue;
                };
                let inner = Arc::clone(&inner);
                tokio::spawn(async move {
                    let _permit = permit;
                    let _ = serve_connection(stream, inner).await;
                });
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FetchError {
    Revoked,
    ClientClosed,
    Timeout,
    Gateway,
}

enum ProbeOutcome {
    Done,
    ServeCached(TcpStream, StreamMeta),
    Passthrough(TcpStream),
}

enum CachedServeOutcome {
    Done,
    Reprobe(TcpStream),
}

struct AuthenticatedRequest {
    method: RequestMethod,
    range: Option<HttpByteRange>,
}

async fn serve_connection(mut stream: TcpStream, inner: Arc<ProxyInner>) -> io::Result<()> {
    let _ = stream.set_nodelay(true);
    let parsed = match tokio::time::timeout(
        REQUEST_HEADER_TIMEOUT,
        read_request(&mut stream, inner.port),
    )
    .await
    {
        Ok(Ok(request)) => request,
        Ok(Err(status)) => return write_empty_response(stream, status.0, status.1).await,
        Err(_) => return write_empty_response(stream, 408, "Request Timeout").await,
    };
    let Some(route) = inner.find_route(&parsed.token) else {
        return write_empty_response(stream, 404, "Not Found").await;
    };
    let mut revoked_rx = route.subscribe();
    if *revoked_rx.borrow_and_update() || route.is_expired() {
        return write_empty_response(stream, 404, "Not Found").await;
    }

    let range = match parsed.raw_range.as_deref() {
        None => None,
        Some(raw) => match parse_http_range_header(raw) {
            Ok(ParsedRangeHeader::ByteRange(range)) => Some(range),
            Ok(ParsedRangeHeader::UnsupportedUnit) => None,
            Ok(ParsedRangeHeader::MultiRange) => {
                return serve_passthrough_raw(
                    stream,
                    &inner,
                    &route,
                    parsed.method,
                    parsed.raw_range,
                    &mut revoked_rx,
                )
                .await;
            }
            Err((code, reason)) => {
                let cached_total = {
                    let mode = route
                        .mode
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    match &*mode {
                        RouteMode::Cached { meta, .. } => Some(meta.total_len),
                        RouteMode::Unprobed | RouteMode::Passthrough => None,
                    }
                };
                if code == 416
                    && let Some(total) = cached_total
                {
                    let header = format!(
                        "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = write_slice_with_timeout(
                        &mut stream,
                        header.as_bytes(),
                        &mut revoked_rx,
                        inner.config.body_idle_timeout,
                    )
                    .await;
                    let _ = stream.shutdown().await;
                    return Ok(());
                }
                return write_empty_response(stream, code, reason).await;
            }
        },
    };
    let request = AuthenticatedRequest {
        method: parsed.method,
        range,
    };

    enum Action {
        Cached(StreamMeta),
        Passthrough,
        Probe,
    }
    let mut current_stream = stream;
    for attempt in 0..2 {
        let action = {
            let mode = route
                .mode
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match &*mode {
                RouteMode::Cached { meta, .. } => Action::Cached(meta.clone()),
                RouteMode::Passthrough => Action::Passthrough,
                RouteMode::Unprobed => Action::Probe,
            }
        };

        match action {
            Action::Cached(meta) => {
                match serve_cached_request(
                    current_stream,
                    &inner,
                    &route,
                    meta,
                    &request,
                    &mut revoked_rx,
                    attempt == 0,
                )
                .await?
                {
                    CachedServeOutcome::Done => return Ok(()),
                    CachedServeOutcome::Reprobe(returned) => current_stream = returned,
                }
            }
            Action::Passthrough => {
                return serve_passthrough(
                    current_stream,
                    &inner,
                    &route,
                    &request,
                    &mut revoked_rx,
                )
                .await;
            }
            Action::Probe => {
                match probe_and_serve(current_stream, &inner, &route, &request, &mut revoked_rx)
                    .await?
                {
                    ProbeOutcome::Done => return Ok(()),
                    ProbeOutcome::ServeCached(returned, meta) => {
                        let _ = serve_cached_request(
                            returned,
                            &inner,
                            &route,
                            meta,
                            &request,
                            &mut revoked_rx,
                            false,
                        )
                        .await?;
                        return Ok(());
                    }
                    ProbeOutcome::Passthrough(returned) => {
                        return serve_passthrough(
                            returned,
                            &inner,
                            &route,
                            &request,
                            &mut revoked_rx,
                        )
                        .await;
                    }
                }
            }
        }
    }
    Ok(())
}

async fn probe_and_serve(
    stream: TcpStream,
    inner: &ProxyInner,
    route: &Arc<RouteInner>,
    request: &AuthenticatedRequest,
    revoked_rx: &mut watch::Receiver<bool>,
) -> io::Result<ProbeOutcome> {
    let lock_guard = tokio::select! {
        _ = revoked_rx.changed() => return Ok(ProbeOutcome::Done),
        _ = wait_downstream_closed(&stream) => return Ok(ProbeOutcome::Done),
        guard = route.fetch_lock.lock() => guard,
    };
    if *revoked_rx.borrow_and_update() {
        return Ok(ProbeOutcome::Done);
    }
    let existing = {
        let mode = route
            .mode
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match &*mode {
            RouteMode::Cached { meta, .. } => Some(Ok(meta.clone())),
            RouteMode::Passthrough => Some(Err(())),
            RouteMode::Unprobed => None,
        }
    };
    if let Some(existing) = existing {
        drop(lock_guard);
        return Ok(match existing {
            Ok(meta) => ProbeOutcome::ServeCached(stream, meta),
            Err(()) => ProbeOutcome::Passthrough(stream),
        });
    }

    if request.method == RequestMethod::Head {
        let upstream = send_upstream_request(
            inner,
            route,
            reqwest::Method::HEAD,
            request.range.map(HttpByteRange::to_header_value),
            None,
            &stream,
            revoked_rx,
        )
        .await;
        let response = match upstream {
            Ok(resp) => resp,
            Err(FetchError::Revoked | FetchError::ClientClosed) => return Ok(ProbeOutcome::Done),
            Err(FetchError::Timeout) => {
                write_empty_response(stream, 504, "Gateway Timeout").await?;
                return Ok(ProbeOutcome::Done);
            }
            Err(FetchError::Gateway) => {
                write_empty_response(stream, 502, "Bad Gateway").await?;
                return Ok(ProbeOutcome::Done);
            }
        };
        if response.status().as_u16() == 200
            && !has_non_identity_content_encoding(response.headers())
            && response
                .headers()
                .get(ACCEPT_RANGES)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("bytes"))
            && let Some(total_len) = response
                .headers()
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|&len| len > 0)
            && let Ok(validator) = StreamValidator::from_headers(response.headers())
            && !structured_error_content_type(response.headers())
            && !is_manifest_content_type(response.headers())
        {
            let meta = StreamMeta {
                total_len,
                validator,
                content_type: safe_header(response.headers(), CONTENT_TYPE),
                final_url: response.url().as_str().to_owned(),
            };
            let mut mode = route
                .mode
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if route.revoked.load(Ordering::Acquire) {
                return Ok(ProbeOutcome::Done);
            }
            *mode = RouteMode::Cached {
                meta,
                cache: BlockLruCache::new(inner.config.block_size, inner.config.max_bytes),
            };
        }
        drop(lock_guard);
        forward_upstream_response(
            stream,
            response,
            RequestMethod::Head,
            route,
            revoked_rx,
            inner.config.body_idle_timeout,
        )
        .await?;
        return Ok(ProbeOutcome::Done);
    }

    let bs = inner.config.block_size as u64;
    let coalesce_bytes = (inner.config.max_coalesce_blocks.max(1) as u64).saturating_mul(bs);
    let max_probe_bytes =
        coalesce_bytes.min(inner.config.max_bytes.max(inner.config.block_size) as u64);
    let (probe_range, aligned_start) = match request.range {
        None => (
            format!("bytes=0-{}", max_probe_bytes.saturating_sub(1)),
            Some(0u64),
        ),
        Some(HttpByteRange { start: Some(s), .. }) => {
            let aligned = (s / bs).saturating_mul(bs);
            (
                format!(
                    "bytes={aligned}-{}",
                    aligned.saturating_add(max_probe_bytes).saturating_sub(1)
                ),
                Some(aligned),
            )
        }
        Some(suffix @ HttpByteRange { start: None, .. }) => (suffix.to_header_value(), None),
    };
    let probe_matches_client = aligned_start.is_none();

    let response = match send_upstream_request(
        inner,
        route,
        reqwest::Method::GET,
        Some(probe_range),
        None,
        &stream,
        revoked_rx,
    )
    .await
    {
        Ok(resp) => resp,
        Err(FetchError::Revoked | FetchError::ClientClosed) => return Ok(ProbeOutcome::Done),
        Err(FetchError::Timeout) => {
            write_empty_response(stream, 504, "Gateway Timeout").await?;
            return Ok(ProbeOutcome::Done);
        }
        Err(FetchError::Gateway) => {
            write_empty_response(stream, 502, "Bad Gateway").await?;
            return Ok(ProbeOutcome::Done);
        }
    };

    let status = response.status().as_u16();
    let cacheable_probe = (status == 206
        && !structured_error_content_type(response.headers())
        && !is_manifest_content_type(response.headers())
        && !has_non_identity_content_encoding(response.headers()))
    .then(|| {
        let cr = parse_content_range_header(response.headers())?;
        let validator = StreamValidator::from_headers(response.headers()).ok()?;
        let expected_len = cr.end.saturating_sub(cr.start).saturating_add(1);
        if expected_len > max_probe_bytes {
            return None;
        }
        if let Some(aligned) = aligned_start {
            let min_end = aligned
                .saturating_add(bs)
                .saturating_sub(1)
                .min(cr.total - 1);
            if cr.start != aligned || cr.end < min_end {
                return None;
            }
        }
        Some((cr, validator, expected_len))
    })
    .flatten();

    if let Some((cr, validator, expected_len)) = cacheable_probe {
        let content_type = safe_header(response.headers(), CONTENT_TYPE);
        let final_url = response.url().as_str().to_owned();
        let body = match read_exact_upstream_body(
            response,
            expected_len,
            &stream,
            revoked_rx,
            inner.config.body_idle_timeout,
        )
        .await
        {
            Ok(body) => body,
            Err(FetchError::Revoked | FetchError::ClientClosed) => return Ok(ProbeOutcome::Done),
            Err(FetchError::Timeout) => {
                write_empty_response(stream, 504, "Gateway Timeout").await?;
                return Ok(ProbeOutcome::Done);
            }
            Err(FetchError::Gateway) => {
                write_empty_response(stream, 502, "Bad Gateway").await?;
                return Ok(ProbeOutcome::Done);
            }
        };
        route.record_origin_bytes(body.len() as u64);
        let meta = StreamMeta {
            total_len: cr.total,
            validator,
            content_type,
            final_url,
        };
        let mut cache = BlockLruCache::new(inner.config.block_size, inner.config.max_bytes);
        let evictions = store_aligned_blocks(&mut cache, cr, &body);
        route.record_evictions(evictions);
        {
            let mut mode = route
                .mode
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if route.revoked.load(Ordering::Acquire) {
                return Ok(ProbeOutcome::Done);
            }
            *mode = RouteMode::Cached {
                meta: meta.clone(),
                cache,
            };
        }
        drop(lock_guard);

        if aligned_start.is_none() {
            write_direct_partial_body(
                stream,
                cr,
                meta.content_type.as_deref(),
                &body,
                route,
                revoked_rx,
                inner.config.body_idle_timeout,
            )
            .await?;
            return Ok(ProbeOutcome::Done);
        }
        return Ok(ProbeOutcome::ServeCached(stream, meta));
    }

    if status == 200 || status == 206 {
        {
            let mut mode = route
                .mode
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if route.revoked.load(Ordering::Acquire) {
                return Ok(ProbeOutcome::Done);
            }
            *mode = RouteMode::Passthrough;
        }
        route.record_passthrough();
        drop(lock_guard);
        if status == 200 || probe_matches_client || is_manifest_content_type(response.headers()) {
            forward_upstream_response(
                stream,
                response,
                request.method,
                route,
                revoked_rx,
                inner.config.body_idle_timeout,
            )
            .await?;
            return Ok(ProbeOutcome::Done);
        }
        // `probe_range` differed from client's requested Range; drop mismatched 206 and re-issue cleanly.
        drop(response);
        return Ok(ProbeOutcome::Passthrough(stream));
    }

    drop(lock_guard);
    forward_upstream_response(
        stream,
        response,
        request.method,
        route,
        revoked_rx,
        inner.config.body_idle_timeout,
    )
    .await?;
    Ok(ProbeOutcome::Done)
}

async fn serve_cached_request(
    mut stream: TcpStream,
    inner: &ProxyInner,
    route: &Arc<RouteInner>,
    meta: StreamMeta,
    request: &AuthenticatedRequest,
    revoked_rx: &mut watch::Receiver<bool>,
    allow_reprobe: bool,
) -> io::Result<CachedServeOutcome> {
    let (code, reason, req_start, req_end) = match request.range {
        None => (200u16, "OK", 0u64, meta.total_len - 1),
        Some(range) => match range.resolve(meta.total_len) {
            Some((start, end)) => (206u16, "Partial Content", start, end),
            None => {
                let header = format!(
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    meta.total_len
                );
                let _ = write_slice_with_timeout(
                    &mut stream,
                    header.as_bytes(),
                    revoked_rx,
                    inner.config.body_idle_timeout,
                )
                .await;
                let _ = stream.shutdown().await;
                return Ok(CachedServeOutcome::Done);
            }
        },
    };
    let content_len = req_end.saturating_sub(req_start).saturating_add(1);

    if request.method == RequestMethod::Head {
        let _ = write_cached_headers(
            &mut stream,
            code,
            reason,
            req_start,
            req_end,
            meta.total_len,
            content_len,
            meta.content_type.as_deref(),
            revoked_rx,
            inner.config.body_idle_timeout,
        )
        .await;
        let _ = stream.shutdown().await;
        return Ok(CachedServeOutcome::Done);
    }

    let bs = inner.config.block_size as u64;
    let first_block_idx = req_start / bs;
    let first_block = match fetch_block(
        inner,
        route,
        &meta,
        first_block_idx,
        &stream,
        revoked_rx,
        true,
    )
    .await
    {
        BlockOutcome::Data { data, from_cache } => (data, from_cache),
        BlockOutcome::UpstreamStatus(resp) => {
            forward_upstream_response(
                stream,
                resp,
                RequestMethod::Get,
                route,
                revoked_rx,
                inner.config.body_idle_timeout,
            )
            .await?;
            return Ok(CachedServeOutcome::Done);
        }
        BlockOutcome::Invalidated => {
            if allow_reprobe {
                return Ok(CachedServeOutcome::Reprobe(stream));
            }
            write_empty_response(stream, 502, "Bad Gateway").await?;
            return Ok(CachedServeOutcome::Done);
        }
        BlockOutcome::Revoked | BlockOutcome::ClientClosed => {
            return Ok(CachedServeOutcome::Done);
        }
        BlockOutcome::Timeout => {
            write_empty_response(stream, 504, "Gateway Timeout").await?;
            return Ok(CachedServeOutcome::Done);
        }
        BlockOutcome::Gateway => {
            write_empty_response(stream, 502, "Bad Gateway").await?;
            return Ok(CachedServeOutcome::Done);
        }
    };

    if write_cached_headers(
        &mut stream,
        code,
        reason,
        req_start,
        req_end,
        meta.total_len,
        content_len,
        meta.content_type.as_deref(),
        revoked_rx,
        inner.config.body_idle_timeout,
    )
    .await
    .is_err()
    {
        return Ok(CachedServeOutcome::Done);
    }

    let mut cursor = req_start;
    let mut cached_first = Some(first_block);
    while cursor <= req_end {
        if *revoked_rx.borrow_and_update() {
            return Ok(CachedServeOutcome::Done);
        }
        let block_idx = cursor / bs;
        let offset = (cursor % bs) as usize;
        let (block, from_cache) = if let Some(first) = cached_first.take() {
            first
        } else {
            match fetch_block(inner, route, &meta, block_idx, &stream, revoked_rx, false).await {
                BlockOutcome::Data { data, from_cache } => (data, from_cache),
                BlockOutcome::UpstreamStatus(_)
                | BlockOutcome::Invalidated
                | BlockOutcome::Revoked
                | BlockOutcome::ClientClosed
                | BlockOutcome::Timeout
                | BlockOutcome::Gateway => return Ok(CachedServeOutcome::Done),
            }
        };
        if offset >= block.len() {
            return Ok(CachedServeOutcome::Done);
        }
        let take = (req_end - cursor + 1).min((block.len() - offset) as u64) as usize;
        let slice = &block[offset..offset + take];
        if write_slice_with_timeout(
            &mut stream,
            slice,
            revoked_rx,
            inner.config.body_idle_timeout,
        )
        .await
        .is_err()
        {
            return Ok(CachedServeOutcome::Done);
        }
        if from_cache {
            route.record_cache_hit(take as u64);
        }
        route.record_served_bytes(take as u64);
        cursor = cursor.saturating_add(take as u64);
    }
    let _ = stream.shutdown().await;
    Ok(CachedServeOutcome::Done)
}

enum BlockOutcome {
    Data { data: Arc<[u8]>, from_cache: bool },
    UpstreamStatus(reqwest::Response),
    Invalidated,
    Revoked,
    ClientClosed,
    Timeout,
    Gateway,
}

async fn fetch_block(
    inner: &ProxyInner,
    route: &Arc<RouteInner>,
    expected_meta: &StreamMeta,
    block_idx: u64,
    downstream: &TcpStream,
    revoked_rx: &mut watch::Receiver<bool>,
    before_headers: bool,
) -> BlockOutcome {
    if let Some(data) = try_get_cached_block(route, expected_meta, block_idx) {
        return BlockOutcome::Data {
            data,
            from_cache: true,
        };
    }

    let _guard = tokio::select! {
        _ = revoked_rx.changed() => return BlockOutcome::Revoked,
        _ = wait_downstream_closed(downstream) => return BlockOutcome::ClientClosed,
        guard = route.fetch_lock.lock() => guard,
    };
    if *revoked_rx.borrow_and_update() {
        return BlockOutcome::Revoked;
    }

    if let Some(data) = try_get_cached_block(route, expected_meta, block_idx) {
        return BlockOutcome::Data {
            data,
            from_cache: true,
        };
    }

    let window = {
        let mode = route
            .mode
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match &*mode {
            RouteMode::Cached { meta, cache } if meta.matches(expected_meta) => {
                let max_blocks = inner
                    .config
                    .max_coalesce_blocks
                    .min((inner.config.max_bytes / inner.config.block_size).max(1));
                cache.plan_coalesced_window(block_idx, meta.total_len, max_blocks)
            }
            _ => return BlockOutcome::Invalidated,
        }
    };
    let Some((fetch_start, fetch_end, _blocks)) = window else {
        return BlockOutcome::Gateway;
    };

    route.record_cache_miss();
    let range_header = format!("bytes={fetch_start}-{fetch_end}");
    let if_range = expected_meta.validator.if_range_value();
    let response = match send_upstream_request(
        inner,
        route,
        reqwest::Method::GET,
        Some(range_header),
        if_range,
        downstream,
        revoked_rx,
    )
    .await
    {
        Ok(resp) => resp,
        Err(FetchError::Revoked) => return BlockOutcome::Revoked,
        Err(FetchError::ClientClosed) => return BlockOutcome::ClientClosed,
        Err(FetchError::Timeout) => return BlockOutcome::Timeout,
        Err(FetchError::Gateway) => return BlockOutcome::Gateway,
    };

    let status = response.status().as_u16();
    if status == 200 {
        invalidate_route_cache(route, false);
        return if before_headers {
            BlockOutcome::Invalidated
        } else {
            BlockOutcome::Gateway
        };
    }
    if status != 206 {
        return if before_headers {
            BlockOutcome::UpstreamStatus(response)
        } else {
            BlockOutcome::Gateway
        };
    }
    if has_non_identity_content_encoding(response.headers())
        || is_manifest_content_type(response.headers())
    {
        invalidate_route_cache(route, true);
        return if before_headers {
            BlockOutcome::Invalidated
        } else {
            BlockOutcome::Gateway
        };
    }
    let Some(cr) = parse_content_range_header(response.headers()) else {
        invalidate_route_cache(route, true);
        return BlockOutcome::Gateway;
    };
    let observed_validator = match StreamValidator::from_headers(response.headers()) {
        Ok(v) => v,
        Err(()) => {
            invalidate_route_cache(route, true);
            return BlockOutcome::Gateway;
        }
    };
    let bs = inner.config.block_size as u64;
    let min_block_end = fetch_start
        .saturating_add(bs)
        .saturating_sub(1)
        .min(expected_meta.total_len - 1);
    if cr.total != expected_meta.total_len
        || observed_validator != expected_meta.validator
        || response.url().as_str() != expected_meta.final_url
        || cr.start != fetch_start
        || cr.end > fetch_end
    {
        invalidate_route_cache(route, false);
        return BlockOutcome::Invalidated;
    }
    if cr.end < min_block_end {
        // Origin caps 206 responses smaller than one cache block; fall back permanently to passthrough.
        invalidate_route_cache(route, true);
        return if before_headers {
            BlockOutcome::Invalidated
        } else {
            BlockOutcome::Gateway
        };
    }

    let expected_len = cr.end.saturating_sub(cr.start).saturating_add(1);
    let body = match read_exact_upstream_body(
        response,
        expected_len,
        downstream,
        revoked_rx,
        inner.config.body_idle_timeout,
    )
    .await
    {
        Ok(body) => body,
        Err(FetchError::Revoked) => return BlockOutcome::Revoked,
        Err(FetchError::ClientClosed) => return BlockOutcome::ClientClosed,
        Err(FetchError::Timeout) => return BlockOutcome::Timeout,
        Err(FetchError::Gateway) => return BlockOutcome::Gateway,
    };
    route.record_origin_bytes(body.len() as u64);

    let mut mode = route
        .mode
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if route.revoked.load(Ordering::Acquire) {
        return BlockOutcome::Revoked;
    }
    let RouteMode::Cached { meta, cache } = &mut *mode else {
        return BlockOutcome::Invalidated;
    };
    if !meta.matches(expected_meta) {
        return BlockOutcome::Invalidated;
    }
    let evictions = store_aligned_blocks(cache, cr, &body);
    route.record_evictions(evictions);
    let data = match cache.get(block_idx) {
        Some(data) => data,
        None => {
            let slice_len = inner.config.block_size.min(body.len());
            Arc::from(&body[..slice_len])
        }
    };
    BlockOutcome::Data {
        data,
        from_cache: false,
    }
}

fn try_get_cached_block(
    route: &RouteInner,
    expected_meta: &StreamMeta,
    block_idx: u64,
) -> Option<Arc<[u8]>> {
    let mut mode = route
        .mode
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if route.revoked.load(Ordering::Acquire) {
        return None;
    }
    let RouteMode::Cached { meta, cache } = &mut *mode else {
        return None;
    };
    if !meta.matches(expected_meta) {
        return None;
    }
    cache.get(block_idx)
}

fn invalidate_route_cache(route: &RouteInner, switch_to_passthrough: bool) {
    let invalidations = route.record_validator_invalidation();
    let permanent_passthrough =
        switch_to_passthrough || invalidations >= MAX_VALIDATOR_INVALIDATIONS;
    let mut mode = route
        .mode
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if route.revoked.load(Ordering::Acquire) {
        return;
    }
    if let RouteMode::Cached { cache, .. } = &mut *mode {
        cache.clear();
    }
    *mode = if permanent_passthrough {
        RouteMode::Passthrough
    } else {
        RouteMode::Unprobed
    };
    drop(mode);
    if permanent_passthrough {
        route.record_passthrough();
    }
}

fn store_aligned_blocks(cache: &mut BlockLruCache, cr: ParsedContentRange, body: &[u8]) -> u64 {
    let bs = cache.block_size() as u64;
    let first_aligned = if cr.start.is_multiple_of(bs) {
        cr.start
    } else {
        (cr.start / bs + 1).saturating_mul(bs)
    };
    let mut evictions = 0u64;
    let mut pos = first_aligned;
    while pos <= cr.end {
        let block_idx = pos / bs;
        let block_end = pos.saturating_add(bs).saturating_sub(1).min(cr.total - 1);
        if block_end > cr.end {
            break;
        }
        let body_start = (pos - cr.start) as usize;
        let body_end = (block_end - cr.start + 1) as usize;
        if body_end <= body.len() {
            evictions += cache.insert(block_idx, Arc::from(&body[body_start..body_end]));
        }
        pos = pos.saturating_add(bs);
    }
    evictions
}

async fn serve_passthrough(
    stream: TcpStream,
    inner: &ProxyInner,
    route: &Arc<RouteInner>,
    request: &AuthenticatedRequest,
    revoked_rx: &mut watch::Receiver<bool>,
) -> io::Result<()> {
    serve_passthrough_raw(
        stream,
        inner,
        route,
        request.method,
        request.range.map(HttpByteRange::to_header_value),
        revoked_rx,
    )
    .await
}

async fn serve_passthrough_raw(
    stream: TcpStream,
    inner: &ProxyInner,
    route: &Arc<RouteInner>,
    method: RequestMethod,
    raw_range: Option<String>,
    revoked_rx: &mut watch::Receiver<bool>,
) -> io::Result<()> {
    let http_method = match method {
        RequestMethod::Get => reqwest::Method::GET,
        RequestMethod::Head => reqwest::Method::HEAD,
    };
    let response = match send_upstream_request(
        inner,
        route,
        http_method,
        raw_range,
        None,
        &stream,
        revoked_rx,
    )
    .await
    {
        Ok(resp) => resp,
        Err(FetchError::Revoked | FetchError::ClientClosed) => return Ok(()),
        Err(FetchError::Timeout) => {
            return write_empty_response(stream, 504, "Gateway Timeout").await;
        }
        Err(FetchError::Gateway) => {
            return write_empty_response(stream, 502, "Bad Gateway").await;
        }
    };
    forward_upstream_response(
        stream,
        response,
        method,
        route,
        revoked_rx,
        inner.config.body_idle_timeout,
    )
    .await
}
