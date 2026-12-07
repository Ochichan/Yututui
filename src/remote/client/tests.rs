use super::*;
use crate::remote::proto::InstanceMode;
use interprocess::local_socket::ListenerOptions;
use interprocess::local_socket::tokio::Listener;
use tokio::io::AsyncBufReadExt;

fn test_endpoint(name: &str) -> String {
    crate::test_util::isolated_socket_path(name)
}

fn test_instance(endpoint: String) -> InstanceFile {
    InstanceFile {
        app_pid: std::process::id(),
        endpoint,
        token: "secret".to_string(),
        created_unix: 1,
        mode: InstanceMode::StandaloneTui,
        protocol_version: PROTOCOL_VERSION,
        host_terminal: None,
        capabilities: vec![
            "remote-control".to_string(),
            "status".to_string(),
            RETAINED_REQUEST_OUTCOMES_CAPABILITY.to_string(),
        ],
    }
}

fn legacy_v8_instance(endpoint: String) -> InstanceFile {
    let mut instance = test_instance(endpoint);
    instance
        .capabilities
        .retain(|capability| capability != RETAINED_REQUEST_OUTCOMES_CAPABILITY);
    instance
}

fn bind_test_listener(endpoint: &str) -> Listener {
    let _ = std::fs::remove_file(endpoint);
    let name = endpoint.to_fs_name::<GenericFilePath>().unwrap();
    ListenerOptions::new()
        .name(name)
        .reclaim_name(false)
        .create_tokio()
        .unwrap()
}

async fn serve_timeout_then_success(listener: Listener) -> [Option<String>; 2] {
    let responses = [
        RemoteResponseEnvelope {
            response: RemoteResponse::err(CONFIRMATION_LOST_REASON),
            retained_replay: false,
        },
        RemoteResponseEnvelope {
            response: RemoteResponse::ok("late success".to_owned()),
            retained_replay: true,
        },
    ];
    let mut request_ids: [Option<String>; 2] = [None, None];
    for (index, response) in responses.into_iter().enumerate() {
        let conn = listener.accept().await.unwrap();
        let mut reader = BufReader::new(&conn);
        let mut request = String::new();
        reader.read_line(&mut request).await.unwrap();
        let request: RemoteRequest = serde_json::from_str(request.trim()).unwrap();
        request_ids[index] = request.request_id;

        let mut writer = &conn;
        let mut response = serde_json::to_vec(&response).unwrap();
        response.push(b'\n');
        writer.write_all(&response).await.unwrap();
        writer.flush().await.unwrap();
    }
    request_ids
}

async fn serve_two_malformed_responses(listener: Listener) -> [Option<String>; 2] {
    let mut request_ids: [Option<String>; 2] = [None, None];
    for request_id in &mut request_ids {
        let conn = listener.accept().await.unwrap();
        let mut reader = BufReader::new(&conn);
        let mut request = String::new();
        reader.read_line(&mut request).await.unwrap();
        let request: RemoteRequest = serde_json::from_str(request.trim()).unwrap();
        *request_id = request.request_id;

        let mut writer = &conn;
        writer.write_all(b"{not json}\n").await.unwrap();
        writer.flush().await.unwrap();
    }
    request_ids
}

async fn serve_legacy_eof_and_detect_retry(listener: Listener) -> usize {
    let conn = listener.accept().await.unwrap();
    let mut reader = BufReader::new(&conn);
    let mut request = String::new();
    reader.read_line(&mut request).await.unwrap();
    let _: RemoteRequest = serde_json::from_str(request.trim()).unwrap();
    drop(reader);
    drop(conn);

    if timeout(Duration::from_millis(100), listener.accept())
        .await
        .is_ok()
    {
        2
    } else {
        1
    }
}

#[tokio::test]
async fn semantic_timeout_retries_once_with_the_same_request_identity() {
    let endpoint = test_endpoint("retry-identity");
    let listener = bind_test_listener(&endpoint);
    let server = tokio::spawn(serve_timeout_then_success(listener));

    let resp = send_to_instance(test_instance(endpoint.clone()), RemoteCommand::TogglePause)
        .await
        .unwrap();
    let request_ids = server.await.unwrap();
    let _ = std::fs::remove_file(endpoint);

    assert!(resp.ok);
    assert_eq!(resp.message.as_deref(), Some("late success"));
    assert!(request_ids[0].is_some());
    assert_eq!(request_ids[0], request_ids[1]);
}

#[tokio::test]
async fn old_v8_owner_without_retained_outcome_capability_is_not_retried() {
    let endpoint = test_endpoint("legacy-v8-no-retry");
    let listener = bind_test_listener(&endpoint);
    let server = tokio::spawn(serve_legacy_eof_and_detect_retry(listener));

    let err = send_to_instance(
        legacy_v8_instance(endpoint.clone()),
        RemoteCommand::TogglePause,
    )
    .await
    .unwrap_err();
    let accepted = server.await.unwrap();
    let _ = std::fs::remove_file(endpoint);

    assert_eq!(err, ClientError::ConfirmationLost);
    assert_eq!(accepted, 1, "an old v8 owner must not receive a retry");
}

#[tokio::test]
async fn repeated_lost_mutation_replies_surface_confirmation_lost() {
    let endpoint = test_endpoint("mutation-confirmation-lost");
    let listener = bind_test_listener(&endpoint);
    let server = tokio::spawn(serve_two_malformed_responses(listener));

    let err = send_to_instance(test_instance(endpoint.clone()), RemoteCommand::TogglePause)
        .await
        .unwrap_err();
    let request_ids = server.await.unwrap();
    let _ = std::fs::remove_file(endpoint);

    assert_eq!(err, ClientError::ConfirmationLost);
    assert_eq!(request_ids[0], request_ids[1]);
    assert!(
        err.human_message().contains("may have been applied"),
        "the CLI must tell users to inspect state before retrying"
    );
}

#[tokio::test]
async fn request_write_is_deadline_bounded_for_a_non_reading_peer() {
    let (mut writer, _non_reading_peer) = tokio::io::duplex(1);

    let error = write_request(
        &mut writer,
        &vec![b'x'; 64 * 1024],
        Duration::from_millis(5),
    )
    .await
    .unwrap_err();

    assert_eq!(
        error,
        ClientError::WriteFailed("remote request write timed out".to_string())
    );
}

#[tokio::test]
async fn primary_probe_rejects_a_live_socket_without_a_descriptor() {
    let endpoint = test_endpoint("owner-without-descriptor");
    let listener = bind_test_listener(&endpoint);

    let error = probe_primary_endpoints(std::slice::from_ref(&endpoint))
        .await
        .unwrap_err();

    assert_eq!(error, CapabilityLookupError::UnpublishedOwner);
    drop(listener);
    let _ = std::fs::remove_file(endpoint);
}

#[tokio::test]
async fn primary_probe_accepts_only_a_definitely_absent_socket() {
    let endpoint = test_endpoint("absent-owner");
    let _ = std::fs::remove_file(&endpoint);

    probe_primary_endpoints(std::slice::from_ref(&endpoint))
        .await
        .unwrap();
}

#[test]
fn capability_gate_distinguishes_old_and_capable_instances() {
    let mut old = test_instance("unused".to_string());
    let error =
        require_capability(old.clone(), super::super::PERSONAL_EXPORT_CAPABILITY).unwrap_err();
    assert_eq!(
        error,
        MissingCapability {
            capability: super::super::PERSONAL_EXPORT_CAPABILITY.to_string()
        }
    );

    old.capabilities
        .push(super::super::PERSONAL_EXPORT_CAPABILITY.to_string());
    assert!(require_capability(old.clone(), super::super::PERSONAL_EXPORT_CAPABILITY).is_ok());
    let sync_error =
        require_capability(old.clone(), super::super::WEB_DAV_SYNC_CAPABILITY).unwrap_err();
    assert_eq!(
        sync_error,
        MissingCapability {
            capability: super::super::WEB_DAV_SYNC_CAPABILITY.to_string()
        }
    );

    old.capabilities
        .push(super::super::WEB_DAV_SYNC_CAPABILITY.to_string());
    assert!(require_capability(old.clone(), super::super::WEB_DAV_SYNC_CAPABILITY).is_ok());

    let server_error =
        require_capability(old.clone(), super::super::OPEN_SUBSONIC_CAPABILITY).unwrap_err();
    assert_eq!(
        server_error,
        MissingCapability {
            capability: super::super::OPEN_SUBSONIC_CAPABILITY.to_string()
        }
    );
    old.capabilities
        .push(super::super::OPEN_SUBSONIC_CAPABILITY.to_string());
    assert!(require_capability(old, super::super::OPEN_SUBSONIC_CAPABILITY).is_ok());
}

#[test]
fn info_rejection_never_reflects_owner_text() {
    let response = RemoteResponse {
        ok: false,
        reason: Some(
            "0123456789abcdef0123456789abcdef\n\u{1b}[31m/private/secret-endpoint".to_string(),
        ),
        message: Some("another owner-controlled field".to_string()),
        status: None,
    };

    let message = info_rejection_message(&response);
    assert_eq!(message, "info_status_rejected");
    assert!(!message.contains("0123456789abcdef0123456789abcdef"));
    assert!(!message.contains("secret-endpoint"));
    assert!(!message.chars().any(char::is_control));
}
