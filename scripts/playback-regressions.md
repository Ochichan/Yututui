# Playback regression coverage

Run `python3 scripts/check-playback-regressions.py` from a checkout on macOS. It runs the named Rust library tests and fails if an expected test is missing, skipped or fails. It also runs the App boundary checks. Some process and terminal fixtures are platform-specific.

The two tables cover the 15 playback rules and the 34 non-merge fix commits in the November 14 to December 14, 2026 audit ending at `69319abd`. A rule links to a concrete scenario. A passing scenario only establishes the behavior it exercises. In particular, command admission cannot establish audible output. The Unix and Windows idle daemon checks run separately.

## Playback rules

| ID | Trigger and expected result | Rust tests or external check |
| --- | --- | --- |
| PB-01 | An admitted request has one outcome. Retry the same request after a timeout and check the owner mutates once. This covers IPC deduplication only. | `remote::server::session_socket_tests::timed_out_session_retry_reuses_late_completion_without_duplicate_owner_mutation` |
| PB-02 | Replace a track while a seek is pending. The old seek must not affect the replacement. | `daemon::parity_tests::listening::loading_a_new_track_replaces_a_stale_pending_seek_in_both_owners`<br>`player::recovery::tests::stale_ticket_mutators_cannot_finish_or_cancel_the_new_active_episode` |
| PB-03 | Stop, then lose the transport. Neither owner reloads the selected track. | `daemon::parity_tests::stopped_current_item_is_not_resurrected_by_late_transport_loss_in_either_owner` |
| PB-04 | Deliver both EOF indications or a late outgoing EOF during overlap. Advance at most once. | `player::ipc::tests::keep_open_eof_property_also_advances_modern_entry_id_playback_once`<br>`daemon::parity_tests::crossfade::time_pos_overlap_fires_once_and_late_outgoing_eof_is_stale` |
| PB-05 | PositionClock owns the playhead. Progress preserves its epoch and each discontinuity advances it once. Also run scripts/check-app-boundaries.sh. | `clock::tests::progress_moves_the_playhead_without_bumping`<br>`clock::tests::every_discontinuity_bumps_exactly_once` |
| PB-06 | Admit a seek, wrap an active loop or skip a sponsor segment. Check the new position epoch. A successful sponsor skip marks the snapshot for publication. Delivery to the media backend is untested. | `daemon::parity_tests::accepted_seek_uses_fast_precision_and_one_epoch_in_both_owners`<br>`daemon::parity_tests::ab_loop::ab_loop_auto_wrap_bumps_position_epoch_in_both_owners`<br>`daemon::observer_plan::tests::progress_turn_marks_media_changed_only_when_sponsorblock_seek_succeeds` |
| PB-07 | Lose a loaded transport or recover a paused stream. Restore the retained loop, pause and position. | `app::tests::ab_loop::ab_loop_markers_win_over_chapter_ticks_and_reapply_on_transport_recovery`<br>`daemon::engine::ab_loop::tests::transport_recovery_reapplies_stored_ab_loop_and_keeps_owner_state`<br>`daemon::parity_tests::midtrack_source_recovery_trace_and_epoch_match_in_both_owners`<br>`daemon::parity_tests::loaded_transport_loss_has_the_same_restore_trace_and_projection_in_both_owners` |
| PB-08 | Set A alone or both bounds, then skip, select another track or remove the current track. Both owners clear both mpv bounds before loading. | `daemon::parity_tests::track_boundaries::ordinary_track_changes_clear_both_loop_bounds_before_loading_in_both_owners` |
| PB-09 | Reject a transport command. No optimistic position or outgoing queue effects survive. | `daemon::engine::delivery_tests::rejected_transport_commands_do_not_commit_optimistic_state`<br>`daemon::engine::delivery_tests::rejected_next_restores_queue_and_does_not_record_outgoing_side_effects`<br>`app::tests::mouse_player::rejected_seekbar_release_clears_preview_without_false_position` |
| PB-10 | Keep failing to load or withhold the resume position. Recovery must terminate within its budget. | `app::tests::playback_auto_advance::failed_load_retries_stop_at_the_skip_breaker`<br>`player::ipc::tests::seek_dispatch::paused_recovery_exact_holds_under_target_position_until_bounded_failure` |
| PB-11 | A timed-out mpv probe yields no decided verdict. A changed executable stamp invalidates disk entries. The in-memory retry path needs a separate test. | `player::guardian::protocol::probe_output_tests::a_timeout_has_no_success_bit_to_cache`<br>`player::mpv_probe_cache::tests::flag_and_lifeline_round_trip_and_invalidate_on_stamp_change` |
| PB-12 | Start an idle daemon without resume. It must own no mpv child before playback. Unix checks the isolated mpv log before and after resume. Windows checks processes. | Native daemon smoke |
| PB-13 | Replay the same shared transport commands and typed local destinations in the App and daemon. Check state and epochs. | `daemon::parity_tests::shared_transport_commands_pin_position_epoch_cadence`<br>`daemon::parity_tests::local_destination::both_owners_preserve_typed_local_file_with_colon_in_relative_path` |
| PB-14 | Submit stale queue edits. Neither owner changes the queue or starts playback. | `daemon::parity_tests::revision_checked_queue_remove_is_stale_safe_and_owner_parity_holds`<br>`daemon::parity_tests::revision_checked_queue_play_rejects_stale_without_owner_mutation` |
| PB-15 | Reject a failed subscription and ignore obsolete artwork. Deck must track its current owner. Delayed seek landing is checked separately from actual audio output. | `deck::tests::rejected_initial_subscribe_reconnects_without_reporting_online`<br>`deck::tests::stale_artwork_worker_cannot_overwrite_newer_generation_under_mutex`<br>`deck::tests::delayed_standalone_seek_landing_retries_status_until_landed` |

## Fix history

Each row records the part of the fix relevant to the audit. Rule IDs refer to the tests above. The last column lists additional Rust checks. A dash means there is no additional test in this runner. Build checks, manual checks, dependency audits and gaps are identified separately. Unless a row says otherwise, historical failures have not been rerun against the parent commit.

| Commit | Rule or area | Scenario or remaining work | Additional tests |
| --- | --- | --- | --- |
| e1e52658 | PB-15 | Delayed seek landing and a stale artwork writer. | - |
| f1581a6a | PB-15 | Initial subscription rejected. Also check input release and drawer state. | `deck::tests::key_release_invisible_drawer_short_toast_and_cursor_preservation` |
| 48775d4f | PB-15 | Rapid skips deliver the newest image. Hit testing and owner discovery are separate concerns. | `deck::tests::artwork_latest_wins_slot_delivers_final_image_under_rapid_skips` |
| 8a591465 | Build | Windows terminal errno lint. Run Windows Clippy. | - |
| f0148258 | Terminal | Detect a nested Masil owner with no pane. | `terminal_runtime::runner::terminal_events::owner_probe::tests::masil_socket_is_classified_as_masil_layer_and_stays_fail_closed_without_pane` |
| bc881309 | Startup | Short-circuit known art support and retain combining marks in title runs. Partial coverage of the multi-fix commit. | `terminal_runtime::art::tests::non_hinted_probe_keeps_250ms_budget_and_short_circuits_known_halfblocks`<br>`ui::anim::tests::render_title_line_stops_width_at_overflow_and_preserves_combining_marks` |
| aadfe4c4 | PB-11 | Check timeout decoding. The caller can still cache a temporary failure in memory. | - |
| 49a63165 | PB-12 | Eager mpv startup broke the idle daemon contract. Run scripts/unix-daemon-smoke.sh on Linux or macOS and scripts/windows-daemon-smoke.ps1 on Windows. | - |
| 823cab94 | PB-10 | Failed visitor fetch shares a cooldown and prefetch failures keep their resolved URL classification. | `innertube::tests::visitor_cache_shares_failure_backoff_until_expiry`<br>`player::ipc::tests::route_lifecycle::prefetched_cdn_url_failure_reports_resolved_url_without_watch_url` |
| dc747c78 | PB-10 | Legacy reasonless end followed by idle reports a load failure. Other startup races need separate fixtures. | `player::ipc::tests::route_lifecycle::legacy_reasonless_end_followed_by_idle_reports_resolved_watch_failure` |
| e1cdd9ee | PB-13 | Typed local paths and YouTube prefetch targets agree across owners. Live startup latency needs an external benchmark. | `daemon::parity_tests::local_destination::both_owners_agree_on_next_track_prefetch_target_for_youtube_queue` |
| 7b867d82 | Dependency | Vendored serde_json update. Check the vendored dependency separately. | - |
| 205f27cd | Dependency | serde_json advisory. Run cargo-deny. | - |
| 58b30eb6 | Lifecycle | Broken guardian readiness must still reap the child. The wider review also covered startup and UI. | `player::guardian::tests::broken_ready_response_still_terminates_and_reaps_spawned_mpv` |
| f5445d77 | Build | Platform-specific test helpers need Linux and Windows Clippy. | - |
| fc96ef23 | Dependency | Sync cryptography dependency update. Run cargo-deny and sync compatibility tests. | - |
| 3719222e | Desktop | Missing A-B fields broke desktop compilation. Run the desktop build and snapshot literal checker. A value test must also reject an incorrect empty field. | - |
| 37f2d637 | Dependency | Cookie advisory. Run cargo-deny. | - |
| 4401acf1 | UI | Command palette footer and shortcut. The A-B row layout still needs a separate check. | `app::tests::command_palette::footer_shows_command_palette_hint_and_ctrl_k_opens_and_esc_closes` |
| 4980a0a5 | UI | Commit palette edits with Settings open. Also exercise the radio animation switch. | `app::tests::command_palette::palette_commits_update_open_settings_draft`<br>`app::tests::command_palette::radio_palette_animation_writes_radio_master_not_music_master` |
| 244b8607 | PB-06, PB-07 | Loop wrap advances the epoch. Recovery restores both bounds above chapter ticks. | - |
| 131c1788 | PB-07 | Daemon transport recovery must retain the A-B range. | - |
| 12a1ed78 | UI | Segments for the current track invalidate the seekbar. A stale result must leave it untouched. | `app::tests::sponsorblock::segment_arrival_invalidates_the_seekbar_only_for_the_loaded_track` |
| 1d165d19 | UI | SponsorBlock ticks must leave the centered timestamp legible during scrubbing. | `app::tests::tui_polish::seekbar_scrub_preview_shows_delta_chapter_and_sponsorblock_spans` |
| c948b6f1 | PB-11 | Executable changes invalidate cached probes. Read-only and cross-process races need separate checks. | - |
| 60a0b42f | PB-11 | Distinguish process exit from timeout before persisting a verdict. | - |
| e2b84632 | Runtime | A clamped lyric deadline must not immediately rearm. Input flood coverage is separate. | `app::lyrics_control::tests::lyrics_deadline_never_rearms_immediately_on_float_rounding_or_duration_clamp` |
| 61aa7613 | Desktop | Same queue revision with new title, artist or duration. The previous JavaScript renderer failed all three cases and the fix passed them in an isolated Node replay. | - |
| f3f92cff | Dependency | URL advisory. Run cargo-deny. | - |
| 58aa34f9 | UI | Grapheme width and listening conflict lookup. Needs a dedicated Unicode width fixture. | - |
| d883756d | UI | Queue selection style must leave action slots untouched. Needs a rendered-row fixture. | - |
| cbfd8710 | PB-06 | A successful SponsorBlock skip during a progress turn marks the media state as changed. | - |
| 09db2e29 | Runtime | Park join polling during an active sync. The idle deadline test alone does not prove this case. | - |
| bb720664 | PB-06 | File-scoped progress skips full projection and keeps the heartbeat. | `daemon::observer_plan::tests::progress_events_skip_owner_projections_but_keep_scrobble_heartbeat` |
