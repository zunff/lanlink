//! Shared data types and the wire protocol spoken between two LanLink peers.
//!
//! All messages are serialized with bincode and then encrypted by the Noise
//! transport in [`crate::transport`]. Types here are also persisted to disk by
//! [`crate::store`], so changing a field is a compatibility change.

use serde::{Deserialize, Serialize};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Bumped whenever the wire format changes incompatibly.
///
/// v2: `Hello` carries the sender's TCP listening port so an inbound peer can
/// remember a reachable address instead of the connection's ephemeral source
/// port.
pub const PROTOCOL_VERSION: u32 = 2;

/// Default TCP port for the encrypted peer connection.
pub const DEFAULT_TCP_PORT: u16 = 47821;
/// Fixed UDP port used for LAN presence beacons.
pub const DISCOVERY_PORT: u16 = 47822;
/// Magic string inside every UDP beacon, so unrelated broadcasts are ignored.
pub const DISCOVERY_MAGIC: &str = "lanlink-discovery-v1";

pub const DEFAULT_VIDEO_FPS: u32 = 10;
pub const DEFAULT_VIDEO_QUALITY: u8 = 75;
pub const DEFAULT_VIDEO_MAX_WIDTH: u32 = 1600;
/// Plaintext bytes per file chunk. Must stay well under Noise's 64 KiB limit.
pub const FILE_CHUNK_SIZE: usize = 48 * 1024;
/// Largest logical message accepted from the network (defensive cap).
pub const MAX_LOGICAL_MESSAGE: usize = 24 * 1024 * 1024;

/// 16 lowercase hex characters derived from the device's static public key.
pub type DeviceId = String;
pub type ConversationId = String;

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or_default()
}

/// "a1b2c3d4e5f60718" -> "A1B2 C3D4 E5F6 0718" for humans to compare.
pub fn format_fingerprint(device_id: &str) -> String {
    let upper = device_id.to_ascii_uppercase();
    let mut out = String::with_capacity(upper.len() + upper.len() / 4);
    for (i, chunk) in upper.as_bytes().chunks(4).enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(std::str::from_utf8(chunk).unwrap_or_default());
    }
    out
}

/// Human readable byte count (binary units, Chinese-friendly).
pub fn format_bytes(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = n as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{n} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

// ---------------------------------------------------------------------------
// Conversations and chat
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum ConversationKind {
    Direct,
    Group,
}

/// A conversation as shown in the sidebar and as announced on the wire.
///
/// `members` includes the local device. With only two paired devices a group
/// therefore has exactly two members; the protocol does not assume that.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Conversation {
    pub id: ConversationId,
    pub kind: ConversationKind,
    pub title: String,
    pub members: Vec<DeviceId>,
    pub created_at_ms: u64,
}

impl Conversation {
    /// Deterministic direct-chat id so both devices agree without a handshake.
    pub fn direct(self_id: &str, peer_id: &str, peer_name: &str, now_ms: u64) -> Self {
        let (a, b) = if self_id <= peer_id {
            (self_id, peer_id)
        } else {
            (peer_id, self_id)
        };
        let mut members = vec![self_id.to_string(), peer_id.to_string()];
        members.sort();
        Self {
            id: format!("dm:{a}:{b}"),
            kind: ConversationKind::Direct,
            title: peer_name.to_string(),
            members,
            created_at_ms: now_ms,
        }
    }

    pub fn group(title: &str, self_id: &str, peers: &[&str], now_ms: u64) -> Self {
        let mut members: Vec<String> = peers.iter().map(|s| s.to_string()).collect();
        members.push(self_id.to_string());
        members.sort();
        members.dedup();
        Self {
            id: format!("group:{}", uuid::Uuid::new_v4()),
            kind: ConversationKind::Group,
            title: title.to_string(),
            members,
            created_at_ms: now_ms,
        }
    }

    /// Members other than the local device, i.e. the devices we must deliver to.
    pub fn other_members<'a>(&'a self, self_id: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.members
            .iter()
            .filter(move |m| m.as_str() != self_id)
            .map(|s| s.as_str())
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum DeliveryState {
    #[default]
    Pending,
    Delivered,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum MessageBody {
    Text(String),
    File {
        transfer_id: String,
        name: String,
        size: u64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ChatMessage {
    pub id: String,
    pub conversation_id: String,
    pub sender: DeviceId,
    pub sender_name: String,
    pub timestamp_ms: u64,
    pub body: MessageBody,
    /// Local delivery state. Meaningless on the wire; receivers always store
    /// incoming messages as `Delivered`.
    #[serde(default)]
    pub state: DeliveryState,
}

impl ChatMessage {
    pub fn new_text(conversation_id: &str, sender: &str, sender_name: &str, text: &str) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            conversation_id: conversation_id.to_string(),
            sender: sender.to_string(),
            sender_name: sender_name.to_string(),
            timestamp_ms: now_ms(),
            body: MessageBody::Text(text.to_string()),
            state: DeliveryState::Pending,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PeerConfig {
    pub device_id: DeviceId,
    pub name: String,
    /// Lowercase hex of the 32-byte X25519 static public key.
    pub public_key: String,
    /// The peer's last authenticated TCP **listening** address. Safe to dial
    /// again after either device reconnects from a different source port.
    pub last_addr: Option<SocketAddr>,
    pub paired_at_ms: u64,
    /// Remote-control permission remembered for this paired identity. Keyed by
    /// the authenticated device/public key rather than `last_addr`, so a DHCP
    /// address change does not make the user approve the same device again.
    /// `None` means every request must be confirmed.
    #[serde(default)]
    pub remote_access: Option<RemoteMode>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub name: String,
    pub listen_port: u16,
    /// None => `<user Downloads>/LanLink`.
    pub download_dir: Option<PathBuf>,
    pub video_fps: u32,
    pub video_quality: u8,
    pub video_max_width: u32,
    /// Theme family id. One of [`THEME_IDS`]; unknown/empty values should be
    /// treated as [`DEFAULT_THEME_ID`] by the UI.
    pub theme: String,
    /// Whether the app follows the host's light/dark appearance.
    pub appearance: AppearanceMode,
    /// Experimental LocalSend v2 compatibility (HTTPS + UDP discovery on
    /// port 53317). Opt-out; read at startup. Defaults to on for older
    /// settings files that predate this field.
    pub localsend_enabled: bool,
}

/// Light/dark preference. `System` follows the host OS appearance (and should
/// update live while the app is running); the other two are explicit overrides.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum AppearanceMode {
    #[default]
    System,
    Light,
    Dark,
}

/// Theme families offered by the app. Each family has a light and a dark
/// variant (see the app crate's `theme` module for the actual colours).
pub const THEME_IDS: [&str; 4] = ["pine", "tide", "clay", "graphite"];
pub const DEFAULT_THEME_ID: &str = "pine";

pub fn is_known_theme_id(id: &str) -> bool {
    THEME_IDS.contains(&id)
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            name: "我的设备".to_string(),
            listen_port: DEFAULT_TCP_PORT,
            download_dir: None,
            video_fps: DEFAULT_VIDEO_FPS,
            video_quality: DEFAULT_VIDEO_QUALITY,
            video_max_width: DEFAULT_VIDEO_MAX_WIDTH,
            theme: DEFAULT_THEME_ID.to_string(),
            appearance: AppearanceMode::System,
            localsend_enabled: true,
        }
    }
}

// ---------------------------------------------------------------------------
// Remote desktop input
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum KeyCode {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
    Enter,
    Escape,
    Tab,
    Backspace,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Space,
    Minus,
    Equal,
    Comma,
    Period,
    Slash,
    Semicolon,
    Quote,
    Backquote,
    BracketLeft,
    BracketRight,
    Backslash,
    CapsLock,
}

/// Input event from the controller (the machine showing the remote screen).
/// Mouse coordinates are normalized to 0.0..=1.0 over the captured monitor.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum InputEvent {
    MouseMove {
        x: f32,
        y: f32,
    },
    MouseButton {
        button: MouseButton,
        pressed: bool,
        x: f32,
        y: f32,
        modifiers: Modifiers,
    },
    Wheel {
        dx: f32,
        dy: f32,
        x: f32,
        y: f32,
    },
    /// Press modifiers, click the main key, release modifiers.
    KeyChord {
        key: KeyCode,
        modifiers: Modifiers,
    },
    /// Literal text (IME commits, punctuation, any Unicode).
    Text {
        text: String,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum RemoteMode {
    ViewOnly,
    Control,
}

// ---------------------------------------------------------------------------
// Wire protocol
// ---------------------------------------------------------------------------

/// One logical message inside the Noise-encrypted TCP connection.
///
/// The transport fragments logical messages larger than a single Noise packet
/// (e.g. JPEG video frames), so any of these can be large.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum WireMessage {
    Hello {
        protocol: u32,
        device_id: DeviceId,
        name: String,
        /// TCP port this device is listening on for new peer connections.
        listen_port: u16,
    },
    PairRequest {
        name: String,
    },
    PairAccept {
        name: String,
    },
    PairReject {
        reason: String,
    },
    Chat {
        conversation: Conversation,
        message: ChatMessage,
    },
    ChatAck {
        conversation_id: ConversationId,
        message_id: String,
    },
    FileOffer {
        transfer_id: String,
        conversation: Conversation,
        message: ChatMessage,
        name: String,
        size: u64,
        /// Lowercase hex BLAKE3 of the complete file.
        blake3: String,
    },
    FileAccept {
        transfer_id: String,
        /// Byte offset the receiver wants next (resume support).
        offset: u64,
    },
    FileReject {
        transfer_id: String,
        reason: String,
    },
    FileChunk {
        transfer_id: String,
        offset: u64,
        data: Vec<u8>,
    },
    /// Sender has written all bytes up to `size`.
    FileDone {
        transfer_id: String,
    },
    /// Receiver's verdict after verifying BLAKE3.
    FileResult {
        transfer_id: String,
        ok: bool,
        error: Option<String>,
    },
    /// Receiver progress, used for sender-side progress and throttling.
    FileAck {
        transfer_id: String,
        received: u64,
    },
    FileCancel {
        transfer_id: String,
        reason: String,
    },
    RemoteRequest {
        session_id: String,
    },
    RemoteResponse {
        session_id: String,
        accepted: bool,
        mode: RemoteMode,
        reason: String,
    },
    RemoteEnd {
        session_id: String,
        reason: String,
    },
    /// Host -> controller JPEG frame. `seq` increments per captured frame.
    VideoFrame {
        session_id: String,
        seq: u64,
        width: u32,
        height: u32,
        jpeg: Vec<u8>,
    },
    /// Controller -> host input event.
    Input {
        session_id: String,
        event: InputEvent,
    },
    Ping {
        nonce: u64,
    },
    Pong {
        nonce: u64,
    },
    /// Sent right before an active connection is closed because the sender
    /// removed this device from its trusted peers. The receiver drops its own
    /// trust entry as well, so both sides stop reconnecting to each other.
    Unpair {
        reason: String,
    },
}

/// UDP broadcast beacon payload (JSON).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Beacon {
    pub magic: String,
    pub protocol: u32,
    pub device_id: DeviceId,
    pub name: String,
    /// TCP port the sender is listening on.
    pub port: u16,
}

impl Beacon {
    pub fn new(device_id: &str, name: &str, port: u16) -> Self {
        Self {
            magic: DISCOVERY_MAGIC.to_string(),
            protocol: PROTOCOL_VERSION,
            device_id: device_id.to_string(),
            name: name.to_string(),
            port,
        }
    }

    pub fn is_valid(&self) -> bool {
        self.magic == DISCOVERY_MAGIC
            && self.protocol == PROTOCOL_VERSION
            && self.port != 0
            && self.device_id.len() == 16
            && self.device_id.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_groups() {
        assert_eq!(
            format_fingerprint("a1b2c3d4e5f60718"),
            "A1B2 C3D4 E5F6 0718"
        );
    }

    #[test]
    fn direct_conversation_is_symmetric() {
        let a = Conversation::direct("aaaa", "bbbb", "B", 1);
        let b = Conversation::direct("bbbb", "aaaa", "A", 1);
        assert_eq!(a.id, b.id);
        assert_eq!(a.members, b.members);
    }

    #[test]
    fn bytes_formatting() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1536), "1.5 KB");
    }

    #[test]
    fn old_settings_json_gets_theme_defaults() {
        let old = r#"{"name":"书房台式机","listen_port":47821,"video_fps":10}"#;
        let settings: Settings = serde_json::from_str(old).unwrap();
        assert_eq!(settings.name, "书房台式机");
        assert_eq!(settings.theme, DEFAULT_THEME_ID);
        assert_eq!(settings.appearance, AppearanceMode::System);
        assert_eq!(settings.video_quality, DEFAULT_VIDEO_QUALITY);
    }

    #[test]
    fn appearance_serialization_is_snake_case() {
        let mut settings = Settings::default();
        settings.theme = "clay".to_string();
        settings.appearance = AppearanceMode::Dark;
        let text = serde_json::to_string(&settings).unwrap();
        assert!(text.contains("\"appearance\":\"dark\""));
        assert!(text.contains("\"theme\":\"clay\""));
        let back: Settings = serde_json::from_str(&text).unwrap();
        assert_eq!(back.appearance, AppearanceMode::Dark);
        assert_eq!(back.theme, "clay");
        assert_eq!(AppearanceMode::default(), AppearanceMode::System);
        assert!(is_known_theme_id("graphite"));
        assert!(!is_known_theme_id("unknown"));
    }

    #[test]
    fn wire_messages_roundtrip_through_bincode() {
        let msg = WireMessage::Input {
            session_id: "s".into(),
            event: InputEvent::KeyChord {
                key: KeyCode::A,
                modifiers: Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
            },
        };
        let bytes = bincode::serialize(&msg).unwrap();
        let back: WireMessage = bincode::deserialize(&bytes).unwrap();
        assert_eq!(msg, back);
    }
}
