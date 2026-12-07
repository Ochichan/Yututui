use super::*;
use crate::open_subsonic::history::AggregatePlayRange;
use crate::open_subsonic::model::OpenSubsonicItemRef;

fn range(first: u64, last: u64, counter_epoch: u64) -> PendingAggregateRange {
    PendingAggregateRange {
        track: portable("song"),
        artist_key: "artist".to_owned(),
        counter_epoch,
        range: AggregatePlayRange {
            item: OpenSubsonicItemRef::new(
                BackendId::new("backend").unwrap(),
                AccountScopeId::new("account").unwrap(),
                ItemId::new("song").unwrap(),
            ),
            first_ordinal: first,
            last_ordinal: last,
            played_at_unix: 42,
            has_server_time: true,
            has_server_ordinal: true,
        },
    }
}

fn bridge_with_shadow(play_count: u64, counter_epoch: u64) -> OpenSubsonicBridgeState {
    let mut state = bridge();
    state
        .upsert_aggregate_play_shadow(
            ItemId::new("song").unwrap(),
            AggregatePlayShadow {
                play_count,
                played_at: Some("1970-01-01T00:00:42Z".to_owned()),
                observed_at_unix: 42,
                counter_epoch,
            },
        )
        .unwrap();
    state
}

#[test]
fn corrupt_ranges_and_payloads_over_sixteen_mib_are_rejected() {
    let mut state = bridge_with_shadow(20_001, 0);
    state.queue_aggregate_range(range(1, 20_001, 0)).unwrap();
    state.materialize_pending_aggregate_ranges().unwrap();
    let mut value: serde_json::Value =
        serde_json::from_slice(&encode_bridge(&state).unwrap()).unwrap();

    value["pending_aggregate_ranges"][0]["counter_epoch"] = serde_json::Value::from(1);
    assert_eq!(
        decode_bridge(&serde_json::to_vec(&value).unwrap()),
        Err(StoreError::InvalidState)
    );

    let oversized = vec![b' '; usize::try_from(MAX_BRIDGE_BYTES).unwrap() + 1];
    assert_eq!(decode_bridge(&oversized), Err(StoreError::PayloadTooLarge));
}
