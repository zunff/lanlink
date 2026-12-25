//! Developer helper: generate a synthetic LanLink profile (one paired peer,
//! a seeded chat history including an expired file message) for quick visual
//! smoke tests of the chat/message rendering.
//!
//! Usage: `cargo run -p lanlink-app --example mkprofile -- <data-dir>`

use lanlink_core::now_ms;
use lanlink_core::store::Store;
use lanlink_core::{
    ChatMessage, Conversation, DeliveryState, MessageBody, PeerConfig,
};

fn push_text(
    store: &mut Store,
    cid: &str,
    self_id: &str,
    peer_id: &str,
    peer_name: &str,
    i: &mut u64,
    base: u64,
    from_me: bool,
    body: &str,
    state: DeliveryState,
) {
    *i += 1;
    let mut m = ChatMessage::new_text(
        cid,
        if from_me { self_id } else { peer_id },
        if from_me { "DESKTOP-UI" } else { peer_name },
        body,
    );
    m.id = format!("seed-{i}");
    m.timestamp_ms = base.saturating_sub((30 - *i) * 60_000);
    m.state = state;
    store.push_message(m);
}

fn main() {
    let Some(dir) = std::env::args().nth(1) else {
        eprintln!("usage: mkprofile <data-dir>");
        std::process::exit(2);
    };
    let mut store = Store::open_in(&dir).expect("open profile");
    let self_id = store.identity.device_id();
    let peer_id = "0123456789abcdef".to_string();
    let peer_name = "书房 MacBook";
    let peer = PeerConfig {
        device_id: peer_id.clone(),
        name: peer_name.to_string(),
        public_key: "00".repeat(32),
        // Unreachable local port: background dials fail quickly and quietly.
        last_addr: Some("127.0.0.1:47822".parse().unwrap()),
        paired_at_ms: now_ms(),
        remote_access: None,
    };
    store.peers.clear();
    store.upsert_peer(peer);
    store.conversations.clear();
    store.messages.clear();

    let conv = Conversation::direct(&self_id, &peer_id, peer_name, now_ms());
    let cid = conv.id.clone();
    store.add_conversation(conv);
    store.settings.name = "DESKTOP-UI".to_string();

    let t = now_ms();
    let mut i = 0u64;
    push_text(&mut store, &cid, &self_id, &peer_id, peer_name, &mut i, t, false, "晚上好！到家了吗？", DeliveryState::Delivered);
    push_text(&mut store, &cid, &self_id, &peer_id, peer_name, &mut i, t, true, "刚到，正在连家里的 Wi-Fi。", DeliveryState::Delivered);
    push_text(&mut store, &cid, &self_id, &peer_id, peer_name, &mut i, t, false, "那正好，帮我看看这份季度报告有没有问题。", DeliveryState::Delivered);
    push_text(
        &mut store, &cid, &self_id, &peer_id, peer_name, &mut i, t, false,
        "文件已经发你了，重点看第三页的数据和最后的结论。\n\n另外：明天上午十点开个短会，记得把投影仪也准备好。",
        DeliveryState::Delivered,
    );
    // A completed-looking file message whose in-memory state is gone (expired).
    {
        i += 1;
        let mut m = ChatMessage::new_text(&cid, &peer_id, peer_name, "");
        m.id = format!("seed-{i}");
        m.timestamp_ms = t.saturating_sub((30 - i) * 60_000);
        m.body = MessageBody::File {
            transfer_id: "expired-transfer-0001".to_string(),
            name: "2026年第四季度经营分析报告（终稿）.pdf".to_string(),
            size: 2_451_234,
        };
        m.state = DeliveryState::Delivered;
        store.push_message(m);
    }
    push_text(&mut store, &cid, &self_id, &peer_id, peer_name, &mut i, t, true, "收到，我吃完晚饭就看。", DeliveryState::Delivered);
    push_text(&mut store, &cid, &self_id, &peer_id, peer_name, &mut i, t, true, "另外这是还没发出去的草稿消息，应该显示「发送中…」。", DeliveryState::Pending);
    push_text(&mut store, &cid, &self_id, &peer_id, peer_name, &mut i, t, true, "这条模拟发送失败的情况。", DeliveryState::Failed);

    store.save_all().expect("save profile");
    println!("seeded profile at {dir}; self_id={self_id}; conv={cid}");
}
