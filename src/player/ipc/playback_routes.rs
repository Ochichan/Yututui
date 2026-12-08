fn finish_load_validation_parts(
    emit: &EventSink,
    state: &mut DispatchState,
    request_id: u64,
    file_generation: u64,
    resume: resume::ResumeLoad,
    source_context: MediaSourceContext,
    validated: LoadValidationOutcome,
) -> Option<PendingLoadBoundary> {
    match validated {
        LoadValidationOutcome::Validated {
            url,
            route_lease,
            resolved_from_watch,
        } => {
            let wait_for_cache_reset = prepare_load_replacement(state);
            Some(PendingLoadBoundary::Validated(Box::new(ValidatedLoad {
                request_id,
                file_generation,
                url,
                route_lease,
                resolved_from_watch,
                resume,
                source_context,
                wait_for_cache_reset,
            })))
        }
        LoadValidationOutcome::Superseded => {
            record_resume_outcome(
                resume.request(),
                super::diagnostics::SourceRecoveryOutcome::Superseded,
            );
            None
        }
        LoadValidationOutcome::Rejected(error) => {
            record_resume_outcome(
                resume.request(),
                super::diagnostics::SourceRecoveryOutcome::ValidationRejected,
            );
            tracing::warn!(%error, "blocked unsafe playback URL");
            emit(PlayerEvent::file_scoped(
                file_generation,
                PlayerEvent::Error(format!("blocked playback URL: {error}")),
            ));
            let wait_for_cache_reset = prepare_load_replacement(state);
            Some(PendingLoadBoundary::RejectedStop {
                file_generation,
                wait_for_cache_reset,
            })
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn begin_or_dispatch_command(
    conn: &Stream,
    emit: &EventSink,
    state: &mut DispatchState,
    request_id: &mut u64,
    file_generation_rx: &watch::Receiver<u64>,
    route_provider: &crate::playback_target::PlaybackRouteProviderHandle,
    stream_resolver: &crate::playback_target::DirectStreamResolverHandle,
    pending_load_boundary: &mut Option<PendingLoadBoundary>,
    cache_reset_pending: &mut bool,
    cmd: PlayerCmd,
) -> io::Result<Option<PendingLoadValidation>> {
    if let PlayerCmd::SetLongFormSeekOptimization(requested) = &cmd {
        let action = state
            .cache
            .as_mut()
            .and_then(|cache| cache.update_requested(*requested));
        queue_cache_action(state, action);
        return Ok(None);
    }
    let load = match cmd {
        PlayerCmd::Load(load) => Some((
            load.destination().clone(),
            load.source_context(),
            load.reserved_file_generation(),
            None,
        )),
        PlayerCmd::LoadWithResume(resume) => Some((
            resume.destination.clone(),
            resume.source_context,
            resume.reserved_file_generation(),
            Some(resume),
        )),
        cmd => {
            if matches!(cmd, PlayerCmd::Stop) {
                state.issued_file_generation =
                    reserve_published_file_generation(state, *file_generation_rx.borrow());
            }
            dispatch_command(conn, emit, state, request_id, cmd, None).await?;
            None
        }
    };
    if let Some((destination, source_context, reserved_generation, resume)) = load {
        *request_id = request_id.wrapping_add(1);
        // The public handle has already admitted this generation, but the actor does not publish
        // it as issued until validation has succeeded and `loadfile` is actually dispatched.
        // A seek/pause that supersedes recovery validation can therefore keep using the ready
        // current generation instead of waiting forever for a file that was never sent to mpv.
        let file_generation = reserve_captured_file_generation(
            state,
            *file_generation_rx.borrow(),
            reserved_generation,
        );
        let load_request_id = *request_id;
        // Synchronous fast path for typed local files, cached YouTube watch URLs, and
        // non-resolvable direct targets: avoids spawning a Tokio task and an extra select turn.
        let sync_outcome = match &destination {
            crate::playback_target::PlaybackDestination::LocalFile(path) => Some(
                crate::playback_target::normalize_local_path_for_mpv(path)
                    .map(|url| (url, None)),
            ),
            crate::playback_target::PlaybackDestination::Direct(target) => {
                if let Some(cached) = stream_resolver.peek_cached_watch_url(target) {
                    crate::playback_target::try_validate_playback_target_sync(&cached).map(|res| {
                        res.map(|url| (url.clone(), Some((target.clone(), url))))
                    })
                } else if stream_resolver.can_resolve_watch_url(target) {
                    None
                } else {
                    crate::playback_target::try_validate_playback_target_sync(target)
                        .map(|res| res.map(|url| (url, None)))
                }
            }
            crate::playback_target::PlaybackDestination::Credentialed(_) => None,
        };
        if let Some(sync_result) = sync_outcome {
            let outcome = if *file_generation_rx.borrow() > file_generation {
                LoadValidationOutcome::Superseded
            } else {
                match sync_result {
                    Ok((url, resolved_from_watch)) => LoadValidationOutcome::Validated {
                        url,
                        route_lease: None,
                        resolved_from_watch,
                    },
                    Err(error) => {
                        LoadValidationOutcome::Rejected(error.handoff_reason().to_owned())
                    }
                }
            };
            let boundary = finish_load_validation_parts(
                emit,
                state,
                load_request_id,
                file_generation,
                resume::ResumeLoad::from_request(resume),
                source_context,
                outcome,
            );
            if boundary
                .as_ref()
                .is_some_and(PendingLoadBoundary::wait_for_cache_reset)
            {
                *cache_reset_pending = true;
            }
            if let Some(boundary) = boundary {
                if !boundary.wait_for_cache_reset() || !*cache_reset_pending {
                    match boundary {
                        PendingLoadBoundary::Validated(validated_load) => {
                            dispatch_validated_load(conn, state, request_id, *validated_load)
                                .await?;
                        }
                        PendingLoadBoundary::RejectedStop {
                            file_generation, ..
                        } => {
                            dispatch_rejected_load_stop(
                                conn,
                                emit,
                                state,
                                request_id,
                                file_generation,
                            )
                            .await?;
                        }
                    }
                } else {
                    *pending_load_boundary = Some(boundary);
                }
            }
            return Ok(None);
        }
        let task = tokio::spawn(validate_load_until_superseded(
            destination,
            file_generation,
            file_generation_rx.clone(),
            route_provider.clone(),
            stream_resolver.clone(),
        ));
        return Ok(Some(PendingLoadValidation {
            request_id: load_request_id,
            file_generation,
            task,
            resume: resume::ResumeLoad::from_request(resume),
            source_context,
        }));
    }
    Ok(None)
}

fn inherit_owner_file_generation(state: &mut DispatchState, published: u64) {
    state.admitted_file_generation = published;
    state.issued_file_generation = published;
}

fn admit_owner_generation_without_issuing(state: &mut DispatchState, published: u64) -> u64 {
    state.admitted_file_generation = published;
    published
}

fn reserve_published_file_generation(state: &mut DispatchState, published: u64) -> u64 {
    reserve_captured_file_generation(state, published, None)
}

fn reserve_captured_file_generation(
    state: &mut DispatchState,
    published: u64,
    captured: Option<u64>,
) -> u64 {
    if let Some(captured) = captured {
        state.admitted_file_generation = state.admitted_file_generation.max(captured);
        return captured;
    }
    let local = state
        .admitted_file_generation
        .max(state.issued_file_generation);
    if published != 0 && published >= local {
        return admit_owner_generation_without_issuing(state, published);
    }
    state.admitted_file_generation = local.wrapping_add(1);
    state.admitted_file_generation
}

async fn validate_load_until_superseded(
    destination: crate::playback_target::PlaybackDestination,
    file_generation: u64,
    mut file_generation_rx: watch::Receiver<u64>,
    route_provider: crate::playback_target::PlaybackRouteProviderHandle,
    stream_resolver: crate::playback_target::DirectStreamResolverHandle,
) -> LoadValidationOutcome {
    let validation = async move {
        match destination {
            crate::playback_target::PlaybackDestination::LocalFile(path) => {
                crate::playback_target::normalize_local_path_for_mpv(&path)
                    .map(|url| (url, None, None))
                    .map_err(|error| error.handoff_reason())
            }
            crate::playback_target::PlaybackDestination::Direct(target) => {
                let validated =
                    crate::playback_target::validate_playback_target_for_handoff(&target)
                        .await
                        .map_err(|error| error.handoff_reason())?;
                if stream_resolver.can_resolve_watch_url(&validated)
                    && let Some(resolved) =
                        stream_resolver.resolve_watch_url(validated.clone()).await
                    && let Some(Ok(clean)) =
                        crate::playback_target::try_validate_playback_target_sync(&resolved)
                {
                    return Ok((clean.clone(), None, Some((validated, clean))));
                }
                Ok((validated, None, None))
            }
            crate::playback_target::PlaybackDestination::Credentialed(target) => route_provider
                .open_route(target, file_generation)
                .await
                .map(|route| {
                    let (url, lease) = route.into_parts();
                    (url.into_string(), Some(lease), None)
                })
                .map_err(|error| error.reason()),
        }
    };
    tokio::pin!(validation);

    loop {
        if *file_generation_rx.borrow_and_update() > file_generation {
            return LoadValidationOutcome::Superseded;
        }
        tokio::select! {
            changed = file_generation_rx.changed() => {
                if changed.is_err() {
                    return LoadValidationOutcome::Superseded;
                }
            }
            result = &mut validation => {
                // An admission can race the validation future becoming ready. Re-read the
                // watch value at the commit boundary so unbiased select fairness cannot revive
                // a superseded URL.
                if *file_generation_rx.borrow_and_update() > file_generation {
                    return LoadValidationOutcome::Superseded;
                }
                return match result {
                    Ok((url, route_lease, resolved_from_watch)) => {
                        LoadValidationOutcome::Validated {
                            url,
                            route_lease,
                            resolved_from_watch,
                        }
                    }
                    Err(reason) => LoadValidationOutcome::Rejected(reason.to_owned()),
                };
            }
        }
    }
}

fn note_resolved_watch_playback_error(state: &mut DispatchState, generation: Option<u64>) {
    let Some(generation) = generation else {
        return;
    };
    if let Some((watch_url, resolved_url)) = state.resolved_watch_urls.remove(&generation) {
        state
            .stream_resolver
            .report_playback_failure(&watch_url, &resolved_url);
    }
}

fn clear_resolved_watch_entry(state: &mut DispatchState, generation: Option<u64>) {
    if let Some(generation) = generation {
        state.resolved_watch_urls.remove(&generation);
    }
}

fn install_resume_state(
    state: &mut DispatchState,
    file_generation: u64,
    request: super::recovery::LoadWithResume,
) {
    state.last_confirmed_time = request.position_secs;
    state.resume.install(file_generation, request);
}

fn tracked_stream_for_load(
    resolved_from_watch: Option<(String, String)>,
    url: &str,
) -> Option<(String, String)> {
    resolved_from_watch.or_else(|| {
        url.starts_with("https://")
            .then(|| (String::new(), url.to_owned()))
    })
}

async fn dispatch_validated_load(
    conn: &Stream,
    state: &mut DispatchState,
    request_id: &mut u64,
    load: ValidatedLoad,
) -> io::Result<()> {
    if let Some(lease) = load.route_lease {
        let installed = state
            .route_revocations
            .install(load.file_generation, lease.revocation_handle());
        if !installed {
            record_resume_outcome(
                load.resume.owned_request(),
                super::diagnostics::SourceRecoveryOutcome::Superseded,
            );
            return Ok(());
        }
        state
            .playback_route_leases
            .insert(load.file_generation, lease);
    }
    if load
        .resume
        .request()
        .is_some_and(super::recovery::LoadWithResume::forces_ram_only)
        && let Some(cache) = state.cache.as_mut()
    {
        cache.force_next_media_ram_only();
    }
    if state.media_source_contexts.len() >= ENTRY_GENERATION_CAPACITY {
        let oldest = state
            .media_source_contexts
            .keys()
            .filter(|generation| **generation != load.file_generation)
            .min()
            .copied();
        if let Some(oldest) = oldest {
            state.media_source_contexts.remove(&oldest);
        }
    }
    state
        .media_source_contexts
        .insert(load.file_generation, load.source_context);
    // Also track direct HTTPS stream URLs (such as prefetched CDN URLs) with an empty watch URL
    // so mid-track failures still evict any matching entry from the global InnerTube stream cache.
    if let Some(pair) = tracked_stream_for_load(load.resolved_from_watch, &load.url) {
        if state.resolved_watch_urls.len() >= ENTRY_GENERATION_CAPACITY {
            let oldest = state
                .resolved_watch_urls
                .keys()
                .filter(|generation| **generation != load.file_generation)
                .min()
                .copied();
            if let Some(oldest) = oldest {
                state.resolved_watch_urls.remove(&oldest);
            }
        }
        state.resolved_watch_urls.insert(load.file_generation, pair);
    }
    reset_file_state(state);
    if state.playlist_identity_mode != PlaylistIdentityMode::EntryIds
        && state.legacy_loads.len() >= LEGACY_LOAD_CAPACITY
    {
        return Err(io::Error::other(
            "legacy mpv load correlation queue saturated",
        ));
    }
    let needs_identity_query = state.playlist_identity_mode != PlaylistIdentityMode::EntryIds;
    let load_reserved =
        remember_pending_load(state, load.request_id, load.file_generation, "loadfile");
    let identity_request_id = if needs_identity_query {
        *request_id = request_id.wrapping_add(1);
        Some(*request_id)
    } else {
        None
    };
    let identity_reserved = identity_request_id.is_none_or(|identity_request_id| {
        remember_pending_load(
            state,
            identity_request_id,
            load.file_generation,
            "loadfile identity",
        )
    });
    if !load_reserved || !identity_reserved {
        state.pending.remove(&load.request_id);
        if let Some(identity_request_id) = identity_request_id {
            state.pending.remove(&identity_request_id);
        }
        return Err(io::Error::other(
            "mpv load identity correlation queue saturated",
        ));
    }
    if load.resume.is_some() {
        *request_id = request_id.wrapping_add(1);
        let pause_request_id = *request_id;
        remember_pending_command(state, pause_request_id, "recovery pre-load pause");
        write_json(
            conn,
            &proto::cmd_set_property("pause", &serde_json::Value::Bool(true), pause_request_id),
        )
        .await?;
    }
    state.issued_file_generation = load.file_generation;
    write_json(
        conn,
        &proto::cmd_loadfile(&load.url, "replace", load.request_id),
    )
    .await?;
    if let Some(request) = load.resume.into_request() {
        install_resume_state(state, load.file_generation, request);
    }
    state.legacy_latest_playlist_filename = None;
    state.legacy_loads.push_back(LegacyLoad {
        generation: load.file_generation,
        url: load.url,
        replied: false,
    });

    // mpv 0.33+ exposes stable IDs. Legacy mpv 0.32 exposes only the selected filename, so its
    // ordered snapshot remains the barrier that distinguishes a direct rapid replacement from
    // a redirect child. Once stable event IDs are proven, the redundant query is omitted.
    if let Some(identity_request_id) = identity_request_id {
        write_json(
            conn,
            &proto::cmd_get_property("playlist", identity_request_id),
        )
        .await?;
    }
    Ok(())
}

fn install_rejected_load_stop_boundary(state: &mut DispatchState, file_generation: u64) {
    reset_file_state(state);
    state.issued_file_generation = file_generation;
    state.admitted_file_generation = state.admitted_file_generation.max(file_generation);
    // The old physical file may emit a final stop event, but no later uncorrelated property may
    // be presented as the rejected owner's media while the internal Stop is in flight.
    state.active_file_generation = None;
}

async fn dispatch_rejected_load_stop(
    conn: &Stream,
    emit: &EventSink,
    state: &mut DispatchState,
    request_id: &mut u64,
    file_generation: u64,
) -> io::Result<()> {
    install_rejected_load_stop_boundary(state, file_generation);
    dispatch_command(
        conn,
        emit,
        state,
        request_id,
        PlayerCmd::Stop,
        Some("rejected-load stop"),
    )
    .await
}
