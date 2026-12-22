//! Experimental interoperability with the official LocalSend apps.
//!
//! LanLink's own protocol (Noise XX + bincode) is untouched. This module is a
//! separate, opt-in bridge that speaks the public LocalSend v2 protocol
//! (HTTPS REST on TCP 53317 + UDP multicast discovery). It exists so an
//! iPhone running LocalSend can discover this computer, offer files to it,
//! and receive files from it without installing LanLink on the phone.
//!
//! Trust boundary: LocalSend is not a paired LanLink peer. It never enters
//! `peers.json`, cannot open a LanLink chat and cannot request remote
//! control. Receiving still asks the local user every time. HTTPS uses
//! self-signed certificates and fingerprint pinning; there is no account or
//! cloud dependency.

use anyhow::{anyhow, bail, Context, Result};
use localsend_rs::server::{PendingRequest, ServerEvent};
use localsend_rs::{
    build_file_metadata, load_or_generate_tls_certificate, DeviceType, Discovery, FileId,
    FileMetadata, LocalSendClient, LocalSendServer, MulticastDiscovery, Protocol, TlsCertificate,
    TlsTrustPolicy,
};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// Default LocalSend TCP + UDP port. The official app uses this unless the
/// user changed it in its settings.
pub const LOCALSEND_PORT: u16 = 53317;

const ACCEPT_TIMEOUT: Duration = Duration::from_secs(120);
const ANNOUNCE_INTERVAL: Duration = Duration::from_secs(25);
const CERT_FILE: &str = "localsend-cert.pem";
const KEY_FILE: &str = "localsend-key.pem";

/// Re-export so the UI layer doesn't need to depend on the transport crate.
pub use localsend_rs::DeviceInfo as LocalSendDevice;
pub use localsend_rs::DeviceType as LocalSendDeviceType;

#[derive(Clone, Debug)]
pub struct LocalSendConfig {
    /// Shown as the device name in other LocalSend apps.
    pub alias: String,
    /// 0 asks the OS for an ephemeral port (used by tests).
    pub port: u16,
    /// Files offered by a LocalSend peer are written below this directory.
    pub download_dir: PathBuf,
    /// The self-signed HTTPS identity is stored here. Keep it across restarts
    /// so LocalSend's remembered fingerprint stays valid.
    pub identity_dir: PathBuf,
}

#[derive(Clone, Debug)]
pub struct IncomingFile {
    pub name: String,
    pub size: u64,
    pub file_type: String,
}

#[derive(Clone, Debug)]
pub enum LocalSendPayload {
    Files(Vec<PathBuf>),
    Text(String),
}

#[derive(Debug)]
pub enum LocalSendEvent {
    /// The HTTPS listener and discovery sockets are up.
    Ready {
        port: u16,
        fingerprint: String,
    },
    /// The compatibility service could not start or stopped unexpectedly.
    Error {
        message: String,
    },
    /// A LocalSend device announced itself or registered with us.
    DeviceSeen(LocalSendDevice),
    /// A peer wants to send files. Answer with `LocalSendHandle::respond`.
    IncomingRequest {
        request_id: u64,
        sender: LocalSendDevice,
        files: Vec<IncomingFile>,
    },
    /// A text message from a LocalSend app (sent as a one-item offer whose
    /// preview carries the text).
    TextReceived {
        sender: String,
        text: String,
    },
    /// Cumulative receive progress for the active session.
    ReceiveProgress {
        sender: String,
        file_name: String,
        bytes_received: u64,
        total_bytes: u64,
    },
    FileReceived {
        sender: String,
        file_name: String,
        path: PathBuf,
        size: u64,
    },
    SessionDone,
    SendStarted {
        send_id: u64,
        target_name: String,
        file_count: usize,
        total_bytes: u64,
    },
    SendProgress {
        send_id: u64,
        file_name: String,
        bytes_sent: u64,
        total_bytes: u64,
    },
    SendDone {
        send_id: u64,
        target_name: String,
        uploaded: usize,
        skipped: usize,
    },
    SendFailed {
        send_id: u64,
        error: String,
    },
}

#[derive(Clone)]
pub struct LocalSendHandle {
    cmd_tx: mpsc::UnboundedSender<Command>,
    next_id: Arc<AtomicU64>,
}

enum Command {
    Respond {
        request_id: u64,
        accept: bool,
    },
    Send {
        send_id: u64,
        target: LocalSendDevice,
        payload: LocalSendPayload,
    },
    Shutdown,
}

impl LocalSendHandle {
    /// Queue files for a discovered LocalSend device. Returns an id that is
    /// echoed in the matching `Send*` events.
    pub fn send_files(&self, target: LocalSendDevice, paths: Vec<PathBuf>) -> u64 {
        self.send(target, LocalSendPayload::Files(paths))
    }

    /// Send a short text message (shown as a message by LocalSend apps).
    pub fn send_text(&self, target: LocalSendDevice, text: String) -> u64 {
        self.send(target, LocalSendPayload::Text(text))
    }

    fn send(&self, target: LocalSendDevice, payload: LocalSendPayload) -> u64 {
        let send_id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let _ = self.cmd_tx.send(Command::Send {
            send_id,
            target,
            payload,
        });
        send_id
    }

    /// Accept or decline an incoming LocalSend offer.
    pub fn respond(&self, request_id: u64, accept: bool) {
        let _ = self.cmd_tx.send(Command::Respond { request_id, accept });
    }

    /// Ask the background service to stop its listener and discovery sockets.
    pub fn shutdown(&self) {
        let _ = self.cmd_tx.send(Command::Shutdown);
    }
}

/// Start the LocalSend compatibility service on the current Tokio runtime.
/// All progress, discovery and consent prompts arrive on `events`.
pub fn spawn_localsend(
    config: LocalSendConfig,
    events: mpsc::UnboundedSender<LocalSendEvent>,
) -> Result<LocalSendHandle> {
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
    let handle = LocalSendHandle {
        cmd_tx,
        next_id: Arc::new(AtomicU64::new(1)),
    };
    tokio::spawn(async move {
        let result = manager(config, events.clone(), cmd_rx).await;
        if let Err(error) = result {
            let _ = events.send(LocalSendEvent::Error {
                message: format!("{error:#}"),
            });
        }
    });
    Ok(handle)
}

async fn manager(
    config: LocalSendConfig,
    event_tx: mpsc::UnboundedSender<LocalSendEvent>,
    mut cmd_rx: mpsc::UnboundedReceiver<Command>,
) -> Result<()> {
    std::fs::create_dir_all(&config.download_dir)
        .with_context(|| format!("无法创建接收目录 {}", config.download_dir.display()))?;
    std::fs::create_dir_all(&config.identity_dir).with_context(|| {
        format!(
            "无法创建 LocalSend 身份目录 {}",
            config.identity_dir.display()
        )
    })?;

    let certificate = load_or_generate_tls_certificate(
        config.identity_dir.join(CERT_FILE),
        config.identity_dir.join(KEY_FILE),
    )
    .map_err(|e| anyhow!("无法加载或生成 LocalSend HTTPS 证书：{e}"))?;

    let alias = {
        let trimmed = config.alias.trim();
        if trimmed.is_empty() {
            "LanLink".to_string()
        } else {
            trimmed.to_string()
        }
    };
    let (mut server, mut server_events) = LocalSendServer::builder()
        .alias(alias)
        .port(config.port)
        .save_dir(&config.download_dir)
        .protocol(Protocol::Https)
        .tls_certificate(certificate.clone())
        .auto_accept(false)
        .accept_timeout(ACCEPT_TIMEOUT)
        .build()
        .await
        .map_err(|e| {
            anyhow!(
                "LocalSend 兼容服务无法监听 TCP {}（端口可能被占用，例如同时运行了 LocalSend 桌面版）：{e}",
                config.port
            )
        })?;
    let local_device = server.device().clone();

    let mut discovery = MulticastDiscovery::new_with_device(local_device.clone());
    discovery.set_client_certificate(certificate.clone());
    {
        let event_tx = event_tx.clone();
        let self_fingerprint = local_device.fingerprint.clone();
        discovery.on_discovered(move |device| {
            if !device.fingerprint.is_empty() && device.fingerprint != self_fingerprint {
                let _ = event_tx.send(LocalSendEvent::DeviceSeen(device));
            }
        });
    }
    if let Err(error) = discovery.start().await {
        server.stop().await;
        return Err(anyhow!(
            "LocalSend 局域网发现无法启动（UDP {}）：{error}",
            LOCALSEND_PORT
        ));
    }
    // A failure here is not fatal: discovery is often blocked by a guest
    // network or by another local instance, while direct registration still
    // works once a peer announces itself.
    let _ = discovery.announce_presence().await;

    let _ = event_tx.send(LocalSendEvent::Ready {
        port: server.port(),
        fingerprint: certificate.fingerprint.clone(),
    });

    let mut pending: HashMap<u64, PendingRequest> = HashMap::new();
    let mut next_request_id = 1u64;
    let mut announce = tokio::time::interval(ANNOUNCE_INTERVAL);
    announce.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    announce.tick().await; // consume the immediate first tick

    loop {
        tokio::select! {
            command = cmd_rx.recv() => {
                match command {
                    Some(Command::Shutdown) | None => break,
                    Some(Command::Respond { request_id, accept }) => {
                        if let Some(request) = pending.remove(&request_id) {
                            if accept {
                                request.accept();
                            } else {
                                request.decline();
                            }
                        }
                    }
                    Some(Command::Send { send_id, target, payload }) => {
                        let tx = event_tx.clone();
                        let local_device = local_device.clone();
                        let certificate = certificate.clone();
                        tokio::spawn(async move {
                            if let Err(error) = run_send(send_id, target, payload, local_device, certificate, &tx).await {
                                let _ = tx.send(LocalSendEvent::SendFailed {
                                    send_id,
                                    error: format!("{error:#}"),
                                });
                            }
                        });
                    }
                }
            }
            event = server_events.recv() => {
                let Some(event) = event else { break };
                handle_server_event(
                    event,
                    &event_tx,
                    &mut pending,
                    &mut next_request_id,
                );
            }
            _ = announce.tick() => {
                let discovery = discovery.clone();
                tokio::spawn(async move {
                    let _ = discovery.announce_presence().await;
                });
            }
        }
    }

    // Dropping the remaining oneshots makes LocalSend treat pending offers as
    // declined, which is also the safe behaviour when the app exits.
    pending.clear();
    server.stop().await;
    discovery.stop();
    Ok(())
}

fn handle_server_event(
    event: ServerEvent,
    event_tx: &mpsc::UnboundedSender<LocalSendEvent>,
    pending: &mut HashMap<u64, PendingRequest>,
    next_request_id: &mut u64,
) {
    match event {
        ServerEvent::PeerRegistered(device) => {
            let _ = event_tx.send(LocalSendEvent::DeviceSeen(device));
        }
        ServerEvent::TransferRequest(request) => {
            let request_id = *next_request_id;
            *next_request_id = next_request_id.wrapping_add(1);
            let sender = request.sender().clone();
            let files: Vec<IncomingFile> = request
                .files()
                .values()
                .map(|file| IncomingFile {
                    name: file.file_name.clone(),
                    size: file.size,
                    file_type: file.file_type.clone(),
                })
                .collect();
            pending.insert(request_id, request);
            let _ = event_tx.send(LocalSendEvent::IncomingRequest {
                request_id,
                sender,
                files,
            });
        }
        ServerEvent::TextReceived {
            text, sender_alias, ..
        } => {
            let _ = event_tx.send(LocalSendEvent::TextReceived {
                sender: sender_alias,
                text,
            });
        }
        ServerEvent::FileReceiveProgress {
            sender_alias,
            file_name,
            bytes_received,
            total_bytes,
            ..
        } => {
            let _ = event_tx.send(LocalSendEvent::ReceiveProgress {
                sender: sender_alias,
                file_name,
                bytes_received,
                total_bytes,
            });
        }
        ServerEvent::FileReceived {
            sender_alias,
            file_name,
            path,
            size,
            ..
        } => {
            let _ = event_tx.send(LocalSendEvent::FileReceived {
                sender: sender_alias,
                file_name,
                path,
                size,
            });
        }
        ServerEvent::SessionDone { .. } => {
            let _ = event_tx.send(LocalSendEvent::SessionDone);
        }
        // The reverse "download API"/web-share is deliberately not enabled.
        ServerEvent::WebShareRequest(_)
        | ServerEvent::WebShareDownloadProgress { .. }
        | ServerEvent::WebShareSessionDone { .. } => {}
    }
}

async fn run_send(
    send_id: u64,
    target: LocalSendDevice,
    payload: LocalSendPayload,
    local_device: LocalSendDevice,
    certificate: TlsCertificate,
    event_tx: &mpsc::UnboundedSender<LocalSendEvent>,
) -> Result<()> {
    if target.ip.as_deref().unwrap_or("").is_empty() {
        bail!("目标 LocalSend 设备没有可用的 IP 地址");
    }
    if target.fingerprint.is_empty() {
        bail!("目标 LocalSend 设备缺少证书指纹");
    }
    if target.fingerprint == local_device.fingerprint {
        bail!("不能向本机发送 LocalSend 文件");
    }
    let target_name = target.alias.clone();

    // The client presents our persistent self-signed certificate. Current iOS
    // LocalSend builds request (and require) a client certificate during the
    // TLS handshake. The trust policy pins the certificate fingerprint the
    // peer announced, instead of trusting an arbitrary self-signed cert.
    let client = if target.protocol == Protocol::Https {
        let policy = TlsTrustPolicy::new([target.fingerprint.clone()]);
        LocalSendClient::with_trust_policy_and_client_certificate(
            local_device.clone(),
            policy,
            &certificate,
        )
        .map_err(|e| anyhow!("无法建立到「{target_name}」的 HTTPS 客户端：{e}"))?
    } else {
        LocalSendClient::new(local_device.clone())
    };

    // A quick hello: lets the peer learn/update our alias. Failure is not
    // fatal — prepare-upload below reports the real usability error.
    let _ = client.register(&target).await;

    match payload {
        LocalSendPayload::Files(paths) => {
            send_files(send_id, &client, &target, &target_name, paths, event_tx).await
        }
        LocalSendPayload::Text(text) => {
            send_text(send_id, &client, &target, &target_name, text, event_tx).await
        }
    }
}

async fn send_files(
    send_id: u64,
    client: &LocalSendClient,
    target: &LocalSendDevice,
    target_name: &str,
    paths: Vec<PathBuf>,
    event_tx: &mpsc::UnboundedSender<LocalSendEvent>,
) -> Result<()> {
    if paths.is_empty() {
        bail!("没有选择要发送的文件");
    }
    let mut files: HashMap<FileId, FileMetadata> = HashMap::new();
    let mut sources: HashMap<FileId, PathBuf> = HashMap::new();
    let mut total_bytes: u64 = 0;
    for path in paths {
        let info = tokio::fs::metadata(&path)
            .await
            .with_context(|| format!("无法读取文件 {}", path.display()))?;
        if !info.is_file() {
            bail!("只能发送文件：{}", path.display());
        }
        let mut metadata = build_file_metadata(&path)
            .await
            .with_context(|| format!("无法读取文件元数据 {}", path.display()))?;
        let hash_path = path.clone();
        let sha256 = tokio::task::spawn_blocking(move || sha256_file(&hash_path))
            .await
            .map_err(|e| anyhow!("计算 SHA-256 任务失败：{e}"))?
            .with_context(|| format!("无法计算 SHA-256：{}", path.display()))?;
        metadata.sha256 = Some(sha256);
        total_bytes = total_bytes.saturating_add(metadata.size);
        let id = metadata.id.clone();
        files.insert(id.clone(), metadata);
        sources.insert(id, path);
    }
    let file_count = files.len();
    let _ = event_tx.send(LocalSendEvent::SendStarted {
        send_id,
        target_name: target_name.to_string(),
        file_count,
        total_bytes,
    });

    let response = client
        .prepare_upload(target, files.clone(), None)
        .await
        .map_err(|e| {
            anyhow!("等待「{target_name}」确认接收失败（对方开启 PIN 时暂不支持）：{e}")
        })?;
    let session_id = response.session_id;
    if session_id.as_str().is_empty() {
        // A 204 means a message-shaped offer was consumed; ordinary files
        // should never take this branch.
        let _ = event_tx.send(LocalSendEvent::SendDone {
            send_id,
            target_name: target_name.to_string(),
            uploaded: 0,
            skipped: file_count,
        });
        return Ok(());
    }

    let mut uploaded = 0usize;
    let mut skipped = 0usize;
    let mut bytes_before = 0u64;
    for (file_id, metadata) in &files {
        let Some(token) = response.files.get(file_id) else {
            skipped += 1;
            bytes_before = bytes_before.saturating_add(metadata.size);
            continue;
        };
        let Some(path) = sources.get(file_id) else {
            skipped += 1;
            bytes_before = bytes_before.saturating_add(metadata.size);
            continue;
        };
        let tx = event_tx.clone();
        let display_name = metadata.file_name.clone();
        let file_size = metadata.size;
        let progress = Box::new(move |sent: u64, _file_total: u64, _elapsed: f64| {
            let _ = tx.send(LocalSendEvent::SendProgress {
                send_id,
                file_name: display_name.clone(),
                bytes_sent: bytes_before.saturating_add(sent.min(file_size)),
                total_bytes,
            });
        });
        if let Err(error) = client
            .upload_file(target, &session_id, file_id, token, path, Some(progress))
            .await
        {
            let _ = client.cancel(target, &session_id).await;
            return Err(anyhow!(
                "向「{target_name}」上传 {} 失败：{error}",
                metadata.file_name
            ));
        }
        uploaded += 1;
        bytes_before = bytes_before.saturating_add(file_size);
        let _ = event_tx.send(LocalSendEvent::SendProgress {
            send_id,
            file_name: metadata.file_name.clone(),
            bytes_sent: bytes_before.min(total_bytes),
            total_bytes,
        });
    }
    let _ = event_tx.send(LocalSendEvent::SendDone {
        send_id,
        target_name: target_name.to_string(),
        uploaded,
        skipped,
    });
    Ok(())
}

async fn send_text(
    send_id: u64,
    client: &LocalSendClient,
    target: &LocalSendDevice,
    target_name: &str,
    text: String,
    event_tx: &mpsc::UnboundedSender<LocalSendEvent>,
) -> Result<()> {
    if text.is_empty() {
        bail!("不能发送空文字");
    }
    if text.len() >= 1024 * 1024 {
        bail!("LocalSend 文字消息需小于 1 MiB");
    }
    let file_id = FileId::new();
    let mut files: HashMap<FileId, FileMetadata> = HashMap::new();
    files.insert(
        file_id.clone(),
        FileMetadata {
            id: file_id.clone(),
            file_name: format!("{}.txt", file_id.as_str()),
            size: text.len() as u64,
            file_type: "text/plain".to_string(),
            sha256: None,
            // Official LocalSend treats a single small offer whose preview
            // carries the complete text as a text message.
            preview: Some(text.clone()),
            metadata: None,
        },
    );
    let total_bytes = text.len() as u64;
    let _ = event_tx.send(LocalSendEvent::SendStarted {
        send_id,
        target_name: target_name.to_string(),
        file_count: 1,
        total_bytes,
    });
    let response = client
        .prepare_upload(target, files, None)
        .await
        .map_err(|e| anyhow!("等待「{target_name}」确认文字消息失败：{e}"))?;
    if response.session_id.as_str().is_empty() {
        let _ = event_tx.send(LocalSendEvent::SendDone {
            send_id,
            target_name: target_name.to_string(),
            uploaded: 1,
            skipped: 0,
        });
        return Ok(());
    }
    let Some(token) = response.files.get(&file_id) else {
        let _ = event_tx.send(LocalSendEvent::SendDone {
            send_id,
            target_name: target_name.to_string(),
            uploaded: 0,
            skipped: 1,
        });
        return Ok(());
    };
    if let Err(error) = client
        .upload_bytes(
            target,
            &response.session_id,
            &file_id,
            token,
            text.into_bytes(),
        )
        .await
    {
        let _ = client.cancel(target, &response.session_id).await;
        return Err(anyhow!("向「{target_name}」发送文字失败：{error}"));
    }
    let _ = event_tx.send(LocalSendEvent::SendDone {
        send_id,
        target_name: target_name.to_string(),
        uploaded: 1,
        skipped: 0,
    });
    Ok(())
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file =
        std::fs::File::open(path).with_context(|| format!("无法打开文件 {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let n = file
            .read(&mut buffer)
            .with_context(|| format!("读取文件 {} 失败", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Human-readable type for the small "LocalSend · iPhone" line in the UI.
pub fn device_type_label(device: &LocalSendDevice) -> &'static str {
    match device.device_type {
        Some(DeviceType::Mobile) => "手机",
        Some(DeviceType::Desktop) => "电脑",
        Some(DeviceType::Web) => "网页",
        Some(DeviceType::Headless) => "无界面设备",
        Some(DeviceType::Server) => "服务器",
        None => "设备",
    }
}
