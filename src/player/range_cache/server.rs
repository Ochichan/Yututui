use std::collections::HashMap;
use std::io;
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use futures::StreamExt as _;
use reqwest::header::{
    ACCEPT_RANGES, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE, IF_RANGE, LOCATION, RANGE,
};
use tokio::io::AsyncWriteExt as _;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinHandle;

use crate::playback_target::{
    PlaybackRouteError, PlaybackRouteLease, PlaybackRouteRevocation, RoutedPlayback,
};

#[cfg(test)]
use super::RangeCacheStatsSnapshot;
use super::wire::{
    ParsedRequest, RequestMethod, random_token, read_request, safe_header,
    structured_error_content_type, write_cached_headers, write_empty_response,
    write_slice_with_timeout,
};
use super::{
    BlockLruCache, HttpByteRange, ParsedContentRange, RangeCacheConfig, RangeCacheStats,
    StreamValidator, parse_content_range_header,
};

const MAX_ACTIVE_ROUTES: usize = 64;
const MAX_CONNECTIONS: usize = 16;
const MAX_REDIRECTS: usize = 5;
const REQUEST_HEADER_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
struct StreamMeta {
    total_len: u64,
    validator: StreamValidator,
    content_type: Option<String>,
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

struct RouteInner {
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

    fn is_live(&self) -> bool {
        if self.revoked.load(Ordering::Acquire) {
            return false;
        }
        let expired = matches!(
            *self
                .admission
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            RouteAdmission::WaitingUntil(deadline) if tokio::time::Instant::now() >= deadline
        );
        if expired {
            self.revoke();
            false
        } else {
            true
        }
    }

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
            RouteAdmission::WaitingUntil(_) => {
                drop(admission);
                self.revoke();
                false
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

    fn record_origin_bytes(&self, n: u64) {
        self.stats.add_origin_bytes(n);
        self.route_stats.add_origin_bytes(n);
    }

    fn record_served_bytes(&self, n: u64) {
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

    fn record_upstream_request(&self) {
        self.stats.inc_upstream_requests();
        self.route_stats.inc_upstream_requests();
    }

    fn record_evictions(&self, n: u64) {
        self.stats.add_evictions(n);
        self.route_stats.add_evictions(n);
    }

    fn record_validator_invalidation(&self) {
        self.stats.inc_validator_invalidations();
        self.route_stats.inc_validator_invalidations();
    }

    fn record_passthrough(&self) {
        self.stats.inc_passthrough_routes();
        self.route_stats.inc_passthrough_routes();
    }
}

impl PlaybackRouteRevocation for RouteInner {
    fn revoke(&self) {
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
            if let Some(table) = self.routes.upgrade() {
                let mut routes = table
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                routes.remove(&self.token);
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
}

struct ProxyInner {
    port: u16,
    config: RangeCacheConfig,
    client: reqwest::Client,
    routes: Arc<Mutex<HashMap<String, Arc<RouteInner>>>>,
    stats: Arc<RangeCacheStats>,
    closed: AtomicBool,
}

impl ProxyInner {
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
        let mut routes = self
            .routes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        routes.retain(|_, route| route.is_live());
        if routes.len() >= MAX_ACTIVE_ROUTES {
            return Err(PlaybackRouteError::new("range_cache_capacity_reached"));
        }
        for _ in 0..4 {
            let token = random_token()?;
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
            return RoutedPlayback::new(self.port, token, PlaybackRouteLease::new(revocation));
        }
        Err(PlaybackRouteError::new("range_cache_token_collision"))
    }

    fn find_route(&self, token: &str) -> Option<Arc<RouteInner>> {
        let mut routes = self
            .routes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let route = routes.get(token).cloned()?;
        if route.try_admit() {
            Some(route)
        } else {
            routes.remove(token);
            drop(routes);
            route.revoke();
            None
        }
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
            route.revoke();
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
    let mut builder = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(config.upstream_timeout);
    if config.allow_loopback_upstream {
        builder = builder.no_proxy();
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
                    tokio::spawn(write_empty_response(stream, 503, "Service Unavailable"));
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
enum FetchError {
    Revoked,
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

async fn serve_connection(mut stream: TcpStream, inner: Arc<ProxyInner>) -> io::Result<()> {
    let _ = stream.set_nodelay(true);
    let request = match tokio::time::timeout(
        REQUEST_HEADER_TIMEOUT,
        read_request(&mut stream, inner.port),
    )
    .await
    {
        Ok(Ok(request)) => request,
        Ok(Err(status)) => return write_empty_response(stream, status.0, status.1).await,
        Err(_) => return write_empty_response(stream, 408, "Request Timeout").await,
    };
    let Some(route) = inner.find_route(&request.token) else {
        return write_empty_response(stream, 404, "Not Found").await;
    };
    let mut revoked_rx = route.subscribe();
    if *revoked_rx.borrow_and_update() || !route.is_live() {
        return write_empty_response(stream, 404, "Not Found").await;
    }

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
    request: &ParsedRequest,
    revoked_rx: &mut watch::Receiver<bool>,
) -> io::Result<ProbeOutcome> {
    let lock_guard = tokio::select! {
        _ = revoked_rx.changed() => return Ok(ProbeOutcome::Done),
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
            revoked_rx,
        )
        .await;
        let response = match upstream {
            Ok(resp) => resp,
            Err(FetchError::Revoked) => return Ok(ProbeOutcome::Done),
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
        {
            let meta = StreamMeta {
                total_len,
                validator,
                content_type: safe_header(response.headers(), CONTENT_TYPE),
            };
            let mut mode = route
                .mode
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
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
    let probe_range = match request.range {
        None => format!("bytes=0-{}", coalesce_bytes.saturating_sub(1)),
        Some(HttpByteRange { start: Some(s), .. }) => {
            let aligned = (s / bs).saturating_mul(bs);
            format!(
                "bytes={aligned}-{}",
                aligned.saturating_add(coalesce_bytes).saturating_sub(1)
            )
        }
        Some(suffix @ HttpByteRange { start: None, .. }) => suffix.to_header_value(),
    };

    let response = match send_upstream_request(
        inner,
        route,
        reqwest::Method::GET,
        Some(probe_range),
        None,
        revoked_rx,
    )
    .await
    {
        Ok(resp) => resp,
        Err(FetchError::Revoked) => return Ok(ProbeOutcome::Done),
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
    if status == 206
        && !structured_error_content_type(response.headers())
        && let Some(cr) = parse_content_range_header(response.headers())
        && let Ok(validator) = StreamValidator::from_headers(response.headers())
    {
        let content_type = safe_header(response.headers(), CONTENT_TYPE);
        let expected_len = cr.end.saturating_sub(cr.start).saturating_add(1);
        let body = match read_exact_upstream_body(
            response,
            expected_len,
            revoked_rx,
            inner.config.body_idle_timeout,
        )
        .await
        {
            Ok(body) => body,
            Err(FetchError::Revoked) => return Ok(ProbeOutcome::Done),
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
        };
        let mut cache = BlockLruCache::new(inner.config.block_size, inner.config.max_bytes);
        let evictions = store_aligned_blocks(&mut cache, cr, &body);
        route.record_evictions(evictions);
        {
            let mut mode = route
                .mode
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *mode = RouteMode::Cached {
                meta: meta.clone(),
                cache,
            };
        }
        drop(lock_guard);

        if matches!(request.range, Some(HttpByteRange { start: None, .. })) {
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
            *mode = RouteMode::Passthrough;
        }
        route.record_passthrough();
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
        return Ok(ProbeOutcome::Done);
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
    request: &ParsedRequest,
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
                stream.write_all(header.as_bytes()).await?;
                stream.shutdown().await?;
                return Ok(CachedServeOutcome::Done);
            }
        },
    };
    let content_len = req_end.saturating_sub(req_start).saturating_add(1);

    if request.method == RequestMethod::Head {
        write_cached_headers(
            &mut stream,
            code,
            reason,
            req_start,
            req_end,
            meta.total_len,
            content_len,
            meta.content_type.as_deref(),
        )
        .await?;
        stream.shutdown().await?;
        return Ok(CachedServeOutcome::Done);
    }

    let bs = inner.config.block_size as u64;
    let first_block_idx = req_start / bs;
    let first_block =
        match fetch_block(inner, route, &meta, first_block_idx, revoked_rx, true).await {
            BlockOutcome::Data(data) => data,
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
            BlockOutcome::Revoked => return Ok(CachedServeOutcome::Done),
            BlockOutcome::Timeout => {
                write_empty_response(stream, 504, "Gateway Timeout").await?;
                return Ok(CachedServeOutcome::Done);
            }
            BlockOutcome::Gateway => {
                write_empty_response(stream, 502, "Bad Gateway").await?;
                return Ok(CachedServeOutcome::Done);
            }
        };

    write_cached_headers(
        &mut stream,
        code,
        reason,
        req_start,
        req_end,
        meta.total_len,
        content_len,
        meta.content_type.as_deref(),
    )
    .await?;

    let mut cursor = req_start;
    let mut cached_first = Some(first_block);
    while cursor <= req_end {
        if *revoked_rx.borrow_and_update() {
            return Ok(CachedServeOutcome::Done);
        }
        let block_idx = cursor / bs;
        let offset = (cursor % bs) as usize;
        let block = if let Some(data) = cached_first.take() {
            data
        } else {
            match fetch_block(inner, route, &meta, block_idx, revoked_rx, false).await {
                BlockOutcome::Data(data) => data,
                BlockOutcome::UpstreamStatus(_)
                | BlockOutcome::Invalidated
                | BlockOutcome::Revoked
                | BlockOutcome::Timeout
                | BlockOutcome::Gateway => return Ok(CachedServeOutcome::Done),
            }
        };
        if offset >= block.len() {
            return Ok(CachedServeOutcome::Done);
        }
        let remaining_in_req = (req_end - cursor + 1) as usize;
        let take = remaining_in_req.min(block.len() - offset);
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
        route.record_served_bytes(take as u64);
        cursor = cursor.saturating_add(take as u64);
    }
    let _ = stream.shutdown().await;
    Ok(CachedServeOutcome::Done)
}

enum BlockOutcome {
    Data(Arc<[u8]>),
    UpstreamStatus(reqwest::Response),
    Invalidated,
    Revoked,
    Timeout,
    Gateway,
}

async fn fetch_block(
    inner: &ProxyInner,
    route: &Arc<RouteInner>,
    expected_meta: &StreamMeta,
    block_idx: u64,
    revoked_rx: &mut watch::Receiver<bool>,
    before_headers: bool,
) -> BlockOutcome {
    if let Some(data) = try_get_cached_block(route, expected_meta, block_idx) {
        route.record_cache_hit(data.len() as u64);
        return BlockOutcome::Data(data);
    }

    let _guard = tokio::select! {
        _ = revoked_rx.changed() => return BlockOutcome::Revoked,
        guard = route.fetch_lock.lock() => guard,
    };
    if *revoked_rx.borrow_and_update() {
        return BlockOutcome::Revoked;
    }

    if let Some(data) = try_get_cached_block(route, expected_meta, block_idx) {
        route.record_cache_hit(data.len() as u64);
        return BlockOutcome::Data(data);
    }

    let window = {
        let mode = route
            .mode
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match &*mode {
            RouteMode::Cached { meta, cache }
                if meta.total_len == expected_meta.total_len
                    && meta.validator == expected_meta.validator =>
            {
                cache.plan_coalesced_window(
                    block_idx,
                    meta.total_len,
                    inner.config.max_coalesce_blocks,
                )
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
        revoked_rx,
    )
    .await
    {
        Ok(resp) => resp,
        Err(FetchError::Revoked) => return BlockOutcome::Revoked,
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
    if cr.total != expected_meta.total_len
        || observed_validator != expected_meta.validator
        || cr.start != fetch_start
        || cr.end != fetch_end
    {
        invalidate_route_cache(route, false);
        return BlockOutcome::Invalidated;
    }

    let expected_len = fetch_end.saturating_sub(fetch_start).saturating_add(1);
    let body = match read_exact_upstream_body(
        response,
        expected_len,
        revoked_rx,
        inner.config.body_idle_timeout,
    )
    .await
    {
        Ok(body) => body,
        Err(FetchError::Revoked) => return BlockOutcome::Revoked,
        Err(FetchError::Timeout) => return BlockOutcome::Timeout,
        Err(FetchError::Gateway) => return BlockOutcome::Gateway,
    };
    route.record_origin_bytes(body.len() as u64);

    let mut mode = route
        .mode
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let RouteMode::Cached { meta, cache } = &mut *mode else {
        return BlockOutcome::Invalidated;
    };
    if meta.total_len != expected_meta.total_len || meta.validator != expected_meta.validator {
        return BlockOutcome::Invalidated;
    }
    let evictions = store_aligned_blocks(cache, cr, &body);
    route.record_evictions(evictions);
    match cache.get(block_idx) {
        Some(data) => BlockOutcome::Data(data),
        None => {
            let slice_len = inner.config.block_size.min(body.len());
            BlockOutcome::Data(Arc::from(&body[..slice_len]))
        }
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
    let RouteMode::Cached { meta, cache } = &mut *mode else {
        return None;
    };
    if meta.total_len != expected_meta.total_len || meta.validator != expected_meta.validator {
        return None;
    }
    cache.get(block_idx)
}

fn invalidate_route_cache(route: &RouteInner, switch_to_passthrough: bool) {
    let mut mode = route
        .mode
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let RouteMode::Cached { cache, .. } = &mut *mode {
        cache.clear();
    }
    *mode = if switch_to_passthrough {
        RouteMode::Passthrough
    } else {
        RouteMode::Unprobed
    };
    drop(mode);
    route.record_validator_invalidation();
    if switch_to_passthrough {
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
    request: &ParsedRequest,
    revoked_rx: &mut watch::Receiver<bool>,
) -> io::Result<()> {
    let method = match request.method {
        RequestMethod::Get => reqwest::Method::GET,
        RequestMethod::Head => reqwest::Method::HEAD,
    };
    let response = match send_upstream_request(
        inner,
        route,
        method,
        request.range.map(HttpByteRange::to_header_value),
        None,
        revoked_rx,
    )
    .await
    {
        Ok(resp) => resp,
        Err(FetchError::Revoked) => return Ok(()),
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
        request.method,
        route,
        revoked_rx,
        inner.config.body_idle_timeout,
    )
    .await
}

async fn send_upstream_request(
    inner: &ProxyInner,
    route: &RouteInner,
    method: reqwest::Method,
    range: Option<String>,
    if_range: Option<&str>,
    revoked_rx: &mut watch::Receiver<bool>,
) -> Result<reqwest::Response, FetchError> {
    let mut url = route.upstream_url.clone();
    for _ in 0..=MAX_REDIRECTS {
        route.record_upstream_request();
        let mut req = inner.client.request(method.clone(), url.clone());
        if let Some(range) = &range {
            req = req.header(RANGE, range.as_str());
        }
        if let Some(if_range) = if_range {
            req = req.header(IF_RANGE, if_range);
        }
        let send = req.send();
        tokio::pin!(send);
        let timeout = tokio::time::sleep(inner.config.upstream_timeout);
        tokio::pin!(timeout);
        let response = tokio::select! {
            _ = revoked_rx.changed() => return Err(FetchError::Revoked),
            _ = &mut timeout => return Err(FetchError::Timeout),
            result = &mut send => result.map_err(|_| FetchError::Gateway)?,
        };
        if !response.status().is_redirection() {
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
        if inner.config.allow_loopback_upstream {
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
            let validated = crate::playback_target::validate_playable_url_destination(
                crate::search_source::SearchSource::All,
                next.as_str(),
            )
            .await
            .map_err(|_| FetchError::Gateway)?;
            url = reqwest::Url::parse(&validated).map_err(|_| FetchError::Gateway)?;
        }
    }
    Err(FetchError::Gateway)
}

async fn read_exact_upstream_body(
    response: reqwest::Response,
    expected_len: u64,
    revoked_rx: &mut watch::Receiver<bool>,
    idle_timeout: Duration,
) -> Result<Vec<u8>, FetchError> {
    let cap = usize::try_from(expected_len).map_err(|_| FetchError::Gateway)?;
    let mut out = Vec::with_capacity(cap);
    let mut stream = response.bytes_stream();
    loop {
        let idle = tokio::time::sleep(idle_timeout);
        tokio::pin!(idle);
        tokio::select! {
            _ = revoked_rx.changed() => return Err(FetchError::Revoked),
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

async fn write_direct_partial_body(
    mut stream: TcpStream,
    cr: ParsedContentRange,
    content_type: Option<&str>,
    body: &[u8],
    route: &RouteInner,
    revoked_rx: &mut watch::Receiver<bool>,
    idle_timeout: Duration,
) -> io::Result<()> {
    write_cached_headers(
        &mut stream,
        206,
        "Partial Content",
        cr.start,
        cr.end,
        cr.total,
        body.len() as u64,
        content_type,
    )
    .await?;
    if write_slice_with_timeout(&mut stream, body, revoked_rx, idle_timeout)
        .await
        .is_ok()
    {
        route.record_served_bytes(body.len() as u64);
    }
    let _ = stream.shutdown().await;
    Ok(())
}

async fn forward_upstream_response(
    mut downstream: TcpStream,
    upstream: reqwest::Response,
    method: RequestMethod,
    route: &RouteInner,
    revoked_rx: &mut watch::Receiver<bool>,
    body_idle_timeout: Duration,
) -> io::Result<()> {
    let status = upstream.status();
    let code = status.as_u16();
    let reason = status.canonical_reason().unwrap_or("Unknown");
    let mut header = format!("HTTP/1.1 {code} {reason}\r\nConnection: close\r\n");
    if let Some(ct) = safe_header(upstream.headers(), CONTENT_TYPE) {
        header.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    if let Some(cl) =
        safe_header(upstream.headers(), CONTENT_LENGTH).filter(|v| v.parse::<u64>().is_ok())
    {
        header.push_str(&format!("Content-Length: {cl}\r\n"));
    }
    if let Some(cr) = safe_header(upstream.headers(), CONTENT_RANGE) {
        header.push_str(&format!("Content-Range: {cr}\r\n"));
    }
    if safe_header(upstream.headers(), ACCEPT_RANGES)
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("bytes"))
    {
        header.push_str("Accept-Ranges: bytes\r\n");
    }
    header.push_str("\r\n");
    downstream.write_all(header.as_bytes()).await?;
    if method == RequestMethod::Head || matches!(code, 204 | 304 | 416) {
        return downstream.shutdown().await;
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
                None => return downstream.shutdown().await,
            }
        }
    }
}
