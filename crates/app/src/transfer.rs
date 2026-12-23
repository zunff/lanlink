//! Application-level file transfer state machine.
//!
//! Sending: hash (streaming BLAKE3) → FileOffer → FileAccept(offset) → chunked
//! send → FileDone → FileResult. Receiving: FileOffer → sanitise name → create
//! `<dest>.part` → FileAccept(offset) → append chunks → verify BLAKE3 → rename
//! → FileResult. All heavy I/O runs on Tokio worker / blocking threads and
//! reports back to the UI thread through `UiMsg`.

use crate::app::{LanLinkApp, MainView, ToastKind, UiMsg};
use crate::util;
use anyhow::{bail, Context, Result};
use lanlink_core::protocol::{
    ChatMessage, Conversation, DeliveryState, MessageBody, WireMessage, FILE_CHUNK_SIZE,
};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio::task::JoinHandle;

/// Upper sanity bound for a single incoming file (4 TiB).
const MAX_FILE_SIZE: u64 = 4 * 1024 * 1024 * 1024 * 1024;
/// Receiver sends a FileAck after at least this many bytes (or 200 ms).
const ACK_BYTES: u64 = 1024 * 1024;

#[derive(Default)]
pub struct TransferBook {
    pub outgoing: HashMap<String, OutgoingTransfer>,
    pub incoming: HashMap<String, IncomingTransfer>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum OutPhase {
    /// Hashing the file before the offer can be sent.
    Preparing,
    /// FileOffer sent (or about to be sent), waiting for FileAccept.
    WaitingAccept,
    /// Streaming chunks.
    Sending,
    /// FileDone sent, waiting for the receiver's FileResult.
    Verifying,
    /// Receiver confirmed the BLAKE3 hash.
    Done,
    /// Connection/peer unavailable; will re-offer on PeerOnline.
    WaitingReconnect(String),
    /// Permanent failure with a human-readable reason.
    Failed(String),
}

pub struct OutgoingTransfer {
    pub conversation_id: String,
    pub message_id: String,
    pub peer_id: String,
    pub file_path: PathBuf,
    pub name: String,
    pub size: u64,
    pub hash: Option<String>,
    pub phase: OutPhase,
    /// Bytes the send loop has pushed into the link.
    pub bytes_sent: u64,
    /// Bytes the receiver has acknowledged (FileAck).
    pub bytes_acked: u64,
    pub last_error: Option<String>,
    /// Current chunk-sending task (aborted on cancel/offline/re-offer).
    pub task: Option<JoinHandle<()>>,
    pub last_progress_at: Instant,
    pub done_at: Option<Instant>,
}

impl OutgoingTransfer {
    pub fn progress(&self) -> f32 {
        if self.size == 0 {
            0.0
        } else {
            (self.bytes_sent.min(self.size) as f32 / self.size as f32).clamp(0.0, 1.0)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum InPhase {
    Receiving,
    Verifying,
    Done,
    Failed(String),
}

pub struct IncomingTransfer {
    pub peer_id: String,
    pub name: String,
    pub size: u64,
    pub expected_hash: String,
    pub bytes_received: u64,
    pub bytes_acked: u64,
    pub last_ack_at: Instant,
    pub dest: PathBuf,
    pub part_path: PathBuf,
    pub file: Option<File>,
    pub phase: InPhase,
    pub last_error: Option<String>,
    pub last_progress_at: Instant,
    pub done_at: Option<Instant>,
}

impl IncomingTransfer {
    pub fn progress(&self) -> f32 {
        if self.size == 0 {
            0.0
        } else {
            (self.bytes_received.min(self.size) as f32 / self.size as f32).clamp(0.0, 1.0)
        }
    }
}

// ---------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------

/// Native "pick files" dialog + start one outgoing transfer per chosen file.
/// Called on the UI thread (rfd is blocking by design on desktop).
pub fn pick_and_send_files(app: &mut LanLinkApp) {
    let Some(conv_id) = app.selected_conv.clone() else {
        return;
    };
    let Some(conv) = app.store.conversation(&conv_id).cloned() else {
        return;
    };
    // Native file dialog. A testing hook allows automation to send files
    // without driving the OS picker: set `LANLINK_TEST_SEND_FILES` to one or
    // more `;`-separated absolute paths. It is inert unless the variable is set.
    let paths: Vec<PathBuf> = match std::env::var("LANLINK_TEST_SEND_FILES") {
        Ok(v) if !v.trim().is_empty() => v
            .split(';')
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect(),
        _ => {
            let mut dialog = rfd::FileDialog::new().set_title("选择要发送的文件");
            let downloads = app.store.download_dir();
            if downloads.is_dir() {
                dialog = dialog.set_directory(&downloads);
            }
            match dialog.pick_files() {
                Some(p) => p,
                None => return,
            }
        }
    };
    if paths.is_empty() {
        return;
    }
    for path in paths {
        start_outgoing_file(app, conv.clone(), path);
    }
}

/// Start a transfer for `path` in `conv`: optionally can also be called from
/// future drag-and-drop handling.
pub fn start_outgoing_file(app: &mut LanLinkApp, conv: Conversation, path: PathBuf) {
    let self_id = app.self_id.clone();

    if conv.kind == lanlink_core::ConversationKind::Direct {
        if let Some(peer) = conv.other_members(&self_id).next() {
            if app.store.peer(peer).is_none() {
                app.push_toast(ToastKind::Warn, "对方已解除配对，无法继续发送文件。");
                return;
            }
        }
    }

    let meta = match std::fs::metadata(&path) {
        Ok(m) => m,
        Err(e) => {
            app.push_toast(
                ToastKind::Error,
                format!("无法读取「{}」：{e}", path.display()),
            );
            return;
        }
    };
    if !meta.is_file() {
        app.push_toast(ToastKind::Warn, "只能发送文件，不能发送文件夹。");
        return;
    }
    let size = meta.len();
    if size > MAX_FILE_SIZE {
        app.push_toast(ToastKind::Warn, "文件过大（超过 4 TB），无法发送。");
        return;
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_string())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "file".to_string());

    let others: Vec<String> = conv
        .other_members(&self_id)
        .map(|s| s.to_string())
        .collect();
    let Some(peer_id) = others
        .iter()
        .find(|id| app.node.link(id).is_some())
        .cloned()
        .or_else(|| others.first().cloned())
    else {
        app.push_toast(ToastKind::Warn, "这个会话里还没有可以发送的对象。");
        return;
    };
    if others.len() > 1 && app.node.link(&peer_id).is_some() {
        app.push_toast(ToastKind::Info, "当前版本的群聊文件只发送给一位在线成员。");
    }

    let transfer_id = uuid::Uuid::new_v4().to_string();
    let msg = ChatMessage {
        id: uuid::Uuid::new_v4().to_string(),
        conversation_id: conv.id.clone(),
        sender: self_id,
        sender_name: app.store.settings.name.clone(),
        timestamp_ms: lanlink_core::now_ms(),
        body: MessageBody::File {
            transfer_id: transfer_id.clone(),
            name: name.clone(),
            size,
        },
        state: DeliveryState::Pending,
    };

    app.store.push_message(msg.clone());
    app.persist_state();
    app.scroll_to_bottom = true;

    let ui_tx = app.ui_tx.clone();
    let hash_path = path.clone();
    let hash_tid = transfer_id.clone();
    app.rt.spawn_blocking(move || {
        let res = hash_file_streaming(&hash_path);
        match res {
            Ok(hash) => {
                let _ = ui_tx.send(UiMsg::TransferHashDone {
                    transfer_id: hash_tid,
                    hash,
                });
            }
            Err(e) => {
                let _ = ui_tx.send(UiMsg::TransferHashFailed {
                    transfer_id: hash_tid,
                    error: format!("{e:#}"),
                });
            }
        }
    });

    let now = Instant::now();
    app.transfers.outgoing.insert(
        transfer_id.clone(),
        OutgoingTransfer {
            conversation_id: conv.id.clone(),
            message_id: msg.id,
            peer_id,
            file_path: path,
            name,
            size,
            hash: None,
            phase: OutPhase::Preparing,
            bytes_sent: 0,
            bytes_acked: 0,
            last_error: None,
            task: None,
            last_progress_at: now,
            done_at: None,
        },
    );
}

// ---------------------------------------------------------------------------
// Hashing helpers (run on blocking threads; never hold UI state)
// ---------------------------------------------------------------------------

fn hash_file_streaming(path: &Path) -> Result<String> {
    let mut file = File::open(path).with_context(|| format!("无法打开文件 {}", path.display()))?;
    let mut hasher = blake3::Hasher::new();
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .with_context(|| format!("读取文件 {} 失败", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

// ---------------------------------------------------------------------------
// UI-channel messages (background task → UI thread)
// ---------------------------------------------------------------------------

/// Handles transfer-related `UiMsg`s. Returns `Err(msg)` when the message is
/// not a transfer message (so the caller can hand it to another module).
pub fn handle_transfer_ui_msg(app: &mut LanLinkApp, msg: UiMsg) -> std::result::Result<(), UiMsg> {
    match msg {
        UiMsg::TransferHashDone { transfer_id, hash } => {
            let online = {
                let Some(out) = app.transfers.outgoing.get_mut(&transfer_id) else {
                    return Ok(());
                };
                if !matches!(out.phase, OutPhase::Preparing) {
                    return Ok(());
                }
                out.hash = Some(hash);
                app.node.link(&out.peer_id).is_some()
            };
            if online {
                send_offer_for(app, &transfer_id);
            } else if let Some(out) = app.transfers.outgoing.get_mut(&transfer_id) {
                out.phase = OutPhase::WaitingReconnect("等待设备上线".to_string());
            }
            Ok(())
        }
        UiMsg::TransferHashFailed { transfer_id, error } => {
            let name = app
                .transfers
                .outgoing
                .get(&transfer_id)
                .map(|o| o.name.clone())
                .unwrap_or_default();
            fail_out(app, &transfer_id, format!("无法读取文件：{error}"));
            app.push_toast(
                ToastKind::Error,
                format!("「{name}」发送失败：无法读取文件（{error}）"),
            );
            Ok(())
        }
        UiMsg::TransferProgress { transfer_id, sent } => {
            if let Some(out) = app.transfers.outgoing.get_mut(&transfer_id) {
                // Only an actively-sending transfer advances its progress.
                // Late progress messages must never disturb a finished or
                // failed transfer (they can be queued behind a fast FileResult).
                if matches!(out.phase, OutPhase::Sending) && sent > out.bytes_sent {
                    out.bytes_sent = sent.min(out.size);
                    out.last_progress_at = Instant::now();
                }
            }
            Ok(())
        }
        UiMsg::TransferVerifying { transfer_id } => {
            if let Some(out) = app.transfers.outgoing.get_mut(&transfer_id) {
                // The receiver may verify a tiny file and send FileResult so
                // fast that it is processed before this UI message (node
                // events are drained first). Only a still-sending transfer
                // may move to "verifying"; Done/Failed/WaitingReconnect win.
                if matches!(out.phase, OutPhase::Sending) {
                    out.phase = OutPhase::Verifying;
                    out.bytes_sent = out.size;
                    out.last_progress_at = Instant::now();
                }
            }
            Ok(())
        }
        UiMsg::TransferSendFailed { transfer_id, error } => {
            let name = app
                .transfers
                .outgoing
                .get(&transfer_id)
                .map(|o| o.name.clone())
                .unwrap_or_default();
            fail_out(app, &transfer_id, error.clone());
            app.push_toast(ToastKind::Error, format!("发送「{name}」失败：{error}"));
            Ok(())
        }
        UiMsg::TransferLinkLost { transfer_id, error } => {
            let peer_id = {
                let Some(out) = app.transfers.outgoing.get_mut(&transfer_id) else {
                    return Ok(());
                };
                match out.phase {
                    OutPhase::WaitingAccept | OutPhase::Sending | OutPhase::Verifying => {
                        if let Some(t) = out.task.take() {
                            t.abort();
                        }
                        out.phase = OutPhase::WaitingReconnect("连接已断开，等待重连".to_string());
                        out.last_error = Some(error.clone());
                        Some(out.peer_id.clone())
                    }
                    _ => None,
                }
            };
            if let Some(peer) = peer_id {
                let now = Instant::now();
                let key = format!("transfer-link:{peer}");
                let recent = app
                    .last_link_error_at
                    .get(&key)
                    .map(|t| now.saturating_duration_since(*t) < Duration::from_secs(5))
                    .unwrap_or(false);
                app.last_link_error_at.insert(key, now);
                if !recent {
                    app.push_toast(
                        ToastKind::Warn,
                        "连接已断开，文件将在对方重新上线后自动续传。",
                    );
                }
            }
            Ok(())
        }
        UiMsg::TransferVerifyDone {
            transfer_id,
            ok,
            error,
        } => {
            finish_incoming_verify(app, &transfer_id, ok, error);
            Ok(())
        }
        other => Err(other),
    }
}

// ---------------------------------------------------------------------------
// Incoming wire messages
// ---------------------------------------------------------------------------

/// Handles file-protocol wire messages. Returns `Err(message)` when the
/// message is not a file-transfer message.
pub fn handle_transfer_message(
    app: &mut LanLinkApp,
    from: &str,
    message: WireMessage,
) -> std::result::Result<(), WireMessage> {
    match message {
        WireMessage::FileOffer {
            transfer_id,
            conversation,
            message,
            name,
            size,
            blake3,
        } => {
            on_file_offer(
                app,
                from,
                transfer_id,
                conversation,
                message,
                name,
                size,
                blake3,
            );
            Ok(())
        }
        WireMessage::FileAccept {
            transfer_id,
            offset,
        } => {
            on_file_accept(app, from, transfer_id, offset);
            Ok(())
        }
        WireMessage::FileReject {
            transfer_id,
            reason,
        } => {
            on_file_reject(app, from, &transfer_id, reason);
            Ok(())
        }
        WireMessage::FileChunk {
            transfer_id,
            offset,
            data,
        } => {
            on_file_chunk(app, from, transfer_id, offset, data);
            Ok(())
        }
        WireMessage::FileDone { transfer_id } => {
            on_file_done(app, from, transfer_id);
            Ok(())
        }
        WireMessage::FileResult {
            transfer_id,
            ok,
            error,
        } => {
            on_file_result(app, from, &transfer_id, ok, error);
            Ok(())
        }
        WireMessage::FileAck {
            transfer_id,
            received,
        } => {
            on_file_ack(app, from, &transfer_id, received);
            Ok(())
        }
        WireMessage::FileCancel {
            transfer_id,
            reason,
        } => {
            on_file_cancel(app, from, transfer_id, reason);
            Ok(())
        }
        other => Err(other),
    }
}

fn send_control(app: &mut LanLinkApp, peer: &str, msg: WireMessage) {
    if !app.send_reliable(peer, msg) {
        // Peer offline: control replies are best-effort. The sender will
        // re-offer on reconnect and we answer from persisted in-memory state.
    }
}

fn on_file_offer(
    app: &mut LanLinkApp,
    from: &str,
    transfer_id: String,
    conversation: Conversation,
    message: ChatMessage,
    name: String,
    size: u64,
    blake3: String,
) {
    // Chat-level: conversation + message push, dedup by message id.
    let mut dirty = false;
    if app.store.conversation(&conversation.id).is_none()
        && app.store.add_conversation(conversation.clone())
    {
        dirty = true;
    }
    let already = app.store.message(&message.id).is_some();
    if !already {
        let mut m = message.clone();
        m.state = DeliveryState::Delivered;
        if m.conversation_id != conversation.id {
            m.conversation_id = conversation.id.clone();
        }
        if m.sender.is_empty() {
            m.sender = from.to_string();
        }
        if m.sender_name.is_empty() {
            m.sender_name = app.peer_name(from);
        }
        app.store.push_message(m);
        dirty = true;
        let viewing = app.view == MainView::Chat
            && app.selected_conv.as_deref() == Some(conversation.id.as_str());
        if !viewing {
            *app.unread.entry(conversation.id.clone()).or_insert(0) += 1;
        }
    }
    if dirty {
        app.persist_state();
    }
    // Always acknowledge the file message itself.
    send_control(
        app,
        from,
        WireMessage::ChatAck {
            conversation_id: conversation.id.clone(),
            message_id: message.id.clone(),
        },
    );

    // Re-offer of a transfer we already know about: reply with our current
    // offset so the sender can resume (or learn that we are already done).
    if let Some(existing) = app.transfers.incoming.get(&transfer_id) {
        if existing.peer_id != from {
            return;
        }
        match existing.phase.clone() {
            InPhase::Receiving | InPhase::Verifying => {
                let off = existing.bytes_received;
                send_control(
                    app,
                    from,
                    WireMessage::FileAccept {
                        transfer_id,
                        offset: off,
                    },
                );
            }
            InPhase::Done => {
                let off = existing.bytes_received;
                send_control(
                    app,
                    from,
                    WireMessage::FileAccept {
                        transfer_id,
                        offset: off,
                    },
                );
            }
            InPhase::Failed(reason) => {
                send_control(
                    app,
                    from,
                    WireMessage::FileReject {
                        transfer_id,
                        reason: format!("此前接收失败：{reason}"),
                    },
                );
            }
        }
        return;
    }

    // Validate metadata (defensive; the peer is trusted but bugs happen).
    let valid_hash = blake3.len() == 64 && blake3.bytes().all(|b| b.is_ascii_hexdigit());
    if !valid_hash {
        send_control(
            app,
            from,
            WireMessage::FileReject {
                transfer_id,
                reason: "文件校验信息无效".to_string(),
            },
        );
        app.push_toast(
            ToastKind::Warn,
            "对方发来的文件缺少有效的校验信息，已拒绝。",
        );
        return;
    }
    if size > MAX_FILE_SIZE {
        send_control(
            app,
            from,
            WireMessage::FileReject {
                transfer_id,
                reason: "文件过大".to_string(),
            },
        );
        app.push_toast(ToastKind::Warn, "对方发来的文件过大，已拒绝。");
        return;
    }

    let dir = app.store.download_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        send_control(
            app,
            from,
            WireMessage::FileReject {
                transfer_id,
                reason: "无法创建下载目录".to_string(),
            },
        );
        app.push_toast(
            ToastKind::Error,
            format!("无法创建下载目录 {}：{e}", dir.display()),
        );
        return;
    }

    let clean = util::sanitize_file_name(&name);
    let mut dest: Option<PathBuf> = None;
    let mut file: Option<File> = None;
    for _ in 0..64 {
        let taken = |p: &Path| {
            app.transfers
                .incoming
                .values()
                .any(|i| i.dest == p && !matches!(i.phase, InPhase::Done | InPhase::Failed(_)))
        };
        let candidate = util::unique_dest(&dir, &clean, &taken);
        let part = util::part_path_for(&candidate);
        match OpenOptions::new().write(true).create_new(true).open(&part) {
            Ok(f) => {
                dest = Some(candidate);
                file = Some(f);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                let reason = format!("无法创建临时文件：{e}");
                send_control(
                    app,
                    from,
                    WireMessage::FileReject {
                        transfer_id,
                        reason: reason.clone(),
                    },
                );
                app.push_toast(ToastKind::Error, format!("接收文件失败：{reason}"));
                return;
            }
        }
    }
    let (Some(dest), Some(file)) = (dest, file) else {
        send_control(
            app,
            from,
            WireMessage::FileReject {
                transfer_id,
                reason: "无法找到可用的文件名".to_string(),
            },
        );
        app.push_toast(ToastKind::Warn, "无法为接收的文件找到可用的文件名。");
        return;
    };

    let part_path = util::part_path_for(&dest);
    let now = Instant::now();
    let display_name = dest
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| clean.clone());
    app.transfers.incoming.insert(
        transfer_id.clone(),
        IncomingTransfer {
            peer_id: from.to_string(),
            name: display_name,
            size,
            expected_hash: blake3.to_ascii_lowercase(),
            bytes_received: 0,
            bytes_acked: 0,
            last_ack_at: now,
            dest,
            part_path,
            file: Some(file),
            phase: InPhase::Receiving,
            last_error: None,
            last_progress_at: now,
            done_at: None,
        },
    );
    // Auto-accept from offset 0.
    send_control(
        app,
        from,
        WireMessage::FileAccept {
            transfer_id,
            offset: 0,
        },
    );
}

fn on_file_accept(app: &mut LanLinkApp, from: &str, transfer_id: String, offset: u64) {
    let info = {
        let Some(out) = app.transfers.outgoing.get(&transfer_id) else {
            return;
        };
        if out.peer_id != from {
            return;
        }
        if out.hash.is_none() {
            return;
        }
        if offset > out.size {
            None
        } else {
            Some((out.file_path.clone(), out.size, out.name.clone()))
        }
    };
    let Some((path, size, _name)) = info else {
        let name = app
            .transfers
            .outgoing
            .get(&transfer_id)
            .map(|o| o.name.clone())
            .unwrap_or_default();
        fail_out(app, &transfer_id, "对方请求的续传位置无效".to_string());
        send_control(
            app,
            from,
            WireMessage::FileCancel {
                transfer_id: transfer_id.clone(),
                reason: "续传位置无效".to_string(),
            },
        );
        app.push_toast(
            ToastKind::Error,
            format!("发送「{name}」失败：对方请求了无效的续传位置。"),
        );
        return;
    };

    // Abort any previous sender task before starting the new range.
    if let Some(out) = app.transfers.outgoing.get_mut(&transfer_id) {
        if let Some(t) = out.task.take() {
            t.abort();
        }
        out.bytes_sent = offset;
        out.bytes_acked = offset;
        out.last_progress_at = Instant::now();
        out.last_error = None;
        out.phase = if offset == size {
            OutPhase::Verifying
        } else {
            OutPhase::Sending
        };
    }

    let Some(link) = app.node.link(from) else {
        if let Some(out) = app.transfers.outgoing.get_mut(&transfer_id) {
            out.phase = OutPhase::WaitingReconnect("等待设备上线".to_string());
        }
        return;
    };
    let ui_tx = app.ui_tx.clone();
    let tid = transfer_id.clone();

    // A zero-length (or already fully acked) file skips straight to FileDone.
    if offset == size {
        let link_done = link.clone();
        app.rt.spawn(async move {
            if let Err(e) = link_done
                .send(&WireMessage::FileDone {
                    transfer_id: tid.clone(),
                })
                .await
            {
                let _ = ui_tx.send(UiMsg::TransferLinkLost {
                    transfer_id: tid,
                    error: format!("{e:#}"),
                });
            }
        });
        return;
    }

    let path = path.clone();
    let tid = transfer_id.clone();
    let task = app.rt.spawn(async move {
        let mut file = match tokio::fs::File::open(&path).await {
            Ok(f) => f,
            Err(e) => {
                let _ = ui_tx.send(UiMsg::TransferSendFailed {
                    transfer_id: tid,
                    error: format!("无法打开文件：{e}"),
                });
                return;
            }
        };
        if let Err(e) = file.seek(std::io::SeekFrom::Start(offset)).await {
            let _ = ui_tx.send(UiMsg::TransferSendFailed {
                transfer_id: tid,
                error: format!("无法定位文件读取位置：{e}"),
            });
            return;
        }
        let mut buf = vec![0u8; FILE_CHUNK_SIZE];
        let mut pos = offset;
        loop {
            let n = match file.read(&mut buf).await {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) => {
                    let _ = ui_tx.send(UiMsg::TransferSendFailed {
                        transfer_id: tid,
                        error: format!("读取文件失败：{e}"),
                    });
                    return;
                }
            };
            let chunk = WireMessage::FileChunk {
                transfer_id: tid.clone(),
                offset: pos,
                data: buf[..n].to_vec(),
            };
            if let Err(e) = link.send(&chunk).await {
                let _ = ui_tx.send(UiMsg::TransferLinkLost {
                    transfer_id: tid,
                    error: format!("{e:#}"),
                });
                return;
            }
            pos += n as u64;
            let _ = ui_tx.send(UiMsg::TransferProgress {
                transfer_id: tid.clone(),
                sent: pos,
            });
        }
        if pos != size {
            let _ = ui_tx.send(UiMsg::TransferSendFailed {
                transfer_id: tid,
                error: format!("文件在发送过程中发生了变化（已发送 {pos} 字节，应为 {size} 字节）"),
            });
            return;
        }
        if let Err(e) = link
            .send(&WireMessage::FileDone {
                transfer_id: tid.clone(),
            })
            .await
        {
            let _ = ui_tx.send(UiMsg::TransferLinkLost {
                transfer_id: tid,
                error: format!("{e:#}"),
            });
            return;
        }
        let _ = ui_tx.send(UiMsg::TransferVerifying { transfer_id: tid });
    });
    if let Some(out) = app.transfers.outgoing.get_mut(&transfer_id) {
        out.task = Some(task);
    }
}

fn on_file_reject(app: &mut LanLinkApp, from: &str, transfer_id: &str, reason: String) {
    let info = {
        let Some(out) = app.transfers.outgoing.get(transfer_id) else {
            return;
        };
        if out.peer_id != from {
            return;
        }
        (out.name.clone(), out.phase.clone())
    };
    let (name, phase) = info;
    if matches!(phase, OutPhase::Done | OutPhase::Failed(_)) {
        return;
    }
    let detail = if reason.trim().is_empty() {
        "对方拒绝接收".to_string()
    } else {
        format!("对方拒绝接收：{reason}")
    };
    fail_out(app, transfer_id, detail.clone());
    app.push_toast(ToastKind::Warn, format!("「{name}」{detail}"));
}

fn on_file_chunk(
    app: &mut LanLinkApp,
    from: &str,
    transfer_id: String,
    offset: u64,
    data: Vec<u8>,
) {
    let Some(inm) = app.transfers.incoming.get(&transfer_id) else {
        // Unknown transfer (maybe we already cleaned it up): ask the sender to stop.
        send_control(
            app,
            from,
            WireMessage::FileCancel {
                transfer_id,
                reason: "未知的文件传输".to_string(),
            },
        );
        return;
    };
    if inm.peer_id != from {
        return;
    }
    if !matches!(inm.phase, InPhase::Receiving) {
        // Stray chunk for a transfer that is verifying / done / failed: ignore.
        return;
    }
    let expected = inm.bytes_received;
    let size = inm.size;
    if offset != expected {
        fail_incoming(
            app,
            &transfer_id,
            format!("数据块顺序错误（收到偏移 {offset}，期望 {expected}）"),
            true,
        );
        return;
    }
    if data.is_empty() {
        return;
    }
    let Some(new_total) = expected.checked_add(data.len() as u64) else {
        fail_incoming(app, &transfer_id, "收到的数据长度溢出".to_string(), true);
        return;
    };
    if new_total > size {
        fail_incoming(
            app,
            &transfer_id,
            format!("收到的数据超出文件大小（{new_total} > {size}）"),
            true,
        );
        return;
    }

    let now = Instant::now();
    let mut write_err: Option<String> = None;
    let mut ack_due = false;
    {
        let Some(inm) = app.transfers.incoming.get_mut(&transfer_id) else {
            return;
        };
        match inm.file.as_mut() {
            Some(file) => {
                if let Err(e) = file.write_all(&data) {
                    write_err = Some(format!("写入文件失败：{e}"));
                }
            }
            None => write_err = Some("文件句柄不可用".to_string()),
        }
        if write_err.is_none() {
            inm.bytes_received = new_total;
            inm.last_progress_at = now;
            if new_total >= size
                || new_total.saturating_sub(inm.bytes_acked) >= ACK_BYTES
                || now.saturating_duration_since(inm.last_ack_at) >= Duration::from_millis(200)
            {
                inm.bytes_acked = new_total;
                inm.last_ack_at = now;
                ack_due = true;
            }
        }
    }
    if let Some(err) = write_err {
        fail_incoming(app, &transfer_id, err, true);
        return;
    }
    if ack_due {
        let received = app
            .transfers
            .incoming
            .get(&transfer_id)
            .map(|i| i.bytes_received)
            .unwrap_or(0);
        if let Some(link) = app.node.link(from) {
            // Progress acks are advisory: drop them if the queue is busy.
            let _ = link.try_send(&WireMessage::FileAck {
                transfer_id,
                received,
            });
        }
    }
}

fn on_file_done(app: &mut LanLinkApp, from: &str, transfer_id: String) {
    let state = {
        let Some(inm) = app.transfers.incoming.get(&transfer_id) else {
            return;
        };
        if inm.peer_id != from {
            return;
        }
        (
            inm.phase.clone(),
            inm.bytes_received,
            inm.size,
            inm.expected_hash.clone(),
            inm.part_path.clone(),
        )
    };
    let (phase, received, size, expected_hash, part) = state;
    match phase {
        InPhase::Done => {
            // Sender missed our FileResult (e.g. reconnect): repeat it.
            send_control(
                app,
                from,
                WireMessage::FileResult {
                    transfer_id,
                    ok: true,
                    error: None,
                },
            );
            return;
        }
        InPhase::Verifying => return,
        InPhase::Failed(reason) => {
            send_control(
                app,
                from,
                WireMessage::FileResult {
                    transfer_id,
                    ok: false,
                    error: Some(reason),
                },
            );
            return;
        }
        InPhase::Receiving => {}
    }

    if received != size {
        let reason = format!("文件不完整：收到 {received} / {size} 字节");
        fail_incoming(app, &transfer_id, reason.clone(), false);
        send_control(
            app,
            from,
            WireMessage::FileResult {
                transfer_id,
                ok: false,
                error: Some(reason),
            },
        );
        return;
    }

    // Close the write handle before hashing/renaming (required on Windows).
    if let Some(inm) = app.transfers.incoming.get_mut(&transfer_id) {
        if let Some(file) = inm.file.take() {
            let _ = file.sync_all();
            drop(file);
        }
        inm.phase = InPhase::Verifying;
        inm.last_progress_at = Instant::now();
    }
    let ui_tx = app.ui_tx.clone();
    app.rt.spawn_blocking(move || {
        let res = verify_hash(&part, &expected_hash);
        match res {
            Ok(()) => {
                let _ = ui_tx.send(UiMsg::TransferVerifyDone {
                    transfer_id,
                    ok: true,
                    error: None,
                });
            }
            Err(e) => {
                let _ = ui_tx.send(UiMsg::TransferVerifyDone {
                    transfer_id,
                    ok: false,
                    error: Some(format!("{e:#}")),
                });
            }
        }
    });
}

fn verify_hash(part: &Path, expected: &str) -> Result<()> {
    let actual = hash_file_streaming(part).with_context(|| "读取临时文件失败")?;
    if actual.eq_ignore_ascii_case(expected) {
        Ok(())
    } else {
        bail!("BLAKE3 校验不匹配（文件可能已损坏）");
    }
}

fn finish_incoming_verify(
    app: &mut LanLinkApp,
    transfer_id: &str,
    ok: bool,
    error: Option<String>,
) {
    let Some(inm) = app.transfers.incoming.get(transfer_id) else {
        return;
    };
    if !matches!(inm.phase, InPhase::Verifying) {
        return;
    }
    let peer = inm.peer_id.clone();
    let name = inm.name.clone();
    let size = inm.size;
    let mut dest = inm.dest.clone();
    let part = inm.part_path.clone();

    if !ok {
        let reason = error.unwrap_or_else(|| "文件校验失败".to_string());
        if let Some(inm) = app.transfers.incoming.get_mut(transfer_id) {
            inm.phase = InPhase::Failed(reason.clone());
            inm.last_error = Some(reason.clone());
        }
        let _ = std::fs::remove_file(&part);
        send_control(
            app,
            &peer,
            WireMessage::FileResult {
                transfer_id: transfer_id.to_string(),
                ok: false,
                error: Some(reason.clone()),
            },
        );
        app.push_toast(ToastKind::Error, format!("接收「{name}」失败：{reason}"));
        return;
    }

    // Move the verified .part file to its final name. If another file appeared
    // at the destination meanwhile, pick a fresh " (n)" suffix instead of
    // overwriting anything.
    let mut renamed = false;
    let mut last_err: Option<String> = None;
    for attempt in 0..64u32 {
        let candidate = if attempt == 0 {
            dest.clone()
        } else {
            let dir = dest
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| app.store.download_dir());
            let (stem, ext) = util::split_name(&name);
            let alt = dir.join(format!("{stem} ({attempt}){ext}"));
            alt
        };
        if attempt > 0 && (candidate.exists() || util::part_path_for(&candidate).exists()) {
            continue;
        }
        match std::fs::rename(&part, &candidate) {
            Ok(()) => {
                dest = candidate;
                renamed = true;
                break;
            }
            Err(e) => {
                last_err = Some(e.to_string());
                if attempt == 0 && dest.exists() {
                    continue;
                }
                if attempt == 0 && !dest.exists() {
                    // Some other problem (permissions, missing dir): no point retrying names.
                    break;
                }
            }
        }
    }

    if !renamed {
        let reason = format!(
            "无法保存文件：{}",
            last_err.unwrap_or_else(|| "目标文件名不可用".to_string())
        );
        if let Some(inm) = app.transfers.incoming.get_mut(transfer_id) {
            inm.phase = InPhase::Failed(reason.clone());
            inm.last_error = Some(reason.clone());
        }
        let _ = std::fs::remove_file(&part);
        send_control(
            app,
            &peer,
            WireMessage::FileResult {
                transfer_id: transfer_id.to_string(),
                ok: false,
                error: Some(reason.clone()),
            },
        );
        app.push_toast(ToastKind::Error, format!("接收「{name}」失败：{reason}"));
        return;
    }

    if let Some(inm) = app.transfers.incoming.get_mut(transfer_id) {
        inm.dest = dest.clone();
        inm.phase = InPhase::Done;
        inm.done_at = Some(Instant::now());
        inm.last_error = None;
        inm.bytes_received = size;
    }
    send_control(
        app,
        &peer,
        WireMessage::FileResult {
            transfer_id: transfer_id.to_string(),
            ok: true,
            error: None,
        },
    );
    app.push_toast(
        ToastKind::Success,
        format!("已接收文件「{name}」· 点击消息卡片上的「打开位置」查看"),
    );
}

fn on_file_result(
    app: &mut LanLinkApp,
    from: &str,
    transfer_id: &str,
    ok: bool,
    error: Option<String>,
) {
    let info = {
        let Some(out) = app.transfers.outgoing.get(transfer_id) else {
            return;
        };
        if out.peer_id != from {
            return;
        }
        (out.name.clone(), out.message_id.clone(), out.phase.clone())
    };
    let (name, msg_id, phase) = info;
    if matches!(phase, OutPhase::Done | OutPhase::Failed(_)) {
        return;
    }
    if ok {
        if let Some(out) = app.transfers.outgoing.get_mut(transfer_id) {
            if let Some(t) = out.task.take() {
                t.abort();
            }
            out.phase = OutPhase::Done;
            out.bytes_sent = out.size;
            out.bytes_acked = out.size;
            out.done_at = Some(Instant::now());
            out.last_error = None;
        }
        if app
            .store
            .set_message_state(&msg_id, DeliveryState::Delivered)
        {
            app.persist_state();
        }
        app.push_toast(
            ToastKind::Success,
            format!("文件「{name}」已送达，对方校验通过。"),
        );
    } else {
        let reason = error.unwrap_or_else(|| "对方校验失败".to_string());
        fail_out(app, transfer_id, reason.clone());
        app.push_toast(ToastKind::Error, format!("「{name}」发送失败：{reason}"));
    }
}

fn on_file_ack(app: &mut LanLinkApp, from: &str, transfer_id: &str, received: u64) {
    if let Some(out) = app.transfers.outgoing.get_mut(transfer_id) {
        if out.peer_id != from
            || received > out.size
            || matches!(out.phase, OutPhase::Done | OutPhase::Failed(_))
        {
            return;
        }
        if received > out.bytes_acked {
            out.bytes_acked = received;
        }
        if received > out.bytes_sent {
            out.bytes_sent = received;
        }
        out.last_progress_at = Instant::now();
    }
}

fn on_file_cancel(app: &mut LanLinkApp, from: &str, transfer_id: String, reason: String) {
    // Sender side: receiver cancelled.
    let out_info = app
        .transfers
        .outgoing
        .get(&transfer_id)
        .filter(|o| o.peer_id == from)
        .map(|o| (o.name.clone(), o.phase.clone()));
    if let Some((name, phase)) = out_info {
        if !matches!(phase, OutPhase::Done | OutPhase::Failed(_)) {
            let detail = if reason.trim().is_empty() {
                "对方取消了接收".to_string()
            } else {
                format!("对方取消了接收：{reason}")
            };
            fail_out(app, &transfer_id, detail.clone());
            app.push_toast(ToastKind::Warn, format!("「{name}」{detail}"));
        }
        return;
    }
    // Receiver side: sender cancelled.
    let inc_info = app
        .transfers
        .incoming
        .get(&transfer_id)
        .filter(|i| i.peer_id == from)
        .map(|i| (i.name.clone(), i.phase.clone()));
    if let Some((name, phase)) = inc_info {
        if matches!(phase, InPhase::Done | InPhase::Failed(_)) {
            return;
        }
        if let Some(inm) = app.transfers.incoming.get_mut(&transfer_id) {
            inm.file.take();
            let part = inm.part_path.clone();
            let _ = std::fs::remove_file(&part);
            inm.phase = InPhase::Failed("对方取消了发送".to_string());
            inm.last_error = Some(reason.clone());
        }
        let detail = if reason.trim().is_empty() {
            "对方取消了发送".to_string()
        } else {
            format!("对方取消了发送：{reason}")
        };
        app.push_toast(ToastKind::Warn, format!("「{name}」{detail}"));
    }
}

// ---------------------------------------------------------------------------
// Peer lifecycle hooks (called from app.rs)
// ---------------------------------------------------------------------------

/// Put a failed send into its terminal state and mark the chat message failed.
fn fail_out(app: &mut LanLinkApp, transfer_id: &str, reason: String) {
    let msg_id = {
        let Some(out) = app.transfers.outgoing.get_mut(transfer_id) else {
            return;
        };
        if matches!(out.phase, OutPhase::Done) {
            return;
        }
        if let Some(t) = out.task.take() {
            t.abort();
        }
        out.phase = OutPhase::Failed(reason.clone());
        out.last_error = Some(reason);
        out.message_id.clone()
    };
    if app.store.set_message_state(&msg_id, DeliveryState::Failed) {
        app.persist_state();
    }
}

/// Permanently fail a received transfer, close and delete its `.part` file
/// and (optionally) tell the sender to stop.
fn fail_incoming(app: &mut LanLinkApp, transfer_id: &str, reason: String, notify_cancel: bool) {
    let info = {
        let Some(inm) = app.transfers.incoming.get_mut(transfer_id) else {
            return;
        };
        if matches!(inm.phase, InPhase::Done | InPhase::Failed(_)) {
            return;
        }
        inm.file.take(); // close the handle before deleting (Windows)
        let part = inm.part_path.clone();
        inm.phase = InPhase::Failed(reason.clone());
        inm.last_error = Some(reason.clone());
        let _ = std::fs::remove_file(&part);
        (inm.peer_id.clone(), inm.name.clone())
    };
    let (peer, name) = info;
    if notify_cancel {
        send_control(
            app,
            &peer,
            WireMessage::FileCancel {
                transfer_id: transfer_id.to_string(),
                reason: reason.clone(),
            },
        );
    }
    app.push_toast(ToastKind::Error, format!("接收「{name}」失败：{reason}"));
}

/// Send a FileOffer for a hashed outgoing transfer (or re-offer after reconnect).
fn send_offer_for(app: &mut LanLinkApp, transfer_id: &str) {
    let info = {
        let Some(out) = app.transfers.outgoing.get_mut(transfer_id) else {
            return;
        };
        if matches!(out.phase, OutPhase::Done | OutPhase::Failed(_)) {
            return;
        }
        let Some(hash) = out.hash.clone() else {
            return;
        };
        if let Some(t) = out.task.take() {
            t.abort();
        }
        out.phase = OutPhase::WaitingAccept;
        out.last_error = None;
        out.last_progress_at = Instant::now();
        (
            out.conversation_id.clone(),
            out.message_id.clone(),
            out.peer_id.clone(),
            out.name.clone(),
            out.size,
            hash,
        )
    };
    let (conv_id, msg_id, peer_id, name, size, hash) = info;
    let Some(conv) = app.store.conversation(&conv_id).cloned() else {
        fail_out(app, transfer_id, "会话已不存在".to_string());
        return;
    };
    let Some(msg) = app.store.message(&msg_id).cloned() else {
        fail_out(app, transfer_id, "文件消息记录丢失".to_string());
        return;
    };
    let Some(link) = app.node.link(&peer_id) else {
        if let Some(out) = app.transfers.outgoing.get_mut(transfer_id) {
            out.phase = OutPhase::WaitingReconnect("等待设备上线".to_string());
        }
        return;
    };
    let offer = WireMessage::FileOffer {
        transfer_id: transfer_id.to_string(),
        conversation: conv,
        message: msg,
        name,
        size,
        blake3: hash,
    };
    let ui_tx = app.ui_tx.clone();
    let tid = transfer_id.to_string();
    app.rt.spawn(async move {
        if let Err(e) = link.send(&offer).await {
            let _ = ui_tx.send(UiMsg::TransferLinkLost {
                transfer_id: tid,
                error: format!("{e:#}"),
            });
        }
    });
}

/// Peer came online: re-offer every unfinished outgoing transfer to it.
pub fn on_peer_online_transfer(app: &mut LanLinkApp, device_id: &str) {
    let ids: Vec<String> = app
        .transfers
        .outgoing
        .iter()
        .filter(|(_, o)| o.peer_id == device_id && matches!(o.phase, OutPhase::WaitingReconnect(_)))
        .map(|(id, _)| id.clone())
        .collect();
    for id in ids {
        send_offer_for(app, &id);
    }
}

/// Peer went offline: pause active outgoing sends; the incoming side just
/// stops receiving chunks and keeps its partial file for a resume.
pub fn on_peer_offline_transfer(app: &mut LanLinkApp, device_id: &str) {
    for out in app.transfers.outgoing.values_mut() {
        if out.peer_id != device_id {
            continue;
        }
        if matches!(
            out.phase,
            OutPhase::WaitingAccept | OutPhase::Sending | OutPhase::Verifying
        ) {
            if let Some(t) = out.task.take() {
                t.abort();
            }
            out.phase = OutPhase::WaitingReconnect("连接已断开，等待重连".to_string());
            out.last_error = Some("连接已断开".to_string());
        }
    }
}

/// Peer was unpaired (either side): nothing more can be delivered to it.
pub fn on_peer_unpaired_transfer(app: &mut LanLinkApp, device_id: &str) {
    let out_ids: Vec<String> = app
        .transfers
        .outgoing
        .iter()
        .filter(|(_, o)| {
            o.peer_id == device_id && !matches!(o.phase, OutPhase::Done | OutPhase::Failed(_))
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in out_ids {
        fail_out(app, &id, "配对已解除".to_string());
    }
    let inc_ids: Vec<String> = app
        .transfers
        .incoming
        .iter()
        .filter(|(_, i)| {
            i.peer_id == device_id && !matches!(i.phase, InPhase::Done | InPhase::Failed(_))
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in inc_ids {
        fail_incoming(app, &id, "配对已解除".to_string(), false);
    }
}

/// Stop background tasks when the app exits. Partial files are intentionally
/// left in place (they are deleted on the next clean failure/retry only); the
/// incoming state is in memory and cannot be resumed after a restart.
pub fn shutdown_transfers(app: &mut LanLinkApp) {
    for out in app.transfers.outgoing.values_mut() {
        if let Some(t) = out.task.take() {
            t.abort();
        }
    }
    for inm in app.transfers.incoming.values_mut() {
        inm.file.take();
    }
}
