use super::*;

fn cache_runtime_for_correlation_test() -> CacheRuntime {
    CacheRuntime::new(
        crate::player::cache_support::CacheSpawnSupport {
            capability: crate::player::long_form_seek::ControllerCapability::Available(
                crate::player::long_form_seek::CacheOptionFamily::Modern,
            ),
            option_family: Some(crate::player::long_form_seek::CacheOptionFamily::Modern),
            override_source: None,
            cache_dir: None,
            spawn_args: Vec::new(),
        },
        crate::config::LongFormSeekOptimization::On,
    )
}

fn observe_eligible_long_form_facts(emit: &EventSink, state: &mut DispatchState) {
    for line in [
        r#"{"event":"property-change","name":"duration","data":3600.0}"#,
        r#"{"event":"property-change","name":"demuxer-via-network","data":true}"#,
        r#"{"event":"property-change","name":"seekable","data":true}"#,
        r#"{"event":"property-change","name":"partially-seekable","data":false}"#,
    ] {
        dispatch_incoming(line, emit, state);
    }
}

#[test]
fn finite_seekable_live_context_stays_ram_only_after_fact_replay() {
    let emit: EventSink = std::sync::Arc::new(|_| {});
    let mut state = DispatchState {
        issued_file_generation: 8,
        cache: Some(cache_runtime_for_correlation_test()),
        ..DispatchState::default()
    };
    state
        .media_source_contexts
        .insert(8, crate::player::MediaSourceContext::Live);
    assert!(remember_pending_load(&mut state, 18, 8, "loadfile"));

    dispatch_incoming(
        r#"{"event":"start-file","playlist_entry_id":81}"#,
        &emit,
        &mut state,
    );
    observe_eligible_long_form_facts(&emit, &mut state);
    dispatch_incoming(
        r#"{"error":"success","request_id":18,"data":{"playlist_entry_id":81}}"#,
        &emit,
        &mut state,
    );

    let status = state.cache.as_ref().expect("cache runtime").status();
    assert_eq!(
        status.effective,
        crate::player::long_form_seek::CacheEffectiveState::RamOnly
    );
    assert_eq!(
        status.reason,
        crate::player::long_form_seek::CacheReason::LiveSource
    );
    assert!(state.cache_actions.is_empty());
}

#[test]
fn stall_demand_starts_only_after_both_load_boundaries_in_either_order() {
    let emit: EventSink = Arc::new(|_| {});
    for restart_first in [false, true] {
        let mut state = DispatchState {
            active_file_generation: Some(8),
            issued_file_generation: 8,
            paused: false,
            ..DispatchState::default()
        };
        assert_eq!(playing_generation(&state), None);
        if restart_first {
            observe_playback_restart(&mut state);
            assert_eq!(playing_generation(&state), None);
            mark_file_loaded(&emit, &mut state, 8);
        } else {
            mark_file_loaded(&emit, &mut state, 8);
            assert_eq!(playing_generation(&state), None);
            observe_playback_restart(&mut state);
        }
        assert_eq!(playing_generation(&state), Some(8));
        state.paused = true;
        assert_eq!(playing_generation(&state), None);
        state.paused = false;
        state.issued_file_generation = 9;
        assert_eq!(playing_generation(&state), None);
        state.active_file_generation = None;
        assert_eq!(playing_generation(&state), None);
    }
}
