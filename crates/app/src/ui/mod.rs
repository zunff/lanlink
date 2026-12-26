//! LanLink's GPUI Kit interface.
//!
//! The visual language is deliberately quiet: a slim sidebar, one conversation
//! pane, short labels and icons instead of explanatory paragraphs. All system
//! feedback is compact (toasts, status dots, progress lines).

use crate::app::{appearance_label, LanLinkApp, MainView, SettingsTab, ToastKind};
use crate::localsend_ui::LocalSendStatus;
use crate::remote::RemoteState;
use crate::theme::{self, FONT_SERIF};
use crate::transfer::{InPhase, OutPhase};
use crate::{localsend_ui, transfer, util};
use gpui_kit::assets::IconName;
use gpui_kit::component::avatar::Avatar;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::progress::Progress;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::prelude::*;
use gpui_kit::*;
use lanlink_core::protocol::{
    InputEvent as ProtoInputEvent, MouseButton as ProtoMouseButton, RemoteMode, WireMessage,
};
use lanlink_core::{
    format_bytes, format_fingerprint, AppearanceMode, ChatMessage, Conversation, ConversationKind,
    DeliveryState, MessageBody,
};
use lanlink_platform::PermissionKind;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SIDEBAR_W: f32 = 268.0;
const CHAT_HEADER_H: f32 = 60.0;
const REMOTE_BAR_H: f32 = 56.0;

pub struct AppView {
    app: LanLinkApp,
    chat_input: Entity<TextareaState>,
    manual_addr: Entity<InputState>,
    group_name: Entity<InputState>,
    settings_name: Entity<InputState>,
    chat_scroll: ScrollHandle,
    remote_focus: FocusHandle,
    connect_open: bool,
    permission_guide_open: bool,
    permission_reset_confirm: bool,
    host_dark: bool,
    was_hosting: bool,
    titlebar_dark_applied: Option<bool>,
    #[cfg(target_os = "windows")]
    tray: Option<crate::tray::Tray>,
    #[cfg(target_os = "windows")]
    hidden_to_tray: bool,
    _subscriptions: Vec<Subscription>,
    _tick: Task<()>,
}

impl AppView {
    pub fn new(app: LanLinkApp, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let host_dark = is_dark_appearance(window.appearance());
        theme::apply(app.store.settings.appearance, host_dark, cx);

        let chat_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .placeholder("发消息…")
                .submit_on_enter(true)
        });
        let manual_addr =
            cx.new(|cx| InputState::new(window, cx).placeholder("192.168.1.20:47821"));
        let group_name = cx.new(|cx| InputState::new(window, cx).placeholder("群聊名称"));

        let draft_name = app.settings_draft.name.clone();
        let settings_name = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("设备名称")
                .default_value(draft_name)
        });
        let permission_guide_open = lanlink_platform::permission_status().needs_onboarding();

        let chat_sub = cx.subscribe_in(
            &chat_input,
            window,
            |this, _state, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    // Shift+Enter in submit mode inserts a newline and does not
                    // emit PressEnter; both cases are safe to submit here.
                    this.send_chat_message(window, cx);
                }
            },
        );
        let manual_sub = cx.subscribe_in(
            &manual_addr,
            window,
            |this, _state, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_manual_connect(window, cx);
                }
            },
        );
        let appearance_sub = cx.observe_window_appearance(window, |this, window, cx| {
            this.host_dark = is_dark_appearance(window.appearance());
            theme::apply(this.app.store.settings.appearance, this.host_dark, cx);
            this.titlebar_dark_applied = None;
            cx.notify();
        });
        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                if let RemoteState::Controlling(sess) = &mut this.app.remote.state {
                    if sess.keyboard_active {
                        sess.keyboard_active = false;
                        cx.notify();
                    }
                }
            }
        });

        #[cfg(target_os = "windows")]
        let tray = match crate::tray::Tray::install() {
            Ok(tray) => Some(tray),
            Err(error) => {
                eprintln!("[lanlink] 系统托盘初始化失败：{error}");
                None
            }
        };

        let tick = cx.spawn(async move |this, cx| {
            let mut delay = Duration::from_millis(60);
            loop {
                cx.background_executor().timer(delay).await;
                let hidden = match this.update(cx, |this, cx| {
                    this.poll_tray(cx);
                    this.app.pump();
                    this.native_host_tick();
                    if this.app.scroll_to_bottom {
                        this.chat_scroll.scroll_to_bottom();
                        this.app.scroll_to_bottom = false;
                    }
                    this.tick_after_pump(cx);
                    this.is_hidden_to_tray()
                }) {
                    Ok(hidden) => hidden,
                    Err(_) => break,
                };
                // 隐藏到托盘待机时降低空转频率，仍然处理网络与文件传输事件。
                delay = if hidden {
                    Duration::from_millis(180)
                } else {
                    Duration::from_millis(60)
                };
            }
        });

        #[cfg(target_os = "windows")]
        let view_handle = cx.weak_entity();
        let view = Self {
            app,
            chat_input,
            manual_addr,
            group_name,
            settings_name,
            chat_scroll: ScrollHandle::new(),
            remote_focus: cx.focus_handle(),
            connect_open: false,
            permission_guide_open,
            permission_reset_confirm: false,
            host_dark,
            was_hosting: false,
            titlebar_dark_applied: None,
            #[cfg(target_os = "windows")]
            tray,
            #[cfg(target_os = "windows")]
            hidden_to_tray: false,
            _subscriptions: vec![chat_sub, manual_sub, appearance_sub, activation_sub],
            _tick: tick,
        };
        #[cfg(target_os = "windows")]
        if view.tray.is_some() {
            window.on_window_should_close(cx, move |_window, cx| {
                view_handle
                    .update(cx, |view, cx| view.on_close_requested(cx))
                    .unwrap_or(true)
            });
        }
        view
    }

    #[cfg(target_os = "windows")]
    fn is_hidden_to_tray(&self) -> bool {
        self.hidden_to_tray
    }

    #[cfg(not(target_os = "windows"))]
    fn is_hidden_to_tray(&self) -> bool {
        false
    }

    #[cfg(target_os = "windows")]
    fn poll_tray(&mut self, cx: &mut Context<Self>) {
        let Some(action) = self.tray.as_ref().and_then(crate::tray::Tray::poll) else {
            return;
        };
        match action {
            crate::tray::TrayAction::Open => self.restore_main_window(cx),
            crate::tray::TrayAction::Quit => {
                if let Some(tray) = &self.tray {
                    tray.set_standby(false);
                }
                cx.quit();
            }
        }
    }

    #[cfg(not(target_os = "windows"))]
    fn poll_tray(&mut self, _cx: &mut Context<Self>) {}

    #[cfg(target_os = "windows")]
    fn restore_main_window(&mut self, cx: &mut Context<Self>) {
        self.hidden_to_tray = false;
        if let Some(tray) = &self.tray {
            tray.set_standby(false);
        }
        if !crate::native::show_main_window() {
            eprintln!("[lanlink] 无法找到主窗口，恢复显示失败。");
        }
        cx.notify();
    }

    fn tick_after_pump(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_os = "windows")]
        if self.hidden_to_tray {
            if self.app.needs_tray_attention() {
                self.restore_main_window(cx);
            }
            return;
        }
        cx.notify();
    }

    /// 点击窗口关闭按钮 / Alt+F4：隐藏到右下角托盘待机，不退出进程。
    /// 远程控制会话进行中时不隐藏，避免被控端的安全提示消失。
    #[cfg(target_os = "windows")]
    fn on_close_requested(&mut self, cx: &mut Context<Self>) -> bool {
        if self.tray.is_none() {
            return true;
        }
        let remote_busy = !self.app.remote.is_idle() || self.app.remote.incoming.is_some();
        if remote_busy {
            self.app
                .push_toast(ToastKind::Warn, "远程控制进行中，请先结束远控再关闭窗口。");
            cx.notify();
            return false;
        }
        if !self.hidden_to_tray {
            if !crate::native::hide_main_window() {
                eprintln!("[lanlink] 找不到主窗口，无法隐藏到托盘。");
                return true;
            }
            self.hidden_to_tray = true;
            if let Some(tray) = &self.tray {
                tray.set_standby(true);
            }
        }
        false
    }

    /// Windows-only: mirror the "hosting keeps the window on top" behavior
    /// that the egui build got from viewport commands.
    fn native_host_tick(&mut self) {
        let want_dark = theme::resolved_dark(self.app.store.settings.appearance, self.host_dark);
        if self.titlebar_dark_applied != Some(want_dark)
            && crate::native::apply_titlebar_dark(want_dark)
        {
            self.titlebar_dark_applied = Some(want_dark);
        }
        let hosting = matches!(self.app.remote.state, RemoteState::Hosting(_));
        if hosting != self.was_hosting {
            crate::native::set_host_mode(hosting);
            self.was_hosting = hosting;
        }
        if hosting {
            let due = match &mut self.app.remote.state {
                RemoteState::Hosting(host) => {
                    let due = host
                        .last_restore_at
                        .map(|at| at.elapsed() > Duration::from_secs(1))
                        .unwrap_or(true);
                    if due {
                        host.last_restore_at = Some(Instant::now());
                    }
                    due
                }
                _ => false,
            };
            if due {
                crate::native::ensure_host_visible();
            }
        }
    }

    fn send_chat_message(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.chat_input.read(cx).value().to_string();
        let text = value.trim().to_string();
        if text.is_empty() {
            return;
        }
        self.app.chat_input = text;
        self.app.send_chat_input();
        self.app.chat_input.clear();
        self.chat_input
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.chat_scroll.scroll_to_bottom();
        cx.notify();
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.app.open_settings();
        let name = self.app.settings_draft.name.clone();
        self.settings_name
            .update(cx, |state, cx| state.set_value(name, window, cx));
        cx.notify();
    }

    /// Register LanLink with macOS for this specific permission (so it appears
    /// in the right list), then jump straight to that System Settings pane.
    fn open_permission_pane(&mut self, kind: PermissionKind, cx: &mut Context<Self>) {
        lanlink_platform::request_permission(kind);
        match lanlink_platform::open_permission_settings(kind) {
            Ok(()) => self.app.push_toast(
                ToastKind::Info,
                format!("已打开系统设置，请为 LanLink 开启「{}」。", kind.label()),
            ),
            Err(error) => self
                .app
                .push_toast(ToastKind::Error, format!("无法打开系统设置：{error:#}")),
        }
        cx.notify();
    }

    /// Replace LanLink's two macOS privacy grants with fresh ones.
    ///
    /// A grant made for an older ad-hoc signed build can stay visible as "on"
    /// in System Settings while the current binary is denied. Clearing only
    /// LanLink's entries and asking again lets macOS record the current
    /// build's requirement. The user still has to flip both switches.
    fn reset_and_request_permissions(&mut self, cx: &mut Context<Self>) {
        match lanlink_platform::reset_permissions() {
            Ok(()) => {
                self.permission_reset_confirm = false;
                // Ask for both again after the reset so macOS registers the
                // running build in both panes. Screen Recording becomes usable
                // only after LanLink is quit and reopened.
                lanlink_platform::request_permission(PermissionKind::ScreenRecording);
                lanlink_platform::request_permission(PermissionKind::Accessibility);
                match lanlink_platform::open_permission_settings(PermissionKind::ScreenRecording) {
                    Ok(()) => self.app.push_toast(
                        ToastKind::Info,
                        "已清除旧授权并重新申请。请在系统设置中重新开启屏幕录制和辅助功能；屏幕录制生效需退出后重新打开 LanLink。",
                    ),
                    Err(error) => self.app.push_toast(
                        ToastKind::Error,
                        format!("旧授权已清除，但无法打开系统设置：{error:#}"),
                    ),
                }
            }
            Err(error) => self
                .app
                .push_toast(ToastKind::Error, format!("清除旧授权失败：{error:#}")),
        }
        cx.notify();
    }

    /// Hint plus a two-step confirmation for clearing LanLink's own macOS
    /// privacy grants. Shown in the startup guide and in Settings → Network.
    fn permission_repair_row(&mut self, id_prefix: &'static str, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        if self.permission_reset_confirm {
            v_flex()
                .w_full()
                .gap_2()
                .p_3()
                .rounded(px(10.0))
                .border_1()
                .border_color(t.warning)
                .child(
                    div()
                        .text_xs()
                        .text_color(t.warning)
                        .child(
                            "将清除 LanLink 现有的屏幕录制与辅助功能授权，然后在系统设置里重新开启；不会影响其他 App。",
                        ),
                )
                .child(
                    h_flex().w_full().justify_end().gap_2().child(
                        Button::new(SharedString::from(format!("{id_prefix}-reset-cancel")))
                            .ghost()
                            .xsmall()
                            .label("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.permission_reset_confirm = false;
                                cx.notify();
                            })),
                    ).child(
                        Button::new(SharedString::from(format!("{id_prefix}-reset-confirm")))
                            .danger()
                            .xsmall()
                            .label("确认清除并重新申请")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reset_and_request_permissions(cx);
                            })),
                    ),
                )
        } else {
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(
                    div()
                        .flex_1()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child(
                            "系统设置里已开启但仍显示「未生效」？这通常是旧版本的授权残留，可清除后重新申请。",
                        ),
                )
                .child(
                    Button::new(SharedString::from(format!("{id_prefix}-reset-start")))
                        .outline()
                        .xsmall()
                        .label("重新授权…")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.permission_reset_confirm = true;
                            cx.notify();
                        })),
                )
        }
    }

    /// Before asking a paired Mac to accept a control request, make sure this
    /// controller can actually inject input. If not, open the permission guide
    /// instead of sending a request that is guaranteed to fail at the other end.
    fn ensure_remote_control_permission(&mut self, cx: &mut Context<Self>) -> bool {
        if lanlink_platform::permission_status().can_inject_input() {
            return true;
        }
        self.permission_guide_open = true;
        self.app.push_toast(
            ToastKind::Info,
            "控制其他设备需要开启 macOS「辅助功能」权限，请按引导开启后再试。",
        );
        cx.notify();
        false
    }

    fn open_connect(&mut self, cx: &mut Context<Self>) {
        self.connect_open = true;
        self.app.manual_addr.clear();
        cx.notify();
    }

    fn submit_manual_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let value = self.manual_addr.read(cx).value().to_string();
        self.app.manual_addr = value;
        self.app.submit_manual_connect();
        if self.app.manual_connecting.is_some() {
            self.connect_open = false;
            self.manual_addr
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        cx.notify();
    }
}

impl Drop for AppView {
    fn drop(&mut self) {
        self.app.shutdown();
    }
}

fn is_dark_appearance(a: WindowAppearance) -> bool {
    matches!(a, WindowAppearance::Dark | WindowAppearance::VibrantDark)
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();

        if self.app.chat_input_focus {
            self.app.chat_input_focus = false;
            let handle = self.chat_input.read(cx).focus_handle(cx).clone();
            window.focus(&handle, cx);
        }

        let mut root = v_flex()
            .id("app-root")
            .relative()
            .size_full()
            .bg(t.background)
            .text_color(t.foreground)
            .on_drop(cx.listener(|this, path: &PathBuf, _, cx| {
                this.app.handle_dropped_paths(vec![path.clone()]);
                cx.notify();
            }));

        if let RemoteState::Hosting(host) = &self.app.remote.state {
            let host = HostBanner {
                peer_name: host.peer_name.clone(),
                mode: host.mode,
            };
            root = root.child(host.render(cx));
        }
        if self.app.view == MainView::Chat {
            if let Some(peer_name) = self.app.controlling_peer_name() {
                root = root.child(self.remote_resume_bar(peer_name, cx));
            }
        }

        root = root.child(
            div()
                .flex()
                .flex_row()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .child(self.sidebar(cx))
                .child(self.main_area(window, cx)),
        );

        for overlay in self.overlays(window, cx) {
            root = root.child(overlay);
        }
        root = root.child(self.toasts(cx));
        root
    }
}

// ---------------------------------------------------------------------------
// Sidebar
// ---------------------------------------------------------------------------

struct ConvRow {
    id: String,
    title: String,
    preview: String,
    time: String,
    unread: u32,
    is_group: bool,
    online: bool,
}

fn message_preview(message: Option<&ChatMessage>) -> String {
    let Some(message) = message else {
        return String::new();
    };
    match &message.body {
        MessageBody::Text(text) => {
            let line: String = text
                .chars()
                .map(|c| if c == '\n' { ' ' } else { c })
                .take(28)
                .collect();
            line
        }
        MessageBody::File { name, .. } => format!("文件 · {name}"),
    }
}

fn build_conv_rows(app: &LanLinkApp) -> Vec<ConvRow> {
    app.store
        .sorted_conversations()
        .into_iter()
        .map(|conv| {
            let last = app.store.last_message_for(&conv.id);
            let time = last
                .map(|m| util::local_hhmm(m.timestamp_ms))
                .unwrap_or_default();
            let unread = app.unread.get(&conv.id).copied().unwrap_or(0);
            let is_group = conv.kind == ConversationKind::Group;
            let online = !is_group
                && conv
                    .other_members(&app.self_id)
                    .next()
                    .map(|peer| app.is_online(peer))
                    .unwrap_or(false);
            ConvRow {
                id: conv.id.clone(),
                title: conv.title.clone(),
                preview: message_preview(last),
                time,
                unread,
                is_group,
                online,
            }
        })
        .collect()
}

impl AppView {
    fn sidebar(&mut self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let rows = build_conv_rows(&self.app);
        let selected = self.app.selected_conv.clone();

        let discovered: Vec<(String, String, std::net::SocketAddr)> = self
            .app
            .discovered
            .values()
            .filter(|peer| {
                peer.device_id != self.app.self_id && self.app.store.peer(&peer.device_id).is_none()
            })
            .map(|peer| (peer.device_id.clone(), peer.name.clone(), peer.addr))
            .collect();

        // Every paired device stays visible even when UDP discovery never hears
        // its beacon (AP isolation, firewall, another subnet, ...). The address
        // is the live listening endpoint or the last authenticated one, so it
        // remains useful offline and after an automatic/manual reconnect.
        let mut paired: Vec<(String, String, Option<std::net::SocketAddr>, bool)> = self
            .app
            .store
            .peers
            .iter()
            .map(|peer| {
                let online = self.app.is_online(&peer.device_id);
                (
                    peer.device_id.clone(),
                    self.app.peer_name(&peer.device_id),
                    self.app.peer_addr(&peer.device_id),
                    online,
                )
            })
            .collect();
        paired.sort_by(|a, b| {
            b.3.cmp(&a.3)
                .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
        });

        let waiting: Vec<String> = self
            .app
            .waiting_pair
            .keys()
            .map(|id| self.app.peer_name(id))
            .collect();

        let localsend_devices: Vec<(String, String)> = self
            .app
            .localsend
            .devices
            .values()
            .map(|seen| {
                let name = if seen.device.alias.trim().is_empty() {
                    "未命名设备".to_string()
                } else {
                    seen.device.alias.clone()
                };
                (seen.device.fingerprint.clone(), name)
            })
            .collect();
        let localsend_enabled = !matches!(self.app.localsend.status, LocalSendStatus::Disabled);
        let localsend_dot = match &self.app.localsend.status {
            LocalSendStatus::Ready { .. } => t.success,
            LocalSendStatus::Starting => t.warning,
            LocalSendStatus::Unavailable(_) => t.danger,
            LocalSendStatus::Disabled => t.muted_foreground,
        };
        let outgoing: Vec<(String, String, u64, u64)> = self
            .app
            .localsend
            .outgoing
            .values()
            .map(|o| {
                (
                    o.target_name.clone(),
                    o.current_file.clone(),
                    o.bytes_sent,
                    o.total_bytes,
                )
            })
            .collect();
        let receiving: Option<(String, String, u64, u64)> =
            self.app.localsend.receiving.as_ref().map(|r| {
                (
                    r.sender.clone(),
                    r.file_name.clone(),
                    r.bytes_received,
                    r.total_bytes,
                )
            });
        let last_received: Option<(String, PathBuf)> = self
            .app
            .localsend
            .last_received
            .as_ref()
            .map(|r| (r.file_name.clone(), r.path.clone()));

        let appearance = self.app.store.settings.appearance;
        let eff_dark = theme::resolved_dark(appearance, self.host_dark);
        let appearance_icon = if eff_dark {
            IconName::Sun
        } else {
            IconName::Moon
        };
        let appearance_tip = match appearance {
            AppearanceMode::System => "外观看系统",
            AppearanceMode::Light => "浅色",
            AppearanceMode::Dark => "深色",
        };

        let header = h_flex()
            .px_4()
            .pt_4()
            .pb_2()
            .justify_between()
            .items_center()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .size(px(30.0))
                            .rounded(px(9.0))
                            .bg(t.primary)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(IconName::MessageCircle)
                                    .size(px(17.0))
                                    .text_color(t.primary_foreground),
                            ),
                    )
                    .child(
                        div()
                            .font_family(FONT_SERIF)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(20.0))
                            .text_color(t.sidebar_foreground)
                            .child("LanLink"),
                    ),
            )
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        Button::new("appearance-toggle")
                            .ghost()
                            .small()
                            .icon(appearance_icon)
                            .tooltip(appearance_tip)
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = this.app.cycle_appearance();
                                theme::apply(next, this.host_dark, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("open-settings")
                            .ghost()
                            .small()
                            .icon(IconName::Settings)
                            .tooltip("设置")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_settings(window, cx);
                            })),
                    ),
            );

        let conv_count = rows.len();
        let mut conv_list =
            v_flex()
                .px_2()
                .gap(px(2.0))
                .children(rows.into_iter().enumerate().map(|(index, row)| {
                    let is_selected = selected.as_deref() == Some(row.id.as_str());
                    let hover_bg = t.sidebar_accent;
                    let id = row.id.clone();
                    h_flex()
                        .id(SharedString::from(format!("conv-{index}-{}", row.id)))
                        .w_full()
                        .gap_2()
                        .items_center()
                        .px_2()
                        .py_2()
                        .rounded(px(8.0))
                        .bg(if is_selected {
                            t.sidebar_accent
                        } else {
                            t.transparent
                        })
                        .hover(move |style| style.bg(hover_bg))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.app.select_conversation(&id);
                            this.chat_input
                                .update(cx, |state, cx| state.focus(window, cx));
                            cx.notify();
                        }))
                        .child(Avatar::new().name(row.title.clone()).with_size(px(34.0)))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap(px(2.0))
                                .child(
                                    h_flex()
                                        .w_full()
                                        .justify_between()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(t.sidebar_foreground)
                                                .truncate()
                                                .child(row.title.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .flex_shrink_0()
                                                .text_color(t.muted_foreground)
                                                .child(row.time.clone()),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .w_full()
                                        .justify_between()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w(px(0.0))
                                                .text_xs()
                                                .text_color(t.muted_foreground)
                                                .truncate()
                                                .child(if row.is_group {
                                                    format!("群聊 · {}", row.preview)
                                                } else if row.online {
                                                    row.preview.clone()
                                                } else {
                                                    row.preview.clone()
                                                }),
                                        )
                                        .when(row.unread > 0, |row_div| {
                                            row_div.child(
                                                div()
                                                    .min_w(px(18.0))
                                                    .h(px(18.0))
                                                    .px_1()
                                                    .rounded_full()
                                                    .bg(t.primary)
                                                    .text_color(t.primary_foreground)
                                                    .text_xs()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(row.unread.to_string()),
                                            )
                                        }),
                                ),
                        )
                }));

        if conv_count == 0 {
            conv_list = conv_list.child(
                v_flex()
                    .px_2()
                    .py_3()
                    .gap_2()
                    .items_start()
                    .child(
                        div()
                            .text_sm()
                            .text_color(t.muted_foreground)
                            .child("还没有会话"),
                    )
                    .child(
                        Button::new("sidebar-empty-connect")
                            .outline()
                            .small()
                            .icon(IconName::Link)
                            .label("连接设备")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_connect(cx);
                            })),
                    ),
            );
        }

        let can_group = !self.app.store.peers.is_empty();

        let nearby = if discovered.is_empty() {
            div()
                .px_4()
                .py_2()
                .text_xs()
                .text_color(t.muted_foreground)
                .child("未发现新设备 · 可用 IP 手动连接")
        } else {
            v_flex()
                .px_2()
                .gap(px(2.0))
                .children(discovered.into_iter().map(|(device_id, name, addr)| {
                    let id = device_id.clone();
                    let row_hover = t.sidebar_accent;
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .px_2()
                        .py_2()
                        .rounded(px(8.0))
                        .hover(move |style| style.bg(row_hover))
                        .child(Avatar::new().name(name.clone()).with_size(px(28.0)))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap(px(1.0))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.sidebar_foreground)
                                        .truncate()
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.muted_foreground)
                                        .child(addr.to_string()),
                                ),
                        )
                        .child(
                            Button::new(SharedString::from(format!("pair-{device_id}")))
                                .outline()
                                .xsmall()
                                .label("配对")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.app.request_pair(addr, Some(&id));
                                    cx.notify();
                                })),
                        )
                }))
        };

        let paired_list = if paired.is_empty() {
            div()
                .px_4()
                .py_2()
                .text_xs()
                .text_color(t.muted_foreground)
                .child("暂无已配对设备")
        } else {
            v_flex()
                .px_2()
                .gap(px(2.0))
                .children(paired.into_iter().map(|(device_id, name, addr, online)| {
                    let address_text = match addr {
                        Some(addr) => format!("{addr} · {}", if online { "在线" } else { "离线" }),
                        None => "未记录地址 · 离线".to_string(),
                    };
                    let row_hover = t.sidebar_accent;
                    let mut row = h_flex()
                        .id(SharedString::from(format!("paired-{device_id}")))
                        .w_full()
                        .gap_2()
                        .items_center()
                        .px_2()
                        .py_2()
                        .rounded(px(8.0))
                        .hover(move |style| style.bg(row_hover))
                        .child(Avatar::new().name(name.clone()).with_size(px(28.0)))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(0.0))
                                .gap(px(1.0))
                                .child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .child(div().size(px(6.0)).rounded_full().bg(if online {
                                            t.success
                                        } else {
                                            t.muted_foreground
                                        }))
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(t.sidebar_foreground)
                                                .truncate()
                                                .child(name),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.muted_foreground)
                                        .truncate()
                                        .child(address_text),
                                ),
                        );
                    if let Some(addr) = addr.filter(|_| !online) {
                        let button_id = SharedString::from(format!("reconnect-{device_id}"));
                        row = row.child(
                            Button::new(button_id)
                                .ghost()
                                .xsmall()
                                .icon(IconName::RefreshCw)
                                .tooltip("重连上次地址")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.app.request_pair(addr, None);
                                    cx.notify();
                                })),
                        );
                    }
                    row
                }))
        };

        let waiting_block = if waiting.is_empty() {
            div()
        } else {
            v_flex()
                .px_4()
                .pb_1()
                .gap_1()
                .children(waiting.into_iter().map(|name| {
                    h_flex()
                        .gap_2()
                        .items_center()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child(div().size(px(6.0)).rounded_full().bg(t.warning))
                        .child(format!("等待 {name} 确认…"))
                }))
        };

        let mut body = v_flex()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scrollbar()
            .child(header)
            .child(waiting_block)
            .child(
                h_flex()
                    .px_3()
                    .pt_3()
                    .pb_1()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.muted_foreground)
                            .child("会话"),
                    )
                    .when(can_group, |section| {
                        section.child(
                            Button::new("new-group")
                                .ghost()
                                .xsmall()
                                .icon(IconName::Plus)
                                .tooltip("新群聊")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.app.open_new_group();
                                    this.group_name
                                        .update(cx, |state, cx| state.set_value("", window, cx));
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(conv_list)
            .child(
                h_flex()
                    .px_3()
                    .pt_4()
                    .pb_1()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.muted_foreground)
                            .child("已配对设备"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child("发现不到也可手动连接"),
                    ),
            )
            .child(paired_list)
            .child(
                h_flex()
                    .px_3()
                    .pt_4()
                    .pb_1()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.muted_foreground)
                            .child("附近设备"),
                    )
                    .child(
                        Button::new("manual-connect")
                            .ghost()
                            .xsmall()
                            .icon(IconName::Link)
                            .tooltip("输入 IP 连接")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_connect(cx);
                            })),
                    ),
            )
            .child(nearby);

        if localsend_enabled {
            body = body
                .child(
                    h_flex()
                        .px_3()
                        .pt_4()
                        .pb_2()
                        .w_full()
                        .justify_between()
                        .items_center()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.muted_foreground)
                                .child("手机传文件"),
                        )
                        .child(
                            div()
                                .size(px(6.0))
                                .mr(px(2.0))
                                .rounded_full()
                                .bg(localsend_dot),
                        ),
                )
                .child(if localsend_devices.is_empty() {
                    div()
                        .px_4()
                        .py_2()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child("正在查找…")
                } else {
                    v_flex()
                        .px_2()
                        .gap(px(2.0))
                        .children(localsend_devices.into_iter().map(|(fingerprint, name)| {
                            let fp = fingerprint.clone();
                            let row_hover = t.sidebar_accent;
                            h_flex()
                                .w_full()
                                .gap_2()
                                .items_center()
                                .px_2()
                                .py(px(5.0))
                                .rounded(px(8.0))
                                .hover(move |style| style.bg(row_hover))
                                .child(
                                    div()
                                        .size(px(28.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(7.0))
                                        .bg(t.sidebar_accent)
                                        .child(
                                            Icon::new(IconName::Smartphone)
                                                .size(px(15.0))
                                                .text_color(t.primary),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.sidebar_foreground)
                                        .truncate()
                                        .child(name),
                                )
                                .child(
                                    Button::new(SharedString::from(format!(
                                        "ls-send-{fingerprint}"
                                    )))
                                    .outline()
                                    .xsmall()
                                    .label("发送")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let Some(start_dir) =
                                            localsend_ui::prepare_file_picker(&mut this.app, &fp)
                                        else {
                                            cx.notify();
                                            return;
                                        };
                                        let fingerprint = fp.clone();
                                        cx.spawn(async move |this, cx| {
                                            let Some(paths) =
                                                localsend_ui::pick_files_to_send(start_dir).await
                                            else {
                                                return;
                                            };
                                            let _ = this.update(cx, |this, cx| {
                                                localsend_ui::send_picked_files(
                                                    &mut this.app,
                                                    &fingerprint,
                                                    paths,
                                                );
                                                cx.notify();
                                            });
                                        })
                                        .detach();
                                        cx.notify();
                                    })),
                                )
                        }))
                })
                .children(outgoing.into_iter().map(|(target, file, sent, total)| {
                    let pct = if total > 0 {
                        (sent.min(total) * 100 / total).min(100)
                    } else {
                        0
                    };
                    div()
                        .px_4()
                        .py_1()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .truncate()
                        .child(format!("→ {target} · {file} · {pct}%"))
                }))
                .children(receiving.into_iter().map(|(sender, file, got, total)| {
                    let pct = if total > 0 {
                        (got.min(total) * 100 / total).min(100)
                    } else {
                        0
                    };
                    div()
                        .px_4()
                        .py_1()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .truncate()
                        .child(format!("← {sender} · {file} · {pct}%"))
                }))
                .children(last_received.into_iter().map(|(file, path)| {
                    h_flex()
                        .px_3()
                        .py_1()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .truncate()
                                .child(format!("已收到 · {file}")),
                        )
                        .child(
                            Button::new("ls-last-open")
                                .ghost()
                                .xsmall()
                                .label("打开")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    util::reveal_path(&mut this.app, &path);
                                    cx.notify();
                                })),
                        )
                }));
        }

        let addr_text = self.app.local_addr_text();
        let addr_copy = addr_text.clone();
        let footer = h_flex()
            .flex_shrink_0()
            .px_3()
            .py_3()
            .gap_2()
            .items_center()
            .justify_between()
            .border_t_1()
            .border_color(t.sidebar_border)
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap_2()
                    .items_center()
                    .child(div().size(px(6.0)).rounded_full().bg(t.success))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .truncate()
                            .child(addr_text),
                    ),
            )
            .child(
                Button::new("copy-local-addr")
                    .ghost()
                    .xsmall()
                    .icon(IconName::Copy)
                    .tooltip("复制局域网地址")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(addr_copy.clone()));
                        this.app.push_toast(ToastKind::Info, "已复制局域网地址");
                        cx.notify();
                    })),
            );

        v_flex()
            .w(px(SIDEBAR_W))
            .h_full()
            .flex_shrink_0()
            .bg(t.sidebar)
            .border_r_1()
            .border_color(t.sidebar_border)
            .child(body)
            .child(footer)
    }
}

// ---------------------------------------------------------------------------
// Main area: chat
// ---------------------------------------------------------------------------

impl AppView {
    fn main_area(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        match self.app.view {
            MainView::Remote if matches!(self.app.remote.state, RemoteState::Controlling(_)) => {
                self.remote_view(window, cx)
            }
            _ => self.chat_area(window, cx),
        }
    }

    fn chat_area(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let Some(conv) = self
            .app
            .selected_conv
            .as_ref()
            .and_then(|id| self.app.store.conversation(id).cloned())
        else {
            return self.welcome(cx);
        };

        let header = self.chat_header(&conv, cx);
        let messages = self.message_list(&conv, cx);
        let composer = self.composer(cx);

        v_flex()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .min_h(px(0.0))
            .bg(t.background)
            .child(header)
            .child(messages)
            .child(composer)
    }

    fn chat_header(&mut self, conv: &Conversation, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let is_group = conv.kind == ConversationKind::Group;
        let peer = conv
            .other_members(&self.app.self_id)
            .next()
            .map(str::to_string);
        let online = peer
            .as_deref()
            .map(|peer| self.app.is_online(peer))
            .unwrap_or(false);

        let mut status_line = if is_group {
            format!("{} 位成员", conv.members.len())
        } else if online {
            "在线".to_string()
        } else {
            "离线".to_string()
        };
        if let Some(peer) = peer.as_deref() {
            if !is_group {
                if let Some(addr) = self.app.peer_addr(peer) {
                    status_line.push_str(" · ");
                    status_line.push_str(&addr.to_string());
                }
                status_line.push_str(" · ");
                status_line.push_str(&format_fingerprint(peer));
            }
        }

        let mut actions = h_flex().gap_1().items_center();
        if let Some(peer_id) = peer.clone() {
            let requesting = self.app.is_remote_requesting_for(&peer_id);
            let remote_icon = if requesting {
                IconName::LoaderCircle
            } else {
                IconName::Monitor
            };
            let remote_peer = peer_id.clone();
            actions = actions.child(
                Button::new("chat-remote")
                    .ghost()
                    .small()
                    .icon(remote_icon)
                    .tooltip(if requesting {
                        "取消远程请求"
                    } else {
                        "远程控制"
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.ensure_remote_control_permission(cx) {
                            return;
                        }
                        this.app.toggle_remote_request(&remote_peer);
                        cx.notify();
                    })),
            );
            let unpair_peer = peer_id.clone();
            actions = actions.child(
                Button::new("chat-unpair")
                    .ghost()
                    .small()
                    .icon(IconName::Unlink)
                    .tooltip("解除配对")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.app.ask_unpair(&unpair_peer);
                        cx.notify();
                    })),
            );
        }

        h_flex()
            .h(px(CHAT_HEADER_H))
            .flex_shrink_0()
            .px_5()
            .justify_between()
            .items_center()
            .border_b_1()
            .border_color(t.border)
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .min_w(px(0.0))
                    .child(Avatar::new().name(conv.title.clone()).with_size(px(34.0)))
                    .child(
                        v_flex()
                            .min_w(px(0.0))
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(conv.title.clone()),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(div().size(px(6.0)).rounded_full().bg(if is_group {
                                        t.muted_foreground
                                    } else if online {
                                        t.success
                                    } else {
                                        t.muted_foreground
                                    }))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(t.muted_foreground)
                                            .child(status_line),
                                    ),
                            ),
                    ),
            )
            .child(actions)
    }

    fn message_list(&mut self, conv: &Conversation, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let messages: Vec<ChatMessage> = self
            .app
            .store
            .messages_for(&conv.id)
            .into_iter()
            .cloned()
            .collect();

        let mut children: Vec<AnyElement> = Vec::new();
        let mut today_key = String::new();
        let mut prev_sender = String::new();
        let mut prev_mine = false;

        for (index, m) in messages.iter().enumerate() {
            let date_key = util::local_date_key(m.timestamp_ms);
            if date_key != today_key {
                today_key = date_key;
                children.push(
                    h_flex()
                        .w_full()
                        .justify_center()
                        .py_2()
                        .child(
                            div()
                                .px_2()
                                .py(px(2.0))
                                .rounded(px(6.0))
                                .bg(t.secondary)
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child(util::date_label(m.timestamp_ms)),
                        )
                        .into_any_element(),
                );
            }

            let mine = m.sender == self.app.self_id;
            let sender_changed = prev_sender != m.sender;
            let show_sender = !mine && conv.kind == ConversationKind::Group && sender_changed;
            let _show_avatar = !mine && (sender_changed || !prev_mine);
            prev_sender = m.sender.clone();
            prev_mine = mine;

            let mut row = h_flex()
                .w_full()
                .gap_2()
                .items_end()
                .when(mine, |row| row.justify_end())
                .when(!mine, |row| row.justify_start());

            if !mine {
                row = row.child(
                    Avatar::new()
                        .name(m.sender_name.clone())
                        .with_size(px(24.0)),
                );
            }

            let body: AnyElement = match &m.body {
                MessageBody::Text(text) => {
                    let (bg, fg) = if mine {
                        (t.primary, t.primary_foreground)
                    } else {
                        (t.secondary, t.foreground)
                    };
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(14.0))
                        .bg(bg)
                        .text_color(fg)
                        .text_size(px(14.0))
                        .max_w(px(540.0))
                        .child(text.clone())
                        .into_any_element()
                }
                MessageBody::File {
                    transfer_id,
                    name,
                    size,
                } => self.file_card(m, transfer_id, name, *size, mine, index, cx),
            };

            let mut time_row = h_flex().gap_1().items_center().child(
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(util::local_hhmm(m.timestamp_ms)),
            );
            if mine && matches!(m.state, DeliveryState::Delivered) {
                time_row = time_row.child(
                    Icon::new(IconName::Check)
                        .size(px(11.0))
                        .text_color(t.success),
                );
            } else if mine && matches!(m.state, DeliveryState::Failed) {
                time_row = time_row.child(
                    Icon::new(IconName::CircleAlert)
                        .size(px(11.0))
                        .text_color(t.danger),
                );
            }
            let time_row = if mine {
                h_flex().w_full().justify_end().child(time_row)
            } else {
                h_flex().w_full().justify_start().child(time_row)
            };

            row = row.child(
                v_flex()
                    .max_w(px(560.0))
                    .min_w(px(0.0))
                    .gap(px(3.0))
                    .when(show_sender, |col| {
                        col.child(
                            div()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child(m.sender_name.clone()),
                        )
                    })
                    .child(body)
                    .child(time_row),
            );
            children.push(row.into_any_element());
        }

        if children.is_empty() {
            children.push(
                v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_sm()
                            .text_color(t.muted_foreground)
                            .child("发条消息打个招呼"),
                    )
                    .into_any_element(),
            );
        }

        h_flex()
            .id("chat-messages")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .justify_center()
            .track_scroll(&self.chat_scroll)
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(820.0))
                    .px_5()
                    .py_3()
                    .gap(px(6.0))
                    .children(children),
            )
    }

    fn composer(&mut self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let can_send = !self.chat_input.read(cx).value().trim().is_empty();

        h_flex()
            .flex_shrink_0()
            .w_full()
            .justify_center()
            .px_5()
            .pt_2()
            .pb_5()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(820.0))
                    .rounded(px(14.0))
                    .border_1()
                    .border_color(t.border)
                    .bg(t.secondary.opacity(0.45))
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .gap_1()
                    .child(
                        Textarea::new(&self.chat_input)
                            .appearance(false)
                            .bordered(false)
                            .w_full(),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .child(
                                Button::new("composer-attach")
                                    .ghost()
                                    .small()
                                    .icon(IconName::Paperclip)
                                    .tooltip("发送文件")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let Some(conv_id) = this.app.selected_conv.clone() else {
                                            return;
                                        };
                                        let Some(conv) =
                                            this.app.store.conversation(&conv_id).cloned()
                                        else {
                                            return;
                                        };
                                        let start_dir = this.app.store.download_dir();
                                        cx.spawn(async move |this, cx| {
                                            let Some(paths) =
                                                transfer::pick_files_to_send(start_dir).await
                                            else {
                                                return;
                                            };
                                            let _ = this.update(cx, |this, cx| {
                                                transfer::send_picked_files(
                                                    &mut this.app,
                                                    conv,
                                                    paths,
                                                );
                                                cx.notify();
                                            });
                                        })
                                        .detach();
                                    })),
                            )
                            .child(
                                Button::new("composer-send")
                                    .primary()
                                    .small()
                                    .icon(IconName::Send)
                                    .tooltip("发送")
                                    .when(can_send, |button| button)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.send_chat_message(window, cx);
                                    })),
                            ),
                    ),
            )
    }

    fn welcome(&mut self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        v_flex()
            .flex_1()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .size(px(64.0))
                    .rounded_full()
                    .bg(t.primary.opacity(0.12))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        Icon::new(IconName::MessageCircle)
                            .size(px(28.0))
                            .text_color(t.primary),
                    ),
            )
            .child(
                div()
                    .font_family(FONT_SERIF)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(22.0))
                    .child("开始聊天"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(t.muted_foreground)
                    .child("配对一台设备，或直接输入地址"),
            )
            .child(
                Button::new("welcome-connect")
                    .primary()
                    .icon(IconName::Link)
                    .label("连接设备")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_connect(cx);
                    })),
            )
    }
}

// ---------------------------------------------------------------------------
// File cards
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Muted,
    Accent,
    Success,
    Warning,
    Danger,
}

struct FileCardVm {
    name: String,
    ext: String,
    status: String,
    tone: Tone,
    frac: Option<f32>,
    path: Option<PathBuf>,
}

fn file_extension(name: &str) -> String {
    let ext = match name.rfind('.') {
        Some(idx) if idx > 0 && idx + 1 < name.len() => &name[idx + 1..],
        _ => "",
    };
    let ext = ext.to_ascii_uppercase();
    if !ext.is_empty() && ext.len() <= 4 && ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        ext
    } else {
        "FILE".to_string()
    }
}

fn file_card_vm(
    app: &LanLinkApp,
    transfer_id: &str,
    wire_name: &str,
    wire_size: u64,
    state: DeliveryState,
) -> FileCardVm {
    let mut vm = FileCardVm {
        name: wire_name.to_string(),
        ext: file_extension(wire_name),
        status: "已过期".to_string(),
        tone: Tone::Muted,
        frac: None,
        path: None,
    };

    if let Some(out) = app.transfers.outgoing.get(transfer_id) {
        vm.name = if out.name.is_empty() {
            wire_name.to_string()
        } else {
            out.name.clone()
        };
        vm.ext = file_extension(&vm.name);
        let pct = (out.progress() * 100.0).round() as u32;
        match &out.phase {
            OutPhase::Preparing => {
                vm.status = "准备中".into();
            }
            OutPhase::WaitingAccept => {
                vm.status = "等待对方接受".into();
                vm.tone = Tone::Accent;
            }
            OutPhase::Sending => {
                vm.status = format!("发送中 {pct}%");
                vm.tone = Tone::Accent;
                vm.frac = Some(out.progress());
            }
            OutPhase::Verifying => {
                vm.status = "对方校验中".into();
                vm.tone = Tone::Accent;
                vm.frac = Some(1.0);
            }
            OutPhase::Done => {
                vm.status = "已送达".into();
                vm.tone = Tone::Success;
                vm.frac = Some(1.0);
                vm.path = Some(out.file_path.clone());
            }
            OutPhase::WaitingReconnect(_) => {
                vm.status = "等待重连".into();
                vm.tone = Tone::Warning;
                vm.frac = Some(out.progress());
            }
            OutPhase::Failed(_) => {
                vm.status = "发送失败".into();
                vm.tone = Tone::Danger;
                vm.frac = Some(out.progress());
            }
        }
    } else if let Some(incoming) = app.transfers.incoming.get(transfer_id) {
        vm.name = if incoming.name.is_empty() {
            wire_name.to_string()
        } else {
            incoming.name.clone()
        };
        vm.ext = file_extension(&vm.name);
        let pct = (incoming.progress() * 100.0).round() as u32;
        let offline = !app.is_online(&incoming.peer_id);
        match &incoming.phase {
            InPhase::Receiving => {
                vm.status = if offline {
                    format!("等待重连 {pct}%")
                } else {
                    format!("接收中 {pct}%")
                };
                vm.tone = if offline { Tone::Warning } else { Tone::Accent };
                vm.frac = Some(incoming.progress());
            }
            InPhase::Verifying => {
                vm.status = "校验中".into();
                vm.tone = Tone::Accent;
                vm.frac = Some(1.0);
            }
            InPhase::Done => {
                vm.status = "已保存".into();
                vm.tone = Tone::Success;
                vm.frac = Some(1.0);
                vm.path = Some(incoming.dest.clone());
            }
            InPhase::Failed(_) => {
                vm.status = "接收失败".into();
                vm.tone = Tone::Danger;
                vm.frac = Some(incoming.progress());
            }
        }
    } else if state == DeliveryState::Failed {
        vm.status = "上次未送达".into();
    }
    let _ = wire_size;
    vm
}

fn tone_color(tone: Tone, t: &gpui_kit::component::theme::Theme) -> Hsla {
    match tone {
        Tone::Muted => t.muted_foreground,
        Tone::Accent => t.primary,
        Tone::Success => t.success,
        Tone::Warning => t.warning,
        Tone::Danger => t.danger,
    }
}

impl AppView {
    #[allow(clippy::too_many_arguments)]
    fn file_card(
        &mut self,
        m: &ChatMessage,
        transfer_id: &str,
        wire_name: &str,
        wire_size: u64,
        mine: bool,
        _index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = cx.theme().clone();
        let vm = file_card_vm(&self.app, transfer_id, wire_name, wire_size, m.state);
        let status_color = tone_color(vm.tone, &t);
        let id = SharedString::from(format!("file-card-{}", m.id));
        let mut card = h_flex()
            .id(id)
            .gap_3()
            .items_center()
            .w(px(360.0))
            .max_w_full()
            .p_3()
            .rounded(px(12.0))
            .bg(t.popover)
            .text_color(t.popover_foreground)
            .border_1()
            .border_color(if mine {
                t.primary.opacity(0.35)
            } else {
                t.border
            })
            .child(
                div()
                    .size(px(38.0))
                    .flex_shrink_0()
                    .rounded(px(8.0))
                    .bg(t.secondary)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.muted_foreground)
                            .child(vm.ext.clone()),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .truncate()
                            .child(vm.name.clone()),
                    )
                    .when(vm.frac.is_some(), |col| {
                        let progress_id = SharedString::from(format!("file-progress-{}", m.id));
                        col.child(
                            Progress::new(progress_id)
                                .value(vm.frac.unwrap_or(0.0) * 100.0)
                                .h(px(4.0)),
                        )
                    })
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(status_color)
                                    .child(vm.status.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child(format_bytes(wire_size)),
                            ),
                    ),
            );

        if let Some(path) = vm.path {
            card = card.child(
                Button::new(SharedString::from(format!("file-open-{}", m.id)))
                    .ghost()
                    .small()
                    .icon(IconName::FolderOpen)
                    .tooltip("打开位置")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        util::reveal_path(&mut this.app, &path);
                        cx.notify();
                    })),
            );
        }
        card.into_any_element()
    }
}

// ---------------------------------------------------------------------------
// Overlays: dialogs, settings, toasts
// ---------------------------------------------------------------------------

fn backdrop(id: &'static str, _cx: &mut Context<AppView>, content: Div) -> Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0.0, 0.0, 0.0, 0.45))
        .on_mouse_down(MouseButton::Left, |_, _, _| {})
        .child(content)
}

fn modal_panel(t: &gpui_kit::component::theme::Theme) -> Div {
    v_flex()
        .w(px(420.0))
        .max_w(px(560.0))
        .rounded(px(16.0))
        .bg(t.popover)
        .text_color(t.popover_foreground)
        .border_1()
        .border_color(t.border)
        .p_5()
        .gap_3()
}

impl AppView {
    fn overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();

        let pairing = self
            .app
            .pairing_queue
            .front()
            .map(|r| (r.conn_id, r.name.clone(), r.fingerprint.clone()));
        let remote_incoming = self
            .app
            .remote
            .incoming
            .as_ref()
            .map(|r| r.peer_name.clone());
        let localsend_incoming = self.app.localsend.incoming.clone();
        let unpair = self.app.unpair_confirm.clone();

        if let Some((conn_id, name, fingerprint)) = pairing {
            out.push(
                self.pairing_modal(conn_id, name, fingerprint, cx)
                    .into_any_element(),
            );
        } else if let Some(peer_name) = remote_incoming {
            out.push(self.remote_request_modal(peer_name, cx).into_any_element());
        } else if let Some(incoming) = localsend_incoming {
            out.push(self.localsend_modal(incoming, cx).into_any_element());
        } else if let Some((device_id, name)) = unpair {
            out.push(self.unpair_modal(device_id, name, cx).into_any_element());
        } else if self.app.new_group.is_some() {
            out.push(self.new_group_modal(cx).into_any_element());
        } else if self.connect_open {
            out.push(self.connect_modal(cx).into_any_element());
        } else if self.permission_guide_open {
            out.push(self.permission_guide_modal(cx).into_any_element());
        } else if self.app.settings_open {
            out.push(self.settings_modal(cx).into_any_element());
        }
        let _ = window;
        out
    }

    fn pairing_modal(
        &mut self,
        conn_id: u64,
        name: String,
        fingerprint: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme().clone();
        let queued = self.app.pairing_queue.len();
        let mut panel = modal_panel(&t);
        panel = panel.child(
            h_flex()
                .justify_between()
                .items_center()
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("配对请求"),
                )
                .when(queued > 1, |head| {
                    head.child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(format!("还有 {} 个", queued - 1)),
                    )
                }),
        );
        panel = panel.child(
            h_flex()
                .gap_3()
                .items_center()
                .child(Avatar::new().name(name.clone()).with_size(px(40.0)))
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(18.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child("设备指纹"),
                        ),
                ),
        );
        panel = panel.child(
            div()
                .w_full()
                .p_3()
                .rounded(px(8.0))
                .bg(t.secondary)
                .flex()
                .justify_center()
                .child(
                    div()
                        .font_family("Consolas")
                        .text_size(px(14.0))
                        .child(fingerprint),
                ),
        );
        panel = panel.child(
            h_flex()
                .w_full()
                .justify_end()
                .gap_2()
                .child(
                    Button::new("pair-reject")
                        .ghost()
                        .label("拒绝")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.app.reject_pairing(conn_id);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("pair-accept")
                        .primary()
                        .icon(IconName::Check)
                        .label("配对")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.app.accept_pairing(conn_id);
                            cx.notify();
                        })),
                ),
        );
        backdrop("pairing-backdrop", cx, panel)
    }

    fn remote_request_modal(&mut self, peer_name: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = cx.theme().clone();
        let mut panel = modal_panel(&t);
        panel =
            panel
                .child(
                    h_flex()
                        .gap_3()
                        .items_center()
                        .child(Avatar::new().name(peer_name.clone()).with_size(px(40.0)))
                        .child(
                            v_flex()
                                .gap_1()
                                .child(
                                    div()
                                        .text_size(px(16.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(peer_name.clone()),
                                )
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(t.muted_foreground)
                                        .child("请求远程控制这台电脑"),
                                ),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .p_3()
                        .rounded(px(8.0))
                        .bg(t.secondary)
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child("允许后会记住这台设备，下次请求无需再次确认；权限绑定设备身份，即使它换了 IP 也有效。可在「设置 → 远程控制」中随时改为仅查看或撤销。"),
                )
                .child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(Button::new("remote-deny").ghost().label("拒绝").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.app.respond_remote_request(None);
                                cx.notify();
                            }),
                        ))
                        .child(
                            Button::new("remote-view")
                                .outline()
                                .icon(IconName::Eye)
                                .label("仅查看")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.app.respond_remote_request(Some(RemoteMode::ViewOnly));
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("remote-control")
                                .primary()
                                .icon(IconName::Monitor)
                                .label("允许控制")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.app.respond_remote_request(Some(RemoteMode::Control));
                                    cx.notify();
                                })),
                        ),
                );
        backdrop("remote-request-backdrop", cx, panel)
    }

    fn localsend_modal(
        &mut self,
        incoming: localsend_ui::IncomingUi,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme().clone();
        let sender_name = if incoming.sender.alias.trim().is_empty() {
            "附近手机".to_string()
        } else {
            incoming.sender.alias.clone()
        };
        let mut panel = modal_panel(&t);
        panel = panel.child(
            h_flex()
                .gap_3()
                .items_center()
                .child(
                    Icon::new(IconName::Smartphone)
                        .size(px(22.0))
                        .text_color(t.primary),
                )
                .child(
                    v_flex()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("文件请求"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child(sender_name),
                        ),
                ),
        );
        let names: Vec<String> = incoming
            .files
            .iter()
            .take(6)
            .map(|f| f.name.clone())
            .collect();
        let count = incoming.files.len();
        let total: u64 = incoming.files.iter().map(|f| f.size).sum();
        panel = panel.child(
            v_flex()
                .gap_1()
                .w_full()
                .children(names.into_iter().map(|name| {
                    h_flex()
                        .gap_2()
                        .items_center()
                        .child(
                            Icon::new(IconName::File)
                                .size(px(14.0))
                                .text_color(t.muted_foreground),
                        )
                        .child(div().text_sm().truncate().child(name))
                })),
        );
        panel = panel
            .child(
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(format!("{count} 个文件 · {}", format_bytes(total))),
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("ls-deny")
                            .ghost()
                            .label("拒绝")
                            .on_click(cx.listener(|this, _, _, cx| {
                                localsend_ui::respond_incoming(&mut this.app, false);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ls-accept")
                            .primary()
                            .icon(IconName::Check)
                            .label("接收")
                            .on_click(cx.listener(|this, _, _, cx| {
                                localsend_ui::respond_incoming(&mut this.app, true);
                                cx.notify();
                            })),
                    ),
            );
        backdrop("ls-request-backdrop", cx, panel)
    }

    fn unpair_modal(
        &mut self,
        device_id: String,
        name: String,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = cx.theme().clone();
        let mut panel = modal_panel(&t);
        panel = panel
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(Avatar::new().name(name.clone()).with_size(px(38.0)))
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_size(px(16.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("解除配对？"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(t.muted_foreground)
                                    .child(format!("与「{name}」断开连接，聊天记录会保留。")),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(Button::new("unpair-cancel").ghost().label("取消").on_click(
                        cx.listener(|this, _, _, cx| {
                            this.app.unpair_confirm = None;
                            cx.notify();
                        }),
                    ))
                    .child(
                        Button::new("unpair-confirm")
                            .danger()
                            .label("解除配对")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = &device_id;
                                this.app.confirm_unpair();
                                cx.notify();
                            })),
                    ),
            );
        backdrop("unpair-backdrop", cx, panel)
    }

    fn connect_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = cx.theme().clone();
        let mut panel = modal_panel(&t).w(px(380.0));
        panel = panel
            .child(
                div()
                    .text_size(px(16.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("连接设备"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child("IP:端口（端口默认 47821）"),
            )
            .child(Input::new(&self.manual_addr).w_full())
            .child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        Button::new("connect-cancel")
                            .ghost()
                            .label("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.connect_open = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("connect-submit")
                            .primary()
                            .icon(IconName::Link)
                            .label("连接")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.submit_manual_connect(window, cx);
                            })),
                    ),
            );
        backdrop("connect-backdrop", cx, panel)
    }

    fn new_group_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = cx.theme().clone();
        let selected: Vec<String> = self
            .app
            .new_group
            .as_ref()
            .map(|g| g.selected.iter().cloned().collect())
            .unwrap_or_default();
        let peers: Vec<(String, String)> = self
            .app
            .store
            .peers
            .iter()
            .map(|p| (p.device_id.clone(), p.name.clone()))
            .collect();

        let mut panel = modal_panel(&t).w(px(400.0));
        let pick_hover = t.secondary;
        panel =
            panel
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("新群聊"),
                )
                .child(Input::new(&self.group_name).w_full())
                .child(v_flex().gap_1().w_full().children(peers.into_iter().map(
                    |(peer_id, name)| {
                        let is_selected = selected.iter().any(|s| s == &peer_id);
                        let id = peer_id.clone();
                        h_flex()
                            .id(SharedString::from(format!("group-pick-{peer_id}")))
                            .w_full()
                            .gap_2()
                            .items_center()
                            .px_2()
                            .py_2()
                            .rounded(px(8.0))
                            .cursor_pointer()
                            .hover(move |style| style.bg(pick_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(group) = &mut this.app.new_group {
                                    if !group.selected.remove(&id) {
                                        group.selected.insert(id.clone());
                                    }
                                }
                                cx.notify();
                            }))
                            .child(
                                div()
                                    .size(px(16.0))
                                    .rounded(px(4.0))
                                    .border_1()
                                    .border_color(if is_selected { t.primary } else { t.border })
                                    .bg(if is_selected {
                                        t.primary
                                    } else {
                                        t.transparent
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(is_selected, |box_div| {
                                        box_div.child(
                                            Icon::new(IconName::Check)
                                                .size(px(11.0))
                                                .text_color(t.primary_foreground),
                                        )
                                    }),
                            )
                            .child(Avatar::new().name(name.clone()).with_size(px(26.0)))
                            .child(div().text_sm().truncate().child(name))
                    },
                )))
                .child(
                    h_flex()
                        .w_full()
                        .justify_end()
                        .gap_2()
                        .child(Button::new("group-cancel").ghost().label("取消").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.app.new_group = None;
                                cx.notify();
                            }),
                        ))
                        .child(
                            Button::new("group-create")
                                .primary()
                                .label("创建")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let name = this.group_name.read(cx).value().to_string();
                                    if let Some(group) = &mut this.app.new_group {
                                        group.name = name;
                                    }
                                    this.app.create_group_from_draft();
                                    if this.app.new_group.is_none() {
                                        this.group_name.update(cx, |state, cx| {
                                            state.set_value("", window, cx)
                                        });
                                    }
                                    cx.notify();
                                })),
                        ),
                );
        backdrop("group-backdrop", cx, panel)
    }

    /// Startup / on-demand macOS permission guide. It stays live while open:
    /// going to System Settings and coming back updates each status row without
    /// reopening the app. Each per-permission button jumps to the exact pane.
    fn permission_guide_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = cx.theme().clone();
        let status = lanlink_platform::permission_status();
        let first_missing = if status.screen_recording == Some(false) {
            Some(PermissionKind::ScreenRecording)
        } else if status.accessibility == Some(false) {
            Some(PermissionKind::Accessibility)
        } else {
            None
        };

        let mut panel = modal_panel(&t).w(px(560.0)).max_w_full();
        panel = panel
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(17.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("启用 macOS 权限"),
                    )
                    .child(div().text_sm().text_color(t.muted_foreground).child(
                        "LanLink 已检查以下权限。点击「打开设置」会直接进入对应的系统设置页面。",
                    )),
            )
            .child(self.permission_row(
                PermissionKind::ScreenRecording,
                "屏幕录制",
                "被控端：允许对方查看本机屏幕",
                status.screen_recording,
                cx,
            ))
            .child(self.permission_row(
                PermissionKind::Accessibility,
                "辅助功能",
                "控制端：向对方发送鼠标与键盘输入",
                status.accessibility,
                cx,
            ))
            .child(self.permission_row(
                PermissionKind::LocalNetwork,
                "本地网络",
                "同一 Wi-Fi 下发现设备、聊天与传文件",
                None,
                cx,
            ))
            .child(div().text_xs().text_color(t.muted_foreground).child(
                "返回 LanLink 后状态会自动更新；屏幕录制首次开启后需退出并重新打开 LanLink。",
            ))
            .child(self.permission_repair_row("permission-guide", cx));

        let footer = h_flex().w_full().justify_end().gap_2().child(
            Button::new("permission-guide-later")
                .ghost()
                .label("稍后")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.permission_guide_open = false;
                    this.permission_reset_confirm = false;
                    cx.notify();
                })),
        );
        let footer = if let Some(kind) = first_missing {
            footer.child(
                Button::new("permission-guide-open-first")
                    .primary()
                    .label(format!("打开{}设置", kind.label()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_permission_pane(kind, cx);
                    })),
            )
        } else {
            footer.child(
                Button::new("permission-guide-done")
                    .primary()
                    .label("完成")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.permission_guide_open = false;
                        this.permission_reset_confirm = false;
                        cx.notify();
                    })),
            )
        };
        panel = panel.child(footer);
        backdrop("permission-guide-backdrop", cx, panel)
    }
}

#[derive(Clone, Copy)]
enum NumField {
    Fps,
    Quality,
    MaxWidth,
}

impl AppView {
    fn settings_modal(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = cx.theme().clone();
        let tab = self.app.settings_tab;

        let mut nav = v_flex()
            .w(px(164.0))
            .h_full()
            .flex_shrink_0()
            .bg(t.sidebar)
            .border_r_1()
            .border_color(t.sidebar_border)
            .p_3()
            .gap_1()
            .child(
                div()
                    .font_family(FONT_SERIF)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(17.0))
                    .text_color(t.sidebar_foreground)
                    .px_2()
                    .pb_2()
                    .child("设置"),
            );

        for tab_id in SettingsTab::ALL {
            let selected = tab_id == tab;
            let hover = t.sidebar_accent;
            let mut row = h_flex()
                .id(SharedString::from(format!("settings-tab-{:?}", tab_id)))
                .w_full()
                .px_2()
                .py_2()
                .rounded(px(8.0))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.app.settings_tab = tab_id;
                    cx.notify();
                }))
                .child(
                    div()
                        .text_sm()
                        .font_weight(if selected {
                            FontWeight::MEDIUM
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if selected {
                            t.sidebar_accent_foreground
                        } else {
                            t.sidebar_foreground
                        })
                        .child(tab_id.label()),
                );
            if selected {
                row = row.bg(t.sidebar_accent);
            }
            nav = nav.child(row);
        }

        let content = self.settings_content(cx);

        let right = v_flex()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .h_full()
            .child(
                h_flex()
                    .h(px(52.0))
                    .flex_shrink_0()
                    .px_6()
                    .justify_between()
                    .items_center()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tab.label()),
                    )
                    .child(
                        Button::new("settings-close")
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.app.settings_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .id("settings-content")
                    .flex_1()
                    .min_h(px(0.0))
                    .gap_4()
                    .px_6()
                    .py_5()
                    .overflow_y_scrollbar()
                    .child(content),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .px_6()
                    .py_3()
                    .justify_end()
                    .gap_2()
                    .border_t_1()
                    .border_color(t.border)
                    .child(
                        Button::new("settings-cancel")
                            .ghost()
                            .label("取消")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.app.settings_open = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("settings-save")
                            .primary()
                            .label("保存")
                            .on_click(cx.listener(|this, _, window, cx| {
                                let name = this.settings_name.read(cx).value().to_string();
                                this.app.settings_draft.name = name;
                                this.app.save_settings_draft();
                                if !this.app.settings_open {
                                    this.settings_name
                                        .update(cx, |state, cx| state.set_value("", window, cx));
                                }
                                cx.notify();
                            })),
                    ),
            );

        let panel = h_flex()
            .w(px(720.0))
            .h(px(500.0))
            .max_w_full()
            .rounded(px(16.0))
            .bg(t.popover)
            .text_color(t.popover_foreground)
            .border_1()
            .border_color(t.border)
            .overflow_hidden()
            .child(nav)
            .child(right);

        backdrop("settings-backdrop", cx, panel)
    }

    fn settings_content(&mut self, cx: &mut Context<Self>) -> Div {
        match self.app.settings_tab {
            SettingsTab::Appearance => self.settings_appearance(cx),
            SettingsTab::General => self.settings_general(cx),
            SettingsTab::Remote => self.settings_remote(cx),
            SettingsTab::Network => self.settings_network(cx),
            SettingsTab::About => self.settings_about(cx),
        }
    }

    fn settings_appearance(&mut self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let current = self.app.store.settings.appearance;
        let modes = [
            (AppearanceMode::System, IconName::Monitor),
            (AppearanceMode::Light, IconName::Sun),
            (AppearanceMode::Dark, IconName::Moon),
        ];
        let buttons = modes.into_iter().map(|(mode, icon)| {
            let selected = current == mode;
            let mut button = Button::new(SharedString::from(format!(
                "appearance-{}",
                appearance_label(mode)
            )))
            .icon(icon)
            .label(appearance_label(mode))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.app.set_appearance(mode);
                theme::apply(mode, this.host_dark, cx);
                cx.notify();
            }));
            if selected {
                button = button.primary();
            } else {
                button = button.outline();
            }
            button
        });

        v_flex()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child("明暗模式"),
            )
            .child(h_flex().gap_2().items_center().children(buttons))
            .child(
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child("跟随系统时，随 Windows / macOS 外观实时切换。"),
            )
    }

    fn settings_general(&mut self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let dir_text = self.app.store.download_dir().display().to_string();
        let localsend_enabled = self.app.settings_draft.localsend_enabled;

        let mut ls_row = h_flex().gap_2().items_center();
        for (value, label, id) in [
            (false, "关闭", "localsend-off"),
            (true, "开启", "localsend-on"),
        ] {
            let selected = localsend_enabled == value;
            let mut button = Button::new(id).xsmall().label(label).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.app.settings_draft.localsend_enabled = value;
                    cx.notify();
                },
            ));
            if selected {
                button = button.primary();
            } else {
                button = button.outline();
            }
            ls_row = ls_row.child(button);
        }

        v_flex()
            .gap_5()
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("设备名称"),
                    )
                    .child(Input::new(&self.settings_name).w(px(280.0))),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("下载位置"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .font_family("Consolas")
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .truncate()
                                    .child(dir_text),
                            )
                            .child(
                                Button::new("settings-pick-dir")
                                    .outline()
                                    .xsmall()
                                    .label("选择")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let current = this.app.store.download_dir();
                                        cx.spawn(async move |this, cx| {
                                            let Some(dir) = crate::util::pick_folder(
                                                "选择文件保存位置",
                                                &current,
                                            )
                                            .await
                                            else {
                                                return;
                                            };
                                            let _ = this.update(cx, |this, cx| {
                                                this.app.apply_download_dir(dir);
                                                cx.notify();
                                            });
                                        })
                                        .detach();
                                    })),
                            )
                            .child(
                                Button::new("settings-reset-dir")
                                    .ghost()
                                    .xsmall()
                                    .label("默认")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.app.reset_download_dir();
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("LocalSend"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child("重启后生效"),
                            ),
                    )
                    .child(ls_row),
            )
    }

    fn settings_remote(&mut self, cx: &mut Context<Self>) -> Div {
        let fps = self.app.settings_draft.fps;
        let quality = self.app.settings_draft.quality as u32;
        let max_width = self.app.settings_draft.max_width;

        v_flex()
            .gap_5()
            .child(self.num_options(
                "opt-fps",
                "帧率",
                "fps",
                &[5, 10, 15, 20],
                fps,
                NumField::Fps,
                cx,
            ))
            .child(self.num_options(
                "opt-quality",
                "画质",
                "%",
                &[50, 75, 90],
                quality,
                NumField::Quality,
                cx,
            ))
            .child(self.num_options(
                "opt-width",
                "最大宽度",
                "px",
                &[1280, 1600, 1920],
                max_width,
                NumField::MaxWidth,
                cx,
            ))
            .child(self.settings_remote_access(cx))
    }

    /// Per-device remembered remote-control permissions. Grants are tied to
    /// the paired identity (device id/public key), not its address, so editing
    /// or revoking here remains unambiguous after a DHCP/IP change.
    fn settings_remote_access(&mut self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let peers: Vec<(String, String, String, Option<RemoteMode>, bool)> = self
            .app
            .store
            .peers
            .iter()
            .map(|peer| {
                (
                    peer.device_id.clone(),
                    peer.name.clone(),
                    self.app.peer_addr_text(&peer.device_id),
                    peer.remote_access,
                    self.app.is_online(&peer.device_id),
                )
            })
            .collect();

        let mut list = v_flex().w_full().gap_2();
        if peers.is_empty() {
            list = list.child(
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child("还没有已配对设备。配对并允许一次远控后，会在这里显示。"),
            );
        }

        for (peer_id, name, addr, grant, online) in peers {
            let status_label = match grant {
                Some(RemoteMode::Control) => "允许控制",
                Some(RemoteMode::ViewOnly) => "仅查看",
                None => "每次请求时确认",
            };
            let status_color = match grant {
                Some(RemoteMode::Control) => t.success,
                Some(RemoteMode::ViewOnly) => t.primary,
                None => t.muted_foreground,
            };
            let state_text = if online { "在线" } else { "离线" };

            let view_id = peer_id.clone();
            let control_id = peer_id.clone();
            let revoke_id = peer_id.clone();

            let mut view_button =
                Button::new(SharedString::from(format!("remember-view-{peer_id}")))
                    .xsmall()
                    .label("仅查看")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.app.set_remote_access(&view_id, RemoteMode::ViewOnly);
                        cx.notify();
                    }));
            if grant == Some(RemoteMode::ViewOnly) {
                view_button = view_button.primary();
            } else {
                view_button = view_button.outline();
            }

            let mut control_button =
                Button::new(SharedString::from(format!("remember-control-{peer_id}")))
                    .xsmall()
                    .label("允许控制")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.app.set_remote_access(&control_id, RemoteMode::Control);
                        cx.notify();
                    }));
            if grant == Some(RemoteMode::Control) {
                control_button = control_button.primary();
            } else {
                control_button = control_button.outline();
            }

            let mut controls = h_flex()
                .w_full()
                .justify_end()
                .gap_1()
                .items_center()
                .child(view_button)
                .child(control_button);
            if grant.is_some() {
                controls = controls.child(
                    Button::new(SharedString::from(format!("revoke-remote-{peer_id}")))
                        .ghost()
                        .xsmall()
                        .label("撤销")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.app.revoke_remote_access(&revoke_id);
                            cx.notify();
                        })),
                );
            }

            list = list.child(
                v_flex()
                    .w_full()
                    .gap_2()
                    .p_3()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_3()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::MEDIUM)
                                            .truncate()
                                            .child(name),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(t.muted_foreground)
                                            .truncate()
                                            .child(format!("{addr} · {state_text}")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(status_color)
                                    .child(status_label),
                            ),
                    )
                    .child(controls),
            );
        }

        v_flex()
            .w_full()
            .gap_2()
            .pt_1()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("已记住的远控权限"),
            )
            .child(div().text_xs().text_color(t.muted_foreground).child(
                "按设备身份记住，IP 变化不影响；对方之后的请求会直接接入。权限修改从下次请求起生效；撤销会立即断开当前远控。",
            ))
            .child(list)
    }

    #[allow(clippy::too_many_arguments)]
    fn num_options(
        &mut self,
        prefix: &'static str,
        title: &'static str,
        unit: &'static str,
        options: &[u32],
        current: u32,
        field: NumField,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = cx.theme().clone();
        let buttons = options.iter().map(|&value| {
            let selected = value == current;
            let id = SharedString::from(format!("{prefix}-{value}"));
            let mut button =
                Button::new(id)
                    .small()
                    .label(value.to_string())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let draft = &mut this.app.settings_draft;
                        match field {
                            NumField::Fps => draft.fps = value,
                            NumField::Quality => draft.quality = value as u8,
                            NumField::MaxWidth => draft.max_width = value,
                        }
                        cx.notify();
                    }));
            if selected {
                button = button.primary();
            } else {
                button = button.outline();
            }
            button
        });

        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                    .child(div().text_xs().text_color(t.muted_foreground).child(unit)),
            )
            .child(h_flex().gap_2().items_center().children(buttons))
    }

    fn settings_network(&mut self, cx: &mut Context<Self>) -> Div {
        let device_id = format_fingerprint(&self.app.self_id);
        let addr = self.app.local_addr_text();
        let ls_status = match &self.app.localsend.status {
            LocalSendStatus::Ready { port } => format!("运行中 · 端口 {port}"),
            LocalSendStatus::Starting => "启动中".to_string(),
            LocalSendStatus::Unavailable(err) => format!("不可用：{err}"),
            LocalSendStatus::Disabled => "未启用".to_string(),
        };
        let permission_status = lanlink_platform::permission_status();

        let mut content = v_flex()
            .gap_4()
            .child(self.copy_value_row("设备 ID", device_id, "dev-id", cx))
            .child(self.copy_value_row("局域网地址", addr, "lan-addr", cx))
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("LocalSend"),
                    )
                    .child(div().text_sm().child(ls_status)),
            );

        if cfg!(target_os = "macos") {
            content = content.child(
                v_flex()
                    .w_full()
                    .gap_3()
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("macOS 权限"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("返回 LanLink 后自动刷新"),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child("首次开启屏幕录制后需退出并重新打开 LanLink 才会生效。"),
                    )
                    .child(self.permission_row(
                        PermissionKind::ScreenRecording,
                        "屏幕录制",
                        "被控端：允许对方查看本机屏幕",
                        permission_status.screen_recording,
                        cx,
                    ))
                    .child(self.permission_row(
                        PermissionKind::Accessibility,
                        "辅助功能",
                        "控制端：向对方发送鼠标与键盘输入",
                        permission_status.accessibility,
                        cx,
                    ))
                    .child(self.permission_row(
                        PermissionKind::LocalNetwork,
                        "本地网络",
                        "同一 Wi-Fi 下发现设备、聊天与传文件",
                        None,
                        cx,
                    )),
            );
            if permission_status.screen_recording == Some(false)
                || permission_status.accessibility == Some(false)
            {
                content = content.child(self.permission_repair_row("permission-settings", cx));
            }
        }
        content
    }

    /// A single macOS permission row with live status and a button that opens
    /// the matching System Settings pane. `None` is used for Local Network,
    /// which macOS does not expose to apps for automatic status detection.
    fn permission_row(
        &mut self,
        kind: PermissionKind,
        title: &'static str,
        detail: &'static str,
        granted: Option<bool>,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = cx.theme().clone();
        let (status, status_color, status_icon) = match granted {
            Some(true) => ("已开启", t.success, IconName::Check),
            Some(false) => ("未生效", t.danger, IconName::CircleAlert),
            None => ("需在系统设置中确认", t.warning, IconName::CircleAlert),
        };
        let row_icon = match kind {
            PermissionKind::ScreenRecording => IconName::Monitor,
            PermissionKind::Accessibility => IconName::ScreenShare,
            PermissionKind::LocalNetwork => IconName::Link,
        };

        h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .justify_between()
            .p_3()
            .rounded(px(10.0))
            .border_1()
            .border_color(t.border)
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .size(px(30.0))
                            .flex_shrink_0()
                            .rounded(px(8.0))
                            .bg(t.secondary)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(row_icon).size(px(15.0)).text_color(t.primary)),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(0.0))
                            .gap(px(1.0))
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                            .child(div().text_xs().text_color(t.muted_foreground).child(detail)),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_2()
                    .items_center()
                    .child(
                        h_flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Icon::new(status_icon)
                                    .size(px(13.0))
                                    .text_color(status_color),
                            )
                            .child(div().text_xs().text_color(status_color).child(status)),
                    )
                    .child(
                        Button::new(SharedString::from(format!("permission-open-{:?}", kind)))
                            .outline()
                            .xsmall()
                            .label("打开设置")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_permission_pane(kind, cx);
                            })),
                    ),
            )
    }

    fn copy_value_row(
        &mut self,
        label: &'static str,
        value: String,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Div {
        let t = cx.theme().clone();
        let value_for_copy = value.clone();
        h_flex()
            .justify_between()
            .items_center()
            .gap_3()
            .child(div().text_sm().text_color(t.muted_foreground).child(label))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .min_w(px(0.0))
                    .child(
                        div()
                            .font_family("Consolas")
                            .text_sm()
                            .truncate()
                            .child(value),
                    )
                    .child(
                        Button::new(id)
                            .ghost()
                            .xsmall()
                            .icon(IconName::Copy)
                            .tooltip("复制")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    value_for_copy.clone(),
                                ));
                                this.app.push_toast(ToastKind::Info, "已复制");
                                cx.notify();
                            })),
                    ),
            )
    }

    fn settings_about(&mut self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        v_flex()
            .items_center()
            .justify_center()
            .gap_2()
            .py_6()
            .child(
                div()
                    .font_family(FONT_SERIF)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(28.0))
                    .child("LanLink"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(t.muted_foreground)
                    .child("局域网 · 聊天 · 文件 · 远控"),
            )
    }

    fn toasts(&mut self, cx: &mut Context<Self>) -> Div {
        let items: Vec<(u64, ToastKind, String)> = self
            .app
            .toasts
            .iter()
            .map(|toast| (toast.id, toast.kind, toast.text.clone()))
            .collect();
        if items.is_empty() {
            return div();
        }
        let t = cx.theme().clone();
        div()
            .absolute()
            .top(px(14.0))
            .right(px(16.0))
            .flex()
            .flex_col()
            .items_end()
            .gap_2()
            .children(items.into_iter().rev().map(|(id, kind, text)| {
                let dot = match kind {
                    ToastKind::Success => t.success,
                    ToastKind::Info => t.primary,
                    ToastKind::Warn => t.warning,
                    ToastKind::Error => t.danger,
                };
                h_flex()
                    .max_w(px(360.0))
                    .gap_2()
                    .items_center()
                    .px_3()
                    .py_2()
                    .rounded(px(10.0))
                    .bg(t.popover)
                    .text_color(t.popover_foreground)
                    .border_1()
                    .border_color(t.border)
                    .child(div().size(px(7.0)).flex_shrink_0().rounded_full().bg(dot))
                    // `min_w_0` lets the text column shrink below its single-line
                    // width so long Chinese/URL/error text wraps inside the
                    // 360 px toast instead of painting past its right edge.
                    .child(div().flex_1().min_w_0().text_sm().child(text))
                    .child(
                        Button::new(SharedString::from(format!("toast-close-{id}")))
                            .ghost()
                            .xsmall()
                            .icon(IconName::X)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.app.dismiss_toast(id);
                                cx.notify();
                            })),
                    )
            }))
    }
}

// ---------------------------------------------------------------------------
// Remote control: banner and controller view
// ---------------------------------------------------------------------------

struct HostBanner {
    peer_name: String,
    mode: RemoteMode,
}

impl HostBanner {
    fn render(self, cx: &mut Context<AppView>) -> Div {
        let t = cx.theme().clone();
        let what = if self.mode == RemoteMode::Control {
            "控制"
        } else {
            "查看"
        };
        h_flex()
            .w_full()
            .h(px(40.0))
            .flex_shrink_0()
            .px_4()
            .justify_between()
            .items_center()
            .bg(t.danger)
            .text_color(t.danger_foreground)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Icon::new(IconName::ScreenShare)
                            .size(px(15.0))
                            .text_color(t.danger_foreground),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("「{}」正在{}本机", self.peer_name, what)),
                    ),
            )
            .child(
                Button::new("host-disconnect")
                    .small()
                    .label("立即断开")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.app.disconnect_hosting();
                        cx.notify();
                    })),
            )
    }
}

impl AppView {
    /// Slim persistent strip shown while a controller session is alive but the
    /// user is back in chat. It makes returning to the remote screen one click
    /// away, including after sending a message or picking files.
    fn remote_resume_bar(&mut self, peer_name: String, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        h_flex()
            .w_full()
            .h(px(38.0))
            .flex_shrink_0()
            .px_4()
            .justify_between()
            .items_center()
            .bg(t.primary.opacity(0.10))
            .border_b_1()
            .border_color(t.border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Icon::new(IconName::Monitor)
                            .size(px(14.0))
                            .text_color(t.primary),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(t.foreground)
                            .child(format!("正在远程控制「{peer_name}」· 远控保持连接")),
                    ),
            )
            .child(
                Button::new("resume-remote-view")
                    .primary()
                    .small()
                    .icon(IconName::Monitor)
                    .label("返回远控")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.app.show_remote_view();
                        cx.notify();
                    })),
            )
    }

    fn remote_view(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let (peer_name, mode, texture, width, height, frames, fps, live, active) =
            match &self.app.remote.state {
                RemoteState::Controlling(sess) => (
                    sess.peer_name.clone(),
                    sess.mode,
                    sess.texture.clone(),
                    sess.width,
                    sess.height,
                    sess.frames,
                    sess.fps(),
                    sess.last_frame_at
                        .map(|at| at.elapsed() < Duration::from_secs(3))
                        .unwrap_or(false),
                    sess.keyboard_active,
                ),
                _ => return div(),
            };
        let stats = if texture.is_some() {
            format!("{width}×{height} · {fps:.1} fps · {frames} 帧")
        } else {
            "等待画面…".to_string()
        };
        let is_control = mode == RemoteMode::Control;
        let active = active && is_control;

        let top = h_flex()
            .h(px(REMOTE_BAR_H))
            .flex_shrink_0()
            .px_5()
            .justify_between()
            .items_center()
            .border_b_1()
            .border_color(t.border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Icon::new(IconName::Monitor)
                            .size(px(15.0))
                            .text_color(t.muted_foreground),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(peer_name),
                    )
                    .child(
                        div()
                            .px_2()
                            .py(px(2.0))
                            .rounded_full()
                            .bg(if is_control {
                                t.primary.opacity(0.15)
                            } else {
                                t.warning.opacity(0.18)
                            })
                            .text_xs()
                            .text_color(if is_control { t.primary } else { t.warning })
                            .child(if is_control { "可控制" } else { "仅查看" }),
                    )
                    .when(!live, |row| {
                        row.child(div().size(px(6.0)).rounded_full().bg(t.warning))
                    }),
            )
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().text_xs().text_color(t.muted_foreground).child(stats))
                    .child(
                        Button::new("remote-to-chat")
                            .ghost()
                            .small()
                            .icon(IconName::MessageCircle)
                            .label("消息与文件")
                            .tooltip("返回会话收发消息和文件，远控保持连接")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.app.leave_remote_view();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("remote-end")
                            .outline()
                            .small()
                            .label("结束远控")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.app.end_controlling("用户结束");
                                this.app.chat_input_focus = true;
                                cx.notify();
                            })),
                    ),
            );

        let hint = if !is_control {
            "仅查看"
        } else if active {
            if cfg!(target_os = "macos") {
                "Esc 释放键盘 · ⌘V 粘贴本机文本"
            } else {
                "Esc 释放键盘 · Ctrl+V 粘贴本机文本"
            }
        } else {
            "点击画面开始控制"
        };

        let mut stage = div()
            .id("remote-stage")
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_hidden()
            .bg(gpui_kit::rgb(0x0b0d0c))
            .track_focus(&self.remote_focus)
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                this.remote_mouse_move(window, ev);
                let _ = cx;
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    let (pos, mods) = (ev.position, ev.modifiers);
                    this.remote_mouse_button(window, pos, mods, MouseButton::Left, true, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    let (pos, mods) = (ev.position, ev.modifiers);
                    this.remote_mouse_button(window, pos, mods, MouseButton::Left, false, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    let (pos, mods) = (ev.position, ev.modifiers);
                    this.remote_mouse_button(window, pos, mods, MouseButton::Right, true, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    let (pos, mods) = (ev.position, ev.modifiers);
                    this.remote_mouse_button(window, pos, mods, MouseButton::Right, false, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    let (pos, mods) = (ev.position, ev.modifiers);
                    this.remote_mouse_button(window, pos, mods, MouseButton::Middle, true, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    let (pos, mods) = (ev.position, ev.modifiers);
                    this.remote_mouse_button(window, pos, mods, MouseButton::Middle, false, cx);
                }),
            )
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
                this.remote_scroll(window, ev, cx);
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.remote_key_down(window, ev, cx);
            }));

        if let Some(texture) = texture {
            stage = stage.child(img(texture).size_full().object_fit(ObjectFit::Contain));
        } else {
            stage = stage.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_sm()
                            .text_color(gpui_kit::rgb(0x9aa39e))
                            .child("等待画面…"),
                    ),
            );
        }

        stage = stage.child(
            div()
                .absolute()
                .bottom(px(18.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .px_3()
                        .py_1()
                        .rounded_full()
                        .bg(hsla(0.0, 0.0, 0.0, 0.55))
                        .text_color(gpui_kit::rgb(0xe6ece8))
                        .text_xs()
                        .child(hint),
                ),
        );

        v_flex()
            .flex_1()
            .min_w(px(0.0))
            .h_full()
            .min_h(px(0.0))
            .bg(t.background)
            .child(top)
            .child(stage)
    }

    fn remote_send(&mut self, event: ProtoInputEvent, reliable: bool) {
        let (peer_id, session_id) = match &self.app.remote.state {
            RemoteState::Controlling(sess) => (sess.peer_id.clone(), sess.session_id.clone()),
            _ => return,
        };
        let Some(link) = self.app.node.link(&peer_id) else {
            return;
        };
        let message = WireMessage::Input { session_id, event };
        if reliable {
            self.app.rt.spawn(async move {
                let _ = link.send(&message).await;
            });
        } else {
            let _ = link.try_send(&message);
        }
    }

    fn remote_point(&self, window: &Window, position: Point<Pixels>) -> Option<(f32, f32)> {
        let RemoteState::Controlling(sess) = &self.app.remote.state else {
            return None;
        };
        if sess.width == 0 || sess.height == 0 {
            return None;
        }
        let viewport = window.viewport_size();
        let vw = f32::from(viewport.width);
        let vh = f32::from(viewport.height);
        let sw = vw - SIDEBAR_W;
        let sh = vh - REMOTE_BAR_H;
        if sw <= 0.0 || sh <= 0.0 {
            return None;
        }
        let scale = (sw / sess.width as f32).min(sh / sess.height as f32);
        let iw = sess.width as f32 * scale;
        let ih = sess.height as f32 * scale;
        let ox = SIDEBAR_W + (sw - iw) / 2.0;
        let oy = REMOTE_BAR_H + (sh - ih) / 2.0;
        let x = f32::from(position.x);
        let y = f32::from(position.y);
        if x < ox || y < oy || x > ox + iw || y > oy + ih {
            return None;
        }
        Some((
            ((x - ox) / iw).clamp(0.0, 1.0),
            ((y - oy) / ih).clamp(0.0, 1.0),
        ))
    }

    fn remote_mouse_move(&mut self, window: &Window, ev: &MouseMoveEvent) {
        let Some((x, y)) = self.remote_point(window, ev.position) else {
            return;
        };
        let changed = match &mut self.app.remote.state {
            RemoteState::Controlling(sess) => {
                let changed = sess
                    .last_pointer
                    .map(|(lx, ly)| (lx - x).abs() > 0.0001 || (ly - y).abs() > 0.0001)
                    .unwrap_or(true);
                if changed {
                    sess.last_pointer = Some((x, y));
                }
                changed
            }
            _ => false,
        };
        if changed {
            self.remote_send(ProtoInputEvent::MouseMove { x, y }, false);
        }
    }

    fn remote_mouse_button(
        &mut self,
        window: &mut Window,
        ev_position: Point<Pixels>,
        modifiers: Modifiers,
        button: MouseButton,
        pressed: bool,
        cx: &mut Context<Self>,
    ) {
        let is_control = matches!(
            &self.app.remote.state,
            RemoteState::Controlling(sess) if sess.mode == RemoteMode::Control
        );
        if !is_control {
            return;
        }
        let Some((x, y)) = self.remote_point(window, ev_position) else {
            return;
        };
        let proto_button = match button {
            MouseButton::Left => ProtoMouseButton::Left,
            MouseButton::Right => ProtoMouseButton::Right,
            MouseButton::Middle => ProtoMouseButton::Middle,
            _ => return,
        };
        if pressed && button == MouseButton::Left {
            // Focus is required for on_key_down to receive the remote keys.
            window.focus(&self.remote_focus, cx);
            if let RemoteState::Controlling(sess) = &mut self.app.remote.state {
                sess.keyboard_active = true;
                sess.last_pointer = Some((x, y));
            }
            cx.notify();
        }
        self.remote_send(
            ProtoInputEvent::MouseButton {
                button: proto_button,
                pressed,
                x,
                y,
                modifiers: util::protocol_modifiers(&modifiers),
            },
            true,
        );
    }

    fn remote_scroll(&mut self, window: &Window, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let _ = cx;
        let Some((x, y)) = self.remote_point(window, ev.position) else {
            return;
        };
        let (dx, dy) = util::wheel_notches(&ev.delta);
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        self.remote_send(ProtoInputEvent::Wheel { dx, dy, x, y }, false);
    }

    fn remote_key_down(&mut self, window: &mut Window, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let active = match &self.app.remote.state {
            RemoteState::Controlling(sess) => {
                sess.mode == RemoteMode::Control && sess.keyboard_active
            }
            _ => false,
        };
        if !active {
            return;
        }
        window.prevent_default();
        let plain = !ev.keystroke.modifiers.modified();
        if ev.keystroke.key.eq_ignore_ascii_case("escape") && plain {
            if let RemoteState::Controlling(sess) = &mut self.app.remote.state {
                sess.keyboard_active = false;
            }
            cx.notify();
            return;
        }
        // egui-winit used to turn Ctrl/Cmd+V into a Paste event carrying the
        // local clipboard. GPUI delivers a normal key chord instead, which
        // would paste on the host from *its* clipboard. Bridge plain paste to
        // the controller's text; modified chords (e.g. Ctrl+Shift+V) still go
        // to the host so its clipboard remains reachable where supported.
        if util::is_clipboard_paste_shortcut(&ev.keystroke, cfg!(target_os = "macos")) {
            let clipboard_text = cx.read_from_clipboard().and_then(|item| item.text());
            match util::prepare_clipboard_paste(clipboard_text.as_deref()) {
                Ok(text) => self.remote_send(ProtoInputEvent::Text { text }, true),
                Err(error) => {
                    self.app.push_toast(ToastKind::Warn, error.user_message());
                    cx.notify();
                }
            }
            return;
        }
        if let Some(key) = util::keycode_from_key(&ev.keystroke.key) {
            self.remote_send(
                ProtoInputEvent::KeyChord {
                    key,
                    modifiers: util::protocol_modifiers(&ev.keystroke.modifiers),
                },
                true,
            );
        } else if let Some(text) = &ev.keystroke.key_char {
            if !text.is_empty() {
                self.remote_send(
                    ProtoInputEvent::Text {
                        text: text.to_string(),
                    },
                    true,
                );
            }
        }
    }
}
