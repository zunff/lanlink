//! GPUI appearance + typography glue.
//!
//! LanLink ships two Chinese font families (Noto Sans SC for UI copy and Noto
//! Serif SC for the wordmark/display moments). The rest of the visual system
//! comes from GPUI Kit's theme: one clean neutral kit theme, with a restrained
//! pine accent that keeps LanLink's identity.

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::*;
use lanlink_core::AppearanceMode;
use std::borrow::Cow;

pub const FONT_SANS: &str = "Noto Sans SC";
pub const FONT_SERIF: &str = "Noto Serif SC";
pub const FONT_MONO: &str = "Consolas";

/// Register the bundled fonts before the first window opens.
pub fn install_fonts(cx: &mut App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(include_bytes!("../assets/fonts/NotoSansSC-Regular.otf").as_slice()),
            Cow::Borrowed(include_bytes!("../assets/fonts/NotoSansSC-Medium.otf").as_slice()),
            Cow::Borrowed(include_bytes!("../assets/fonts/NotoSerifSC-SemiBold.otf").as_slice()),
        ])
        .expect("bundled fonts must load");
}

/// Resolve the saved appearance preference against the current host theme.
pub fn resolved_dark(mode: AppearanceMode, host_dark: bool) -> bool {
    match mode {
        AppearanceMode::System => host_dark,
        AppearanceMode::Light => false,
        AppearanceMode::Dark => true,
    }
}

/// Apply the current appearance to the Kit theme. Follows the OS live when the
/// preference is `System` (the caller re-invokes this after an appearance
/// change on the window).
pub fn apply(mode: AppearanceMode, host_dark: bool, cx: &mut App) {
    let dark = resolved_dark(mode, host_dark);
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    Theme::update(cx, |theme| {
        theme.font_family = FONT_SANS.into();
        theme.mono_font_family = FONT_MONO.into();
        theme.font_size = px(14.0);
        theme.radius = px(8.0);
        theme.radius_lg = px(14.0);

        // A quiet pine accent instead of the stock blue. Derived button/list
        // tokens are updated alongside `primary` so all controls agree.
        let accent: Hsla = if dark {
            rgb(0x6fa98b).into()
        } else {
            rgb(0x2f6f5e).into()
        };
        let accent_hover: Hsla = if dark {
            rgb(0x83b99d).into()
        } else {
            rgb(0x285e50).into()
        };
        let accent_active: Hsla = if dark {
            rgb(0x5c9278).into()
        } else {
            rgb(0x214e43).into()
        };
        let on_accent: Hsla = if dark {
            rgb(0x0d1a14).into()
        } else {
            rgb(0xffffff).into()
        };
        theme.primary = accent;
        theme.primary_hover = accent_hover;
        theme.primary_active = accent_active;
        theme.ring = accent;
        theme.button_primary = accent;
        theme.button_primary_hover = accent_hover;
        theme.button_primary_active = accent_active;
        theme.button_primary_foreground = on_accent;
        theme.primary_foreground = on_accent;
    });
}
