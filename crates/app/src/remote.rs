//! Remote-control state machine: controller session, host capture task,
//! permission-aware input injection and peer lifecycle hooks.

use crate::app::{LanLinkApp, MainView, ToastKind, UiMsg};
use gpui_kit::RenderImage;
use lanlink_core::now_ms;
use lanlink_core::protocol::{InputEvent, RemoteMode, WireMessage};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Controller waits at most this long for the host's RemoteResponse.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(90);
/// Host capture failure message hint (macOS permission wording differs).
const MAC_HINT: &str = "请在 系统设置 → 隐私与安全性 → 屏幕录制 中允许 LanLink，然后重试。";
const WIN_HINT: &str = "请确认当前桌面会话可见、未被锁屏或安全策略限制。";

pub struct IncomingRemoteRequest {
    pub session_id: String,
    pub peer_id: String,
    pub peer_name: String,
    pub received_at: Instant,
    /// True when this request was auto-approved from a grant remembered for
    /// this paired identity. Used only to choose the explanatory toast.
    pub remembered: bool,
}

pub struct PendingFrame {
    pub seq: u64,
    pub jpeg: Vec<u8>,
}

pub struct RemoteSession {
    pub session_id: String,
    pub peer_id: String,
    pub peer_name: String,
    pub mode: RemoteMode,
    pub width: u32,
    pub height: u32,
    /// Latest decoded frame, drawn by the GPUI view with `img()`.
    pub texture: Option<Arc<RenderImage>>,
    /// Sequence number of the frame currently displayed.
    pub seq: u64,
    pub started_at: Instant,
    pub last_frame_at: Option<Instant>,
    pub frames: u64,
    pub frame_times: VecDeque<Instant>,
    pub pending_frame: Option<PendingFrame>,
    pub decode_error: Option<String>,
    pub keyboard_active: bool,
    pub ime_composing: bool,
    pub last_pointer: Option<(f32, f32)>,
}

impl RemoteSession {
    fn new(session_id: String, peer_id: String, peer_name: String, mode: RemoteMode) -> Self {
        Self {
            session_id,
            peer_id,
            peer_name,
            mode,
            width: 0,
            height: 0,
            texture: None,
            seq: 0,
            started_at: Instant::now(),
            last_frame_at: None,
            frames: 0,
            frame_times: VecDeque::new(),
            pending_frame: None,
            decode_error: None,
            keyboard_active: false,
            ime_composing: false,
            last_pointer: None,
        }
    }

    /// Frames per second over the last ~1.5 s window.
    pub fn fps(&self) -> f32 {
        let now = Instant::now();
        let recent: Vec<&Instant> = self
            .frame_times
            .iter()
            .filter(|t| now.saturating_duration_since(**t) <= Duration::from_millis(1600))
            .collect();
        if recent.len() < 2 {
            return 0.0;
        }
        let first = *recent[0];
        let span = now.saturating_duration_since(first).as_secs_f32();
        if span < 0.25 {
            0.0
        } else {
            ((recent.len() - 1) as f32 / span).clamp(0.0, 60.0)
        }
    }

    pub fn record_frame_time(&mut self) {
        let now = Instant::now();
        self.frame_times.push_back(now);
        while let Some(front) = self.frame_times.front() {
            if now.saturating_duration_since(*front) > Duration::from_millis(2000) {
                self.frame_times.pop_front();
            } else {
                break;
            }
        }
    }
}

#[derive(Default)]
pub struct HostShared {
    pub seq: AtomicU64,
    pub frames: AtomicU64,
    pub last_frame_ms: AtomicU64,
    pub last_error: Mutex<Option<String>>,
}

pub struct HostSession {
    pub session_id: String,
    pub peer_id: String,
    pub peer_name: String,
    pub mode: RemoteMode,
    pub started_at: Instant,
    pub shared: Arc<HostShared>,
    pub stop: Arc<AtomicBool>,
    pub task: Option<tokio::task::JoinHandle<()>>,
    pub inject_error_at: Option<Instant>,
    pub last_inject_error: Option<String>,
    /// Throttle for re-showing the window if it gets minimized while hosting.
    pub last_restore_at: Option<Instant>,
}

pub enum RemoteState {
    Idle,
    Requesting {
        session_id: String,
        peer_id: String,
        started_at: Instant,
    },
    Controlling(RemoteSession),
    Hosting(HostSession),
}

impl Default for RemoteState {
    fn default() -> Self {
        RemoteState::Idle
    }
}

#[derive(Default)]
pub struct RemoteControl {
    pub state: RemoteState,
    pub incoming: Option<IncomingRemoteRequest>,
}

impl RemoteControl {
    pub fn is_idle(&self) -> bool {
        matches!(self.state, RemoteState::Idle)
    }
    pub fn is_hosting(&self) -> bool {
        matches!(self.state, RemoteState::Hosting(_))
    }
    pub fn is_controlling(&self) -> bool {
        matches!(self.state, RemoteState::Controlling(_))
    }
}

// ---------------------------------------------------------------------------
// Controller-side actions
// ---------------------------------------------------------------------------

impl LanLinkApp {
    pub fn is_remote_requesting_for(&self, peer_id: &str) -> bool {
        matches!(
            &self.remote.state,
            RemoteState::Requesting { peer_id: p, .. } if p == peer_id
        )
    }

    pub fn has_incoming_remote_request(&self) -> bool {
        self.remote.incoming.is_some()
    }

    /// Peer name of the active controller session, if any.
    pub fn controlling_peer_name(&self) -> Option<String> {
        match &self.remote.state {
            RemoteState::Controlling(sess) => Some(sess.peer_name.clone()),
            _ => None,
        }
    }

    /// Peer id of the active controller session, if any.
    pub fn controlling_peer_id(&self) -> Option<String> {
        match &self.remote.state {
            RemoteState::Controlling(sess) => Some(sess.peer_id.clone()),
            _ => None,
        }
    }

    /// Chat-header "远程控制" button / "取消申请" button.
    pub fn toggle_remote_request(&mut self, peer_id: &str) {
        if self.is_remote_requesting_for(peer_id) {
            self.cancel_remote_request();
            return;
        }
        match &self.remote.state {
            RemoteState::Idle => self.start_remote_request(peer_id),
            RemoteState::Requesting { .. } => self.push_toast(
                ToastKind::Info,
                "已有一个等待对方确认的远程控制请求，请先等待或取消。",
            ),
            RemoteState::Controlling(_) => {
                self.push_toast(ToastKind::Info, "正在进行远程控制，请先结束当前远控会话。")
            }
            RemoteState::Hosting(_) => self.push_toast(
                ToastKind::Info,
                "本机正在被远程控制/查看，请先断开后再发起远控。",
            ),
        }
    }

    fn start_remote_request(&mut self, peer_id: &str) {
        if self.store.peer(peer_id).is_none() {
            self.push_toast(ToastKind::Warn, "只能对已配对的设备发起远程控制。");
            return;
        }
        let Some(link) = self.node.link(peer_id) else {
            self.push_toast(ToastKind::Warn, "对方当前离线，无法发起远程控制。");
            return;
        };
        let name = self.peer_name(peer_id);
        let session_id = uuid::Uuid::new_v4().to_string();
        let msg = WireMessage::RemoteRequest {
            session_id: session_id.clone(),
        };
        let ui_tx = self.ui_tx.clone();
        let peer = peer_id.to_string();
        let sid = session_id.clone();
        self.rt.spawn(async move {
            if let Err(e) = link.send(&msg).await {
                let _ = ui_tx.send(UiMsg::RemoteSendFailed {
                    session_id: sid,
                    peer_id: peer,
                    error: format!("{e:#}"),
                });
            }
        });
        self.remote.state = RemoteState::Requesting {
            session_id,
            peer_id: peer_id.to_string(),
            started_at: Instant::now(),
        };
        self.push_toast(
            ToastKind::Info,
            format!("已向「{name}」发送远程控制请求，等待对方同意…"),
        );
    }

    /// Cancel a pending outgoing request (sends RemoteEnd so the host's modal
    /// disappears if it is still showing).
    pub fn cancel_remote_request(&mut self) {
        let state = std::mem::replace(&mut self.remote.state, RemoteState::Idle);
        if let RemoteState::Requesting {
            session_id,
            peer_id,
            ..
        } = state
        {
            self.send_reliable(
                &peer_id,
                WireMessage::RemoteEnd {
                    session_id,
                    reason: "主控端取消请求".to_string(),
                },
            );
            self.push_toast(ToastKind::Info, "已取消远程控制申请。");
        }
    }

    /// End an active controller session (toolbar button).
    pub fn end_controlling(&mut self, reason: &str) {
        let state = std::mem::replace(&mut self.remote.state, RemoteState::Idle);
        if let RemoteState::Controlling(sess) = state {
            let _ = sess.keyboard_active;
            self.send_reliable(
                &sess.peer_id,
                WireMessage::RemoteEnd {
                    session_id: sess.session_id,
                    reason: reason.to_string(),
                },
            );
            if self.view == MainView::Remote {
                self.view = MainView::Chat;
            }
            self.push_toast(ToastKind::Info, "已结束远程控制。");
            self.chat_input_focus = true;
        }
    }

    // -----------------------------------------------------------------------
    // Responding to an incoming request (modal buttons)
    // -----------------------------------------------------------------------

    /// `mode = None` rejects the request. Called from the remote-request modal.
    pub fn respond_remote_request(&mut self, mode: Option<RemoteMode>) {
        let Some(req) = self.remote.incoming.take() else {
            return;
        };
        let remembered = req.remembered;
        match mode {
            None => {
                self.send_reliable(
                    &req.peer_id,
                    WireMessage::RemoteResponse {
                        session_id: req.session_id,
                        accepted: false,
                        mode: RemoteMode::ViewOnly,
                        reason: "对方拒绝了这次请求".to_string(),
                    },
                );
                self.push_toast(
                    ToastKind::Info,
                    format!("已拒绝「{}」的远程控制请求。", req.peer_name),
                );
            }
            Some(mode) => {
                let Some(link) = self.node.link(&req.peer_id) else {
                    self.push_toast(
                        ToastKind::Warn,
                        format!("「{}」已离线，无法开始远程控制。", req.peer_name),
                    );
                    return;
                };
                // Tell the controller first so frames have somewhere to go.
                if !self.send_reliable(
                    &req.peer_id,
                    WireMessage::RemoteResponse {
                        session_id: req.session_id.clone(),
                        accepted: true,
                        mode,
                        reason: String::new(),
                    },
                ) {
                    self.push_toast(ToastKind::Warn, "无法回复对方：连接已断开。");
                    return;
                }
                // Only persist the grant after the acceptance was successfully
                // queued. It lives on the paired peer record (device id/public
                // key), so a later IP change does not invalidate it.
                let grant_changed = match self
                    .store
                    .peers
                    .iter_mut()
                    .find(|peer| peer.device_id == req.peer_id)
                {
                    Some(peer) if peer.remote_access != Some(mode) => {
                        peer.remote_access = Some(mode);
                        true
                    }
                    _ => false,
                };
                if grant_changed {
                    self.persist_peers();
                }
                let settings = self.store.settings.clone();
                let stop = Arc::new(AtomicBool::new(false));
                let shared = Arc::new(HostShared::default());
                let ui_tx = self.ui_tx.clone();
                let sid = req.session_id.clone();
                let link_task = link.clone();
                let stop_task = stop.clone();
                let shared_task = shared.clone();
                let fps = settings.video_fps.clamp(3, 20);
                let quality = settings.video_quality.clamp(30, 95);
                let max_width = settings.video_max_width.clamp(960, 2560);
                let session_id_task = sid.clone();

                let task = self.rt.spawn(async move {
                    let interval = Duration::from_millis((1000 / fps.max(1)) as u64)
                        .max(Duration::from_millis(10));
                    let mut seq: u64 = 0;
                    loop {
                        if stop_task.load(Ordering::Relaxed) {
                            break;
                        }
                        let tick = Instant::now();
                        let res = tokio::task::spawn_blocking(move || {
                            lanlink_platform::capture_primary_jpeg(max_width, quality)
                        })
                        .await;
                        if stop_task.load(Ordering::Relaxed) {
                            break;
                        }
                        match res {
                            Ok(Ok(frame)) => {
                                seq += 1;
                                shared_task.seq.store(seq, Ordering::Relaxed);
                                shared_task.frames.fetch_add(1, Ordering::Relaxed);
                                shared_task.last_frame_ms.store(now_ms(), Ordering::Relaxed);
                                link_task.send_video(&WireMessage::VideoFrame {
                                    session_id: session_id_task.clone(),
                                    seq,
                                    width: frame.width,
                                    height: frame.height,
                                    jpeg: frame.jpeg,
                                });
                            }
                            Ok(Err(e)) => {
                                let msg = format!("屏幕采集失败：{e:#}");
                                if let Ok(mut guard) = shared_task.last_error.lock() {
                                    *guard = Some(msg.clone());
                                }
                                let _ = ui_tx.send(UiMsg::HostCaptureFailed {
                                    session_id: session_id_task.clone(),
                                    error: msg,
                                });
                                break;
                            }
                            Err(e) => {
                                let msg = format!("屏幕采集任务异常：{e}");
                                if let Ok(mut guard) = shared_task.last_error.lock() {
                                    *guard = Some(msg.clone());
                                }
                                let _ = ui_tx.send(UiMsg::HostCaptureFailed {
                                    session_id: session_id_task.clone(),
                                    error: msg,
                                });
                                break;
                            }
                        }
                        let elapsed = tick.elapsed();
                        if elapsed < interval {
                            tokio::time::sleep(interval - elapsed).await;
                        }
                    }
                });

                self.remote.state = RemoteState::Hosting(HostSession {
                    session_id: req.session_id.clone(),
                    peer_id: req.peer_id.clone(),
                    peer_name: req.peer_name.clone(),
                    mode,
                    started_at: Instant::now(),
                    shared,
                    stop,
                    task: Some(task),
                    inject_error_at: None,
                    last_inject_error: None,
                    last_restore_at: None,
                });

                let what = if mode == RemoteMode::Control {
                    "控制"
                } else {
                    "查看"
                };
                let message = if remembered {
                    format!(
                        "已按已记住的权限允许「{}」{what}本机，无需再次确认。可在 设置 → 远程控制 中撤销。",
                        req.peer_name
                    )
                } else {
                    format!(
                        "已允许「{}」{what}本机，并记住此设备；以后请求会直接允许，可在 设置 → 远程控制 中撤销。",
                        req.peer_name
                    )
                };
                self.push_toast(ToastKind::Success, message);
            }
        }
    }

    /// Change the remembered remote-control grant for a paired device. This is
    /// used by 设置 → 远程控制 to upgrade ViewOnly to Control or pre-authorize
    /// a device without waiting for its next request.
    pub fn set_remote_access(&mut self, device_id: &str, mode: RemoteMode) {
        let name = self.peer_name(device_id);
        let Some(peer) = self
            .store
            .peers
            .iter_mut()
            .find(|peer| peer.device_id == device_id)
        else {
            return;
        };
        if peer.remote_access == Some(mode) {
            return;
        }
        peer.remote_access = Some(mode);
        self.persist_peers();
        let what = if mode == RemoteMode::Control {
            "允许控制"
        } else {
            "仅允许查看"
        };
        self.push_toast(
            ToastKind::Success,
            format!("已为「{name}」记住远控权限：{what}。下次请求会直接允许。"),
        );
    }

    /// Forget a device's remembered remote-control grant. If this machine is
    /// currently being viewed/controlled by that device, that session is ended
    /// as well so revocation takes effect immediately.
    pub fn revoke_remote_access(&mut self, device_id: &str) {
        let name = self.peer_name(device_id);
        let Some(peer) = self
            .store
            .peers
            .iter_mut()
            .find(|peer| peer.device_id == device_id)
        else {
            return;
        };
        if peer.remote_access.take().is_none() {
            return;
        }
        self.persist_peers();
        let hosting_peer = matches!(
            &self.remote.state,
            RemoteState::Hosting(host) if host.peer_id == device_id
        );
        if hosting_peer {
            self.stop_hosting(true, "被控端已撤销该设备的远控授权");
        }
        self.push_toast(
            ToastKind::Info,
            format!("已撤销「{name}」的远控授权；对方下次请求时需要重新确认。"),
        );
    }

    /// Stop hosting (banner button, capture failure, RemoteEnd or disconnect).
    /// `notify_peer` sends RemoteEnd so the controller returns to chat.
    pub fn stop_hosting(&mut self, notify_peer: bool, reason: &str) {
        let state = std::mem::replace(&mut self.remote.state, RemoteState::Idle);
        let RemoteState::Hosting(host) = state else {
            return;
        };
        host.stop.store(true, Ordering::Relaxed);
        if let Some(task) = host.task {
            task.abort();
        }
        if notify_peer {
            self.send_reliable(
                &host.peer_id,
                WireMessage::RemoteEnd {
                    session_id: host.session_id,
                    reason: reason.to_string(),
                },
            );
        }
    }

    /// "立即断开" on the host banner.
    pub fn disconnect_hosting(&mut self) {
        let was_hosting = self.remote.is_hosting();
        if !was_hosting {
            return;
        }
        self.stop_hosting(true, "被控端点击了立即断开");
        self.push_toast(ToastKind::Info, "已断开远程控制，窗口已恢复正常显示。");
    }

    // -----------------------------------------------------------------------
    // Controller-side decode pump (called once per UI frame)
    // -----------------------------------------------------------------------

    pub fn pump_remote(&mut self) {
        // An unanswered incoming request should not linger forever if the
        // controller walked away (it also times out on its own after 90 s).
        let stale_incoming = self
            .remote
            .incoming
            .as_ref()
            .filter(|r| r.received_at.elapsed() > Duration::from_secs(150))
            .map(|r| (r.session_id.clone(), r.peer_id.clone(), r.peer_name.clone()));
        if let Some((sid, peer, name)) = stale_incoming {
            self.remote.incoming = None;
            self.send_reliable(
                &peer,
                WireMessage::RemoteResponse {
                    session_id: sid,
                    accepted: false,
                    mode: RemoteMode::ViewOnly,
                    reason: "请求已超时".to_string(),
                },
            );
            self.push_toast(
                ToastKind::Info,
                format!("来自「{name}」的远程控制请求已超时，已自动拒绝。"),
            );
        }

        // Pending outgoing request timeout.
        let timed_out = match &self.remote.state {
            RemoteState::Requesting {
                session_id,
                peer_id,
                started_at,
            } if started_at.elapsed() > REQUEST_TIMEOUT => {
                Some((session_id.clone(), peer_id.clone()))
            }
            _ => None,
        };
        if let Some((sid, peer)) = timed_out {
            self.remote.state = RemoteState::Idle;
            self.send_reliable(
                &peer,
                WireMessage::RemoteEnd {
                    session_id: sid,
                    reason: "主控端等待超时".to_string(),
                },
            );
            let name = self.peer_name(&peer);
            self.push_toast(
                ToastKind::Warn,
                format!("「{name}」长时间未响应远程控制请求，已取消。"),
            );
        }

        // Decode at most one frame per UI pass.
        let RemoteState::Controlling(sess) = &mut self.remote.state else {
            return;
        };
        let Some(frame) = sess.pending_frame.take() else {
            return;
        };
        match decode_jpeg(&frame.jpeg) {
            Ok((w, h, image)) => {
                sess.texture = Some(Arc::new(image));
                sess.width = w;
                sess.height = h;
                sess.seq = frame.seq;
                sess.frames = sess.frames.saturating_add(1);
                sess.last_frame_at = Some(Instant::now());
                sess.decode_error = None;
                sess.record_frame_time();
            }
            Err(e) => {
                sess.decode_error = Some(format!("画面解码失败：{e}"));
                // Remember the bad sequence number so it is not retried.
                sess.seq = sess.seq.max(frame.seq);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Remote wire messages (arrive via app.rs dispatch)
    // -----------------------------------------------------------------------
}

fn decode_jpeg(jpeg: &[u8]) -> Result<(u32, u32, RenderImage), String> {
    if jpeg.is_empty() {
        return Err("收到空的画面数据".to_string());
    }
    let img = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .map_err(|e| format!("{e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    if w == 0 || h == 0 || w > 16_384 || h > 16_384 {
        return Err(format!("画面尺寸异常（{w}×{h}）"));
    }
    // GPUI expects RenderImage pixels in BGRA order (alpha untouched).
    let mut bgra = rgba.into_raw();
    for pixel in bgra.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(w, h, bgra).ok_or("无法创建画面缓冲")?;
    Ok((w, h, RenderImage::new(vec![image::Frame::new(buffer)])))
}

/// Handle remote-protocol wire messages; non-remote messages are ignored.
pub fn handle_remote_message(app: &mut LanLinkApp, from: &str, message: WireMessage) {
    match message {
        WireMessage::RemoteRequest { session_id } => on_remote_request(app, from, session_id),
        WireMessage::RemoteResponse {
            session_id,
            accepted,
            mode,
            reason,
        } => on_remote_response(app, from, &session_id, accepted, mode, reason),
        WireMessage::RemoteEnd { session_id, reason } => {
            on_remote_end(app, from, &session_id, &reason)
        }
        WireMessage::VideoFrame {
            session_id,
            seq,
            width,
            height,
            jpeg,
        } => on_video_frame(app, from, &session_id, seq, width, height, jpeg),
        WireMessage::Input { session_id, event } => on_remote_input(app, from, &session_id, event),
        _ => {}
    }
}

fn on_remote_request(app: &mut LanLinkApp, from: &str, session_id: String) {
    let reject_reason: Option<&str> = if app.store.peer(from).is_none() {
        Some("未配对的设备")
    } else if app.remote.is_hosting() {
        Some("本机正在被其他设备控制")
    } else if app.remote.is_controlling() {
        Some("本机正在远程控制其他设备")
    } else if !app.remote.is_idle() {
        Some("本机正在发起远程控制请求")
    } else if app.remote.incoming.is_some() {
        Some("本机正在处理其他远程控制请求")
    } else {
        None
    };

    if let Some(reason) = reject_reason {
        app.send_reliable(
            from,
            WireMessage::RemoteResponse {
                session_id,
                accepted: false,
                mode: RemoteMode::ViewOnly,
                reason: reason.to_string(),
            },
        );
        return;
    }

    let peer_name = app.peer_name(from);
    // A grant remembered for this authenticated paired device takes effect
    // without a prompt, even if its IP changed since the last session. Never
    // auto-approve when a required macOS permission is currently missing: show
    // the normal request dialog so the user can fix it or reject.
    if let Some(mode) = usable_remembered_grant(
        app.store.peer(from).and_then(|peer| peer.remote_access),
        &lanlink_platform::permission_status(),
    ) {
        app.remote.incoming = Some(IncomingRemoteRequest {
            session_id,
            peer_id: from.to_string(),
            peer_name,
            received_at: Instant::now(),
            remembered: true,
        });
        app.respond_remote_request(Some(mode));
        return;
    }
    app.remote.incoming = Some(IncomingRemoteRequest {
        session_id,
        peer_id: from.to_string(),
        peer_name: peer_name.clone(),
        received_at: Instant::now(),
        remembered: false,
    });
    app.push_toast(
        ToastKind::Info,
        format!("收到来自「{peer_name}」的远程控制请求，请在弹窗中选择是否允许。"),
    );
}

/// Whether a remembered grant can start hosting without another prompt. On
/// Windows the permission fields are `None` (no gates). On macOS a missing
/// Screen Recording switch always blocks; a missing Accessibility switch only
/// blocks a full-control grant (ViewOnly needs only capture).
fn host_session_usable_with(mode: RemoteMode, status: &lanlink_platform::PermissionStatus) -> bool {
    status.can_capture_screen() && (mode == RemoteMode::ViewOnly || status.can_inject_input())
}

/// Return the remembered mode only when it can start right now; otherwise
/// `None` means "show the confirmation dialog again".
fn usable_remembered_grant(
    grant: Option<RemoteMode>,
    status: &lanlink_platform::PermissionStatus,
) -> Option<RemoteMode> {
    grant.filter(|mode| host_session_usable_with(*mode, status))
}

fn on_remote_response(
    app: &mut LanLinkApp,
    from: &str,
    session_id: &str,
    accepted: bool,
    mode: RemoteMode,
    reason: String,
) {
    let matched = matches!(
        &app.remote.state,
        RemoteState::Requesting { session_id: sid, peer_id, .. }
            if sid == session_id && peer_id == from
    );
    if !matched {
        // A response to a request we already cancelled/timed out. If the host
        // accepted, tell it to stop right away so it does not stream forever.
        if accepted {
            app.send_reliable(
                from,
                WireMessage::RemoteEnd {
                    session_id: session_id.to_string(),
                    reason: "主控端已取消该请求".to_string(),
                },
            );
        }
        return;
    }
    let name = app.peer_name(from);
    if !accepted {
        app.remote.state = RemoteState::Idle;
        let why = if reason.trim().is_empty() {
            "对方未说明原因".to_string()
        } else {
            reason
        };
        app.push_toast(ToastKind::Warn, format!("「{name}」拒绝了远程控制：{why}"));
        return;
    }
    app.remote.state = RemoteState::Controlling(RemoteSession::new(
        session_id.to_string(),
        from.to_string(),
        name.clone(),
        mode,
    ));
    app.view = MainView::Remote;
    app.chat_input_focus = false;
    app.push_toast(
        ToastKind::Info,
        if mode == RemoteMode::Control {
            format!("已开始远程控制「{name}」。点击画面可捕获键盘，按 Esc 释放。")
        } else {
            format!("已开始查看「{name}」的屏幕（仅查看）。")
        },
    );
}

fn on_remote_end(app: &mut LanLinkApp, from: &str, session_id: &str, reason: &str) {
    let why = if reason.trim().is_empty() {
        "对方未说明原因".to_string()
    } else {
        reason.to_string()
    };

    // Incoming request modal cancelled by the controller.
    let incoming_matches = app
        .remote
        .incoming
        .as_ref()
        .map(|r| r.session_id == session_id && r.peer_id == from)
        .unwrap_or(false);
    if incoming_matches {
        app.remote.incoming = None;
        app.push_toast(
            ToastKind::Info,
            format!("对方取消了远程控制请求（{why}）。"),
        );
        return;
    }

    match &app.remote.state {
        RemoteState::Requesting {
            session_id: sid,
            peer_id,
            ..
        } if sid == session_id && peer_id == from => {
            app.remote.state = RemoteState::Idle;
            app.push_toast(ToastKind::Info, format!("对方结束了远程控制请求：{why}"));
        }
        RemoteState::Controlling(sess) if sess.session_id == session_id && sess.peer_id == from => {
            app.remote.state = RemoteState::Idle;
            if app.view == MainView::Remote {
                app.view = MainView::Chat;
            }
            app.push_toast(ToastKind::Info, format!("对方结束了远程控制：{why}"));
            app.chat_input_focus = true;
        }
        RemoteState::Hosting(host) if host.session_id == session_id && host.peer_id == from => {
            app.stop_hosting(false, &why);
            app.push_toast(
                ToastKind::Info,
                format!("对方已结束远程控制：{why}。窗口已恢复正常显示。"),
            );
        }
        _ => {}
    }
}

fn on_video_frame(
    app: &mut LanLinkApp,
    from: &str,
    session_id: &str,
    seq: u64,
    width: u32,
    height: u32,
    jpeg: Vec<u8>,
) {
    if let RemoteState::Controlling(sess) = &mut app.remote.state {
        if sess.session_id != session_id || sess.peer_id != from {
            return;
        }
        // Ignore frames older than the newest one already decoded or queued.
        let latest = sess
            .pending_frame
            .as_ref()
            .map(|p| p.seq)
            .unwrap_or(0)
            .max(sess.seq);
        if seq <= latest {
            return;
        }
        if width == 0 || height == 0 || jpeg.is_empty() {
            return;
        }
        // Keep only the newest frame; decoding happens in `pump_remote`.
        sess.pending_frame = Some(PendingFrame { seq, jpeg });
    }
}

fn on_remote_input(app: &mut LanLinkApp, from: &str, session_id: &str, event: InputEvent) {
    // Validate against the active hosting session first.
    let mismatch = match &app.remote.state {
        RemoteState::Hosting(host) => host.peer_id != from || host.session_id != session_id,
        _ => true,
    };
    if mismatch {
        return;
    }
    // ViewOnly hosts never inject input.
    let is_control = matches!(
        &app.remote.state,
        RemoteState::Hosting(host) if host.mode == RemoteMode::Control
    );
    if !is_control {
        return;
    }
    match lanlink_platform::inject(&event) {
        Ok(()) => {}
        Err(e) => {
            let now = Instant::now();
            let mut toast_text: Option<String> = None;
            if let RemoteState::Hosting(host) = &mut app.remote.state {
                let recent = host
                    .inject_error_at
                    .map(|t| now.saturating_duration_since(t) < Duration::from_secs(5))
                    .unwrap_or(false);
                if !recent {
                    let hint = if cfg!(target_os = "macos") {
                        "请在 系统设置 → 隐私与安全性 → 辅助功能 中允许 LanLink。"
                    } else {
                        "如无法控制系统管理员窗口，请尝试以管理员身份重新运行 LanLink。"
                    };
                    host.inject_error_at = Some(now);
                    host.last_inject_error = Some(format!("{e:#}"));
                    toast_text = Some(format!("无法将远程输入注入本机：{e:#}。{hint}"));
                }
            }
            if let Some(text) = toast_text {
                app.push_toast(ToastKind::Warn, text);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// UI-channel messages & lifecycle hooks
// ---------------------------------------------------------------------------

/// Handle remote-related `UiMsg`s (anything not handled by transfer).
pub fn handle_remote_ui_msg(app: &mut LanLinkApp, msg: UiMsg) {
    match msg {
        UiMsg::HostCaptureFailed { session_id, error } => {
            let matched = matches!(
                &app.remote.state,
                RemoteState::Hosting(host) if host.session_id == session_id
            );
            if !matched {
                return;
            }
            app.stop_hosting(true, "屏幕采集失败，远程控制已结束");
            let hint = if cfg!(target_os = "macos") {
                MAC_HINT
            } else {
                WIN_HINT
            };
            app.push_toast(ToastKind::Error, format!("{error}。远程控制已停止。{hint}"));
        }
        UiMsg::RemoteSendFailed {
            session_id,
            peer_id,
            error,
        } => {
            let matched = matches!(
                &app.remote.state,
                RemoteState::Requesting { session_id: sid, peer_id: p, .. }
                    if sid == &session_id && p == &peer_id
            );
            if matched {
                app.remote.state = RemoteState::Idle;
                app.push_toast(ToastKind::Error, format!("远程控制请求发送失败：{error}"));
            }
        }
        _ => {}
    }
}

/// Abort any remote activity tied to `peer_id`. Returns true when something
/// was actually cancelled (used to decide whether to show a toast).
fn abort_remote_for_peer(app: &mut LanLinkApp, peer_id: &str) -> bool {
    let incoming = app
        .remote
        .incoming
        .as_ref()
        .map(|r| r.peer_id == peer_id)
        .unwrap_or(false);
    if incoming {
        app.remote.incoming = None;
    }
    let state = std::mem::replace(&mut app.remote.state, RemoteState::Idle);
    match state {
        RemoteState::Requesting { peer_id: p, .. } if p == peer_id => true,
        RemoteState::Controlling(sess) if sess.peer_id == peer_id => {
            let _ = sess.keyboard_active;
            if app.view == MainView::Remote {
                app.view = MainView::Chat;
            }
            true
        }
        RemoteState::Hosting(host) if host.peer_id == peer_id => {
            host.stop.store(true, Ordering::Relaxed);
            if let Some(task) = host.task {
                task.abort();
            }
            true
        }
        other => {
            // Not for this peer: put it back untouched.
            app.remote.state = other;
            incoming
        }
    }
}

pub fn on_peer_online_remote(_app: &mut LanLinkApp, _device_id: &str) {}

pub fn on_peer_offline_remote(app: &mut LanLinkApp, device_id: &str) {
    let was_active = abort_remote_for_peer(app, device_id);
    if was_active {
        app.push_toast(ToastKind::Warn, "连接已断开，远程控制已结束。");
    }
}

pub fn on_peer_unpaired_remote(app: &mut LanLinkApp, device_id: &str) {
    let was_active = abort_remote_for_peer(app, device_id);
    if was_active {
        app.push_toast(ToastKind::Warn, "配对已解除，远程控制已结束。");
    }
}

pub fn shutdown_remote(app: &mut LanLinkApp) {
    let state = std::mem::replace(&mut app.remote.state, RemoteState::Idle);
    if let RemoteState::Hosting(host) = state {
        host.stop.store(true, Ordering::Relaxed);
        if let Some(task) = host.task {
            task.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lanlink_platform::PermissionStatus;

    fn status(screen: Option<bool>, accessibility: Option<bool>) -> PermissionStatus {
        PermissionStatus {
            screen_recording: screen,
            accessibility,
            elevated: None,
        }
    }

    #[test]
    fn remembered_grant_auto_starts_without_asking_again() {
        // Windows (None) and fully granted macOS can auto-start both modes.
        for permissions in [status(None, None), status(Some(true), Some(true))] {
            assert!(host_session_usable_with(RemoteMode::ViewOnly, &permissions));
            assert!(host_session_usable_with(RemoteMode::Control, &permissions));
        }
        // View-only works without Accessibility, but full control does not.
        let no_accessibility = status(Some(true), Some(false));
        assert!(host_session_usable_with(
            RemoteMode::ViewOnly,
            &no_accessibility
        ));
        assert!(!host_session_usable_with(
            RemoteMode::Control,
            &no_accessibility
        ));
        // Without Screen Recording neither mode can start.
        let no_capture = status(Some(false), Some(true));
        assert!(!host_session_usable_with(RemoteMode::ViewOnly, &no_capture));
        assert!(!host_session_usable_with(RemoteMode::Control, &no_capture));
    }

    #[test]
    fn only_a_usable_remembered_grant_skips_the_prompt() {
        let granted = status(Some(true), Some(true));
        assert_eq!(usable_remembered_grant(None, &granted), None);
        assert_eq!(
            usable_remembered_grant(Some(RemoteMode::ViewOnly), &granted),
            Some(RemoteMode::ViewOnly)
        );
        assert_eq!(
            usable_remembered_grant(Some(RemoteMode::Control), &granted),
            Some(RemoteMode::Control)
        );
        let view_only = status(Some(true), Some(false));
        assert_eq!(
            usable_remembered_grant(Some(RemoteMode::ViewOnly), &view_only),
            Some(RemoteMode::ViewOnly)
        );
        assert_eq!(
            usable_remembered_grant(Some(RemoteMode::Control), &view_only),
            None
        );
        let no_capture = status(Some(false), Some(true));
        assert_eq!(
            usable_remembered_grant(Some(RemoteMode::Control), &no_capture),
            None
        );
    }
}
