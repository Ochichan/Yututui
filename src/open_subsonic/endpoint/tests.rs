use std::time::Duration;

use tokio::io::AsyncWriteExt as _;

use super::test_support::*;
use super::*;
use crate::open_subsonic::{AccountScopeId, BackendId, ItemId};

#[tokio::test]
async fn get_song_serializes_opaque_id_and_preserves_exact_server_fields() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let request = read_request(&mut stream).await;
        let target = request_target(&request);
        assert!(target.starts_with("/rest/getSong.view?"));
        assert!(target.contains("id=song+id%26admin%3Dtrue"));
        assert!(!target.contains("&admin=true"));
        write_json(
            &mut stream,
            r#"{"subsonic-response":{"status":"ok","song":{"id":"song id&admin=true","title":"Song","userRating":3,"starred":"2026-07-26T00:00:00Z","playCount":7,"played":"2026-07-26T00:00:00Z"}}}"#,
        )
        .await;
    });
    let fixture = test_client(port).await;
    let song = fixture
        .client
        .get_song_raw(&fixture.credential, &fixture.item("song id&admin=true"))
        .await
        .unwrap();
    assert_eq!(song.user_rating, Some(3));
    assert_eq!(song.play_count, Some(7));
    assert!(song.starred.is_some());
    server.await.unwrap();
}

#[tokio::test]
async fn mutations_use_exact_standard_parameters_and_validate_status() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let expected = [
            ("/rest/setRating.view?", &["id=song-1", "rating=5"][..]),
            ("/rest/star.view?", &["id=song-1"][..]),
            ("/rest/unstar.view?", &["id=song-1"][..]),
            (
                "/rest/scrobble.view?",
                &["id=song-1", "submission=false"][..],
            ),
            (
                "/rest/scrobble.view?",
                &["id=song-1", "submission=true", "time=1785024000123"][..],
            ),
        ];
        for (index, (endpoint, parameters)) in expected.into_iter().enumerate() {
            let (mut stream, _) = listener.accept().await.unwrap();
            let request = read_request(&mut stream).await;
            let target = request_target(&request);
            assert!(target.starts_with(endpoint), "{target}");
            for parameter in parameters {
                assert!(target.contains(parameter), "{target}");
            }
            if index == 3 {
                assert!(!target.contains("&time="), "{target}");
            }
            let body = if index == 4 {
                r#"{"subsonic-response":{"status":"failed","error":{"code":50}}}"#
            } else {
                r#"{"subsonic-response":{"status":"ok"}}"#
            };
            write_json(&mut stream, body).await;
        }
    });
    let fixture = test_client(port).await;
    let item = fixture.item("song-1");
    fixture
        .client
        .set_rating(&fixture.credential, &item, 5)
        .await
        .unwrap();
    fixture
        .client
        .star(&fixture.credential, &item)
        .await
        .unwrap();
    fixture
        .client
        .unstar(&fixture.credential, &item)
        .await
        .unwrap();
    fixture
        .client
        .scrobble(&fixture.credential, &item, false, None)
        .await
        .unwrap();
    assert_eq!(
        fixture
            .client
            .scrobble(&fixture.credential, &item, true, Some(1_785_024_000_123),)
            .await,
        Err(MutationDeliveryError::DefinitelyNotApplied(
            ServerError::PermissionDenied
        ))
    );
    server.await.unwrap();
}

#[tokio::test]
async fn item_scope_invalid_rating_and_time_fail_before_network() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = test_client(port).await;
    let wrong_backend = OpenSubsonicItemRef::new(
        BackendId::new("another-backend").unwrap(),
        fixture.account_scope_id.clone(),
        ItemId::new("song").unwrap(),
    );
    let wrong_account = OpenSubsonicItemRef::new(
        fixture.backend_id.clone(),
        AccountScopeId::new("another-account").unwrap(),
        ItemId::new("song").unwrap(),
    );
    assert!(matches!(
        fixture
            .client
            .get_song_raw(&fixture.credential, &wrong_backend)
            .await,
        Err(ServerError::WrongAccountScope)
    ));
    assert_eq!(
        fixture
            .client
            .star(&fixture.credential, &wrong_account)
            .await,
        Err(ServerError::WrongAccountScope)
    );
    let item = fixture.item("song");
    assert_eq!(
        fixture
            .client
            .set_rating(&fixture.credential, &item, 6)
            .await,
        Err(ServerError::InvalidResponse)
    );
    assert_eq!(
        fixture
            .client
            .scrobble(&fixture.credential, &item, true, Some(u64::MAX))
            .await,
        Err(MutationDeliveryError::DefinitelyNotApplied(
            ServerError::InvalidResponse
        ))
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(50), listener.accept())
            .await
            .is_err()
    );
}

#[tokio::test]
async fn scrobble_response_loss_and_server_errors_are_ambiguous() {
    for response in [
        None,
        Some(
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .as_slice(),
        ),
        Some(
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 1\r\nConnection: close\r\n\r\nx"
                .as_slice(),
        ),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let request = read_request(&mut stream).await;
            assert!(request_target(&request).starts_with("/rest/scrobble.view?"));
            if let Some(response) = response {
                stream.write_all(response).await.unwrap();
            }
        });
        let fixture = test_client(port).await;
        let error = fixture
            .client
            .scrobble(&fixture.credential, &fixture.item("song"), true, None)
            .await
            .unwrap_err();
        assert!(matches!(error, MutationDeliveryError::Ambiguous(_)));
        server.await.unwrap();
    }
}

#[tokio::test]
async fn a_server_without_start_scan_reports_an_unsupported_feature() {
    // Publication has already committed by the time a scan is requested, so every one of these has
    // to be distinguishable from a real failure. 404 is the one that mattered: without `StartScan`
    // in the whitelist it lands on `NotFound` and the caller reports a broken publish.
    for (status, reason) in [
        (404, "Not Found"),
        (405, "Method Not Allowed"),
        (501, "Not Implemented"),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let fixture = test_client(port).await;
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let request = read_request(&mut stream).await;
            assert!(request_target(&request).starts_with("/rest/startScan.view?"));
            let response = format!(
                "HTTP/1.1 {status} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        });

        assert_eq!(
            fixture.client.start_scan(&fixture.credential).await,
            Err(ServerError::UnsupportedFeature),
            "HTTP {status} must degrade to an advisory, not a publish failure"
        );
        server.await.unwrap();
    }
}
