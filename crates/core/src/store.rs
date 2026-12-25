//! Small JSON-file persistence layer.
//!
//! Two personal devices do not need a database: the whole state is a few JSON
//! documents written atomically. The UI owns all mutation and calls the
//! `save_*` methods after changing fields.

use crate::identity::Identity;
use crate::protocol::{now_ms, ChatMessage, Conversation, DeliveryState, PeerConfig, Settings};
use anyhow::{Context, Result};
use directories::{BaseDirs, UserDirs};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const IDENTITY_FILE: &str = "identity.json";
const SETTINGS_FILE: &str = "settings.json";
const PEERS_FILE: &str = "peers.json";
const STATE_FILE: &str = "state.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct StateFile {
    #[serde(default)]
    conversations: Vec<Conversation>,
    #[serde(default)]
    messages: Vec<ChatMessage>,
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => {
            // Tolerate a UTF-8 BOM (Windows PowerShell 5.1's `Set-Content -Encoding UTF8`
            // writes one, and users may hand-edit these files).
            let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&bytes);
            let value = serde_json::from_slice(bytes)
                .with_context(|| format!("解析 {} 失败", path.display()))?;
            Ok(Some(value))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).with_context(|| format!("读取 {} 失败", path.display())),
    }
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value).context("序列化状态失败")?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &bytes).with_context(|| format!("写入 {} 失败", tmp.display()))?;
    // std::fs::rename replaces the destination atomically on both Windows and Unix.
    fs::rename(&tmp, path).with_context(|| format!("替换 {} 失败", path.display()))?;
    Ok(())
}

fn hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "LanLink 设备".to_string())
}

/// All persistent application state. Public fields are intentionally mutable:
/// the egui app is the single writer and saves after each logical change.
#[derive(Clone, Debug)]
pub struct Store {
    pub dir: PathBuf,
    pub identity: Identity,
    pub settings: Settings,
    pub peers: Vec<PeerConfig>,
    pub conversations: Vec<Conversation>,
    pub messages: Vec<ChatMessage>,
}

impl Store {
    /// `%APPDATA%\LanLink` on Windows, `~/Library/Application Support/LanLink`
    /// on macOS, `$XDG_DATA_HOME/lanlink` (or `~/.local/share/lanlink`) on Linux.
    pub fn default_dir() -> PathBuf {
        BaseDirs::new()
            .map(|b| b.data_dir().join("LanLink"))
            .unwrap_or_else(|| PathBuf::from(".lanlink"))
    }

    /// Opens the default data directory. `LANLINK_DATA_DIR` overrides it,
    /// which is handy for development, tests and running a second profile on
    /// one machine.
    pub fn open() -> Result<Self> {
        if let Ok(dir) = std::env::var("LANLINK_DATA_DIR") {
            if !dir.trim().is_empty() {
                return Self::open_in(dir);
            }
        }
        Self::open_in(Self::default_dir())
    }

    pub fn open_in(dir: impl AsRef<Path>) -> Result<Self> {
        let dir = dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir).with_context(|| format!("创建数据目录 {} 失败", dir.display()))?;

        let identity_path = dir.join(IDENTITY_FILE);
        let identity = match read_json::<Identity>(&identity_path)? {
            Some(identity) => {
                // Fail early on a corrupted identity instead of producing an
                // empty device id later.
                identity.public_bytes()?;
                identity.private_bytes()?;
                identity
            }
            None => {
                let identity = Identity::generate()?;
                write_json_atomic(&identity_path, &identity)?;
                identity
            }
        };

        let settings_path = dir.join(SETTINGS_FILE);
        let settings = match read_json::<Settings>(&settings_path)? {
            Some(settings) => settings,
            None => {
                let settings = Settings {
                    name: hostname(),
                    ..Settings::default()
                };
                write_json_atomic(&settings_path, &settings)?;
                settings
            }
        };

        let peers: Vec<PeerConfig> = read_json(&dir.join(PEERS_FILE))?.unwrap_or_default();
        let state: StateFile = read_json(&dir.join(STATE_FILE))?.unwrap_or_default();

        Ok(Self {
            dir,
            identity,
            settings,
            peers,
            conversations: state.conversations,
            messages: state.messages,
        })
    }

    pub fn save_settings(&self) -> Result<()> {
        write_json_atomic(&self.dir.join(SETTINGS_FILE), &self.settings)
    }

    pub fn save_peers(&self) -> Result<()> {
        write_json_atomic(&self.dir.join(PEERS_FILE), &self.peers)
    }

    pub fn save_state(&self) -> Result<()> {
        let state = StateFile {
            conversations: self.conversations.clone(),
            messages: self.messages.clone(),
        };
        write_json_atomic(&self.dir.join(STATE_FILE), &state)
    }

    pub fn save_all(&self) -> Result<()> {
        self.save_settings()?;
        self.save_peers()?;
        self.save_state()
    }

    // ---- peers ----------------------------------------------------------

    pub fn peer(&self, device_id: &str) -> Option<&PeerConfig> {
        self.peers.iter().find(|p| p.device_id == device_id)
    }

    /// Insert a new peer or update the matching one (keyed by device id).
    pub fn upsert_peer(&mut self, peer: PeerConfig) {
        if let Some(existing) = self
            .peers
            .iter_mut()
            .find(|p| p.device_id == peer.device_id)
        {
            *existing = peer;
        } else {
            self.peers.push(peer);
        }
    }

    pub fn remove_peer(&mut self, device_id: &str) -> Option<PeerConfig> {
        let idx = self.peers.iter().position(|p| p.device_id == device_id)?;
        Some(self.peers.remove(idx))
    }

    // ---- conversations ---------------------------------------------------

    pub fn conversation(&self, id: &str) -> Option<&Conversation> {
        self.conversations.iter().find(|c| c.id == id)
    }

    /// Adds the conversation if unknown. Returns `true` when it was inserted.
    pub fn add_conversation(&mut self, conversation: Conversation) -> bool {
        if self.conversations.iter().any(|c| c.id == conversation.id) {
            false
        } else {
            self.conversations.push(conversation);
            true
        }
    }

    /// Conversations ordered by their latest message, falling back to creation time.
    pub fn sorted_conversations(&self) -> Vec<&Conversation> {
        let mut list: Vec<&Conversation> = self.conversations.iter().collect();
        list.sort_by_key(|c| {
            let latest = self
                .messages
                .iter()
                .filter(|m| m.conversation_id == c.id)
                .map(|m| m.timestamp_ms)
                .max()
                .unwrap_or(0);
            std::cmp::Reverse((latest.max(c.created_at_ms), c.created_at_ms))
        });
        list
    }

    pub fn messages_for(&self, conversation_id: &str) -> Vec<&ChatMessage> {
        self.messages
            .iter()
            .filter(|m| m.conversation_id == conversation_id)
            .collect()
    }

    pub fn last_message_for(&self, conversation_id: &str) -> Option<&ChatMessage> {
        self.messages
            .iter()
            .filter(|m| m.conversation_id == conversation_id)
            .max_by_key(|m| m.timestamp_ms)
    }

    // ---- messages ---------------------------------------------------------

    pub fn message(&self, id: &str) -> Option<&ChatMessage> {
        self.messages.iter().find(|m| m.id == id)
    }

    pub fn push_message(&mut self, message: ChatMessage) {
        self.messages.push(message);
    }

    /// Returns true when an existing message changed state.
    pub fn set_message_state(&mut self, id: &str, state: DeliveryState) -> bool {
        match self.messages.iter_mut().find(|m| m.id == id) {
            Some(message) => {
                if message.state == state {
                    false
                } else {
                    message.state = state;
                    true
                }
            }
            None => false,
        }
    }

    /// Resolve where received files are stored. Order:
    /// explicit setting, `<Downloads>/LanLink`, `<data dir>/downloads`.
    pub fn download_dir(&self) -> PathBuf {
        if let Some(dir) = &self.settings.download_dir {
            return dir.clone();
        }
        if let Some(user_dirs) = UserDirs::new() {
            if let Some(downloads) = user_dirs.download_dir() {
                return downloads.join("LanLink");
            }
        }
        self.dir.join("downloads")
    }

    /// Default data directory used only in tests / docs.
    pub fn timestamp() -> u64 {
        now_ms()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{ConversationKind, MessageBody, DEFAULT_TCP_PORT};

    fn msg(conv: &str, id: &str, ts: u64) -> ChatMessage {
        ChatMessage {
            id: id.to_string(),
            conversation_id: conv.to_string(),
            sender: "me".to_string(),
            sender_name: "Me".to_string(),
            timestamp_ms: ts,
            body: MessageBody::Text("hello".to_string()),
            state: DeliveryState::Delivered,
        }
    }

    #[test]
    fn fresh_store_persists_identity_and_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open_in(tmp.path()).unwrap();
        assert_eq!(store.settings.listen_port, DEFAULT_TCP_PORT);
        assert!(!store.settings.name.is_empty());
        let id = store.identity.device_id().to_string();

        store.settings.name = "书房台式机".into();
        store.save_settings().unwrap();

        let reloaded = Store::open_in(tmp.path()).unwrap();
        assert_eq!(reloaded.identity.device_id(), id);
        assert_eq!(reloaded.settings.name, "书房台式机");
    }

    #[test]
    fn messages_and_conversations_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open_in(tmp.path()).unwrap();
        let conv = Conversation::direct("aaaa", "bbbb", "B", 10);
        assert_eq!(conv.kind, ConversationKind::Direct);
        assert!(store.add_conversation(conv.clone()));
        assert!(!store.add_conversation(conv.clone()));
        store.push_message(msg(&conv.id, "m1", 100));
        store.push_message(msg(&conv.id, "m2", 200));
        assert!(store.set_message_state("m1", DeliveryState::Pending));
        assert!(!store.set_message_state("m1", DeliveryState::Pending));
        assert_eq!(store.last_message_for(&conv.id).unwrap().id, "m2");
        store.save_state().unwrap();

        let reloaded = Store::open_in(tmp.path()).unwrap();
        assert_eq!(reloaded.messages.len(), 2);
        assert_eq!(
            reloaded.message("m1").unwrap().state,
            DeliveryState::Pending
        );
        assert_eq!(reloaded.conversations.len(), 1);
    }

    #[test]
    fn peers_upsert_and_remove() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open_in(tmp.path()).unwrap();
        let peer = PeerConfig {
            device_id: "0123456789abcdef".into(),
            name: "Mac".into(),
            public_key: "00".repeat(32),
            last_addr: None,
            paired_at_ms: 1,
            remote_access: None,
        };
        store.upsert_peer(peer.clone());
        store.upsert_peer(PeerConfig {
            name: "MacBook".into(),
            ..peer.clone()
        });
        assert_eq!(store.peers.len(), 1);
        assert_eq!(store.peer(&peer.device_id).unwrap().name, "MacBook");
        store.save_peers().unwrap();
        assert!(store.remove_peer(&peer.device_id).is_some());
        assert!(store.peers.is_empty());
    }

    #[test]
    fn remote_grant_follows_device_identity_across_address_change() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open_in(tmp.path()).unwrap();
        let mut peer = PeerConfig {
            device_id: "0123456789abcdef".into(),
            name: "Mac".into(),
            public_key: "00".repeat(32),
            last_addr: Some("192.168.1.20:47821".parse().unwrap()),
            paired_at_ms: 1,
            remote_access: Some(crate::protocol::RemoteMode::Control),
        };
        store.upsert_peer(peer.clone());
        store.save_peers().unwrap();

        // Re-open as if LanLink had been restarted, then move the same device
        // to a different DHCP address. The grant belongs to device_id/key, not
        // to the address, so it must survive both the reload and address churn.
        let mut reloaded = Store::open_in(tmp.path()).unwrap();
        let stored = reloaded.peer(&peer.device_id).unwrap();
        assert_eq!(
            stored.remote_access,
            Some(crate::protocol::RemoteMode::Control)
        );
        let new_addr = "192.168.1.99:47821".parse().unwrap();
        peer.last_addr = Some(new_addr);
        reloaded.upsert_peer(peer.clone());
        reloaded.save_peers().unwrap();

        let moved = Store::open_in(tmp.path()).unwrap();
        let stored = moved.peer(&peer.device_id).unwrap();
        assert_eq!(stored.last_addr, Some(new_addr));
        assert_eq!(
            stored.remote_access,
            Some(crate::protocol::RemoteMode::Control)
        );
    }

    #[test]
    fn old_peer_json_without_grant_keeps_requiring_confirmation() {
        let old = r#"{
            "device_id": "0123456789abcdef",
            "name": "Mac",
            "public_key": "0000000000000000000000000000000000000000000000000000000000000000",
            "last_addr": "192.168.1.20:47821",
            "paired_at_ms": 1
        }"#;
        let peer: PeerConfig = serde_json::from_str(old).unwrap();
        assert_eq!(peer.remote_access, None);
    }

    #[test]
    fn sorted_conversations_prefers_latest_message() {
        let tmp = tempfile::tempdir().unwrap();
        let mut store = Store::open_in(tmp.path()).unwrap();
        let a = Conversation::direct("aaaa", "bbbb", "B", 10);
        let b = Conversation::direct("aaaa", "cccc", "C", 20);
        let a_id = a.id.clone();
        let b_id = b.id.clone();
        store.add_conversation(a);
        store.add_conversation(b);
        store.push_message(msg(&a_id, "m1", 500));
        store.push_message(msg(&b_id, "m2", 100));
        let ids: Vec<String> = store
            .sorted_conversations()
            .iter()
            .map(|c| c.id.clone())
            .collect();
        assert_eq!(ids, vec![a_id, b_id]);
    }
}
