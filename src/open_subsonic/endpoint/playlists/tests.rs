use super::super::test_support::*;
use super::*;

#[tokio::test]
async fn write_snapshot_rejects_any_unsafe_occurrence() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let bodies = [
        r#"{"subsonic-response":{"status":"ok","playlist":{"id":"playlist","name":"Playlist","owner":"alice","readonly":false,"entry":[{"title":"Missing id"}]}}}"#,
        r#"{"subsonic-response":{"status":"ok","playlist":{"id":"playlist","name":"Playlist","owner":"alice","readonly":false,"entry":[{"id":"directory","title":"Directory","isDir":true}]}}}"#,
        r#"{"subsonic-response":{"status":"ok","playlist":{"id":"playlist","name":"Playlist","owner":"alice","readonly":false,"entry":[{"id":"video","title":"Video","type":"video"}]}}}"#,
        r#"{"subsonic-response":{"status":"ok","playlist":{"id":"playlist","name":"Playlist","owner":"alice","readonly":false,"songCount":2,"entry":[{"id":"only-one","title":"Song","type":"music"}]}}}"#,
    ];
    let server = tokio::spawn(async move {
        for body in bodies {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = read_request(&mut stream).await;
            write_json(&mut stream, body).await;
        }
    });
    let fixture = test_client(port).await;
    let playlist_id = ServerPlaylistId::new("playlist").unwrap();

    for _ in bodies {
        assert!(matches!(
            fixture
                .client
                .get_playlist_write_snapshot(&fixture.credential, &playlist_id)
                .await,
            Err(ServerError::InvalidResponse)
        ));
    }
    server.await.unwrap();
}

#[tokio::test]
async fn mutations_preserve_add_occurrences_and_sort_removals() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut create, _) = listener.accept().await.unwrap();
        let create_request = read_request(&mut create).await;
        assert!(request_target(&create_request).starts_with("/rest/createPlaylist.view?"));
        assert_eq!(query_values(&create_request, "name"), ["Road trip"]);
        assert_eq!(
            query_values(&create_request, "songId"),
            ["same", "same", "other"]
        );
        write_json(
            &mut create,
            r#"{"subsonic-response":{"status":"ok","playlist":{"id":"remote","name":"Road trip","owner":"alice","readonly":false,"songCount":3,"entry":[{"id":"same","title":"First","type":"music"},{"id":"same","title":"Second","type":"music"},{"id":"other","title":"Other","type":"music"}]}}}"#,
        )
        .await;

        let (mut update, _) = listener.accept().await.unwrap();
        let update_request = read_request(&mut update).await;
        assert!(request_target(&update_request).starts_with("/rest/updatePlaylist.view?"));
        assert_eq!(query_values(&update_request, "playlistId"), ["remote"]);
        assert_eq!(query_values(&update_request, "name"), ["Renamed"]);
        assert_eq!(
            query_values(&update_request, "songIdToAdd"),
            ["same", "same"]
        );
        assert_eq!(
            query_values(&update_request, "songIndexToRemove"),
            ["2", "0"]
        );
        write_json(&mut update, r#"{"subsonic-response":{"status":"ok"}}"#).await;

        let (mut delete, _) = listener.accept().await.unwrap();
        let delete_request = read_request(&mut delete).await;
        assert!(request_target(&delete_request).starts_with("/rest/deletePlaylist.view?"));
        assert_eq!(query_values(&delete_request, "id"), ["remote"]);
        write_json(&mut delete, r#"{"subsonic-response":{"status":"ok"}}"#).await;
    });
    let fixture = test_client_with_password(port).await;
    let same = fixture.item("same");
    let other = fixture.item("other");
    let snapshot = fixture
        .client
        .create_playlist(
            &fixture.credential,
            "Road trip",
            &[same.clone(), same.clone(), other],
        )
        .await
        .unwrap()
        .unwrap();
    fixture
        .client
        .update_playlist(
            &fixture.credential,
            &snapshot,
            Some("Renamed"),
            &[same.clone(), same],
            &[0, 2, 0],
        )
        .await
        .unwrap();
    fixture
        .client
        .delete_playlist(&fixture.credential, &snapshot)
        .await
        .unwrap();
    server.await.unwrap();
}
