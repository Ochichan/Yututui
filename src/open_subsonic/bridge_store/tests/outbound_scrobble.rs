use super::*;

#[test]
fn unacknowledged_completion_window_backpressures_and_survives_restart() {
    let mut bridge = bridge();
    let item = ItemId::new("song").unwrap();
    let pending = |index: usize| PendingOutboundScrobble {
        event_id: format!("event-{index}"),
        item_id: item.clone(),
        played_at_unix: index as i64,
        kind: OutboundScrobbleKind::Submission,
        delivery: OutboundScrobbleDelivery::Uncertain,
        baseline_captured: true,
        baseline_play_count: Some(index as u64),
        baseline_played_at: None,
        exact_credit_recorded: true,
        exact_credit_epoch: Some(0),
        uncertain_readbacks: 0,
        source_marker_acknowledged: false,
    };
    for index in 0..MAX_COMPLETED_OUTBOUND_SCROBBLES {
        let event = pending(index);
        bridge.queue_outbound_scrobble(event.clone()).unwrap();
        bridge.complete_outbound_scrobble(&event.event_id).unwrap();
    }

    let mut restarted = decode_bridge(&encode_bridge(&bridge).unwrap()).unwrap();
    let oldest = pending(0);
    restarted.queue_outbound_scrobble(oldest.clone()).unwrap();
    assert!(restarted.outbound_scrobbles().is_empty());
    assert_eq!(
        restarted.completed_outbound_scrobbles().len(),
        MAX_COMPLETED_OUTBOUND_SCROBBLES
    );

    let overflow = pending(MAX_COMPLETED_OUTBOUND_SCROBBLES);
    restarted.queue_outbound_scrobble(overflow.clone()).unwrap();
    assert_eq!(
        restarted.complete_outbound_scrobble(&overflow.event_id),
        Err(BridgeMutationError::CapacityExceeded)
    );
    assert!(
        restarted
            .outbound_scrobbles()
            .iter()
            .any(|event| event.event_id == overflow.event_id)
    );

    restarted
        .acknowledge_outbound_source(&oldest.event_id)
        .unwrap();
    restarted
        .complete_outbound_scrobble(&overflow.event_id)
        .unwrap();
    assert_eq!(
        restarted.completed_outbound_scrobbles().len(),
        MAX_COMPLETED_OUTBOUND_SCROBBLES
    );
}
