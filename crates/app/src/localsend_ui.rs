//! UI-side state and event pump for the experimental LocalSend bridge.
//!
//! LocalSend devices are deliberately kept apart from LanLink peers: they are
//! not stored in `peers.json`, have no conversation, and can only exchange
//! files with this computer after the local user accepts each offer.

use crate::app::{LanLinkApp, ToastKind};
use lanlink_core::localsend::{
    self, IncomingFile, LocalSendConfig, LocalSendDevice, LocalSendEvent, LocalSendHandle,
    LOCALSEND_PORT,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const DEVICE_STALE: Duration = Duration::from_secs(60);
const INCOMING_STALE: Duration = Duration::from_secs(115);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LocalSendStatus {
    #[default]
    Disabled,
    Starting,
    Ready {
        port: u16,
    },
    Unavailable(String),
}

#[derive(Clone, Debug)]
pub struct SeenDevice {
    pub device: LocalSendDevice,
    pub last_seen: Instant,
}

#[derive(Clone, Debug)]
pub struct IncomingUi {
    pub request_id: u64,
    pub sender: LocalSendDevice,
    pub files: Vec<IncomingFile>,
    pub received_at: Instant,
}

#[derive(Clone, Debug)]
pub struct OutgoingUi {
    pub target_name: String,
    pub file_count: usize,
    pub bytes_sent: u64,
    pub total_bytes: u64,
    pub current_file: String,
}

#[derive(Clone, Debug)]
pub struct ReceivingUi {
    pub sender: String,
    pub file_name: String,
    pub bytes_received: u64,
    pub total_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct ReceivedUi {
    pub sender: String,
    pub file_name: String,
    pub path: PathBuf,
    pub size: u64,
}

#[derive(Default)]
pub struct LocalSendUi {
    pub handle: Option<LocalSendHandle>,
    pub rx: Option<mpsc::UnboundedReceiver<LocalSendEvent>>,
    pub status: LocalSendStatus,
    pub fingerprint: Option<String>,
    pub devices: HashMap<String, SeenDevice>,
    pub incoming: Option<IncomingUi>,
    pub outgoing: HashMap<u64, OutgoingUi>,
    pub receiving: Option<ReceivingUi>,
    pub last_received: Option<ReceivedUi>,
}

/// Start the LocalSend compatibility service according to saved settings.
/// Called once after the app state has been assembled. The settings toggle,
/// alias and download directory are read at startup; changing them takes
/// effect after restarting LanLink.
pub fn startup(app: &mut LanLinkApp) {
    app.localsend.status = LocalSendStatus::Disabled;
    if !app.store.settings.localsend_enabled {
        return;
    }
    app.localsend.status = LocalSendStatus::Starting;
    let cfg = LocalSendConfig {
        alias: app.store.settings.name.clone(),
        port: LOCALSEND_PORT,
        download_dir: app.store.download_dir(),
        identity_dir: app.store.dir.clone(),
    };
    let (tx, rx) = mpsc::unbounded_channel();
    let spawned = {
        let _guard = app.rt.enter();
        localsend::spawn_localsend(cfg, tx)
    };
    match spawned {
        Ok(handle) => {
            app.localsend.handle = Some(handle);
            app.localsend.rx = Some(rx);
        }
        Err(error) => {
            app.localsend.status = LocalSendStatus::Unavailable(format!("{error:#}"));
            app.push_toast(
                ToastKind::Error,
                format!("LocalSend 兼容服务无法启动：{error:#}"),
            );
        }
    }
}

/// Drain LocalSend events and expire stale presence rows. Called from the
/// app's frame pump.
pub fn pump(app: &mut LanLinkApp) {
    let mut events = Vec::new();
    let mut disconnected = false;
    if let Some(rx) = app.localsend.rx.as_mut() {
        loop {
            match rx.try_recv() {
                Ok(event) => events.push(event),
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
    }
    if disconnected {
        app.localsend.rx = None;
    }
    for event in events {
        handle_event(app, event);
    }

    let now = Instant::now();
    app.localsend
        .devices
        .retain(|_, seen| now.saturating_duration_since(seen.last_seen) < DEVICE_STALE);
    let expired = app
        .localsend
        .incoming
        .as_ref()
        .map(|incoming| now.saturating_duration_since(incoming.received_at) > INCOMING_STALE)
        .unwrap_or(false);
    if expired {
        app.localsend.incoming = None;
        app.push_toast(ToastKind::Warn, "LocalSend 文件请求等待超时，已自动拒绝。");
    }
}

fn handle_event(app: &mut LanLinkApp, event: LocalSendEvent) {
    match event {
        LocalSendEvent::Ready { port, fingerprint } => {
            app.localsend.status = LocalSendStatus::Ready { port };
            app.localsend.fingerprint = Some(fingerprint);
            app.push_toast(
                ToastKind::Info,
                format!(
                    "LocalSend 兼容已开启（TCP/UDP {port}）。在 iPhone 上打开 LocalSend，即可在附近设备看到本机。"
                ),
            );
        }
        LocalSendEvent::Error { message } => {
            app.localsend.status = LocalSendStatus::Unavailable(message.clone());
            app.push_toast(
                ToastKind::Error,
                format!("LocalSend 兼容服务已停用：{message}"),
            );
        }
        LocalSendEvent::DeviceSeen(device) => {
            if device.fingerprint.is_empty()
                || app.localsend.fingerprint.as_deref() == Some(device.fingerprint.as_str())
            {
                return;
            }
            let is_new = !app.localsend.devices.contains_key(&device.fingerprint);
            let name = display_name(&device.alias);
            app.localsend.devices.insert(
                device.fingerprint.clone(),
                SeenDevice {
                    device,
                    last_seen: Instant::now(),
                },
            );
            if is_new {
                app.push_toast(ToastKind::Info, format!("发现 LocalSend 设备「{name}」"));
            }
        }
        LocalSendEvent::IncomingRequest {
            request_id,
            sender,
            files,
        } => {
            let name = display_name(&sender.alias);
            app.localsend.incoming = Some(IncomingUi {
                request_id,
                sender,
                files,
                received_at: Instant::now(),
            });
            app.push_toast(
                ToastKind::Info,
                format!("「{name}」想通过 LocalSend 发送文件，请确认。"),
            );
        }
        LocalSendEvent::TextReceived { sender, text } => {
            let preview: String = text.chars().take(120).collect();
            let preview = if text.chars().count() > 120 {
                format!("{preview}…")
            } else {
                preview
            };
            app.push_toast(
                ToastKind::Info,
                format!("收到「{}」的文字：{preview}", display_name(&sender)),
            );
        }
        LocalSendEvent::ReceiveProgress {
            sender,
            file_name,
            bytes_received,
            total_bytes,
        } => {
            app.localsend.receiving = Some(ReceivingUi {
                sender,
                file_name,
                bytes_received,
                total_bytes,
            });
        }
        LocalSendEvent::FileReceived {
            sender,
            file_name,
            path,
            size,
        } => {
            app.localsend.last_received = Some(ReceivedUi {
                sender: display_name(&sender),
                file_name: file_name.clone(),
                path: path.clone(),
                size,
            });
            app.push_toast(
                ToastKind::Success,
                format!(
                    "已接收 LocalSend 文件「{file_name}」（{}）→ {}",
                    lanlink_core::format_bytes(size),
                    path.display()
                ),
            );
        }
        LocalSendEvent::SessionDone => {
            app.localsend.receiving = None;
        }
        LocalSendEvent::SendStarted {
            send_id,
            target_name,
            file_count,
            total_bytes,
        } => {
            let entry = app
                .localsend
                .outgoing
                .entry(send_id)
                .or_insert_with(|| OutgoingUi {
                    target_name: target_name.clone(),
                    file_count,
                    bytes_sent: 0,
                    total_bytes,
                    current_file: String::new(),
                });
            entry.target_name = target_name;
            entry.file_count = file_count;
            entry.total_bytes = total_bytes;
        }
        LocalSendEvent::SendProgress {
            send_id,
            file_name,
            bytes_sent,
            total_bytes,
        } => {
            if let Some(entry) = app.localsend.outgoing.get_mut(&send_id) {
                entry.current_file = file_name;
                entry.bytes_sent = bytes_sent;
                entry.total_bytes = total_bytes;
            }
        }
        LocalSendEvent::SendDone {
            send_id,
            target_name,
            uploaded,
            skipped,
        } => {
            app.localsend.outgoing.remove(&send_id);
            let name = display_name(&target_name);
            if uploaded == 0 {
                app.push_toast(ToastKind::Warn, format!("「{name}」没有接受任何文件。"));
            } else if skipped > 0 {
                app.push_toast(
                    ToastKind::Info,
                    format!("已向「{name}」发送 {uploaded} 个文件，另有 {skipped} 个未被接受。"),
                );
            } else {
                app.push_toast(
                    ToastKind::Success,
                    format!("已向「{name}」发送 {uploaded} 个 LocalSend 文件。"),
                );
            }
        }
        LocalSendEvent::SendFailed { send_id, error } => {
            let name = app
                .localsend
                .outgoing
                .remove(&send_id)
                .map(|entry| display_name(&entry.target_name))
                .unwrap_or_else(|| "LocalSend 设备".to_string());
            app.push_toast(
                ToastKind::Error,
                format!("向「{name}」发送 LocalSend 文件失败：{error}"),
            );
        }
    }
}

fn display_name(alias: &str) -> String {
    if alias.trim().is_empty() {
        "LocalSend 设备".to_string()
    } else {
        alias.trim().to_string()
    }
}

/// Check that LocalSend can offer files to this target and return the folder
/// the picker should start in.
pub fn prepare_file_picker(app: &mut LanLinkApp, fingerprint: &str) -> Option<PathBuf> {
    if app.localsend.handle.is_none() {
        app.push_toast(
            ToastKind::Warn,
            "LocalSend 兼容服务尚未启用；请先在设置 → 通用中开启并重启 LanLink。",
        );
        return None;
    }
    if !app.localsend.devices.contains_key(fingerprint) {
        app.push_toast(ToastKind::Warn, "这台 LocalSend 设备已离线，请刷新后再试。");
        return None;
    }
    Some(app.store.download_dir())
}

/// Await the native multi-file picker off the GPUI thread. Tests can supply a
/// `;`-separated list in `LANLINK_TEST_LOCALSEND_SEND_FILES` (inert otherwise).
pub async fn pick_files_to_send(start_dir: PathBuf) -> Option<Vec<PathBuf>> {
    match std::env::var("LANLINK_TEST_LOCALSEND_SEND_FILES") {
        Ok(value) if !value.trim().is_empty() => {
            return Some(
                value
                    .split(';')
                    .map(|part| part.trim())
                    .filter(|part| !part.is_empty())
                    .map(PathBuf::from)
                    .collect(),
            );
        }
        _ => {}
    }
    crate::util::pick_files("选择要发送给 LocalSend 设备的文件", &start_dir).await
}

/// Offer the files chosen in the dialog to the LocalSend device. The phone
/// still has to accept the request in its own app.
pub fn send_picked_files(app: &mut LanLinkApp, fingerprint: &str, paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let Some(handle) = app.localsend.handle.clone() else {
        app.push_toast(
            ToastKind::Warn,
            "LocalSend 兼容服务已停用，无法发送所选文件。",
        );
        return;
    };
    let Some(seen) = app.localsend.devices.get(fingerprint) else {
        app.push_toast(
            ToastKind::Warn,
            "这台 LocalSend 设备已离线，所选文件没有发送。",
        );
        return;
    };
    let target = seen.device.clone();
    let target_name = display_name(&target.alias);
    let send_id = handle.send_files(target.clone(), paths);
    app.localsend.outgoing.insert(
        send_id,
        OutgoingUi {
            target_name: target_name.clone(),
            file_count: 0,
            bytes_sent: 0,
            total_bytes: 0,
            current_file: "准备中…".to_string(),
        },
    );
    app.push_toast(
        ToastKind::Info,
        format!("正在向「{target_name}」发送；请在 iPhone 的 LocalSend 中确认接收。"),
    );
}

/// Accept or decline the current incoming LocalSend offer.
pub fn respond_incoming(app: &mut LanLinkApp, accept: bool) {
    let Some(request) = app.localsend.incoming.take() else {
        return;
    };
    let name = display_name(&request.sender.alias);
    if let Some(handle) = app.localsend.handle.as_ref() {
        handle.respond(request.request_id, accept);
    }
    if accept {
        let count = request.files.len();
        let total: u64 = request.files.iter().map(|file| file.size).sum();
        app.push_toast(
            ToastKind::Info,
            format!(
                "已接受「{name}」的 {count} 个文件（{}），正在接收…",
                lanlink_core::format_bytes(total)
            ),
        );
    } else {
        app.push_toast(ToastKind::Info, format!("已拒绝「{name}」的文件请求。"));
    }
}

pub fn shutdown(app: &mut LanLinkApp) {
    if let Some(handle) = app.localsend.handle.take() {
        handle.shutdown();
    }
    app.localsend.rx = None;
}
