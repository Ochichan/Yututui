use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
use std::sync::{Mutex, OnceLock};

use base64::Engine;

use super::transaction::{CommitPoint, TargetFile};
use super::*;

mod external_observations;
mod playlists;

fn track(id: &str) -> PortableTrack {
    PortableTrack {
        key: PortableTrackKey::Catalog {
            provider: "youtube".to_owned(),
            exact_catalog_id: id.to_owned(),
        },
        title: format!("title-{id}"),
        artist: "artist".to_owned(),
        album: None,
        duration_secs: Some(180),
        isrc: None,
    }
}

fn open_subsonic_track(id: &str) -> PortableTrack {
    PortableTrack {
        key: PortableTrackKey::OpenSubsonic {
            backend_id: "backend-a".to_owned(),
            account_scope_id: "account-a".to_owned(),
            item_id: id.to_owned(),
        },
        title: format!("server-{id}"),
        artist: "artist".to_owned(),
        album: None,
        duration_secs: Some(180),
        isrc: None,
    }
}

fn public_identity(seed: u8) -> DevicePublicIdentity {
    static AGE_RECIPIENTS: OnceLock<Mutex<Vec<(u8, String)>>> = OnceLock::new();
    let recipients = AGE_RECIPIENTS.get_or_init(|| Mutex::new(Vec::new()));
    let mut recipients = recipients.lock().unwrap();
    let age_recipient = recipients
        .iter()
        .find(|(existing_seed, _)| *existing_seed == seed)
        .map(|(_, recipient)| recipient.clone())
        .unwrap_or_else(|| {
            let recipient = crate::age_compat::generate_x25519_identity()
                .to_public()
                .to_string();
            recipients.push((seed, recipient.clone()));
            recipient
        });
    let signing_key = ed25519_dalek::SigningKey::from_bytes(&[seed; 32]);
    assert!(!signing_key.verifying_key().is_weak());
    DevicePublicIdentity {
        age_recipient,
        ed25519_verifying_key: base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(signing_key.verifying_key().as_bytes()),
    }
}

fn membership_operation(
    author: &str,
    sequence: u64,
    operation_id: &str,
    operation: Operation,
) -> OperationEnvelope {
    OperationEnvelope {
        operation_id: operation_id.to_owned(),
        stamp: CausalStamp {
            dot: Dot {
                device_id: DeviceId::new(author).unwrap(),
                sequence,
            },
            observed: VersionVector::default(),
            recorded_at_unix: 0,
        },
        origin: OperationOrigin::Local,
        operation,
    }
}

pub(super) fn state_with_keyed_devices(device_ids: &[&str]) -> PersonalStateV2 {
    let mut state = PersonalStateV2::empty("device-test".to_owned()).unwrap();
    for (index, device_id) in device_ids.iter().enumerate() {
        let device_id = DeviceId::new(*device_id).unwrap();
        let dot = Dot {
            device_id: DeviceId::new("membership").unwrap(),
            sequence: index as u64 + 1,
        };
        state.operations.push(OperationEnvelope {
            operation_id: format!("add-device-{}", device_id.as_str()),
            stamp: CausalStamp {
                dot: dot.clone(),
                observed: VersionVector::default(),
                recorded_at_unix: 0,
            },
            origin: OperationOrigin::Local,
            operation: Operation::AddDevice {
                device: DeviceRecord {
                    device_id,
                    name: format!("Device {}", index + 1),
                    revoked: false,
                    public_identity: Some(public_identity(index as u8 + 1)),
                },
            },
        });
        state.version_vector.observe(&dot);
    }
    refresh_device_registry(&mut state).unwrap();
    state.normalize().unwrap();
    state
}

#[test]
fn portable_open_subsonic_identity_rejects_oversized_multibyte_ids() {
    let key = PortableTrackKey::OpenSubsonic {
        backend_id: "界".repeat(200),
        account_scope_id: "account".to_owned(),
        item_id: "song".to_owned(),
    };

    assert!(matches!(
        key.validate(),
        Err(PersonalStateError::InvalidOperation(
            "invalid OpenSubsonic backend identity"
        ))
    ));
}

#[test]
fn validation_rejects_private_claims_and_deserialized_identifier_bypasses() {
    let mut state = PersonalStateV2::empty("dataset".to_owned()).unwrap();
    state.metadata.filesystem_paths_included = true;
    assert!(state.validate().is_err());

    let mut state = PersonalStateV2::empty("dataset".to_owned()).unwrap();
    let invalid_device = DeviceId("x".repeat(513));
    state.version_vector.0.insert(invalid_device.clone(), 1);
    state.operations.push(OperationEnvelope {
        operation_id: "invalid-device".to_owned(),
        stamp: CausalStamp {
            dot: Dot {
                device_id: invalid_device,
                sequence: 1,
            },
            observed: VersionVector::default(),
            recorded_at_unix: 0,
        },
        origin: OperationOrigin::Local,
        operation: Operation::SetRating {
            track: track("same"),
            rating: Rating::Liked,
        },
    });
    assert!(state.validate().is_err());
}

#[test]
fn conflicting_device_public_identities_are_a_hard_error() {
    let device_id = DeviceId::new("device").unwrap();
    let add = |author: &str, seed: u8| {
        membership_operation(
            author,
            1,
            author,
            Operation::AddDevice {
                device: DeviceRecord {
                    device_id: device_id.clone(),
                    name: "Device".to_owned(),
                    revoked: false,
                    public_identity: Some(public_identity(seed)),
                },
            },
        )
    };
    assert_eq!(
        derive_device_registry(&[add("author-a", 1), add("author-b", 2)]),
        Err(PersonalStateError::ConflictingDeviceIdentity)
    );
}

#[test]
fn device_public_identity_and_add_device_shape_are_validated() {
    let mut invalid_identity = public_identity(1);
    invalid_identity.age_recipient = "age1short".to_owned();
    let device = DeviceRecord {
        device_id: DeviceId::new("device").unwrap(),
        name: "Device".to_owned(),
        revoked: false,
        public_identity: Some(invalid_identity),
    };
    assert!(
        derive_device_registry(&[membership_operation(
            "author",
            1,
            "invalid-key",
            Operation::AddDevice { device },
        )])
        .is_err()
    );

    let revoked_device = DeviceRecord {
        device_id: DeviceId::new("revoked").unwrap(),
        name: "Revoked".to_owned(),
        revoked: true,
        public_identity: Some(public_identity(2)),
    };
    assert!(
        derive_device_registry(&[membership_operation(
            "author",
            1,
            "invalid-add",
            Operation::AddDevice {
                device: revoked_device,
            },
        )])
        .is_err()
    );
}

#[test]
fn device_public_identity_rejects_bad_age_checksum_and_weak_ed25519_key() {
    let mut bad_checksum = public_identity(3);
    let final_character = bad_checksum.age_recipient.pop().unwrap();
    bad_checksum
        .age_recipient
        .push(if final_character == 'q' { 'p' } else { 'q' });
    let invalid_age = DeviceRecord {
        device_id: DeviceId::new("invalid-age").unwrap(),
        name: "Invalid age".to_owned(),
        revoked: false,
        public_identity: Some(bad_checksum),
    };
    assert!(
        derive_device_registry(&[membership_operation(
            "author",
            1,
            "bad-age-checksum",
            Operation::AddDevice {
                device: invalid_age,
            },
        )])
        .is_err()
    );

    let mut weak_key = public_identity(4);
    let mut identity_point = [0_u8; 32];
    identity_point[0] = 1;
    weak_key.ed25519_verifying_key =
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(identity_point);
    let invalid_key = DeviceRecord {
        device_id: DeviceId::new("invalid-key").unwrap(),
        name: "Invalid key".to_owned(),
        revoked: false,
        public_identity: Some(weak_key),
    };
    assert!(
        derive_device_registry(&[membership_operation(
            "author",
            1,
            "weak-ed25519-key",
            Operation::AddDevice {
                device: invalid_key,
            },
        )])
        .is_err()
    );
}

#[test]
fn external_operation_identifier_conflicts_fail_closed() {
    let device = DeviceId::new("device-a").unwrap();
    let state = state_with_keyed_devices(&[device.as_str()]);
    let first = append_external_operation_as(
        &state,
        &device,
        "open-subsonic-observation-1".to_owned(),
        OperationOrigin::OpenSubsonic {
            backend_id: "backend-a".to_owned(),
        },
        Operation::SetRating {
            track: open_subsonic_track("server-track"),
            rating: Rating::Liked,
        },
        100,
    )
    .unwrap();

    assert_eq!(
        append_external_operation_as(
            &first,
            &device,
            "open-subsonic-observation-1".to_owned(),
            OperationOrigin::OpenSubsonic {
                backend_id: "backend-a".to_owned(),
            },
            Operation::SetRating {
                track: open_subsonic_track("server-track"),
                rating: Rating::Disliked,
            },
            100,
        ),
        Err(PersonalStateError::ConflictingOperationId)
    );
    assert!(
        append_external_operation_as(
            &first,
            &device,
            "local-is-not-external".to_owned(),
            OperationOrigin::Local,
            Operation::SetRating {
                track: open_subsonic_track("server-track"),
                rating: Rating::Neutral,
            },
            100,
        )
        .is_err()
    );
}

#[test]
fn local_device_binding_rejects_missing_revoked_unkeyed_and_ambiguous_states() {
    let empty_library = crate::library::Library::default();
    let empty_playlists = crate::playlists::Playlists::default();
    let empty_signals = crate::signals::Signals::default();
    let empty_station = crate::station::StationStore::default();
    let keyed = state_with_keyed_devices(&["device-a"]);
    assert!(
        reconcile_runtime_as(
            &keyed,
            &DeviceId::new("missing").unwrap(),
            &empty_library,
            &empty_playlists,
            &empty_signals,
            &empty_station,
        )
        .is_err()
    );

    let revoked = append_operation_as(
        &keyed,
        &DeviceId::new("device-a").unwrap(),
        Operation::RevokeDevice {
            device_id: DeviceId::new("device-a").unwrap(),
        },
        1,
    )
    .unwrap();
    assert!(
        reconcile_runtime_as(
            &revoked,
            &DeviceId::new("device-a").unwrap(),
            &empty_library,
            &empty_playlists,
            &empty_signals,
            &empty_station,
        )
        .is_err()
    );

    let unkeyed = legacy_state(
        &empty_library,
        &empty_playlists,
        &empty_signals,
        &empty_station,
    )
    .unwrap();
    let unkeyed_id = unkeyed.device_registry.keys().next().unwrap();
    assert!(
        reconcile_runtime_as(
            &unkeyed,
            unkeyed_id,
            &empty_library,
            &empty_playlists,
            &empty_signals,
            &empty_station,
        )
        .is_err()
    );

    let ambiguous = state_with_keyed_devices(&["device-a", "device-b"]);
    assert!(
        reconcile_runtime(
            &ambiguous,
            &empty_library,
            &empty_playlists,
            &empty_signals,
            &empty_station,
        )
        .is_err()
    );
}

#[test]
fn rating_reconciliation_retains_metadata_and_affinity_across_projection_round_trips() {
    let song = crate::api::Song::remote("track", "Track", "Artist", "3:00");
    let artist_key = crate::signals::normalize_artist(&song.artist);
    let empty_library = crate::library::Library::default();
    let empty_playlists = crate::playlists::Playlists::default();
    let empty_signals = crate::signals::Signals::default();
    let empty_station = crate::station::StationStore::default();
    let baseline = legacy_state(
        &empty_library,
        &empty_playlists,
        &empty_signals,
        &empty_station,
    )
    .unwrap();

    let mut library = empty_library;
    let mut signals = empty_signals;
    crate::rating::set(&mut library, &mut signals, &song, Rating::Liked, 1);
    let liked = reconcile_runtime(
        &baseline,
        &library,
        &empty_playlists,
        &signals,
        &empty_station,
    )
    .unwrap();
    let liked = PersonalStateCommit::prepare(liked).unwrap();
    let (mut library, playlists, mut signals, station) = liked.runtime_stores();
    assert_eq!(signals.artist_weight(&artist_key), 0.30);

    crate::rating::set(&mut library, &mut signals, &song, Rating::Disliked, 2);
    assert_eq!(signals.artist_weight(&artist_key), -0.60);
    let disliked =
        reconcile_runtime(liked.state(), &library, &playlists, &signals, &station).unwrap();
    let disliked = PersonalStateCommit::prepare(disliked).unwrap();
    let (mut library, playlists, mut signals, station) = disliked.runtime_stores();
    assert_eq!(signals.artist_weight(&artist_key), -0.60);
    assert!(signals.is_disliked(&song.video_id));

    crate::rating::set(&mut library, &mut signals, &song, Rating::Neutral, 3);
    let neutral =
        reconcile_runtime(disliked.state(), &library, &playlists, &signals, &station).unwrap();
    let neutral = PersonalStateCommit::prepare(neutral).unwrap();
    let (mut library, playlists, mut signals, station) = neutral.runtime_stores();
    assert!(signals.artist_weight(&artist_key).abs() < f32::EPSILON);
    assert!(!signals.is_disliked(&song.video_id));

    crate::rating::set(&mut library, &mut signals, &song, Rating::Disliked, 4);
    let disliked_after_neutral =
        reconcile_runtime(neutral.state(), &library, &playlists, &signals, &station).unwrap();
    let disliked_after_neutral = PersonalStateCommit::prepare(disliked_after_neutral).unwrap();
    let (_, _, signals, _) = disliked_after_neutral.runtime_stores();
    assert_eq!(signals.artist_weight(&artist_key), -0.60);
    assert!(signals.is_disliked(&song.video_id));
}

#[test]
fn foreign_import_is_deletion_free_and_repeated_import_is_a_noop() {
    let mut local_library = crate::library::Library::default();
    local_library.toggle_favorite(&crate::api::Song::remote(
        "local".to_owned(),
        "Local".to_owned(),
        "Artist".to_owned(),
        "3:00".to_owned(),
    ));
    let local = legacy_state(
        &local_library,
        &crate::playlists::Playlists::default(),
        &crate::signals::Signals::default(),
        &crate::station::StationStore::default(),
    )
    .unwrap();

    let mut imported_library = crate::library::Library::default();
    imported_library.toggle_favorite(&crate::api::Song::remote(
        "remote".to_owned(),
        "Remote".to_owned(),
        "Artist".to_owned(),
        "3:00".to_owned(),
    ));
    let mut imported = legacy_state(
        &imported_library,
        &crate::playlists::Playlists::default(),
        &crate::signals::Signals::default(),
        &crate::station::StationStore::default(),
    )
    .unwrap();
    imported.dataset_id = "foreign-dataset".to_owned();

    let first = plan_import(&local, &imported, None).unwrap();
    assert!(first.summary.changed);
    let ids = project(&first.candidate)
        .unwrap()
        .legacy
        .favorites
        .into_iter()
        .filter_map(|track| match track.key {
            PortableTrackKey::Catalog {
                exact_catalog_id, ..
            } => Some(exact_catalog_id),
            _ => None,
        })
        .collect::<HashSet<_>>();
    assert_eq!(
        ids,
        HashSet::from(["local".to_owned(), "remote".to_owned()])
    );

    let second = plan_import(&first.candidate, &imported, None).unwrap();
    assert!(!second.summary.changed);
    assert_eq!(second.candidate.operations, first.candidate.operations);
}

#[test]
fn join_import_keeps_authenticated_causality_and_adds_one_owned_baseline() {
    let existing_device = DeviceId::new("existing-device").unwrap();
    let joining_device = DeviceId::new("joining-device").unwrap();
    let remote = state_with_keyed_devices(&[existing_device.as_str(), joining_device.as_str()]);
    let remote = append_operation_as(
        &remote,
        &existing_device,
        Operation::SetRating {
            track: track("remote"),
            rating: Rating::Liked,
        },
        10,
    )
    .unwrap();

    let mut local_library = crate::library::Library::default();
    local_library.toggle_favorite(&crate::api::Song::remote(
        "local".to_owned(),
        "Local".to_owned(),
        "Artist".to_owned(),
        "3:00".to_owned(),
    ));
    let local = legacy_state(
        &local_library,
        &crate::playlists::Playlists::default(),
        &crate::signals::Signals::default(),
        &crate::station::StationStore::default(),
    )
    .unwrap();
    let local_operation_ids = local
        .operations
        .iter()
        .map(|operation| operation.operation_id.clone())
        .collect::<HashSet<_>>();

    let plan = plan_join_import(&remote, &local, &joining_device).unwrap();
    assert!(plan.summary.changed);
    assert_eq!(plan.summary.operations_added, 1);
    assert_eq!(plan.candidate.operations.len(), remote.operations.len() + 1);
    assert!(remote.operations.iter().all(|operation| {
        plan.candidate
            .operations
            .iter()
            .any(|candidate| candidate == operation)
    }));
    assert!(
        plan.candidate
            .operations
            .iter()
            .filter(|operation| {
                !remote
                    .operations
                    .iter()
                    .any(|remote| remote.operation_id == operation.operation_id)
            })
            .all(|operation| {
                operation.stamp.dot.device_id == joining_device
                    && operation.origin == OperationOrigin::Imported
                    && matches!(operation.operation, Operation::LegacyBaseline { .. })
                    && !local_operation_ids.contains(&operation.operation_id)
            })
    );
    let favorite_ids = project(&plan.candidate)
        .unwrap()
        .legacy
        .favorites
        .into_iter()
        .filter_map(|track| match track.key {
            PortableTrackKey::Catalog {
                exact_catalog_id, ..
            } => Some(exact_catalog_id),
            _ => None,
        })
        .collect::<HashSet<_>>();
    assert_eq!(
        favorite_ids,
        HashSet::from(["remote".to_owned(), "local".to_owned()])
    );

    let repeated = plan_join_import(&plan.candidate, &local, &joining_device).unwrap();
    assert!(!repeated.summary.changed);
    assert_eq!(repeated.candidate, plan.candidate);
}

#[test]
fn duplicate_playlist_entries_survive_and_cycles_are_repaired_deterministically() {
    let device = DeviceId::new("device").unwrap();
    let playlist_id = PlaylistId::new("playlist").unwrap();
    let first = PlaylistEntryId::new("first").unwrap();
    let second = PlaylistEntryId::new("second").unwrap();
    let operations = vec![
        Operation::UpsertPlaylist {
            playlist_id: playlist_id.clone(),
            name: "Duplicates".to_owned(),
        },
        Operation::UpsertPlaylistEntry {
            playlist_id: playlist_id.clone(),
            entry_id: first.clone(),
            track: track("same"),
            after_entry_id: Some(second.clone()),
        },
        Operation::UpsertPlaylistEntry {
            playlist_id,
            entry_id: second,
            track: track("same"),
            after_entry_id: Some(first),
        },
    ];
    let mut state = PersonalStateV2::empty("playlist-dataset".to_owned()).unwrap();
    let mut observed = VersionVector::default();
    for (index, operation) in operations.into_iter().enumerate() {
        let dot = Dot {
            device_id: device.clone(),
            sequence: index as u64 + 1,
        };
        state.operations.push(OperationEnvelope {
            operation_id: format!("playlist-op-{}", index + 1),
            stamp: CausalStamp {
                dot: dot.clone(),
                observed: observed.clone(),
                recorded_at_unix: 10,
            },
            origin: OperationOrigin::Local,
            operation,
        });
        observed.observe(&dot);
        state.version_vector.observe(&dot);
    }
    state.normalize().unwrap();

    let projection = project(&state).unwrap();
    assert_eq!(projection.repaired_playlist_cycles, 1);
    assert_eq!(projection.legacy.playlists.len(), 1);
    assert_eq!(projection.legacy.playlists[0].entries.len(), 2);
    assert_eq!(
        projection.legacy.playlists[0].entries[0].entry_id.as_str(),
        "first",
        "the lowest causal edge is moved to the root"
    );
}

#[test]
fn crash_recovery_returns_only_the_old_or_complete_new_snapshot() {
    for point in [
        CommitPoint::Staged,
        CommitPoint::Manifest,
        CommitPoint::Committed,
        CommitPoint::Installed(TargetFile::Ledger),
        CommitPoint::Installed(TargetFile::Library),
        CommitPoint::Installed(TargetFile::Signals),
        CommitPoint::Installed(TargetFile::Playlists),
        CommitPoint::Installed(TargetFile::Station),
        CommitPoint::Completed,
    ] {
        let root = temp_root("transaction");
        let paths = PersonalStatePaths::for_data_root(root.clone());
        let old = PersonalStateCommit::prepare(
            legacy_state(
                &crate::library::Library::default(),
                &crate::playlists::Playlists::default(),
                &crate::signals::Signals::default(),
                &crate::station::StationStore::default(),
            )
            .unwrap(),
        )
        .unwrap();
        let old_state = old.commit(&paths).unwrap();

        let mut library = crate::library::Library::default();
        library.toggle_favorite(&crate::api::Song::remote(
            "new".to_owned(),
            "New".to_owned(),
            "Artist".to_owned(),
            "3:00".to_owned(),
        ));
        let candidate = reconcile_runtime(
            &old_state,
            &library,
            &crate::playlists::Playlists::default(),
            &crate::signals::Signals::default(),
            &crate::station::StationStore::default(),
        )
        .unwrap();
        let candidate = append_listening(
            &candidate,
            None,
            crate::listening::ListeningOperation::ClearPassport,
            1,
        )
        .unwrap();
        let new = PersonalStateCommit::prepare(candidate).unwrap();
        let new_revision = new.state().revision;
        assert!(new.commit_with_failure_at(&paths, point).is_err());

        recover_pending_transactions(&paths).unwrap();
        let recovered = load_ledger(&paths).unwrap().expect("recovered ledger");
        let expected_revision = if matches!(point, CommitPoint::Staged | CommitPoint::Manifest) {
            old_state.revision
        } else {
            new_revision
        };
        assert_eq!(recovered.revision, expected_revision, "at {point:?}");
        assert_eq!(
            recovered.schema_version,
            if matches!(point, CommitPoint::Staged | CommitPoint::Manifest) {
                PERSONAL_STATE_SCHEMA_VERSION
            } else {
                PERSONAL_STATE_LISTENING_SCHEMA_VERSION
            },
            "schema at {point:?}"
        );
        assert_projection_files_match(&paths, &recovered);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn divergent_commits_at_the_same_revision_are_rejected() {
    let root = temp_root("revision-collision");
    let paths = PersonalStatePaths::for_data_root(root.clone());
    let empty = PersonalStateCommit::prepare(
        legacy_state(
            &crate::library::Library::default(),
            &crate::playlists::Playlists::default(),
            &crate::signals::Signals::default(),
            &crate::station::StationStore::default(),
        )
        .unwrap(),
    )
    .unwrap()
    .commit(&paths)
    .unwrap();

    let candidate = |video_id: &str| {
        let mut library = crate::library::Library::default();
        library.toggle_favorite(&crate::api::Song::remote(
            video_id.to_owned(),
            video_id.to_owned(),
            "Artist".to_owned(),
            "3:00".to_owned(),
        ));
        let state = reconcile_runtime(
            &empty,
            &library,
            &crate::playlists::Playlists::default(),
            &crate::signals::Signals::default(),
            &crate::station::StationStore::default(),
        )
        .unwrap();
        PersonalStateCommit::prepare(state).unwrap()
    };
    let first = candidate("first");
    let conflicting = candidate("conflicting");
    assert_eq!(first.state().revision, conflicting.state().revision);

    first.commit(&paths).unwrap();
    let error = conflicting.commit(&paths).unwrap_err();
    assert!(error.to_string().contains("revision collision"));
    let installed = load_ledger(&paths).unwrap().unwrap();
    assert_eq!(installed, *first.state());
    assert_projection_files_match(&paths, &installed);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn terminal_revision_rejects_mutation_import_and_commit_preparation() {
    let base = state_with_keyed_devices(&["revision-device"]);
    let device = DeviceId::new("revision-device").unwrap();
    let changed = append_operation_as(
        &base,
        &device,
        Operation::SetRating {
            track: track("revision-exhaustion"),
            rating: Rating::Liked,
        },
        1,
    )
    .unwrap();

    let mut exhausted = base.clone();
    exhausted.revision = u64::MAX;
    assert!(matches!(
        append_operation_as(
            &exhausted,
            &device,
            Operation::SetRating {
                track: track("blocked-mutation"),
                rating: Rating::Liked,
            },
            2,
        ),
        Err(PersonalStateError::InvalidOperation(
            "personal-state revision exhausted"
        ))
    ));

    assert!(matches!(
        plan_import(&exhausted, &changed, None),
        Err(PersonalStateError::InvalidOperation(
            "personal-state revision exhausted"
        ))
    ));

    let mut changed_at_max = changed;
    changed_at_max.revision = u64::MAX;
    changed_at_max.projection_fingerprint = None;
    assert!(matches!(
        PersonalStateCommit::prepare(changed_at_max),
        Err(PersonalStateError::InvalidOperation(
            "personal-state revision exhausted"
        ))
    ));
}

fn assert_projection_files_match(paths: &PersonalStatePaths, state: &PersonalStateV2) {
    let library: crate::library::Library =
        serde_json::from_slice(&std::fs::read(&paths.library).unwrap()).unwrap();
    let playlists: crate::playlists::Playlists =
        serde_json::from_slice(&std::fs::read(&paths.playlists).unwrap()).unwrap();
    let signals: crate::signals::Signals =
        serde_json::from_slice(&std::fs::read(&paths.signals).unwrap()).unwrap();
    let station: crate::station::StationStore =
        serde_json::from_slice(&std::fs::read(&paths.station).unwrap()).unwrap();
    assert_eq!(
        runtime_fingerprint(&library, &playlists, &signals, &station).unwrap(),
        project(state).unwrap().fingerprint
    );
}

fn temp_root(label: &str) -> std::path::PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let root = std::env::temp_dir().join(format!(
        "yututui-personal-state-{label}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, AtomicOrdering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    root
}
