//! LanLink screens: sidebar, chat, welcome / empty states, modal dialogs and
//! the toast host.
//!
//! Visual language (second edition): editorial desktop tool. Paper / ink
//! surfaces, hairline rules, one restrained accent per theme, Noto Serif SC
//! for display moments, line icons painted with the active palette. All
//! colours come from `theme::palette()`; nothing here hard-codes a hex value.

use crate::app::{appearance_label, LanLinkApp, MainView, SettingsTab, ToastKind};
use crate::theme::{self, Icon};
use crate::util;
use eframe::egui::{
    self, Align, Align2, Color32, Context, CornerRadius, Frame, Id, Layout, Margin, Painter, Pos2,
    Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, Vec2,
};
use lanlink_core::{
    format_fingerprint, AppearanceMode, ChatMessage, Conversation, ConversationKind, DeliveryState,
    MessageBody,
};
use std::net::SocketAddr;

const SIDEBAR_W: f32 = 300.0;

// ===========================================================================
// Top-level composition
// ===========================================================================

pub fn draw_app(app: &mut LanLinkApp, ui: &mut Ui, ctx: &Context) {
    // The red "being controlled" banner must be above every other panel.
    crate::remote_ui::host_banner(app, ui, ctx);

    egui::Panel::left("lanlink-sidebar")
        .exact_size(SIDEBAR_W)
        .resizable(false)
        .show_separator_line(true)
        .frame(
            Frame::new()
                .fill(theme::palette().sidebar)
                .inner_margin(Margin { left: 18, right: 16, top: 16, bottom: 12 }),
        )
        .show(ui, |ui| draw_sidebar(app, ui, ctx));

    egui::CentralPanel::default()
        .frame(Frame::new().fill(theme::palette().bg).inner_margin(Margin::same(0)))
        .show(ui, |ui| match app.view {
            MainView::Chat => draw_chat(app, ui, ctx),
            MainView::Remote => crate::remote_ui::draw_remote_view(app, ui, ctx),
        });

    draw_modals(app, ctx);
    draw_drop_overlay(ctx);
    draw_toasts(app, ctx);
}

/// Full-window hint shown while files are dragged over the app.
fn draw_drop_overlay(ctx: &Context) {
    let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
    if !hovering {
        return;
    }
    let p = theme::palette();
    let rect = ctx.content_rect();
    egui::Area::new(Id::new("lanlink-drop-overlay"))
        .order(egui::Order::Tooltip)
        .fixed_pos(rect.min)
        .interactable(false)
        .show(ctx, |ui| {
            let (r, _) = ui.allocate_exact_size(rect.size(), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(r, 0.0, p.scrim);
            painter.rect_stroke(
                r.shrink(14.0),
                CornerRadius::same(12),
                Stroke::new(1.5, p.accent),
                StrokeKind::Inside,
            );
            let g = painter.layout_no_wrap(
                "松开鼠标，把文件发到当前会话".to_string(),
                theme::serif(28.0),
                p.text,
            );
            painter.galley(
                r.center() - g.size() * 0.5 - Vec2::new(0.0, 16.0),
                g,
                p.text,
            );
            let g2 = painter.layout_no_wrap(
                "可一次拖入多个文件 · 文件会逐个发送给当前会话的在线成员".to_string(),
                theme::regular(12.5),
                p.text_secondary,
            );
            painter.galley(
                r.center() - g2.size() * 0.5 + Vec2::new(0.0, 26.0),
                g2,
                p.text_secondary,
            );
        });
}

// ===========================================================================
// Shared atoms
// ===========================================================================

fn section_label(ui: &mut Ui, text: &str) {
    let p = theme::palette();
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(theme::medium(10.8))
                .color(p.text_muted),
        )
        .selectable(false),
    );
}

/// Quiet empty hint: two lines of text, no box.
fn empty_hint(ui: &mut Ui, title: &str, sub: &str) {
    let p = theme::palette();
    ui.add_space(2.0);
    ui.add(
        egui::Label::new(RichText::new(title).size(12.0).color(p.text_secondary))
            .wrap()
            .selectable(false),
    );
    ui.add_space(2.0);
    ui.add(
        egui::Label::new(RichText::new(sub).size(11.0).color(p.text_muted))
            .wrap()
            .selectable(false),
    );
}

fn appearance_icon(mode: AppearanceMode) -> Icon {
    match mode {
        AppearanceMode::System => Icon::Auto,
        AppearanceMode::Light => Icon::Sun,
        AppearanceMode::Dark => Icon::Moon,
    }
}

fn host_theme_name(host: Option<egui::Theme>) -> &'static str {
    match host {
        Some(egui::Theme::Dark) => "深色",
        Some(egui::Theme::Light) => "浅色",
        None => "未知（按深色处理）",
    }
}

/// Warning / danger / info note: a thin coloured bar + tinted quiet block
/// (never a loud solid slab).
#[derive(Clone, Copy)]
pub(crate) enum NoticeKind {
    Warning,
    Info,
}

pub(crate) fn notice_box(ui: &mut Ui, kind: NoticeKind, text: &str) {
    let p = theme::palette();
    let (bg, bar, fg) = match kind {
        NoticeKind::Warning => (p.warning_soft, p.warning, p.warning),
        NoticeKind::Info => (p.accent_soft, p.accent, p.accent_text),
    };
    let resp = Frame::new()
        .fill(bg)
        .corner_radius(6)
        .inner_margin(Margin { left: 14, right: 10, top: 8, bottom: 8 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(
                egui::Label::new(RichText::new(text).size(11.2).color(fg))
                    .wrap()
                    .selectable(false),
            );
        });
    let r = resp.response.rect;
    ui.painter().rect_filled(
        eframe::egui::Rect::from_min_size(
            Pos2::new(r.left(), r.top() + 4.0),
            Vec2::new(2.5, (r.height() - 8.0).max(4.0)),
        ),
        CornerRadius::same(1),
        bar,
    );
}

// ===========================================================================
// Sidebar
// ===========================================================================

fn draw_sidebar(app: &mut LanLinkApp, ui: &mut Ui, ctx: &Context) {
    draw_brand(ui);
    ui.add_space(14.0);
    draw_identity_block(app, ui);
    ui.add_space(12.0);
    if draw_pairing_wait(app, ui) {
        ui.add_space(8.0);
    }

    let footer_h = 48.0;
    let scroll_h = (ui.available_height() - footer_h).max(80.0);
    egui::ScrollArea::vertical()
        .id_salt("sidebar-scroll")
        .max_height(scroll_h)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if let Some(name) = app.controlling_peer_name() {
                draw_resume_remote_row(app, ui, &name);
                ui.add_space(10.0);
            }
            draw_conversation_list(app, ui);
            ui.add_space(18.0);
            draw_discovered_list(app, ui);
            ui.add_space(14.0);
            crate::localsend_ui::draw_section(app, ui);
            ui.add_space(18.0);
            draw_manual_connect(app, ui);
            ui.add_space(6.0);
        });

    ui.add_space(4.0);
    draw_sidebar_footer(app, ui, ctx);
}

/// Small stamp mark: a quiet rounded tile with two fine interlocking rings.
fn paint_logo(painter: &Painter, rect: Rect) {
    let p = theme::palette();
    let r = rect.width();
    let cr = CornerRadius::same((r * 0.25).round().clamp(4.0, 14.0) as u8);
    painter.rect_filled(rect, cr, p.accent);
    let c = rect.center();
    let stroke = Stroke::new((r * 0.060).max(1.35), p.on_accent);
    let rr = r * 0.155;
    let off = r * 0.125;
    painter.circle_stroke(Pos2::new(c.x - off, c.y), rr, stroke);
    painter.circle_stroke(Pos2::new(c.x + off, c.y), rr, stroke);
}

fn draw_brand(ui: &mut Ui) {
    let p = theme::palette();
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
        paint_logo(&ui.painter_at(rect), rect);
        ui.add_space(5.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add(
                egui::Label::new(RichText::new("LanLink").font(theme::serif(26.0)).color(p.text))
                    .selectable(false),
            );
            ui.add_space(2.0);
            ui.add(
                egui::Label::new(
                    RichText::new("局域网直连 · 消息 · 文件 · 远控")
                        .size(10.0)
                        .color(p.text_muted),
                )
                .selectable(false),
            );
        });
    });
}

fn draw_identity_block(app: &mut LanLinkApp, ui: &mut Ui) {
    let p = theme::palette();
    let name = app.store.settings.name.clone();
    let id_fp = format_fingerprint(&app.self_id);
    let addr = app.local_addr_text();
    let mut copied: Option<&'static str> = None;

    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
        theme::paint_avatar(ui.painter(), rect.center(), 18.0, &name, Some(true), p.sidebar);
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(
                egui::Label::new(
                    RichText::new(&name)
                        .font(theme::medium(15.0))
                        .color(p.text),
                )
                .truncate()
                .selectable(false),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 2.8, p.success);
                ui.add(
                    egui::Label::new(RichText::new("本机在线").size(10.3).color(p.text_muted))
                        .selectable(false),
                );
            });
        });
    });
    ui.add_space(8.0);
    if copy_row(ui, "设备 ID", &id_fp, true) {
        copied = Some("设备 ID 已复制到剪贴板。");
    }
    ui.add_space(4.0);
    theme::divider(ui);
    ui.add_space(4.0);
    if copy_row(ui, "局域网", &addr, true) {
        copied = Some("局域网地址已复制到剪贴板。");
    }
    ui.add_space(4.0);
    theme::divider(ui);
    if let Some(text) = copied {
        app.push_toast(ToastKind::Success, text);
    }
}

/// Read-only label + value row with a quiet copy button.
fn copy_row(ui: &mut Ui, label: &str, value: &str, mono: bool) -> bool {
    let p = theme::palette();
    let mut copied = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_sized(
            [42.0, 22.0],
            egui::Label::new(RichText::new(label).size(10.3).color(p.text_muted)).selectable(false),
        );
        let btn_w = 34.0;
        let val_w = (ui.available_width() - btn_w - 4.0).max(30.0);
        let font = if mono { theme::mono(11.2) } else { theme::regular(12.0) };
        ui.add_sized(
            [val_w, 22.0],
            egui::Label::new(RichText::new(value).font(font).color(p.text_secondary))
                .truncate()
                .selectable(false),
        );
        if theme::tiny_button(ui, "复制", false).clicked() {
            ui.ctx().copy_text(value.to_string());
            copied = true;
        }
    });
    copied
}

/// Persistent "waiting for the peer to confirm" notes for the whole duration
/// of an outgoing pairing handshake. Returns true when something was drawn.
fn draw_pairing_wait(app: &mut LanLinkApp, ui: &mut Ui) -> bool {
    let mut waits: Vec<(String, String)> = Vec::new();
    for id in app.waiting_pair.keys() {
        let name = app.peer_name(id);
        waits.push((
            format!("已向「{name}」发送配对请求"),
            "等待对方在弹窗中点击「接受并配对」…".to_string(),
        ));
    }
    for id in app.connecting.keys() {
        if app.waiting_pair.contains_key(id) {
            continue;
        }
        let name = app.peer_name(id);
        waits.push((
            format!("正在连接「{name}」…"),
            "正在与对方建立加密连接".to_string(),
        ));
    }
    if let Some((addr, _)) = app.manual_connecting {
        if !waits.iter().any(|(t, _)| t.contains(&addr.ip().to_string())) {
            waits.push((
                format!("正在连接 {addr} …"),
                "正在与对方建立加密连接".to_string(),
            ));
        }
    }
    if waits.is_empty() {
        return false;
    }
    let p = theme::palette();
    let t = ui.input(|i| i.time) as f32;
    for (title, sub) in waits {
        let resp = Frame::new()
            .fill(p.warning_soft)
            .corner_radius(8)
            .inner_margin(Margin { left: 13, right: 10, top: 9, bottom: 9 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    theme::paint_spinner(ui.painter(), r.center(), 6.0, t, p.warning);
                    ui.add_space(2.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.add(
                            egui::Label::new(
                                RichText::new(&title)
                                    .font(theme::medium(11.8))
                                    .color(p.warning),
                            )
                            .truncate()
                            .selectable(false),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(&sub).size(10.3).color(p.text_secondary),
                            )
                            .wrap()
                            .selectable(false),
                        );
                    });
                });
            });
        let r = resp.response.rect;
        ui.painter().rect_filled(
            Rect::from_min_size(Pos2::new(r.left(), r.top() + 5.0), Vec2::new(2.5, (r.height() - 10.0).max(4.0))),
            CornerRadius::same(1),
            p.warning,
        );
        ui.add_space(6.0);
    }
    true
}

/// Quiet accent-tinted row shown while a controller session is active and the
/// user is looking at a chat instead of the remote stage.
fn draw_resume_remote_row(app: &mut LanLinkApp, ui: &mut Ui, name: &str) {
    let p = theme::palette();
    let short: String = name.chars().take(10).collect();
    let label = format!("远程控制中：{short} · 返回画面");
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 36.0), Sense::hover());
    let pal = theme::ButtonPalette {
        fill: p.accent_soft,
        hover: p.accent_soft,
        active: p.accent_soft,
        fg: p.accent_text,
        hover_fg: p.accent_text,
        stroke: Color32::TRANSPARENT,
    };
    let resp = theme::painted_button_ex(
        ui,
        rect,
        ui.make_persistent_id("sidebar-resume-remote"),
        &label,
        Some(Icon::Monitor),
        pal,
        11.5,
        true,
    );
    ui.painter().rect_filled(
        Rect::from_min_size(Pos2::new(rect.left(), rect.top() + 7.0), Vec2::new(2.5, rect.height() - 14.0)),
        CornerRadius::same(1),
        p.accent,
    );
    if resp.clicked() {
        app.view = MainView::Remote;
    }
}

// ---------------------------------------------------------------------------
// Conversation list
// ---------------------------------------------------------------------------

struct ConvRow {
    id: String,
    title: String,
    preview: String,
    time: String,
    unread: u32,
    selected: bool,
    online: Option<bool>,
    avatar_seed: String,
    is_group: bool,
}

fn list_time(timestamp_ms: u64) -> String {
    let now = lanlink_core::now_ms();
    if now.saturating_sub(timestamp_ms) < 86_400_000 {
        util::local_hhmm(timestamp_ms)
    } else {
        use chrono::{Local, TimeZone};
        Local
            .timestamp_millis_opt(timestamp_ms as i64)
            .single()
            .map(|d| d.format("%m-%d").to_string())
            .unwrap_or_else(|| "--".to_string())
    }
}

fn message_preview(m: &ChatMessage, self_id: &str, is_group: bool) -> String {
    let body = match &m.body {
        MessageBody::Text(t) => t.replace(['\n', '\r'], " "),
        MessageBody::File { name, .. } => format!("[文件] {name}"),
    };
    if m.sender == self_id {
        format!("我：{body}")
    } else if is_group {
        format!("{}：{body}", m.sender_name)
    } else {
        body
    }
}

fn build_conv_rows(app: &LanLinkApp) -> Vec<ConvRow> {
    let self_id = app.self_id.clone();
    app.store
        .sorted_conversations()
        .into_iter()
        .map(|conv| {
            let group = conv.kind == ConversationKind::Group;
            let online = if group {
                None
            } else {
                Some(
                    conv.members
                        .iter()
                        .find(|m| **m != self_id)
                        .map(|peer| app.is_online(peer))
                        .unwrap_or(false),
                )
            };
            let (preview, time) = match app.store.last_message_for(&conv.id) {
                Some(m) => (
                    message_preview(m, &self_id, group),
                    list_time(m.timestamp_ms),
                ),
                None => ("还没有消息，打个招呼吧".to_string(), String::new()),
            };
            let title = if conv.title.trim().is_empty() {
                if group {
                    "未命名群聊".to_string()
                } else {
                    conv.members
                        .iter()
                        .find(|m| **m != self_id)
                        .map(|id| app.peer_name(id))
                        .unwrap_or_else(|| "会话".to_string())
                }
            } else {
                conv.title.clone()
            };
            ConvRow {
                id: conv.id.clone(),
                avatar_seed: title.clone(),
                title,
                preview,
                time,
                unread: app.unread.get(&conv.id).copied().unwrap_or(0),
                selected: app.selected_conv.as_deref() == Some(conv.id.as_str()),
                online,
                is_group: group,
            }
        })
        .collect()
}

fn draw_conversation_list(app: &mut LanLinkApp, ui: &mut Ui) {
    let p = theme::palette();
    ui.horizontal(|ui| {
        section_label(ui, "会话");
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if theme::tiny_button(ui, "＋ 新群聊", true).clicked() {
                app.open_new_group();
            }
        });
    });
    ui.add_space(2.0);

    let rows = build_conv_rows(app);
    if rows.is_empty() {
        empty_hint(
            ui,
            "还没有会话",
            "配对一台设备后，私聊会自动出现在这里。",
        );
        return;
    }

    let mut clicked: Option<String> = None;
    for row in &rows {
        if draw_conv_row(ui, row).clicked() {
            clicked = Some(row.id.clone());
        }
    }
    if let Some(id) = clicked {
        app.select_conversation(&id);
    }
    let _ = p;
}

fn draw_conv_row(ui: &mut Ui, row: &ConvRow) -> Response {
    let p = theme::palette();
    let width = ui.available_width();
    let height = 56.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let resp = ui.interact(
        rect,
        ui.make_persistent_id(("conv-row", &row.id)),
        Sense::click(),
    );
    let hovered = resp.hovered();
    let painter = ui.painter_at(rect);

    let bg = if row.selected {
        p.accent_soft
    } else if hovered {
        p.surface
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(6), bg);
    }
    if row.selected {
        painter.rect_filled(
            Rect::from_min_size(
                Pos2::new(rect.left(), rect.top() + 9.0),
                Vec2::new(2.6, rect.height() - 18.0),
            ),
            CornerRadius::same(1),
            p.accent,
        );
    }

    // Monogram tile.
    let avatar_center = Pos2::new(rect.left() + 28.0, rect.center().y);
    let ring = if row.selected {
        p.accent_soft
    } else if hovered {
        p.surface
    } else {
        p.sidebar
    };
    theme::paint_avatar(&painter, avatar_center, 16.0, &row.avatar_seed, row.online, ring);

    let text_left = rect.left() + 52.0;
    let right = rect.right() - 10.0;
    let secondary = if row.selected { p.text_secondary } else { p.text_muted };

    // 私聊 / 群聊 tag before the title.
    let (badge_text, badge_fg) = if row.is_group {
        ("群聊", p.accent_text)
    } else {
        ("私聊", secondary)
    };
    let badge_g = painter.layout_no_wrap(badge_text.to_owned(), theme::medium(9.2), badge_fg);
    let badge_w = badge_g.size().x + 10.0;
    let badge_rect = Rect::from_min_size(
        Pos2::new(text_left, rect.top() + 11.0),
        Vec2::new(badge_w, 15.5),
    );
    painter.rect_filled(badge_rect, CornerRadius::same(4), p.surface);
    painter.galley(badge_rect.center() - badge_g.size() * 0.5, badge_g, badge_fg);

    let title_left = text_left + badge_w + 5.0;
    let time_g = painter.layout_no_wrap(row.time.clone(), theme::regular(10.2), secondary);
    let time_w = time_g.size().x;
    let title_max = (right - title_left - time_w - 8.0).max(24.0);
    let title_g = theme::truncating(ui, &row.title, theme::medium(13.5), p.text, title_max);
    painter.galley(Pos2::new(title_left, rect.top() + 8.0), title_g, p.text);
    painter.galley(
        Pos2::new(right - time_w, rect.top() + 11.0),
        time_g,
        secondary,
    );

    // Preview + quiet unread count.
    let unread_text = if row.unread > 0 {
        Some(if row.unread > 99 {
            "99+".to_string()
        } else {
            row.unread.to_string()
        })
    } else {
        None
    };
    let unread_w = unread_text
        .as_ref()
        .map(|t| painter.layout_no_wrap(t.clone(), theme::medium(10.2), p.accent_text).size().x + 8.0)
        .unwrap_or(0.0);
    let preview_max = (right - text_left - unread_w).max(24.0);
    let preview_color = if row.unread > 0 { p.text_secondary } else { p.text_muted };
    let preview_g = theme::truncating(ui, &row.preview, theme::regular(11.3), preview_color, preview_max);
    painter.galley(Pos2::new(text_left, rect.top() + 31.0), preview_g, preview_color);
    if let Some(t) = unread_text {
        let g = painter.layout_no_wrap(t, theme::medium(10.2), p.accent_text);
        painter.galley(
            Pos2::new(right - g.size().x, rect.top() + 32.5),
            g,
            p.accent_text,
        );
    }

    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

// ---------------------------------------------------------------------------
// Discovered / paired devices
// ---------------------------------------------------------------------------

struct PeerRow {
    device_id: String,
    name: String,
    addr: Option<SocketAddr>,
    paired: bool,
    online: bool,
    waiting: bool,
    connecting: bool,
    fresh: bool,
}

fn build_peer_rows(app: &LanLinkApp) -> Vec<PeerRow> {
    let mut map: std::collections::HashMap<String, PeerRow> = std::collections::HashMap::new();
    for pe in &app.store.peers {
        let disc = app.discovered.get(&pe.device_id);
        let online_addr = app.online.get(&pe.device_id).copied();
        let addr = online_addr.or_else(|| disc.map(|d| d.addr)).or(pe.last_addr);
        map.insert(
            pe.device_id.clone(),
            PeerRow {
                device_id: pe.device_id.clone(),
                name: if pe.name.trim().is_empty() {
                    format!("设备 {}", util::short_id(&pe.device_id))
                } else {
                    pe.name.clone()
                },
                addr,
                paired: true,
                online: online_addr.is_some(),
                waiting: app.waiting_pair.contains_key(&pe.device_id),
                connecting: app.connecting.contains_key(&pe.device_id),
                fresh: disc
                    .map(|d| d.last_seen.elapsed() < std::time::Duration::from_secs(7))
                    .unwrap_or(false),
            },
        );
    }
    for d in app.discovered.values() {
        if map.contains_key(&d.device_id) || d.device_id == app.self_id {
            continue;
        }
        map.insert(
            d.device_id.clone(),
            PeerRow {
                device_id: d.device_id.clone(),
                name: if d.name.trim().is_empty() {
                    format!("设备 {}", util::short_id(&d.device_id))
                } else {
                    d.name.clone()
                },
                addr: Some(d.addr),
                paired: false,
                online: false,
                waiting: app.waiting_pair.contains_key(&d.device_id),
                connecting: app.connecting.contains_key(&d.device_id),
                fresh: d.last_seen.elapsed() < std::time::Duration::from_secs(7),
            },
        );
    }
    let mut rows: Vec<PeerRow> = map.into_values().collect();
    rows.sort_by_key(|r| {
        let rank = if r.paired && r.online {
            0
        } else if r.paired {
            1
        } else if r.waiting || r.connecting || r.fresh {
            2
        } else {
            3
        };
        (rank, r.name.to_lowercase())
    });
    rows
}

fn draw_discovered_list(app: &mut LanLinkApp, ui: &mut Ui) {
    let p = theme::palette();
    ui.horizontal(|ui| {
        section_label(ui, "发现设备");
        if !app.online.is_empty() {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("{} 台在线", app.online.len()))
                            .size(10.2)
                            .color(p.text_muted),
                    )
                    .selectable(false),
                );
            });
        }
    });
    ui.add_space(2.0);

    let rows = build_peer_rows(app);
    if rows.is_empty() {
        empty_hint(
            ui,
            "正在寻找同一 Wi-Fi 下的设备…",
            "请确认双方连接同一网络，并在防火墙中允许 LanLink 访问专用网络；也可以在下方手动输入地址。",
        );
        return;
    }

    let mut pair_clicked: Option<(SocketAddr, String)> = None;
    let mut open_conv: Option<(String, String)> = None;

    for row in &rows {
        let width = ui.available_width();
        let height = 50.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
        let row_id = ui.make_persistent_id(("peer-row", &row.device_id));
        let row_resp = if row.paired {
            Some(ui.interact(rect, row_id, Sense::click()))
        } else {
            None
        };
        let hovered = row_resp.as_ref().map(|r| r.hovered()).unwrap_or(false)
            || ui.rect_contains_pointer(rect);
        let painter = ui.painter_at(rect);
        if hovered {
            painter.rect_filled(rect, CornerRadius::same(6), p.surface);
        }

        let ring = if hovered { p.surface } else { p.sidebar };
        theme::paint_avatar(
            &painter,
            Pos2::new(rect.left() + 16.0, rect.center().y),
            15.0,
            &row.name,
            Some(row.online),
            ring,
        );

        let text_left = rect.left() + 40.0;
        let right = rect.right() - 8.0;
        let action_w = 54.0;
        let title_max = (right - action_w - text_left - 6.0).max(30.0);
        let title_g = theme::truncating(ui, &row.name, theme::medium(12.8), p.text, title_max);
        painter.galley(Pos2::new(text_left, rect.top() + 7.0), title_g, p.text);

        // Status: a 5px dot + quiet text (no saturated pills).
        let (sub, sub_color, dot_color) = if row.paired {
            if row.online {
                ("在线 · 已配对".to_string(), p.text_secondary, p.success)
            } else if row.waiting {
                ("等待对方确认…".to_string(), p.warning, p.warning)
            } else if row.connecting {
                ("正在连接…".to_string(), p.text_muted, p.text_faint)
            } else if row.fresh {
                ("已配对 · 就在附近".to_string(), p.text_secondary, p.success)
            } else {
                ("已配对 · 离线".to_string(), p.text_muted, p.text_faint)
            }
        } else if row.waiting {
            ("等待对方确认配对".to_string(), p.warning, p.warning)
        } else if row.connecting {
            ("正在连接…".to_string(), p.text_muted, p.text_faint)
        } else if row.fresh {
            ("发现新设备".to_string(), p.accent_text, p.accent)
        } else {
            ("曾在局域网出现".to_string(), p.text_muted, p.text_faint)
        };
        painter.circle_filled(Pos2::new(text_left + 2.5, rect.top() + 31.0), 2.3, dot_color);
        let sub_g = theme::truncating(ui, &sub, theme::regular(10.3), sub_color, title_max);
        painter.galley(Pos2::new(text_left + 9.0, rect.top() + 24.5), sub_g, sub_color);

        let btn_rect = Rect::from_center_size(
            Pos2::new(rect.right() - 8.0 - action_w * 0.5, rect.center().y),
            Vec2::new(action_w, 25.0),
        );
        let mut action_clicked = false;

        if row.paired {
            if row.online {
                // Presence already shown by the Avatar dot + "在线" line.
            } else if row.waiting {
                paint_quiet_note(&painter, Pos2::new(rect.right() - 8.0, rect.center().y), "等待确认", p.warning);
            } else if row.connecting {
                paint_quiet_note(&painter, Pos2::new(rect.right() - 8.0, rect.center().y), "连接中…", p.text_muted);
            } else if let Some(addr) = row.addr {
                let pal = theme::ButtonPalette {
                    fill: Color32::TRANSPARENT,
                    hover: p.raised,
                    active: p.accent_soft,
                    fg: p.text_secondary,
                    hover_fg: p.text,
                    stroke: p.border,
                };
                let resp = theme::painted_button(
                    ui,
                    btn_rect,
                    ui.make_persistent_id(("peer-connect", &row.device_id)),
                    "连接",
                    pal,
                    11.0,
                );
                if resp.clicked() {
                    pair_clicked = Some((addr, row.device_id.clone()));
                }
                action_clicked = resp.clicked();
            } else {
                paint_quiet_note(&painter, Pos2::new(rect.right() - 8.0, rect.center().y), "离线", p.text_muted);
            }
        } else if row.waiting {
            paint_quiet_note(&painter, Pos2::new(rect.right() - 8.0, rect.center().y), "等待确认", p.warning);
        } else if row.connecting {
            paint_quiet_note(&painter, Pos2::new(rect.right() - 8.0, rect.center().y), "连接中…", p.text_muted);
        } else if let Some(addr) = row.addr {
            if row.fresh {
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
                    ui.make_persistent_id(("peer-pair", &row.device_id)),
                    "配对",
                    pal,
                    11.0,
                );
                if resp.clicked() {
                    pair_clicked = Some((addr, row.device_id.clone()));
                }
                action_clicked = resp.clicked();
            } else {
                paint_quiet_note(&painter, Pos2::new(rect.right() - 8.0, rect.center().y), "离线", p.text_muted);
            }
        }

        if row.paired {
            let pointer = ui.input(|i| i.pointer.interact_pos());
            let on_button = pointer.map(|p| btn_rect.contains(p)).unwrap_or(false);
            if !action_clicked && !on_button {
                if row_resp.as_ref().map(|r| r.clicked()).unwrap_or(false) {
                    open_conv = Some((row.device_id.clone(), row.name.clone()));
                }
            }
        }
    }

    if let Some((addr, id)) = pair_clicked {
        app.request_pair(addr, Some(&id));
    }
    if let Some((peer_id, name)) = open_conv {
        let conv_id = app.ensure_dm(&peer_id, &name);
        app.select_conversation(&conv_id);
    }
}

/// Tiny right-aligned status text (right edge at `right_center.x`).
fn paint_quiet_note(painter: &Painter, right_center: Pos2, text: &str, color: Color32) {
    let g = painter.layout_no_wrap(text.to_owned(), theme::regular(10.3), color);
    painter.galley(
        Pos2::new(
            right_center.x - g.size().x,
            right_center.y - g.size().y * 0.5,
        ),
        g,
        color,
    );
}

fn draw_manual_connect(app: &mut LanLinkApp, ui: &mut Ui) {
    let p = theme::palette();
    section_label(ui, "手动连接");
    ui.add_space(4.0);
    let mut submit = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let btn_w = 48.0;
        let edit_w = (ui.available_width() - btn_w - 6.0).max(90.0);
        let resp = ui.add_sized(
            [edit_w, 32.0],
            egui::TextEdit::singleline(&mut app.manual_addr)
                .hint_text(RichText::new("IP:端口，如 192.168.1.20").size(11.5).color(p.text_muted))
                .font(theme::regular(11.8))
                .text_color(p.text)
                .margin(Margin::symmetric(9, 7))
                .background_color(p.sunken),
        );
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            submit = true;
        }
        if theme::button(
            ui,
            RichText::new("连接").font(theme::medium(11.8)).color(p.text),
            theme::secondary_palette(),
        )
        .clicked()
        {
            submit = true;
        }
    });
    ui.add_space(3.0);
    ui.add(
        egui::Label::new(
            RichText::new("省略端口时默认使用 47821。也可填写对方左侧显示的局域网地址。")
                .size(10.0)
                .color(p.text_muted),
        )
        .wrap()
        .selectable(false),
    );
    if submit {
        app.submit_manual_connect();
    }
}

fn draw_sidebar_footer(app: &mut LanLinkApp, ui: &mut Ui, ctx: &Context) {
    let p = theme::palette();
    theme::divider(ui);
    ui.add_space(8.0);
    let mode = app.store.settings.appearance;
    let icon = appearance_icon(mode);
    let toggle_a11y = format!("切换明暗模式（当前：{}）", appearance_label(mode));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let total = ui.available_width();
        let toggle_w = 34.0;
        let settings_w = (total - toggle_w - 6.0).max(60.0);
        let (sr, _) = ui.allocate_exact_size(Vec2::new(settings_w, 34.0), Sense::hover());
        let sresp = theme::painted_button_ex(
            ui,
            sr,
            ui.make_persistent_id("sidebar-settings"),
            "设置",
            Some(Icon::Gear),
            theme::ghost_palette(),
            12.8,
            true,
        );
        if sresp.clicked() {
            app.open_settings();
        }
        let (tr, _) = ui.allocate_exact_size(Vec2::new(toggle_w, 34.0), Sense::hover());
        let toggle_pal = theme::ButtonPalette {
            fill: p.raised,
            hover: p.surface,
            active: p.accent_soft,
            fg: p.text_secondary,
            hover_fg: p.text,
            stroke: p.border_soft,
        };
        let tresp = theme::icon_button(
            ui,
            tr,
            ui.make_persistent_id("sidebar-appearance-toggle"),
            icon,
            &toggle_a11y,
            toggle_pal,
            16.0,
        );
        let tresp = tresp.on_hover_text(format!("明暗模式：{}（点击循环切换）", appearance_label(mode)));
        if tresp.clicked() {
            app.cycle_appearance(ctx);
        }
    });
}

// ===========================================================================
// Chat view
// ===========================================================================

/// Two consecutive messages belong to the same visual group when they have the
/// same sender, are less than three minutes apart and fall on the same day.
fn same_group(a: &ChatMessage, b: &ChatMessage) -> bool {
    a.sender == b.sender
        && b.timestamp_ms >= a.timestamp_ms
        && b.timestamp_ms - a.timestamp_ms < 180_000
        && util::local_date_key(a.timestamp_ms) == util::local_date_key(b.timestamp_ms)
}

fn draw_chat(app: &mut LanLinkApp, ui: &mut Ui, ctx: &Context) {
    let p = theme::palette();
    let Some(conv_id) = app.selected_conv.clone() else {
        draw_welcome(app, ui, ctx);
        return;
    };
    let Some(conv) = app.store.conversation(&conv_id).cloned() else {
        draw_welcome(app, ui, ctx);
        return;
    };

    egui::Panel::top("chat-header")
        .exact_size(68.0)
        .resizable(false)
        .frame(
            Frame::new()
                .fill(p.bg)
                .inner_margin(Margin { left: 22, right: 18, top: 10, bottom: 6 }),
        )
        .show(ui, |ui| {
            draw_chat_header(app, ui, &conv);
        });

    egui::Panel::bottom("chat-composer")
        .resizable(false)
        .frame(
            Frame::new()
                .fill(p.bg)
                .inner_margin(Margin { left: 22, right: 22, top: 6, bottom: 14 }),
        )
        .show(ui, |ui| {
            draw_composer(app, ui, &conv);
        });

    let msgs: Vec<ChatMessage> = app
        .store
        .messages_for(&conv_id)
        .into_iter()
        .cloned()
        .collect();

    egui::CentralPanel::default()
        .frame(
            Frame::new()
                .fill(p.bg)
                .inner_margin(Margin { left: 22, right: 22, top: 0, bottom: 0 }),
        )
        .show(ui, |ui| {
            if msgs.is_empty() {
                draw_empty_conversation(app, ui, &conv);
                return;
            }
            let jump = app.scroll_to_bottom;
            app.scroll_to_bottom = false;
            egui::ScrollArea::vertical()
                .id_salt(("chat-scroll", conv_id.clone()))
                .auto_shrink([false, false])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    let mut prev: Option<&ChatMessage> = None;
                    for (mi, m) in msgs.iter().enumerate() {
                        let day = util::local_date_key(m.timestamp_ms);
                        let new_day = prev
                            .map(|p| util::local_date_key(p.timestamp_ms) != day)
                            .unwrap_or(true);
                        if new_day {
                            crate::transfer_ui::draw_date_separator(ui, &util::date_label(m.timestamp_ms));
                        }
                        // Meta (time + delivery state) is shown once at the end
                        // of a same-sender group; pending/failed own messages
                        // always show their state so 发送中… / 发送失败 stay visible.
                        let show_meta = match msgs.get(mi + 1) {
                            Some(next) => {
                                !same_group(m, next)
                                    || (m.sender == app.self_id
                                        && m.state != DeliveryState::Delivered)
                            }
                            None => true,
                        };
                        crate::transfer_ui::draw_message(app, ui, &conv, m, prev, show_meta);
                        prev = Some(m);
                    }
                    ui.add_space(4.0);
                    if jump {
                        ui.scroll_to_cursor(Some(Align::BOTTOM));
                    }
                });
        });
}

fn draw_chat_header(app: &mut LanLinkApp, ui: &mut Ui, conv: &Conversation) {
    let p = theme::palette();
    let self_id = app.self_id.clone();
    let is_group = conv.kind == ConversationKind::Group;
    let other_ids: Vec<String> = conv.other_members(&self_id).map(|s| s.to_string()).collect();
    let online_count = other_ids.iter().filter(|id| app.is_online(id)).count();
    let online = if is_group {
        online_count > 0
    } else {
        other_ids
            .first()
            .map(|id| app.is_online(id))
            .unwrap_or(false)
    };
    let peer_id = other_ids.first().cloned().unwrap_or_default();
    let paired = if is_group {
        false
    } else {
        app.store.peer(&peer_id).is_some()
    };
    let title = if is_group {
        if conv.title.trim().is_empty() {
            "未命名群聊".to_string()
        } else {
            conv.title.clone()
        }
    } else if conv.title.trim().is_empty() {
        app.peer_name(&peer_id)
    } else {
        conv.title.clone()
    };
    let status_text = if is_group {
        if other_ids.is_empty() {
            "群聊 · 暂无其他成员".to_string()
        } else {
            format!(
                "群聊 · {} 位成员 · {} 人在线",
                other_ids.len() + 1,
                online_count
            )
        }
    } else {
        let fp = format_fingerprint(&peer_id);
        if !paired {
            format!("已解除配对 · 设备 {fp}")
        } else if online {
            format!("在线 · 设备 {fp}")
        } else {
            format!("离线 · 设备 {fp}")
        }
    };
    let status_dot = if !is_group && !paired {
        p.text_faint
    } else if online {
        p.success
    } else {
        p.text_faint
    };
    let status_color = if online { p.text_secondary } else { p.text_muted };

    let mut do_unpair = false;
    let mut do_remote = false;
    let mut do_return_remote = false;
    let remote_pending = app.is_remote_requesting_for(&peer_id);
    let controlling_this = app.controlling_peer_id().as_deref() == Some(peer_id.as_str());

    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        // Rightmost first in a right-to-left layout.
        if !is_group && paired {
            if controlling_this {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(96.0, 32.0), Sense::hover());
                let resp = theme::painted_button_icon(
                    ui,
                    rect,
                    ui.make_persistent_id("chat-return-remote"),
                    "返回远控",
                    Icon::Monitor,
                    theme::primary_palette(),
                    12.3,
                );
                if resp.clicked() {
                    do_return_remote = true;
                }
            } else if remote_pending {
                if theme::button(
                    ui,
                    RichText::new("取消申请")
                        .font(theme::medium(12.0))
                        .color(p.text),
                    theme::secondary_palette(),
                )
                .clicked()
                {
                    do_remote = true;
                }
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new("等待对方同意…")
                            .size(11.0)
                            .color(p.warning),
                    )
                    .selectable(false),
                );
            } else {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(94.0, 32.0), Sense::hover());
                let pal = if online {
                    theme::ghost_palette()
                } else {
                    theme::ButtonPalette {
                        fill: Color32::TRANSPARENT,
                        hover: Color32::TRANSPARENT,
                        active: Color32::TRANSPARENT,
                        fg: p.text_faint,
                        hover_fg: p.text_faint,
                        stroke: Color32::TRANSPARENT,
                    }
                };
                let resp = theme::painted_button_ex(
                    ui,
                    rect,
                    ui.make_persistent_id("chat-remote-control"),
                    "远程控制",
                    Some(Icon::Monitor),
                    pal,
                    12.3,
                    online,
                );
                let resp = if online {
                    resp.on_hover_text("请求查看或控制对方的屏幕（对方需逐次授权）")
                } else {
                    resp.on_hover_text("对方离线，无法发起远程控制")
                };
                if resp.clicked() {
                    do_remote = true;
                }
            }
            ui.add_space(2.0);
            if theme::button(
                ui,
                RichText::new("解除配对")
                    .font(theme::medium(11.5))
                    .color(p.text_muted),
                theme::ghost_palette(),
            )
            .clicked()
            {
                do_unpair = true;
            }
        }

        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
            theme::paint_avatar(
                ui.painter(),
                rect.center(),
                18.0,
                &title,
                if is_group { None } else { Some(online) },
                p.bg,
            );
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add(
                    egui::Label::new(
                        RichText::new(&title)
                            .font(theme::medium(17.0))
                            .color(p.text),
                    )
                    .truncate()
                    .selectable(false),
                );
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 2.6, status_dot);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&status_text)
                                .size(10.6)
                                .color(status_color),
                        )
                        .truncate()
                        .selectable(false),
                    );
                });
            });
        });
    });

    ui.add_space(6.0);
    theme::divider(ui);

    if do_unpair {
        app.ask_unpair(&peer_id);
    }
    if do_remote {
        app.toggle_remote_request(&peer_id);
    }
    if do_return_remote {
        app.view = MainView::Remote;
    }
}

fn draw_composer(app: &mut LanLinkApp, ui: &mut Ui, conv: &Conversation) {
    let _ = conv;
    let p = theme::palette();
    let draft_nonempty = !app.chat_input.trim().is_empty();
    let mut send_now = false;
    let mut pick_files = false;

    // Enter sends, Shift+Enter inserts a newline. TextEdit's return_key is set
    // to Shift+Enter only; plain Enter events are removed before the widget
    // sees them. While an IME is composing, Enter stays untouched so candidate
    // confirmation is never swallowed.
    let ime_busy = ui.input(|i| {
        i.events.iter().any(|e| match e {
            egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => !text.is_empty(),
            egui::Event::Ime(egui::ImeEvent::Commit(_)) => true,
            _ => false,
        })
    });
    let mut enter_send = false;
    if !ime_busy {
        enter_send = ui.input_mut(|i| {
            let before = i.events.len();
            i.events.retain(|ev| {
                !matches!(
                    ev,
                    egui::Event::Key {
                        key: egui::Key::Enter,
                        pressed: true,
                        modifiers,
                        ..
                    } if !modifiers.shift && !modifiers.ctrl && !modifiers.alt && !modifiers.mac_cmd
                )
            });
            i.events.len() != before
        });
    }

    let frame_resp = Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(11)
        .inner_margin(Margin { left: 12, right: 8, top: 8, bottom: 7 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            let edit_w = ui.available_width();
            let edit = egui::TextEdit::multiline(&mut app.chat_input)
                .id(Id::new("lanlink-chat-input"))
                .desired_rows(1)
                .desired_width(edit_w)
                .frame(Frame::NONE)
                .font(theme::regular(14.0))
                .text_color(p.text)
                .hint_text(RichText::new("输入消息…").size(13.5).color(p.text_muted))
                .margin(Margin::symmetric(3, 4))
                .lock_focus(false)
                .return_key(egui::KeyboardShortcut::new(
                    egui::Modifiers::SHIFT,
                    egui::Key::Enter,
                ));
            let resp = ui.add(edit);
            if app.chat_input_focus {
                resp.request_focus();
                app.chat_input_focus = false;
            }
            let focused = resp.has_focus();
            if enter_send {
                send_now = true;
            }

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                // Left: quiet paperclip action (kept name: 发送文件).
                let (fr, _) = ui.allocate_exact_size(Vec2::new(92.0, 30.0), Sense::hover());
                let fpal = theme::ButtonPalette {
                    fill: Color32::TRANSPARENT,
                    hover: p.surface,
                    active: p.accent_soft,
                    fg: p.text_secondary,
                    hover_fg: p.text,
                    stroke: Color32::TRANSPARENT,
                };
                let fresp = theme::painted_button_icon(
                    ui,
                    fr,
                    ui.make_persistent_id("composer-send-file"),
                    "发送文件",
                    Icon::Paperclip,
                    fpal,
                    12.0,
                );
                if fresp.clicked() {
                    pick_files = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (sr, _) = ui.allocate_exact_size(Vec2::new(78.0, 30.0), Sense::hover());
                    let sresp = theme::painted_button_ex(
                        ui,
                        sr,
                        ui.make_persistent_id("composer-send"),
                        "发送",
                        Some(Icon::Send),
                        theme::primary_palette(),
                        12.8,
                        draft_nonempty,
                    );
                    if sresp.clicked() && draft_nonempty {
                        send_now = true;
                    }
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("Enter 发送 · Shift+Enter 换行")
                                .size(10.2)
                                .color(p.text_muted),
                        )
                        .truncate()
                        .selectable(false),
                    );
                });
            });
            focused
        });
    if frame_resp.inner {
        ui.painter().rect_stroke(
            frame_resp.response.rect,
            CornerRadius::same(11),
            Stroke::new(1.0, p.accent),
            StrokeKind::Inside,
        );
    }

    if send_now {
        app.send_chat_input();
        app.chat_input_focus = true;
    }
    if pick_files {
        crate::transfer::pick_and_send_files(app, ui.ctx().clone());
    }
}

// ---------------------------------------------------------------------------
// Welcome / empty states (editorial typography, no cards, no glow)
// ---------------------------------------------------------------------------

fn draw_welcome(app: &mut LanLinkApp, ui: &mut Ui, _ctx: &Context) {
    let p = theme::palette();
    let full = ui.available_rect_before_wrap();
    if full.width() < 120.0 || full.height() < 120.0 {
        return;
    }
    let painter = ui.painter_at(full);
    let col_w = (full.width() - 96.0).clamp(360.0, 500.0);
    let x = full.center().x - col_w * 0.5;
    let mut y = (full.top() + (full.height() - 348.0) * 0.42).max(full.top() + 24.0);

    // Eyebrow.
    let g = painter.layout_no_wrap("开始使用".to_owned(), theme::medium(10.8), p.text_muted);
    painter.galley(Pos2::new(x, y), g, p.text_muted);
    y += 22.0;

    // Serif hero.
    let g = painter.layout_no_wrap("把对话，留在局域网里。".to_owned(), theme::serif(31.0), p.text);
    let h = g.size().y;
    painter.galley(Pos2::new(x, y), g, p.text);
    y += h + 12.0;

    // Subtitle.
    let g = theme::wrapping(
        ui,
        "消息、文件与远程协助，只在你的设备之间直连传输；不经过云端，也不需要账号。",
        theme::regular(13.2),
        p.text_secondary,
        col_w,
    );
    let h = g.size().y;
    painter.galley(Pos2::new(x, y), g, p.text_secondary);
    y += h + 20.0;

    // Hairline.
    painter.rect_filled(
        Rect::from_min_size(Pos2::new(x, y), Vec2::new(col_w, 1.0)),
        0.0,
        p.border_soft,
    );
    y += 18.0;

    let steps: [(&str, &str, &str); 3] = [
        (
            "01",
            "连接同一个网络",
            "让两台电脑连接同一个 Wi-Fi，或同一部手机的热点。",
        ),
        (
            "02",
            "允许 LanLink 访问",
            "首次启动时，在防火墙弹窗中允许它访问「专用网络」。",
        ),
        (
            "03",
            "配对设备",
            "在左侧「发现设备」点击「配对」；找不到时，在下方输入对方地址手动连接。",
        ),
    ];
    for (num, title, desc) in steps {
        let ng = painter.layout_no_wrap(num.to_owned(), theme::mono(10.2), p.accent_text);
        painter.galley(Pos2::new(x, y + 2.0), ng, p.accent_text);
        let tg = painter.layout_no_wrap(title.to_owned(), theme::medium(13.2), p.text);
        painter.galley(Pos2::new(x + 34.0, y), tg, p.text);
        y += 21.0;
        let dg = theme::wrapping(ui, desc, theme::regular(11.8), p.text_muted, col_w - 34.0);
        let dh = dg.size().y;
        painter.galley(Pos2::new(x + 34.0, y), dg, p.text_muted);
        y += dh + 13.0;
    }

    y += 4.0;
    let g = painter.layout_no_wrap(
        "配对完成后，会话会自动出现在左侧。".to_owned(),
        theme::regular(11.0),
        p.text_muted,
    );
    painter.galley(Pos2::new(x, y), g, p.text_muted);

    let pending = app.waiting_pair.len()
        + app
            .connecting
            .keys()
            .filter(|id| !app.waiting_pair.contains_key(*id))
            .count()
        + if app.manual_connecting.is_some() { 1 } else { 0 };
    if pending > 0 {
        y += 22.0;
        let g = painter.layout_no_wrap(
            "已发送配对请求，正在等待对方确认…".to_owned(),
            theme::medium(11.0),
            p.warning,
        );
        painter.galley(Pos2::new(x, y), g, p.warning);
    }
}

fn draw_empty_conversation(app: &mut LanLinkApp, ui: &mut Ui, conv: &Conversation) {
    let p = theme::palette();
    let self_id = app.self_id.clone();
    let is_group = conv.kind == ConversationKind::Group;
    let title = if is_group {
        if conv.title.trim().is_empty() {
            "群聊".to_string()
        } else {
            conv.title.clone()
        }
    } else {
        let peer = conv.other_members(&self_id).next().unwrap_or("").to_string();
        if conv.title.trim().is_empty() {
            app.peer_name(&peer)
        } else {
            conv.title.clone()
        }
    };
    let online = if is_group {
        None
    } else {
        let peer = conv.other_members(&self_id).next().unwrap_or("").to_string();
        Some(app.is_online(&peer))
    };

    let full = ui.available_rect_before_wrap();
    if full.width() < 120.0 || full.height() < 100.0 {
        return;
    }
    let painter = ui.painter_at(full);
    let col_w = (full.width() - 96.0).clamp(300.0, 430.0);
    let x = full.center().x - col_w * 0.5;
    let mut y = (full.top() + (full.height() - 190.0) * 0.34).max(full.top() + 20.0);

    theme::paint_avatar(&painter, Pos2::new(x + 18.0, y + 18.0), 18.0, &title, online, p.bg);
    y += 50.0;

    let heading = if is_group {
        format!("在「{title}」里说点什么吧")
    } else {
        format!("和「{title}」说点什么吧")
    };
    let g = theme::wrapping(ui, &heading, theme::serif(24.0), p.text, col_w);
    let h = g.size().y;
    painter.galley(Pos2::new(x, y), g, p.text);
    y += h + 10.0;

    let sub = if is_group {
        "群聊消息会发送给所有在线成员。消息端到端加密，只在设备之间传输。"
    } else {
        "消息经端到端加密，只在本机与对方之间传输。"
    };
    let g = theme::wrapping(ui, sub, theme::regular(12.5), p.text_secondary, col_w);
    let h = g.size().y;
    painter.galley(Pos2::new(x, y), g, p.text_secondary);
    y += h + 16.0;

    let g = painter.layout_no_wrap(
        "Enter 发送 · Shift+Enter 换行 · 也可以发送文件".to_owned(),
        theme::regular(10.8),
        p.text_muted,
    );
    painter.galley(Pos2::new(x, y), g, p.text_muted);
}

// ===========================================================================
// Modals
// ===========================================================================

fn modal_frame() -> Frame {
    let p = theme::palette();
    Frame::new()
        .fill(p.raised)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(12)
        .inner_margin(Margin::same(22))
        .shadow(egui::epaint::Shadow {
            offset: [0, 10],
            blur: 28,
            spread: 0,
            color: p.shadow,
        })
}

pub(crate) fn modal_show<R>(
    ctx: &Context,
    id: &str,
    width: f32,
    add: impl FnOnce(&mut Ui) -> R,
) -> egui::ModalResponse<R> {
    let p = theme::palette();
    egui::Modal::new(Id::new(id))
        .frame(modal_frame())
        .backdrop_color(p.scrim)
        .show(ctx, |ui| {
            ui.set_width(width);
            add(ui)
        })
}

pub(crate) fn modal_title(ui: &mut Ui, title: &str, subtitle: Option<&str>) {
    let p = theme::palette();
    ui.add(
        egui::Label::new(
            RichText::new(title)
                .font(theme::serif(21.0))
                .color(p.text),
        )
        .selectable(false),
    );
    if let Some(sub) = subtitle {
        ui.add_space(3.0);
        ui.add(
            egui::Label::new(RichText::new(sub).size(12.0).color(p.text_secondary))
                .wrap()
                .selectable(false),
        );
    }
}

/// Right-aligned modal action row. Always `Align::Min` on the cross axis: a
/// `right_to_left(Align::Center)` child of a top-down auto-sized layout claims
/// all remaining height and grows the modal every frame (see layout_tests in
/// remote_ui.rs).
pub(crate) fn modal_actions(
    ui: &mut Ui,
    cancel_label: &str,
    confirm_label: &str,
    danger: bool,
) -> (bool, bool) {
    let p = theme::palette();
    let mut cancel = false;
    let mut confirm = false;
    ui.add_space(6.0);
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        let confirm_text = if danger {
            RichText::new(confirm_label).font(theme::medium(13.0)).color(p.danger)
        } else {
            RichText::new(confirm_label)
                .font(theme::medium(13.0))
                .color(p.on_accent)
        };
        let pal = if danger {
            theme::danger_palette()
        } else {
            theme::primary_palette()
        };
        if theme::button(ui, confirm_text, pal).clicked() {
            confirm = true;
        }
        ui.add_space(2.0);
        if theme::button(
            ui,
            RichText::new(cancel_label)
                .font(theme::medium(13.0))
                .color(p.text_secondary),
            theme::ghost_palette(),
        )
        .clicked()
        {
            cancel = true;
        }
    });
    (cancel, confirm)
}

fn draw_modals(app: &mut LanLinkApp, ctx: &Context) {
    // Priority: pairing request > remote request > unpair confirmation > new
    // group > settings. Only one modal is shown at a time so the modal layer
    // never fights with itself.
    if !app.pairing_queue.is_empty() {
        show_pairing_modal(app, ctx);
        return;
    }
    if app.localsend.incoming.is_some() {
        show_localsend_incoming_modal(app, ctx);
        return;
    }
    if app.has_incoming_remote_request() {
        crate::remote_ui::show_remote_request_modal(app, ctx);
        return;
    }
    if app.unpair_confirm.is_some() {
        show_unpair_modal(app, ctx);
        return;
    }
    if app.new_group.is_some() {
        show_new_group_modal(app, ctx);
        return;
    }
    if app.settings_open {
        show_settings_modal(app, ctx);
    }
}

/// Incoming LocalSend file offer. This is deliberately a modal: the request
/// comes from an unpaired LAN device and nothing is saved before the local
/// user explicitly accepts it. Closing the dialog is treated as a decline.
fn show_localsend_incoming_modal(app: &mut LanLinkApp, ctx: &Context) {
    let Some(incoming) = app.localsend.incoming.clone() else {
        return;
    };
    let p = theme::palette();
    let sender = if incoming.sender.alias.trim().is_empty() {
        "未知 LocalSend 设备".to_string()
    } else {
        incoming.sender.alias.trim().to_string()
    };
    let model = incoming
        .sender
        .device_model
        .as_deref()
        .map(str::trim)
        .filter(|model| !model.is_empty());
    let kind = lanlink_core::localsend::device_type_label(&incoming.sender);
    let kind_line = match model {
        Some(model) => format!("LocalSend · {kind} · {model}"),
        None => format!("LocalSend · {kind}"),
    };
    let total: u64 = incoming.files.iter().map(|file| file.size).sum();
    let file_count = incoming.files.len();
    let download_dir = app.store.download_dir();
    let mut accept = false;
    let mut decline = false;

    let resp = modal_show(ctx, "modal-localsend-incoming", 470.0, |ui| {
        ui.horizontal(|ui| {
            modal_title(ui, "LocalSend 文件请求", None);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                theme::chip(ui, "未配对设备", p.warning, p.warning_soft);
            });
        });
        ui.add_space(8.0);
        theme::divider(ui);
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
            theme::paint_avatar(ui.painter(), rect.center(), 20.0, &sender, None, p.raised);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add(
                    egui::Label::new(
                        RichText::new(&sender)
                            .font(theme::medium(15.5))
                            .color(p.text),
                    )
                    .truncate()
                    .selectable(false),
                );
                ui.add(
                    egui::Label::new(RichText::new(&kind_line).size(10.8).color(p.text_muted))
                        .selectable(false),
                );
            });
        });
        ui.add_space(10.0);
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "「{sender}」想通过同一局域网发送 {file_count} 个文件（{}）。\n接受后，文件会保存到本机下载目录；本机不会因此成为已配对设备，也无法访问聊天或远程控制。",
                    lanlink_core::format_bytes(total)
                ))
                .size(12.3)
                .color(p.text_secondary),
            )
            .wrap()
            .selectable(false),
        );
        ui.add_space(10.0);
        Frame::new()
            .fill(p.sunken)
            .corner_radius(7)
            .inner_margin(Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                for (idx, file) in incoming.files.iter().take(6).enumerate() {
                    if idx > 0 {
                        ui.add_space(4.0);
                    }
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(RichText::new(&file.name).size(11.5).color(p.text))
                                .truncate()
                                .selectable(false),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(lanlink_core::format_bytes(file.size))
                                        .font(theme::mono(10.5))
                                        .color(p.text_muted),
                                )
                                .selectable(false),
                            );
                        });
                    });
                }
                if incoming.files.len() > 6 {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "还有 {} 个文件未显示…",
                                incoming.files.len() - 6
                            ))
                            .size(10.5)
                            .color(p.text_muted),
                        )
                        .selectable(false),
                    );
                }
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("保存到：{}", download_dir.display()))
                            .size(10.2)
                            .color(p.text_muted),
                    )
                    .truncate()
                    .selectable(false),
                );
            });
        ui.add_space(6.0);
        ui.add(
            egui::Label::new(
                RichText::new("设备身份只由自签 HTTPS 证书指纹确认；这是未配对设备发起的请求。")
                    .size(10.3)
                    .color(p.text_muted),
            )
            .wrap()
            .selectable(false),
        );
        let (cancel, confirm) = modal_actions(ui, "拒绝", "接收文件", false);
        decline = cancel;
        accept = confirm;
    });

    if accept {
        crate::localsend_ui::respond_incoming(app, true);
    } else if decline || resp.should_close() {
        crate::localsend_ui::respond_incoming(app, false);
    }
}

fn show_pairing_modal(app: &mut LanLinkApp, ctx: &Context) {
    let Some(req) = app.pairing_queue.front() else {
        return;
    };
    let conn_id = req.conn_id;
    let device_id = req.device_id.clone();
    let name = if req.name.trim().is_empty() {
        "未知设备".to_string()
    } else {
        req.name.clone()
    };
    let fingerprint = req.fingerprint.clone();
    let queued = app.pairing_queue.len();
    let p = theme::palette();

    let mut accept = false;
    let mut reject = false;
    let _ = modal_show(ctx, "modal-pairing", 420.0, |ui| {
        ui.horizontal(|ui| {
            modal_title(ui, "配对请求", None);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                theme::chip(ui, "新设备", p.warning, p.warning_soft);
            });
        });
        ui.add_space(8.0);
        theme::divider(ui);
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
            theme::paint_avatar(ui.painter(), rect.center(), 20.0, &name, None, p.raised);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add(
                    egui::Label::new(
                        RichText::new(&name)
                            .font(theme::medium(15.5))
                            .color(p.text),
                    )
                    .truncate()
                    .selectable(false),
                );
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("设备 {}", util::short_id(&device_id)))
                            .font(theme::mono(10.8))
                            .color(p.text_muted),
                    )
                    .selectable(false),
                );
            });
        });
        ui.add_space(10.0);
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "「{name}」想要与这台设备配对。配对后，双方可以互发消息与文件，并在每次授权后发起远程控制。"
                ))
                .size(12.5)
                .color(p.text_secondary),
            )
            .wrap()
            .selectable(false),
        );
        ui.add_space(10.0);
        Frame::new()
            .fill(p.sunken)
            .corner_radius(7)
            .inner_margin(Margin::symmetric(12, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new("设备指纹 · 请与对方屏幕上显示的指纹核对一致")
                            .size(10.5)
                            .color(p.text_muted),
                    )
                    .wrap()
                    .selectable(false),
                );
                ui.add_space(3.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(&fingerprint)
                            .font(theme::mono(16.0))
                            .color(p.text),
                    )
                    .selectable(true),
                );
            });
        ui.add_space(10.0);
        if queued > 1 {
            ui.add(
                egui::Label::new(
                    RichText::new(format!("还有 {} 个配对请求在排队等待处理。", queued - 1))
                        .size(11.0)
                        .color(p.warning),
                )
                .selectable(false),
            );
            ui.add_space(4.0);
        }
        let (c, ok) = modal_actions(ui, "拒绝", "接受并配对", false);
        reject = c;
        accept = ok;
    });

    if accept {
        app.accept_pairing(conn_id);
    } else if reject {
        app.reject_pairing(conn_id);
    }
}

fn show_unpair_modal(app: &mut LanLinkApp, ctx: &Context) {
    let Some((device_id, name)) = app.unpair_confirm.take() else {
        return;
    };
    let p = theme::palette();
    let mut confirm = false;
    let mut cancel = false;
    let resp = modal_show(ctx, "modal-unpair", 410.0, |ui| {
        modal_title(ui, "解除配对", None);
        ui.add_space(8.0);
        theme::divider(ui);
        ui.add_space(12.0);
        ui.add(
            egui::Label::new(
                RichText::new(format!(
                    "确定要解除与「{name}」的配对吗？\n解除后，双方将无法继续互发消息或文件，之前的聊天记录会保留在本机。"
                ))
                .size(12.8)
                .color(p.text_secondary),
            )
            .wrap()
            .selectable(false),
        );
        ui.add_space(10.0);
        ui.add(
            egui::Label::new(
                RichText::new(format!("{}  ·  {}", name, format_fingerprint(&device_id)))
                    .font(theme::mono(11.2))
                    .color(p.text_muted),
            )
            .wrap()
            .selectable(false),
        );
        ui.add_space(6.0);
        let (c, ok) = modal_actions(ui, "取消", "解除配对", true);
        cancel = c;
        confirm = ok;
    });
    if confirm {
        app.unpair_confirm = Some((device_id, name));
        app.confirm_unpair();
    } else if cancel || resp.should_close() {
        // cancelled
    } else {
        app.unpair_confirm = Some((device_id, name));
    }
}

fn show_new_group_modal(app: &mut LanLinkApp, ctx: &Context) {
    let Some(mut draft) = app.new_group.take() else {
        return;
    };
    let peers = app.store.peers.clone();
    let peer_online: Vec<bool> = peers
        .iter()
        .map(|peer| app.is_online(&peer.device_id))
        .collect();
    let p = theme::palette();
    let mut create = false;
    let mut cancel = false;

    let resp = modal_show(ctx, "modal-new-group", 440.0, |ui| {
        modal_title(
            ui,
            "新建群聊",
            Some("给群聊起个名字，并选择要邀请的已配对设备。"),
        );
        ui.add_space(8.0);
        theme::divider(ui);
        ui.add_space(12.0);
        ui.add(
            egui::Label::new(RichText::new("群聊名称").size(10.8).color(p.text_muted))
                .selectable(false),
        );
        ui.add_space(3.0);
        ui.add(
            egui::TextEdit::singleline(&mut draft.name)
                .id(Id::new("new-group-name"))
                .hint_text(RichText::new("例如：书房与客厅").size(13.0).color(p.text_muted))
                .font(theme::regular(13.5))
                .text_color(p.text)
                .char_limit(32)
                .desired_width(f32::INFINITY)
                .margin(Margin::symmetric(9, 8))
                .background_color(p.sunken),
        );
        ui.add_space(12.0);
        ui.add(
            egui::Label::new(RichText::new("选择成员").size(10.8).color(p.text_muted))
                .selectable(false),
        );
        ui.add_space(3.0);
        if peers.is_empty() {
            empty_hint(
                ui,
                "还没有已配对的设备",
                "请先在左侧完成配对，再回来创建群聊。",
            );
        } else {
            for (idx, peer) in peers.iter().enumerate() {
                let online = peer_online.get(idx).copied().unwrap_or(false);
                let checked = draft.selected.contains(&peer.device_id);
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::hover());
                let id = ui.make_persistent_id(("group-member", &peer.device_id));
                let row_resp = ui.interact(rect, id, Sense::click());
                let painter = ui.painter_at(rect);
                if checked {
                    painter.rect_filled(rect, CornerRadius::same(6), p.accent_soft);
                } else if row_resp.hovered() {
                    painter.rect_filled(rect, CornerRadius::same(6), p.surface);
                }
                // Checkbox
                let box_rect = Rect::from_center_size(
                    Pos2::new(rect.left() + 15.0, rect.center().y),
                    Vec2::splat(16.0),
                );
                if checked {
                    painter.rect_filled(box_rect, CornerRadius::same(4), p.accent);
                    theme::paint_icon(&painter, box_rect.center(), Icon::Check, p.on_accent, 12.0);
                } else {
                    painter.rect_filled(box_rect, CornerRadius::same(4), p.raised);
                    painter.rect_stroke(
                        box_rect,
                        CornerRadius::same(4),
                        Stroke::new(1.2, p.border_strong),
                        StrokeKind::Inside,
                    );
                }
                let ring = if checked { p.accent_soft } else { p.raised };
                theme::paint_avatar(
                    &painter,
                    Pos2::new(rect.left() + 44.0, rect.center().y),
                    13.0,
                    &peer.name,
                    Some(online),
                    ring,
                );
                let name_g = theme::truncating(
                    ui,
                    &peer.name,
                    theme::medium(12.8),
                    p.text,
                    (rect.width() - 160.0).max(60.0),
                );
                painter.galley(
                    Pos2::new(rect.left() + 66.0, rect.center().y - name_g.size().y * 0.5),
                    name_g,
                    p.text,
                );
                let status = if online { "在线" } else { "离线" };
                paint_quiet_note(
                    &painter,
                    Pos2::new(rect.right() - 10.0, rect.center().y),
                    status,
                    if online { p.text_secondary } else { p.text_muted },
                );
                if row_resp.clicked() {
                    if checked {
                        draft.selected.remove(&peer.device_id);
                    } else {
                        draft.selected.insert(peer.device_id.clone());
                    }
                }
            }
        }
        ui.add_space(6.0);
        let (c, ok) = modal_actions(ui, "取消", "创建群聊", false);
        cancel = c;
        create = ok;
    });

    let should_close = resp.should_close();
    if create {
        app.new_group = Some(draft);
        app.create_group_from_draft();
    } else if cancel || should_close {
        // dropped
    } else {
        app.new_group = Some(draft);
    }
}

// ---------------------------------------------------------------------------
// Settings modal (left tab rail + focused panels)
// ---------------------------------------------------------------------------

enum SettingsAction {
    Save,
    Cancel,
    PickDir,
    ResetDir,
    Unpair(String),
    RequestPermissions,
    SetAppearance(AppearanceMode),
    SetTheme(theme::ThemeId),
}

fn show_settings_modal(app: &mut LanLinkApp, ctx: &Context) {
    let p = theme::palette();
    let host_theme = ctx.system_theme();
    let mut draft = app.settings_draft.clone();
    let download_dir = app.store.download_dir();
    let peers = app.store.peers.clone();
    let peers_online: Vec<bool> = peers
        .iter()
        .map(|peer| app.is_online(&peer.device_id))
        .collect();
    let data_dir = app.store.dir.clone();
    let local_addr = app.local_addr_text();
    let perms = lanlink_platform::permission_status();
    let backend = lanlink_platform::backend_name();
    let current_theme = theme::ThemeId::from_id(&app.store.settings.theme);
    let current_appearance = app.store.settings.appearance;
    let effective_dark = theme::resolve_dark(current_appearance, host_theme);
    let mut active_tab = app.settings_tab;
    let mut action: Option<SettingsAction> = None;
    let mut copied: Option<&'static str> = None;
    let body_h = (ctx.content_rect().height() - 232.0).clamp(290.0, 470.0);

    let resp = modal_show(ctx, "modal-settings", 760.0, |ui| {
        // Header
        ui.horizontal(|ui| {
            modal_title(ui, "设置", None);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::tiny_button(ui, "×", false).clicked() {
                    action = Some(SettingsAction::Cancel);
                }
            });
        });
        ui.add_space(10.0);
        theme::divider(ui);
        ui.add_space(8.0);

        // Body: nav rail | hairline | scrollable panel
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.allocate_ui_with_layout(
                Vec2::new(140.0, body_h),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for tab in SettingsTab::ALL {
                        let selected = tab == active_tab;
                        let w = ui.available_width();
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::hover());
                        let pal = theme::ButtonPalette {
                            fill: if selected { p.accent_soft } else { Color32::TRANSPARENT },
                            hover: if selected { p.accent_soft } else { p.surface },
                            active: p.accent_soft,
                            fg: if selected { p.accent_text } else { p.text_secondary },
                            hover_fg: p.text,
                            stroke: Color32::TRANSPARENT,
                        };
                        let label = tab.label();
                        let tab_resp = theme::painted_button_ex(
                            ui,
                            rect,
                            ui.make_persistent_id(("settings-tab", label)),
                            label,
                            None,
                            pal,
                            12.5,
                            true,
                        );
                        if selected {
                            ui.painter().rect_filled(
                                Rect::from_min_size(
                                    Pos2::new(rect.left(), rect.top() + 8.0),
                                    Vec2::new(2.4, rect.height() - 16.0),
                                ),
                                CornerRadius::same(1),
                                p.accent,
                            );
                        }
                        if tab_resp.clicked() {
                            active_tab = tab;
                        }
                    }
                },
            );
            ui.add_space(8.0);
            let (line_rect, _) = ui.allocate_exact_size(Vec2::new(1.0, body_h), Sense::hover());
            ui.painter().rect_filled(line_rect, 0.0, p.border_soft);
            ui.add_space(12.0);

            egui::ScrollArea::vertical()
                .id_salt("settings-tab-scroll")
                .max_height(body_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // A ScrollArea's content Ui INHERITS the layout of its
                    // parent; the settings body is a horizontal row (nav rail
                    // | divider | scroll panel), so force a top-down column
                    // here or every section would flow horizontally.
                    ui.vertical(|ui| {
                        let content_w = (ui.available_width() - 10.0).max(200.0);
                        ui.set_width(content_w);
                        ui.add_space(2.0);
                        match active_tab {
                            SettingsTab::Appearance => settings_tab_appearance(
                                ui,
                                current_theme,
                                current_appearance,
                                host_theme,
                                effective_dark,
                                &mut action,
                            ),
                            SettingsTab::General => settings_tab_general(
                                ui,
                                &mut draft,
                                &download_dir,
                                &data_dir,
                                &mut action,
                                &mut copied,
                            ),
                            SettingsTab::Remote => settings_tab_remote(
                                ui,
                                &mut draft,
                                &perms,
                                backend,
                                &mut action,
                            ),
                            SettingsTab::Network => settings_tab_network(
                                ui,
                                &peers,
                                &peers_online,
                                &local_addr,
                                &mut action,
                                &mut copied,
                            ),
                            SettingsTab::About => settings_tab_about(ui),
                        }
                        ui.add_space(10.0);
                    });
                });
        });

        ui.add_space(8.0);
        theme::divider(ui);
        ui.add_space(4.0);
        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
            if theme::button(
                ui,
                RichText::new("保存设置")
                    .font(theme::medium(12.8))
                    .color(p.on_accent),
                theme::primary_palette(),
            )
            .clicked()
            {
                action = Some(SettingsAction::Save);
            }
            ui.add_space(2.0);
            if theme::button(
                ui,
                RichText::new("取消")
                    .font(theme::medium(12.8))
                    .color(p.text_secondary),
                theme::ghost_palette(),
            )
            .clicked()
            {
                action = Some(SettingsAction::Cancel);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let hint = if active_tab == SettingsTab::Appearance {
                    "外观与主题会立即生效并自动保存。"
                } else {
                    "名称、目录与远控画质在点击「保存设置」后生效。"
                };
                ui.add(
                    egui::Label::new(RichText::new(hint).size(10.4).color(p.text_muted))
                        .truncate()
                        .selectable(false),
                );
            });
        });
    });

    let should_close = resp.should_close();
    app.settings_tab = active_tab;
    app.settings_draft = draft;

    if let Some(text) = copied {
        app.push_toast(ToastKind::Success, text);
    }

    match action {
        Some(SettingsAction::Save) => {
            app.save_settings_draft(ctx);
        }
        Some(SettingsAction::Cancel) => {
            app.settings_open = false;
        }
        Some(SettingsAction::PickDir) => {
            app.pick_download_dir(ctx);
        }
        Some(SettingsAction::ResetDir) => {
            app.reset_download_dir();
        }
        Some(SettingsAction::Unpair(device_id)) => {
            app.settings_open = false;
            app.ask_unpair(&device_id);
        }
        Some(SettingsAction::RequestPermissions) => {
            lanlink_platform::request_permissions();
            app.push_toast(
                ToastKind::Info,
                "已向系统请求屏幕录制 / 辅助功能权限，请在系统设置中允许 LanLink。",
            );
        }
        Some(SettingsAction::SetAppearance(mode)) => {
            app.set_appearance(ctx, mode);
        }
        Some(SettingsAction::SetTheme(id)) => {
            app.set_theme_family(ctx, id.id());
        }
        None => {
            if should_close {
                app.settings_open = false;
            }
        }
    }
}

fn settings_heading(ui: &mut Ui, title: &str, desc: Option<&str>) {
    let p = theme::palette();
    ui.add(
        egui::Label::new(RichText::new(title).font(theme::serif(15.0)).color(p.text))
            .selectable(false),
    );
    if let Some(d) = desc {
        ui.add_space(2.0);
        ui.add(
            egui::Label::new(RichText::new(d).size(11.3).color(p.text_muted))
                .wrap()
                .selectable(false),
        );
    }
    ui.add_space(8.0);
}

fn settings_label(ui: &mut Ui, text: &str) {
    let p = theme::palette();
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .font(theme::medium(10.8))
                .color(p.text_muted),
        )
        .selectable(false),
    );
}

fn settings_hint(ui: &mut Ui, text: &str) {
    let p = theme::palette();
    ui.add_space(2.0);
    ui.add(
        egui::Label::new(RichText::new(text).size(10.6).color(p.text_muted))
            .wrap()
            .selectable(false),
    );
}

fn settings_tab_appearance(
    ui: &mut Ui,
    current_theme: theme::ThemeId,
    current_appearance: AppearanceMode,
    host_theme: Option<egui::Theme>,
    effective_dark: bool,
    action: &mut Option<SettingsAction>,
) {
    let p = theme::palette();
    settings_heading(
        ui,
        "明暗模式",
        Some("选择跟随系统，或固定为浅色 / 深色。切换立即生效并自动保存。"),
    );
    let gap = 8.0;
    let w = ((ui.available_width() - gap * 2.0) / 3.0).max(80.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for mode in [AppearanceMode::System, AppearanceMode::Light, AppearanceMode::Dark] {
            let selected = current_appearance == mode;
            let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 38.0), Sense::hover());
            let pal = if selected {
                theme::ButtonPalette {
                    fill: p.accent_soft,
                    hover: p.accent_soft,
                    active: p.accent_soft,
                    fg: p.accent_text,
                    hover_fg: p.accent_text,
                    stroke: p.accent,
                }
            } else {
                theme::ButtonPalette {
                    fill: p.raised,
                    hover: p.surface,
                    active: p.accent_soft,
                    fg: p.text_secondary,
                    hover_fg: p.text,
                    stroke: p.border_soft,
                }
            };
            let resp = theme::painted_button_ex(
                ui,
                rect,
                ui.make_persistent_id(("appearance-option", mode as u8)),
                appearance_label(mode),
                Some(appearance_icon(mode)),
                pal,
                12.3,
                true,
            );
            if resp.clicked() {
                *action = Some(SettingsAction::SetAppearance(mode));
            }
        }
    });
    ui.add_space(8.0);
    ui.add(
        egui::Label::new(
            RichText::new(format!(
                "系统当前外观：{}。跟随系统时，会随 Windows / macOS 的深浅色自动切换。",
                host_theme_name(host_theme)
            ))
            .size(11.0)
            .color(p.text_muted),
        )
        .wrap()
        .selectable(false),
    );

    ui.add_space(16.0);
    theme::divider(ui);
    ui.add_space(14.0);

    settings_heading(
        ui,
        "主题",
        Some("四组配色，每组都有浅色与深色两套完整调色板；只保留一个克制的强调色。"),
    );
    let gap = 8.0;
    let card_w = ((ui.available_width() - gap * 3.0) / 4.0).max(96.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for id in theme::ThemeId::ALL {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(card_w, 104.0), Sense::hover());
            let selected = id == current_theme;
            let resp = theme_card(
                ui,
                rect,
                ui.make_persistent_id(("theme-card", id.id())),
                id,
                effective_dark,
                selected,
            );
            if resp.clicked() {
                *action = Some(SettingsAction::SetTheme(id));
            }
        }
    });
    ui.add_space(10.0);
    settings_hint(
        ui,
        "点击主题卡片会立即应用到整个窗口并写入设置；未知的主题 id 会自动回退到「松烟」。",
    );
    ui.add_space(14.0);
    // A tiny preview strip of the active palette so the choice is tangible.
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 64.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(8), p.bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0, p.border_soft),
        StrokeKind::Inside,
    );
    // Fake composer field.
    let field = Rect::from_min_size(Pos2::new(rect.left() + 14.0, rect.top() + 14.0), Vec2::new(rect.width() - 28.0, 36.0));
    painter.rect_filled(field, CornerRadius::same(8), p.raised);
    painter.rect_stroke(field, CornerRadius::same(8), Stroke::new(1.0, p.border), StrokeKind::Inside);
    let hint_g = painter.layout_no_wrap("示例：这是新主题下的输入框与主按钮".to_owned(), theme::regular(11.2), p.text_muted);
    painter.galley(Pos2::new(field.left() + 11.0, field.center().y - hint_g.size().y * 0.5), hint_g, p.text_muted);
    let btn = Rect::from_center_size(Pos2::new(field.right() - 36.0, field.center().y), Vec2::new(52.0, 24.0));
    painter.rect_filled(btn, CornerRadius::same(6), p.accent);
    let bg = painter.layout_no_wrap("发送".to_owned(), theme::medium(10.5), p.on_accent);
    painter.galley(btn.center() - bg.size() * 0.5, bg, p.on_accent);
    let _ = effective_dark;
}

fn theme_card(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    family: theme::ThemeId,
    dark: bool,
    selected: bool,
) -> Response {
    let cur = theme::palette();
    let preview = theme::palette_for(family, dark);
    let resp = ui.interact(rect, id, Sense::click());
    let painter = ui.painter_at(rect);
    let hovered = resp.hovered();
    let cr = CornerRadius::same(9);
    painter.rect_filled(rect, cr, preview.bg);
    let (stroke_w, stroke_c) = if selected {
        (2.0, cur.accent)
    } else if hovered {
        (1.0, preview.border_strong)
    } else {
        (1.0, preview.border)
    };
    painter.rect_stroke(rect, cr, Stroke::new(stroke_w, stroke_c), StrokeKind::Inside);

    // Four swatches: accent, ink, surface, border-strong.
    let sw = 12.0;
    let gap = 5.0;
    let sx = rect.left() + 12.0;
    let sy = rect.top() + 12.0;
    for (i, c) in [
        preview.accent,
        preview.text,
        preview.surface,
        preview.border_strong,
    ]
    .iter()
    .enumerate()
    {
        let r = Rect::from_min_size(
            Pos2::new(sx + i as f32 * (sw + gap), sy),
            Vec2::splat(sw),
        );
        painter.rect_filled(r, CornerRadius::same(3), *c);
        if i == 2 {
            painter.rect_stroke(
                r,
                CornerRadius::same(3),
                Stroke::new(1.0, preview.border),
                StrokeKind::Inside,
            );
        }
    }

    let ng = painter.layout_no_wrap(family.label().to_owned(), theme::serif(16.0), preview.text);
    painter.galley(Pos2::new(rect.left() + 12.0, rect.top() + 34.0), ng, preview.text);
    let tg = painter.layout_no_wrap(family.tagline().to_owned(), theme::regular(10.3), preview.text_muted);
    painter.galley(Pos2::new(rect.left() + 12.0, rect.top() + 60.0), tg, preview.text_muted);
    // A short accent rule as the "sample" of the primary action.
    painter.rect_filled(
        Rect::from_min_size(Pos2::new(rect.left() + 12.0, rect.bottom() - 20.0), Vec2::new(22.0, 3.0)),
        CornerRadius::same(1),
        preview.accent,
    );

    if selected {
        let c = Pos2::new(rect.right() - 15.0, rect.top() + 15.0);
        painter.circle_filled(c, 8.0, cur.accent);
        theme::paint_icon(&painter, c, Icon::Check, cur.on_accent, 11.0);
    }

    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, family.label()));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(family.description())
}

fn settings_tab_general(
    ui: &mut Ui,
    draft: &mut crate::app::SettingsDraft,
    download_dir: &std::path::Path,
    data_dir: &std::path::Path,
    action: &mut Option<SettingsAction>,
    copied: &mut Option<&'static str>,
) {
    let p = theme::palette();
    settings_heading(ui, "设备", None);
    settings_label(ui, "设备名称");
    ui.add_space(3.0);
    ui.add(
        egui::TextEdit::singleline(&mut draft.name)
            .id(Id::new("settings-name"))
            .hint_text(RichText::new("其他设备看到的名字").size(12.8).color(p.text_muted))
            .font(theme::regular(13.5))
            .text_color(p.text)
            .char_limit(32)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(9, 8))
            .background_color(p.sunken),
    );
    settings_hint(ui, "显示在其他设备上；保存后会通过广播告知同一局域网中的设备。");

    ui.add_space(14.0);
    theme::divider(ui);
    ui.add_space(12.0);

    settings_heading(
        ui,
        "LocalSend 兼容",
        Some("实验性：允许同一 Wi-Fi 下运行 LocalSend 的手机或电脑发现这台设备并互传文件。"),
    );
    ui.checkbox(
        &mut draft.localsend_enabled,
        RichText::new("启用 LocalSend 兼容（TCP/UDP 53317）")
            .size(12.6)
            .color(p.text),
    );
    settings_hint(
        ui,
        "接收仍需每次在本机确认；LocalSend 设备不会成为已配对设备，不能聊天或远控。开关、设备名称与下载目录的变更在重启 LanLink 后生效。如果同时运行 LocalSend 桌面版，请退出其中一个（两者都会占用 53317）。",
    );

    ui.add_space(14.0);
    theme::divider(ui);
    ui.add_space(12.0);

    settings_heading(ui, "文件与存储", None);
    settings_label(ui, "下载目录");
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let path_text = download_dir.display().to_string();
        let btns_w = 128.0;
        let g = theme::truncating(
            ui,
            &path_text,
            theme::regular(11.8),
            p.text_secondary,
            (ui.available_width() - btns_w).max(60.0),
        );
        let (r, _) = ui.allocate_exact_size(Vec2::new(g.size().x.max(60.0), 26.0), Sense::hover());
        ui.painter().galley(
            Pos2::new(r.left(), r.center().y - g.size().y * 0.5),
            g,
            p.text_secondary,
        );
        if theme::tiny_button(ui, "更改…", false).clicked() {
            *action = Some(SettingsAction::PickDir);
        }
        if theme::tiny_button(ui, "恢复默认", false).clicked() {
            *action = Some(SettingsAction::ResetDir);
        }
    });
    settings_hint(ui, "收到的文件保存在这里；更改后对之后的传输立即生效。");

    ui.add_space(12.0);
    settings_label(ui, "数据目录");
    ui.add_space(3.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let path_text = data_dir.display().to_string();
        let g = theme::truncating(
            ui,
            &path_text,
            theme::mono(10.4),
            p.text_secondary,
            (ui.available_width() - 44.0).max(60.0),
        );
        let (r, _) = ui.allocate_exact_size(Vec2::new(g.size().x.max(60.0), 22.0), Sense::hover());
        ui.painter().galley(
            Pos2::new(r.left(), r.center().y - g.size().y * 0.5),
            g,
            p.text_secondary,
        );
        if theme::tiny_button(ui, "复制", false).clicked() {
            ui.ctx().copy_text(path_text);
            *copied = Some("数据目录已复制到剪贴板。");
        }
    });
    settings_hint(
        ui,
        "身份密钥、设置、设备记录与聊天记录都保存在本机数据目录中，不会上传到任何服务器。",
    );

    ui.add_space(14.0);
    theme::divider(ui);
    ui.add_space(10.0);
    settings_hint(ui, "修改设备名称、下载目录或远程画质后，请点击右下角「保存设置」。");
}

fn settings_tab_remote(
    ui: &mut Ui,
    draft: &mut crate::app::SettingsDraft,
    perms: &lanlink_platform::PermissionStatus,
    backend: &str,
    action: &mut Option<SettingsAction>,
) {
    let p = theme::palette();
    settings_heading(
        ui,
        "画面",
        Some("作为被控端时生效，下次开始远程控制时应用；帧率越高越流畅，画质越高越清晰。"),
    );
    egui::Grid::new("settings-video-grid")
        .num_columns(1)
        .spacing([12.0, 12.0])
        .show(ui, |ui| {
            ui.add(
                egui::Slider::new(&mut draft.fps, 3..=20)
                    .text("画面帧率")
                    .suffix(" 帧/秒"),
            );
            ui.end_row();
            ui.add(
                egui::Slider::new(&mut draft.quality, 30..=95)
                    .text("画面质量")
                    .suffix(" %"),
            );
            ui.end_row();
            ui.add(
                egui::Slider::new(&mut draft.max_width, 960..=2560)
                    .step_by(80.0)
                    .text("最大宽度")
                    .suffix(" px"),
            );
            ui.end_row();
        });

    ui.add_space(14.0);
    theme::divider(ui);
    ui.add_space(12.0);

    settings_heading(ui, "系统与权限", None);
    ui.add(
        egui::Label::new(
            RichText::new(format!("采集与输入后端：{backend}"))
                .size(11.5)
                .color(p.text_secondary),
        )
        .wrap()
        .selectable(false),
    );
    ui.add_space(8.0);
    let mut need_request = false;
    if let Some(elevated) = perms.elevated {
        if elevated {
            perm_line(ui, "管理员权限", true, "已以管理员身份运行：可以控制系统管理员窗口");
        } else {
            notice_box(
                ui,
                NoticeKind::Warning,
                "当前未以管理员身份运行：无法控制系统管理员窗口；右键以管理员身份运行 LanLink 可解决。",
            );
        }
        need_request = true;
    }
    if let Some(sr) = perms.screen_recording {
        perm_line(ui, "屏幕录制权限", sr, "未授权：对方将看不到画面");
        need_request = true;
    }
    if let Some(ax) = perms.accessibility {
        perm_line(ui, "辅助功能（鼠标键盘）权限", ax, "未授权：对方将无法操作本机");
        need_request = true;
    }
    if need_request {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if theme::button(
                ui,
                RichText::new("请求系统权限")
                    .font(theme::medium(12.0))
                    .color(p.text),
                theme::secondary_palette(),
            )
            .clicked()
            {
                *action = Some(SettingsAction::RequestPermissions);
            }
            ui.add(
                egui::Label::new(
                    RichText::new("授权后可能需重新启动应用")
                        .size(10.4)
                        .color(p.text_muted),
                )
                .wrap()
                .selectable(false),
            );
        });
    }
}

fn perm_line(ui: &mut Ui, label: &str, granted: bool, missing_detail: &str) {
    let p = theme::palette();
    let (dot_c, text, text_color) = if granted {
        (
            p.success,
            format!("{label} · 已授权"),
            p.text_secondary,
        )
    } else {
        (
            p.warning,
            format!("{label} · {missing_detail}"),
            p.warning,
        )
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 2.8, dot_c);
        ui.add(
            egui::Label::new(RichText::new(text).size(11.5).color(text_color))
                .wrap()
                .selectable(false),
        );
    });
}

fn settings_tab_network(
    ui: &mut Ui,
    peers: &[lanlink_core::PeerConfig],
    peers_online: &[bool],
    local_addr: &str,
    action: &mut Option<SettingsAction>,
    copied: &mut Option<&'static str>,
) {
    let p = theme::palette();
    settings_heading(
        ui,
        "本机地址",
        Some("同一 Wi-Fi 下的另一台设备可以手动输入这个地址连接。"),
    );
    ui.horizontal(|ui| {
        ui.add(
            egui::Label::new(RichText::new(local_addr).font(theme::mono(12.2)).color(p.text))
                .selectable(true),
        );
        if theme::tiny_button(ui, "复制地址", false).clicked() {
            ui.ctx().copy_text(local_addr.to_string());
            *copied = Some("局域网地址已复制到剪贴板。");
        }
    });
    ui.add_space(8.0);
    notice_box(
        ui,
        NoticeKind::Info,
        "首次使用时，请在 Windows 防火墙弹窗中允许 LanLink 访问「专用网络」。若曾误点取消：打开 Windows 安全中心 → 防火墙和网络保护 → 允许应用通过防火墙，勾选 LanLink。macOS 首次使用时会询问是否允许接受传入连接。启用 LocalSend 兼容后还会额外监听 TCP/UDP 53317。",
    );

    ui.add_space(14.0);
    theme::divider(ui);
    ui.add_space(12.0);

    settings_heading(ui, "已配对设备", None);
    if peers.is_empty() {
        empty_hint(ui, "还没有已配对的设备", "在左侧「发现设备」中配对，或手动输入对方地址。");
    } else {
        for (idx, peer) in peers.iter().enumerate() {
            let online = peers_online.get(idx).copied().unwrap_or(false);
            let (rect, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::hover());
            let painter = ui.painter_at(rect);
            theme::paint_avatar(
                &painter,
                Pos2::new(rect.left() + 16.0, rect.center().y),
                15.0,
                &peer.name,
                Some(online),
                p.raised,
            );
            let name_g = theme::truncating(
                ui,
                &peer.name,
                theme::medium(12.6),
                p.text,
                (rect.width() - 200.0).max(60.0),
            );
            painter.galley(Pos2::new(rect.left() + 40.0, rect.top() + 6.0), name_g, p.text);
            let id_g = painter.layout_no_wrap(
                format!(
                    "{}  ·  {}",
                    util::short_id(&peer.device_id),
                    if online { "在线" } else { "离线" }
                ),
                theme::mono(10.0),
                if online { p.text_secondary } else { p.text_muted },
            );
            painter.galley(Pos2::new(rect.left() + 40.0, rect.top() + 25.0), id_g, p.text_muted);
            let btn_rect = Rect::from_center_size(
                Pos2::new(rect.right() - 42.0, rect.center().y),
                Vec2::new(74.0, 26.0),
            );
            let pal = theme::ButtonPalette {
                fill: Color32::TRANSPARENT,
                hover: p.danger_soft,
                active: p.danger_soft,
                fg: p.danger,
                hover_fg: p.danger,
                stroke: Color32::TRANSPARENT,
            };
            let btn = theme::painted_button(
                ui,
                btn_rect,
                ui.make_persistent_id(("settings-unpair", &peer.device_id)),
                "解除配对",
                pal,
                11.0,
            );
            if btn.clicked() {
                *action = Some(SettingsAction::Unpair(peer.device_id.clone()));
            }
        }
    }
}

fn settings_tab_about(ui: &mut Ui) {
    let p = theme::palette();
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
        paint_logo(&ui.painter_at(rect), rect);
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(
                egui::Label::new(RichText::new("LanLink").font(theme::serif(22.0)).color(p.text))
                    .selectable(false),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(format!("版本 {}  ·  纯 Rust 桌面端（egui / wgpu）", env!("CARGO_PKG_VERSION")))
                        .size(10.8)
                        .color(p.text_muted),
                )
                .selectable(false),
            );
        });
    });
    ui.add_space(12.0);
    theme::divider(ui);
    ui.add_space(12.0);

    let lines: [(&str, &str); 3] = [
        (
            "点对点通信",
            "消息、文件与远控画面只在局域网内的两台设备之间传输，使用 Noise XX 端到端加密；没有账号，也不经过云端。",
        ),
        (
            "远程控制逐次授权",
            "每次请求都需要被控端手动选择「允许控制 / 仅查看 / 拒绝」，会话期间窗口置顶并持续显示红色横幅，可随时一键断开。",
        ),
        (
            "主题与字体",
            "四组配色（松烟 / 海盐 / 陶土 / 石墨）各含浅色与深色两套；正文 Noto Sans SC，标题 Noto Serif SC，均为 SIL Open Font License 1.1。",
        ),
    ];
    for (title, body) in lines {
        ui.add(
            egui::Label::new(RichText::new(title).font(theme::medium(12.3)).color(p.text))
                .selectable(false),
        );
        ui.add_space(2.0);
        ui.add(
            egui::Label::new(RichText::new(body).size(11.5).color(p.text_secondary))
                .wrap()
                .selectable(false),
        );
        ui.add_space(10.0);
    }
    ui.add_space(2.0);
    settings_hint(ui, "聊天记录、设备身份与设置只保存在本机数据目录；卸载前请自行备份需要保留的记录。");
}

// ===========================================================================
// Toasts — quiet surface, thin kind-coloured bar, auto-dismiss
// ===========================================================================

fn draw_toasts(app: &mut LanLinkApp, ctx: &Context) {
    if app.toasts.is_empty() {
        return;
    }
    let mut dismiss: Option<u64> = None;

    egui::Area::new(Id::new("lanlink-toasts"))
        .order(egui::Order::Tooltip)
        .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-18.0, -18.0))
        .interactable(true)
        .show(ctx, |ui| {
            ui.set_width(340.0);
            ui.with_layout(Layout::bottom_up(Align::Max), |ui| {
                ui.spacing_mut().item_spacing.y = 7.0;
                for t in app.toasts.iter().rev() {
                    let p = theme::palette();
                    let accent = match t.kind {
                        ToastKind::Success => p.success,
                        ToastKind::Info => p.accent_text,
                        ToastKind::Warn => p.warning,
                        ToastKind::Error => p.danger,
                    };
                    let max_text_w = 268.0;
                    let g = theme::wrapping(ui, &t.text, theme::regular(12.4), p.text, max_text_w);
                    let h = (g.size().y + 22.0).max(44.0);
                    let w = 336.0;
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
                    let painter = ui.painter_at(rect);
                    let radius = CornerRadius::same(9);
                    painter.rect_filled(rect, radius, p.toast_bg);
                    painter.rect_stroke(
                        rect,
                        radius,
                        Stroke::new(1.0, p.toast_border),
                        StrokeKind::Inside,
                    );
                    // Thin kind-coloured bar at the left edge.
                    painter.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(rect.left() + 1.0, rect.top() + 9.0),
                            Vec2::new(2.5, (h - 18.0).max(4.0)),
                        ),
                        CornerRadius::same(1),
                        accent,
                    );
                    // Small dot + message.
                    painter.circle_filled(Pos2::new(rect.left() + 20.0, rect.top() + 21.0), 3.0, accent);
                    painter.galley(Pos2::new(rect.left() + 32.0, rect.top() + 11.0), g, p.text);

                    let close_rect = Rect::from_center_size(
                        Pos2::new(rect.right() - 16.0, rect.top() + 19.0),
                        Vec2::splat(22.0),
                    );
                    let close_id = ui.make_persistent_id(("toast-close", t.id));
                    let close_resp = ui.interact(close_rect, close_id, Sense::click());
                    if close_resp.hovered() {
                        painter.rect_filled(close_rect, CornerRadius::same(5), p.surface);
                    }
                    let close_fg = if close_resp.hovered() { p.text } else { p.text_muted };
                    theme::paint_icon(&painter, close_rect.center(), Icon::Close, close_fg, 11.0);
                    close_resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, true, "关闭提示")
                    });
                    if close_resp.clicked() {
                        dismiss = Some(t.id);
                    }
                }
            });
        });

    if let Some(id) = dismiss {
        app.dismiss_toast(id);
    }
}
