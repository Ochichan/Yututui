use super::*;
use interprocess::local_socket::ListenerOptions;
use interprocess::local_socket::tokio::Listener;
use tokio::io::AsyncBufReadExt;

fn test_instance(endpoint: String, token: &str) -> InstanceFile {
    InstanceFile {
        app_pid: std::process::id(),
        endpoint,
        token: token.to_string(),
        created_unix: 1,
        mode: InstanceMode::Daemon,
        protocol_version: PROTOCOL_VERSION,
        capabilities: vec!["events-v8".to_string()],
        host_terminal: None,
    }
}

fn bind(endpoint: &str) -> Listener {
    let _ = std::fs::remove_file(endpoint);
    let name = endpoint.to_fs_name::<GenericFilePath>().unwrap();
    ListenerOptions::new().name(name).create_tokio().unwrap()
}

async fn serve_hello(listener: Listener, ack: HelloAck) {
    let conn = listener.accept().await.unwrap();
    let mut reader = BufReader::new(&conn);
    let mut hello_line = String::new();
    reader.read_line(&mut hello_line).await.unwrap();
    let hello: crate::remote::proto::HelloRequest = serde_json::from_str(&hello_line).unwrap();
    assert!(hello.hello.queue_deltas);
    let mut w = &conn;
    let mut buf = serde_json::to_vec(&ack).unwrap();
    buf.push(b'\n');
    w.write_all(&buf).await.unwrap();
    w.flush().await.unwrap();
    let _ = tokio::time::timeout(
        Duration::from_millis(50),
        reader.read_line(&mut String::new()),
    )
    .await;
}

#[tokio::test]
async fn hello_handshake_succeeds() {
    let endpoint = crate::test_util::isolated_socket_path("gw-ok");
    let listener = bind(&endpoint);
    let ack = HelloAck {
        ok: true,
        version: 8,
        session_id: 1,
        capabilities: vec!["events-v8".to_string()],
        owner_mode: InstanceMode::Daemon,
        reason: None,
    };
    let server = tokio::spawn(serve_hello(listener, ack));
    let result = connect_and_hello(test_instance(endpoint.clone(), "tok")).await;
    server.abort();
    let _ = std::fs::remove_file(&endpoint);
    let (_conn, ack) = result.expect("handshake should succeed");
    assert_eq!(ack.version, 8);
    assert!(ack.capabilities.contains(&"events-v8".to_string()));
}

#[tokio::test]
async fn hello_rejection_surfaces_the_reason() {
    let endpoint = crate::test_util::isolated_socket_path("gw-bad");
    let listener = bind(&endpoint);
    let ack = HelloAck {
        ok: false,
        version: 8,
        session_id: 0,
        capabilities: vec![],
        owner_mode: InstanceMode::Daemon,
        reason: Some("bad_token".to_string()),
    };
    let server = tokio::spawn(serve_hello(listener, ack));
    let err = connect_and_hello(test_instance(endpoint.clone(), "wrong"))
        .await
        .unwrap_err();
    server.abort();
    let _ = std::fs::remove_file(&endpoint);
    assert_eq!(err, "bad_token");
}

#[tokio::test]
async fn missing_core_is_reported() {
    let err = connect_and_hello(test_instance(
        crate::test_util::isolated_socket_path("gw-nope"),
        "tok",
    ))
    .await
    .unwrap_err();
    assert_eq!(err, "connect_failed");
}

async fn accept_one_line(listener: Listener) -> String {
    let conn = listener.accept().await.unwrap();
    let mut reader = BufReader::new(&conn);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    line
}

async fn connect(endpoint: &str) -> Stream {
    let name = endpoint.to_fs_name::<GenericFilePath>().unwrap();
    Stream::connect(name).await.unwrap()
}

#[tokio::test]
async fn forward_cmd_translates_and_rewrites_the_id() {
    let endpoint = crate::test_util::isolated_socket_path("gw-fwd");
    let listener = bind(&endpoint);
    let server = tokio::spawn(accept_one_line(listener));
    let conn = connect(&endpoint).await;

    let env = OutEnvelope {
        v: 1,
        id: Some(99),
        page_id: Some("test-page".to_string()),
        request_id: Some("gui:test-page:99".to_string()),
        kind: OutKind::Cmd,
        name: "seek_to".to_string(),
        payload: serde_json::json!({ "ms": 1234 }),
    };
    let mut next_id = 5u64;
    let mut pending = HashMap::new();
    let reason = forward_command(
        &conn,
        env,
        &mut next_id,
        &mut pending,
        &|_| {},
        "test-gateway",
    )
    .await;
    assert!(reason.is_none(), "a good write must not end the session");

    let line = server.await.unwrap();
    let _ = std::fs::remove_file(&endpoint);
    let frame: ClientFrame = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(
        frame.id, 5,
        "wire id is session-allocated, not the frontend's 99"
    );
    assert_eq!(
        frame.op,
        ClientOp::Command(RemoteCommand::SeekTo { ms: 1234 })
    );
    assert_eq!(
        frame.request_id.as_deref(),
        Some("page:test-page:gui:test-page:99")
    );
    assert_eq!(frame.page_id.as_deref(), Some("test-page"));
    assert_eq!(next_id, 6, "id counter advanced");
    assert_eq!(
        pending.get(&5),
        Some(&FrontendCorrelation {
            page_id: Some("test-page".to_string()),
            id: 99,
            mutation: true,
            req: false,
        })
    );
}

#[tokio::test]
async fn forward_req_records_the_reply_correlation() {
    let endpoint = crate::test_util::isolated_socket_path("gw-req");
    let listener = bind(&endpoint);
    let server = tokio::spawn(accept_one_line(listener));
    let conn = connect(&endpoint).await;

    let env = OutEnvelope {
        v: 1,
        id: Some(77),
        page_id: None,
        request_id: None,
        kind: OutKind::Req,
        name: "status".to_string(),
        payload: serde_json::Value::Null,
    };
    let mut next_id = 1u64;
    let mut pending = HashMap::new();
    forward_command(
        &conn,
        env,
        &mut next_id,
        &mut pending,
        &|_| {},
        "test-gateway",
    )
    .await;

    let line = server.await.unwrap();
    let _ = std::fs::remove_file(&endpoint);
    let frame: ClientFrame = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(frame.id, 1);
    assert_eq!(frame.request_id.as_deref(), Some("test-gateway:client:77"));
    assert_eq!(frame.op, ClientOp::Command(RemoteCommand::Status));
    assert_eq!(
        pending.get(&1),
        Some(&FrontendCorrelation {
            page_id: None,
            id: 77,
            mutation: false,
            req: true,
        })
    );
}

#[test]
fn queue_updates_expand_for_native_and_page_clients_and_reject_gaps() {
    use crate::remote::proto::{QueueDelta, QueueModel};
    let track = serde_json::from_value(serde_json::json!({
        "video_id":"v1", "title":"A", "artist":"B", "source":"youtube"
    }))
    .unwrap();
    let origin = QueueModel {
        rev: 11,
        items: vec![track],
    };
    let target = QueueModel {
        rev: 15,
        items: vec![origin.items[0].clone(); 2],
    };
    let delta = PushEvent::QueueDelta {
        delta: QueueDelta::between(&origin, &target).unwrap(),
    };
    let mut base = None;
    assert!(expand_queue_event(Topic::Queue, delta.clone(), &mut base).is_none());
    let snapshot = PushEvent::QueueSnapshot { model: origin };
    assert_eq!(
        expand_queue_event(Topic::Queue, snapshot.clone(), &mut base),
        Some(snapshot)
    );
    assert!(expand_queue_event(Topic::Player, delta.clone(), &mut base).is_none());
    let expanded = expand_queue_event(Topic::Queue, delta.clone(), &mut base).unwrap();
    assert_eq!(
        expanded,
        PushEvent::QueueSnapshot {
            model: target.clone()
        }
    );
    assert!(expand_queue_event(Topic::Queue, delta, &mut base).is_none());
    assert_eq!(base, Some(target));
}
