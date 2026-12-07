use super::*;

#[tokio::test]
async fn ambiguous_base_readback_only_requeues_after_proving_no_remote_change() {
    let (port, server) =
        playlist_get_server(vec![PlaylistReply::Json(playlist_body("Remote", &["a"]))]).await;
    let (root, paths, mut store_set, client, runtime) = fixture(port, None).await;
    let link = playlist_link("local", "Remote", &[("entry-a", "a")]);
    let base = strict_snapshot(&store_set, "Remote", &["a"]);
    let pending = projection(
        &base,
        "Desired",
        &[("entry-a", "a"), ("entry-b", "b")],
        PendingPlaylistProjectionStage::Ambiguous,
    );
    install_link_and_projection(&paths, &mut store_set, link, pending);

    runtime
        .flush_one_playlist_projection(&mut store_set, &client)
        .await
        .unwrap();
    server.await.unwrap();

    let pending = store_set
        .bridge_state
        .pending_playlist_projections()
        .get(&playlist_id("local"))
        .unwrap();
    assert_eq!(pending.stage, PendingPlaylistProjectionStage::Queued);
    assert_eq!(
        store_set
            .bridge_state
            .playlist_link(&playlist_id("local"))
            .unwrap()
            .shadow
            .name,
        "Remote"
    );
    assert!(store_set.bridge_state.pending_playlist_imports().is_empty());
    assert_eq!(
        load_store_set(&paths)
            .unwrap()
            .unwrap()
            .bridge_state
            .pending_playlist_projections()
            .get(&playlist_id("local"))
            .unwrap()
            .stage,
        PendingPlaylistProjectionStage::Queued
    );
    let _ = std::fs::remove_dir_all(root);
}

#[tokio::test]
async fn mismatched_readback_never_blindly_resends_or_discards_pending_state() {
    let (port, server) =
        playlist_get_server(vec![PlaylistReply::Json(playlist_body("Remote", &["a"]))]).await;
    let (root, paths, mut store_set, client, runtime) = fixture(port, None).await;
    let link = playlist_link("local", "Remote", &[("entry-a", "a")]);
    let base = strict_snapshot(&store_set, "Remote", &["a"]);
    let pending = projection(
        &base,
        "Desired",
        &[("entry-a", "a"), ("entry-b", "b")],
        PendingPlaylistProjectionStage::Readback,
    );
    install_link_and_projection(&paths, &mut store_set, link, pending.clone());

    assert!(matches!(
        runtime
            .flush_one_playlist_projection(&mut store_set, &client)
            .await,
        Err(ServiceError::Server(ServerError::InvalidResponse))
    ));
    server.await.unwrap();

    assert_eq!(
        store_set
            .bridge_state
            .pending_playlist_projections()
            .get(&playlist_id("local")),
        Some(&pending)
    );
    assert_eq!(
        load_store_set(&paths)
            .unwrap()
            .unwrap()
            .bridge_state
            .pending_playlist_projections()
            .get(&playlist_id("local")),
        Some(&pending)
    );
    let _ = std::fs::remove_dir_all(root);
}
