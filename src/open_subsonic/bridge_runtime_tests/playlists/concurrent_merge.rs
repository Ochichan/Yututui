use super::*;

#[tokio::test]
async fn rename_merge_keeps_exact_remote_shadow_and_resolves_concurrent_winner() {
    for (remote_name, expected_merged_name, expects_follow_up) in [
        ("Base", "Local rename", true),
        ("Remote rename", "Remote rename", false),
    ] {
        let (port, server) = playlist_get_server(vec![PlaylistReply::Json(playlist_body(
            remote_name,
            &["a", "remote"],
        ))])
        .await;
        let (root, paths, mut store_set, client, runtime) = fixture(port, None).await;
        let link = playlist_link("local", "Base", &[("entry-a", "a")]);
        let base = strict_snapshot(&store_set, "Base", &["a"]);
        let pending = projection(
            &base,
            "Local rename",
            &[("entry-a", "a")],
            PendingPlaylistProjectionStage::Queued,
        );
        install_link_and_projection(&paths, &mut store_set, link, pending);

        runtime
            .flush_one_playlist_projection(&mut store_set, &client)
            .await
            .unwrap();
        server.await.unwrap();

        let link = store_set
            .bridge_state
            .playlist_link(&playlist_id("local"))
            .unwrap();
        assert_eq!(
            link.shadow.name, remote_name,
            "the durable shadow name is always the exact server readback"
        );
        let follow_up = store_set
            .bridge_state
            .pending_playlist_projections()
            .get(&playlist_id("local"));
        assert_eq!(follow_up.is_some(), expects_follow_up);
        if let Some(follow_up) = follow_up {
            assert_eq!(follow_up.desired_name, expected_merged_name);
            assert_eq!(
                follow_up.base_remote_fingerprint,
                playlist_snapshot_fingerprint(&strict_snapshot(
                    &store_set,
                    remote_name,
                    &["a", "remote"]
                ))
            );
        }
        let imported_name = store_set
            .bridge_state
            .pending_playlist_import(&playlist_id("local"))
            .unwrap()
            .operations
            .iter()
            .find_map(|input| match &input.operation {
                Operation::UpsertPlaylist { name, .. } => Some(name.as_str()),
                _ => None,
            });
        if remote_name == "Remote rename" {
            assert_eq!(
                imported_name,
                Some("Remote rename"),
                "a concurrent remote rename deterministically wins"
            );
        } else {
            assert_eq!(
                imported_name, None,
                "an unchanged remote name leaves the pending local rename in the merged result"
            );
        }
        let _ = std::fs::remove_dir_all(root);
    }
}
