//! Peer node: TCP listener, UDP LAN beacons, pairing and message routing.
//!
//! The node is UI-agnostic. The app talks to it through [`NodeHandle`] commands
//! and receives [`NodeEvent`]s on a channel. After a peer becomes online the
//! app can clone its [`PeerLink`] and send application messages directly with
//! backpressure.

use crate::identity::{device_id_from_public, Identity};
use crate::protocol::{
    format_fingerprint, now_ms, Beacon, DeviceId, PeerConfig, WireMessage, DEFAULT_TCP_PORT,
    DISCOVERY_PORT, PROTOCOL_VERSION,
};
use crate::transport::{self, Role};
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::{interval, sleep, timeout, MissedTickBehavior};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(8);
const HELLO_TIMEOUT: Duration = Duration::from_secs(8);
const DIAL_TIMEOUT: Duration = Duration::from_secs(5);
const AUTO_DIAL_INTERVAL: Duration = Duration::from_secs(4);
const BEACON_INTERVAL: Duration = Duration::from_secs(2);
/// Reliable-message queue per peer. Provides backpressure for file chunks.
const LINK_QUEUE: usize = 64;
/// After replacing a connection wait at most this long for its writer task.
const WRITER_FINISH_TIMEOUT: Duration = Duration::from_secs(2);

static NEXT_CONN_ID: AtomicU64 = AtomicU64::new(1);

/// Sending half(s) of an established connection. Cloning is cheap and keeps the
/// connection alive; drop all clones (and let [`NodeHandle::link`] go) to close.
#[derive(Clone)]
pub struct PeerLink {
    pub peer_id: DeviceId,
    ctrl: mpsc::Sender<Vec<u8>>,
    video: watch::Sender<Option<Arc<Vec<u8>>>>,
    shutdown: watch::Sender<bool>,
}

impl PeerLink {
    /// Queue a reliable message. Waits when the peer's queue is full, which is
    /// how file transfer chunks get natural backpressure.
    pub async fn send(&self, message: &WireMessage) -> Result<()> {
        let bytes = transport::encode_message(message)?;
        self.ctrl
            .send(bytes)
            .await
            .map_err(|_| anyhow!("与 {} 的连接已断开", self.peer_id))
    }

    /// Try to enqueue without waiting; useful for optional control messages.
    pub fn try_send(&self, message: &WireMessage) -> Result<()> {
        let bytes = transport::encode_message(message)?;
        self.ctrl
            .try_send(bytes)
            .map_err(|e| anyhow!("发送队列不可用：{e}"))
    }

    /// Put a message in the latest-only video slot. Older unsent frames are
    /// replaced, so a slow network lowers FPS instead of adding latency.
    pub fn send_video(&self, message: &WireMessage) {
        if let Ok(bytes) = transport::encode_message(message) {
            let _ = self.video.send(Some(Arc::new(bytes)));
        }
    }

    pub fn close(&self) {
        let _ = self.shutdown.send(true);
    }

    pub fn is_closed(&self) -> bool {
        *self.shutdown.borrow()
    }
}

#[derive(Clone)]
pub struct NodeConfig {
    pub identity: Identity,
    pub name: String,
    /// Preferred TCP listen port; falls back to an ephemeral port if busy.
    pub listen_port: u16,
    pub peers: Vec<PeerConfig>,
    pub enable_discovery: bool,
    pub discovery_port: u16,
}

impl NodeConfig {
    pub fn new(identity: Identity, name: impl Into<String>, peers: Vec<PeerConfig>) -> Self {
        Self {
            identity,
            name: name.into(),
            listen_port: DEFAULT_TCP_PORT,
            peers,
            enable_discovery: true,
            discovery_port: DISCOVERY_PORT,
        }
    }
}

#[derive(Clone, Debug)]
pub enum NodeEvent {
    /// TCP listener is bound; `port` is the actual port (may differ from the
    /// requested one when it was busy).
    Listening {
        port: u16,
    },
    /// A presence beacon was received (also emitted for already paired peers).
    Discovered {
        device_id: DeviceId,
        name: String,
        addr: SocketAddr,
    },
    /// An unknown device wants to pair with us. Reply with
    /// `NodeHandle::accept_pairing(conn_id)` or `reject_pairing(conn_id)`.
    PairingRequest {
        conn_id: u64,
        device_id: DeviceId,
        name: String,
        fingerprint: String,
    },
    /// We sent a pair request and are waiting for the other side's user.
    PairingSent {
        device_id: DeviceId,
        name: String,
    },
    PairingRejected {
        device_id: DeviceId,
        reason: String,
    },
    /// A new peer was added to the trusted list; the app must persist it.
    Paired {
        peer: PeerConfig,
    },
    /// A peer was removed from the trusted list (locally or by the other side).
    /// The app must delete it from `store.peers`, mark it offline and stop any
    /// transfer / remote session with it. Chat history is kept.
    PeerUnpaired {
        device_id: DeviceId,
        reason: String,
    },
    PeerOnline {
        device_id: DeviceId,
        name: String,
        addr: SocketAddr,
    },
    PeerOffline {
        device_id: DeviceId,
    },
    /// Reliable application message (chat, file protocol, remote control, ping).
    Message {
        from: DeviceId,
        message: WireMessage,
    },
    Error {
        message: String,
    },
}

#[derive(Clone)]
pub struct NodeHandle {
    cmd_tx: mpsc::UnboundedSender<NodeCommand>,
    links: Arc<Mutex<HashMap<DeviceId, PeerLink>>>,
}

impl NodeHandle {
    /// Dial a peer (or a device we have not paired with yet). Results arrive as
    /// `PairingSent` / `PairingRequest` / `Paired` / `PeerOnline` / `Error`.
    pub fn connect(&self, addr: SocketAddr) {
        let _ = self
            .cmd_tx
            .send(NodeCommand::Connect { addr, manual: true });
    }

    pub fn accept_pairing(&self, conn_id: u64) {
        let _ = self.cmd_tx.send(NodeCommand::AcceptPairing { conn_id });
    }

    pub fn reject_pairing(&self, conn_id: u64) {
        let _ = self.cmd_tx.send(NodeCommand::RejectPairing { conn_id });
    }

    pub fn unpair(&self, device_id: &str) {
        let _ = self.cmd_tx.send(NodeCommand::Unpair {
            device_id: device_id.to_string(),
        });
    }

    pub fn set_name(&self, name: impl Into<String>) {
        let _ = self.cmd_tx.send(NodeCommand::SetName { name: name.into() });
    }

    /// Sending handle for an online peer; `None` when offline or still pairing.
    pub fn link(&self, device_id: &str) -> Option<PeerLink> {
        self.links.lock().ok()?.get(device_id).cloned()
    }

    pub fn online_peers(&self) -> Vec<DeviceId> {
        self.links
            .lock()
            .map(|links| links.keys().cloned().collect())
            .unwrap_or_default()
    }

    pub fn shutdown(&self) {
        let _ = self.cmd_tx.send(NodeCommand::Shutdown);
    }
}

enum NodeCommand {
    Connect { addr: SocketAddr, manual: bool },
    AcceptPairing { conn_id: u64 },
    RejectPairing { conn_id: u64 },
    Unpair { device_id: DeviceId },
    SetName { name: String },
    Shutdown,
}

enum ConnEvent {
    Identified {
        conn_id: u64,
        peer_id: DeviceId,
        public_key: [u8; 32],
        name: String,
        role: Role,
        preferred: bool,
        addr: SocketAddr,
        link: PeerLink,
    },
    Frame {
        conn_id: u64,
        message: WireMessage,
    },
    Closed {
        conn_id: u64,
        error: Option<String>,
    },
    ConnectFailed {
        manual: bool,
        error: String,
    },
    Beacon {
        device_id: DeviceId,
        name: String,
        addr: SocketAddr,
    },
    Notice(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConnStatus {
    /// Outgoing connection sent PairRequest, waiting for PairAccept.
    InitiatorWaiting,
    /// Incoming connection; waiting for the initiator's PairRequest.
    ResponderWaiting,
    /// Incoming unknown device: the local user must accept or reject.
    AwaitingUser,
    Active,
}

#[derive(Clone)]
struct ConnState {
    peer_id: DeviceId,
    public_key: [u8; 32],
    name: String,
    preferred: bool,
    addr: SocketAddr,
    link: PeerLink,
    status: ConnStatus,
}

#[derive(Clone)]
struct ConnContext {
    identity: Identity,
    name: Arc<Mutex<String>>,
    /// Updated with the actual bound port after the TCP listener starts.
    listen_port: Arc<AtomicU16>,
    conn_tx: mpsc::UnboundedSender<ConnEvent>,
}

impl ConnContext {
    fn current_name(&self) -> String {
        self.name
            .lock()
            .map(|name| name.clone())
            .unwrap_or_default()
    }
}

struct Node {
    local_id: DeviceId,
    name: Arc<Mutex<String>>,
    listen_port: u16,
    enable_discovery: bool,
    discovery_port: u16,
    peers: HashMap<DeviceId, PeerConfig>,
    conns: HashMap<u64, ConnState>,
    active: HashMap<DeviceId, u64>,
    links: Arc<Mutex<HashMap<DeviceId, PeerLink>>>,
    cmd_rx: mpsc::UnboundedReceiver<NodeCommand>,
    conn_rx: mpsc::UnboundedReceiver<ConnEvent>,
    conn_tx: mpsc::UnboundedSender<ConnEvent>,
    events: mpsc::UnboundedSender<NodeEvent>,
    ctx: ConnContext,
    dialing: HashMap<DeviceId, Instant>,
    listen_task: Option<tokio::task::AbortHandle>,
    discovery_task: Option<tokio::task::AbortHandle>,
}

/// Spawn the node on the current Tokio runtime. Returns immediately; progress
/// is reported through `events`.
pub fn spawn_node(
    config: NodeConfig,
    events: mpsc::UnboundedSender<NodeEvent>,
) -> Result<NodeHandle> {
    let links = Arc::new(Mutex::new(HashMap::new()));
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let (conn_tx, conn_rx) = mpsc::unbounded_channel();
    let local_id = config.identity.device_id();
    let name = Arc::new(Mutex::new(config.name.clone()));
    let listen_port = Arc::new(AtomicU16::new(config.listen_port));
    let ctx = ConnContext {
        identity: config.identity.clone(),
        name: name.clone(),
        listen_port,
        conn_tx: conn_tx.clone(),
    };
    let peers = config
        .peers
        .iter()
        .map(|peer| (peer.device_id.clone(), peer.clone()))
        .collect();
    let handle = NodeHandle {
        cmd_tx,
        links: links.clone(),
    };
    let node = Node {
        local_id,
        name,
        listen_port: config.listen_port,
        enable_discovery: config.enable_discovery,
        discovery_port: config.discovery_port,
        peers,
        conns: HashMap::new(),
        active: HashMap::new(),
        links,
        cmd_rx,
        conn_rx,
        conn_tx,
        events: events.clone(),
        ctx,
        dialing: HashMap::new(),
        listen_task: None,
        discovery_task: None,
    };
    tokio::spawn(async move {
        if let Err(e) = node.run().await {
            let _ = events.send(NodeEvent::Error {
                message: format!("网络节点停止：{e:#}"),
            });
        }
    });
    Ok(handle)
}

impl Node {
    fn emit(&self, event: NodeEvent) {
        let _ = self.events.send(event);
    }

    fn current_name(&self) -> String {
        self.ctx.current_name()
    }

    async fn run(mut self) -> Result<()> {
        let listener = match TcpListener::bind((Ipv4Addr::UNSPECIFIED, self.listen_port)).await {
            Ok(listener) => listener,
            Err(first_error) if self.listen_port != 0 => {
                tracing::warn!(
                    "TCP port {} busy ({}), falling back to an ephemeral port",
                    self.listen_port,
                    first_error
                );
                TcpListener::bind((Ipv4Addr::UNSPECIFIED, 0))
                    .await
                    .context("无法监听 TCP 端口")?
            }
            Err(e) => return Err(e).context("无法监听 TCP 端口"),
        };
        let port = listener.local_addr().context("读取监听地址失败")?.port();
        self.ctx.listen_port.store(port, Ordering::Relaxed);
        self.emit(NodeEvent::Listening { port });

        let accept_ctx = self.ctx.clone();
        let accept_handle = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _addr)) => {
                        spawn_connection(stream, Role::Responder, accept_ctx.clone(), false);
                    }
                    Err(e) => {
                        tracing::warn!("accept failed: {e}");
                        sleep(Duration::from_millis(200)).await;
                    }
                }
            }
        });
        self.listen_task = Some(accept_handle.abort_handle());

        if self.enable_discovery {
            let discovery_handle = tokio::spawn(discovery_loop(
                self.local_id.clone(),
                self.name.clone(),
                port,
                self.discovery_port,
                self.conn_tx.clone(),
            ));
            self.discovery_task = Some(discovery_handle.abort_handle());
        }

        // Retry paired peers even when UDP discovery is blocked: remember the
        // last working address and try it again every few seconds while the
        // peer is offline.
        let mut retry_ticker = interval(Duration::from_millis(1500));
        retry_ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                cmd = self.cmd_rx.recv() => match cmd {
                    Some(cmd) => {
                        if !self.handle_command(cmd).await { break; }
                    }
                    None => break,
                },
                ev = self.conn_rx.recv() => match ev {
                    Some(ev) => self.handle_conn_event(ev).await,
                    None => break,
                },
                _ = retry_ticker.tick() => self.retry_known_peers(),
            }
        }

        self.shutdown_all();
        Ok(())
    }

    /// Background reconnect for paired peers whose last known address is
    /// stored. Throttled per peer; dial failures are silent (beacons from a
    /// moved peer will refresh the address).
    fn retry_known_peers(&mut self) {
        let now = Instant::now();
        let mut to_dial: Vec<(DeviceId, SocketAddr)> = Vec::new();
        for (device_id, peer) in &self.peers {
            if self.active.contains_key(device_id) {
                continue;
            }
            let Some(addr) = peer.last_addr else {
                continue;
            };
            let due = self
                .dialing
                .get(device_id)
                .map(|at| now.duration_since(*at) >= AUTO_DIAL_INTERVAL)
                .unwrap_or(true);
            if due {
                to_dial.push((device_id.clone(), addr));
            }
        }
        for (device_id, addr) in to_dial {
            self.dialing.insert(device_id, now);
            spawn_dial(addr, self.ctx.clone(), false);
        }
        self.dialing
            .retain(|_, at| now.duration_since(*at) < Duration::from_secs(30));
    }

    fn shutdown_all(&mut self) {
        if let Ok(mut links) = self.links.lock() {
            for (_, link) in links.drain() {
                link.close();
            }
        }
        for (_, state) in self.conns.drain() {
            state.link.close();
        }
        self.active.clear();
        if let Some(task) = self.listen_task.take() {
            task.abort();
        }
        if let Some(task) = self.discovery_task.take() {
            task.abort();
        }
    }

    async fn handle_command(&mut self, command: NodeCommand) -> bool {
        match command {
            NodeCommand::Connect { addr, manual } => {
                spawn_dial(addr, self.ctx.clone(), manual);
            }
            NodeCommand::AcceptPairing { conn_id } => self.accept_pairing(conn_id).await,
            NodeCommand::RejectPairing { conn_id } => self.reject_pairing(conn_id).await,
            NodeCommand::Unpair { device_id } => self.unpair(&device_id).await,
            NodeCommand::SetName { name } => {
                if let Ok(mut current) = self.name.lock() {
                    *current = name;
                }
            }
            NodeCommand::Shutdown => return false,
        }
        true
    }

    async fn accept_pairing(&mut self, conn_id: u64) {
        let Some(state) = self.conns.get(&conn_id).cloned() else {
            return;
        };
        if state.status != ConnStatus::AwaitingUser {
            return;
        }
        if !self.peers.contains_key(&state.peer_id) {
            let peer = PeerConfig {
                device_id: state.peer_id.clone(),
                name: state.name.clone(),
                public_key: hex::encode(state.public_key),
                last_addr: Some(state.addr),
                paired_at_ms: now_ms(),
                remote_access: None,
            };
            self.peers.insert(peer.device_id.clone(), peer.clone());
            self.emit(NodeEvent::Paired { peer });
        }
        let accept = WireMessage::PairAccept {
            name: self.current_name(),
        };
        if state.link.send(&accept).await.is_err() {
            self.conns.remove(&conn_id);
            state.link.close();
            return;
        }
        self.activate(conn_id).await;
    }

    async fn reject_pairing(&mut self, conn_id: u64) {
        let Some(state) = self.conns.remove(&conn_id) else {
            return;
        };
        let _ = state
            .link
            .send(&WireMessage::PairReject {
                reason: "对方拒绝了配对请求".to_string(),
            })
            .await;
        // Give the writer a moment to flush the rejection before closing.
        tokio::time::sleep(Duration::from_millis(30)).await;
        state.link.close();
    }

    async fn unpair(&mut self, device_id: &str) {
        // Tell the other side first, so it does not keep auto-redialing us.
        let links: Vec<PeerLink> = self
            .conns
            .values()
            .filter(|state| state.peer_id == device_id && state.status == ConnStatus::Active)
            .map(|state| state.link.clone())
            .collect();
        if !links.is_empty() {
            let notice = WireMessage::Unpair {
                reason: "对方解除了配对".to_string(),
            };
            for link in &links {
                if link.send(&notice).await.is_err() {
                    break;
                }
            }
            // Give the writer a moment to flush before the connection closes.
            sleep(Duration::from_millis(40)).await;
        }
        self.peers.remove(device_id);
        let pending: Vec<u64> = self
            .conns
            .iter()
            .filter(|(_, state)| state.peer_id == device_id)
            .map(|(conn_id, _)| *conn_id)
            .collect();
        for conn_id in pending {
            if let Some(state) = self.conns.remove(&conn_id) {
                state.link.close();
            }
        }
        if let Some(old_id) = self.active.remove(device_id) {
            self.conns.remove(&old_id);
        }
        if let Ok(mut links) = self.links.lock() {
            links.remove(device_id);
        }
        self.emit(NodeEvent::PeerUnpaired {
            device_id: device_id.to_string(),
            reason: "已解除配对".to_string(),
        });
    }

    /// The other side unpaired us (or rejected our reconnection attempt after
    /// we had it stored). Drop all local trust in that device.
    fn remote_unpair(&mut self, device_id: &str, reason: &str) {
        self.peers.remove(device_id);
        let conns: Vec<u64> = self
            .conns
            .iter()
            .filter(|(_, state)| state.peer_id == device_id)
            .map(|(conn_id, _)| *conn_id)
            .collect();
        for conn_id in conns {
            if let Some(state) = self.conns.remove(&conn_id) {
                state.link.close();
            }
        }
        self.active.remove(device_id);
        if let Ok(mut links) = self.links.lock() {
            links.remove(device_id);
        }
        self.emit(NodeEvent::PeerUnpaired {
            device_id: device_id.to_string(),
            reason: reason.to_string(),
        });
    }

    async fn handle_conn_event(&mut self, event: ConnEvent) {
        match event {
            ConnEvent::Identified {
                conn_id,
                peer_id,
                public_key,
                name,
                role,
                preferred,
                addr,
                link,
            } => {
                self.dialing.remove(&peer_id);
                let status = match role {
                    Role::Initiator => ConnStatus::InitiatorWaiting,
                    Role::Responder => ConnStatus::ResponderWaiting,
                };
                self.conns.insert(
                    conn_id,
                    ConnState {
                        peer_id: peer_id.clone(),
                        public_key,
                        name: name.clone(),
                        preferred,
                        addr,
                        link: link.clone(),
                        status,
                    },
                );
                if role == Role::Initiator {
                    let known = self.peers.contains_key(&peer_id);
                    let request = WireMessage::PairRequest {
                        name: self.current_name(),
                    };
                    if link.send(&request).await.is_err() {
                        // The reader task will report Closed; nothing else to do.
                        return;
                    }
                    if !known {
                        self.emit(NodeEvent::PairingSent {
                            device_id: peer_id,
                            name,
                        });
                    }
                }
            }
            ConnEvent::Frame { conn_id, message } => self.handle_frame(conn_id, message).await,
            ConnEvent::Closed { conn_id, error } => self.handle_closed(conn_id, error),
            ConnEvent::ConnectFailed { manual, error } => {
                if manual {
                    self.emit(NodeEvent::Error { message: error });
                } else {
                    tracing::debug!("background dial failed: {error}");
                }
            }
            ConnEvent::Beacon {
                device_id,
                name,
                addr,
            } => {
                self.emit(NodeEvent::Discovered {
                    device_id: device_id.clone(),
                    name,
                    addr,
                });
                if self.peers.contains_key(&device_id) && !self.active.contains_key(&device_id) {
                    let now = Instant::now();
                    let due = self
                        .dialing
                        .get(&device_id)
                        .map(|at| now.duration_since(*at) >= AUTO_DIAL_INTERVAL)
                        .unwrap_or(true);
                    if due {
                        self.dialing.insert(device_id.clone(), now);
                        self.dialing
                            .retain(|_, at| now.duration_since(*at) < Duration::from_secs(30));
                        spawn_dial(addr, self.ctx.clone(), false);
                    }
                }
            }
            ConnEvent::Notice(message) => self.emit(NodeEvent::Error { message }),
        }
    }

    async fn handle_frame(&mut self, conn_id: u64, message: WireMessage) {
        let Some(state) = self.conns.get(&conn_id).cloned() else {
            return;
        };

        match (state.status, message) {
            (ConnStatus::Active, message) => match message {
                // Handshake-phase messages are never forwarded to the app.
                WireMessage::Hello { .. }
                | WireMessage::PairRequest { .. }
                | WireMessage::PairAccept { .. }
                | WireMessage::PairReject { .. } => {}
                WireMessage::Unpair { reason } => {
                    self.remote_unpair(&state.peer_id, &reason);
                }
                other => self.emit(NodeEvent::Message {
                    from: state.peer_id.clone(),
                    message: other,
                }),
            },
            (ConnStatus::InitiatorWaiting, WireMessage::PairAccept { name }) => {
                if !self.peers.contains_key(&state.peer_id) {
                    let peer = PeerConfig {
                        device_id: state.peer_id.clone(),
                        name: name.clone(),
                        public_key: hex::encode(state.public_key),
                        last_addr: Some(state.addr),
                        paired_at_ms: now_ms(),
                        remote_access: None,
                    };
                    self.peers.insert(peer.device_id.clone(), peer.clone());
                    self.emit(NodeEvent::Paired { peer });
                }
                if let Some(current) = self.conns.get_mut(&conn_id) {
                    if !name.is_empty() {
                        current.name = name;
                    }
                }
                self.activate(conn_id).await;
            }
            (ConnStatus::InitiatorWaiting, WireMessage::PairReject { reason }) => {
                let was_trusted = self.peers.remove(&state.peer_id).is_some();
                if let Some(current) = self.conns.remove(&conn_id) {
                    current.link.close();
                }
                if let Ok(mut links) = self.links.lock() {
                    links.remove(&state.peer_id);
                }
                if was_trusted {
                    self.emit(NodeEvent::PeerUnpaired {
                        device_id: state.peer_id,
                        reason: format!("对方拒绝了连接：{reason}"),
                    });
                } else {
                    self.emit(NodeEvent::PairingRejected {
                        device_id: state.peer_id,
                        reason,
                    });
                }
            }
            (ConnStatus::ResponderWaiting, WireMessage::PairRequest { name: _ }) => {
                if self.peers.contains_key(&state.peer_id) {
                    // Already trusted: confirm automatically and go online.
                    let accept = WireMessage::PairAccept {
                        name: self.current_name(),
                    };
                    if state.link.send(&accept).await.is_ok() {
                        self.activate(conn_id).await;
                    }
                } else {
                    if let Some(current) = self.conns.get_mut(&conn_id) {
                        current.status = ConnStatus::AwaitingUser;
                    }
                    self.emit(NodeEvent::PairingRequest {
                        conn_id,
                        device_id: state.peer_id.clone(),
                        name: state.name.clone(),
                        fingerprint: format_fingerprint(&state.peer_id),
                    });
                }
            }
            _ => {
                // Data frames are only meaningful on an active connection;
                // ignore anything else while pairing.
            }
        }
    }

    /// Promote a connection to active, resolving duplicate connections with
    /// the deterministic "smaller device id initiates" preference.
    async fn activate(&mut self, conn_id: u64) {
        let Some(state) = self.conns.get(&conn_id).cloned() else {
            return;
        };
        if state.status == ConnStatus::Active {
            return;
        }

        if let Some(&old_id) = self.active.get(&state.peer_id) {
            if old_id == conn_id {
                return;
            }
            let old_preferred = self
                .conns
                .get(&old_id)
                .map(|old| old.preferred)
                .unwrap_or(false);
            if old_preferred || !state.preferred {
                // Existing connection wins; drop the duplicate.
                state.link.close();
                self.conns.remove(&conn_id);
                return;
            }
            // Preferred duplicate replaces the current non-preferred one.
            if let Some(old) = self.conns.remove(&old_id) {
                old.link.close();
            }
        }

        if let Some(peer) = self.peers.get_mut(&state.peer_id) {
            if !state.name.is_empty() {
                peer.name = state.name.clone();
            }
            peer.last_addr = Some(state.addr);
        } else {
            // Should not happen for the outgoing side (PeerConfig is inserted on
            // PairAccept), but keep the invariant: only paired peers go active.
            state.link.close();
            self.conns.remove(&conn_id);
            return;
        }

        if let Some(current) = self.conns.get_mut(&conn_id) {
            current.status = ConnStatus::Active;
        }
        self.active.insert(state.peer_id.clone(), conn_id);
        if let Ok(mut links) = self.links.lock() {
            links.insert(state.peer_id.clone(), state.link.clone());
        }
        self.emit(NodeEvent::PeerOnline {
            device_id: state.peer_id,
            name: state.name,
            addr: state.addr,
        });
    }

    fn handle_closed(&mut self, conn_id: u64, error: Option<String>) {
        let Some(state) = self.conns.remove(&conn_id) else {
            return;
        };
        if state.status == ConnStatus::Active {
            if self.active.get(&state.peer_id) == Some(&conn_id) {
                self.active.remove(&state.peer_id);
                if let Ok(mut links) = self.links.lock() {
                    links.remove(&state.peer_id);
                }
                self.emit(NodeEvent::PeerOffline {
                    device_id: state.peer_id,
                });
            }
        } else if self.peers.contains_key(&state.peer_id) {
            // A stored peer that dropped during a background reconnect is not
            // an unfinished pairing. It is already trusted and simply offline;
            // the retry loop will try its last address again later. Emitting
            // PairingRejected here would surface a "配对未完成" toast every
            // AUTO_DIAL_INTERVAL for as long as that stale address keeps
            // answering and closing.
            tracing::debug!(
                "background reconnect to paired peer {} closed before activation: {}",
                state.peer_id,
                error.as_deref().unwrap_or("连接已关闭")
            );
        } else {
            self.emit(NodeEvent::PairingRejected {
                device_id: state.peer_id,
                reason: error.unwrap_or_else(|| "连接已关闭".to_string()),
            });
        }
    }
}

fn spawn_connection(stream: TcpStream, role: Role, ctx: ConnContext, manual: bool) {
    tokio::spawn(async move {
        connection_task(stream, role, ctx, manual).await;
    });
}

fn spawn_dial(addr: SocketAddr, ctx: ConnContext, manual: bool) {
    tokio::spawn(async move {
        match timeout(DIAL_TIMEOUT, TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => connection_task(stream, Role::Initiator, ctx, manual).await,
            Ok(Err(e)) => {
                let _ = ctx.conn_tx.send(ConnEvent::ConnectFailed {
                    manual,
                    error: format!("无法连接 {addr}：{e}"),
                });
            }
            Err(_) => {
                let _ = ctx.conn_tx.send(ConnEvent::ConnectFailed {
                    manual,
                    error: format!("连接 {addr} 超时"),
                });
            }
        }
    });
}

async fn finish_writer(writer: JoinHandle<()>) {
    let _ = timeout(WRITER_FINISH_TIMEOUT, writer).await;
}

async fn connection_task(stream: TcpStream, role: Role, ctx: ConnContext, manual: bool) {
    let conn_id = NEXT_CONN_ID.fetch_add(1, Ordering::Relaxed);
    let _ = stream.set_nodelay(true);
    let remote_addr = stream
        .peer_addr()
        .unwrap_or_else(|_| SocketAddr::from(([0, 0, 0, 0], 0)));
    let remote_ip = remote_addr.ip();
    let (mut rd, mut wr) = stream.into_split();

    let channel = match timeout(
        HANDSHAKE_TIMEOUT,
        transport::handshake(&ctx.identity, role, &mut rd, &mut wr),
    )
    .await
    {
        Ok(Ok(channel)) => channel,
        Ok(Err(e)) => {
            let _ = ctx.conn_tx.send(ConnEvent::ConnectFailed {
                manual,
                error: format!("与对端的安全握手失败：{e:#}"),
            });
            return;
        }
        Err(_) => {
            let _ = ctx.conn_tx.send(ConnEvent::ConnectFailed {
                manual,
                error: "安全握手超时".to_string(),
            });
            return;
        }
    };

    let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<Vec<u8>>(LINK_QUEUE);
    let (video_tx, mut video_rx) = watch::channel::<Option<Arc<Vec<u8>>>>(None);
    let (shutdown_tx, _) = watch::channel(false);
    let derived_id = device_id_from_public(&channel.remote_static);
    let link = PeerLink {
        peer_id: derived_id.clone(),
        ctrl: ctrl_tx,
        video: video_tx,
        shutdown: shutdown_tx,
    };

    // Writer task: owns the write half and is the only task that encrypts/writes.
    let writer_channel = channel.clone();
    let writer_link = link.clone();
    let mut writer_shutdown = link.shutdown.subscribe();
    let writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                biased;
                changed = video_rx.changed() => {
                    if changed.is_err() { break; }
                    let frame = video_rx.borrow_and_update().clone();
                    if let Some(bytes) = frame {
                        if writer_channel.write_logical(&mut wr, &bytes).await.is_err() { break; }
                    }
                }
                changed = writer_shutdown.changed() => {
                    if changed.is_err() || *writer_shutdown.borrow() { break; }
                }
                msg = ctrl_rx.recv() => match msg {
                    Some(bytes) => {
                        if writer_channel.write_logical(&mut wr, &bytes).await.is_err() { break; }
                    }
                    None => break,
                },
            }
        }
        writer_link.close();
    });

    let hello = WireMessage::Hello {
        protocol: PROTOCOL_VERSION,
        device_id: ctx.identity.device_id(),
        name: ctx.current_name(),
        listen_port: ctx.listen_port.load(Ordering::Relaxed),
    };
    if let Err(e) = link.send(&hello).await {
        let _ = ctx.conn_tx.send(ConnEvent::ConnectFailed {
            manual,
            error: format!("发送握手问候失败：{e:#}"),
        });
        link.close();
        finish_writer(writer).await;
        return;
    }

    let first = match timeout(HELLO_TIMEOUT, channel.read_logical(&mut rd)).await {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(e)) => {
            let _ = ctx.conn_tx.send(ConnEvent::ConnectFailed {
                manual,
                error: format!("等待对端问候失败：{e:#}"),
            });
            link.close();
            finish_writer(writer).await;
            return;
        }
        Err(_) => {
            let _ = ctx.conn_tx.send(ConnEvent::ConnectFailed {
                manual,
                error: "等待对端问候超时".to_string(),
            });
            link.close();
            finish_writer(writer).await;
            return;
        }
    };
    let remote_hello = match bincode::deserialize::<WireMessage>(&first) {
        Ok(WireMessage::Hello {
            protocol,
            device_id,
            name,
            listen_port,
        }) => (protocol, device_id, name, listen_port),
        Ok(_) => {
            let _ = ctx.conn_tx.send(ConnEvent::ConnectFailed {
                manual,
                error: "对端首条消息不是问候消息".to_string(),
            });
            link.close();
            finish_writer(writer).await;
            return;
        }
        Err(e) => {
            let _ = ctx.conn_tx.send(ConnEvent::ConnectFailed {
                manual,
                error: format!("解析对端问候失败：{e}"),
            });
            link.close();
            finish_writer(writer).await;
            return;
        }
    };
    let (remote_protocol, remote_device_id, remote_name, remote_listen_port) = remote_hello;
    if remote_protocol != PROTOCOL_VERSION {
        let _ = ctx.conn_tx.send(ConnEvent::ConnectFailed {
            manual,
            error: format!("协议版本不一致（对端 {remote_protocol}，本机 {PROTOCOL_VERSION}）"),
        });
        link.close();
        finish_writer(writer).await;
        return;
    }
    if remote_listen_port == 0 || remote_ip.is_unspecified() {
        let _ = ctx.conn_tx.send(ConnEvent::ConnectFailed {
            manual,
            error: "对端没有提供有效的监听地址".to_string(),
        });
        link.close();
        finish_writer(writer).await;
        return;
    }
    // `remote_addr` from the TCP socket is the peer's ephemeral *source* port.
    // Keep its authenticated IP, but combine it with the listening port from
    // Hello so both PairConfig and NodeEvent::PeerOnline carry an address that
    // can be dialled again after this connection closes.
    let remote_addr = SocketAddr::new(remote_ip, remote_listen_port);
    if remote_device_id != derived_id {
        let _ = ctx.conn_tx.send(ConnEvent::ConnectFailed {
            manual,
            error: "对端身份校验失败".to_string(),
        });
        link.close();
        finish_writer(writer).await;
        return;
    }

    let local_id = ctx.identity.device_id();
    // The connection initiated by the smaller device id is the preferred one.
    let preferred = (role == Role::Initiator) == (local_id < derived_id);

    let _ = ctx.conn_tx.send(ConnEvent::Identified {
        conn_id,
        peer_id: derived_id,
        public_key: channel.remote_static,
        name: remote_name,
        role,
        preferred,
        addr: remote_addr,
        link: link.clone(),
    });

    // Reader loop. `read_logical` is only ever cancelled when we are about to
    // close the connection, so no partially read message can be reused.
    let mut reader_shutdown = link.shutdown.subscribe();
    let mut error: Option<String> = None;
    // The node may close the link as soon as it handles `Identified` above,
    // possibly before this subscription exists. Check the current value once
    // instead of waiting for a change that already happened.
    if !*reader_shutdown.borrow() {
        loop {
            tokio::select! {
                biased;
                changed = reader_shutdown.changed() => {
                    if changed.is_err() || *reader_shutdown.borrow() { break; }
                }
                result = channel.read_logical(&mut rd) => match result {
                    Ok(bytes) => match bincode::deserialize::<WireMessage>(&bytes) {
                        Ok(message) => {
                            if ctx.conn_tx.send(ConnEvent::Frame { conn_id, message }).is_err() { break; }
                        }
                        Err(e) => {
                            error = Some(format!("解析协议消息失败：{e}"));
                            break;
                        }
                    },
                    Err(e) => {
                        error = Some(format!("{e:#}"));
                        break;
                    }
                },
            }
        }
    }

    link.close();
    finish_writer(writer).await;
    let _ = ctx.conn_tx.send(ConnEvent::Closed { conn_id, error });
}

async fn discovery_loop(
    local_id: DeviceId,
    name: Arc<Mutex<String>>,
    tcp_port: u16,
    discovery_port: u16,
    conn_tx: mpsc::UnboundedSender<ConnEvent>,
) {
    let bind_addr = SocketAddr::from((Ipv4Addr::UNSPECIFIED, discovery_port));
    let std_socket = match std::net::UdpSocket::bind(bind_addr) {
        Ok(socket) => socket,
        Err(e) => {
            let _ = conn_tx.send(ConnEvent::Notice(format!(
                "局域网自动发现不可用（UDP {discovery_port} 绑定失败：{e}）。可用手动 IP 连接。"
            )));
            return;
        }
    };
    if let Err(e) = std_socket.set_broadcast(true) {
        let _ = conn_tx.send(ConnEvent::Notice(format!("无法启用 UDP 广播：{e}")));
    }
    if let Err(e) = std_socket.set_nonblocking(true) {
        let _ = conn_tx.send(ConnEvent::Notice(format!("无法设置 UDP 非阻塞：{e}")));
        return;
    }
    let socket = match UdpSocket::from_std(std_socket) {
        Ok(socket) => socket,
        Err(e) => {
            let _ = conn_tx.send(ConnEvent::Notice(format!("初始化 UDP 发现失败：{e}")));
            return;
        }
    };
    let broadcast = SocketAddr::from((Ipv4Addr::BROADCAST, discovery_port));
    let mut ticker = interval(BEACON_INTERVAL);
    ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut buf = vec![0u8; 4096];

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                let current_name = name.lock().map(|n| n.clone()).unwrap_or_default();
                let beacon = Beacon::new(&local_id, &current_name, tcp_port);
                if let Ok(bytes) = serde_json::to_vec(&beacon) {
                    let _ = socket.send_to(&bytes, broadcast).await;
                }
            }
            received = socket.recv_from(&mut buf) => {
                if let Ok((n, src)) = received {
                    if let Ok(beacon) = serde_json::from_slice::<Beacon>(&buf[..n]) {
                        if beacon.is_valid() && beacon.device_id != local_id && !src.ip().is_unspecified() {
                            let addr = SocketAddr::new(src.ip(), beacon.port);
                            let _ = conn_tx.send(ConnEvent::Beacon {
                                device_id: beacon.device_id,
                                name: beacon.name,
                                addr,
                            });
                        }
                    }
                }
            }
        }
    }
}
