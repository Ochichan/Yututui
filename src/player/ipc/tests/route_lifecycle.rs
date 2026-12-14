use super::*;

#[derive(Clone)]
struct TestRevocation(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl crate::playback_target::PlaybackRouteRevocation for TestRevocation {
    fn revoke(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

fn test_route_lease() -> (
    crate::playback_target::PlaybackRouteLease,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    let revoked = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let revocation: std::sync::Arc<dyn crate::playback_target::PlaybackRouteRevocation> =
        std::sync::Arc::new(TestRevocation(std::sync::Arc::clone(&revoked)));
    (
        crate::playback_target::PlaybackRouteLease::new(revocation),
        revoked,
    )
}

struct RecordingRouteProvider(std::sync::Arc<std::sync::atomic::AtomicU64>);

impl crate::playback_target::PlaybackRouteProvider for RecordingRouteProvider {
    fn open_route(
        &self,
        _target: crate::playback_target::CredentialedPlaybackRef,
        file_generation: u64,
    ) -> crate::playback_target::PlaybackRouteFuture {
        self.0
            .store(file_generation, std::sync::atomic::Ordering::Release);
        Box::pin(async {
            crate::playback_target::RoutedPlayback::new(32123, "a".repeat(32), test_route_lease().0)
        })
    }
}

#[tokio::test]
async fn credentialed_provider_receives_the_exact_reserved_generation() {
    let generation = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let provider = crate::playback_target::PlaybackRouteProviderHandle::new(std::sync::Arc::new(
        RecordingRouteProvider(std::sync::Arc::clone(&generation)),
    ));
    let (_generation_tx, generation_rx) = watch::channel(9);
    let outcome = validate_load_until_superseded(
        crate::playback_target::PlaybackDestination::Credentialed(
            crate::playback_target::CredentialedPlaybackRef::OpenSubsonic {
                backend_id: "backend".to_owned(),
                account_scope_id: "account".to_owned(),
                item_id: "item".to_owned(),
            },
        ),
        9,
        generation_rx,
        provider,
        crate::playback_target::DirectStreamResolverHandle::disabled(),
    )
    .await;

    assert_eq!(generation.load(std::sync::atomic::Ordering::Acquire), 9);
    assert!(matches!(
        outcome,
        LoadValidationOutcome::Validated {
            route_lease: Some(_),
            ..
        }
    ));
}

#[tokio::test]
async fn direct_loopback_target_cannot_forge_a_provider_route() {
    let (_generation_tx, generation_rx) = watch::channel(1);
    let outcome = validate_load_until_superseded(
        crate::playback_target::PlaybackDestination::Direct(
            "http://127.0.0.1:7890/stream/forged".to_owned(),
        ),
        1,
        generation_rx,
        crate::playback_target::PlaybackRouteProviderHandle::disabled(),
        crate::playback_target::DirectStreamResolverHandle::disabled(),
    )
    .await;

    assert!(matches!(
        outcome,
        LoadValidationOutcome::Rejected(reason) if reason == "blocked_destination"
    ));
}

#[tokio::test]
async fn typed_local_file_with_colon_never_triggers_scheme_rejection() {
    let (_generation_tx, generation_rx) = watch::channel(1);
    let outcome = validate_load_until_superseded(
        crate::playback_target::PlaybackDestination::local_file("Album: Live.mp3"),
        1,
        generation_rx,
        crate::playback_target::PlaybackRouteProviderHandle::disabled(),
        crate::playback_target::DirectStreamResolverHandle::disabled(),
    )
    .await;

    assert!(matches!(
        outcome,
        LoadValidationOutcome::Validated {
            ref url,
            route_lease: None,
            resolved_from_watch: None,
            range_cache_allowed: false,
        }
            if url == "./Album: Live.mp3"
    ));
}

struct FakeDirectResolver {
    resolved: Option<String>,
    reported_failures: std::sync::Arc<std::sync::Mutex<Vec<(String, String)>>>,
}

impl crate::playback_target::DirectStreamResolver for FakeDirectResolver {
    fn can_resolve_watch_url(&self, watch_url: &str) -> bool {
        watch_url.contains("youtube.com/watch?v=")
    }

    fn peek_cached_watch_url(&self, _watch_url: &str) -> Option<String> {
        None
    }

    fn resolve_watch_url(&self, _watch_url: String) -> crate::playback_target::DirectStreamFuture {
        let resolved = self.resolved.clone();
        Box::pin(async move { resolved })
    }

    fn report_playback_failure(&self, watch_url: &str, resolved_url: &str) {
        self.reported_failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((watch_url.to_owned(), resolved_url.to_owned()));
    }
}

#[tokio::test]
async fn direct_stream_resolver_rewrites_watch_url_and_reports_playback_failure() {
    let failures = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let resolver = crate::playback_target::DirectStreamResolverHandle::new(std::sync::Arc::new(
        FakeDirectResolver {
            resolved: Some("https://rr1---sn-test.googlevideo.com/videoplayback?id=1".to_owned()),
            reported_failures: std::sync::Arc::clone(&failures),
        },
    ));
    let (_generation_tx, generation_rx) = watch::channel(4);
    let watch = "https://music.youtube.com/watch?v=aAkMkVFwAoo";
    let outcome = validate_load_until_superseded(
        crate::playback_target::PlaybackDestination::Direct(watch.to_owned()),
        4,
        generation_rx,
        crate::playback_target::PlaybackRouteProviderHandle::disabled(),
        resolver.clone(),
    )
    .await;

    let (url, pair) = match outcome {
        LoadValidationOutcome::Validated {
            url,
            resolved_from_watch: Some(pair),
            ..
        } => (url, pair),
        _ => panic!("expected resolved direct stream"),
    };
    assert_eq!(
        url,
        "https://rr1---sn-test.googlevideo.com/videoplayback?id=1"
    );
    assert_eq!(pair.0, watch);
    assert_eq!(pair.1, url);

    let (emit, _rx) = event_sink(8);
    let mut state = DispatchState {
        stream_resolver: resolver,
        active_file_generation: Some(4),
        issued_file_generation: 4,
        ..DispatchState::default()
    };
    state.resolved_watch_urls.insert(4, pair);
    dispatch_incoming(
        r#"{"event":"end-file","reason":"error","file_error":"loading failed"}"#,
        &emit,
        &mut state,
    );
    assert_eq!(
        failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        1
    );
}

#[test]
fn legacy_reasonless_end_followed_by_idle_reports_resolved_watch_failure() {
    let failures = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let resolver = crate::playback_target::DirectStreamResolverHandle::new(std::sync::Arc::new(
        FakeDirectResolver {
            resolved: None,
            reported_failures: std::sync::Arc::clone(&failures),
        },
    ));
    let (emit, mut rx) = event_sink(8);
    let mut state = DispatchState {
        stream_resolver: resolver,
        playlist_identity_mode: PlaylistIdentityMode::Legacy,
        active_file_generation: Some(5),
        issued_file_generation: 5,
        ..DispatchState::default()
    };
    state.resolved_watch_urls.insert(
        5,
        (
            "https://music.youtube.com/watch?v=aAkMkVFwAoo".to_owned(),
            "https://rr1---sn-test.googlevideo.com/videoplayback?id=1".to_owned(),
        ),
    );
    dispatch_incoming(r#"{"event":"end-file"}"#, &emit, &mut state);
    assert!(
        failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty(),
        "must wait for idle to distinguish legacy failure from redirect"
    );
    dispatch_incoming(r#"{"event":"idle"}"#, &emit, &mut state);
    assert_eq!(
        failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        1
    );
    let (gen_id, event) = recv_file_event(&mut rx);
    assert_eq!(gen_id, 5);
    assert!(matches!(event, PlayerEvent::Error(_)));
}

#[tokio::test]
async fn direct_stream_resolver_miss_falls_back_to_original_watch_url() {
    let resolver = crate::playback_target::DirectStreamResolverHandle::new(std::sync::Arc::new(
        FakeDirectResolver {
            resolved: None,
            reported_failures: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
        },
    ));
    let (_generation_tx, generation_rx) = watch::channel(2);
    let watch = "https://music.youtube.com/watch?v=aAkMkVFwAoo";
    let outcome = validate_load_until_superseded(
        crate::playback_target::PlaybackDestination::Direct(watch.to_owned()),
        2,
        generation_rx,
        crate::playback_target::PlaybackRouteProviderHandle::disabled(),
        resolver,
    )
    .await;

    assert!(matches!(
        outcome,
        LoadValidationOutcome::Validated {
            ref url,
            route_lease: None,
            resolved_from_watch: None,
            range_cache_allowed: true,
        } if url == watch
    ));
}

#[test]
fn prefetched_cdn_url_failure_reports_resolved_url_without_watch_url() {
    let failures = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let resolver = crate::playback_target::DirectStreamResolverHandle::new(std::sync::Arc::new(
        FakeDirectResolver {
            resolved: None,
            reported_failures: std::sync::Arc::clone(&failures),
        },
    ));
    let cdn = "https://rr1---sn-test.googlevideo.com/videoplayback?id=prefetched";
    assert_eq!(tracked_stream_for_load(None, "file:///tmp/a.mp3"), None);
    assert_eq!(
        tracked_stream_for_load(None, "http://127.0.0.1:9999/route"),
        None
    );
    let pair = tracked_stream_for_load(None, cdn).expect("https prefetched URL tracked");
    let (emit, _rx) = event_sink(8);
    let mut state = DispatchState {
        stream_resolver: resolver,
        active_file_generation: Some(7),
        issued_file_generation: 7,
        ..DispatchState::default()
    };
    state.resolved_watch_urls.insert(7, pair);
    dispatch_incoming(
        r#"{"event":"end-file","reason":"error","file_error":"loading failed"}"#,
        &emit,
        &mut state,
    );
    let reported = failures
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert_eq!(reported.as_slice(), &[(String::new(), cdn.to_owned())]);
}

#[tokio::test]
async fn range_cache_wraps_only_eligible_ondemand_loads_when_long_form_seek_is_enabled() {
    use crate::config::LongFormSeekOptimization;
    use crate::player::cache_runtime::CacheRuntime;
    use crate::player::cache_support::CacheSpawnSupport;
    use crate::player::long_form_seek::{CacheOptionFamily, ControllerCapability};

    let support = CacheSpawnSupport {
        capability: ControllerCapability::Available(CacheOptionFamily::Modern),
        option_family: Some(CacheOptionFamily::Modern),
        override_source: None,
        cache_dir: None,
        spawn_args: Vec::new(),
    };
    let cdn = "https://rr1---sn-test.googlevideo.com/videoplayback?id=longform";
    let make_load = |source_context, range_cache_allowed| ValidatedLoad {
        request_id: 1,
        file_generation: 4,
        url: cdn.to_owned(),
        route_lease: None,
        resolved_from_watch: None,
        range_cache_allowed,
        resume: resume::ResumeLoad::None,
        source_context,
        wait_for_cache_reset: false,
    };

    // Off mode: never spawns proxy or wraps URL.
    let mut off_state = DispatchState {
        cache: Some(CacheRuntime::new(
            support.clone(),
            LongFormSeekOptimization::Off,
        )),
        ..DispatchState::default()
    };
    let mut off_load = make_load(MediaSourceContext::OnDemand, true);
    maybe_wrap_load_with_range_cache(&mut off_state, &mut off_load).await;
    assert_eq!(off_load.url, cdn);
    assert!(off_load.route_lease.is_none());
    assert!(off_state.range_cache.is_none());

    // Auto mode on Live radio: never spawns proxy or wraps URL.
    let mut auto_state = DispatchState {
        cache: Some(CacheRuntime::new(
            support.clone(),
            LongFormSeekOptimization::Auto,
        )),
        ..DispatchState::default()
    };
    let mut live_load = make_load(MediaSourceContext::Live, true);
    maybe_wrap_load_with_range_cache(&mut auto_state, &mut live_load).await;
    assert_eq!(live_load.url, cdn);
    assert!(live_load.route_lease.is_none());
    assert!(auto_state.range_cache.is_none());

    // Unresolved YtdlpPage (e.g. SoundCloud): range_cache_allowed == false must bypass proxy.
    let mut ytdlp_load = make_load(MediaSourceContext::OnDemand, false);
    maybe_wrap_load_with_range_cache(&mut auto_state, &mut ytdlp_load).await;
    assert_eq!(ytdlp_load.url, cdn);
    assert!(ytdlp_load.route_lease.is_none());

    // Custom mpv HTTP/TLS/proxy flags: bypass proxy so user mpv flags stay authoritative.
    let mut bypassed_state = DispatchState {
        cache: Some(CacheRuntime::new(support, LongFormSeekOptimization::Auto)),
        range_cache_bypassed_by_mpv_args: true,
        ..DispatchState::default()
    };
    let mut bypassed_load = make_load(MediaSourceContext::OnDemand, true);
    maybe_wrap_load_with_range_cache(&mut bypassed_state, &mut bypassed_load).await;
    assert_eq!(bypassed_load.url, cdn);
    assert!(bypassed_load.route_lease.is_none());
    assert!(bypassed_state.range_cache.is_none());

    // Auto mode on OnDemand direct HTTPS URL: wraps behind sealed loopback route lease.
    let mut on_demand_load = make_load(MediaSourceContext::OnDemand, true);
    let tracked = tracked_stream_for_load(
        on_demand_load.resolved_from_watch.clone(),
        &on_demand_load.url,
    );
    maybe_wrap_load_with_range_cache(&mut auto_state, &mut on_demand_load).await;
    assert!(on_demand_load.url.starts_with("http://127.0.0.1:"));
    assert!(on_demand_load.url.contains("/stream/"));
    assert!(on_demand_load.route_lease.is_some());
    assert!(auto_state.range_cache.is_some());
    assert_eq!(tracked, Some((String::new(), cdn.to_owned())));
}
