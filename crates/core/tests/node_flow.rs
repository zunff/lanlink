//! End-to-end tests of two nodes over real loopback TCP sockets.

use lanlink_core::*;
use lanlink_core::identity::Identity;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::time::timeout;

struct TestNode {
    handle: NodeHandle,
    events: mpsc::UnboundedReceiver<NodeEvent>,
    identity: Identity,
    id: DeviceId,
}

async fn spawn_with(identity: Identity, name: &str, peers: Vec<PeerConfig>) -> TestNode {
    let id = identity.device_id();
    let (tx, rx) = mpsc::unbounded_channel();
    let mut config = NodeConfig::new(identity.clone(), name, peers);
    config.listen_port = 0;
    config.enable_discovery = false;
    let handle = spawn_node(config, tx).expect("spawn node");
    TestNode {
        handle,
        events: rx,
        identity,
        id,
    }
}

async fn spawn(name: &str, peers: Vec<PeerConfig>) -> TestNode {
    spawn_with(Identity::generate().unwrap(), name, peers).await
}

async fn wait_for<F>(
    rx: &mut mpsc::UnboundedReceiver<NodeEvent>,
    ms: u64,
    what: &str,
    mut pred: F,
) -> NodeEvent
where
    F: FnMut(&NodeEvent) -> bool,
{
    let deadline = tokio::time::Instant::now() + Duration::from_millis(ms);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            panic!("等待事件超时：{what}");
        }
        match timeout(remaining, rx.recv()).await {
            Ok(Some(event)) => {
                if pred(&event) {
                    return event;
                }
            }
            Ok(None) => panic!("事件通道已关闭（等待 {what}）"),
            Err(_) => panic!("等待事件超时：{what}"),
        }
    }
}

async fn listen_port(node: &mut TestNode) -> u16 {
    match wait_for(&mut node.events, 3000, "Listening", |e| {
        matches!(e, NodeEvent::Listening { .. })
    })
    .await
    {
        NodeEvent::Listening { port } => port,
        _ => unreachable!(),
    }
}

fn loopback(port: u16) -> std::net::SocketAddr {
    std::net::SocketAddr::from(([127, 0, 0, 1], port))
}

fn peer_of(identity: &Identity, name: &str) -> PeerConfig {
    PeerConfig {
        device_id: identity.device_id(),
        name: name.to_string(),
        public_key: identity.public_key.clone(),
        last_addr: None,
        paired_at_ms: 1,
        remote_access: None,
    }
}

async fn await_peer_online(node: &mut TestNode, ms: u64) -> (DeviceId, bool, std::net::SocketAddr) {
    let mut saw_pairing_request = false;
    let deadline = tokio::time::Instant::now() + Duration::from_millis(ms);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(!remaining.is_zero(), "等待 PeerOnline 超时");
        match timeout(remaining, node.events.recv()).await {
            Ok(Some(NodeEvent::PeerOnline {
                device_id, addr, ..
            })) => return (device_id, saw_pairing_request, addr),
            Ok(Some(NodeEvent::PairingRequest { .. })) => saw_pairing_request = true,
            Ok(Some(_)) => {}
            Ok(None) => panic!("事件通道已关闭"),
            Err(_) => panic!("等待 PeerOnline 超时"),
        }
    }
}

#[tokio::test]
async fn pairing_requires_local_acceptance_and_then_chat_flows() {
    let mut a = spawn("Windows 台式机", vec![]).await;
    let mut b = spawn("MacBook", vec![]).await;
    let b_port = listen_port(&mut b).await;
    let a_port = listen_port(&mut a).await;

    a.handle.connect(loopback(b_port));

    let request = wait_for(&mut b.events, 5000, "PairingRequest", |e| {
        matches!(e, NodeEvent::PairingRequest { .. })
    })
    .await;
    let conn_id = match request {
        NodeEvent::PairingRequest {
            conn_id,
            device_id,
            name,
            fingerprint,
        } => {
            assert_eq!(device_id, a.id);
            assert_eq!(name, "Windows 台式机");
            assert_eq!(fingerprint, format_fingerprint(&a.id));
            conn_id
        }
        _ => unreachable!(),
    };
    // The initiator is told that it is waiting for the other side's user.
    wait_for(&mut a.events, 3000, "PairingSent", |e| {
        matches!(e, NodeEvent::PairingSent { device_id, .. } if *device_id == b.id)
    })
    .await;
    // No encrypted link may exist before the request is accepted.
    assert!(a.handle.link(&b.id).is_none());
    assert!(b.handle.link(&a.id).is_none());

    b.handle.accept_pairing(conn_id);

    let (a_online, _, a_peer_addr) = await_peer_online(&mut a, 5000).await;
    assert_eq!(a_online, b.id);
    let (b_online, _, b_peer_addr) = await_peer_online(&mut b, 5000).await;
    assert_eq!(b_online, a.id);
    // The responder only sees the initiator's ephemeral TCP source port; the
    // Hello listen_port must still yield the initiator's real listening address.
    assert_eq!(a_peer_addr, loopback(b_port));
    assert_eq!(b_peer_addr, loopback(a_port));

    // The initiator saved the peer with the authenticated public key.
    let a_link = a.handle.link(&b.id).expect("A link to B");
    let b_link = b.handle.link(&a.id).expect("B link to A");
    assert_eq!(a_link.peer_id, b.id);
    assert_eq!(b_link.peer_id, a.id);

    let conv = Conversation::direct(&a.id, &b.id, "MacBook", now_ms());
    let message = ChatMessage::new_text(&conv.id, &a.id, "Windows 台式机", "你好，Mac！");
    a_link
        .send(&WireMessage::Chat {
            conversation: conv.clone(),
            message: message.clone(),
        })
        .await
        .unwrap();

    let received = wait_for(&mut b.events, 5000, "Chat", |e| {
        matches!(e, NodeEvent::Message { .. })
    })
    .await;
    match received {
        NodeEvent::Message {
            from,
            message:
                WireMessage::Chat {
                    conversation,
                    message: got,
                },
        } => {
            assert_eq!(from, a.id);
            assert_eq!(conversation.id, conv.id);
            assert_eq!(got.id, message.id);
            assert_eq!(got.body, MessageBody::Text("你好，Mac！".to_string()));
        }
        other => panic!("unexpected event: {other:?}"),
    }

    b_link
        .send(&WireMessage::ChatAck {
            conversation_id: conv.id.clone(),
            message_id: message.id.clone(),
        })
        .await
        .unwrap();
    wait_for(&mut a.events, 5000, "ChatAck", |e| {
        matches!(e, NodeEvent::Message { message: WireMessage::ChatAck { message_id, .. }, .. } if *message_id == message.id)
    })
    .await;

    // A large binary payload (a JPEG frame in production) travels through the
    // same encrypted link and arrives byte-for-byte intact.
    let jpeg = vec![0x5Au8; 200_000];
    a_link
        .send(&WireMessage::VideoFrame {
            session_id: "session-1".to_string(),
            seq: 7,
            width: 1600,
            height: 900,
            jpeg: jpeg.clone(),
        })
        .await
        .unwrap();
    let frame_event = wait_for(&mut b.events, 5000, "VideoFrame", |e| {
        matches!(
            e,
            NodeEvent::Message { message: WireMessage::VideoFrame { .. }, .. }
        )
    })
    .await;
    match frame_event {
        NodeEvent::Message { message: WireMessage::VideoFrame { session_id, seq, jpeg: got, width, height }, .. } => {
            assert_eq!(session_id, "session-1");
            assert_eq!(seq, 7);
            assert_eq!((width, height), (1600, 900));
            assert_eq!(got, jpeg);
        }
        _ => unreachable!(),
    }

    // Unpairing closes both ends and removes trust on the other side too.
    a.handle.unpair(&b.id);
    wait_for(&mut a.events, 3000, "A PeerUnpaired", |e| {
        matches!(e, NodeEvent::PeerUnpaired { device_id, .. } if *device_id == b.id)
    })
    .await;
    wait_for(&mut b.events, 5000, "B PeerUnpaired", |e| {
        matches!(e, NodeEvent::PeerUnpaired { device_id, .. } if *device_id == a.id)
    })
    .await;
    assert!(a.handle.link(&b.id).is_none());
    assert!(b.handle.link(&a.id).is_none());
}

#[tokio::test]
async fn paired_peers_auto_accept_and_simultaneous_dials_converge() {
    let id_a = Identity::generate().unwrap();
    let id_b = Identity::generate().unwrap();
    let mut a = spawn_with(id_a.clone(), "A", vec![peer_of(&id_b, "B")]).await;
    let mut b = spawn_with(id_b.clone(), "B", vec![peer_of(&id_a, "A")]).await;
    let a_port = listen_port(&mut a).await;
    let b_port = listen_port(&mut b).await;

    // Both sides dial at the same time: two TCP connections get established.
    a.handle.connect(loopback(b_port));
    b.handle.connect(loopback(a_port));

    let (a_online, a_saw_request, a_peer_addr) = await_peer_online(&mut a, 8000).await;
    assert_eq!(a_online, id_b.device_id());
    assert!(!a_saw_request, "already paired peers must not prompt");
    assert_eq!(a_peer_addr, loopback(b_port));
    let (b_online, b_saw_request, b_peer_addr) = await_peer_online(&mut b, 8000).await;
    assert_eq!(b_online, id_a.device_id());
    assert!(!b_saw_request, "already paired peers must not prompt");
    assert_eq!(b_peer_addr, loopback(a_port));

    // Let the duplicate-resolution settle, then confirm the surviving
    // connection works in both directions.
    tokio::time::sleep(Duration::from_millis(400)).await;
    let a_link = a.handle.link(&id_b.device_id()).expect("A retains a link");
    let b_link = b.handle.link(&id_a.device_id()).expect("B retains a link");
    a_link
        .send(&WireMessage::Ping { nonce: 11 })
        .await
        .expect("ping over surviving connection");
    wait_for(&mut b.events, 5000, "Ping on B", |e| {
        matches!(e, NodeEvent::Message { message: WireMessage::Ping { nonce: 11 }, .. })
    })
    .await;
    b_link
        .send(&WireMessage::Pong { nonce: 11 })
        .await
        .expect("pong over surviving connection");
    wait_for(&mut a.events, 5000, "Pong on A", |e| {
        matches!(e, NodeEvent::Message { message: WireMessage::Pong { nonce: 11 }, .. })
    })
    .await;
    // A second round after more settling catches a half-closed survivor.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let a_link = a.handle.link(&id_b.device_id()).expect("A link still alive");
    a_link
        .send(&WireMessage::Ping { nonce: 22 })
        .await
        .expect("second ping");
    wait_for(&mut b.events, 5000, "second Ping on B", |e| {
        matches!(e, NodeEvent::Message { message: WireMessage::Ping { nonce: 22 }, .. })
    })
    .await;
}

#[tokio::test]
async fn trusted_peer_can_reconnect_after_our_peer_list_was_lost() {
    // A has no record of B, but B still trusts A. A dials B: B accepts
    // automatically (it knows A), then A learns B from PairAccept.
    let id_a = Identity::generate().unwrap();
    let id_b = Identity::generate().unwrap();
    let mut a = spawn_with(id_a.clone(), "A", vec![]).await;
    let mut b = spawn_with(id_b.clone(), "B", vec![peer_of(&id_a, "A")]).await;
    let b_port = listen_port(&mut b).await;
    let _ = listen_port(&mut a).await;

    a.handle.connect(loopback(b_port));
    let (a_online, _, _) = await_peer_online(&mut a, 5000).await;
    assert_eq!(a_online, id_b.device_id());
    let (b_online, b_saw_request, _) = await_peer_online(&mut b, 5000).await;
    assert_eq!(b_online, id_a.device_id());
    assert!(!b_saw_request);
}

#[tokio::test]
async fn background_reconnect_eof_for_paired_peer_is_not_a_pairing_rejection() {
    // A trusts B and remembers an address that still completes the Noise
    // handshake and reads A's PairRequest, but hangs up before PairAccept.
    // This is a background reconnect of an already-paired peer, not a failed
    // first-time pairing: it must not surface as PairingRejected / a toast.
    use lanlink_core::transport::{encode_message, handshake, Role};

    let id_a = Identity::generate().unwrap();
    let id_b = Identity::generate().unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let fake_addr = listener.local_addr().unwrap();
    let fake_id_b = id_b.clone();
    let fake = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (mut rd, mut wr) = stream.into_split();
        let channel = handshake(&fake_id_b, Role::Responder, &mut rd, &mut wr)
            .await
            .expect("fake trusted peer handshake");
        let hello = WireMessage::Hello {
            protocol: PROTOCOL_VERSION,
            device_id: fake_id_b.device_id(),
            name: "B".to_string(),
            listen_port: fake_addr.port(),
        };
        let hello = encode_message(&hello).unwrap();
        channel.write_logical(&mut wr, &hello).await.unwrap();
        let _a_hello = channel.read_logical(&mut rd).await.unwrap();
        let _pair_request = channel.read_logical(&mut rd).await.unwrap();
        drop(channel);
        drop(rd);
        drop(wr);
    });

    let mut a = spawn_with(
        id_a,
        "A",
        vec![PeerConfig {
            device_id: id_b.device_id(),
            name: "B".to_string(),
            public_key: id_b.public_key.clone(),
            last_addr: Some(fake_addr),
            paired_at_ms: 1,
            remote_access: None,
        }],
    )
    .await;
    let _ = listen_port(&mut a).await;
    timeout(Duration::from_secs(5), fake)
        .await
        .expect("fake peer timed out")
        .expect("fake peer task");
    tokio::time::sleep(Duration::from_millis(200)).await;
    while let Ok(event) = a.events.try_recv() {
        assert!(
            !matches!(event, NodeEvent::PairingRejected { .. }),
            "background reconnect of an already-paired peer must stay silent, got {event:?}"
        );
    }
}
