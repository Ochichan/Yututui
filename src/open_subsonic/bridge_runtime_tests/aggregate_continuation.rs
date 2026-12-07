use super::*;
use crate::open_subsonic::bridge_store::{
    MAX_UNCERTAIN_SCROBBLE_READBACKS, PendingOutboundScrobble,
};

fn mark_speculative_exact(
    store_set: &mut OpenSubsonicStoreSet,
    event_id: &str,
    delivery: OutboundScrobbleDelivery,
) {
    let mut pending: PendingOutboundScrobble = store_set
        .bridge_state
        .outbound_scrobbles()
        .iter()
        .find(|pending| pending.event_id == event_id)
        .cloned()
        .unwrap();
    let epoch = store_set
        .bridge_state
        .aggregate_play_shadows()
        .get(&pending.item_id)
        .unwrap()
        .counter_epoch;
    store_set
        .bridge_state
        .reserve_outbound_exact_history_credit(pending.item_id.clone(), epoch)
        .unwrap();
    pending.delivery = delivery;
    pending.exact_credit_recorded = true;
    pending.exact_credit_epoch = Some(epoch);
    pending.uncertain_readbacks = if delivery == OutboundScrobbleDelivery::NeedsAttention {
        MAX_UNCERTAIN_SCROBBLE_READBACKS
    } else {
        0
    };
    store_set
        .bridge_state
        .replace_outbound_scrobble(pending)
        .unwrap();
}

#[tokio::test]
async fn native_aggregate_baseline_stays_frozen_until_exact_echo_resolves_uncertainty() {
    let (root, _paths, mut store_set, _client, runtime) = fixture(9, None).await;
    let initial = song(&store_set, 5, 10);
    runtime.observe_songs(&mut store_set, &[initial]).unwrap();
    let track = scrobble_track(&store_set);
    runtime
        .queue_scrobble(
            &mut store_set,
            "native-freeze-owner-event",
            OpenSubsonicScrobbleKind::Submission,
            track.clone(),
        )
        .unwrap();
    let event_id = store_set
        .bridge_state
        .outbound_scrobbles()
        .front()
        .unwrap()
        .event_id
        .clone();
    mark_speculative_exact(
        &mut store_set,
        &event_id,
        OutboundScrobbleDelivery::Uncertain,
    );
    let item_id = ItemId::new("song-1").unwrap();
    let backend_id = store_set.profile.backend_id().clone();
    let account_scope_id = store_set.profile.account_scope_id().clone();
    let baseline = |rows| HistoryRefreshResult {
        backend_id: backend_id.clone(),
        account_scope_id: account_scope_id.clone(),
        base_cursor: None,
        native: Ok(Some(NativeHistoryBatch {
            rows,
            aggregate_baselines: std::iter::once((
                item_id.clone(),
                (11, Some("2026-07-26T00:01:00Z".to_owned())),
            ))
            .collect(),
            next_cursor: None,
            truncated: false,
            metadata_retry_pending: false,
        })),
        standard: Ok(Vec::new()),
    };

    runtime
        .apply_history_refresh(&mut store_set, baseline(Vec::new()))
        .unwrap();
    assert_eq!(
        store_set
            .bridge_state
            .aggregate_play_shadows()
            .get(&item_id)
            .unwrap()
            .play_count,
        10
    );

    let exact_track = portable_server_track(&song(&store_set, 5, 11));
    runtime
        .apply_history_refresh(
            &mut store_set,
            baseline(vec![NativeHistoryObservation {
                row_id: 9001,
                item_id: item_id.clone(),
                track: exact_track,
                observed_at_unix: track.started_unix,
            }]),
        )
        .unwrap();
    assert!(
        !store_set
            .bridge_state
            .has_unresolved_outbound_submission(&item_id)
    );
    assert_eq!(
        store_set
            .bridge_state
            .aggregate_play_shadows()
            .get(&item_id)
            .unwrap()
            .play_count,
        11
    );
    let _ = std::fs::remove_dir_all(root);
}
