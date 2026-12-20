//! Message rendering for the chat view: an editorial date rule, restrained
//! text bubbles and file-transfer cards.
//!
//! Own bubbles use the theme accent (light) or its deep tint (dark); peer
//! bubbles use a low-contrast neutral surface. Consecutive messages from the
//! same sender within three minutes are grouped tightly and only announce the
//! sender once.

use crate::app::LanLinkApp;
use crate::theme;
use crate::util;
use eframe::egui::{self, CornerRadius, Pos2, Rect, Ui, Vec2};
use lanlink_core::{ChatMessage, Conversation, ConversationKind, DeliveryState, MessageBody};

fn is_tight(prev: Option<&ChatMessage>, m: &ChatMessage) -> bool {
    prev.map(|p| {
        p.sender == m.sender
            && m.timestamp_ms >= p.timestamp_ms
            && m.timestamp_ms - p.timestamp_ms < 180_000
    })
    .unwrap_or(false)
}

/// Centred date rule between messages of different local days.
pub fn draw_date_separator(ui: &mut Ui, label: &str) {
    let p = theme::palette();
    let avail = ui.available_width();
    let h = 34.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, h), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let g = painter.layout_no_wrap(label.to_owned(), theme::medium(10.4), p.text_muted);
    let tw = g.size().x;
    let center = rect.center();
    painter.galley(
        Pos2::new(center.x - tw * 0.5, center.y - g.size().y * 0.5),
        g,
        p.text_muted,
    );
    let gap = 12.0;
    let left_end = center.x - tw * 0.5 - gap;
    let right_start = center.x + tw * 0.5 + gap;
    let left_start = rect.left() + 16.0;
    let right_end = rect.right() - 16.0;
    if left_end > left_start + 8.0 {
        painter.hline(
            egui::Rangef::new(left_start, left_end),
            center.y,
            egui::Stroke::new(1.0, p.border_soft),
        );
    }
    if right_end > right_start + 8.0 {
        painter.hline(
            egui::Rangef::new(right_start, right_end),
            center.y,
            egui::Stroke::new(1.0, p.border_soft),
        );
    }
}

/// Draw one message row (text bubble, or a file transfer card).
pub fn draw_message(
    app: &mut LanLinkApp,
    ui: &mut Ui,
    conv: &Conversation,
    m: &ChatMessage,
    prev: Option<&ChatMessage>,
    show_meta: bool,
) {
    match &m.body {
        MessageBody::Text(text) => draw_text_bubble(app, ui, conv, m, text, prev, show_meta),
        MessageBody::File { transfer_id, .. } => {
            draw_file_message(app, ui, conv, m, transfer_id, prev, show_meta)
        }
    }
}

/// Bubble / card corner radii: soft 13 px, with the "tail" corner much tighter
/// on the sender's side and the joining corner tightened when grouped.
pub(crate) fn bubble_radius(self_msg: bool, tight: bool) -> CornerRadius {
    if self_msg {
        CornerRadius {
            nw: 13,
            ne: if tight { 5 } else { 13 },
            sw: 13,
            se: 4,
        }
    } else {
        CornerRadius {
            nw: if tight { 5 } else { 13 },
            ne: 13,
            sw: 4,
            se: 13,
        }
    }
}

/// Shared meta line below a bubble or file card: `HH:MM` + delivery state for
/// own messages (right aligned), plain time for peer messages (left aligned).
pub(crate) fn draw_meta(
    painter: &egui::Painter,
    anchor: Rect,
    self_msg: bool,
    m: &ChatMessage,
) {
    let p = theme::palette();
    let meta_y = anchor.bottom() + 4.0;
    let meta_font = theme::regular(10.3);
    let time_g = painter.layout_no_wrap(
        util::local_hhmm(m.timestamp_ms),
        meta_font.clone(),
        p.text_muted,
    );
    if self_msg {
        let (state_text, state_color) = match m.state {
            DeliveryState::Pending => ("发送中…", p.text_muted),
            DeliveryState::Delivered => ("已送达", p.text_muted),
            DeliveryState::Failed => ("发送失败", p.danger),
        };
        let state_g = painter.layout_no_wrap(state_text.to_owned(), meta_font, state_color);
        let total_w = time_g.size().x + 8.0 + state_g.size().x;
        let x = anchor.right() - total_w;
        painter.galley(
            Pos2::new(x + time_g.size().x + 8.0, meta_y),
            state_g,
            state_color,
        );
        painter.galley(Pos2::new(x, meta_y), time_g, p.text_muted);
    } else {
        painter.galley(Pos2::new(anchor.left() + 2.0, meta_y), time_g, p.text_muted);
    }
}

/// Sender avatar + name for the first message of a peer group in group chats.
/// Returns the extra vertical space reserved above the bubble (`sender_h`).
pub(crate) fn draw_sender_above(
    ui: &Ui,
    painter: &egui::Painter,
    rect: Rect,
    content_left: f32,
    top: f32,
    m: &ChatMessage,
    show: bool,
) -> f32 {
    if !show {
        return 0.0;
    }
    let p = theme::palette();
    let c = Pos2::new(rect.left() + 13.0, top + 14.0);
    theme::paint_avatar(painter, c, 13.0, &m.sender_name, None, p.bg);
    let name_g = painter.layout_no_wrap(m.sender_name.clone(), theme::medium(10.8), p.text_secondary);
    painter.galley(Pos2::new(content_left + 2.0, top - 2.0), name_g, p.text_secondary);
    let _ = ui;
    20.0
}

fn draw_text_bubble(
    app: &LanLinkApp,
    ui: &mut Ui,
    conv: &Conversation,
    m: &ChatMessage,
    text: &str,
    prev: Option<&ChatMessage>,
    show_meta: bool,
) {
    let p = theme::palette();
    let self_msg = m.sender == app.self_id;
    let is_group = conv.kind == ConversationKind::Group;
    let tight = is_tight(prev, m);
    let group_offset = if is_group && !self_msg { 38.0 } else { 0.0 };

    let avail = ui.available_width();
    let max_bubble_w = ((avail * 0.68).min(620.0) - group_offset).max(150.0);
    let pad_x = 13.0_f32;
    let pad_y = 8.5_f32;
    let inner_max = (max_bubble_w - 2.0 * pad_x).max(60.0);

    let text_color = if self_msg { p.bubble_own_text } else { p.bubble_peer_text };
    let font = theme::regular(14.0);
    let galley = theme::wrapping(ui, text, font.clone(), text_color, inner_max);
    let bubble_w = (galley.size().x + 2.0 * pad_x + 1.0)
        .min(max_bubble_w)
        .max(44.0);
    let bubble_h = galley.size().y + 2.0 * pad_y;

    let show_sender_avatar = is_group && !self_msg && !tight;
    let sender_h = if show_sender_avatar { 20.0 } else { 0.0 };
    // Tightly grouped rows sit ~10 px apart (gap + egui's item spacing).
    let gap_top = if tight { 1.0 } else { 10.0 };
    let meta_h = if show_meta { 17.0 } else { 0.0 };
    let row_h = gap_top + sender_h + bubble_h + meta_h;

    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, row_h), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    let top = rect.top() + gap_top;

    draw_sender_above(ui, &painter, rect, rect.left() + group_offset, top, m, show_sender_avatar);

    let content_left = rect.left() + group_offset;
    let bub_left = if self_msg {
        rect.right() - bubble_w
    } else {
        content_left
    };
    let bub_rect = Rect::from_min_size(
        Pos2::new(bub_left, top + sender_h),
        Vec2::new(bubble_w, bubble_h),
    );

    let radius = bubble_radius(self_msg, tight);
    let fill = if self_msg { p.bubble_own } else { p.bubble_peer };
    painter.rect_filled(bub_rect, radius, fill);

    // A selectable Label on top of the painted bubble gives mouse text
    // selection and Ctrl+C copying for free.
    let text_rect = bub_rect.shrink2(Vec2::new(pad_x, pad_y));
    let label = egui::Label::new(
        egui::RichText::new(text)
            .font(theme::regular(14.0))
            .color(text_color),
    )
    .wrap()
    .selectable(true);
    let label_resp = ui.put(text_rect, label);
    let _ = label_resp.on_hover_text(util::local_full(m.timestamp_ms));
    // `ui.put` gives the label its own child Ui, which moves the parent
    // cursor back up to `text_rect`. Restore the cursor to the end of the row
    // so the following messages don't overlap this row's meta line.
    ui.advance_cursor_after_rect(rect);

    if show_meta {
        draw_meta(&painter, bub_rect, self_msg, m);
    }
}

// ---------------------------------------------------------------------------
// File messages
// ---------------------------------------------------------------------------

fn draw_file_message(
    app: &mut LanLinkApp,
    ui: &mut Ui,
    conv: &Conversation,
    m: &ChatMessage,
    transfer_id: &str,
    prev: Option<&ChatMessage>,
    show_meta: bool,
) {
    crate::transfer_ui_impl::draw_file_card(app, ui, conv, m, transfer_id, prev, show_meta);
}
