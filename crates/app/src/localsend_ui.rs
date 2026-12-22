//! UI-side state and event pump for the experimental LocalSend bridge.
//!
//! LocalSend devices are deliberately kept apart from LanLink peers: they are
//! not stored in `peers.json`, have no conversation, and can only exchange
//! files with this computer after the local user accepts each offer.

use crate::app::{LanLinkApp, ToastKind};
use crate::theme;
use crate::util;
use eframe::egui::{
    self, Align, Color32, CornerRadius, Layout, Pos2, Rect, RichText, Sense, Ui, Vec2,
};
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

/// Open the native file picker and offer the chosen files to a LocalSend
/// device. The phone still has to accept the request in its own app.
pub fn pick_and_send_files(app: &mut LanLinkApp, fingerprint: &str) {
    let Some(handle) = app.localsend.handle.clone() else {
        app.push_toast(
            ToastKind::Warn,
            "LocalSend 兼容服务尚未启用；请先在设置 → 通用中开启并重启 LanLink。",
        );
        return;
    };
    let Some(seen) = app.localsend.devices.get(fingerprint) else {
        app.push_toast(ToastKind::Warn, "这台 LocalSend 设备已离线，请刷新后再试。");
        return;
    };
    let target = seen.device.clone();
    let target_name = display_name(&target.alias);
    let paths: Vec<PathBuf> = match std::env::var("LANLINK_TEST_LOCALSEND_SEND_FILES") {
        Ok(value) if !value.trim().is_empty() => value
            .split(';')
            .map(|part| part.trim())
            .filter(|part| !part.is_empty())
            .map(PathBuf::from)
            .collect(),
        _ => {
            let mut dialog = rfd::FileDialog::new().set_title("选择要发送给 LocalSend 设备的文件");
            let downloads = app.store.download_dir();
            if downloads.is_dir() {
                dialog = dialog.set_directory(&downloads);
            }
            match dialog.pick_files() {
                Some(paths) => paths,
                None => return,
            }
        }
    };
    if paths.is_empty() {
        return;
    }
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

// ---------------------------------------------------------------------------
// Sidebar section
// ---------------------------------------------------------------------------

/// Compact "LocalSend 设备" block drawn under LanLink's own discovered peers.
/// It is intentionally separate: these devices are unpaired and can only
/// receive/send files, never open a chat or remote-control session.
pub fn draw_section(app: &mut LanLinkApp, ui: &mut Ui) {
    let p = theme::palette();
    ui.horizontal(|ui| {
        ui.add(
            egui::Label::new(
                RichText::new("LocalSend 设备")
                    .font(theme::medium(10.8))
                    .color(p.text_muted),
            )
            .selectable(false),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (text, color) = match &app.localsend.status {
                LocalSendStatus::Ready { .. } => ("兼容已开启", p.success),
                LocalSendStatus::Starting => ("启动中…", p.text_muted),
                LocalSendStatus::Disabled => ("未启用", p.text_muted),
                LocalSendStatus::Unavailable(_) => ("不可用", p.warning),
            };
            ui.add(egui::Label::new(RichText::new(text).size(10.2).color(color)).selectable(false));
        });
    });
    ui.add_space(3.0);

    match app.localsend.status.clone() {
        LocalSendStatus::Disabled => {
            ui.add(
                egui::Label::new(
                    RichText::new("在「设置 → 通用」中启用 LocalSend 兼容并重启后，可与 iPhone 上的 LocalSend App 互传文件。")
                        .size(10.6)
                        .color(p.text_muted),
                )
                .wrap()
                .selectable(false),
            );
            return;
        }
        LocalSendStatus::Starting => {
            ui.add(
                egui::Label::new(
                    RichText::new("正在启动 HTTPS 与局域网发现…")
                        .size(10.8)
                        .color(p.text_muted),
                )
                .wrap()
                .selectable(false),
            );
            return;
        }
        LocalSendStatus::Unavailable(message) => {
            ui.add(
                egui::Label::new(
                    RichText::new(format!(
                        "LocalSend 兼容不可用：{message}\n如果电脑上同时运行了 LocalSend 桌面版，请先退出其中一个。"
                    ))
                    .size(10.6)
                    .color(p.warning),
                )
                .wrap()
                .selectable(false),
            );
            return;
        }
        LocalSendStatus::Ready { .. } => {}
    }

    let mut devices: Vec<LocalSendDevice> = app
        .localsend
        .devices
        .values()
        .map(|seen| seen.device.clone())
        .collect();
    devices.sort_by_key(|device| device.alias.to_lowercase());
    let outgoing: Vec<OutgoingUi> = app.localsend.outgoing.values().cloned().collect();
    let receiving = app.localsend.receiving.clone();
    let last_received = app.localsend.last_received.clone();

    if devices.is_empty() {
        ui.add(
            egui::Label::new(
                RichText::new("正在寻找 LocalSend 设备…\n在 iPhone 上打开 LocalSend，保持同一 Wi-Fi；它会在「附近设备」中看到本机。")
                    .size(10.6)
                    .color(p.text_muted),
            )
            .wrap()
            .selectable(false),
        );
    } else {
        let mut send_to: Option<String> = None;
        for device in &devices {
            let fp = device.fingerprint.clone();
            let width = ui.available_width();
            let height = 48.0;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
            let hovered = ui.rect_contains_pointer(rect);
            let painter = ui.painter_at(rect);
            if hovered {
                painter.rect_filled(rect, CornerRadius::same(6), p.surface);
            }
            let ring = if hovered { p.surface } else { p.sidebar };
            let name = display_name(&device.alias);
            theme::paint_avatar(
                &painter,
                Pos2::new(rect.left() + 16.0, rect.center().y),
                15.0,
                &name,
                Some(true),
                ring,
            );
            let text_left = rect.left() + 40.0;
            let action_w = 58.0;
            let title_max = (rect.right() - action_w - text_left - 8.0).max(30.0);
            let title_g = theme::truncating(ui, &name, theme::medium(12.8), p.text, title_max);
            painter.galley(Pos2::new(text_left, rect.top() + 6.0), title_g, p.text);
            let model = device
                .device_model
                .as_deref()
                .map(str::trim)
                .filter(|model| !model.is_empty());
            let kind = lanlink_core::localsend::device_type_label(device);
            let sub = match model {
                Some(model) => format!("LocalSend · {kind} · {model}"),
                None => format!("LocalSend · {kind}"),
            };
            let sub_g =
                theme::truncating(ui, &sub, theme::regular(10.3), p.text_secondary, title_max);
            painter.galley(
                Pos2::new(text_left, rect.top() + 24.5),
                sub_g,
                p.text_secondary,
            );

            let btn_rect = Rect::from_center_size(
                Pos2::new(rect.right() - 8.0 - action_w * 0.5, rect.center().y),
                Vec2::new(action_w, 25.0),
            );
            let pal = theme::ButtonPalette {
                fill: Color32::TRANSPARENT,
                hover: p.accent_soft,
                active: p.accent_soft,
                fg: p.accent_text,
                hover_fg: p.accent_text,
                stroke: p.accent_text,
            };
            let resp = theme::painted_button(
                ui,
                btn_rect,
                ui.make_persistent_id(("localsend-send", &fp)),
                "发文件",
                pal,
                11.0,
            );
            if resp.clicked() {
                send_to = Some(fp.clone());
            }
        }
        if let Some(fp) = send_to {
            pick_and_send_files(app, &fp);
        }
        ui.add_space(3.0);
        ui.add(
            egui::Label::new(
                RichText::new("点「发文件」由电脑发起；手机端仍需在 LocalSend 中确认。对方从小程序发起时，本机会先询问再接收。")
                    .size(9.8)
                    .color(p.text_muted),
            )
            .wrap()
            .selectable(false),
        );
    }

    for sending in &outgoing {
        let pct = if sending.total_bytes > 0 {
            format!(
                "{:.0}%",
                (sending.bytes_sent.min(sending.total_bytes) as f64 / sending.total_bytes as f64
                    * 100.0)
            )
        } else {
            String::new()
        };
        let current = if sending.current_file.is_empty() {
            "等待确认…".to_string()
        } else {
            sending.current_file.clone()
        };
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "发送给「{}」 {pct} · {current}",
                    display_name(&sending.target_name)
                ))
                .size(10.3)
                .color(p.accent_text),
            )
            .truncate()
            .selectable(false),
        );
    }
    if let Some(receiving) = &receiving {
        let pct = if receiving.total_bytes > 0 {
            format!(
                "{:.0}%",
                (receiving.bytes_received.min(receiving.total_bytes) as f64
                    / receiving.total_bytes as f64
                    * 100.0)
            )
        } else {
            String::new()
        };
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "正在接收「{}」的 {} {pct}",
                    display_name(&receiving.sender),
                    receiving.file_name
                ))
                .size(10.3)
                .color(p.accent_text),
            )
            .truncate()
            .selectable(false),
        );
    }
    if let Some(received) = &last_received {
        let mut reveal = false;
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(format!("最近接收：{}", received.file_name))
                        .size(10.2)
                        .color(p.text_secondary),
                )
                .truncate()
                .selectable(false),
            );
            if theme::tiny_button(ui, "定位", false).clicked() {
                reveal = true;
            }
        });
        if reveal {
            util::reveal_path(app, &received.path);
        }
        let _ = (received.size, &received.sender);
    }
}
