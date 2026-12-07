use super::*;

#[tokio::test]
async fn missing_local_beats_unacknowledged_remote_observation_and_keeps_server_copy() {
    let (root, paths, mut store_set, _client, runtime) = fixture(9, None).await;
    store_set
        .bridge_state
        .upsert_playlist_link(playlist_link("local", "Remote", &[("entry-a", "a")]))
        .unwrap();
    let mut observation = import_batch("remote-observation", "local");
    observation.purpose = PendingPlaylistImportPurpose::RemoteObservation;
    store_set
        .bridge_state
        .queue_playlist_import(observation)
        .unwrap();
    persist_store(&paths, &mut store_set);

    runtime
        .reconcile_linked_playlists(&mut store_set, &[])
        .unwrap();

    assert!(store_set.bridge_state.pending_playlist_imports().is_empty());
    assert!(
        store_set
            .bridge_state
            .playlist_link(&playlist_id("local"))
            .is_none()
    );
    let durable = load_store_set(&paths).unwrap().unwrap();
    assert!(durable.bridge_state.pending_playlist_imports().is_empty());
    assert!(
        durable
            .bridge_state
            .playlist_link(&playlist_id("local"))
            .is_none()
    );
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn incompatible_local_content_isolated_per_link_and_recovers_after_content_changes() {
    let (root, paths, mut store_set, _client, runtime) = fixture(9, None).await;
    for (local, server, name) in [
        ("a-missing", "server-a", "A"),
        ("middle-valid", "server-middle", "Middle"),
        ("z-invalid", "server-z", "Z"),
    ] {
        store_set
            .bridge_state
            .upsert_playlist_link(PlaylistLink {
                local_playlist_id: playlist_id(local),
                server_playlist_id: ServerPlaylistId::new(server).unwrap(),
                managed_by_yututui: true,
                state: PlaylistLinkState::Linked,
                content_needs_attention: false,
                shadow: PlaylistShadow {
                    name: name.to_owned(),
                    occurrences: Vec::new(),
                    verified_at_unix: 100,
                },
            })
            .unwrap();
    }
    persist_store(&paths, &mut store_set);
    let mut invalid = local_snapshot(&store_set, "z-invalid", "Z", &[("entry", "item")]);
    let valid = local_snapshot(
        &store_set,
        "middle-valid",
        "Middle changed",
        &[("valid-entry", "valid-item")],
    );
    let PortableTrackKey::OpenSubsonic { backend_id, .. } = &mut invalid.entries[0].track.key
    else {
        unreachable!();
    };
    *backend_id = "wrong-backend".to_owned();
    runtime
        .reconcile_linked_playlists(&mut store_set, &[valid, invalid])
        .unwrap();

    assert!(
        store_set
            .bridge_state
            .playlist_link(&playlist_id("a-missing"))
            .is_none(),
        "an unrelated missing local still follows the safe unlink policy"
    );
    assert!(
        store_set
            .bridge_state
            .pending_playlist_projections()
            .contains_key(&playlist_id("middle-valid")),
        "the compatible link still advances"
    );
    assert_eq!(
        store_set
            .bridge_state
            .playlist_link(&playlist_id("z-invalid"))
            .map(|link| (link.state, link.content_needs_attention)),
        Some((PlaylistLinkState::Linked, true))
    );
    assert_eq!(
        store_set.bridge_state.playlist_contents_needing_attention(),
        1
    );
    let status = read_status(&paths).unwrap();
    assert_eq!(status.kind, OpenSubsonicStatusKind::NeedsAttention);
    assert_eq!(status.playlist_contents_needing_attention, 1);
    assert_eq!(
        store_set
            .bridge_state
            .requeue_playlist_projections_needing_attention(),
        0,
        "connection setup must not clear a content error"
    );

    let repaired = local_snapshot(&store_set, "z-invalid", "Z repaired", &[("entry", "item")]);
    let valid = local_snapshot(
        &store_set,
        "middle-valid",
        "Middle changed",
        &[("valid-entry", "valid-item")],
    );
    runtime
        .reconcile_linked_playlists(&mut store_set, &[valid, repaired])
        .unwrap();

    assert_eq!(
        store_set
            .bridge_state
            .playlist_link(&playlist_id("z-invalid"))
            .map(|link| (link.state, link.content_needs_attention)),
        Some((PlaylistLinkState::Linked, false))
    );
    assert!(
        store_set
            .bridge_state
            .pending_playlist_projections()
            .contains_key(&playlist_id("z-invalid")),
        "compatible replacement content automatically requeues projection"
    );
    assert_eq!(
        load_store_set(&paths)
            .unwrap()
            .unwrap()
            .bridge_state
            .playlist_contents_needing_attention(),
        0
    );
    let _ = std::fs::remove_dir_all(root);
}
