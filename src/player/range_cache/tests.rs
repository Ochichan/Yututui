use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::*;

#[test]
fn block_lru_cache_enforces_hard_byte_cap_and_lru_order() {
    let mut cache = BlockLruCache::new(4, 12); // max 3 blocks of 4 bytes
    assert_eq!(cache.insert(0, Arc::from(*b"aaaa")), 0);
    assert_eq!(cache.insert(1, Arc::from(*b"bbbb")), 0);
    assert_eq!(cache.insert(2, Arc::from(*b"cccc")), 0);
    assert_eq!(cache.cached_bytes(), 12);

    // Touch block 0 so block 1 becomes LRU.
    assert_eq!(cache.get(0).as_deref(), Some(&b"aaaa"[..]));
    assert_eq!(cache.insert(3, Arc::from(*b"dddd")), 1);
    assert_eq!(cache.cached_bytes(), 12);
    assert!(cache.get(1).is_none(), "block 1 should have been evicted");
    assert_eq!(cache.get(0).as_deref(), Some(&b"aaaa"[..]));
    assert_eq!(cache.get(2).as_deref(), Some(&b"cccc"[..]));
    assert_eq!(cache.get(3).as_deref(), Some(&b"dddd"[..]));

    cache.clear();
    assert_eq!(cache.cached_bytes(), 0);
    assert!(cache.get(0).is_none());
}

#[test]
fn coalesced_window_stops_at_eof_cap_and_already_cached_blocks() {
    let mut cache = BlockLruCache::new(64 * 1024, 24 * 1024 * 1024);
    cache.insert(3, Arc::from(vec![0u8; 64 * 1024]));
    let total_len = 10 * 64 * 1024 + 1234;

    // Starting at block 0 stops before cached block 3 (3 blocks: 0, 1, 2).
    assert_eq!(
        cache.plan_coalesced_window(0, total_len, 8),
        Some((0, 3 * 64 * 1024 - 1, 3))
    );
    // Starting at block 4 coalesces to EOF (blocks 4..=10 = 7 blocks, capped at total_len - 1).
    assert_eq!(
        cache.plan_coalesced_window(4, total_len, 8),
        Some((4 * 64 * 1024, total_len - 1, 7))
    );
    // Starting past EOF returns None.
    assert_eq!(cache.plan_coalesced_window(11, total_len, 8), None);
}

#[test]
fn validator_and_range_parsers_reject_weak_etags_and_invalid_ranges() {
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(reqwest::header::ETAG, "W/\"weak-1\"".parse().unwrap());
    assert!(StreamValidator::from_headers(&headers).is_err());

    headers.insert(reqwest::header::ETAG, "\"strong-1\"".parse().unwrap());
    assert_eq!(
        StreamValidator::from_headers(&headers),
        Ok(StreamValidator::StrongEtag("\"strong-1\"".to_owned()))
    );

    assert_eq!(
        parse_content_range_str("bytes 0-65535/100000"),
        Some(ParsedContentRange {
            start: 0,
            end: 65535,
            total: 100000,
        })
    );
    assert_eq!(parse_content_range_str("bytes 0-65535/*"), None);
    assert_eq!(parse_content_range_str("bytes 50-10/100"), None);
    assert_eq!(parse_content_range_str("bytes 0-100/100"), None);

    assert_eq!(
        parse_http_range("bytes=0-99").unwrap().resolve(1000),
        Some((0, 99))
    );
    assert_eq!(
        parse_http_range("bytes=-50").unwrap().resolve(1000),
        Some((950, 999))
    );
    assert_eq!(parse_http_range("bytes=1000-").unwrap().resolve(1000), None);
    assert!(parse_http_range("bytes=0-10, 20-30").is_err());
    assert!(parse_http_range("bytes=-0").is_err());
}

#[test]
fn eligibility_predicate_filters_live_local_watch_pages_and_off_mode() {
    let direct = "https://rr1---sn-example.googlevideo.com/videoplayback?id=1";
    assert!(is_eligible_for_range_cache(
        direct,
        MediaSourceContext::OnDemand,
        true
    ));
    assert!(!is_eligible_for_range_cache(
        direct,
        MediaSourceContext::OnDemand,
        false
    ));
    assert!(!is_eligible_for_range_cache(
        direct,
        MediaSourceContext::Live,
        true
    ));
    assert!(!is_eligible_for_range_cache(
        "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
        MediaSourceContext::OnDemand,
        true
    ));
    assert!(!is_eligible_for_range_cache(
        "https://youtu.be/dQw4w9WgXcQ",
        MediaSourceContext::OnDemand,
        true
    ));
    assert!(!is_eligible_for_range_cache(
        "/tmp/local-track.flac",
        MediaSourceContext::OnDemand,
        true
    ));
    assert!(!is_eligible_for_range_cache(
        "http://127.0.0.1:42000/stream/abcdef",
        MediaSourceContext::OnDemand,
        true
    ));
}

#[derive(Clone)]
struct MockOriginState {
    data: Arc<Mutex<Vec<u8>>>,
    etag: Arc<Mutex<Option<String>>>,
    ignore_range: Arc<Mutex<bool>>,
    force_status: Arc<Mutex<Option<u16>>>,
    request_count: Arc<AtomicUsize>,
    bytes_sent: Arc<AtomicUsize>,
}

impl MockOriginState {
    fn new(data: Vec<u8>, etag: Option<&str>) -> Self {
        Self {
            data: Arc::new(Mutex::new(data)),
            etag: Arc::new(Mutex::new(etag.map(str::to_owned))),
            ignore_range: Arc::new(Mutex::new(false)),
            force_status: Arc::new(Mutex::new(None)),
            request_count: Arc::new(AtomicUsize::new(0)),
            bytes_sent: Arc::new(AtomicUsize::new(0)),
        }
    }
}

async fn spawn_mock_origin(state: MockOriginState) -> (u16, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let state = state.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 1024];
                loop {
                    let Ok(n) = stream.read(&mut tmp).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&tmp[..n]);
                    if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                }
                state.request_count.fetch_add(1, Ordering::Relaxed);
                let text = String::from_utf8_lossy(&buf);
                let mut lines = text.split("\r\n");
                let first = lines.next().unwrap_or("");
                let method = first.split_ascii_whitespace().next().unwrap_or("GET");
                let mut range_hdr = None;
                let mut if_range_hdr = None;
                for line in lines {
                    if line.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("range") {
                            range_hdr = Some(v.trim().to_owned());
                        } else if k.eq_ignore_ascii_case("if-range") {
                            if_range_hdr = Some(v.trim().to_owned());
                        }
                    }
                }

                let forced = *state.force_status.lock().unwrap();
                if let Some(code) = forced {
                    let reason = match code {
                        403 => "Forbidden",
                        404 => "Not Found",
                        503 => "Service Unavailable",
                        _ => "Error",
                    };
                    let resp = format!(
                        "HTTP/1.1 {code} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.shutdown().await;
                    return;
                }

                let data = state.data.lock().unwrap().clone();
                let etag = state.etag.lock().unwrap().clone();
                let ignore_range = *state.ignore_range.lock().unwrap();
                let total = data.len() as u64;

                let if_range_matches = match (&if_range_hdr, &etag) {
                    (Some(req_tag), Some(cur_tag)) => req_tag == cur_tag,
                    (Some(_), None) => false,
                    (None, _) => true,
                };

                let etag_line = etag
                    .as_ref()
                    .map(|tag| format!("ETag: {tag}\r\n"))
                    .unwrap_or_default();

                if !ignore_range
                    && if_range_matches
                    && let Some(range_raw) = range_hdr
                    && let Ok(parsed) = parse_http_range(&range_raw)
                {
                    if let Some((start, end)) = parsed.resolve(total) {
                        let slice = &data[start as usize..=end as usize];
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/ogg\r\nAccept-Ranges: bytes\r\n{etag_line}Content-Range: bytes {start}-{end}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            slice.len()
                        );
                        let _ = stream.write_all(header.as_bytes()).await;
                        if method != "HEAD" {
                            let _ = stream.write_all(slice).await;
                            state.bytes_sent.fetch_add(slice.len(), Ordering::Relaxed);
                        }
                    } else {
                        let header = format!(
                            "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                        let _ = stream.write_all(header.as_bytes()).await;
                    }
                } else {
                    let accept = if ignore_range {
                        ""
                    } else {
                        "Accept-Ranges: bytes\r\n"
                    };
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: audio/ogg\r\n{accept}{etag_line}Content-Length: {total}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(header.as_bytes()).await;
                    if method != "HEAD" {
                        let _ = stream.write_all(&data).await;
                        state.bytes_sent.fetch_add(data.len(), Ordering::Relaxed);
                    }
                }
                let _ = stream.shutdown().await;
            });
        }
    });
    (port, handle)
}

fn deterministic_fixture(len: usize, seed: u8) -> Vec<u8> {
    (0..len)
        .map(|i| ((i.wrapping_mul(31) ^ (i >> 7) ^ usize::from(seed)) & 0xff) as u8)
        .collect()
}

fn test_client() -> reqwest::Client {
    reqwest::Client::builder()
        .no_proxy()
        .no_gzip()
        .build()
        .unwrap()
}

fn test_config(max_bytes: usize) -> RangeCacheConfig {
    RangeCacheConfig {
        max_bytes,
        allow_loopback_upstream: true,
        ..RangeCacheConfig::default()
    }
}

#[tokio::test]
async fn repeated_seeks_cut_origin_bytes_by_over_eighty_percent_with_exact_bytes() {
    let fixture = deterministic_fixture(4 * 1024 * 1024, 0x3a);
    let origin = MockOriginState::new(fixture.clone(), Some("\"fixture-v1\""));
    let (origin_port, origin_task) = spawn_mock_origin(origin.clone()).await;

    let (proxy, guard) = start(test_config(DEFAULT_MAX_BYTES)).await.unwrap();
    let routed = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/fixture.opus"))
        .unwrap();
    let (proxy_url, _lease) = routed.into_parts();
    let proxy_url = proxy_url.into_string();
    let client = test_client();

    let offsets = [128 * 1024usize, 1_024 * 1024, 2_048 * 1024, 3_072 * 1024];
    let read_len = 320 * 1024usize;
    let mut origin_after_first_sweep = 0usize;

    for sweep in 0..5 {
        for &offset in &offsets {
            let end = offset + read_len - 1;
            let resp = client
                .get(proxy_url.as_str())
                .header(reqwest::header::RANGE, format!("bytes={offset}-{end}"))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), reqwest::StatusCode::PARTIAL_CONTENT);
            let body = resp.bytes().await.unwrap();
            assert_eq!(body.as_ref(), &fixture[offset..=end]);
        }
        if sweep == 0 {
            origin_after_first_sweep = origin.bytes_sent.load(Ordering::Relaxed);
        }
    }

    let total_origin_bytes = origin.bytes_sent.load(Ordering::Relaxed);
    let repeated_origin_bytes = total_origin_bytes - origin_after_first_sweep;
    let repeated_served_bytes = 4 * offsets.len() * read_len;
    assert_eq!(
        repeated_origin_bytes, 0,
        "repeated seeks within 32 MiB LRU must require zero origin re-transfer"
    );
    let stats = proxy.stats_snapshot();
    assert!(
        stats.cache_hit_bytes >= repeated_served_bytes as u64,
        "cache hits ({}) should cover all repeated seeks ({repeated_served_bytes})",
        stats.cache_hit_bytes
    );

    guard.shutdown().await;
    origin_task.abort();
}

#[tokio::test]
async fn range_ignored_200_falls_back_cleanly_to_passthrough() {
    let fixture = deterministic_fixture(200 * 1024, 0x77);
    let origin = MockOriginState::new(fixture.clone(), Some("\"no-range\""));
    *origin.ignore_range.lock().unwrap() = true;
    let (origin_port, origin_task) = spawn_mock_origin(origin).await;

    let (proxy, guard) = start(test_config(DEFAULT_MAX_BYTES)).await.unwrap();
    let routed = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/stream.mp3"))
        .unwrap();
    let (proxy_url, _lease) = routed.into_parts();
    let proxy_url = proxy_url.into_string();
    let client = test_client();

    let resp = client.get(proxy_url.as_str()).send().await.unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let body = resp.bytes().await.unwrap();
    assert_eq!(body.as_ref(), fixture.as_slice());
    assert_eq!(proxy.stats_snapshot().passthrough_routes, 1);

    guard.shutdown().await;
    origin_task.abort();
}

#[tokio::test]
async fn http_416_and_403_status_codes_propagate_without_corrupting_cache() {
    let fixture = deterministic_fixture(256 * 1024, 0x19);
    let origin = MockOriginState::new(fixture.clone(), Some("\"v1\""));
    let (origin_port, origin_task) = spawn_mock_origin(origin.clone()).await;

    let (proxy, guard) = start(test_config(DEFAULT_MAX_BYTES)).await.unwrap();
    let routed = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/audio.opus"))
        .unwrap();
    let (proxy_url, _lease) = routed.into_parts();
    let proxy_url = proxy_url.into_string();
    let client = test_client();

    // Warm metadata via block 0.
    let ok = client
        .get(proxy_url.as_str())
        .header(reqwest::header::RANGE, "bytes=0-1023")
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(ok.bytes().await.unwrap().as_ref(), &fixture[..1024]);

    // Out-of-bounds range -> 416 Range Not Satisfiable.
    let oob = client
        .get(proxy_url.as_str())
        .header(reqwest::header::RANGE, "bytes=999999-")
        .send()
        .await
        .unwrap();
    assert_eq!(oob.status(), reqwest::StatusCode::RANGE_NOT_SATISFIABLE);

    // Expire upstream signed URL (403 Forbidden) and request an uncached block on a fresh route.
    *origin.force_status.lock().unwrap() = Some(403);
    let routed2 = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/expired.opus"))
        .unwrap();
    let (url2, _lease2) = routed2.into_parts();
    let url2 = url2.into_string();
    let forbidden = client
        .get(url2.as_str())
        .header(reqwest::header::RANGE, "bytes=0-1023")
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden.status(), reqwest::StatusCode::FORBIDDEN);

    guard.shutdown().await;
    origin_task.abort();
}

#[tokio::test]
async fn midstream_etag_change_invalidates_cache_and_never_mixes_versions() {
    let v1 = vec![0x11u8; 1024 * 1024];
    let v2 = vec![0x22u8; 1024 * 1024];
    let origin = MockOriginState::new(v1.clone(), Some("\"v1\""));
    let (origin_port, origin_task) = spawn_mock_origin(origin.clone()).await;

    let (proxy, guard) = start(test_config(DEFAULT_MAX_BYTES)).await.unwrap();
    let routed = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/mutable.opus"))
        .unwrap();
    let (proxy_url, _lease) = routed.into_parts();
    let proxy_url = proxy_url.into_string();
    let client = test_client();

    // Populate first 512 KiB (blocks 0..8) from v1.
    let r1 = client
        .get(proxy_url.as_str())
        .header(reqwest::header::RANGE, "bytes=0-4095")
        .send()
        .await
        .unwrap();
    assert_eq!(r1.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(r1.bytes().await.unwrap().as_ref(), &v1[..4096]);

    // Mutate resource on origin to v2 with a new ETag.
    *origin.data.lock().unwrap() = v2.clone();
    *origin.etag.lock().unwrap() = Some("\"v2\"".to_owned());

    // Reading an uncached region at 768 KiB sends `If-Range: "v1"`, origin returns 200 -> invalidates v1 cache!
    let r2 = client
        .get(proxy_url.as_str())
        .header(reqwest::header::RANGE, "bytes=786432-790527")
        .send()
        .await
        .unwrap();
    assert_eq!(r2.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    let b2 = r2.bytes().await.unwrap();
    assert_eq!(b2.as_ref(), &v2[786432..=790527]);
    assert!(proxy.stats_snapshot().validator_invalidations >= 1);

    // Re-reading offset 0 must now return v2 bytes, NEVER stale cached v1 bytes!
    let r3 = client
        .get(proxy_url.as_str())
        .header(reqwest::header::RANGE, "bytes=0-4095")
        .send()
        .await
        .unwrap();
    assert_eq!(r3.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(r3.bytes().await.unwrap().as_ref(), &v2[..4096]);

    guard.shutdown().await;
    origin_task.abort();
}

#[tokio::test]
async fn route_revocation_releases_cached_memory_and_blocks_post_close_origin_fetches() {
    let fixture = deterministic_fixture(512 * 1024, 0x55);
    let origin = MockOriginState::new(fixture.clone(), Some("\"revoke\""));
    let (origin_port, origin_task) = spawn_mock_origin(origin.clone()).await;

    let (proxy, guard) = start(test_config(DEFAULT_MAX_BYTES)).await.unwrap();
    let routed = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/track.opus"))
        .unwrap();
    let (proxy_url, lease) = routed.into_parts();
    let proxy_url = proxy_url.into_string();
    let client = test_client();

    let resp = client
        .get(proxy_url.as_str())
        .header(reqwest::header::RANGE, "bytes=0-65535")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    let _ = resp.bytes().await.unwrap();
    assert!(proxy.active_cached_bytes() > 0);
    let route_inspector = proxy
        .inspect_route(&proxy_url)
        .expect("active route must be inspectable");
    assert!(route_inspector.cached_bytes() > 0);

    // Revoke route (Stop / track switch).
    lease.revoke();
    assert_eq!(
        proxy.active_cached_bytes(),
        0,
        "revoking a route must immediately drop cached memory"
    );
    assert_eq!(
        route_inspector.cached_bytes(),
        0,
        "revoking a route must clear the detached route's own block cache"
    );

    let origin_requests_before = origin.request_count.load(Ordering::Relaxed);
    let late = client
        .get(proxy_url.as_str())
        .header(reqwest::header::RANGE, "bytes=0-65535")
        .send()
        .await
        .unwrap();
    assert_eq!(late.status(), reqwest::StatusCode::NOT_FOUND);
    assert_eq!(
        origin.request_count.load(Ordering::Relaxed),
        origin_requests_before,
        "revoked route must perform zero post-close upstream fetches"
    );

    guard.shutdown().await;
    origin_task.abort();
}

#[tokio::test]
async fn lru_eviction_keeps_memory_strictly_bounded_under_large_streaming() {
    let fixture = deterministic_fixture(1024 * 1024, 0x9c);
    let origin = MockOriginState::new(fixture.clone(), Some("\"bounded\""));
    let (origin_port, origin_task) = spawn_mock_origin(origin).await;

    let cap = 256 * 1024; // 4 blocks max
    let (proxy, guard) = start(test_config(cap)).await.unwrap();
    let routed = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/big.opus"))
        .unwrap();
    let (proxy_url, _lease) = routed.into_parts();
    let proxy_url = proxy_url.into_string();
    let client = test_client();

    let resp = client.get(proxy_url.as_str()).send().await.unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let body = resp.bytes().await.unwrap();
    assert_eq!(body.as_ref(), fixture.as_slice());
    assert!(
        proxy.active_cached_bytes() <= cap,
        "cached bytes ({}) exceeded hard cap ({cap})",
        proxy.active_cached_bytes()
    );
    assert!(proxy.stats_snapshot().evictions > 0);

    guard.shutdown().await;
    origin_task.abort();
}

#[tokio::test]
async fn suffix_range_and_head_requests_work_from_cache_without_extra_origin_fetches() {
    let fixture = deterministic_fixture(300_000, 0x42);
    let origin = MockOriginState::new(fixture.clone(), Some("\"suffix\""));
    let (origin_port, origin_task) = spawn_mock_origin(origin.clone()).await;

    let (proxy, guard) = start(test_config(DEFAULT_MAX_BYTES)).await.unwrap();
    let routed = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/footer.opus"))
        .unwrap();
    let (proxy_url, _lease) = routed.into_parts();
    let proxy_url = proxy_url.into_string();
    let client = test_client();

    // Footer suffix probe (mpv Ogg/Opus/MP4 duration & cue probe).
    let suffix = client
        .get(proxy_url.as_str())
        .header(reqwest::header::RANGE, "bytes=-65536")
        .send()
        .await
        .unwrap();
    assert_eq!(suffix.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    let body = suffix.bytes().await.unwrap();
    assert_eq!(body.as_ref(), &fixture[300_000 - 65536..]);

    let origin_after_probe = origin.request_count.load(Ordering::Relaxed);
    let head = client.head(proxy_url.as_str()).send().await.unwrap();
    assert_eq!(head.status(), reqwest::StatusCode::OK);
    assert_eq!(
        head.headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok()),
        Some("300000")
    );
    assert_eq!(
        origin.request_count.load(Ordering::Relaxed),
        origin_after_probe,
        "HEAD after probe must serve directly from cached metadata"
    );

    guard.shutdown().await;
    origin_task.abort();
}

#[tokio::test]
async fn unused_route_ttl_expiry_never_deadlocks_mint_or_find_route() {
    let mut cfg = test_config(DEFAULT_MAX_BYTES);
    cfg.unused_route_ttl = Duration::from_millis(20);
    let (proxy, guard) = start(cfg).await.unwrap();

    // Expired route swept during find_route must return 404 without deadlocking.
    let routed1 = proxy.mint_route("http://127.0.0.1:9/expired1").unwrap();
    let (url1, _lease1) = routed1.into_parts();
    tokio::time::sleep(Duration::from_millis(40)).await;
    let client = test_client();
    let resp = tokio::time::timeout(
        Duration::from_secs(2),
        client.get(url1.into_string()).send(),
    )
    .await
    .expect("find_route must not deadlock on expired route")
    .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::NOT_FOUND);

    // Expired route swept during mint_route must succeed without deadlocking.
    let _routed2 = proxy.mint_route("http://127.0.0.1:9/expired2").unwrap();
    tokio::time::sleep(Duration::from_millis(40)).await;
    let _routed3 = proxy
        .mint_route("http://127.0.0.1:9/fresh")
        .expect("mint_route must not deadlock sweeping expired routes");

    guard.shutdown().await;
}

#[tokio::test]
async fn weak_etag_passthrough_fallback_reissues_exact_client_range_without_truncation() {
    // 768 KiB fixture > 512 KiB probe_range so truncation on full GET or offset mismatch is obvious.
    let fixture = deterministic_fixture(768 * 1024, 0x73);
    let origin = MockOriginState::new(fixture.clone(), Some("W/\"weak-etag\""));
    let (origin_port, origin_task) = spawn_mock_origin(origin).await;

    let (proxy, guard) = start(test_config(DEFAULT_MAX_BYTES)).await.unwrap();
    let client = test_client();

    // Case 1: Full GET (no Range) must receive all 768 KiB (200 OK), never a 512 KiB 206 probe slice.
    let r1 = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/weak-full.opus"))
        .unwrap();
    let (url1, _l1) = r1.into_parts();
    let resp1 = client.get(url1.into_string()).send().await.unwrap();
    assert_eq!(resp1.status(), reqwest::StatusCode::OK);
    assert_eq!(resp1.bytes().await.unwrap().as_ref(), fixture.as_slice());

    // Case 2: Unaligned mid-file open-ended Range must start at exact client offset 100000 and reach EOF.
    let r2 = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/weak-range.opus"))
        .unwrap();
    let (url2, _l2) = r2.into_parts();
    let resp2 = client
        .get(url2.into_string())
        .header(reqwest::header::RANGE, "bytes=100000-")
        .send()
        .await
        .unwrap();
    assert_eq!(resp2.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(resp2.bytes().await.unwrap().as_ref(), &fixture[100_000..]);

    guard.shutdown().await;
    origin_task.abort();
}

#[tokio::test]
async fn cdn_capped_partial_206_and_compressed_and_redirect_origins_behave_safely() {
    let fixture = deterministic_fixture(384 * 1024, 0x3b);
    let fixture_for_server = fixture.clone();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let origin_port = listener.local_addr().unwrap().port();
    let origin_task = tokio::spawn(async move {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let data = fixture_for_server.clone();
            tokio::spawn(async move {
                let mut raw = Vec::with_capacity(512);
                let mut chunk = [0u8; 512];
                loop {
                    let Ok(n) = socket.read(&mut chunk).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    raw.extend_from_slice(&chunk[..n]);
                    if raw.windows(4).any(|w| w == b"\r\n\r\n") || raw.len() >= 16 * 1024 {
                        break;
                    }
                }
                let req = String::from_utf8_lossy(&raw);
                let first = req.lines().next().unwrap_or("");
                let path = first.split_ascii_whitespace().nth(1).unwrap_or("/");
                let range_line = req
                    .lines()
                    .find(|line| line.to_ascii_lowercase().starts_with("range:"))
                    .and_then(|line| line.split_once(':'))
                    .map(|(_, v)| v.trim().to_owned());

                if path == "/redirect" {
                    let resp = format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{origin_port}/capped\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    return;
                }
                if path == "/gzip" {
                    let payload = b"FAKE-GZIP-PAYLOAD-BYTES";
                    let resp = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Encoding: gzip\r\nContent-Range: bytes 0-{}/{}\r\nETag: \"gz\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload.len() - 1,
                        payload.len(),
                        payload.len(),
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    let _ = socket.write_all(payload).await;
                    return;
                }
                if path == "/oversized-cr" {
                    let resp = "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-999999999/1000000000\r\nETag: \"big\"\r\nContent-Length: 4\r\nConnection: close\r\n\r\nabcd";
                    let _ = socket.write_all(resp.as_bytes()).await;
                    return;
                }
                // `/capped`: caps every 206 response to at most 128 KiB (2 blocks < 512 KiB coalesce window).
                let total = data.len() as u64;
                if let Some(raw) = range_line
                    && let Ok(ParsedRangeHeader::ByteRange(r)) = parse_http_range_header(&raw)
                    && let Some((start, end)) = r.resolve(total)
                {
                    let capped_end = end.min(start.saturating_add(128 * 1024 - 1));
                    let slice = &data[start as usize..=capped_end as usize];
                    let resp = format!(
                        "HTTP/1.1 206 Partial Content\r\nETag: \"cap\"\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{capped_end}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        slice.len()
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    let _ = socket.write_all(slice).await;
                } else {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nETag: \"cap\"\r\nAccept-Ranges: bytes\r\nContent-Length: {total}\r\nConnection: close\r\n\r\n"
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    let _ = socket.write_all(&data).await;
                }
            });
        }
    });

    let (proxy, guard) = start(test_config(DEFAULT_MAX_BYTES)).await.unwrap();
    let client = test_client();

    // 1. 302 redirect -> 128 KiB capped 206 origin: full 384 KiB stream must succeed without 502!
    let r_cap = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/redirect"))
        .unwrap();
    let (url_cap, _l_cap) = r_cap.into_parts();
    let url_cap = url_cap.into_string();
    let resp = client
        .get(&url_cap)
        .header("X-Long-Client-Header", "a".repeat(512))
        .header(reqwest::header::RANGE, "BYTES=0-393215")
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(resp.bytes().await.unwrap().as_ref(), fixture.as_slice());

    // Exact cache_hit_bytes accounting on small 1 KiB cached read: must record 1024, not 65536.
    let before_hits = proxy.stats_snapshot().cache_hit_bytes;
    let small = client
        .get(&url_cap)
        .header(reqwest::header::RANGE, "bytes=100-1123")
        .send()
        .await
        .unwrap();
    assert_eq!(small.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(small.bytes().await.unwrap().as_ref(), &fixture[100..=1123]);
    assert_eq!(proxy.stats_snapshot().cache_hit_bytes - before_hits, 1024);

    // 2. Content-Encoding: gzip must never be cached and must preserve Content-Encoding header.
    let r_gz = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/gzip"))
        .unwrap();
    let (url_gz, _l_gz) = r_gz.into_parts();
    let gz_resp = client.get(url_gz.into_string()).send().await.unwrap();
    assert_eq!(
        gz_resp
            .headers()
            .get(reqwest::header::CONTENT_ENCODING)
            .and_then(|v| v.to_str().ok()),
        Some("gzip")
    );
    assert_eq!(
        gz_resp.bytes().await.unwrap().as_ref(),
        b"FAKE-GZIP-PAYLOAD-BYTES"
    );

    // 3. Oversized Content-Range on probe must fail open cleanly without allocating 1 GiB.
    let r_big = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/oversized-cr"))
        .unwrap();
    let (url_big, _l_big) = r_big.into_parts();
    let big_resp = client.get(url_big.into_string()).send().await.unwrap();
    assert_eq!(big_resp.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(big_resp.bytes().await.unwrap().as_ref(), b"abcd");

    guard.shutdown().await;
    origin_task.abort();
}

#[tokio::test]
async fn eligibility_and_config_guards_reject_ytdlp_manifests_and_zero_block_size() {
    let mut bad = test_config(DEFAULT_MAX_BYTES);
    bad.block_size = 0;
    assert!(start(bad).await.is_err());

    assert!(!is_eligible_for_range_cache(
        "https://soundcloud.com/artist/track",
        MediaSourceContext::OnDemand,
        true
    ));
    assert!(!is_eligible_for_range_cache(
        "https://manifest.googlevideo.com/api/manifest/hls_playlist/expire/123",
        MediaSourceContext::OnDemand,
        true
    ));
    assert!(!is_eligible_for_range_cache(
        "https://cdn.example.com/audio/stream.m3u8",
        MediaSourceContext::OnDemand,
        true
    ));
    assert!(!is_eligible_for_range_cache(
        "https://cdn.example.com/audio/stream.mpd",
        MediaSourceContext::OnDemand,
        true
    ));
    assert!(crate::player::cache_support::has_custom_http_or_tls_args(
        &["--http-proxy=http://127.0.0.1:8080".to_owned()],
        None,
    ));
    assert!(!crate::player::cache_support::has_custom_http_or_tls_args(
        &["--ao=null".to_owned(), "--volume=0".to_owned()],
        Some("--mute=yes"),
    ));
}

#[tokio::test]
#[ignore = "external mpv harness bridge driven by YTM_RANGE_BENCH_UPSTREAM and YTM_RANGE_BENCH_DIR"]
async fn serve_range_cache_fixture_for_external_mpv_bench() {
    let upstream = std::env::var("YTM_RANGE_BENCH_UPSTREAM")
        .expect("set YTM_RANGE_BENCH_UPSTREAM to origin URL");
    let dir = std::path::PathBuf::from(
        std::env::var("YTM_RANGE_BENCH_DIR").expect("set YTM_RANGE_BENCH_DIR to temp directory"),
    );
    let max_bytes = std::env::var("YTM_RANGE_BENCH_MAX_BYTES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(DEFAULT_MAX_BYTES);
    let (proxy, guard) = start(test_config(max_bytes)).await.unwrap();
    let routed = proxy.mint_route(&upstream).unwrap();
    let (proxy_url, lease) = routed.into_parts();
    let proxy_url = proxy_url.into_string();
    std::fs::write(dir.join("ready.url"), &proxy_url).unwrap();

    let done_path = dir.join("done.flag");
    while !done_path.exists() {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let stats = proxy.stats_snapshot();
    let cached_before_revoke = proxy.active_cached_bytes();
    let route_inspector = proxy.inspect_route(&proxy_url);
    lease.revoke();
    let cached_after_revoke = proxy.active_cached_bytes();
    assert_eq!(cached_after_revoke, 0);
    if let Some(inspector) = route_inspector {
        assert_eq!(inspector.cached_bytes(), 0);
    }
    let summary = format!(
        "{{\"origin_bytes\":{},\"served_bytes\":{},\"cache_hit_bytes\":{},\"upstream_requests\":{},\"cache_hits\":{},\"cache_misses\":{},\"evictions\":{},\"validator_invalidations\":{},\"passthrough_routes\":{},\"cached_before_revoke\":{},\"cached_after_revoke\":{}}}\n",
        stats.origin_bytes,
        stats.served_bytes,
        stats.cache_hit_bytes,
        stats.upstream_requests,
        stats.cache_hits,
        stats.cache_misses,
        stats.evictions,
        stats.validator_invalidations,
        stats.passthrough_routes,
        cached_before_revoke,
        cached_after_revoke
    );
    std::fs::write(dir.join("stats.json"), &summary).unwrap();
    guard.shutdown().await;
}

#[tokio::test]
async fn extensionless_manifest_redirects_to_origin_and_final_url_scopes_etag() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    let resource_a = vec![b'A'; 256 * 1024];
    let resource_b = vec![b'B'; 256 * 1024];
    let flip = Arc::new(AtomicUsize::new(0));
    let flip_for_server = Arc::clone(&flip);

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let origin_port = listener.local_addr().unwrap().port();
    let origin_task = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let a = resource_a.clone();
            let b = resource_b.clone();
            let flip = Arc::clone(&flip_for_server);
            tokio::spawn(async move {
                let mut raw = Vec::with_capacity(512);
                let mut chunk = [0u8; 512];
                loop {
                    let Ok(n) = socket.read(&mut chunk).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    raw.extend_from_slice(&chunk[..n]);
                    if raw.windows(4).any(|w| w == b"\r\n\r\n") || raw.len() >= 16 * 1024 {
                        break;
                    }
                }
                let req = String::from_utf8_lossy(&raw);
                let first = req.lines().next().unwrap_or("");
                let path = first.split_ascii_whitespace().nth(1).unwrap_or("/");
                if path == "/extensionless-hls" {
                    let body = b"#EXTM3U\n#EXTINF:6.0,\nsegment1.ts\n";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.apple.mpegurl\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    let _ = socket.write_all(body).await;
                    return;
                }
                if path == "/redirect-target" {
                    let target = if flip.fetch_add(1, Ordering::SeqCst) == 0 {
                        "/res-a"
                    } else {
                        "/res-b"
                    };
                    let resp = format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{origin_port}{target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    return;
                }
                let data = if path == "/res-a" { &a } else { &b };
                let range_line = req
                    .lines()
                    .find(|line| line.to_ascii_lowercase().starts_with("range:"))
                    .and_then(|line| line.split_once(':'))
                    .map(|(_, v)| v.trim().to_owned());
                let (start, end) = match range_line
                    .as_deref()
                    .and_then(|r| r.strip_prefix("bytes="))
                    .and_then(|r| r.split_once('-'))
                {
                    Some((s, e)) => (
                        s.parse::<usize>().unwrap_or(0),
                        e.parse::<usize>()
                            .unwrap_or(data.len() - 1)
                            .min(data.len() - 1),
                    ),
                    None => (0, data.len() - 1),
                };
                let slice = &data[start..=end];
                let resp = format!(
                    "HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\nContent-Range: bytes {start}-{end}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    data.len(),
                    slice.len()
                );
                let _ = socket.write_all(resp.as_bytes()).await;
                let _ = socket.write_all(slice).await;
            });
        }
    });

    let mut cfg = test_config(DEFAULT_MAX_BYTES);
    cfg.block_size = 64 * 1024;
    cfg.max_coalesce_blocks = 1;
    let (proxy, guard) = start(cfg).await.unwrap();
    let client = test_client();

    let no_redirect_client = reqwest::Client::builder()
        .no_proxy()
        .no_gzip()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();

    // 1. Extensionless HLS manifest returns 307 to the upstream URL so relative segments resolve upstream.
    let manifest_origin = format!("http://127.0.0.1:{origin_port}/extensionless-hls");
    let manifest_route = proxy.mint_route(&manifest_origin).unwrap();
    let (manifest_proxy_url, _lease1) = manifest_route.into_parts();
    let manifest_proxy_url = manifest_proxy_url.into_string();
    let resp = no_redirect_client
        .get(manifest_proxy_url.as_str())
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(
        resp.headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some(manifest_origin.as_str())
    );
    let followed = client
        .get(manifest_proxy_url.as_str())
        .send()
        .await
        .unwrap();
    assert_eq!(followed.status(), reqwest::StatusCode::OK);
    assert_eq!(followed.url().as_str(), manifest_origin.as_str());

    // 2. Redirect target switching from /res-a to /res-b with identical length and ETag `"v1"`
    //    must invalidate the cached route rather than mixing bytes across resources.
    let redir_route = proxy
        .mint_route(&format!("http://127.0.0.1:{origin_port}/redirect-target"))
        .unwrap();
    let (redir_proxy_url, _lease2) = redir_route.into_parts();
    let redir_proxy_url = redir_proxy_url.into_string();
    let first = client
        .get(redir_proxy_url.as_str())
        .header(reqwest::header::RANGE, "bytes=0-65535")
        .send()
        .await
        .unwrap();
    assert_eq!(first.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    let body1 = first.bytes().await.unwrap();
    assert!(body1.iter().all(|&byte| byte == b'A'));

    // Next uncached block hits /res-b (same length + same ETag `"v1"`, different final URL).
    let second = client
        .get(redir_proxy_url.as_str())
        .header(reqwest::header::RANGE, "bytes=65536-131071")
        .send()
        .await
        .unwrap();
    assert_eq!(second.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    let body2 = second.bytes().await.unwrap();
    assert!(body2.iter().all(|&byte| byte == b'B'));
    assert!(
        proxy.stats_snapshot().validator_invalidations >= 1,
        "changing final redirect resource URL must invalidate cache even with matching ETag"
    );

    // Also verify config-loading flags trigger range-cache bypass while --no-config does not.
    assert!(crate::player::cache_support::has_custom_http_or_tls_args(
        &["--include=/tmp/media.conf".to_owned()],
        None,
    ));
    assert!(crate::player::cache_support::has_custom_http_or_tls_args(
        &["--config-dir=/tmp/mpv".to_owned()],
        None,
    ));
    assert!(crate::player::cache_support::has_custom_http_or_tls_args(
        &["--stream-lavf-o=headers=X-Auth:1".to_owned()],
        None,
    ));
    assert!(!crate::player::cache_support::has_custom_http_or_tls_args(
        &["--no-config".to_owned()],
        None,
    ));

    guard.shutdown().await;
    origin_task.abort();
}
