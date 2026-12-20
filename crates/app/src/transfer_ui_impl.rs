//! File-transfer card inside the chat: progress, status and "打开位置".
//!
//! Cards follow the same visual grammar as text bubbles: own cards use the
//! theme accent fill, peer cards use the low-contrast neutral bubble surface.
//! The file-type tile uses the family accent tint — no rainbow badge palette.

use crate::app::LanLinkApp;
use crate::theme;
use crate::transfer::{InPhase, OutPhase};
use crate::util;
use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Sense, Ui, Vec2};
use lanlink_core::{
    format_bytes, ChatMessage, Conversation, ConversationKind, DeliveryState, MessageBody,
};
use std::path::PathBuf;

struct CardVm {
    name: String,
    status: String,
    status_color: egui::Color32,
    /// Some(f) = determinate progress; None = indeterminate (preparing/waiting).
    frac: Option<f32>,
    detail: String,
    action: Option<PathBuf>,
    accent: egui::Color32,
    tooltip: String,
}

fn resolve_card(
    app: &LanLinkApp,
    tid: &str,
    wire_name: &str,
    wire_size: u64,
    m: &ChatMessage,
) -> CardVm {
    let p = theme::palette();
    if let Some(out) = app.transfers.outgoing.get(tid) {
        let name = if out.name.is_empty() {
            wire_name.to_string()
        } else {
            out.name.clone()
        };
        let total = format_bytes(out.size);
        let f = out.progress();
        let pct = (f * 100.0).round() as u32;
        match &out.phase {
            OutPhase::Preparing => CardVm {
                name,
                status: "准备中… 正在计算文件校验值".to_string(),
                status_color: p.text_secondary,
                frac: None,
                detail: format!("{total} · 计算完成后自动发送给对方"),
                action: None,
                accent: p.accent,
                tooltip: "正在读取文件并计算 BLAKE3 校验值，用于确认文件在传输后完整无损。".to_string(),
            },
            OutPhase::WaitingAccept => CardVm {
                name,
                status: "等待对方接受…".to_string(),
                status_color: p.accent_text,
                frac: None,
                detail: format!("{total} · 已发送接收邀请"),
                action: None,
                accent: p.accent,
                tooltip: "文件接收邀请已发出，等待对方确认（对端在线时会自动接受）。".to_string(),
            },
            OutPhase::Sending => CardVm {
                name,
                status: format!("发送中… {pct}%"),
                status_color: p.accent_text,
                frac: Some(f),
                detail: format!(
                    "{} / {} · 分块可靠传输",
                    format_bytes(out.bytes_sent.min(out.size)),
                    total
                ),
                action: None,
                accent: p.accent,
                tooltip: "文件正在分块发送，每块都会等待可靠传输队列确认；断线后上线会自动续传。".to_string(),
            },
            OutPhase::Verifying => CardVm {
                name,
                status: "对方校验中…".to_string(),
                status_color: p.accent_text,
                frac: Some(1.0),
                detail: format!("{total} · 等待对方核对 BLAKE3 校验值"),
                action: None,
                accent: p.accent_text,
                tooltip: "全部数据已发出，对方正在校验文件哈希。".to_string(),
            },
            OutPhase::Done => CardVm {
                name,
                status: "已送达 · 对方校验通过".to_string(),
                status_color: p.success,
                frac: Some(1.0),
                detail: format!("{total} · 100% · 已保存到对方设备"),
                action: Some(out.file_path.clone()),
                accent: p.success,
                tooltip: "对方已收到文件并通过 BLAKE3 校验。点击「打开位置」可查看本机原文件。".to_string(),
            },
            OutPhase::WaitingReconnect(reason) => CardVm {
                name,
                status: "等待重连 · 上线后自动续传".to_string(),
                status_color: p.warning,
                frac: Some(f),
                detail: format!(
                    "{} / {} · {reason}",
                    format_bytes(out.bytes_sent.min(out.size)),
                    total
                ),
                action: None,
                accent: p.warning,
                tooltip: "连接已断开，未发送的部分会在对方重新上线后自动从断点续传。".to_string(),
            },
            OutPhase::Failed(reason) => CardVm {
                name,
                status: format!("发送失败：{reason}"),
                status_color: p.danger,
                frac: Some(f),
                detail: format!(
                    "{} / {} · 未完成",
                    format_bytes(out.bytes_sent.min(out.size)),
                    total
                ),
                action: None,
                accent: p.danger,
                tooltip: format!("传输失败：{reason}"),
            },
        }
    } else if let Some(inm) = app.transfers.incoming.get(tid) {
        let name = if inm.name.is_empty() {
            wire_name.to_string()
        } else {
            inm.name.clone()
        };
        let total = format_bytes(inm.size);
        let f = inm.progress();
        let pct = (f * 100.0).round() as u32;
        let offline = !app.is_online(&inm.peer_id);
        match &inm.phase {
            InPhase::Receiving => {
                if offline {
                    CardVm {
                        name,
                        status: format!("接收中… {pct}% · 等待对方重连"),
                        status_color: p.warning,
                        frac: Some(f),
                        detail: format!(
                            "{} / {} · 已暂停，重连后自动续传",
                            format_bytes(inm.bytes_received.min(inm.size)),
                            total
                        ),
                        action: None,
                        accent: p.warning,
                        tooltip: "连接暂时中断，已接收的数据会保留；对方重新上线后自动从断点继续。".to_string(),
                    }
                } else {
                    CardVm {
                        name,
                        status: format!("接收中… {pct}%"),
                        status_color: p.accent_text,
                        frac: Some(f),
                        detail: format!(
                            "{} / {} · 写入下载目录",
                            format_bytes(inm.bytes_received.min(inm.size)),
                            total
                        ),
                        action: None,
                        accent: p.accent,
                        tooltip: "正在接收文件，数据直接写入下载目录中的临时文件。".to_string(),
                    }
                }
            }
            InPhase::Verifying => CardVm {
                name,
                status: "校验中… 正在核对 BLAKE3".to_string(),
                status_color: p.accent_text,
                frac: Some(1.0),
                detail: format!("{total} · 校验通过后自动保存为最终文件"),
                action: None,
                accent: p.accent_text,
                tooltip: "文件已全部收到，正在计算 BLAKE3 并与对方提供的校验值比较。".to_string(),
            },
            InPhase::Done => CardVm {
                name,
                status: "已完成 · 文件已校验并保存".to_string(),
                status_color: p.success,
                frac: Some(1.0),
                detail: format!("{total} · 点击「打开位置」查看文件"),
                action: Some(inm.dest.clone()),
                accent: p.success,
                tooltip: format!("文件已保存到：{}", inm.dest.display()),
            },
            InPhase::Failed(reason) => CardVm {
                name,
                status: format!("接收失败：{reason}"),
                status_color: p.danger,
                frac: Some(f),
                detail: format!(
                    "{} / {} · 未完成",
                    format_bytes(inm.bytes_received.min(inm.size)),
                    total
                ),
                action: None,
                accent: p.danger,
                tooltip: format!("接收失败：{reason}"),
            },
        }
    } else {
        // Transfer state is in-memory only; old messages after a restart end
        // up here. Never panic — just explain that the record has expired.
        let total = format_bytes(wire_size);
        let extra = match m.state {
            DeliveryState::Failed => " · 上次发送未成功",
            _ => "",
        };
        CardVm {
            name: wire_name.to_string(),
            status: format!("传输记录已过期{extra}"),
            status_color: p.text_muted,
            frac: Some(0.0),
            detail: format!("{total} · 应用重启后无法继续或打开此传输"),
            action: None,
            accent: p.text_muted,
            tooltip: "文件传输状态只保留在本次运行期间；重启后历史文件消息仍会显示，但无法再次续传或打开位置。".to_string(),
        }
    }
}

/// Extension label shown in the file tile (at most 4 ASCII alphanumerics).
fn file_badge(name: &str) -> String {
    let ext = match name.rfind('.') {
        Some(idx) if idx > 0 && idx + 1 < name.len() => &name[idx + 1..],
        _ => "",
    };
    let ext_up = ext.to_ascii_uppercase();
    if !ext_up.is_empty()
        && ext_up.len() <= 4
        && ext_up.chars().all(|c| c.is_ascii_alphanumeric())
    {
        ext_up
    } else {
        "FILE".to_string()
    }
}

fn over(base: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha)
}

pub fn draw_file_card(
    app: &mut LanLinkApp,
    ui: &mut Ui,
    conv: &Conversation,
    m: &ChatMessage,
    transfer_id: &str,
    prev: Option<&ChatMessage>,
    show_meta: bool,
) {
    let p = theme::palette();
    let self_msg = m.sender == app.self_id;
    let is_group = conv.kind == ConversationKind::Group;
    let tight = prev
        .map(|p| {
            p.sender == m.sender
                && m.timestamp_ms >= p.timestamp_ms
                && m.timestamp_ms - p.timestamp_ms < 180_000
        })
        .unwrap_or(false);
    let (wire_name, wire_size) = match &m.body {
        MessageBody::File { name, size, .. } => (name.clone(), *size),
        _ => ("文件".to_string(), 0),
    };

    let vm = resolve_card(app, transfer_id, &wire_name, wire_size, m);
    let group_offset = if is_group && !self_msg { 38.0 } else { 0.0 };

    let avail = ui.available_width();
    let card_w = ((avail * 0.72).min(480.0) - group_offset).max(250.0);
    let card_h = 90.0;
    let show_sender_avatar = is_group && !self_msg && !tight;
    let sender_h = if show_sender_avatar { 20.0 } else { 0.0 };
    let gap_top = if tight { 1.0 } else { 10.0 };
    let meta_h = if show_meta { 17.0 } else { 0.0 };
    let row_h = gap_top + sender_h + card_h + meta_h;

    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, row_h), Sense::hover());
    let painter = ui.painter_at(rect);
    let top = rect.top() + gap_top;
    let content_left = rect.left() + group_offset;
    let left = if self_msg {
        rect.right() - card_w
    } else {
        content_left
    };
    let card = Rect::from_min_size(Pos2::new(left, top + sender_h), Vec2::new(card_w, card_h));

    crate::transfer_ui::draw_sender_above(
        ui,
        &painter,
        rect,
        content_left,
        top,
        m,
        show_sender_avatar,
    );

    // Card surface: own = accent fill, peer = neutral bubble surface.
    let radius = crate::transfer_ui::bubble_radius(self_msg, tight);
    let card_bg = if self_msg { p.bubble_own } else { p.bubble_peer };
    painter.rect_filled(card, radius, card_bg);

    let ink = if self_msg { p.bubble_own_text } else { p.text };
    let muted_on_card = if self_msg { p.bubble_own_text } else { p.text_muted };
    let status_color = if self_msg { p.bubble_own_text } else { vm.status_color };

    // File-type tile.
    let icon_rect = Rect::from_min_size(Pos2::new(card.left() + 12.0, card.top() + 12.0), Vec2::splat(42.0));
    let ext = file_badge(&vm.name);
    let (tile_bg, tile_fg) = if self_msg {
        (over(p.bubble_own_text, 30), p.bubble_own_text)
    } else {
        (p.accent_soft, p.accent_text)
    };
    painter.rect_filled(icon_rect, CornerRadius::same(9), tile_bg);
    let ext_g = painter.layout_no_wrap(ext, theme::medium(11.0), tile_fg);
    painter.galley(icon_rect.center() - ext_g.size() * 0.5, ext_g, tile_fg);

    // Text + progress.
    let action_w = if vm.action.is_some() { 72.0 } else { 0.0 };
    let text_left = icon_rect.right() + 11.0;
    let text_right = card.right() - 12.0 - action_w;
    let text_w = (text_right - text_left).max(60.0);

    let name_g = theme::truncating(ui, &vm.name, theme::medium(13.3), ink, text_w);
    painter.galley(Pos2::new(text_left, card.top() + 10.0), name_g, ink);
    let status_g = theme::truncating(ui, &vm.status, theme::regular(11.0), status_color, text_w);
    painter.galley(Pos2::new(text_left, card.top() + 31.0), status_g, status_color);

    let bar_rect = Rect::from_min_size(Pos2::new(text_left, card.top() + 53.0), Vec2::new(text_w, 4.0));
    let track = if self_msg {
        over(p.bubble_own_text, 46)
    } else {
        p.border_soft
    };
    let fill_color = if self_msg { p.bubble_own_text } else { vm.accent };
    painter.rect_filled(bar_rect, CornerRadius::same(2), track);
    match vm.frac {
        Some(f) if f > 0.0 => {
            let fill_w = (bar_rect.width() * f.clamp(0.0, 1.0)).max(4.0).min(bar_rect.width());
            let fill_rect = Rect::from_min_size(bar_rect.min, Vec2::new(fill_w, 4.0));
            painter.rect_filled(fill_rect, CornerRadius::same(2), fill_color);
        }
        Some(_) => {}
        None => {
            // Indeterminate sliding segment for preparing / waiting states.
            let t = (ui.input(|i| i.time) as f32 * 0.6).fract();
            let seg_w = (bar_rect.width() * 0.30).max(10.0);
            let x = bar_rect.left() + (bar_rect.width() + seg_w) * t - seg_w;
            let x0 = x.max(bar_rect.left());
            let x1 = (x + seg_w).min(bar_rect.right());
            if x1 > x0 + 1.0 {
                let seg = Rect::from_min_max(
                    Pos2::new(x0, bar_rect.top()),
                    Pos2::new(x1, bar_rect.bottom()),
                );
                painter.rect_filled(seg, CornerRadius::same(2), fill_color);
            }
        }
    }

    let detail_g = theme::truncating(ui, &vm.detail, theme::regular(10.0), muted_on_card, text_w);
    painter.galley(Pos2::new(text_left, card.top() + 64.0), detail_g, muted_on_card);

    // Hover tooltip with the full status. Registered before the action button
    // so the button stays on top for pointer hits.
    let hover_id = ui.make_persistent_id(("file-card", transfer_id));
    let hover_resp = ui.interact(card, hover_id, Sense::hover());
    let _ = hover_resp.on_hover_text(format!("{}\n{}", vm.name, vm.tooltip));

    // "打开位置" action for finished transfers.
    if let Some(path) = vm.action.clone() {
        let btn_rect = Rect::from_center_size(
            Pos2::new(card.right() - 12.0 - 31.0, card.center().y + 13.0),
            Vec2::new(64.0, 26.0),
        );
        let pal = if self_msg {
            theme::ButtonPalette {
                fill: over(p.bubble_own_text, 26),
                hover: over(p.bubble_own_text, 48),
                active: over(p.bubble_own_text, 64),
                fg: p.bubble_own_text,
                hover_fg: p.bubble_own_text,
                stroke: over(p.bubble_own_text, 40),
            }
        } else {
            theme::ButtonPalette {
                fill: p.raised,
                hover: p.accent_soft,
                active: p.accent_soft,
                fg: p.accent_text,
                hover_fg: p.accent_text,
                stroke: p.border,
            }
        };
        let btn_id = ui.make_persistent_id(("file-open", transfer_id));
        if theme::painted_button(ui, btn_rect, btn_id, "打开位置", pal, 11.0).clicked() {
            util::reveal_path(app, &path);
        }
    }

    // Meta line below the card: HH:MM + own-message delivery state.
    if show_meta {
        crate::transfer_ui::draw_meta(&painter, card, self_msg, m);
    }
}
