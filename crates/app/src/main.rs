#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! LanLink desktop application entry point (GPUI Kit UI).

mod app;
mod localsend_ui;
mod native;
mod remote;
#[cfg(target_os = "windows")]
mod single_instance;
mod theme;
mod transfer;
#[cfg(target_os = "windows")]
mod tray;
mod ui;
mod util;

use gpui_kit::*;

const WINDOW_TITLE: &str = "LanLink · 内网互联";

fn main() {
    // 已有实例（包括缩到托盘的）时，只把它叫回前台然后退出，避免第二个进程抢端口。
    #[cfg(target_os = "windows")]
    let _single_instance =
        if cfg!(debug_assertions) && std::env::var_os("LANLINK_ALLOW_MULTI").is_some() {
            // Development-only escape hatch used by scripts/dev-two-instances.ps1
            // so two local profiles can be tested against each other. Release
            // builds always enforce the single-instance guard.
            None
        } else {
            match single_instance::acquire_or_activate_existing() {
                Ok(Some(guard)) => Some(guard),
                Ok(None) => return,
                Err(error) => {
                    eprintln!("[lanlink] 单实例检查失败，继续启动：{error}");
                    None
                }
            }
        };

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
