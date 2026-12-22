//! End-to-end checks for the LocalSend compatibility bridge.
//!
//! These tests run a real LocalSend HTTPS server on loopback. They do not
//! require a phone: the "iPhone" side is the same `localsend-rs` client/server
//! code that speaks the public protocol. Actual iOS LocalSend should still be
//! checked once on a LAN before shipping.

use lanlink_core::localsend::{spawn_localsend, LocalSendConfig, LocalSendEvent, LocalSendHandle};
use localsend_rs::{
    build_file_metadata, sha256_from_file, DeviceInfo, DeviceType, LocalSendClient,
    LocalSendServer, Protocol, TlsTrustPolicy,
};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use tokio::sync::mpsc;

const WAIT: Duration = Duration::from_secs(15);

async fn next_event(rx: &mut mpsc::UnboundedReceiver<LocalSendEvent>) -> LocalSendEvent {
    tokio::time::timeout(WAIT, rx.recv())
        .await
        .expect("timed out waiting for a LocalSend event")
        .expect("LocalSend event channel closed")
}

async fn wait_ready(rx: &mut mpsc::UnboundedReceiver<LocalSendEvent>) -> (u16, String) {
    loop {
        match next_event(rx).await {
            LocalSendEvent::Ready { port, fingerprint } => return (port, fingerprint),
            LocalSendEvent::Error { message } => panic!("LocalSend service failed: {message}"),
            _ => {}
        }
    }
}

fn device_at(alias: &str, port: u16, fingerprint: &str) -> DeviceInfo {
    DeviceInfo {
        alias: alias.to_string(),
        version: "2.1".to_string(),
        device_model: Some("Mock iPhone".to_string()),
        device_type: Some(DeviceType::Mobile),
        fingerprint: fingerprint.to_string(),
        port,
        protocol: Protocol::Https,
        download: false,
        ip: Some("127.0.0.1".to_string()),
    }
}

async fn start_service(
    root: &Path,
) -> (
    LocalSendHandle,
    mpsc::UnboundedReceiver<LocalSendEvent>,
    u16,
    String,
) {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let handle = spawn_localsend(
        LocalSendConfig {
            alias: "LanLink Test".to_string(),
            port: 0,
            download_dir: root.join("downloads"),
            identity_dir: root.join("identity"),
        },
        tx,
    )
    .expect("spawn LocalSend service");
    let (port, fingerprint) = wait_ready(&mut rx).await;
    (handle, rx, port, fingerprint)
}

/// A LocalSend peer offers a file to LanLink. LanLink must ask first
/// (IncomingRequest), then save and checksum the bytes after respond(true).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn localsend_incoming_requires_consent_and_saves_file() {
    let root = tempfile::tempdir().expect("tempdir");
    let (handle, mut rx, port, fingerprint) = start_service(root.path()).await;

    let source_dir = root.path().join("source");
    std::fs::create_dir_all(&source_dir).unwrap();
    let source = source_dir.join("hello-from-iphone.txt");
    std::fs::write(&source, b"hello through LocalSend").unwrap();

    let mut metadata = build_file_metadata(&source).await.unwrap();
    metadata.sha256 = Some(sha256_from_file(&source).await.unwrap());
    let file_id = metadata.id.clone();
    let mut files = HashMap::new();
    files.insert(file_id.clone(), metadata.clone());

    let sender = device_at("Mock iPhone", 51000, &"a".repeat(64));
    let client =
        LocalSendClient::with_trust_policy(sender, TlsTrustPolicy::new([fingerprint.clone()]))
            .expect("trusted LocalSend client");
    let target = device_at("LanLink Test", port, &fingerprint);
    let prepare_client = client.clone();
    let prepare_target = target.clone();
    let prepare_files = files.clone();
    let pending = tokio::spawn(async move {
        prepare_client
            .prepare_upload(&prepare_target, prepare_files, None)
            .await
    });

    // The server must not auto-accept. It emits a request and waits for the
    // UI/consumer to answer.
    let (request_id, offered) = loop {
        match next_event(&mut rx).await {
            LocalSendEvent::IncomingRequest {
                request_id,
                sender,
                files,
            } => {
                assert_eq!(sender.alias, "Mock iPhone");
                assert_eq!(files.len(), 1);
                assert_eq!(files[0].name, "hello-from-iphone.txt");
                assert_eq!(files[0].size, metadata.size);
                break (request_id, files);
            }
            // With the default multi-threaded test runner the other test's
            // service may announce itself while we wait. Presence events are
            // harmless; keep waiting for our own offer.
            _ => {}
        }
    };
    assert_eq!(offered[0].name, "hello-from-iphone.txt");
    handle.respond(request_id, true);

    let prepared = pending
        .await
        .expect("prepare task")
        .expect("prepare-upload after accepting");
    assert!(!prepared.session_id.as_str().is_empty());
    let token = prepared.files.get(&file_id).expect("accepted file token");
    client
        .upload_file(
            &target,
            &prepared.session_id,
            &file_id,
            token,
            &source,
            None,
        )
        .await
        .expect("upload accepted file");

    let received = loop {
        match next_event(&mut rx).await {
            LocalSendEvent::FileReceived {
                file_name,
                path,
                size,
                sender,
            } => break (file_name, path, size, sender),
            _ => {}
        }
    };
    assert_eq!(received.0, "hello-from-iphone.txt");
    assert_eq!(received.2, metadata.size);
    assert_eq!(received.3, "Mock iPhone");
    assert_eq!(
        std::fs::read(&received.1).unwrap(),
        b"hello through LocalSend"
    );
    assert!(received.1.starts_with(root.path().join("downloads")));

    handle.shutdown();
}

/// LanLink sends a file to a LocalSend receiver. This exercises our outgoing
/// client path: SHA-256 metadata, pinned self-signed HTTPS, progress and the
/// final saved bytes on the receiving side.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn localsend_outgoing_uploads_file_to_receiver() {
    let root = tempfile::tempdir().expect("tempdir");
    let (handle, mut rx, _port, _fingerprint) = start_service(root.path()).await;

    let receive_dir = root.path().join("peer-received");
    std::fs::create_dir_all(&receive_dir).unwrap();
    let (mut peer, _peer_events) = LocalSendServer::builder()
        .alias("Mock iPhone")
        .port(0)
        .save_dir(&receive_dir)
        .protocol(Protocol::Https)
        .auto_accept(true)
        .build()
        .await
        .expect("start mock LocalSend receiver");
    let mut target = peer.device().clone();
    target.ip = Some("127.0.0.1".to_string());
    let target = DeviceInfo {
        device_type: Some(DeviceType::Mobile),
        device_model: Some("Mock iPhone".to_string()),
        ..target
    };

    let source_dir = root.path().join("source");
    std::fs::create_dir_all(&source_dir).unwrap();
    let source = source_dir.join("hello-from-pc.bin");
    let payload: Vec<u8> = (0..(256 * 1024u32)).flat_map(|n| n.to_le_bytes()).collect();
    std::fs::write(&source, &payload).unwrap();

    let send_id = handle.send_files(target, vec![source]);

    let mut saw_started = false;
    let mut saw_progress = false;
    loop {
        match next_event(&mut rx).await {
            LocalSendEvent::SendStarted {
                send_id: id,
                file_count,
                total_bytes,
                ..
            } => {
                assert_eq!(id, send_id);
                assert_eq!(file_count, 1);
                assert_eq!(total_bytes, payload.len() as u64);
                saw_started = true;
            }
            LocalSendEvent::SendProgress {
                send_id: id,
                bytes_sent,
                total_bytes,
                ..
            } => {
                assert_eq!(id, send_id);
                assert!(bytes_sent <= total_bytes);
                saw_progress = true;
            }
            LocalSendEvent::SendDone {
                send_id: id,
                uploaded,
                skipped,
                ..
            } => {
                assert_eq!(id, send_id);
                assert_eq!(uploaded, 1);
                assert_eq!(skipped, 0);
                break;
            }
            LocalSendEvent::SendFailed { error, .. } => panic!("send failed: {error}"),
            _ => {}
        }
    }
    assert!(saw_started, "SendStarted was not emitted");
    assert!(saw_progress, "SendProgress was not emitted");

    let saved = receive_dir.join("hello-from-pc.bin");
    let mut ok = false;
    for _ in 0..50 {
        if saved.exists() && std::fs::read(&saved).map(|b| b == payload).unwrap_or(false) {
            ok = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        ok,
        "receiver did not save the expected bytes at {}",
        saved.display()
    );
    peer.stop().await;
    handle.shutdown();
}

/// A LocalSend text message is a one-item offer whose `preview` contains the
/// whole text. After the user accepts, the service surfaces TextReceived
/// instead of writing a file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn localsend_text_message_is_surfaced_after_consent() {
    let root = tempfile::tempdir().expect("tempdir");
    let (handle, mut rx, port, fingerprint) = start_service(root.path()).await;

    let message = "你好，来自 LocalSend 的文字消息";
    let file_id = localsend_rs::FileId::new();
    let metadata = localsend_rs::FileMetadata {
        id: file_id.clone(),
        file_name: format!("{}.txt", file_id.as_str()),
        size: message.len() as u64,
        file_type: "text/plain".to_string(),
        sha256: None,
        preview: Some(message.to_string()),
        metadata: None,
    };
    let mut files = HashMap::new();
    files.insert(file_id, metadata);
    let sender = device_at("Mock iPhone", 51001, &"b".repeat(64));
    let client =
        LocalSendClient::with_trust_policy(sender, TlsTrustPolicy::new([fingerprint.clone()]))
            .expect("trusted LocalSend client");
    let target = device_at("LanLink Test", port, &fingerprint);
    let pending = tokio::spawn(async move { client.prepare_upload(&target, files, None).await });

    loop {
        match next_event(&mut rx).await {
            LocalSendEvent::IncomingRequest { request_id, .. } => {
                handle.respond(request_id, true);
                break;
            }
            _ => {}
        }
    }
    let response = pending.await.unwrap().expect("message prepare-upload");
    assert!(response.session_id.as_str().is_empty());

    let got = loop {
        match next_event(&mut rx).await {
            LocalSendEvent::TextReceived { sender, text } => break (sender, text),
            _ => {}
        }
    };
    assert_eq!(got.0, "Mock iPhone");
    assert_eq!(got.1, message);
    assert!(std::fs::read_dir(root.path().join("downloads"))
        .map(|mut entries| entries.next().is_none())
        .unwrap_or(false));
    handle.shutdown();
}

#[test]
fn device_type_labels_are_stable() {
    let mut device = DeviceInfo::new("x".into(), 1, Protocol::Http);
    device.device_type = Some(DeviceType::Mobile);
    assert_eq!(lanlink_core::localsend::device_type_label(&device), "手机");
    device.device_type = Some(DeviceType::Desktop);
    assert_eq!(lanlink_core::localsend::device_type_label(&device), "电脑");
}
