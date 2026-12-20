#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
// egui 0.38 deprecates `Id::new` in favour of globally unique ids; for our
// long-lived, stable widget/modals ids the plain constructor is still the
// clearest tool, so silence the deprecation noise crate-wide.
#![allow(deprecated)]
//! LanLink desktop application entry point.

mod app;
mod remote;
mod remote_ui;
mod theme;
mod titlebar;
mod transfer;
mod transfer_ui;
mod transfer_ui_impl;
mod ui;
mod util;

use eframe::egui;

const WINDOW_TITLE: &str = "LanLink · 内网互联";

fn app_icon() -> egui::IconData {
    // Procedurally-drawn stamp mark: the default "pine" accent tile with two
    // fine interlocking rings in on-accent paper white. No glow, no gradient.
    let size: u32 = 64;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let r = 16.0_f32;
    let half = size as f32 / 2.0;
    let (tile, ink) = ([47.0_f32, 93.0, 78.0], [247.0_f32, 245.0, 239.0]);
    for y in 0..size {
        for x in 0..size {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            // Signed distance to a rounded square.
            let qx = (px - half).abs() - (half - r);
            let qy = (py - half).abs() - (half - r);
            let outside =
                (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
            let alpha = (0.5 - outside).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let mut c = tile;
            // Interlocking rings at (24.5, 32) and (39.5, 32), 1.8 px stroke.
            let d1 = ((px - 24.5).powi(2) + (py - 32.0).powi(2)).sqrt();
            let d2 = ((px - 39.5).powi(2) + (py - 32.0).powi(2)).sqrt();
            let ring = ((d1 - 9.4).abs() - 1.35).max((d2 - 9.4).abs() - 1.35);
            let ring_a = (0.5 - ring).clamp(0.0, 1.0);
            if ring_a > 0.0 {
                c = [
                    tile[0] + (ink[0] - tile[0]) * ring_a,
                    tile[1] + (ink[1] - tile[1]) * ring_a,
                    tile[2] + (ink[2] - tile[2]) * ring_a,
                ];
            }
            let i = ((y * size + x) * 4) as usize;
            rgba[i] = c[0] as u8;
            rgba[i + 1] = c[1] as u8;
            rgba[i + 2] = c[2] as u8;
            rgba[i + 3] = (alpha * 255.0) as u8;
        }
    }
    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(WINDOW_TITLE)
            .with_app_id("LanLink")
            .with_inner_size([1180.0, 780.0])
            .with_min_inner_size([900.0, 600.0])
            .with_resizable(true)
            .with_icon(app_icon()),
        centered: true,
        ..Default::default()
    };

    let result = eframe::run_native(
        WINDOW_TITLE,
        options,
        Box::new(|cc| {
            let app = app::LanLinkApp::new(cc).map_err(|e| format!("{e:#}"))?;
            Ok(Box::new(app))
        }),
    );

    if let Err(e) = &result {
        eprintln!("[lanlink] 启动失败：{e}");
        rfd::MessageDialog::new()
            .set_title("LanLink 启动失败")
            .set_description(format!(
                "LanLink 无法启动：{e}\n\n请检查数据目录（%APPDATA%\\LanLink）的读写权限后重试。"
            ))
            .set_level(rfd::MessageLevel::Error)
            .show();
    }
    result
}
