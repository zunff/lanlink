//! Small pure helpers shared across the app: local time, LAN address, file
//! name sanitising for received files, and egui → LanLink key mapping.

use eframe::egui;
use lanlink_core::protocol::{KeyCode, Modifiers};

// ---------------------------------------------------------------------------
// Time
// ---------------------------------------------------------------------------

/// Local wall-clock time as `HH:MM`.
pub fn local_hhmm(timestamp_ms: u64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_millis_opt(timestamp_ms as i64).single() {
        Some(dt) => dt.format("%H:%M").to_string(),
        None => "--:--".to_string(),
    }
}

/// Full local timestamp for tooltips: `2026-12-20 17:04:58`.
pub fn local_full(timestamp_ms: u64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_millis_opt(timestamp_ms as i64).single() {
        Some(dt) => dt.format("%Y-%m-%d %H:%M:%S").to_string(),
        None => String::new(),
    }
}

/// Local calendar day key (`YYYY-MM-DD`) used to place date separators.
pub fn local_date_key(timestamp_ms: u64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_millis_opt(timestamp_ms as i64).single() {
        Some(dt) => dt.format("%Y-%m-%d").to_string(),
        None => String::new(),
    }
}

/// Human date label for the separator line: 今天 / 昨天 / 12月20日 / 2025年12月20日.
pub fn date_label(timestamp_ms: u64) -> String {
    use chrono::{Datelike, Local, TimeZone};
    let Some(dt) = Local.timestamp_millis_opt(timestamp_ms as i64).single() else {
        return String::new();
    };
    let today = Local::now().date_naive();
    let day = dt.date_naive();
    if day == today {
        "今天".to_string()
    } else if Some(day) == today.pred_opt() {
        "昨天".to_string()
    } else if day.year() == today.year() {
        format!("{}月{}日", day.month(), day.day())
    } else {
        format!("{}年{}月{}日", day.year(), day.month(), day.day())
    }
}

// ---------------------------------------------------------------------------
// Network helpers
// ---------------------------------------------------------------------------

/// Best-effort LAN IPv4 address of the interface with the default route.
/// Uses a UDP `connect` (no packets are sent) so it works without internet
/// access as long as a default route exists.
pub fn local_ip() -> Option<std::net::IpAddr> {
    for target in ["8.8.8.8:80", "1.1.1.1:80", "223.5.5.5:80"] {
        if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
            if sock.connect(target).is_ok() {
                if let Ok(addr) = sock.local_addr() {
                    let ip = addr.ip();
                    if !ip.is_unspecified() && !ip.is_loopback() {
                        return Some(ip);
                    }
                }
            }
        }
    }
    None
}

/// Parse a user-entered `IP:端口` (or bare IP) into a socket address.
/// The port defaults to 47821 when omitted.
pub fn parse_manual_addr(input: &str) -> Result<std::net::SocketAddr, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("请输入对方的 IP 地址".to_string());
    }
    let default_port = lanlink_core::DEFAULT_TCP_PORT;
    if let Ok(addr) = text.parse::<std::net::SocketAddr>() {
        return Ok(addr);
    }
    // Bare IPv4 (or hostname) without a port.
    if let Ok(ip) = text.parse::<std::net::IpAddr>() {
        return Ok(std::net::SocketAddr::new(ip, default_port));
    }
    // IPv6 in brackets without a port: `[fe80::1]`.
    if let Some(inner) = text.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        if let Ok(ip) = inner.parse::<std::net::Ipv6Addr>() {
            return Ok(std::net::SocketAddr::new(std::net::IpAddr::V6(ip), default_port));
        }
    }
    // `host:port` with a non-IP host (e.g. a `.local` name).
    if let Some((host, port)) = text.rsplit_once(':') {
        if let Ok(port) = port.parse::<u16>() {
            if port == 0 {
                return Err("端口号必须在 1–65535 之间".to_string());
            }
            use std::net::ToSocketAddrs;
            if let Ok(mut addrs) = (host.trim(), port).to_socket_addrs() {
                if let Some(addr) = addrs.next() {
                    return Ok(addr);
                }
            }
        }
    }
    Err("地址格式无效，请填写类似 192.168.1.20:47821 的地址".to_string())
}

// ---------------------------------------------------------------------------
// Received file names
// ---------------------------------------------------------------------------

fn is_reserved_windows_name(stem: &str) -> bool {
    let upper = stem.trim().to_ascii_uppercase();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" => true,
        _ => {
            for prefix in ["COM", "LPT"] {
                if let Some(rest) = upper.strip_prefix(prefix) {
                    if rest.len() == 1 {
                        let c = rest.as_bytes()[0];
                        if (b'1'..=b'9').contains(&c) {
                            return true;
                        }
                    }
                }
            }
            false
        }
    }
}

/// Reduce an untrusted remote file name to a safe leaf file name that can be
/// created inside the download directory on Windows and macOS alike.
pub fn sanitize_file_name(input: &str) -> String {
    // Only ever keep the final path component (both separators are stripped).
    let base = input
        .rsplit(|c| c == '/' || c == '\\')
        .next()
        .unwrap_or("");
    let mut out = String::with_capacity(base.len());
    for ch in base.chars() {
        let bad = ch.is_control()
            || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            || ch == '\u{0}';
        out.push(if bad { '_' } else { ch });
    }
    // Windows silently drops trailing dots and spaces; do it explicitly so the
    // name we display matches the name on disk.
    while out.ends_with('.') || out.ends_with(' ') {
        out.pop();
    }
    let out = out.trim_start().to_string();
    if out.is_empty() {
        return "file".to_string();
    }
    let stem = out.split('.').next().unwrap_or("").trim();
    let out = if is_reserved_windows_name(stem) {
        format!("_{out}")
    } else {
        out
    };
    // Keep the name comfortably below filesystem limits (255 bytes is typical;
    // CJK characters are 3 bytes each in UTF-8).
    if out.len() > 180 {
        let (stem, ext) = split_name(&out);
        let mut ext = ext.to_string();
        if ext.len() > 24 {
            ext.clear();
        }
        let mut stem = stem.to_string();
        while !stem.is_empty() && stem.len() + ext.len() > 180 {
            stem.pop();
        }
        let stem = stem.trim_end_matches([' ', '.']);
        let stem = if stem.is_empty() { "file" } else { stem };
        return format!("{stem}{ext}");
    }
    out
}

/// Split `name` into (stem, ".ext"). A leading dot (dot-files) is kept in the
/// stem; a trailing dot is treated as part of the stem.
pub fn split_name(name: &str) -> (&str, &str) {
    if let Some(idx) = name.rfind('.') {
        if idx > 0 && idx + 1 < name.len() {
            return (&name[..idx], &name[idx..]);
        }
    }
    (name, "")
}

/// Pick a destination path in `dir` that collides neither with an existing
/// file nor with `.part` files nor with `taken` (paths reserved by in-flight
/// transfers).
pub fn unique_dest(
    dir: &std::path::Path,
    name: &str,
    taken: &dyn Fn(&std::path::Path) -> bool,
) -> std::path::PathBuf {
    let (stem, ext) = split_name(name);
    for n in 0..10_000u32 {
        let candidate_name = if n == 0 {
            name.to_string()
        } else {
            format!("{stem} ({n}){ext}")
        };
        let candidate = dir.join(&candidate_name);
        let part = part_path_for(&candidate);
        if !candidate.exists() && !part.exists() && !taken(&candidate) {
            return candidate;
        }
    }
    dir.join(name)
}

/// Sidecar partial file path: `<dest>.part`.
pub fn part_path_for(dest: &std::path::Path) -> std::path::PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".part");
    std::path::PathBuf::from(os)
}

// ---------------------------------------------------------------------------
// egui input → LanLink protocol input
// ---------------------------------------------------------------------------

/// Map an egui logical key to the protocol's physical-style KeyCode.
/// Shifted punctuation keys are mapped to their base key so that the host
/// receives e.g. Shift + Slash for `?` on a US layout.
pub fn keycode_from_egui(key: egui::Key) -> Option<KeyCode> {
    use egui::Key as K;
    use KeyCode as C;
    Some(match key {
        K::A => C::A,
        K::B => C::B,
        K::C => C::C,
        K::D => C::D,
        K::E => C::E,
        K::F => C::F,
        K::G => C::G,
        K::H => C::H,
        K::I => C::I,
        K::J => C::J,
        K::K => C::K,
        K::L => C::L,
        K::M => C::M,
        K::N => C::N,
        K::O => C::O,
        K::P => C::P,
        K::Q => C::Q,
        K::R => C::R,
        K::S => C::S,
        K::T => C::T,
        K::U => C::U,
        K::V => C::V,
        K::W => C::W,
        K::X => C::X,
        K::Y => C::Y,
        K::Z => C::Z,
        K::Num0 => C::Digit0,
        K::Num1 => C::Digit1,
        K::Num2 => C::Digit2,
        K::Num3 => C::Digit3,
        K::Num4 => C::Digit4,
        K::Num5 => C::Digit5,
        K::Num6 => C::Digit6,
        K::Num7 => C::Digit7,
        K::Num8 => C::Digit8,
        K::Num9 => C::Digit9,
        K::F1 => C::F1,
        K::F2 => C::F2,
        K::F3 => C::F3,
        K::F4 => C::F4,
        K::F5 => C::F5,
        K::F6 => C::F6,
        K::F7 => C::F7,
        K::F8 => C::F8,
        K::F9 => C::F9,
        K::F10 => C::F10,
        K::F11 => C::F11,
        K::F12 => C::F12,
        K::Enter => C::Enter,
        K::Escape => C::Escape,
        K::Tab => C::Tab,
        K::Backspace => C::Backspace,
        K::Delete => C::Delete,
        K::Insert => C::Insert,
        K::Home => C::Home,
        K::End => C::End,
        K::PageUp => C::PageUp,
        K::PageDown => C::PageDown,
        K::ArrowUp => C::ArrowUp,
        K::ArrowDown => C::ArrowDown,
        K::ArrowLeft => C::ArrowLeft,
        K::ArrowRight => C::ArrowRight,
        K::Space => C::Space,
        K::Minus => C::Minus,
        K::Equals => C::Equal,
        K::Comma => C::Comma,
        K::Period => C::Period,
        K::Slash => C::Slash,
        K::Semicolon => C::Semicolon,
        K::Quote => C::Quote,
        K::Backtick => C::Backquote,
        K::OpenBracket => C::BracketLeft,
        K::CloseBracket => C::BracketRight,
        K::Backslash => C::Backslash,
        K::CapsLock => C::CapsLock,
        // Shifted variants → the base physical key; the Shift modifier is
        // carried separately in the KeyChord.
        K::Colon => C::Semicolon,
        K::Plus => C::Equal,
        K::Pipe => C::Backslash,
        K::Questionmark => C::Slash,
        K::Exclamationmark => C::Digit1,
        K::OpenCurlyBracket => C::BracketLeft,
        K::CloseCurlyBracket => C::BracketRight,
        _ => return None,
    })
}

/// egui modifiers → protocol modifiers. Cmd on macOS becomes `meta`; on
/// Windows/Linux `ctrl` stays ctrl.
pub fn protocol_modifiers(m: &egui::Modifiers) -> Modifiers {
    Modifiers {
        shift: m.shift,
        ctrl: m.ctrl,
        alt: m.alt,
        meta: m.mac_cmd || m.command && !cfg!(target_os = "windows"),
    }
}

/// Convert an egui wheel delta into LanLink "notches" (dy > 0 scrolls up,
/// dx > 0 scrolls content right). Line/Page deltas are already notches; touch
/// pad points are divided by 40. Each event is clamped to ±100 notches.
pub fn wheel_notches(unit: egui::MouseWheelUnit, delta: egui::Vec2) -> (f32, f32) {
    let scale = match unit {
        egui::MouseWheelUnit::Point => 1.0 / 40.0,
        egui::MouseWheelUnit::Line | egui::MouseWheelUnit::Page => 1.0,
    };
    (
        (delta.x * scale).clamp(-100.0, 100.0),
        (delta.y * scale).clamp(-100.0, 100.0),
    )
}

/// Open a file's containing folder in the OS file manager, reporting errors
/// as a toast.
pub fn reveal_path(app: &mut crate::app::LanLinkApp, path: &std::path::Path) {
    if let Err(e) = lanlink_platform::open_in_file_manager(path) {
        app.push_toast(
            crate::app::ToastKind::Error,
            format!("无法打开文件位置：{e:#}"),
        );
    }
}

/// Shorten a device id for compact labels while keeping both ends readable.
pub fn short_id(id: &str) -> String {
    if id.chars().count() <= 10 {
        id.to_string()
    } else {
        let head: String = id.chars().take(6).collect();
        let tail: String = id.chars().rev().take(4).collect::<String>().chars().rev().collect();
        format!("{head}…{tail}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_dangerous_names() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("C:\\Windows\\evil.exe"), "evil.exe");
        assert_eq!(sanitize_file_name("a<b>c:d\"e|f?g*h.txt"), "a_b_c_d_e_f_g_h.txt");
        assert_eq!(sanitize_file_name("CON"), "_CON");
        assert_eq!(sanitize_file_name("con.txt"), "_con.txt");
        assert_eq!(sanitize_file_name("nul"), "_nul");
        assert_eq!(sanitize_file_name("COM1.log"), "_COM1.log");
        assert_eq!(sanitize_file_name("normal.txt."), "normal.txt");
        assert_eq!(sanitize_file_name("  "), "file");
        assert_eq!(sanitize_file_name(".."), "file");
        assert_eq!(sanitize_file_name("report (final).pdf"), "report (final).pdf");
    }

    #[test]
    fn splits_names() {
        assert_eq!(split_name("report.pdf"), ("report", ".pdf"));
        assert_eq!(split_name("archive.tar.gz"), ("archive.tar", ".gz"));
        assert_eq!(split_name("README"), ("README", ""));
        assert_eq!(split_name(".gitignore"), (".gitignore", ""));
    }

    #[test]
    fn parses_manual_addresses() {
        assert_eq!(
            parse_manual_addr("192.168.1.5").unwrap().port(),
            lanlink_core::DEFAULT_TCP_PORT
        );
        assert_eq!(parse_manual_addr("192.168.1.5:5000").unwrap().port(), 5000);
        assert!(parse_manual_addr("").is_err());
        assert!(parse_manual_addr("not an address").is_err());
    }

    #[test]
    fn maps_important_keys() {
        assert_eq!(keycode_from_egui(egui::Key::A), Some(KeyCode::A));
        assert_eq!(keycode_from_egui(egui::Key::Num7), Some(KeyCode::Digit7));
        assert_eq!(keycode_from_egui(egui::Key::Enter), Some(KeyCode::Enter));
        assert_eq!(keycode_from_egui(egui::Key::Questionmark), Some(KeyCode::Slash));
        assert_eq!(keycode_from_egui(egui::Key::Backtick), Some(KeyCode::Backquote));
        assert_eq!(keycode_from_egui(egui::Key::OpenBracket), Some(KeyCode::BracketLeft));
        assert_eq!(keycode_from_egui(egui::Key::Escape), Some(KeyCode::Escape));
    }

    #[test]
    fn wheel_units_become_notches() {
        use egui::{vec2, MouseWheelUnit};
        assert_eq!(wheel_notches(MouseWheelUnit::Line, vec2(1.0, -3.0)), (1.0, -3.0));
        assert_eq!(wheel_notches(MouseWheelUnit::Point, vec2(40.0, -80.0)), (1.0, -2.0));
        assert_eq!(wheel_notches(MouseWheelUnit::Page, vec2(500.0, -600.0)), (100.0, -100.0));
        assert_eq!(wheel_notches(MouseWheelUnit::Line, vec2(0.0, 0.0)), (0.0, 0.0));
    }

    #[test]
    fn sanitizes_more_reserved_and_odd_names() {
        assert_eq!(sanitize_file_name("LPT9"), "_LPT9");
        assert_eq!(sanitize_file_name("lpt1.log.txt"), "_lpt1.log.txt");
        assert_eq!(sanitize_file_name("COM0"), "COM0");
        assert_eq!(sanitize_file_name("\u{7}bell.txt"), "_bell.txt");
        assert_eq!(sanitize_file_name("a/b\\c:d"), "c_d");
        assert_eq!(sanitize_file_name("   trailing. . "), "trailing");
        assert_eq!(sanitize_file_name(".hidden"), ".hidden");
        assert_eq!(split_name("a.b.c"), ("a.b", ".c"));
    }

    #[test]
    fn protocol_modifier_mapping() {
        let m = egui::Modifiers {
            shift: true,
            ctrl: true,
            alt: false,
            mac_cmd: false,
            command: true,
        };
        let p = protocol_modifiers(&m);
        assert!(p.shift && p.ctrl && !p.alt);
        #[cfg(not(target_os = "windows"))]
        assert!(p.meta);
        #[cfg(target_os = "windows")]
        assert!(!p.meta);
    }
}
