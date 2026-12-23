#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! LanLink desktop application entry point (GPUI Kit UI).

mod app;
mod localsend_ui;
mod native;
mod remote;
mod theme;
mod transfer;
mod ui;
mod util;

use gpui_kit::*;

const WINDOW_TITLE: &str = "LanLink · 内网互联";

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            theme::install_fonts(cx);

            let app = match app::LanLinkApp::new() {
                Ok(app) => app,
                Err(e) => {
                    eprintln!("[lanlink] 启动失败：{e:#}");
                    rfd::MessageDialog::new()
                        .set_title("LanLink 启动失败")
                        .set_description(format!(
                            "LanLink 无法启动：{e}\n\n请检查数据目录（%APPDATA%\\LanLink）的读写权限后重试。"
                        ))
                        .set_level(rfd::MessageLevel::Error)
                        .show();
                    return;
                }
            };

            let options = WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(WINDOW_TITLE.into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::centered(
                    None,
                    size(px(1180.0), px(780.0)),
                    cx,
                )),
                window_min_size: Some(size(px(900.0), px(600.0))),
                app_id: Some("LanLink".into()),
                ..Default::default()
            };

            let opened = open_window(options, cx, move |window, cx| {
                cx.new(|cx| ui::AppView::new(app, window, cx))
            });
            opened.detach_and_log_err(cx);
        });
}
