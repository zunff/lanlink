//! LanLink visual identity, second edition.
//!
//! An editorial / desktop-tool look: warm neutral paper (or ink) surfaces,
//! hairline rules instead of card stacks, a restrained single accent per
//! theme family, Noto Serif SC for display moments and Noto Sans SC for UI.
//!
//! Four theme families × light/dark = eight complete palettes. UI code never
//! hard-codes colours: it reads the active [`Palette`] through [`palette()`].
//! Appearance (`System` / `Light` / `Dark`) is supplied by user settings and
//! resolved against the host theme in [`sync`] every frame, so `System` mode
//! follows Windows / macOS appearance changes live.

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Painter,
    Pos2, Rect, Response, RichText, Stroke, Ui, Vec2,
};
use lanlink_core::AppearanceMode;
use std::cell::Cell;
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Theme families
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThemeId {
    Pine,
    Tide,
    Clay,
    Graphite,
}

impl ThemeId {
    pub const ALL: [ThemeId; 4] = [ThemeId::Pine, ThemeId::Tide, ThemeId::Clay, ThemeId::Graphite];

    /// Parse a settings theme id; unknown or empty values fall back to `pine`.
    pub fn from_id(id: &str) -> ThemeId {
        match id {
            "tide" => ThemeId::Tide,
            "clay" => ThemeId::Clay,
            "graphite" => ThemeId::Graphite,
            _ => ThemeId::Pine,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            ThemeId::Pine => "pine",
            ThemeId::Tide => "tide",
            ThemeId::Clay => "clay",
            ThemeId::Graphite => "graphite",
        }
    }

    /// Display name shown on the theme cards.
    pub fn label(self) -> &'static str {
        match self {
            ThemeId::Pine => "松烟",
            ThemeId::Tide => "海盐",
            ThemeId::Clay => "陶土",
            ThemeId::Graphite => "石墨",
        }
    }

    /// Short editorial description (material + hue).
    pub fn tagline(self) -> &'static str {
        match self {
            ThemeId::Pine => "墨绿 · 暖纸",
            ThemeId::Tide => "钢青 · 瓷白",
            ThemeId::Clay => "赭棕 · 奶油",
            ThemeId::Graphite => "墨黑 · 素灰",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            ThemeId::Pine => "松烟入纸，墨绿点缀。安静、耐看，默认主题。",
            ThemeId::Tide => "冷调瓷白与钢青灰蓝，清爽而克制。",
            ThemeId::Clay => "奶油沙色配赭陶棕，像翻一本旧书。",
            ThemeId::Graphite => "黑白灰的极简，只有墨色与留白。",
        }
    }
}

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

/// Complete colour tokens for one (family, light/dark) combination.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub theme: ThemeId,
    pub dark: bool,

    // Surfaces (from back to front)
    pub bg: Color32,
    pub sidebar: Color32,
    pub surface: Color32,
    pub raised: Color32,
    pub sunken: Color32,

    // Lines
    pub border: Color32,
    pub border_soft: Color32,
    pub border_strong: Color32,

    // Ink
    pub text: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    /// Decorative only (ticks, dots, disabled glyphs) — not for readable copy.
    pub text_faint: Color32,

    // Accent (one per family)
    pub accent: Color32,
    pub accent_hover: Color32,
    pub accent_pressed: Color32,
    /// Tinted surface for selected rows, own bubbles in dark mode, etc.
    pub accent_soft: Color32,
    /// Accent-coloured text on neutral surfaces (≥ 4.5:1).
    pub accent_text: Color32,
    /// Text/icons placed on an `accent` fill (≥ 4.5:1).
    pub on_accent: Color32,

    // Semantics (text-safe on neutral surfaces)
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    /// Reserved for semantic success-tinted surfaces (kept paired with the
    /// rest of the token set; currently unused by the screens).
    #[allow(dead_code)]
    pub success_soft: Color32,
    pub warning_soft: Color32,
    pub danger_soft: Color32,

    // Chat bubbles
    pub bubble_own: Color32,
    pub bubble_own_text: Color32,
    pub bubble_peer: Color32,
    pub bubble_peer_text: Color32,

    // Text selection
    pub selection_bg: Color32,
    pub selection_text: Color32,

    // Toasts
    pub toast_bg: Color32,
    pub toast_border: Color32,

    // Hosting banner ("being controlled")
    pub banner_bg: Color32,
    pub banner_fg: Color32,
    pub banner_secondary: Color32,
    pub banner_button_bg: Color32,
    pub banner_button_fg: Color32,

    // Overlays
    pub shadow: Color32,
    pub scrim: Color32,
    pub stage_bg: Color32,

    // Avatars: muted tones derived from the family hue; text is light.
    pub avatar_colors: [Color32; 4],
    pub avatar_text: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const fn black_alpha(a: u8) -> Color32 {
    Color32::from_black_alpha(a)
}

// ---- pine 松烟 -------------------------------------------------------------

pub static PINE_LIGHT: Palette = Palette {
    theme: ThemeId::Pine,
    dark: false,
    bg: rgb(0xF3F0E8),
    sidebar: rgb(0xECE8DE),
    surface: rgb(0xE8E4D9),
    raised: rgb(0xFBF9F4),
    sunken: rgb(0xE9E5DA),
    border: rgb(0xCFC9BA),
    border_soft: rgb(0xDED9CC),
    border_strong: rgb(0xB6AF9D),
    text: rgb(0x22271F),
    text_secondary: rgb(0x4C5448),
    text_muted: rgb(0x596155),
    text_faint: rgb(0x7F8779),
    accent: rgb(0x2F5D4E),
    accent_hover: rgb(0x264C40),
    accent_pressed: rgb(0x1D3C33),
    accent_soft: rgb(0xD9E4DA),
    accent_text: rgb(0x285546),
    on_accent: rgb(0xF7F5EF),
    success: rgb(0x2F6B4F),
    warning: rgb(0x855A16),
    danger: rgb(0x9E3A32),
    success_soft: rgb(0xDCE8DE),
    warning_soft: rgb(0xF0E6CF),
    danger_soft: rgb(0xF1DDD7),
    bubble_own: rgb(0x2F5D4E),
    bubble_own_text: rgb(0xF7F5EF),
    bubble_peer: rgb(0xE9E5DA),
    bubble_peer_text: rgb(0x22271F),
    selection_bg: rgb(0xCBDCD0),
    selection_text: rgb(0x1F2A24),
    toast_bg: rgb(0xFBF9F4),
    toast_border: rgb(0xCFC9BA),
    banner_bg: rgb(0x8C332E),
    banner_fg: rgb(0xFFF7F2),
    banner_secondary: rgb(0xF2D8CE),
    banner_button_bg: rgb(0xFCF4EE),
    banner_button_fg: rgb(0x752421),
    shadow: black_alpha(34),
    scrim: black_alpha(120),
    stage_bg: rgb(0x161A17),
    avatar_colors: [rgb(0x3F5F52), rgb(0x4C6A56), rgb(0x35544B), rgb(0x5E6B4F)],
    avatar_text: rgb(0xF7F5EF),
};

pub static PINE_DARK: Palette = Palette {
    theme: ThemeId::Pine,
    dark: true,
    bg: rgb(0x141713),
    sidebar: rgb(0x101310),
    surface: rgb(0x1C211C),
    raised: rgb(0x222722),
    sunken: rgb(0x191D18),
    border: rgb(0x343B33),
    border_soft: rgb(0x272D26),
    border_strong: rgb(0x4A5348),
    text: rgb(0xE7E4D9),
    text_secondary: rgb(0xB6B8AB),
    text_muted: rgb(0x8D9184),
    text_faint: rgb(0x6B7065),
    accent: rgb(0x8FB39C),
    accent_hover: rgb(0xA4C5B0),
    accent_pressed: rgb(0x7AA189),
    accent_soft: rgb(0x24342B),
    accent_text: rgb(0xA6CBB4),
    on_accent: rgb(0x0E1510),
    success: rgb(0x8BC4A4),
    warning: rgb(0xD8B472),
    danger: rgb(0xE2978C),
    success_soft: rgb(0x1F3328),
    warning_soft: rgb(0x362D1B),
    danger_soft: rgb(0x3A2220),
    bubble_own: rgb(0x2A4236),
    bubble_own_text: rgb(0xEEF2E8),
    bubble_peer: rgb(0x1D231D),
    bubble_peer_text: rgb(0xE7E4D9),
    selection_bg: rgb(0x32493C),
    selection_text: rgb(0xF0F3EA),
    toast_bg: rgb(0x242A24),
    toast_border: rgb(0x3A4439),
    banner_bg: rgb(0x8C332E),
    banner_fg: rgb(0xFFF7F2),
    banner_secondary: rgb(0xF2D8CE),
    banner_button_bg: rgb(0xFCF4EE),
    banner_button_fg: rgb(0x752421),
    shadow: black_alpha(120),
    scrim: black_alpha(170),
    stage_bg: rgb(0x0B0D0B),
    avatar_colors: [rgb(0x3F5F52), rgb(0x4C6A56), rgb(0x35544B), rgb(0x5E6B4F)],
    avatar_text: rgb(0xF7F5EF),
};

// ---- tide 海盐 -------------------------------------------------------------

pub static TIDE_LIGHT: Palette = Palette {
    theme: ThemeId::Tide,
    dark: false,
    bg: rgb(0xF0F3F2),
    sidebar: rgb(0xE8EDEC),
    surface: rgb(0xE1E8E6),
    raised: rgb(0xFAFCFB),
    sunken: rgb(0xE5EBE9),
    border: rgb(0xC2CECC),
    border_soft: rgb(0xD4DDDB),
    border_strong: rgb(0x9FB1AE),
    text: rgb(0x1B2628),
    text_secondary: rgb(0x435457),
    text_muted: rgb(0x526569),
    text_faint: rgb(0x7A8E92),
    accent: rgb(0x2F5C6B),
    accent_hover: rgb(0x264C59),
    accent_pressed: rgb(0x1E3D48),
    accent_soft: rgb(0xD5E3E5),
    accent_text: rgb(0x285462),
    on_accent: rgb(0xF4F8F7),
    success: rgb(0x2C6A54),
    warning: rgb(0x825A17),
    danger: rgb(0x9D3E38),
    success_soft: rgb(0xD8E8E1),
    warning_soft: rgb(0xEFE6CF),
    danger_soft: rgb(0xF1DBD8),
    bubble_own: rgb(0x2F5C6B),
    bubble_own_text: rgb(0xF4F8F7),
    bubble_peer: rgb(0xE3E9E8),
    bubble_peer_text: rgb(0x1B2628),
    selection_bg: rgb(0xC5DBDF),
    selection_text: rgb(0x142326),
    toast_bg: rgb(0xFAFCFB),
    toast_border: rgb(0xC2CECC),
    banner_bg: rgb(0x873235),
    banner_fg: rgb(0xFFF7F2),
    banner_secondary: rgb(0xF1D8D4),
    banner_button_bg: rgb(0xFCF4F0),
    banner_button_fg: rgb(0x722426),
    shadow: black_alpha(34),
    scrim: black_alpha(120),
    stage_bg: rgb(0x10171A),
    avatar_colors: [rgb(0x3F5A66), rgb(0x4C6B73), rgb(0x355360), rgb(0x5A6E7A)],
    avatar_text: rgb(0xF3F7F6),
};

pub static TIDE_DARK: Palette = Palette {
    theme: ThemeId::Tide,
    dark: true,
    bg: rgb(0x101619),
    sidebar: rgb(0x0C1214),
    surface: rgb(0x182126),
    raised: rgb(0x1D282D),
    sunken: rgb(0x141C20),
    border: rgb(0x2E3D43),
    border_soft: rgb(0x212D32),
    border_strong: rgb(0x44575E),
    text: rgb(0xE6ECEA),
    text_secondary: rgb(0xADBDBC),
    text_muted: rgb(0x849698),
    text_faint: rgb(0x62767A),
    accent: rgb(0x8FB3BA),
    accent_hover: rgb(0xA4C4CA),
    accent_pressed: rgb(0x7BA2AA),
    accent_soft: rgb(0x20343A),
    accent_text: rgb(0xA5C9CE),
    on_accent: rgb(0x0D1618),
    success: rgb(0x83C0A6),
    warning: rgb(0xD2B274),
    danger: rgb(0xE0938A),
    success_soft: rgb(0x1C322C),
    warning_soft: rgb(0x342D1D),
    danger_soft: rgb(0x382220),
    bubble_own: rgb(0x274049),
    bubble_own_text: rgb(0xEEF3F1),
    bubble_peer: rgb(0x1A2328),
    bubble_peer_text: rgb(0xE6ECEA),
    selection_bg: rgb(0x2D4951),
    selection_text: rgb(0xEEF3F1),
    toast_bg: rgb(0x1F2A2F),
    toast_border: rgb(0x34464C),
    banner_bg: rgb(0x873235),
    banner_fg: rgb(0xFFF7F2),
    banner_secondary: rgb(0xF1D8D4),
    banner_button_bg: rgb(0xFCF4F0),
    banner_button_fg: rgb(0x722426),
    shadow: black_alpha(120),
    scrim: black_alpha(170),
    stage_bg: rgb(0x080C0E),
    avatar_colors: [rgb(0x3F5A66), rgb(0x4C6B73), rgb(0x355360), rgb(0x5A6E7A)],
    avatar_text: rgb(0xF3F7F6),
};

// ---- clay 陶土 -------------------------------------------------------------

pub static CLAY_LIGHT: Palette = Palette {
    theme: ThemeId::Clay,
    dark: false,
    bg: rgb(0xF6F0E6),
    sidebar: rgb(0xF0E8DA),
    surface: rgb(0xEBE1D1),
    raised: rgb(0xFCF8F1),
    sunken: rgb(0xEFE6D7),
    border: rgb(0xD5C5AE),
    border_soft: rgb(0xE4D8C5),
    border_strong: rgb(0xB9A58A),
    text: rgb(0x2C241B),
    text_secondary: rgb(0x564838),
    text_muted: rgb(0x6E5E4B),
    text_faint: rgb(0x8C7A64),
    accent: rgb(0x964C2E),
    accent_hover: rgb(0x803F26),
    accent_pressed: rgb(0x69321E),
    accent_soft: rgb(0xF0DDD0),
    accent_text: rgb(0x854127),
    on_accent: rgb(0xFDF7EE),
    success: rgb(0x4B6B43),
    warning: rgb(0x855D17),
    danger: rgb(0x9E3B31),
    success_soft: rgb(0xDFE6D3),
    warning_soft: rgb(0xF1E5CA),
    danger_soft: rgb(0xF2DAD1),
    bubble_own: rgb(0x964C2E),
    bubble_own_text: rgb(0xFDF7EE),
    bubble_peer: rgb(0xECE1D0),
    bubble_peer_text: rgb(0x2C241B),
    selection_bg: rgb(0xEAD2C1),
    selection_text: rgb(0x32231A),
    toast_bg: rgb(0xFCF8F1),
    toast_border: rgb(0xD5C5AE),
    banner_bg: rgb(0x8A352B),
    banner_fg: rgb(0xFFF7F2),
    banner_secondary: rgb(0xF3D9CD),
    banner_button_bg: rgb(0xFDF5EE),
    banner_button_fg: rgb(0x74261F),
    shadow: black_alpha(34),
    scrim: black_alpha(120),
    stage_bg: rgb(0x19130E),
    avatar_colors: [rgb(0x8A5A3F), rgb(0x6F4A38), rgb(0x7C6349), rgb(0x92654A)],
    avatar_text: rgb(0xFBF3E8),
};

pub static CLAY_DARK: Palette = Palette {
    theme: ThemeId::Clay,
    dark: true,
    bg: rgb(0x1B1714),
    sidebar: rgb(0x161310),
    surface: rgb(0x26201B),
    raised: rgb(0x2D2620),
    sunken: rgb(0x201B17),
    border: rgb(0x453A30),
    border_soft: rgb(0x332B24),
    border_strong: rgb(0x5C4D3F),
    text: rgb(0xEFE7DA),
    text_secondary: rgb(0xC2B5A3),
    text_muted: rgb(0x9E9182),
    text_faint: rgb(0x766A5D),
    accent: rgb(0xD3A17B),
    accent_hover: rgb(0xE0B18D),
    accent_pressed: rgb(0xBF8D69),
    accent_soft: rgb(0x3A2A20),
    accent_text: rgb(0xE0B490),
    on_accent: rgb(0x1C130E),
    success: rgb(0xA4BE91),
    warning: rgb(0xD9B77A),
    danger: rgb(0xE29A8B),
    success_soft: rgb(0x283022),
    warning_soft: rgb(0x352D1F),
    danger_soft: rgb(0x3A241F),
    bubble_own: rgb(0x3E2C21),
    bubble_own_text: rgb(0xF4E9DC),
    bubble_peer: rgb(0x27211C),
    bubble_peer_text: rgb(0xEFE7DA),
    selection_bg: rgb(0x4A3527),
    selection_text: rgb(0xF4E9DC),
    toast_bg: rgb(0x2F2822),
    toast_border: rgb(0x4B3E32),
    banner_bg: rgb(0x8A352B),
    banner_fg: rgb(0xFFF7F2),
    banner_secondary: rgb(0xF3D9CD),
    banner_button_bg: rgb(0xFDF5EE),
    banner_button_fg: rgb(0x74261F),
    shadow: black_alpha(120),
    scrim: black_alpha(170),
    stage_bg: rgb(0x0D0A08),
    avatar_colors: [rgb(0x8A5A3F), rgb(0x6F4A38), rgb(0x7C6349), rgb(0x92654A)],
    avatar_text: rgb(0xFBF3E8),
};

// ---- graphite 石墨 ---------------------------------------------------------

pub static GRAPHITE_LIGHT: Palette = Palette {
    theme: ThemeId::Graphite,
    dark: false,
    bg: rgb(0xF5F4F1),
    sidebar: rgb(0xEEEDE9),
    surface: rgb(0xE8E7E2),
    raised: rgb(0xFCFBF9),
    sunken: rgb(0xECEBE6),
    border: rgb(0xCFCDC6),
    border_soft: rgb(0xDEDCD5),
    border_strong: rgb(0xA9A69D),
    text: rgb(0x1A1A18),
    text_secondary: rgb(0x484743),
    text_muted: rgb(0x5F5D58),
    text_faint: rgb(0x7E7C76),
    accent: rgb(0x232321),
    accent_hover: rgb(0x383835),
    accent_pressed: rgb(0x111110),
    accent_soft: rgb(0xE0DFDA),
    accent_text: rgb(0x2B2B28),
    on_accent: rgb(0xF8F7F3),
    success: rgb(0x3E6A4B),
    warning: rgb(0x7C5C17),
    danger: rgb(0x9C3B33),
    success_soft: rgb(0xDEE6DC),
    warning_soft: rgb(0xEFE8D2),
    danger_soft: rgb(0xF0DBD7),
    bubble_own: rgb(0x232321),
    bubble_own_text: rgb(0xF8F7F3),
    bubble_peer: rgb(0xE8E7E2),
    bubble_peer_text: rgb(0x1A1A18),
    selection_bg: rgb(0xD5D4CE),
    selection_text: rgb(0x1A1A18),
    toast_bg: rgb(0xFCFBF9),
    toast_border: rgb(0xCFCDC6),
    banner_bg: rgb(0x7E2E2B),
    banner_fg: rgb(0xFFF7F2),
    banner_secondary: rgb(0xF1D9D3),
    banner_button_bg: rgb(0xFCF4F0),
    banner_button_fg: rgb(0x6B2421),
    shadow: black_alpha(34),
    scrim: black_alpha(120),
    stage_bg: rgb(0x0E0E0D),
    avatar_colors: [rgb(0x3E4245), rgb(0x565A5E), rgb(0x2F3336), rgb(0x686C70)],
    avatar_text: rgb(0xF5F4F1),
};

pub static GRAPHITE_DARK: Palette = Palette {
    theme: ThemeId::Graphite,
    dark: true,
    bg: rgb(0x141413),
    sidebar: rgb(0x10100F),
    surface: rgb(0x1F1F1D),
    raised: rgb(0x252523),
    sunken: rgb(0x191917),
    border: rgb(0x383835),
    border_soft: rgb(0x2A2A27),
    border_strong: rgb(0x52524D),
    text: rgb(0xE9E7E1),
    text_secondary: rgb(0xB8B5AE),
    text_muted: rgb(0x99968F),
    text_faint: rgb(0x6F6C66),
    accent: rgb(0xE8E5DD),
    accent_hover: rgb(0xF5F2EA),
    accent_pressed: rgb(0xD2CEC4),
    accent_soft: rgb(0x2E2E2A),
    accent_text: rgb(0xEDEAE2),
    on_accent: rgb(0x1A1A18),
    success: rgb(0x9DBB9F),
    warning: rgb(0xD7B576),
    danger: rgb(0xE2968C),
    success_soft: rgb(0x262D26),
    warning_soft: rgb(0x332E20),
    danger_soft: rgb(0x352422),
    bubble_own: rgb(0x33332F),
    bubble_own_text: rgb(0xF1EFE9),
    bubble_peer: rgb(0x20201E),
    bubble_peer_text: rgb(0xE7E5DF),
    selection_bg: rgb(0x3C3C37),
    selection_text: rgb(0xF3F1EB),
    toast_bg: rgb(0x2A2A28),
    toast_border: rgb(0x444440),
    banner_bg: rgb(0x7E2E2B),
    banner_fg: rgb(0xFFF7F2),
    banner_secondary: rgb(0xF1D9D3),
    banner_button_bg: rgb(0xFCF4F0),
    banner_button_fg: rgb(0x6B2421),
    shadow: black_alpha(120),
    scrim: black_alpha(170),
    stage_bg: rgb(0x090909),
    avatar_colors: [rgb(0x3E4245), rgb(0x565A5E), rgb(0x2F3336), rgb(0x686C70)],
    avatar_text: rgb(0xF5F4F1),
};

/// Look up one of the eight static palettes.
pub fn palette_for(theme: ThemeId, dark: bool) -> &'static Palette {
    match (theme, dark) {
        (ThemeId::Pine, false) => &PINE_LIGHT,
        (ThemeId::Pine, true) => &PINE_DARK,
        (ThemeId::Tide, false) => &TIDE_LIGHT,
        (ThemeId::Tide, true) => &TIDE_DARK,
        (ThemeId::Clay, false) => &CLAY_LIGHT,
        (ThemeId::Clay, true) => &CLAY_DARK,
        (ThemeId::Graphite, false) => &GRAPHITE_LIGHT,
        (ThemeId::Graphite, true) => &GRAPHITE_DARK,
    }
}

/// All eight palettes, in a stable order (used by contrast unit tests and
/// debugging helpers).
#[allow(dead_code)]
pub fn all_palettes() -> [&'static Palette; 8] {
    [
        &PINE_LIGHT,
        &PINE_DARK,
        &TIDE_LIGHT,
        &TIDE_DARK,
        &CLAY_LIGHT,
        &CLAY_DARK,
        &GRAPHITE_LIGHT,
        &GRAPHITE_DARK,
    ]
}

// ---------------------------------------------------------------------------
// Active palette (thread-local; UI thread only)
// ---------------------------------------------------------------------------

thread_local! {
    static CURRENT: Cell<&'static Palette> = const { Cell::new(&PINE_LIGHT) };
}

/// The palette currently in effect on this (UI) thread.
#[inline]
pub fn palette() -> &'static Palette {
    CURRENT.with(|c| c.get())
}

/// Switch the active palette (called from [`sync`]).
pub fn set_palette(theme: ThemeId, dark: bool) {
    CURRENT.with(|c| c.set(palette_for(theme, dark)));
}

// ---------------------------------------------------------------------------
// Appearance resolution + egui style application
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppliedTheme {
    pub theme: ThemeId,
    pub dark: bool,
    pub appearance: AppearanceMode,
}

/// Which palette should be used for `appearance` given the host's current
/// theme? `System` follows `host`; when the host theme is unknown egui falls
/// back to Dark (see `egui::Options::theme`), so we do the same here.
pub fn resolve_dark(appearance: AppearanceMode, host: Option<egui::Theme>) -> bool {
    match appearance {
        AppearanceMode::Light => false,
        AppearanceMode::Dark => true,
        AppearanceMode::System => host.unwrap_or(egui::Theme::Dark) == egui::Theme::Dark,
    }
}

fn to_egui_preference(appearance: AppearanceMode) -> egui::ThemePreference {
    match appearance {
        AppearanceMode::System => egui::ThemePreference::System,
        AppearanceMode::Light => egui::ThemePreference::Light,
        AppearanceMode::Dark => egui::ThemePreference::Dark,
    }
}

/// Build the egui `Visuals` for a palette: widgets, inputs, selections,
/// scrollbars, focus rings — everything egui draws itself.
pub fn build_visuals(p: &Palette) -> egui::Visuals {
    let mut v = if p.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.dark_mode = p.dark;
    v.override_text_color = Some(p.text);
    v.weak_text_color = Some(p.text_secondary);
    v.panel_fill = p.bg;
    v.window_fill = p.raised;
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(9);
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: p.shadow,
    };
    v.window_shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: p.shadow,
    };
    v.window_highlight_topmost = true;
    v.faint_bg_color = p.surface;
    v.extreme_bg_color = p.sunken;
    v.text_edit_bg_color = Some(p.sunken);
    v.hyperlink_color = p.accent_text;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.danger;
    v.selection.bg_fill = p.selection_bg;
    // egui paints selected text with `selection.stroke.color`.
    v.selection.stroke = Stroke::new(1.0, p.selection_text);
    v.interact_cursor = Some(egui::CursorIcon::PointingHand);
    v.image_loading_spinners = false;
    v.slider_trailing_fill = true;
    v.text_cursor.stroke = Stroke::new(1.2, p.accent_text);

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.surface;
    w.noninteractive.weak_bg_fill = p.surface;
    // Also colours Panel separator lines (hairline).
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.border_soft);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.text);
    w.noninteractive.corner_radius = CornerRadius::same(7);

    w.inactive.bg_fill = p.surface;
    w.inactive.weak_bg_fill = p.raised;
    w.inactive.bg_stroke = Stroke::new(1.0, p.border);
    w.inactive.fg_stroke = Stroke::new(1.0, p.text);
    w.inactive.corner_radius = CornerRadius::same(7);
    w.inactive.expansion = 0.0;

    w.hovered.bg_fill = p.accent_soft;
    w.hovered.weak_bg_fill = p.surface;
    w.hovered.bg_stroke = Stroke::new(1.0, p.border_strong);
    w.hovered.fg_stroke = Stroke::new(1.0, p.text);
    w.hovered.corner_radius = CornerRadius::same(7);
    w.hovered.expansion = 0.0;

    w.active.bg_fill = p.accent;
    w.active.weak_bg_fill = p.accent_soft;
    w.active.bg_stroke = Stroke::new(1.0, p.accent);
    w.active.fg_stroke = Stroke::new(1.0, p.on_accent);
    w.active.corner_radius = CornerRadius::same(7);
    w.active.expansion = 0.0;

    w.open.bg_fill = p.surface;
    w.open.weak_bg_fill = p.surface;
    w.open.bg_stroke = Stroke::new(1.0, p.border_strong);
    w.open.fg_stroke = Stroke::new(1.0, p.text);
    w.open.corner_radius = CornerRadius::same(7);
    v
}

fn apply_spacing_and_type(style: &mut egui::Style) {
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size = Vec2::new(36.0, 30.0);
    style.spacing.window_margin = Margin::same(18);
    style.spacing.menu_margin = Margin::same(8);
    style.spacing.indent = 16.0;
    style.spacing.slider_width = 190.0;
    style.spacing.combo_width = 120.0;
    style.spacing.scroll = egui::style::ScrollStyle::thin();
    style.spacing.scroll.bar_width = 5.0;
    style.spacing.scroll.floating = true;
    style.interaction.selectable_labels = true;

    use egui::TextStyle;
    style.text_styles.insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
    style.text_styles.insert(TextStyle::Button, FontId::new(13.5, medium_family()));
    style.text_styles.insert(TextStyle::Small, FontId::new(11.5, FontFamily::Proportional));
    style.text_styles.insert(TextStyle::Heading, serif(22.0));
    style.text_styles.insert(TextStyle::Monospace, FontId::new(12.0, FontFamily::Monospace));
}

/// Reconcile the active palette, egui theme preference and both style slots
/// with the saved settings + host appearance. Cheap when nothing changed:
/// returns `false` without touching egui. Call from `App::logic` and
/// `App::ui` on every pass — that is what makes `System` follow host theme
/// changes live.
pub fn sync(
    ctx: &egui::Context,
    theme_id: &str,
    appearance: AppearanceMode,
    applied: &mut Option<AppliedTheme>,
) -> bool {
    let theme = ThemeId::from_id(theme_id);
    let host = ctx.system_theme();
    let dark = resolve_dark(appearance, host);
    let desired = AppliedTheme {
        theme,
        dark,
        appearance,
    };
    let want_egui_theme = if dark { egui::Theme::Dark } else { egui::Theme::Light };
    if *applied == Some(desired) && ctx.theme() == want_egui_theme {
        return false;
    }
    // Setting the preference makes `ctx.theme()` follow it (and, for System,
    // the host theme reported in RawInput every frame).
    ctx.set_theme(to_egui_preference(appearance));
    set_palette(theme, dark);
    // Prepare BOTH theme slots so whichever the host/app picks is fully
    // styled with the family's palette (System mode switches instantly).
    ctx.set_visuals_of(egui::Theme::Light, build_visuals(palette_for(theme, false)));
    ctx.set_visuals_of(egui::Theme::Dark, build_visuals(palette_for(theme, true)));
    ctx.all_styles_mut(apply_spacing_and_type);
    *applied = Some(desired);
    ctx.request_repaint();
    true
}

// ---------------------------------------------------------------------------
// Typography
// ---------------------------------------------------------------------------

const FONT_SANS_REGULAR: &[u8] = include_bytes!("../assets/fonts/NotoSansSC-Regular.otf");
const FONT_SANS_MEDIUM: &[u8] = include_bytes!("../assets/fonts/NotoSansSC-Medium.otf");
const FONT_SERIF: &[u8] = include_bytes!("../assets/fonts/NotoSerifSC-SemiBold.otf");

/// Sans Medium — labels, buttons, names.
pub fn medium_family() -> FontFamily {
    FontFamily::Name(Arc::from("lanlink-medium"))
}

/// Serif SemiBold — display only: brand, hero titles, modal titles, dates.
pub fn serif_family() -> FontFamily {
    FontFamily::Name(Arc::from("lanlink-serif"))
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, medium_family())
}

pub fn serif(size: f32) -> FontId {
    FontId::new(size, serif_family())
}

pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}

/// Install bundled fonts plus base spacing/typography. Colours are applied
/// separately by [`sync`] (so the saved theme can be honoured before the
/// first frame).
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "lanlink-sans".to_owned(),
        Arc::new(FontData::from_static(FONT_SANS_REGULAR)),
    );
    fonts.font_data.insert(
        "lanlink-sans-medium".to_owned(),
        Arc::new(FontData::from_static(FONT_SANS_MEDIUM)),
    );
    fonts.font_data.insert(
        "lanlink-serif".to_owned(),
        Arc::new(FontData::from_static(FONT_SERIF)),
    );

    let defaults = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    // Proportional: Noto Sans SC first; built-in fonts (Ubuntu, emoji, icon
    // font) remain as fallbacks for symbols.
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "lanlink-sans".to_owned());

    // Monospace keeps Hack for Latin (fingerprints line up) and falls back to
    // Noto Sans SC for CJK.
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .push("lanlink-sans".to_owned());

    // Medium sans family.
    let mut med = vec!["lanlink-sans-medium".to_owned(), "lanlink-sans".to_owned()];
    med.extend(defaults.iter().filter(|n| *n != "lanlink-sans").cloned());
    fonts.families.insert(medium_family(), med);

    // Display serif family (falls back to sans, then built-ins).
    let mut serif_family_list = vec!["lanlink-serif".to_owned(), "lanlink-sans".to_owned()];
    serif_family_list.extend(defaults.iter().filter(|n| *n != "lanlink-sans").cloned());
    fonts.families.insert(serif_family(), serif_family_list);

    ctx.set_fonts(fonts);
    ctx.all_styles_mut(apply_spacing_and_type);

    // On Windows the native title bar is driven by `crate::titlebar` through
    // `DwmSetWindowAttribute` (winit's own `SetTheme` path leaves the caption
    // stale while the window is unfocused — see titlebar.rs). Disable egui's
    // built-in window-theme sync so its late SetTheme command cannot race our
    // caption update. Other platforms keep egui's sync.
    #[cfg(target_os = "windows")]
    ctx.options_mut(|o| o.sync_window_theme = false);
}

// ---------------------------------------------------------------------------
// Text layout helpers
// ---------------------------------------------------------------------------

/// Single line of text, truncated with an ellipsis when wider than `max_width`.
pub fn truncating(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, max_width.max(4.0));
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    ui.painter().layout_job(job)
}

/// Wrapped text with an explicit maximum width.
pub fn wrapping(
    ui: &Ui,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> Arc<egui::Galley> {
    let job = egui::text::LayoutJob::simple(text.to_owned(), font, color, max_width.max(24.0));
    ui.painter().layout_job(job)
}

pub fn initials(name: &str) -> String {
    let trimmed = name.trim();
    let ch = trimmed
        .chars()
        .find(|c| !c.is_whitespace() && !c.is_control())
        .unwrap_or('?');
    if ch.is_ascii_lowercase() {
        ch.to_ascii_uppercase().to_string()
    } else {
        ch.to_string()
    }
}

fn hash_seed(seed: &str) -> u32 {
    let mut hash: u32 = 2166136261;
    for b in seed.as_bytes() {
        hash ^= *b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    hash
}

/// Muted, family-derived tile colour for an identity monogram.
pub fn avatar_color(seed: &str) -> Color32 {
    let colors = palette().avatar_colors;
    colors[(hash_seed(if seed.is_empty() { "?" } else { seed }) as usize) % colors.len()]
}

/// Paint a rounded-square monogram tile (radius ≈ 10 at 38 px) with an
/// optional small presence dot. `ring` is the surface the dot sits on.
pub fn paint_avatar(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    name: &str,
    online: Option<bool>,
    ring: Color32,
) {
    let p = palette();
    let fill = avatar_color(name);
    let rect = Rect::from_center_size(center, Vec2::splat(radius * 2.0));
    let cr = CornerRadius::same((radius * 0.52).round().clamp(4.0, 14.0) as u8);
    painter.rect_filled(rect, cr, fill);
    let galley = painter.layout_no_wrap(initials(name), medium(radius * 0.86), p.avatar_text);
    painter.galley(center - galley.size() * 0.5, galley, p.avatar_text);

    if let Some(is_online) = online {
        let dot = center + Vec2::new(radius * 0.72, radius * 0.72);
        let r = (radius * 0.24).max(2.8);
        painter.circle_filled(dot, r + 2.0, ring);
        painter.circle_filled(dot, r, if is_online { p.success } else { p.text_faint });
    }
}

// ---------------------------------------------------------------------------
// Line icons (all painted with 1.5-ish px strokes; no icon font needed)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Gear,
    Paperclip,
    Send,
    Monitor,
    Sun,
    Moon,
    Auto,
    Check,
    Close,
}

/// Draw a small line icon centred at `center` inside a `size`×`size` box.
pub fn paint_icon(painter: &Painter, center: Pos2, icon: Icon, color: Color32, size: f32) {
    let s = size;
    let stroke = Stroke::new((s * 0.092).clamp(1.25, 1.9), color);
    let pt = |x: f32, y: f32| Pos2::new(center.x + x * s, center.y + y * s);
    let path = |pts: &[(f32, f32)]| -> Vec<Pos2> { pts.iter().map(|(x, y)| pt(*x, *y)).collect() };
    let tau = std::f32::consts::TAU;
    match icon {
        Icon::Send => {
            painter.line_segment([pt(0.0, 0.36), pt(0.0, -0.34)], stroke);
            painter.line(path(&[(-0.24, -0.10), (0.0, -0.36), (0.24, -0.10)]), stroke);
        }
        Icon::Gear => {
            painter.circle_stroke(center, s * 0.19, stroke);
            for i in 0..8 {
                let a = i as f32 * tau / 8.0 + 0.39;
                let dir = Vec2::new(a.cos(), a.sin());
                painter.line_segment([center + dir * s * 0.30, center + dir * s * 0.42], stroke);
            }
        }
        Icon::Paperclip => {
            painter.line(
                path(&[
                    (0.22, 0.20),
                    (0.22, -0.25),
                    (0.11, -0.37),
                    (-0.04, -0.37),
                    (-0.15, -0.26),
                    (-0.15, 0.23),
                    (-0.06, 0.35),
                    (0.07, 0.35),
                    (0.18, 0.26),
                    (0.18, -0.12),
                    (0.10, -0.21),
                    (0.02, -0.21),
                    (-0.03, -0.15),
                    (-0.03, 0.16),
                ]),
                stroke,
            );
        }
        Icon::Monitor => {
            painter.rect_stroke(
                Rect::from_center_size(pt(0.0, -0.09), Vec2::new(s * 0.78, s * 0.56)),
                CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([pt(0.0, 0.19), pt(0.0, 0.34)], stroke);
            painter.line_segment([pt(-0.22, 0.36), pt(0.22, 0.36)], stroke);
        }
        Icon::Sun => {
            painter.circle_stroke(center, s * 0.16, stroke);
            for i in 0..8 {
                let a = i as f32 * tau / 8.0;
                let dir = Vec2::new(a.cos(), a.sin());
                painter.line_segment([center + dir * s * 0.28, center + dir * s * 0.41], stroke);
            }
        }
        Icon::Moon => {
            // Crescent: outer arc + inner arc (cut-out).
            let mut pts: Vec<Pos2> = Vec::new();
            let start = 0.74_f32;
            let outer_r = s * 0.34;
            for k in 0..=26 {
                let t = start + (tau - 2.0 * start) * (k as f32 / 26.0);
                pts.push(center + Vec2::new(t.cos(), t.sin()) * outer_r);
            }
            let inner_c = center + Vec2::new(s * 0.15, -s * 0.03);
            let inner_r = s * 0.29;
            for k in 0..=22 {
                let t = (tau - start) - (tau - 2.0 * start) * (k as f32 / 22.0);
                pts.push(inner_c + Vec2::new(t.cos(), t.sin()) * inner_r);
            }
            painter.line(pts, stroke);
        }
        Icon::Auto => {
            painter.circle_stroke(center, s * 0.30, stroke);
            let mut pts: Vec<Pos2> = Vec::new();
            for k in 0..=16 {
                let t = std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * (k as f32 / 16.0);
                pts.push(center + Vec2::new(t.cos(), t.sin()) * (s * 0.255));
            }
            pts.push(center);
            painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        Icon::Check => {
            painter.line(path(&[(-0.27, 0.02), (-0.08, 0.22), (0.28, -0.22)]), stroke);
        }
        Icon::Close => {
            painter.line_segment([pt(-0.24, -0.24), pt(0.24, 0.24)], stroke);
            painter.line_segment([pt(0.24, -0.24), pt(-0.24, 0.24)], stroke);
        }
    }
}

// ---------------------------------------------------------------------------
// Surfaces, tags, buttons
// ---------------------------------------------------------------------------

/// Small neutral tag (e.g. 私聊 / 群聊 / 可控制).
pub fn chip(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> Response {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(5)
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).font(medium(10.0)).color(fg))
                    .selectable(false)
                    .extend(),
            )
        })
        .response
}

#[derive(Clone, Copy)]
pub struct ButtonPalette {
    pub fill: Color32,
    pub hover: Color32,
    pub active: Color32,
    pub fg: Color32,
    pub hover_fg: Color32,
    pub stroke: Color32,
}

pub fn primary_palette() -> ButtonPalette {
    let p = palette();
    ButtonPalette {
        fill: p.accent,
        hover: p.accent_hover,
        active: p.accent_pressed,
        fg: p.on_accent,
        hover_fg: p.on_accent,
        stroke: Color32::TRANSPARENT,
    }
}

/// Quiet outline button: transparent fill, hairline border.
pub fn secondary_palette() -> ButtonPalette {
    let p = palette();
    ButtonPalette {
        fill: Color32::TRANSPARENT,
        hover: p.surface,
        active: p.accent_soft,
        fg: p.text,
        hover_fg: p.text,
        stroke: p.border,
    }
}

/// Destructive action without a loud red slab: outline + danger ink.
pub fn danger_palette() -> ButtonPalette {
    let p = palette();
    ButtonPalette {
        fill: Color32::TRANSPARENT,
        hover: p.danger_soft,
        active: p.danger_soft,
        fg: p.danger,
        hover_fg: p.danger,
        stroke: p.danger,
    }
}

/// Borderless quiet button (toolbar / header actions).
pub fn ghost_palette() -> ButtonPalette {
    let p = palette();
    ButtonPalette {
        fill: Color32::TRANSPARENT,
        hover: p.surface,
        active: p.accent_soft,
        fg: p.text_secondary,
        hover_fg: p.text,
        stroke: Color32::TRANSPARENT,
    }
}

/// Build an egui `Button` whose fill/hover/press states follow a palette.
pub fn button(ui: &mut Ui, label: impl Into<egui::WidgetText>, palette: ButtonPalette) -> Response {
    let label: egui::WidgetText = label.into();
    let hover_fg = palette.hover_fg;
    let fg = palette.fg;
    let stroke = palette.stroke;
    let min = Vec2::new(0.0, 32.0);
    ui.scope(|ui| {
        let w = &mut ui.style_mut().visuals.widgets;
        w.inactive.weak_bg_fill = palette.fill;
        w.inactive.bg_fill = palette.fill;
        w.inactive.bg_stroke = Stroke::new(1.0, stroke);
        w.inactive.fg_stroke = Stroke::new(1.0, fg);
        w.inactive.corner_radius = CornerRadius::same(7);

        w.hovered.weak_bg_fill = palette.hover;
        w.hovered.bg_fill = palette.hover;
        w.hovered.bg_stroke = Stroke::new(
            1.0,
            if palette.stroke == Color32::TRANSPARENT {
                Color32::TRANSPARENT
            } else {
                palette.hover_fg.gamma_multiply(0.6)
            },
        );
        w.hovered.fg_stroke = Stroke::new(1.0, hover_fg);
        w.hovered.corner_radius = CornerRadius::same(7);

        w.active.weak_bg_fill = palette.active;
        w.active.bg_fill = palette.active;
        w.active.bg_stroke = Stroke::new(1.0, palette.active);
        w.active.fg_stroke = Stroke::new(1.0, hover_fg);
        w.active.corner_radius = CornerRadius::same(7);

        ui.add(egui::Button::new(label).min_size(min).corner_radius(7))
    })
    .inner
}

/// Compact text button (复制 / ＋ 新群聊 / × ...).
pub fn tiny_button(ui: &mut Ui, label: &str, active: bool) -> Response {
    let p = palette();
    let fg = if active { p.accent_text } else { p.text_muted };
    ui.scope(|ui| {
        let w = &mut ui.style_mut().visuals.widgets;
        w.inactive.weak_bg_fill = Color32::TRANSPARENT;
        w.inactive.bg_fill = Color32::TRANSPARENT;
        w.inactive.bg_stroke = Stroke::new(1.0, Color32::TRANSPARENT);
        w.inactive.fg_stroke = Stroke::new(1.0, fg);
        w.hovered.weak_bg_fill = p.surface;
        w.hovered.bg_fill = p.surface;
        w.hovered.bg_stroke = Stroke::new(1.0, Color32::TRANSPARENT);
        w.hovered.fg_stroke = Stroke::new(1.0, p.text);
        w.active.weak_bg_fill = p.accent_soft;
        w.active.bg_fill = p.accent_soft;
        w.active.bg_stroke = Stroke::new(1.0, Color32::TRANSPARENT);
        w.active.fg_stroke = Stroke::new(1.0, p.text);
        ui.spacing_mut().button_padding = Vec2::new(6.0, 3.0);
        ui.add(
            egui::Button::new(RichText::new(label).size(11.5).color(fg))
                .frame(true)
                .corner_radius(5),
        )
    })
    .inner
}

/// Fully custom-painted text button for row actions and other tight spots.
pub fn painted_button(
    ui: &Ui,
    rect: Rect,
    id: egui::Id,
    label: &str,
    pal: ButtonPalette,
    font_size: f32,
) -> Response {
    painted_button_ex(ui, rect, id, label, None, pal, font_size, true)
}

/// Custom-painted button with a leading line icon.
pub fn painted_button_icon(
    ui: &Ui,
    rect: Rect,
    id: egui::Id,
    label: &str,
    icon: Icon,
    pal: ButtonPalette,
    font_size: f32,
) -> Response {
    painted_button_ex(ui, rect, id, label, Some(icon), pal, font_size, true)
}

/// Full control: optional leading icon, explicit enabled state. AccessKit sees
/// a `Button` with exactly `label` as its name.
pub fn painted_button_ex(
    ui: &Ui,
    rect: Rect,
    id: egui::Id,
    label: &str,
    icon: Option<Icon>,
    pal: ButtonPalette,
    font_size: f32,
    enabled: bool,
) -> Response {
    let resp = ui.interact(rect, id, egui::Sense::click());
    let painter = ui.painter_at(rect);
    let pressed = enabled && resp.is_pointer_button_down_on();
    let hovered = enabled && resp.hovered();
    let (fill, fg, stroke) = if !enabled {
        (Color32::TRANSPARENT, palette().text_faint, Color32::TRANSPARENT)
    } else if pressed {
        (pal.active, pal.hover_fg, pal.active)
    } else if hovered {
        (
            pal.hover,
            pal.hover_fg,
            if pal.stroke == Color32::TRANSPARENT {
                Color32::TRANSPARENT
            } else {
                pal.hover_fg.gamma_multiply(0.55)
            },
        )
    } else {
        (pal.fill, pal.fg, pal.stroke)
    };
    let radius = CornerRadius::same(7);
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, radius, fill);
    }
    if stroke != Color32::TRANSPARENT {
        painter.rect_stroke(rect, radius, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
    }
    let font = medium(font_size);
    let text_g = painter.layout_no_wrap(label.to_owned(), font, fg);
    match icon {
        Some(ic) => {
            let isz = (font_size * 1.12).max(13.0);
            let gap = 5.0;
            let total = isz + gap + text_g.size().x;
            let left = rect.center().x - total * 0.5;
            paint_icon(&painter, Pos2::new(left + isz * 0.5, rect.center().y), ic, fg, isz);
            painter.galley(
                Pos2::new(left + isz + gap, rect.center().y - text_g.size().y * 0.5),
                text_g,
                fg,
            );
        }
        None => {
            painter.galley(rect.center() - text_g.size() * 0.5, text_g, fg);
        }
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if enabled {
        resp
    } else {
        // Disabled controls still report a rect but no pointer affordance.
        resp
    }
}

/// Square icon-only button with an accessible label.
pub fn icon_button(
    ui: &Ui,
    rect: Rect,
    id: egui::Id,
    icon: Icon,
    a11y_label: &str,
    pal: ButtonPalette,
    icon_size: f32,
) -> Response {
    let resp = ui.interact(rect, id, egui::Sense::click());
    let painter = ui.painter_at(rect);
    let pressed = resp.is_pointer_button_down_on();
    let hovered = resp.hovered();
    let (fill, fg, stroke) = if pressed {
        (pal.active, pal.hover_fg, pal.stroke)
    } else if hovered {
        (pal.hover, pal.hover_fg, pal.stroke)
    } else {
        (pal.fill, pal.fg, pal.stroke)
    };
    let radius = CornerRadius::same(7);
    if fill != Color32::TRANSPARENT {
        painter.rect_filled(rect, radius, fill);
    }
    if stroke != Color32::TRANSPARENT {
        painter.rect_stroke(rect, radius, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
    }
    paint_icon(&painter, rect.center(), icon, fg, icon_size);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, a11y_label));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Hairline divider across the available width.
pub fn divider(ui: &mut Ui) {
    let p = palette();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, p.border_soft);
}

/// Small rotating dot spinner for pending pairing / connecting states.
pub fn paint_spinner(painter: &Painter, center: Pos2, radius: f32, time: f32, color: Color32) {
    let n = 10usize;
    for i in 0..n {
        let angle = (i as f32 / n as f32) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let p = center + Vec2::new(angle.cos(), angle.sin()) * radius;
        let phase = (time * 1.7 - i as f32 / n as f32).rem_euclid(1.0);
        let alpha = (36.0 + 219.0 * phase) as u8;
        painter.circle_filled(
            p,
            1.8,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha),
        );
    }
}

// `paint_avatar` above is used for identity tiles; `RichText` etc. are
// re-exported through `eframe::egui` at the call sites.

// ---------------------------------------------------------------------------
// Tests: contrast guarantees + appearance/theme resolution
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn srgb_lin(c: u8) -> f32 {
        let c = c as f32 / 255.0;
        if c <= 0.03928 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn luminance(c: Color32) -> f32 {
        0.2126 * srgb_lin(c.r()) + 0.7152 * srgb_lin(c.g()) + 0.0722 * srgb_lin(c.b())
    }

    /// WCAG 2.1 contrast ratio between two opaque colours.
    pub fn contrast(a: Color32, b: Color32) -> f32 {
        let la = luminance(a);
        let lb = luminance(b);
        let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    const BODY: f32 = 7.0;
    const AA: f32 = 4.5;

    #[test]
    fn palettes_cover_all_families_and_modes() {
        let all = all_palettes();
        assert_eq!(all.len(), 8);
        for id in ThemeId::ALL {
            let light = palette_for(id, false);
            let dark = palette_for(id, true);
            assert!(!light.dark && dark.dark);
            assert_eq!(light.theme, id);
            assert_eq!(dark.theme, id);
            // Each palette must be distinct from every other.
            for other in all.iter() {
                if other.theme == id && other.dark == light.dark {
                    continue;
                }
                assert_ne!(other.bg, light.bg, "duplicate bg for {id:?}");
            }
        }
        // Every theme id in core is known to us.
        for id in lanlink_core::THEME_IDS {
            assert_eq!(ThemeId::from_id(id).id(), id);
        }
    }

    #[test]
    fn unknown_theme_falls_back_to_pine() {
        assert_eq!(ThemeId::from_id(""), ThemeId::Pine);
        assert_eq!(ThemeId::from_id("unknown"), ThemeId::Pine);
        assert_eq!(ThemeId::from_id("PINE"), ThemeId::Pine);
        assert_eq!(ThemeId::from_id(lanlink_core::DEFAULT_THEME_ID), ThemeId::Pine);
        assert_eq!(ThemeId::from_id("tide"), ThemeId::Tide);
        assert_eq!(ThemeId::from_id("clay"), ThemeId::Clay);
        assert_eq!(ThemeId::from_id("graphite"), ThemeId::Graphite);
        assert_eq!(ThemeId::from_id("nope").id(), "pine");
    }

    #[test]
    fn contrast_body_and_secondary_text() {
        for p in all_palettes() {
            let tag = format!("{:?}/{}", p.theme, if p.dark { "dark" } else { "light" });
            for (i, base) in [p.bg, p.sidebar, p.surface, p.raised, p.sunken].iter().enumerate() {
                assert!(
                    contrast(p.text, *base) >= BODY,
                    "{tag}: body text on surface {i} = {:.2}",
                    contrast(p.text, *base)
                );
            }
            for (i, base) in [p.bg, p.sidebar, p.surface, p.raised].iter().enumerate() {
                assert!(
                    contrast(p.text_secondary, *base) >= AA,
                    "{tag}: secondary on surface {i} = {:.2}",
                    contrast(p.text_secondary, *base)
                );
                assert!(
                    contrast(p.text_muted, *base) >= AA,
                    "{tag}: muted on surface {i} = {:.2}",
                    contrast(p.text_muted, *base)
                );
                assert!(
                    contrast(p.accent_text, *base) >= AA,
                    "{tag}: accent_text on surface {i} = {:.2}",
                    contrast(p.accent_text, *base)
                );
            }
            // Hints may sit on the sunken input surface.
            assert!(
                contrast(p.text_muted, p.sunken) >= AA,
                "{tag}: muted on sunken = {:.2}",
                contrast(p.text_muted, p.sunken)
            );
        }
    }

    #[test]
    fn contrast_buttons_and_accents() {
        for p in all_palettes() {
            let tag = format!("{:?}/{}", p.theme, if p.dark { "dark" } else { "light" });
            for (name, fill) in [
                ("accent", p.accent),
                ("accent_hover", p.accent_hover),
                ("accent_pressed", p.accent_pressed),
            ] {
                assert!(
                    contrast(p.on_accent, fill) >= AA,
                    "{tag}: on_accent on {name} = {:.2}",
                    contrast(p.on_accent, fill)
                );
            }
            assert!(
                contrast(p.text, p.accent_soft) >= AA,
                "{tag}: text on accent_soft = {:.2}",
                contrast(p.text, p.accent_soft)
            );
            assert!(
                contrast(p.accent_text, p.accent_soft) >= AA,
                "{tag}: accent_text on accent_soft = {:.2}",
                contrast(p.accent_text, p.accent_soft)
            );
            assert!(
                contrast(p.accent_text, p.on_accent) >= AA,
                "{tag}: accent_text on on_accent = {:.2}",
                contrast(p.accent_text, p.on_accent)
            );
            assert!(
                contrast(p.accent, p.raised) >= 3.0,
                "{tag}: accent vs raised (focus ring) = {:.2}",
                contrast(p.accent, p.raised)
            );
        }
    }

    #[test]
    fn contrast_chat_bubbles_and_selection() {
        for p in all_palettes() {
            let tag = format!("{:?}/{}", p.theme, if p.dark { "dark" } else { "light" });
            assert!(
                contrast(p.bubble_own_text, p.bubble_own) >= AA,
                "{tag}: own bubble text = {:.2}",
                contrast(p.bubble_own_text, p.bubble_own)
            );
            assert!(
                contrast(p.bubble_peer_text, p.bubble_peer) >= BODY,
                "{tag}: peer bubble text = {:.2}",
                contrast(p.bubble_peer_text, p.bubble_peer)
            );
            assert!(
                contrast(p.bubble_peer_text, p.bg) >= AA,
                "{tag}: peer bubble text vs bg = {:.2}",
                contrast(p.bubble_peer_text, p.bg)
            );
            assert!(
                contrast(p.selection_text, p.selection_bg) >= AA,
                "{tag}: selection text = {:.2}",
                contrast(p.selection_text, p.selection_bg)
            );
            assert!(
                contrast(p.text, p.selection_bg) >= AA,
                "{tag}: body text on selection = {:.2}",
                contrast(p.text, p.selection_bg)
            );
            assert!(
                contrast(p.text_secondary, p.selection_bg) >= AA,
                "{tag}: secondary text on selection = {:.2}",
                contrast(p.text_secondary, p.selection_bg)
            );
        }
    }

    #[test]
    fn contrast_semantics_toast_banner_avatars() {
        for p in all_palettes() {
            let tag = format!("{:?}/{}", p.theme, if p.dark { "dark" } else { "light" });
            for (name, c) in [
                ("success", p.success),
                ("warning", p.warning),
                ("danger", p.danger),
            ] {
                for (bn, base) in [("bg", p.bg), ("sidebar", p.sidebar), ("raised", p.raised), ("toast", p.toast_bg)] {
                    assert!(
                        contrast(c, base) >= AA,
                        "{tag}: {name} on {bn} = {:.2}",
                        contrast(c, base)
                    );
                }
            }
            for (name, c) in [("text", p.text), ("secondary", p.text_secondary), ("muted", p.text_muted)] {
                assert!(
                    contrast(c, p.toast_bg) >= AA,
                    "{tag}: {name} on toast = {:.2}",
                    contrast(c, p.toast_bg)
                );
            }
            for (name, c) in [("success", p.success), ("warning", p.warning), ("danger", p.danger)] {
                let soft = match name {
                    "success" => p.success_soft,
                    "warning" => p.warning_soft,
                    _ => p.danger_soft,
                };
                assert!(
                    contrast(c, soft) >= AA,
                    "{tag}: {name} on {name}_soft = {:.2}",
                    contrast(c, soft)
                );
            }
            // Hosting banner: white-ish ink on deep red, plus its button.
            assert!(
                contrast(p.banner_fg, p.banner_bg) >= BODY,
                "{tag}: banner fg = {:.2}",
                contrast(p.banner_fg, p.banner_bg)
            );
            assert!(
                contrast(p.banner_secondary, p.banner_bg) >= AA,
                "{tag}: banner secondary = {:.2}",
                contrast(p.banner_secondary, p.banner_bg)
            );
            assert!(
                contrast(p.banner_button_fg, p.banner_button_bg) >= AA,
                "{tag}: banner button = {:.2}",
                contrast(p.banner_button_fg, p.banner_button_bg)
            );
            // Monogram initials on every tile tone.
            for (i, tile) in p.avatar_colors.iter().enumerate() {
                assert!(
                    contrast(p.avatar_text, *tile) >= AA,
                    "{tag}: avatar text on tone {i} = {:.2}",
                    contrast(p.avatar_text, *tile)
                );
            }
        }
    }

    #[test]
    fn appearance_resolution_follows_host() {
        use egui::Theme::{Dark, Light};
        // Explicit overrides win over the host.
        assert!(!resolve_dark(AppearanceMode::Light, Some(Dark)));
        assert!(!resolve_dark(AppearanceMode::Light, Some(Light)));
        assert!(resolve_dark(AppearanceMode::Dark, Some(Light)));
        assert!(resolve_dark(AppearanceMode::Dark, Some(Dark)));
        // System follows the host theme live.
        assert!(resolve_dark(AppearanceMode::System, Some(Dark)));
        assert!(!resolve_dark(AppearanceMode::System, Some(Light)));
        // Unknown host theme: egui's fallback is Dark, so System → dark.
        assert!(resolve_dark(AppearanceMode::System, None));
        // Default settings resolve to pine + System (→ host).
        let s = lanlink_core::Settings::default();
        assert_eq!(ThemeId::from_id(&s.theme), ThemeId::Pine);
        assert_eq!(s.appearance, AppearanceMode::System);
    }

    #[test]
    fn palette_switch_updates_thread_local() {
        // Serialise with other tests that might touch the thread-local by
        // keeping this self-contained: restore Pine Light at the end.
        set_palette(ThemeId::Clay, true);
        assert_eq!(palette().theme, ThemeId::Clay);
        assert!(palette().dark);
        set_palette(ThemeId::Tide, false);
        assert_eq!(palette().theme, ThemeId::Tide);
        assert!(!palette().dark);
        set_palette(ThemeId::Pine, false);
        assert_eq!(palette().theme, ThemeId::Pine);
    }
}

