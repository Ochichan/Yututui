use std::collections::BTreeMap;

use crate::personal_state::{
    CausalStamp, DeviceId, Dot, Operation, OperationEnvelope, OperationOrigin,
    PERSONAL_STATE_LISTENING_SCHEMA_VERSION, PersonalStateError, PersonalStateV2, PortableTrack,
    PortableTrackKey, VersionVector,
};
use crate::streaming::TasteSnapshot;

use super::*;

fn device(value: &str) -> DeviceId {
    DeviceId::new(value).unwrap()
}

fn track(id: &str) -> PortableTrack {
    PortableTrack {
        key: PortableTrackKey::Catalog {
            provider: "ytmusic".to_owned(),
            exact_catalog_id: id.to_owned(),
        },
        title: format!("Track {id}"),
        artist: "Artist".to_owned(),
        album: None,
        duration_secs: Some(7_200),
        isrc: None,
    }
}

fn stamp(device_id: &str, sequence: u64, observed: &[(&str, u64)]) -> CausalStamp {
    CausalStamp {
        dot: Dot {
            device_id: device(device_id),
            sequence,
        },
        observed: VersionVector(
            observed
                .iter()
                .map(|(id, sequence)| (device(id), *sequence))
                .collect::<BTreeMap<_, _>>(),
        ),
        recorded_at_unix: 0,
    }
}

fn envelope(
    operation_id: &str,
    device_id: &str,
    sequence: u64,
    observed: &[(&str, u64)],
    change: ListeningOperation,
) -> OperationEnvelope {
    OperationEnvelope {
        operation_id: operation_id.to_owned(),
        stamp: stamp(device_id, sequence, observed),
        origin: OperationOrigin::Local,
        operation: Operation::Listening { change },
    }
}

fn state(operations: Vec<OperationEnvelope>) -> PersonalStateV2 {
    let mut state = PersonalStateV2::empty("listening-tests".to_owned()).unwrap();
    state.schema_version = PERSONAL_STATE_LISTENING_SCHEMA_VERSION;
    for operation in &operations {
        state.version_vector.merge(&operation.stamp.observed);
        state.version_vector.observe(&operation.stamp.dot);
    }
    state.operations = operations;
    state
}

fn bookmark(id: &str, label: &str, position_ms: u64) -> BookmarkRecord {
    BookmarkRecord {
        bookmark_id: BookmarkId::new(id).unwrap(),
        track: track("long-form"),
        position_ms,
        label: label.to_owned(),
    }
}

fn visit(first: i64, last: i64, country: Option<&str>) -> PassportVisit {
    PassportVisit {
        station_uuid: "radio-1".to_owned(),
        station_name: "Station".to_owned(),
        country_code: country.map(str::to_owned),
        first_listened_at_unix: first,
        last_listened_at_unix: last,
    }
}

#[test]
fn visit_merge_does_not_cross_a_delete_tombstone() {
    let operations = vec![
        envelope(
            "old-visit",
            "a",
            1,
            &[],
            ListeningOperation::RecordPassportVisit {
                visit: visit(10, 20, Some("KR")),
            },
        ),
        envelope(
            "delete",
            "b",
            1,
            &[("a", 1)],
            ListeningOperation::DeletePassportVisit {
                station_uuid: "radio-1".to_owned(),
            },
        ),
        envelope(
            "new-visit",
            "a",
            2,
            &[("a", 1), ("b", 1)],
            ListeningOperation::RecordPassportVisit {
                visit: visit(50, 50, None),
            },
        ),
        envelope(
            "concurrent-visit",
            "b",
            2,
            &[("a", 1), ("b", 1)],
            ListeningOperation::RecordPassportVisit {
                visit: visit(40, 60, Some("US")),
            },
        ),
    ];
    let projection = ListeningProjection::from_ledger(&state(operations)).unwrap();
    let merged = &projection.passport_visits["radio-1"];
    assert_eq!(merged.first_listened_at_unix, 40);
    assert_eq!(merged.last_listened_at_unix, 60);
    assert_eq!(merged.country_code.as_deref(), Some("US"));
}

#[test]
fn clear_passport_is_global_remove_wins_and_allows_later_visits() {
    let operations = vec![
        envelope(
            "visit",
            "a",
            1,
            &[],
            ListeningOperation::RecordPassportVisit {
                visit: visit(10, 20, Some("KR")),
            },
        ),
        envelope(
            "note",
            "a",
            2,
            &[("a", 1)],
            ListeningOperation::SetPassportNote {
                note: PassportNote {
                    station_uuid: "radio-1".to_owned(),
                    note: "Before clear".to_owned(),
                },
            },
        ),
        envelope(
            "clear-all",
            "b",
            1,
            &[("a", 1)],
            ListeningOperation::ClearPassport,
        ),
        envelope(
            "new-visit",
            "b",
            2,
            &[("a", 2), ("b", 1)],
            ListeningOperation::RecordPassportVisit {
                visit: visit(50, 50, Some("US")),
            },
        ),
    ];
    let projection = ListeningProjection::from_ledger(&state(operations)).unwrap();
    assert_eq!(
        projection.passport_visits["radio-1"],
        visit(50, 50, Some("US"))
    );
    assert!(projection.passport_notes.is_empty());
}

#[test]
fn operation_serde_requires_validation_and_rejects_locations() {
    let operation = ListeningOperation::UpsertDjPreset {
        preset: DjPreset {
            preset_id: DjPresetId::new("quiet").unwrap(),
            name: "Quiet".to_owned(),
            snapshot: TasteSnapshot::default(),
        },
    };
    let encoded = serde_json::to_vec(&operation).unwrap();
    let decoded: ListeningOperation = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(decoded, operation);
    decoded.validate().unwrap();

    let unsafe_label = ListeningOperation::UpsertBookmark {
        bookmark: bookmark("unsafe", "file:///Users/example/secret.mp3", 10_000),
    };
    assert_eq!(
        unsafe_label.validate(),
        Err(PersonalStateError::InvalidOperation(
            "listening records must not contain paths or URLs"
        ))
    );
}

#[test]
fn portable_track_metadata_cannot_leak_machine_locations() {
    for location in [
        "/Users/alice/Music/private.mp3",
        "C:\\Users\\alice\\Music\\private.mp3",
        "file:///private/file.mp3",
    ] {
        for field in 0..3 {
            let mut record = bookmark("private", "Point", 30_000);
            match field {
                0 => record.track.title = location.to_owned(),
                1 => record.track.artist = location.to_owned(),
                _ => record.track.album = Some(location.to_owned()),
            }
            assert!(
                ListeningOperation::UpsertBookmark { bookmark: record }
                    .validate()
                    .is_err()
            );
        }
    }
    let song = crate::api::Song::local_file("/Users/alice/Music/ .mp3".into());
    let mut record = bookmark("fallback", "Point", 30_000);
    record.track.title = song.title;
    assert!(
        ListeningOperation::UpsertBookmark { bookmark: record }
            .validate()
            .is_err()
    );
}
