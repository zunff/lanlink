//! Application state and controller: owns the persisted store, the Tokio
//! runtime, the network node and all short-lived UI state.

use crate::theme;
use crate::util;
use eframe::egui::{self, Context};
use lanlink_core::store::Store;
use lanlink_core::{
    spawn_node, AppearanceMode, Conversation, ConversationKind, DeliveryState, MessageBody,
    NodeConfig, NodeEvent, NodeHandle, WireMessage, DEFAULT_TCP_PORT,
};
use std::collections::{HashMap, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// Messages sent from background tasks (network sends, file hashing, screen
/// capture, …) back to the UI thread. Polled in `pump`.
pub enum UiMsg {
    ChatSendFailed {
        peer_id: String,
        error: String,
    },
    /// A one-off reliable send failed (ack, file control message, …).
    LinkFailed {
        peer_id: String,
        error: String,
    },
    // ---- file transfer (background tasks → UI) ----
    TransferHashDone {
        transfer_id: String,
        hash: String,
    },
    TransferHashFailed {
        transfer_id: String,
        error: String,
    },
    TransferProgress {
        transfer_id: String,
        sent: u64,
    },
    TransferVerifying {
        transfer_id: String,
    },
    TransferSendFailed {
        transfer_id: String,
        error: String,
    },
    TransferLinkLost {
        transfer_id: String,
        error: String,
    },
    TransferVerifyDone {
        transfer_id: String,
        ok: bool,
        error: Option<String>,
    },
    // ---- remote control (background tasks → UI) ----
    HostCaptureFailed {
        session_id: String,
        error: String,
    },
    RemoteSendFailed {
        session_id: String,
        peer_id: String,
        error: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Info,
    Warn,
    Error,
}

impl ToastKind {
    pub fn ttl(self) -> Duration {
        match self {
            ToastKind::Success | ToastKind::Info => Duration::from_millis(4500),
            ToastKind::Warn => Duration::from_millis(6000),
            ToastKind::Error => Duration::from_millis(7500),
        }
    }
}

pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub text: String,
    pub created: Instant,
    pub ttl: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MainView {
    Chat,
    Remote,
}

pub struct DiscoveredPeer {
    pub device_id: String,
    pub name: String,
    pub addr: SocketAddr,
    pub last_seen: Instant,
}

pub struct PairingRequestModal {
    pub conn_id: u64,
    pub device_id: String,
    pub name: String,
    pub fingerprint: String,
}

pub struct NewGroupState {
    pub name: String,
    pub selected: std::collections::HashSet<String>,
}

#[derive(Clone)]
pub struct SettingsDraft {
    pub name: String,
    pub fps: u32,
    pub quality: u8,
    pub max_width: u32,
    pub localsend_enabled: bool,
}

impl SettingsDraft {
    pub fn from_settings(s: &lanlink_core::Settings) -> Self {
        Self {
            name: s.name.clone(),
            fps: s.video_fps.clamp(3, 20),
            quality: s.video_quality.clamp(30, 95),
            max_width: s.video_max_width.clamp(960, 2560),
            localsend_enabled: s.localsend_enabled,
        }
    }
}

/// Tabs of the settings panel (left rail inside the settings modal).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsTab {
    Appearance,
    General,
    Remote,
    Network,
    About,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 5] = [
        SettingsTab::Appearance,
        SettingsTab::General,
        SettingsTab::Remote,
        SettingsTab::Network,
        SettingsTab::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsTab::Appearance => "外观",
            SettingsTab::General => "通用",
            SettingsTab::Remote => "远程控制",
            SettingsTab::Network => "网络与权限",
            SettingsTab::About => "关于",
        }
    }
}

/// Chinese label for an appearance preference (also used in AccessKit names).
pub fn appearance_label(mode: AppearanceMode) -> &'static str {
    match mode {
        AppearanceMode::System => "跟随系统",
        AppearanceMode::Light => "浅色",
        AppearanceMode::Dark => "深色",
    }
}

pub struct LanLinkApp {
    // ---- runtime / node ----
    pub rt: tokio::runtime::Runtime,
    pub node: NodeHandle,
    pub node_rx: mpsc::UnboundedReceiver<NodeEvent>,
    pub ui_tx: mpsc::UnboundedSender<UiMsg>,
    pub ui_rx: mpsc::UnboundedReceiver<UiMsg>,

    // ---- persisted ----
    pub store: Store,
    pub self_id: String,

    // ---- live network state ----
    pub listen_port: u16,
    pub local_ip: Option<IpAddr>,
    /// Peers with an active link (id → address).
    pub online: HashMap<String, SocketAddr>,
    /// Presence beacons heard on the LAN (including paired devices).
    pub discovered: HashMap<String, DiscoveredPeer>,
    /// Outgoing pair requests: device id → when we started waiting.
    pub waiting_pair: HashMap<String, Instant>,
    /// Peers we dialled and have not heard back from yet: device id → when.
    pub connecting: HashMap<String, Instant>,
    /// Address of a manual `IP:port` connect that has not resolved yet.
    pub manual_connecting: Option<(SocketAddr, Instant)>,
    /// Incoming pairing requests waiting for the local user's decision.
    pub pairing_queue: VecDeque<PairingRequestModal>,

    // ---- UI state ----
    pub view: MainView,
    pub selected_conv: Option<String>,
    pub unread: HashMap<String, u32>,
    pub chat_input: String,
    pub chat_input_focus: bool,
    pub scroll_to_bottom: bool,
    pub manual_addr: String,
    pub new_group: Option<NewGroupState>,
    pub unpair_confirm: Option<(String, String)>,
    pub settings_open: bool,
    pub settings_draft: SettingsDraft,
    pub toasts: Vec<Toast>,
    pub next_toast_id: u64,
    pub last_link_error_at: HashMap<String, Instant>,
    // ---- file transfer / remote control ----
    pub transfers: crate::transfer::TransferBook,
    pub remote: crate::remote::RemoteControl,
    /// LocalSend v2 compatibility state (separate from LanLink's paired peers).
    pub localsend: crate::localsend_ui::LocalSendUi,
    /// Latest egui context, so lifecycle hooks can issue viewport commands
    /// (always-on-top, focus, …) without threading `ctx` through every call.
    pub egui_ctx: Option<Context>,
    /// Palette/egui-theme currently applied (for live System-theme tracking).
    pub applied_theme: Option<theme::AppliedTheme>,
    /// Selected tab in the settings modal.
    pub settings_tab: SettingsTab,
    /// Caption dark/light value most recently applied natively (Windows).
    pub native_titlebar_dark: Option<bool>,
    /// Re-apply the caption once more on the next pass (after a host theme
    /// change winit's WM_SETTINGCHANGE handler may have touched it).
    pub titlebar_reapply: bool,
    /// Host theme seen on the previous pass (`None` = unknown host theme).
    pub last_host_theme: Option<Option<egui::Theme>>,
}

impl LanLinkApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> anyhow::Result<Self> {
        theme::install(&cc.egui_ctx);

        let mut store = Store::open()
            .map_err(|e| anyhow::anyhow!("无法打开本地数据目录：{e:#}"))?;
        let self_id = store.identity.device_id();
        if self_id.is_empty() {
            anyhow::bail!("设备身份无效：无法计算设备 ID");
        }

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("lanlink-worker")
            .build()
            .map_err(|e| anyhow::anyhow!("无法启动后台运行时：{e}"))?;

        // Every paired peer must have a direct conversation, even if the app
        // was interrupted before one was created. Idempotent.
        let mut changed = false;
        for peer in store.peers.clone() {
            changed |= Self::ensure_dm_in(&mut store, &self_id, &peer.device_id, &peer.name);
        }
        if changed {
            if let Err(e) = store.save_state() {
                eprintln!("[lanlink] 保存会话失败：{e:#}");
            }
        }

        let (node_tx, node_rx) = mpsc::unbounded_channel::<NodeEvent>();
        let mut cfg = NodeConfig::new(
            store.identity.clone(),
            store.settings.name.clone(),
            store.peers.clone(),
        );
        cfg.listen_port = store.settings.listen_port;
        let node = {
            let _guard = rt.enter();
            spawn_node(cfg, node_tx).map_err(|e| anyhow::anyhow!("无法启动网络节点：{e:#}"))?
        };
        let (ui_tx, ui_rx) = mpsc::unbounded_channel::<UiMsg>();

        let settings_draft = SettingsDraft::from_settings(&store.settings);
        let selected_conv = store.sorted_conversations().first().map(|c| c.id.clone());
        let listen_port = store.settings.listen_port;
        let local_ip = util::local_ip();
        // Apply the saved theme + appearance BEFORE the first frame is drawn.
        let mut applied_theme = None;
        theme::sync(
            &cc.egui_ctx,
            &store.settings.theme,
            store.settings.appearance,
            &mut applied_theme,
        );
        let host_theme = cc.egui_ctx.system_theme();
        let titlebar_dark = theme::palette().dark;
        let native_titlebar_dark = if crate::titlebar::apply(titlebar_dark) {
            Some(titlebar_dark)
        } else {
            None
        };

        let mut app = Self {
            rt,
            node,
            node_rx,
            ui_tx,
            ui_rx,
            store,
            self_id,
            listen_port,
            local_ip,
            online: HashMap::new(),
            discovered: HashMap::new(),
            waiting_pair: HashMap::new(),
            connecting: HashMap::new(),
            manual_connecting: None,
            pairing_queue: VecDeque::new(),
            view: MainView::Chat,
            selected_conv,
            unread: HashMap::new(),
            chat_input: String::new(),
            chat_input_focus: false,
            scroll_to_bottom: false,
            manual_addr: String::new(),
            new_group: None,
            unpair_confirm: None,
            settings_open: false,
            settings_draft,
            toasts: Vec::new(),
            next_toast_id: 1,
            last_link_error_at: HashMap::new(),
            transfers: Default::default(),
            remote: Default::default(),
            localsend: Default::default(),
            egui_ctx: None,
            applied_theme,
            settings_tab: SettingsTab::Appearance,
            native_titlebar_dark,
            titlebar_reapply: false,
            last_host_theme: Some(host_theme),
        };
        crate::localsend_ui::startup(&mut app);
        Ok(app)
    }

    // -----------------------------------------------------------------------
    // Small accessors / persistence helpers
    // -----------------------------------------------------------------------

    pub fn is_online(&self, device_id: &str) -> bool {
        self.online.contains_key(device_id)
    }

    pub fn peer_name(&self, device_id: &str) -> String {
        if let Some(p) = self.store.peer(device_id) {
            if !p.name.is_empty() {
                return p.name.clone();
            }
        }
        if let Some(d) = self.discovered.get(device_id) {
            if !d.name.is_empty() {
                return d.name.clone();
            }
        }
        format!("设备 {}", util::short_id(device_id))
    }

    pub fn push_toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        let text = text.into();
        if text.is_empty() {
            return;
        }
        let now = Instant::now();
        // Collapse identical toasts that are still on screen.
        if let Some(existing) = self
            .toasts
            .iter_mut()
            .find(|t| t.kind == kind && t.text == text && now.duration_since(t.created) < Duration::from_secs(2))
        {
            existing.created = now;
            existing.ttl = kind.ttl();
            return;
        }
        let id = self.next_toast_id;
        self.next_toast_id = self.next_toast_id.wrapping_add(1);
        self.toasts.push(Toast {
            id,
            kind,
            text,
            created: now,
            ttl: kind.ttl(),
        });
        if self.toasts.len() > 8 {
            let overflow = self.toasts.len() - 8;
            self.toasts.drain(0..overflow);
        }
    }

    pub fn dismiss_toast(&mut self, id: u64) {
        self.toasts.retain(|t| t.id != id);
    }

    pub fn persist_state(&mut self) {
        if let Err(e) = self.store.save_state() {
            self.push_toast(ToastKind::Error, format!("保存会话记录失败：{e:#}"));
        }
    }

    pub fn persist_peers(&mut self) {
        if let Err(e) = self.store.save_peers() {
            self.push_toast(ToastKind::Error, format!("保存设备列表失败：{e:#}"));
        }
    }

    pub fn persist_settings(&mut self) {
        if let Err(e) = self.store.save_settings() {
            self.push_toast(ToastKind::Error, format!("保存设置失败：{e:#}"));
        }
    }

    /// Insert or refresh the deterministic DM conversation for `peer_id`.
    /// Returns `(conversation_id, changed)`.
    fn ensure_dm_in(store: &mut Store, self_id: &str, peer_id: &str, peer_name: &str) -> bool {
        let conv = Conversation::direct(self_id, peer_id, peer_name, lanlink_core::now_ms());
        match store.conversations.iter_mut().find(|c| c.id == conv.id) {
            Some(existing) => {
                let title = if peer_name.trim().is_empty() {
                    existing.title.clone()
                } else {
                    peer_name.to_string()
                };
                if existing.kind == ConversationKind::Direct && !title.is_empty() && existing.title != title {
                    existing.title = title;
                    true
                } else {
                    false
                }
            }
            None => {
                store.add_conversation(conv);
                true
            }
        }
    }

    pub fn ensure_dm(&mut self, peer_id: &str, peer_name: &str) -> String {
        let changed = Self::ensure_dm_in(&mut self.store, &self.self_id, peer_id, peer_name);
        if changed {
            self.persist_state();
        }
        Conversation::direct(&self.self_id, peer_id, peer_name, 0).id
    }

    pub fn select_conversation(&mut self, conv_id: &str) {
        if self.selected_conv.as_deref() != Some(conv_id) {
            self.chat_input.clear();
            self.scroll_to_bottom = true;
        }
        self.selected_conv = Some(conv_id.to_string());
        self.unread.remove(conv_id);
        self.view = MainView::Chat;
        self.chat_input_focus = true;
        // Leaving the remote view stops keyboard capture; the session stays
        // alive and can be resumed from the sidebar / header button.
        if let crate::remote::RemoteState::Controlling(sess) = &mut self.remote.state {
            if sess.keyboard_active {
                sess.keyboard_active = false;
                if let Some(ctx) = &self.egui_ctx {
                    ctx.send_viewport_cmd(egui::ViewportCommand::IMEAllowed(false));
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Event pump (called at the start of every frame)
    // -----------------------------------------------------------------------

    pub fn pump(&mut self, ctx: &Context) {
        loop {
            match self.node_rx.try_recv() {
                Ok(ev) => self.handle_node_event(ctx, ev),
                Err(_) => break,
            }
        }
        loop {
            match self.ui_rx.try_recv() {
                Ok(msg) => self.handle_ui_msg(ctx, msg),
                Err(_) => break,
            }
        }
        self.pump_background(ctx);

        let now = Instant::now();
        self.toasts
            .retain(|t| now.saturating_duration_since(t.created) < t.ttl);
        self.connecting
            .retain(|_, at| now.saturating_duration_since(*at) < Duration::from_secs(10));
        // A manual connect should resolve (PairingSent / Error) quickly.
        if let Some((addr, at)) = self.manual_connecting {
            if now.saturating_duration_since(at) > Duration::from_secs(15) {
                self.manual_connecting = None;
                self.push_toast(
                    ToastKind::Warn,
                    format!("连接 {addr} 超时，请检查地址、Wi-Fi 与防火墙后重试。"),
                );
            }
        }
        // Outgoing pair requests time out so the waiting banner cannot stick
        // forever if the peer's app is closed mid-handshake.
        let expired_wait: Vec<String> = self
            .waiting_pair
            .iter()
            .filter(|(_, at)| now.saturating_duration_since(**at) > Duration::from_secs(100))
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired_wait {
            self.waiting_pair.remove(&id);
            let name = self.peer_name(&id);
            self.push_toast(
                ToastKind::Warn,
                format!("向「{name}」发送的配对请求已超时，请重试。"),
            );
        }
        let online = &self.online;
        let peers = &self.store.peers;
        self.discovered.retain(|id, d| {
            online.contains_key(id)
                || peers.iter().any(|p| p.device_id == *id)
                || now.saturating_duration_since(d.last_seen) < Duration::from_secs(45)
        });
        if let Some(sel) = &self.selected_conv {
            if self.store.conversation(sel).is_none() {
                self.selected_conv = None;
            }
        }
        crate::localsend_ui::pump(self);
    }

    fn handle_ui_msg(&mut self, ctx: &Context, msg: UiMsg) {
        match msg {
            UiMsg::ChatSendFailed { peer_id, error } => {
                // Keep the message Pending. Tell the user, but don't spam.
                let now = Instant::now();
                let recent = self
                    .last_link_error_at
                    .get(&peer_id)
                    .map(|t| now.saturating_duration_since(*t) < Duration::from_secs(4))
                    .unwrap_or(false);
                if !recent {
                    self.last_link_error_at.insert(peer_id.clone(), now);
                    let name = self.peer_name(&peer_id);
                    self.push_toast(
                        ToastKind::Warn,
                        format!("消息未能送达「{name}」（{error}），将在对方上线后自动重试。"),
                    );
                }
            }
            UiMsg::LinkFailed { peer_id, error } => {
                let now = Instant::now();
                let recent = self
                    .last_link_error_at
                    .get(&peer_id)
                    .map(|t| now.saturating_duration_since(*t) < Duration::from_secs(4))
                    .unwrap_or(false);
                if !recent {
                    self.last_link_error_at.insert(peer_id.clone(), now);
                    self.push_toast(ToastKind::Warn, format!("发送失败：{error}"));
                }
            }
            other => match crate::transfer::handle_transfer_ui_msg(self, other) {
                Ok(()) => {}
                Err(other) => crate::remote::handle_remote_ui_msg(self, other),
            },
        }
        let _ = ctx;
    }

    // -----------------------------------------------------------------------
    // Node event handling
    // -----------------------------------------------------------------------

    fn handle_node_event(&mut self, ctx: &Context, ev: NodeEvent) {
        match ev {
            NodeEvent::Listening { port } => {
                self.listen_port = port;
                if self.local_ip.is_none() {
                    self.local_ip = util::local_ip();
                }
                if port != self.store.settings.listen_port && self.store.settings.listen_port == DEFAULT_TCP_PORT {
                    // The preferred port was busy: keep showing the real one.
                }
            }
            NodeEvent::Discovered {
                device_id,
                name,
                addr,
            } => {
                if device_id == self.self_id {
                    return;
                }
                let entry = DiscoveredPeer {
                    device_id: device_id.clone(),
                    name: name.clone(),
                    addr,
                    last_seen: Instant::now(),
                };
                self.discovered.insert(device_id, entry);
            }
            NodeEvent::PairingRequest {
                conn_id,
                device_id,
                name,
                fingerprint,
            } => {
                if let Some(existing) = self
                    .pairing_queue
                    .iter()
                    .find(|p| p.conn_id == conn_id || p.device_id == device_id)
                {
                    let _ = existing;
                    return;
                }
                self.pairing_queue.push_back(PairingRequestModal {
                    conn_id,
                    device_id,
                    name,
                    fingerprint,
                });
                let first = self.pairing_queue.len() == 1;
                let queued_name = self.pairing_queue.back().map(|req| req.name.clone());
                if first {
                    if let Some(name) = queued_name {
                        self.push_toast(
                            ToastKind::Info,
                            format!("收到来自「{name}」的配对请求"),
                        );
                    }
                }
            }
            NodeEvent::PairingSent { device_id, name } => {
                self.connecting.remove(&device_id);
                self.manual_connecting = None;
                self.waiting_pair.insert(device_id.clone(), Instant::now());
                let _ = name;
            }
            NodeEvent::PairingRejected { device_id, reason } => {
                self.waiting_pair.remove(&device_id);
                self.connecting.remove(&device_id);
                self.manual_connecting = None;
                self.pairing_queue.retain(|p| p.device_id != device_id);
                let name = self.peer_name(&device_id);
                let detail = if reason.trim().is_empty() {
                    "对方未接受配对".to_string()
                } else {
                    reason
                };
                self.push_toast(ToastKind::Warn, format!("与「{name}」配对未完成：{detail}"));
            }
            NodeEvent::Paired { peer } => {
                let peer_id = peer.device_id.clone();
                let name = if peer.name.trim().is_empty() {
                    self.peer_name(&peer_id)
                } else {
                    peer.name.clone()
                };
                self.waiting_pair.remove(&peer_id);
                self.connecting.remove(&peer_id);
                self.manual_connecting = None;
                self.store.upsert_peer(peer);
                self.persist_peers();
                let conv_id = self.ensure_dm(&peer_id, &name);
                self.selected_conv = Some(conv_id);
                self.view = MainView::Chat;
                self.scroll_to_bottom = true;
                self.unread.remove(&Conversation::direct(&self.self_id, &peer_id, &name, 0).id);
                self.push_toast(ToastKind::Success, format!("已与「{name}」完成配对，可以开始聊天了"));
            }
            NodeEvent::PeerUnpaired { device_id, reason } => {
                let name = self.peer_name(&device_id);
                let removed = self.store.remove_peer(&device_id).is_some();
                if removed {
                    self.persist_peers();
                }
                self.online.remove(&device_id);
                self.waiting_pair.remove(&device_id);
                self.connecting.remove(&device_id);
                self.manual_connecting = None;
                self.pairing_queue.retain(|p| p.device_id != device_id);
                // Stop anything tied to this peer (transfers / remote control).
                self.on_peer_unpaired(&device_id);
                if removed {
                    let text = if reason == "对方解除了配对" || reason == "对方解除了配对。" {
                        format!("对方已解除与「{name}」的配对。聊天记录已保留。")
                    } else if reason.is_empty() || reason == "已解除配对" {
                        format!("已解除与「{name}」的配对。聊天记录已保留。")
                    } else {
                        format!("已解除与「{name}」的配对（{reason}）。聊天记录已保留。")
                    };
                    self.push_toast(ToastKind::Info, text);
                }
            }
            NodeEvent::PeerOnline {
                device_id,
                name,
                addr,
            } => {
                self.waiting_pair.remove(&device_id);
                self.connecting.remove(&device_id);
                self.manual_connecting = None;
                self.online.insert(device_id.clone(), addr);
                let display_name = if name.trim().is_empty() {
                    self.peer_name(&device_id)
                } else {
                    name.clone()
                };
                self.discovered.insert(
                    device_id.clone(),
                    DiscoveredPeer {
                        device_id: device_id.clone(),
                        name: display_name.clone(),
                        addr,
                        last_seen: Instant::now(),
                    },
                );
                let mut changed = false;
                if let Some(peer) = self.store.peers.iter_mut().find(|p| p.device_id == device_id) {
                    if !display_name.is_empty() && peer.name != display_name {
                        peer.name = display_name.clone();
                        changed = true;
                    }
                    if peer.last_addr != Some(addr) {
                        peer.last_addr = Some(addr);
                        changed = true;
                    }
                }
                if changed {
                    self.persist_peers();
                }
                let _ = self.ensure_dm(&device_id, &display_name);
                self.flush_pending(&device_id);
                self.on_peer_online(&device_id);
            }
            NodeEvent::PeerOffline { device_id } => {
                self.online.remove(&device_id);
                self.waiting_pair.remove(&device_id);
                self.connecting.remove(&device_id);
                self.pairing_queue.retain(|p| p.device_id != device_id);
                self.on_peer_offline(&device_id);
            }
            NodeEvent::Message { from, message } => self.handle_message(ctx, &from, message),
            NodeEvent::Error { message } => {
                self.manual_connecting = None;
                self.push_toast(ToastKind::Error, message);
            }
        }
    }

    fn handle_message(&mut self, ctx: &Context, from: &str, message: WireMessage) {
        match message {
            WireMessage::Chat {
                conversation,
                message,
            } => self.on_chat(from, conversation, message),
            WireMessage::ChatAck {
                conversation_id: _,
                message_id,
            } => {
                if self.store.set_message_state(&message_id, DeliveryState::Delivered) {
                    self.persist_state();
                }
            }
            WireMessage::Ping { nonce } => {
                if let Some(link) = self.node.link(from) {
                    let _ = link.try_send(&WireMessage::Pong { nonce });
                }
            }
            WireMessage::Pong { .. } => {}
            other => self.handle_other_message(ctx, from, other),
        }
    }

    /// Route file-transfer / remote-control messages to their state machines.
    fn handle_other_message(&mut self, _ctx: &Context, from: &str, message: WireMessage) {
        let message = match crate::transfer::handle_transfer_message(self, from, message) {
            Ok(()) => return,
            Err(other) => other,
        };
        crate::remote::handle_remote_message(self, from, message);
    }

    // Lifecycle hooks called from `handle_node_event`.
    fn on_peer_unpaired(&mut self, device_id: &str) {
        crate::transfer::on_peer_unpaired_transfer(self, device_id);
        crate::remote::on_peer_unpaired_remote(self, device_id);
    }
    fn on_peer_online(&mut self, device_id: &str) {
        crate::remote::on_peer_online_remote(self, device_id);
        crate::transfer::on_peer_online_transfer(self, device_id);
    }
    fn on_peer_offline(&mut self, device_id: &str) {
        crate::transfer::on_peer_offline_transfer(self, device_id);
        crate::remote::on_peer_offline_remote(self, device_id);
    }
    fn pump_background(&mut self, ctx: &Context) {
        self.pump_remote(ctx);
    }

    /// Send files dropped onto the window into the currently selected chat.
    fn handle_dropped_files(&mut self, ctx: &Context) {
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        if !self.pairing_queue.is_empty()
            || self.remote.incoming.is_some()
            || self.unpair_confirm.is_some()
            || self.new_group.is_some()
            || self.settings_open
        {
            self.push_toast(ToastKind::Warn, "请先关闭当前弹窗，再拖入文件发送。");
            return;
        }
        if self.view != MainView::Chat {
            self.push_toast(ToastKind::Warn, "请先返回会话页面，再拖入文件发送。");
            return;
        }
        let Some(conv_id) = self.selected_conv.clone() else {
            self.push_toast(ToastKind::Warn, "请先选择一个会话，再拖入文件发送。");
            return;
        };
        let Some(conv) = self.store.conversation(&conv_id).cloned() else {
            return;
        };
        let mut sent = 0usize;
        for path in dropped {
            if path.is_dir() {
                self.push_toast(ToastKind::Warn, "拖入的内容包含文件夹，已忽略；目前只能发送文件。");
                continue;
            }
            crate::transfer::start_outgoing_file(self, conv.clone(), path);
            sent += 1;
        }
        if sent > 1 {
            self.push_toast(ToastKind::Info, format!("已开始发送 {sent} 个文件。"));
        }
    }

    // -----------------------------------------------------------------------
    // Chat
    // -----------------------------------------------------------------------

    fn on_chat(&mut self, from: &str, conversation: Conversation, mut message: lanlink_core::ChatMessage) {
        let mut conversation_added = false;
        if self.store.conversation(&conversation.id).is_none() {
            conversation_added = self.store.add_conversation(conversation.clone());
            if conversation_added {
                // A brand-new conversation may carry older messages; sorting
                // by last activity happens automatically.
            }
        }
        let already = self.store.message(&message.id).is_some();
        // Always acknowledge, even for duplicates: the sender may have
        // re-sent after a reconnect.
        self.send_reliable(
            from,
            WireMessage::ChatAck {
                conversation_id: conversation.id.clone(),
                message_id: message.id.clone(),
            },
        );
        if already {
            if conversation_added {
                self.persist_state();
            }
            return;
        }
        message.state = DeliveryState::Delivered;
        if message.conversation_id != conversation.id {
            message.conversation_id = conversation.id.clone();
        }
        if message.sender.is_empty() {
            message.sender = from.to_string();
        }
        if message.sender_name.is_empty() {
            message.sender_name = self.peer_name(from);
        }
        self.store.push_message(message);
        self.persist_state();

        let viewing_this = self.view == MainView::Chat
            && self.selected_conv.as_deref() == Some(conversation.id.as_str());
        if viewing_this {
            // `stick_to_bottom` inside the chat ScrollArea keeps us pinned
            // only when the user was already at the bottom.
        } else {
            *self.unread.entry(conversation.id.clone()).or_insert(0) += 1;
        }
    }

    /// Send a reliable message on the link to `peer_id`, off the UI thread.
    /// Returns false when the peer is not online.
    pub fn send_reliable(&self, peer_id: &str, message: WireMessage) -> bool {
        let Some(link) = self.node.link(peer_id) else {
            return false;
        };
        let ui_tx = self.ui_tx.clone();
        let peer = peer_id.to_string();
        self.rt.spawn(async move {
            if let Err(e) = link.send(&message).await {
                let _ = ui_tx.send(UiMsg::LinkFailed {
                    peer_id: peer,
                    error: format!("{e:#}"),
                });
            }
        });
        true
    }

    /// Trim and send the current draft as a text message.
    pub fn send_chat_input(&mut self) {
        let text = self.chat_input.trim().to_string();
        if text.is_empty() {
            self.chat_input.clear();
            return;
        }
        let Some(conv_id) = self.selected_conv.clone() else {
            return;
        };
        let Some(conv) = self.store.conversation(&conv_id).cloned() else {
            return;
        };
        if conv.kind == ConversationKind::Direct {
            let peer = conv.other_members(&self.self_id).next().map(|s| s.to_string());
            if let Some(peer) = peer {
                if self.store.peer(&peer).is_none() {
                    self.push_toast(
                        ToastKind::Warn,
                        "对方已解除配对，无法继续发送消息；聊天记录仍会保留。",
                    );
                    return;
                }
            }
        }
        let msg = lanlink_core::ChatMessage::new_text(
            &conv.id,
            &self.self_id,
            &self.store.settings.name,
            &text,
        );
        self.store.push_message(msg.clone());
        self.persist_state();
        self.chat_input.clear();
        self.scroll_to_bottom = true;

        let mut any_online = false;
        for peer_id in conv.other_members(&self.self_id) {
            let Some(link) = self.node.link(peer_id) else {
                continue;
            };
            any_online = true;
            let ui_tx = self.ui_tx.clone();
            let msg2 = msg.clone();
            let conv2 = conv.clone();
            let peer = peer_id.to_string();
            self.rt.spawn(async move {
                if let Err(e) = link
                    .send(&WireMessage::Chat {
                        conversation: conv2,
                        message: msg2.clone(),
                    })
                    .await
                {
                    let _ = ui_tx.send(UiMsg::ChatSendFailed {
                        peer_id: peer,
                        error: format!("{e:#}"),
                    });
                }
            });
        }
        if !any_online {
            self.push_toast(
                ToastKind::Info,
                "对方当前离线，消息将在对方上线后自动发送。",
            );
        }
    }

    /// Re-send every still-pending text message addressed to `peer_id`.
    pub fn flush_pending(&mut self, peer_id: &str) {
        let Some(link) = self.node.link(peer_id) else {
            return;
        };
        let self_id = self.self_id.clone();
        let pending: Vec<(Conversation, lanlink_core::ChatMessage)> = self
            .store
            .messages
            .iter()
            .filter(|m| {
                m.sender == self_id
                    && m.state == DeliveryState::Pending
                    && matches!(m.body, MessageBody::Text(_))
            })
            .filter_map(|m| {
                let conv = self.store.conversation(&m.conversation_id)?;
                if conv.other_members(&self_id).any(|x| x == peer_id) {
                    Some((conv.clone(), m.clone()))
                } else {
                    None
                }
            })
            .collect();
        for (conv, msg) in pending {
            let link = link.clone();
            let ui_tx = self.ui_tx.clone();
            let peer = peer_id.to_string();
            self.rt.spawn(async move {
                if let Err(e) = link
                    .send(&WireMessage::Chat {
                        conversation: conv,
                        message: msg,
                    })
                    .await
                {
                    let _ = ui_tx.send(UiMsg::ChatSendFailed {
                        peer_id: peer,
                        error: format!("{e:#}"),
                    });
                }
            });
        }
    }

    // -----------------------------------------------------------------------
    // Group management / pairing actions
    // -----------------------------------------------------------------------

    pub fn open_new_group(&mut self) {
        self.new_group = Some(NewGroupState {
            name: String::new(),
            selected: std::collections::HashSet::new(),
        });
    }

    pub fn create_group_from_draft(&mut self) {
        let Some(draft) = self.new_group.take() else {
            return;
        };
        let title = draft.name.trim().to_string();
        if title.is_empty() {
            self.push_toast(ToastKind::Warn, "请先填写群聊名称。");
            self.new_group = Some(draft);
            return;
        }
        let peer_ids: Vec<String> = draft
            .selected
            .iter()
            .filter(|id| self.store.peer(id).is_some())
            .cloned()
            .collect();
        if peer_ids.is_empty() {
            self.push_toast(ToastKind::Warn, "请至少选择一位已配对的成员。");
            self.new_group = Some(draft);
            return;
        }
        let refs: Vec<&str> = peer_ids.iter().map(|s| s.as_str()).collect();
        let conv = Conversation::group(&title, &self.self_id, &refs, lanlink_core::now_ms());
        let id = conv.id.clone();
        self.store.add_conversation(conv);
        self.persist_state();
        self.select_conversation(&id);
        self.push_toast(ToastKind::Success, format!("已创建群聊「{title}」"));
    }

    pub fn request_pair(&mut self, addr: SocketAddr, device_id: Option<&str>) {
        self.node.connect(addr);
        if let Some(id) = device_id {
            self.connecting.insert(id.to_string(), Instant::now());
        } else {
            self.manual_connecting = Some((addr, Instant::now()));
        }
        self.push_toast(ToastKind::Info, format!("正在连接 {addr} …"));
    }

    pub fn submit_manual_connect(&mut self) {
        let input = self.manual_addr.trim().to_string();
        match util::parse_manual_addr(&input) {
            Ok(addr) => {
                self.manual_addr.clear();
                self.node.connect(addr);
                self.manual_connecting = Some((addr, Instant::now()));
                self.push_toast(ToastKind::Info, format!("正在连接 {addr} …"));
            }
            Err(e) => self.push_toast(ToastKind::Warn, e),
        }
    }

    pub fn accept_pairing(&mut self, conn_id: u64) {
        self.node.accept_pairing(conn_id);
        self.pairing_queue.retain(|p| p.conn_id != conn_id);
    }

    pub fn reject_pairing(&mut self, conn_id: u64) {
        self.node.reject_pairing(conn_id);
        self.pairing_queue.retain(|p| p.conn_id != conn_id);
    }

    pub fn ask_unpair(&mut self, device_id: &str) {
        let name = self.peer_name(device_id);
        self.unpair_confirm = Some((device_id.to_string(), name));
    }

    pub fn confirm_unpair(&mut self) {
        if let Some((device_id, _name)) = self.unpair_confirm.take() {
            // Persistence and cleanup happen when NodeEvent::PeerUnpaired
            // arrives (also fires when the *other* side unpairs us).
            self.node.unpair(&device_id);
        }
    }

    // -----------------------------------------------------------------------
    // Settings
    // -----------------------------------------------------------------------

    /// Reconcile the active palette + egui theme with settings and the host's
    /// current light/dark theme. Called every pass, so `System` mode follows
    /// host theme changes live.
    pub fn sync_theme(&mut self, ctx: &Context) {
        let (theme_id, appearance) = (
            self.store.settings.theme.clone(),
            self.store.settings.appearance,
        );
        let host = ctx.system_theme();
        let host_changed = self
            .last_host_theme
            .map(|previous| previous != host)
            .unwrap_or(false);
        self.last_host_theme = Some(host);
        let changed = theme::sync(ctx, &theme_id, appearance, &mut self.applied_theme);
        let dark = theme::palette().dark;
        if changed || host_changed {
            // Re-assert the caption on the next pass too: winit's own
            // WM_SETTINGCHANGE handler applies the *system* theme to the
            // window even when the user pinned 浅色 / 深色, and can arrive a
            // moment after our first update.
            self.titlebar_reapply = true;
        }
        if changed || host_changed || self.native_titlebar_dark != Some(dark) {
            // Windows: DwmSetWindowAttribute updates the caption immediately,
            // focused or not. No-op on other platforms (egui/winit handles it).
            if crate::titlebar::apply(dark) {
                self.native_titlebar_dark = Some(dark);
            }
        }
    }

    /// Second caption update one frame after an appearance / host-theme change
    /// (Windows); a no-op elsewhere.
    fn reapply_native_titlebar(&mut self) {
        if !self.titlebar_reapply {
            return;
        }
        self.titlebar_reapply = false;
        let dark = theme::palette().dark;
        if crate::titlebar::apply(dark) {
            self.native_titlebar_dark = Some(dark);
        }
    }

    /// Set the appearance preference, apply it immediately and persist it.
    pub fn set_appearance(&mut self, ctx: &Context, mode: AppearanceMode) {
        if self.store.settings.appearance == mode {
            return;
        }
        self.store.settings.appearance = mode;
        self.persist_settings();
        self.sync_theme(ctx);
    }

    /// Sidebar quick toggle: 跟随系统 → 浅色 → 深色 → 跟随系统.
    pub fn cycle_appearance(&mut self, ctx: &Context) {
        let next = match self.store.settings.appearance {
            AppearanceMode::System => AppearanceMode::Light,
            AppearanceMode::Light => AppearanceMode::Dark,
            AppearanceMode::Dark => AppearanceMode::System,
        };
        self.set_appearance(ctx, next);
        let host_dark = theme::resolve_dark(AppearanceMode::System, ctx.system_theme());
        let suffix = if next == AppearanceMode::System {
            format!(
                "（系统当前：{}）",
                if host_dark { "深色" } else { "浅色" }
            )
        } else {
            String::new()
        };
        self.push_toast(
            ToastKind::Info,
            format!("明暗模式：{}{suffix}", appearance_label(next)),
        );
    }

    /// Switch the theme family, apply immediately and persist. Unknown ids
    /// fall back to `pine`.
    pub fn set_theme_family(&mut self, ctx: &Context, id: &str) {
        let id = theme::ThemeId::from_id(id).id();
        if self.store.settings.theme == id {
            return;
        }
        self.store.settings.theme = id.to_string();
        self.persist_settings();
        self.sync_theme(ctx);
    }

    pub fn open_settings(&mut self) {
        self.settings_draft = SettingsDraft::from_settings(&self.store.settings);
        self.settings_open = true;
    }

    pub fn save_settings_draft(&mut self, ctx: &Context) {
        let draft = self.settings_draft.clone();
        let name = draft.name.trim().to_string();
        if name.is_empty() {
            self.push_toast(ToastKind::Warn, "设备名称不能为空。");
            return;
        }
        if name.chars().count() > 32 {
            self.push_toast(ToastKind::Warn, "设备名称请控制在 32 个字符以内。");
            return;
        }
        let name_changed = name != self.store.settings.name;
        let localsend_changed =
            draft.localsend_enabled != self.store.settings.localsend_enabled;
        self.store.settings.name = name.clone();
        self.store.settings.video_fps = draft.fps.clamp(3, 20);
        self.store.settings.video_quality = draft.quality.clamp(30, 95);
        self.store.settings.video_max_width = draft.max_width.clamp(960, 2560);
        self.store.settings.localsend_enabled = draft.localsend_enabled;
        self.persist_settings();
        if name_changed {
            self.node.set_name(name.clone());
            // Update our own sender name on the DM titles? Only peers' names
            // are shown as titles, so nothing else to rename locally.
        }
        self.settings_open = false;
        if localsend_changed || (name_changed && self.store.settings.localsend_enabled) {
            self.push_toast(
                ToastKind::Success,
                "设置已保存。LocalSend 的名称 / 开关将在重启 LanLink 后生效。",
            );
        } else {
            self.push_toast(ToastKind::Success, "设置已保存。");
        }
        let _ = ctx;
    }

    pub fn pick_download_dir(&mut self, ctx: &Context) {
        let _ = ctx;
        let current = self.store.download_dir();
        let mut dialog = rfd::FileDialog::new().set_title("选择文件保存位置");
        if current.is_dir() {
            dialog = dialog.set_directory(&current);
        }
        if let Some(dir) = dialog.pick_folder() {
            self.store.settings.download_dir = Some(dir);
            self.persist_settings();
            self.push_toast(ToastKind::Success, "下载目录已更新。");
            if self.store.settings.localsend_enabled {
                self.push_toast(
                    ToastKind::Info,
                    "LocalSend 接收文件的保存目录将在重启 LanLink 后切换。",
                );
            }
        }
    }

    pub fn reset_download_dir(&mut self) {
        self.store.settings.download_dir = None;
        self.persist_settings();
        self.push_toast(ToastKind::Info, "已恢复默认下载目录。");
        if self.store.settings.localsend_enabled {
            self.push_toast(
                ToastKind::Info,
                "LocalSend 接收文件的保存目录将在重启 LanLink 后切换。",
            );
        }
    }

    // -----------------------------------------------------------------------
    // Local address helpers for the sidebar
    // -----------------------------------------------------------------------

    pub fn local_addr_text(&self) -> String {
        match self.local_ip {
            Some(ip) => format!("{ip}:{}", self.listen_port),
            None => format!("未检测到局域网地址 · 端口 {}", self.listen_port),
        }
    }
}

impl eframe::App for LanLinkApp {
    /// Runs before every UI pass and also while the window is hidden (e.g.
    /// minimized) if a repaint was requested. We use it to keep the window
    /// visible while this machine is being controlled.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.egui_ctx = Some(ctx.clone());
        self.reapply_native_titlebar();
        self.sync_theme(ctx);
        crate::remote::ensure_host_visible(self, ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.egui_ctx = Some(ctx.clone());
        // Palette/theme must be current before any widget is drawn.
        self.sync_theme(&ctx);
        self.pump(&ctx);
        self.handle_dropped_files(&ctx);
        ui::draw_app(self, ui, &ctx);

        // Wake up regularly so background progress (file hashing, remote
        // frames, toasts, peer discovery) is reflected without user input.
        let delay = if self.view == MainView::Remote {
            33
        } else {
            120
        };
        ctx.request_repaint_after(Duration::from_millis(delay));
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        theme::palette().bg.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self) {
        self.on_exit_cleanup();
        self.node.shutdown();
    }
}

use crate::ui;

impl LanLinkApp {
    fn on_exit_cleanup(&mut self) {
        crate::transfer::shutdown_transfers(self);
        crate::remote::shutdown_remote(self);
        crate::localsend_ui::shutdown(self);
    }
}
