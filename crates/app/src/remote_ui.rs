//! Remote-control UI: top red host banner, incoming-request modal, controller
//! toolbar + stage, letterboxed frame painting and mouse/keyboard capture.
//!
//! Styling follows the editorial theme: the host banner is the one place with
//! a deep red fill (it must be impossible to miss); request-modal bullets are
//! plain text rows instead of boxes; the stage is always dark and takes its
//! overlay ink from the dark variant of the active palette.

use crate::app::{LanLinkApp, MainView};
use crate::remote::RemoteState;
use crate::theme;
use crate::util;
use eframe::egui::{
    self, Align, CornerRadius, Color32, Context, Frame, Layout, Margin, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Ui, Vec2,
};
use lanlink_core::protocol::{
    InputEvent, KeyCode, Modifiers as ProtoModifiers, MouseButton, RemoteMode, WireMessage,
};
use std::sync::atomic::Ordering;
use std::time::Duration;

fn over(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}

// ===========================================================================
// Host banner (topmost panel on every page while hosting)
// ===========================================================================

pub fn host_banner(app: &mut LanLinkApp, ui: &mut Ui, _ctx: &Context) {
    let info = match &app.remote.state {
        RemoteState::Hosting(host) => Some((
            host.peer_name.clone(),
            host.mode,
            host.shared.frames.load(Ordering::Relaxed),
            host.started_at,
        )),
        _ => None,
    };
    let Some((peer_name, mode, frames, started_at)) = info else {
        return;
    };
    let p = theme::palette();
    let mut disconnect = false;

    egui::Panel::top("lanlink-host-banner")
        .exact_size(56.0)
        .resizable(false)
        .show_separator_line(false)
        .frame(
            Frame::new()
                .fill(p.banner_bg)
                .inner_margin(Margin { left: 20, right: 16, top: 8, bottom: 8 }),
        )
        .show(ui, |ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let btn = theme::button(
                    ui,
                    RichText::new("立即断开")
                        .font(theme::medium(13.2))
                        .color(p.banner_button_fg),
                    theme::ButtonPalette {
                        fill: p.banner_button_bg,
                        hover: p.banner_button_bg,
                        active: p.banner_secondary,
                        fg: p.banner_button_fg,
                        hover_fg: p.banner_button_fg,
                        stroke: Color32::TRANSPARENT,
                    },
                );
                if btn.clicked() {
                    disconnect = true;
                }

                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    let t = ui.input(|i| i.time) as f32;
                    let pulse = 0.5 + 0.5 * (t * 3.6).sin();
                    ui.painter()
                        .circle_filled(dot.center(), 6.5, over(p.banner_fg, (34.0 + 62.0 * pulse) as u8));
                    ui.painter().circle_filled(dot.center(), 3.8, p.banner_fg);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let title = if mode == RemoteMode::Control {
                            format!("正在被「{peer_name}」控制中")
                        } else {
                            format!("正在被「{peer_name}」查看中")
                        };
                        ui.add(
                            egui::Label::new(
                                RichText::new(title)
                                    .font(theme::medium(15.5))
                                    .color(p.banner_fg),
                            )
                            .truncate()
                            .selectable(false),
                        );
                        let secs = started_at.elapsed().as_secs();
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!(
                                    "屏幕正在共享 · 已发送 {frames} 帧 · 已持续 {}:{:02} · 窗口已置顶，可随时断开",
                                    secs / 60,
                                    secs % 60
                                ))
                                .size(10.5)
                                .color(p.banner_secondary),
                            )
                            .truncate()
                            .selectable(false),
                        );
                    });
                });
            });
        });

    if disconnect {
        app.disconnect_hosting();
    }
}

// ===========================================================================
// Incoming request modal
// ===========================================================================

pub fn show_remote_request_modal(app: &mut LanLinkApp, ctx: &Context) {
    let Some(req) = app.remote.incoming.as_ref() else {
        return;
    };
    let peer_name = if req.peer_name.trim().is_empty() {
        "对方".to_string()
    } else {
        req.peer_name.clone()
    };
    let peer_id = req.peer_id.clone();
    let perms = lanlink_platform::permission_status();
    // None = no decision yet; Some(None) = reject; Some(Some(mode)) = allow.
    let mut choice: Option<Option<RemoteMode>> = None;

    let resp = crate::ui::modal_show(ctx, "modal-remote-request", 470.0, |ui| {
        remote_request_modal_body(ui, &peer_name, &peer_id, &perms, &mut choice);
    });

    if choice.is_none() && resp.should_close() {
        choice = Some(None);
    }
    if let Some(decision) = choice {
        app.respond_remote_request(decision);
    }
}

/// Body of the incoming-request modal. Kept as a standalone function so the
/// layout can be exercised headlessly in unit tests.
fn remote_request_modal_body(
    ui: &mut Ui,
    peer_name: &str,
    peer_id: &str,
    perms: &lanlink_platform::PermissionStatus,
    choice: &mut Option<Option<RemoteMode>>,
) {
    let p = theme::palette();
    ui.horizontal(|ui| {
        crate::ui::modal_title(ui, "远程控制请求", None);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            theme::chip(ui, "需要你的授权", p.warning, p.warning_soft);
        });
    });
    ui.add_space(8.0);
    theme::divider(ui);
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(42.0), Sense::hover());
        theme::paint_avatar(ui.painter(), rect.center(), 21.0, peer_name, None, p.raised);
        ui.add_space(4.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(
                egui::Label::new(
                    RichText::new(peer_name)
                        .font(theme::medium(16.0))
                        .color(p.text),
                )
                .truncate()
                .selectable(false),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(format!("设备 {}", util::short_id(peer_id)))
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
                "「{peer_name}」想要查看并控制这台设备。这是一次性的授权请求，不会记住你的选择。"
            ))
            .size(12.8)
            .color(p.text_secondary),
        )
        .wrap()
        .selectable(false),
    );
    ui.add_space(10.0);
    // Plain bullet rows (small accent dots) instead of a boxed list.
    for line in [
        "对方将看到这台设备的屏幕画面。",
        "若选择「允许控制」，对方还可以操作本机的鼠标与键盘。",
        "会话期间本窗口会置顶，并在顶部持续显示红色横幅。",
        "你可以随时点击横幅上的「立即断开」，立即终止共享。",
    ] {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            let (r, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
            ui.painter().circle_filled(r.center(), 2.2, p.accent);
            ui.add(
                egui::Label::new(RichText::new(line).size(11.9).color(p.text_secondary))
                    .wrap()
                    .selectable(false),
            );
        });
        ui.add_space(1.0);
    }

    // Permission / elevation warnings relevant to being controlled.
    if let Some(elevated) = perms.elevated {
        if !elevated {
            ui.add_space(8.0);
            crate::ui::notice_box(
                ui,
                crate::ui::NoticeKind::Warning,
                "当前未以管理员身份运行：对方将无法控制系统管理员窗口；右键以管理员身份运行 LanLink 可解决。",
            );
        }
    }
    let mac_missing = perms.screen_recording == Some(false) || perms.accessibility == Some(false);
    if mac_missing {
        ui.add_space(8.0);
        crate::ui::notice_box(
            ui,
            crate::ui::NoticeKind::Warning,
            "本机尚未授予屏幕录制 / 辅助功能权限：允许后对方可能看不到画面或无法操作。请先在「设置 → 远程控制」中授权。",
        );
    }

    ui.add_space(10.0);
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        if theme::button(
            ui,
            RichText::new("允许控制")
                .font(theme::medium(13.0))
                .color(p.on_accent),
            theme::primary_palette(),
        )
        .clicked()
        {
            *choice = Some(Some(RemoteMode::Control));
        }
        ui.add_space(2.0);
        if theme::button(
            ui,
            RichText::new("仅查看")
                .font(theme::medium(13.0))
                .color(p.text),
            theme::secondary_palette(),
        )
        .clicked()
        {
            *choice = Some(Some(RemoteMode::ViewOnly));
        }
        ui.add_space(2.0);
        if theme::button(
            ui,
            RichText::new("拒绝")
                .font(theme::medium(13.0))
                .color(p.text_secondary),
            theme::ghost_palette(),
        )
        .clicked()
        {
            *choice = Some(None);
        }
    });
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(
            RichText::new("允许控制 = 对方可看屏幕并操作鼠标键盘；仅查看 = 只共享屏幕。")
                .size(10.4)
                .color(p.text_muted),
        )
        .wrap()
        .selectable(false),
    );
}

// ===========================================================================
// Controller view
// ===========================================================================

pub fn draw_remote_view(app: &mut LanLinkApp, ui: &mut Ui, ctx: &Context) {
    if !matches!(app.remote.state, RemoteState::Controlling(_)) {
        fallback_view(app, ui);
        return;
    }

    let p = theme::palette();
    // The stage is always dark; overlays painted on it use the dark variant of
    // the active family so they stay legible in both light and dark themes.
    let dp = theme::palette_for(p.theme, true);

    // While the keyboard is captured, swallow keyboard events before any egui
    // widget (toolbar buttons, Tab focus navigation, Enter/Space activation)
    // can act on them. They are handled exclusively as remote input below.
    let capture_active = matches!(
        &app.remote.state,
        RemoteState::Controlling(s) if s.mode == RemoteMode::Control && s.keyboard_active
    );
    let mut captured_events: Vec<egui::Event> = if capture_active {
        ui.input_mut(|i| {
            let mut taken = Vec::new();
            i.events.retain(|e| {
                let kb = matches!(
                    e,
                    egui::Event::Key { .. }
                        | egui::Event::Text(_)
                        | egui::Event::Ime(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                );
                if kb {
                    taken.push(e.clone());
                }
                !kb
            });
            taken
        })
    } else {
        Vec::new()
    };

    let mut end_session = false;
    let kb_before = capture_active;

    // ---- Toolbar ----
    egui::Panel::top("remote-toolbar")
        .exact_size(64.0)
        .resizable(false)
        .frame(
            Frame::new()
                .fill(p.bg)
                .inner_margin(Margin { left: 20, right: 18, top: 10, bottom: 8 }),
        )
        .show(ui, |ui| {
            let RemoteState::Controlling(sess) = &app.remote.state else {
                return;
            };
            let live = sess
                .last_frame_at
                .map(|t| t.elapsed() < Duration::from_secs(3))
                .unwrap_or(false);
            let stats = if sess.texture.is_some() {
                format!(
                    "{}×{} · {:.1} fps · 已接收 {} 帧",
                    sess.width,
                    sess.height,
                    sess.fps(),
                    sess.frames
                )
            } else {
                "等待画面…".to_string()
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::button(
                    ui,
                    RichText::new("结束远控")
                        .font(theme::medium(12.8))
                        .color(p.danger),
                    theme::danger_palette(),
                )
                .clicked()
                {
                    end_session = true;
                }
                ui.add_space(6.0);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                    ui.painter().circle_filled(
                        r.center(),
                        4.2,
                        if live { p.success } else { p.warning },
                    );
                    ui.add(
                        egui::Label::new(
                            RichText::new(&sess.peer_name)
                                .font(theme::medium(16.0))
                                .color(p.text),
                        )
                        .truncate()
                        .selectable(false),
                    );
                    match sess.mode {
                        RemoteMode::Control => {
                            theme::chip(ui, "可控制", p.accent_text, p.accent_soft);
                        }
                        RemoteMode::ViewOnly => {
                            theme::chip(ui, "仅查看", p.warning, p.warning_soft);
                        }
                    }
                    let stats_resp = ui.add(
                        egui::Label::new(
                            RichText::new(stats).size(11.2).color(p.text_muted),
                        )
                        .truncate()
                        .selectable(false),
                    );
                    let secs = sess.started_at.elapsed().as_secs();
                    let _ = stats_resp.on_hover_text(format!(
                        "远程会话已持续 {}:{:02}",
                        secs / 60,
                        secs % 60
                    ));
                });
            });
        });

    if end_session {
        if kb_before {
            ctx.send_viewport_cmd(egui::ViewportCommand::IMEAllowed(false));
        }
        app.end_controlling("主控端结束");
        return;
    }

    // Input events are collected during painting and dispatched after the
    // session borrow ends.
    let mut reliable_inputs: Vec<InputEvent> = Vec::new();
    let mut unreliable_inputs: Vec<InputEvent> = Vec::new();

    egui::CentralPanel::default()
        .frame(
            Frame::new()
                .fill(p.bg)
                .inner_margin(Margin { left: 14, right: 14, top: 12, bottom: 14 }),
        )
        .show(ui, |ui| {
            let RemoteState::Controlling(sess) = &mut app.remote.state else {
                return;
            };
            let stage = ui.available_rect_before_wrap();
            if stage.width() < 8.0 || stage.height() < 8.0 {
                return;
            }
            let painter = ui.painter_at(stage);
            painter.rect_filled(stage, CornerRadius::same(10), p.stage_bg);
            painter.rect_stroke(
                stage,
                CornerRadius::same(10),
                Stroke::new(1.0, p.border),
                StrokeKind::Inside,
            );

            // Letterbox the frame inside the stage using the stream's aspect.
            let (fw, fh) = if sess.width > 0 && sess.height > 0 {
                (sess.width as f32, sess.height as f32)
            } else {
                (16.0, 9.0)
            };
            let scale = (stage.width() / fw).min(stage.height() / fh).max(0.01);
            let image_rect = Rect::from_center_size(stage.center(), Vec2::new(fw * scale, fh * scale));
            let has_frame = sess.texture.is_some();

            if let Some(tex) = &sess.texture {
                painter.image(
                    tex.id(),
                    image_rect,
                    Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
            } else {
                // Waiting for the first frame: animated dots + copy.
                let t = ui.input(|i| i.time) as f32;
                let c = Pos2::new(image_rect.center().x, image_rect.center().y - 26.0);
                for k in 0..3 {
                    let phase = (t * 2.4 - k as f32 * 0.75).sin() * 0.5 + 0.5;
                    let dot = Pos2::new(c.x - 20.0 + k as f32 * 20.0, c.y);
                    painter.circle_filled(
                        dot,
                        3.2,
                        over(dp.text_muted, (70.0 + 165.0 * phase) as u8),
                    );
                }
                let g = painter.layout_no_wrap(
                    "等待画面…".to_string(),
                    theme::serif(20.0),
                    dp.text,
                );
                painter.galley(
                    Pos2::new(image_rect.center().x - g.size().x * 0.5, c.y + 22.0),
                    g,
                    dp.text,
                );
                let g2 = painter.layout_no_wrap(
                    "正在等待对方发送第一帧屏幕画面".to_string(),
                    theme::regular(11.5),
                    dp.text_muted,
                );
                painter.galley(
                    Pos2::new(image_rect.center().x - g2.size().x * 0.5, c.y + 54.0),
                    g2,
                    dp.text_muted,
                );
            }

            // Decode error banner (keeps the previous frame visible).
            if let Some(err) = &sess.decode_error {
                let eg = painter.layout_no_wrap(err.clone(), theme::regular(11.5), dp.warning);
                let w = eg.size().x + 24.0;
                let pill = Rect::from_min_size(
                    Pos2::new(stage.center().x - w * 0.5, stage.top() + 14.0),
                    Vec2::new(w, 26.0),
                );
                painter.rect_filled(pill, CornerRadius::same(7), over(dp.warning_soft, 238));
                painter.galley(
                    Pos2::new(pill.center().x - eg.size().x * 0.5, pill.center().y - eg.size().y * 0.5),
                    eg,
                    dp.warning,
                );
            } else if has_frame
                && sess
                    .last_frame_at
                    .map(|t| t.elapsed() > Duration::from_millis(2500))
                    .unwrap_or(false)
            {
                // Frame stream stalled: subtle notice at the top of the stage.
                let text = "画面暂时没有更新，正在等待新画面…".to_string();
                let eg = painter.layout_no_wrap(text, theme::regular(11.0), dp.text_secondary);
                let w = eg.size().x + 24.0;
                let pill = Rect::from_min_size(
                    Pos2::new(stage.center().x - w * 0.5, stage.top() + 14.0),
                    Vec2::new(w, 26.0),
                );
                painter.rect_filled(pill, CornerRadius::same(7), over(dp.raised, 236));
                painter.rect_stroke(
                    pill,
                    CornerRadius::same(7),
                    Stroke::new(1.0, dp.border),
                    StrokeKind::Inside,
                );
                painter.galley(
                    Pos2::new(pill.center().x - eg.size().x * 0.5, pill.center().y - eg.size().y * 0.5),
                    eg,
                    dp.text_secondary,
                );
            }

            // Highlight border while the keyboard is captured.
            if sess.mode == RemoteMode::Control && sess.keyboard_active {
                painter.rect_stroke(
                    image_rect.expand(2.0),
                    CornerRadius::same(4),
                    Stroke::new(2.0, dp.accent),
                    StrokeKind::Outside,
                );
            }

            // Bottom hint pill.
            let hint = if sess.mode == RemoteMode::ViewOnly {
                "仅查看模式 · 不会向对方发送鼠标或键盘输入".to_string()
            } else if sess.keyboard_active {
                "键盘已捕获 · 按 Esc 释放".to_string()
            } else {
                "点击画面以捕获键盘 · 鼠标点击会同步到对方屏幕".to_string()
            };
            let captured = sess.mode == RemoteMode::Control && sess.keyboard_active;
            let hg = painter.layout_no_wrap(
                hint,
                theme::regular(11.0),
                if captured { dp.text } else { dp.text_secondary },
            );
            let pill_w = hg.size().x + 24.0;
            let pill_h = 28.0;
            let pill = Rect::from_min_size(
                Pos2::new(stage.center().x - pill_w * 0.5, stage.bottom() - 14.0 - pill_h),
                Vec2::new(pill_w, pill_h),
            );
            painter.rect_filled(pill, CornerRadius::same(8), over(dp.raised, 236));
            painter.rect_stroke(
                pill,
                CornerRadius::same(8),
                Stroke::new(1.0, if captured { dp.accent } else { dp.border }),
                StrokeKind::Inside,
            );
            painter.galley(
                Pos2::new(pill.center().x - hg.size().x * 0.5, pill.center().y - hg.size().y * 0.5),
                hg,
                if captured { dp.text } else { dp.text_secondary },
            );

            // Reserve the stage so nothing else is laid out over it.
            let _ = ui.allocate_rect(stage, Sense::click_and_drag());

            // ---------------- Input capture (Control mode only) ----------------
            if sess.mode != RemoteMode::Control {
                return;
            }
            if !ui.input(|i| i.focused) {
                sess.keyboard_active = false;
            }
            let events: Vec<egui::Event> = if capture_active {
                std::mem::take(&mut captured_events)
            } else {
                ui.input(|i| i.events.clone())
            };
            let pointer_pos = ui.input(|i| i.pointer.latest_pos());
            let norm = |p: Pos2| -> (f32, f32) {
                (
                    ((p.x - image_rect.left()) / image_rect.width().max(1.0)).clamp(0.0, 1.0),
                    ((p.y - image_rect.top()) / image_rect.height().max(1.0)).clamp(0.0, 1.0),
                )
            };

            // Index of the most recent Key event that we forwarded as a
            // KeyChord; the immediately following Event::Text (if any) is the
            // same keystroke and must not be sent a second time.
            let mut handled_key_idx: Option<usize> = None;

            for (idx, ev) in events.iter().enumerate() {
                match ev {
                    egui::Event::PointerMoved(pos) => {
                        if image_rect.contains(*pos) {
                            let (x, y) = norm(*pos);
                            let changed = sess
                                .last_pointer
                                .map(|(lx, ly)| (lx - x).abs() > 0.0001 || (ly - y).abs() > 0.0001)
                                .unwrap_or(true);
                            if changed {
                                sess.last_pointer = Some((x, y));
                                unreliable_inputs.push(InputEvent::MouseMove { x, y });
                            }
                        }
                    }
                    egui::Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers,
                    } => {
                        if !image_rect.contains(*pos) {
                            continue;
                        }
                        let btn = match button {
                            egui::PointerButton::Primary => MouseButton::Left,
                            egui::PointerButton::Secondary => MouseButton::Right,
                            egui::PointerButton::Middle => MouseButton::Middle,
                            _ => continue,
                        };
                        let (x, y) = norm(*pos);
                        sess.last_pointer = Some((x, y));
                        if *pressed && *button == egui::PointerButton::Primary {
                            sess.keyboard_active = true;
                        }
                        reliable_inputs.push(InputEvent::MouseButton {
                            button: btn,
                            pressed: *pressed,
                            x,
                            y,
                            modifiers: util::protocol_modifiers(modifiers),
                        });
                    }
                    egui::Event::MouseWheel { unit, delta, .. } => {
                        let Some(pos) = pointer_pos else { continue };
                        if !image_rect.contains(pos) {
                            continue;
                        }
                        let (dx, dy) = util::wheel_notches(*unit, *delta);
                        if dx != 0.0 || dy != 0.0 {
                            let (x, y) = norm(pos);
                            unreliable_inputs.push(InputEvent::Wheel { dx, dy, x, y });
                        }
                    }
                    egui::Event::WindowFocused(false) => {
                        sess.keyboard_active = false;
                    }
                    egui::Event::Ime(egui::ImeEvent::Preedit { text, .. }) => {
                        sess.ime_composing = !text.is_empty();
                    }
                    egui::Event::Ime(egui::ImeEvent::Commit(text)) => {
                        sess.ime_composing = false;
                        if sess.keyboard_active && !text.is_empty() {
                            reliable_inputs.push(InputEvent::Text { text: text.clone() });
                        }
                    }
                    // egui-winit turns Ctrl/Cmd+C/X/V into Copy/Cut/Paste
                    // events (instead of Key events) because clipboard
                    // shortcuts are enabled for the chat TextEdit. In the
                    // remote view there is no TextEdit: translate them back
                    // into remote keystrokes. Paste carries the local
                    // clipboard text, which we type into the remote machine.
                    egui::Event::Copy => {
                        if sess.keyboard_active && !sess.ime_composing {
                            reliable_inputs.push(InputEvent::KeyChord {
                                key: KeyCode::C,
                                modifiers: clipboard_modifiers(),
                            });
                        }
                    }
                    egui::Event::Cut => {
                        if sess.keyboard_active && !sess.ime_composing {
                            reliable_inputs.push(InputEvent::KeyChord {
                                key: KeyCode::X,
                                modifiers: clipboard_modifiers(),
                            });
                        }
                    }
                    egui::Event::Paste(text) => {
                        if sess.keyboard_active && !sess.ime_composing && !text.is_empty() {
                            reliable_inputs.push(InputEvent::Text { text: text.clone() });
                        }
                    }
                    egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } => {
                        handled_key_idx = None;
                        if !sess.keyboard_active || sess.ime_composing {
                            continue;
                        }
                        // Esc (without any modifier) releases capture instead
                        // of being forwarded to the remote machine.
                        let plain = !modifiers.shift
                            && !modifiers.ctrl
                            && !modifiers.alt
                            && !modifiers.mac_cmd
                            && !modifiers.command;
                        if *key == egui::Key::Escape && plain {
                            sess.keyboard_active = false;
                            continue;
                        }
                        if let Some(kc) = util::keycode_from_egui(*key) {
                            handled_key_idx = Some(idx);
                            reliable_inputs.push(InputEvent::KeyChord {
                                key: kc,
                                modifiers: util::protocol_modifiers(modifiers),
                            });
                        }
                    }
                    egui::Event::Text(text) => {
                        if !sess.keyboard_active || sess.ime_composing {
                            continue;
                        }
                        if handled_key_idx == idx.checked_sub(1) {
                            handled_key_idx = None;
                            continue;
                        }
                        if !text.is_empty() {
                            reliable_inputs.push(InputEvent::Text { text: text.clone() });
                        }
                    }
                    _ => {}
                }
            }
        });

    // Enable the OS IME while the keyboard is captured so Chinese / Japanese /
    // Korean input can be composed even though no egui TextEdit has focus.
    let kb_after = matches!(
        &app.remote.state,
        RemoteState::Controlling(s) if s.mode == RemoteMode::Control && s.keyboard_active
    );
    if kb_before != kb_after {
        ctx.send_viewport_cmd(egui::ViewportCommand::IMEAllowed(kb_after));
    }

    // ---- Dispatch collected input events to the host ----
    if let RemoteState::Controlling(sess) = &app.remote.state {
        let peer = sess.peer_id.clone();
        let sid = sess.session_id.clone();
        if let Some(link) = app.node.link(&peer) {
            for ev in unreliable_inputs {
                let _ = link.try_send(&WireMessage::Input {
                    session_id: sid.clone(),
                    event: ev,
                });
            }
            if !reliable_inputs.is_empty() {
                let msgs: Vec<WireMessage> = reliable_inputs
                    .into_iter()
                    .map(|event| WireMessage::Input {
                        session_id: sid.clone(),
                        event,
                    })
                    .collect();
                app.rt.spawn(async move {
                    for m in msgs {
                        if link.send(&m).await.is_err() {
                            break;
                        }
                    }
                });
            }
        }
    }

    let _ = ctx;
}

/// Modifier used by egui-winit's clipboard shortcuts (Ctrl+C/X/V, or Cmd on macOS).
fn clipboard_modifiers() -> ProtoModifiers {
    if cfg!(target_os = "macos") {
        ProtoModifiers {
            meta: true,
            ..Default::default()
        }
    } else {
        ProtoModifiers {
            ctrl: true,
            ..Default::default()
        }
    }
}

fn fallback_view(app: &mut LanLinkApp, ui: &mut Ui) {
    let p = theme::palette();
    let full = ui.available_rect_before_wrap();
    if full.width() < 8.0 || full.height() < 8.0 {
        return;
    }
    let painter = ui.painter_at(full);
    let g = painter.layout_no_wrap(
        "当前没有进行中的远程控制会话".to_string(),
        theme::serif(24.0),
        p.text,
    );
    painter.galley(
        Pos2::new(full.center().x - g.size().x * 0.5, full.center().y - 46.0),
        g,
        p.text,
    );
    let g2 = painter.layout_no_wrap(
        "在私聊会话顶部点击「远程控制」即可发起请求。".to_string(),
        theme::regular(12.2),
        p.text_secondary,
    );
    painter.galley(
        Pos2::new(full.center().x - g2.size().x * 0.5, full.center().y - 4.0),
        g2,
        p.text_secondary,
    );
    let btn_rect = Rect::from_center_size(
        Pos2::new(full.center().x, full.center().y + 44.0),
        Vec2::new(120.0, 36.0),
    );
    let _ = ui.allocate_rect(full, Sense::hover());
    if theme::painted_button(
        ui,
        btn_rect,
        ui.make_persistent_id("remote-back"),
        "返回会话",
        theme::primary_palette(),
        12.8,
    )
    .clicked()
    {
        app.view = MainView::Chat;
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    use eframe::egui::{Pos2, RawInput, Rect, Vec2};

    /// Render the incoming-request modal headlessly for `frames` frames at a
    /// 900x600 viewport and return the modal's screen rect each frame.
    fn run_remote_modal(frames: usize, elevated: bool) -> Vec<Rect> {
        let ctx = egui::Context::default();
        let mut rects = Vec::with_capacity(frames);
        for i in 0..frames {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 600.0))),
                time: Some(i as f64 * 0.1),
                focused: true,
                ..Default::default()
            };
            let mut modal_rect = Rect::NOTHING;
            let mut output = ctx.run_ui(input, |_ui| {
                let mut perms = lanlink_platform::permission_status();
                perms.elevated = Some(elevated);
                perms.screen_recording = None;
                perms.accessibility = None;
                let mut choice: Option<Option<RemoteMode>> = None;
                let resp = crate::ui::modal_show(&ctx, "modal-remote-request", 470.0, |ui| {
                    remote_request_modal_body(
                        ui,
                        "书房 MacBook",
                        "0123456789abcdef",
                        &perms,
                        &mut choice,
                    );
                });
                modal_rect = resp.response.rect;
            });
            // No renderer here: drop the font/texture updates without applying.
            output.textures_delta.clear();
            rects.push(modal_rect);
        }
        rects
    }

    #[test]
    fn remote_request_modal_height_is_stable() {
        let rects = run_remote_modal(40, false);
        for (i, r) in rects.iter().enumerate() {
            eprintln!(
                "frame {i:02}: x={:.1} y={:.1} w={:.1} h={:.1}",
                r.min.x,
                r.min.y,
                r.width(),
                r.height()
            );
        }
        let last = *rects.last().unwrap();
        assert!(last.height() < 700.0, "modal height exploded: {last:?}");
        let mid = rects[20];
        assert!(
            (mid.height() - last.height()).abs() < 2.0,
            "modal keeps growing: mid={mid:?} last={last:?}"
        );
    }

    /// A classic small modal using `modal_actions` must (a) stay stable and
    /// (b) shrink-wrap its content instead of stretching to the area's
    /// default/previous height.
    #[test]
    fn modal_with_actions_shrink_wraps_and_is_stable() {
        let ctx = egui::Context::default();
        let mut heights = Vec::new();
        for i in 0..30 {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(900.0, 600.0))),
                time: Some(i as f64 * 0.1),
                focused: true,
                ..Default::default()
            };
            let mut modal_rect = Rect::NOTHING;
            let mut output = ctx.run_ui(input, |_ui| {
                let resp = crate::ui::modal_show(&ctx, "modal-small-test", 420.0, |ui| {
                    crate::ui::modal_title(ui, "解除配对", None);
                    ui.add_space(8.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new("确定要解除与「书房 MacBook」的配对吗？之前的聊天记录会保留在本机。")
                                .size(12.8)
                                .color(theme::palette().text_secondary),
                        )
                        .wrap()
                        .selectable(false),
                    );
                    let _ = crate::ui::modal_actions(ui, "取消", "解除配对", true);
                });
                modal_rect = resp.response.rect;
            });
            output.textures_delta.clear();
            heights.push(modal_rect.height());
        }
        eprintln!("small modal heights: {heights:?}");
        let last = *heights.last().unwrap();
        assert!(last < 330.0, "small modal stretched to {last}px: {heights:?}");
        assert!(
            (heights[10] - last).abs() < 2.0,
            "small modal keeps growing: {heights:?}"
        );
    }
}
