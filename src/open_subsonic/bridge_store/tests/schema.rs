use super::*;

#[test]
fn schema_one_empty_bridge_migrates_explicitly_to_current_schema() {
    let legacy = br#"{
        "kind":"yututui_open_subsonic_bridge",
        "schema_version":1,
        "revision":8,
        "backend_id":"backend",
        "account_scope_id":"account"
    }"#;
    let migrated = decode_bridge(legacy).unwrap();
    assert_eq!(migrated.revision(), 8);
    assert!(migrated.rating_shadows().is_empty());
    assert!(migrated.pending_rating_projections().is_empty());
    assert!(migrated.pending_rating_imports().is_empty());
    assert!(migrated.pending_engagement_imports().is_empty());
    assert!(migrated.aggregate_play_shadows().is_empty());
    assert!(migrated.history_dedupe_credits().is_empty());
    assert!(migrated.history_cursors().is_empty());
    assert!(migrated.outbound_scrobbles().is_empty());
    assert!(migrated.outbound_echoes().is_empty());
    assert!(migrated.completed_outbound_scrobbles().is_empty());
    assert_eq!(migrated.native_history_health(), NativeHistoryHealth::Off);
    let encoded: serde_json::Value =
        serde_json::from_slice(&encode_bridge(&migrated).unwrap()).unwrap();
    assert_eq!(
        encoded["schema_version"],
        serde_json::Value::from(BRIDGE_SCHEMA_VERSION)
    );
}
