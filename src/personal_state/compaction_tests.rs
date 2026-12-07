use std::collections::{BTreeMap, BTreeSet};

use crate::sync::DeviceSecretMaterial;

use super::*;
use crate::personal_state::{
    CausalStamp, DevicePublicIdentity, DeviceRecord, Dot, EngagementKind, OperationOrigin,
    PortableTrack, PortableTrackKey,
};

const DAY: i64 = 24 * 60 * 60;
const NOW: i64 = 500 * DAY;

fn track(id: &str) -> PortableTrack {
    PortableTrack {
        key: PortableTrackKey::Catalog {
            provider: "youtube".to_owned(),
            exact_catalog_id: id.to_owned(),
        },
        title: id.to_owned(),
        artist: "Artist".to_owned(),
        album: None,
        duration_secs: Some(180),
        isrc: None,
    }
}

fn device_record(secret: &DeviceSecretMaterial) -> DeviceRecord {
    DeviceRecord {
        device_id: DeviceId::new(secret.device_id()).unwrap(),
        name: secret.device_id().to_owned(),
        revoked: false,
        public_identity: Some(DevicePublicIdentity {
            age_recipient: secret.public_identity().age_recipient,
            ed25519_verifying_key: secret.public_identity().ed25519_verifying_key,
        }),
    }
}

fn state_with_devices(ids: &[&str]) -> (PersonalStateV2, Vec<DeviceSecretMaterial>) {
    assert!(!ids.is_empty());
    let secrets = ids
        .iter()
        .map(|id| DeviceSecretMaterial::generate_for(*id).unwrap())
        .collect::<Vec<_>>();
    let author = DeviceId::new(secrets[0].device_id()).unwrap();
    let mut state = PersonalStateV2::empty(format!("compaction-{}", ids.join("-"))).unwrap();
    for (index, secret) in secrets.iter().enumerate() {
        let sequence = index as u64 + 1;
        let dot = Dot {
            device_id: author.clone(),
            sequence,
        };
        state.operations.push(OperationEnvelope {
            operation_id: format!("membership-{sequence}"),
            stamp: CausalStamp {
                dot: dot.clone(),
                observed: state.version_vector.clone(),
                recorded_at_unix: 0,
            },
            origin: OperationOrigin::Local,
            operation: Operation::AddDevice {
                device: device_record(secret),
            },
        });
        state.version_vector.observe(&dot);
    }
    super::super::refresh_device_registry(&mut state).unwrap();
    state.normalize().unwrap();
    (state, secrets)
}

fn push_engagement(
    state: &mut PersonalStateV2,
    author: &DeviceId,
    event_id: impl Into<String>,
    recorded_at_unix: i64,
) -> String {
    let sequence = state.version_vector.observed(author) + 1;
    let event_id = event_id.into();
    let operation_id = format!("{}:{sequence}", author.as_str());
    let dot = Dot {
        device_id: author.clone(),
        sequence,
    };
    state.operations.push(OperationEnvelope {
        operation_id: operation_id.clone(),
        stamp: CausalStamp {
            dot: dot.clone(),
            observed: state.version_vector.clone(),
            recorded_at_unix,
        },
        origin: OperationOrigin::Local,
        operation: Operation::RecordEngagement {
            event_id,
            track: track(&format!("track-{sequence}")),
            engagement: EngagementKind::Play,
            played_duration_ms: Some(90_000),
            total_duration_ms: Some(180_000),
            artist_key: "artist".to_owned(),
        },
    });
    state.version_vector.observe(&dot);
    operation_id
}

#[test]
fn only_the_lowest_active_device_can_plan_compaction() {
    let (mut state, secrets) = state_with_devices(&["device-z", "device-a"]);
    let device_z = DeviceId::new(secrets[0].device_id()).unwrap();
    let device_a = DeviceId::new(secrets[1].device_id()).unwrap();
    push_engagement(
        &mut state,
        &device_z,
        "expired",
        NOW - RAW_EVENT_RETENTION_SECS - 1,
    );
    state.normalize().unwrap();

    assert_eq!(engagement_compaction_leader(&state), Some(device_a.clone()));
    assert!(matches!(
        plan_engagement_compaction(&state, &device_z, NOW, false),
        Err(PersonalStateError::InvalidOperation(
            "only the lowest active device may compact personal state"
        ))
    ));
    let compacted = plan_engagement_compaction(&state, &device_a, NOW, false)
        .unwrap()
        .unwrap();
    let repeated = plan_engagement_compaction(&state, &device_a, NOW, false)
        .unwrap()
        .unwrap();
    assert_eq!(compacted.candidate, repeated.candidate);
    assert_eq!(compacted.pruned_engagement_operations, 1);
    assert_eq!(
        compacted
            .candidate
            .operations
            .iter()
            .filter(|operation| matches!(operation.operation, Operation::AddDevice { .. }))
            .count(),
        2
    );

    let revoked = crate::personal_state::append_operation_as(
        &state,
        &device_z,
        Operation::RevokeDevice {
            device_id: device_a,
        },
        NOW,
    )
    .unwrap();
    assert_eq!(
        engagement_compaction_leader(&revoked),
        Some(device_z.clone())
    );
    assert!(
        plan_engagement_compaction(&revoked, &device_z, NOW, false)
            .unwrap()
            .is_some()
    );
}

#[test]
fn passport_visit_compaction_preserves_clock_skew_and_known_metadata_aggregates() {
    let (mut state, secrets) = state_with_devices(&["device-a"]);
    let device = DeviceId::new(secrets[0].device_id()).unwrap();
    let rows = [
        ("Known", Some("KR"), 200, 200),
        ("Clock correction", None, 100, 300),
        ("Redundant", None, 150, 250),
        ("Latest name", None, 160, 240),
    ];
    for (name, country_code, first, last) in rows {
        state = super::super::append_listening(
            &state,
            Some(&device),
            crate::listening::ListeningOperation::RecordPassportVisit {
                visit: crate::listening::PassportVisit {
                    station_uuid: "station".to_owned(),
                    station_name: name.to_owned(),
                    country_code: country_code.map(str::to_owned),
                    first_listened_at_unix: first,
                    last_listened_at_unix: last,
                },
            },
            last,
        )
        .unwrap();
    }
    let before = crate::listening::ListeningProjection::from_ledger(&state).unwrap();
    let plan = plan_engagement_compaction(&state, &device, NOW, false)
        .unwrap()
        .unwrap();
    let after = crate::listening::ListeningProjection::from_ledger(&plan.candidate).unwrap();

    assert_eq!(plan.pruned_listening_operations, 1);
    assert_eq!(after, before);
    let visit = &after.passport_visits["station"];
    assert_eq!(visit.first_listened_at_unix, 100);
    assert_eq!(visit.last_listened_at_unix, 300);
    assert_eq!(visit.country_code.as_deref(), Some("KR"));
    assert_eq!(visit.station_name, "Latest name");
}

#[test]
fn newest_twenty_thousand_events_are_retained_with_a_stable_dot_tie_break() {
    let (mut state, secrets) = state_with_devices(&["cap-device"]);
    let device = DeviceId::new(secrets[0].device_id()).unwrap();
    let mut operation_ids = Vec::new();
    for index in 0..20_001 {
        operation_ids.push(push_engagement(
            &mut state,
            &device,
            format!("same-time-{index}"),
            NOW,
        ));
    }
    state.normalize().unwrap();
    let before = project_at(&state, NOW).unwrap();

    let plan = plan_engagement_compaction(&state, &device, NOW, false)
        .unwrap()
        .unwrap();
    let checkpoint = plan.candidate.compaction_checkpoint.as_ref().unwrap();
    assert_eq!(plan.pruned_engagement_operations, 1);
    assert_eq!(checkpoint.retained_engagement_operations.len(), 20_000);
    assert!(
        !checkpoint
            .retained_engagement_operations
            .contains(&operation_ids[0])
    );
    assert!(operation_ids[1..].iter().all(|operation_id| {
        checkpoint
            .retained_engagement_operations
            .contains(operation_id)
    }));
    assert_eq!(plan.candidate.operations.len(), 20_001);
    assert_eq!(
        before.fingerprint,
        project_at(&plan.candidate, NOW).unwrap().fingerprint
    );
}

#[test]
fn merge_rejects_a_non_engagement_operation_substituted_at_a_pruned_dot() {
    let (mut original, secrets) = state_with_devices(&["substitution-device"]);
    let device = DeviceId::new(secrets[0].device_id()).unwrap();
    let expired = push_engagement(
        &mut original,
        &device,
        "expired",
        NOW - RAW_EVENT_RETENTION_SECS - 1,
    );
    original.normalize().unwrap();
    let compacted = plan_engagement_compaction(&original, &device, NOW, false)
        .unwrap()
        .unwrap()
        .candidate;

    let mut substituted = original;
    let operation = substituted
        .operations
        .iter_mut()
        .find(|operation| operation.operation_id == expired)
        .unwrap();
    operation.operation = Operation::SetRating {
        track: track("forged-rating"),
        rating: crate::personal_state::Rating::Liked,
    };
    substituted.normalize().unwrap();

    assert!(matches!(
        crate::personal_state::merge(&compacted, &substituted),
        Err(PersonalStateError::InvalidOperation(
            "engagement compaction checkpoint hash does not match"
        ))
    ));
}

#[test]
fn incomparable_or_backward_checkpoint_history_is_rejected() {
    let device_a = DeviceId::new("device-a").unwrap();
    let device_b = DeviceId::new("device-b").unwrap();
    let ancestor_coverage = VersionVector(BTreeMap::from([
        (device_a.clone(), 5),
        (device_b.clone(), 2),
    ]));
    let ancestor = checkpoint("fork-dataset", 1, ancestor_coverage, None);
    let backward = checkpoint(
        "fork-dataset",
        2,
        VersionVector(BTreeMap::from([
            (device_a.clone(), 4),
            (device_b.clone(), 3),
        ])),
        Some(&ancestor.checkpoint_id),
    );
    assert!(select_checkpoint(Some(&ancestor), Some(&backward)).is_err());
    let wrong_parent = checkpoint(
        "fork-dataset",
        2,
        VersionVector(BTreeMap::from([
            (device_a.clone(), 6),
            (device_b.clone(), 2),
        ])),
        Some(&"f".repeat(64)),
    );
    assert!(select_checkpoint(Some(&ancestor), Some(&wrong_parent)).is_err());

    let left = checkpoint(
        "fork-dataset",
        2,
        VersionVector(BTreeMap::from([
            (device_a.clone(), 7),
            (device_b.clone(), 2),
        ])),
        Some(&ancestor.checkpoint_id),
    );
    let right = checkpoint(
        "fork-dataset",
        2,
        VersionVector(BTreeMap::from([(device_a, 5), (device_b, 4)])),
        Some(&ancestor.checkpoint_id),
    );
    assert!(select_checkpoint(Some(&left), Some(&right)).is_err());
}

fn checkpoint(
    dataset_id: &str,
    compaction_generation: u64,
    coverage: VersionVector,
    previous_checkpoint_hash: Option<&str>,
) -> CompactionCheckpoint {
    let retained_engagement_operations = BTreeSet::new();
    let retained_listening_operations = BTreeSet::new();
    CompactionCheckpoint {
        checkpoint_id: checkpoint_id_for(
            dataset_id,
            compaction_generation,
            &coverage,
            previous_checkpoint_hash,
            &retained_engagement_operations,
            &retained_listening_operations,
            &[],
        )
        .unwrap(),
        compaction_generation,
        coverage,
        previous_checkpoint_hash: previous_checkpoint_hash.map(str::to_owned),
        retained_engagement_operations,
        retained_listening_operations,
        leader_authorization: None,
        acknowledged_by: BTreeSet::new(),
    }
}
