//! Small pure helpers shared across the app: local time, LAN address, file
//! name sanitising for received files, and GPUI → LanLink key mapping.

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
            return Ok(std::net::SocketAddr::new(
                std::net::IpAddr::V6(ip),
                default_port,
            ));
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
    let base = input.rsplit(|c| c == '/' || c == '\\').next().unwrap_or("");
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
// GPUI input → LanLink protocol input
// ---------------------------------------------------------------------------

/// Map a GPUI key name (`Keystroke::key`) to the protocol's physical-style
/// KeyCode. Printable keys arrive as lowercase characters; shifted symbols are
/// mapped back to their base key because the modifier travels separately.
pub fn keycode_from_key(key: &str) -> Option<KeyCode> {
    use KeyCode as C;
    let lower = key.to_ascii_lowercase();
    Some(match lower.as_str() {
        "a" => C::A,
        "b" => C::B,
        "c" => C::C,
        "d" => C::D,
        "e" => C::E,
        "f" => C::F,
        "g" => C::G,
        "h" => C::H,
        "i" => C::I,
        "j" => C::J,
        "k" => C::K,
        "l" => C::L,
        "m" => C::M,
        "n" => C::N,
        "o" => C::O,
        "p" => C::P,
        "q" => C::Q,
        "r" => C::R,
        "s" => C::S,
        "t" => C::T,
        "u" => C::U,
        "v" => C::V,
        "w" => C::W,
        "x" => C::X,
        "y" => C::Y,
        "z" => C::Z,
        "0" => C::Digit0,
        "1" => C::Digit1,
        "2" => C::Digit2,
        "3" => C::Digit3,
        "4" => C::Digit4,
        "5" => C::Digit5,
        "6" => C::Digit6,
        "7" => C::Digit7,
        "8" => C::Digit8,
        "9" => C::Digit9,
        "f1" => C::F1,
        "f2" => C::F2,
        "f3" => C::F3,
        "f4" => C::F4,
        "f5" => C::F5,
        "f6" => C::F6,
        "f7" => C::F7,
        "f8" => C::F8,
        "f9" => C::F9,
        "f10" => C::F10,
        "f11" => C::F11,
        "f12" => C::F12,
        "enter" | "return" => C::Enter,
        "escape" | "esc" => C::Escape,
        "tab" => C::Tab,
        "backspace" => C::Backspace,
        "delete" => C::Delete,
        "insert" => C::Insert,
        "home" => C::Home,
        "end" => C::End,
        "pageup" => C::PageUp,
        "pagedown" => C::PageDown,
        "up" => C::ArrowUp,
        "down" => C::ArrowDown,
        "left" => C::ArrowLeft,
        "right" => C::ArrowRight,
        "space" => C::Space,
        "minus" | "-" => C::Minus,
        "equal" | "=" => C::Equal,
        "comma" | "," => C::Comma,
        "period" | "." => C::Period,
        "slash" | "/" => C::Slash,
        "semicolon" | ";" => C::Semicolon,
        "quote" | "'" => C::Quote,
        "backquote" | "grave" | "`" => C::Backquote,
        "leftbracket" | "[" => C::BracketLeft,
        "rightbracket" | "]" => C::BracketRight,
        "backslash" | "\\" => C::Backslash,
        "capslock" => C::CapsLock,
        // Shifted variants → their base physical key; Shift is carried in
        // the KeyChord modifiers.
        "colon" | ":" => C::Semicolon,
        "plus" | "+" => C::Equal,
        "pipe" | "|" => C::Backslash,
        "question" | "?" => C::Slash,
        "exclam" | "!" => C::Digit1,
        "braceleft" | "{" => C::BracketLeft,
        "braceright" | "}" => C::BracketRight,
        _ => return None,
    })
}

/// GPUI modifiers → protocol modifiers. Cmd on macOS becomes `meta`.
pub fn protocol_modifiers(m: &gpui_kit::Modifiers) -> Modifiers {
    Modifiers {
        shift: m.shift,
        ctrl: m.control,
        alt: m.alt,
        meta: cfg!(target_os = "macos") && m.platform,
    }
}

// ---------------------------------------------------------------------------
// Remote clipboard paste
// ---------------------------------------------------------------------------

/// Largest local clipboard text accepted for one remote paste. This is much
/// smaller than the protocol message limit so a huge clipboard cannot queue
/// millions of synthetic key events or stall the UI while pasting.
pub const MAX_REMOTE_PASTE_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardPasteError {
    NoText,
    TooLarge,
    ContainsNul,
}

impl ClipboardPasteError {
    pub fn user_message(self) -> &'static str {
        match self {
            ClipboardPasteError::NoText => "剪贴板里没有可粘贴的文本",
            ClipboardPasteError::TooLarge => "剪贴板文本过大（最多 256 KB），请分段粘贴",
            ClipboardPasteError::ContainsNul => "剪贴板文本包含无法粘贴的空字符",
        }
    }
}

/// Whether a keystroke is the plain paste shortcut that bridges the
/// controller's clipboard to the remote desktop. Modified variants such as
/// Ctrl+Shift+V stay forwarded to the host, so its own clipboard remains
/// reachable through applications that support paste-as-plain-text.
pub fn is_clipboard_paste_shortcut(key: &gpui_kit::Keystroke, is_mac: bool) -> bool {
    if !key.key.eq_ignore_ascii_case("v")
        || key.modifiers.shift
        || key.modifiers.alt
        || key.modifiers.function
    {
        return false;
    }
    let (secondary, other) = if is_mac {
        (key.modifiers.platform, key.modifiers.control)
    } else {
        (key.modifiers.control, key.modifiers.platform)
    };
    secondary && !other
}

/// Validate text read from the local clipboard before sending it as a single
/// reliable `InputEvent::Text`. Whitespace is preserved verbatim.
pub fn prepare_clipboard_paste(text: Option<&str>) -> Result<String, ClipboardPasteError> {
    let text = text.ok_or(ClipboardPasteError::NoText)?;
    if text.is_empty() {
        return Err(ClipboardPasteError::NoText);
    }
    if text.len() > MAX_REMOTE_PASTE_BYTES {
        return Err(ClipboardPasteError::TooLarge);
    }
    if text.contains('\0') {
        return Err(ClipboardPasteError::ContainsNul);
    }
    Ok(text.to_string())
}

/// Convert a GPUI scroll delta into LanLink "notches" (dy > 0 scrolls up).
/// Wheel lines are already notches; pixel deltas (touchpads) use 40 px per
/// notch, matching the previous egui mapping.
pub fn wheel_notches(delta: &gpui_kit::ScrollDelta) -> (f32, f32) {
    use gpui_kit::ScrollDelta;
    match delta {
        ScrollDelta::Lines(p) => (p.x.clamp(-100.0, 100.0), p.y.clamp(-100.0, 100.0)),
        ScrollDelta::Pixels(p) => {
            let x = f32::from(p.x) / 40.0;
            let y = f32::from(p.y) / 40.0;
            (x.clamp(-100.0, 100.0), y.clamp(-100.0, 100.0))
        }
    }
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
        let tail: String = id
            .chars()
            .rev()
            .take(4)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        format!("{head}…{tail}")
    }
}

// ---------------------------------------------------------------------------
// Native file dialogs
// ---------------------------------------------------------------------------

/// Run the native multi-file picker without blocking GPUI's main thread.
/// `rfd`'s synchronous picker pumps Windows messages on the calling thread,
/// which re-enters GPUI while its `App` borrow is still active; the async
/// dialog runs the OS dialog on its own thread and resolves on the foreground
/// executor instead.
pub async fn pick_files(
    title: &str,
    start_dir: &std::path::Path,
) -> Option<Vec<std::path::PathBuf>> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
    if start_dir.is_dir() {
        dialog = dialog.set_directory(start_dir);
    }
    dialog.pick_files().await.map(|handles| {
        handles
            .into_iter()
            .map(|file| file.path().to_path_buf())
            .collect()
    })
}

/// Async folder picker counterpart of [`pick_files`].
pub async fn pick_folder(title: &str, start_dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(title);
    if start_dir.is_dir() {
        dialog = dialog.set_directory(start_dir);
    }
    dialog
        .pick_folder()
        .await
        .map(|folder| folder.path().to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_dangerous_names() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("C:\\Windows\\evil.exe"), "evil.exe");
        assert_eq!(
            sanitize_file_name("a<b>c:d\"e|f?g*h.txt"),
            "a_b_c_d_e_f_g_h.txt"
        );
        assert_eq!(sanitize_file_name("CON"), "_CON");
        assert_eq!(sanitize_file_name("con.txt"), "_con.txt");
        assert_eq!(sanitize_file_name("nul"), "_nul");
        assert_eq!(sanitize_file_name("COM1.log"), "_COM1.log");
        assert_eq!(sanitize_file_name("normal.txt."), "normal.txt");
        assert_eq!(sanitize_file_name("  "), "file");
        assert_eq!(sanitize_file_name(".."), "file");
        assert_eq!(
            sanitize_file_name("report (final).pdf"),
            "report (final).pdf"
        );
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
        assert_eq!(keycode_from_key("a"), Some(KeyCode::A));
        assert_eq!(keycode_from_key("A"), Some(KeyCode::A));
        assert_eq!(keycode_from_key("7"), Some(KeyCode::Digit7));
        assert_eq!(keycode_from_key("enter"), Some(KeyCode::Enter));
        assert_eq!(keycode_from_key("?"), Some(KeyCode::Slash));
        assert_eq!(keycode_from_key("`"), Some(KeyCode::Backquote));
        assert_eq!(keycode_from_key("["), Some(KeyCode::BracketLeft));
        assert_eq!(keycode_from_key("escape"), Some(KeyCode::Escape));
    }

    #[test]
    fn wheel_units_become_notches() {
        use gpui_kit::ScrollDelta;
        assert_eq!(
            wheel_notches(&ScrollDelta::Lines(gpui_kit::point(1.0, -3.0))),
            (1.0, -3.0)
        );
        assert_eq!(
            wheel_notches(&ScrollDelta::Pixels(gpui_kit::point(
                gpui_kit::px(40.0),
                gpui_kit::px(-80.0)
            ))),
            (1.0, -2.0)
        );
        assert_eq!(
            wheel_notches(&ScrollDelta::Lines(gpui_kit::point(0.0, 0.0))),
            (0.0, 0.0)
        );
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
        let m = gpui_kit::Modifiers {
            shift: true,
            control: true,
            alt: false,
            platform: false,
            function: false,
        };
        let p = protocol_modifiers(&m);
        assert!(p.shift && p.ctrl && !p.alt);
        assert!(!p.meta);
    }

    #[test]
    fn recognizes_plain_paste_shortcut_only() {
        let key = |s| gpui_kit::Keystroke::parse(s).expect("valid test keystroke");
        assert!(is_clipboard_paste_shortcut(&key("ctrl-v"), false));
        assert!(is_clipboard_paste_shortcut(&key("cmd-v"), true));
        assert!(!is_clipboard_paste_shortcut(&key("cmd-v"), false));
        assert!(!is_clipboard_paste_shortcut(&key("ctrl-v"), true));
        assert!(!is_clipboard_paste_shortcut(&key("ctrl-shift-v"), false));
        assert!(!is_clipboard_paste_shortcut(&key("ctrl-alt-v"), false));
        assert!(!is_clipboard_paste_shortcut(&key("v"), false));
        assert!(!is_clipboard_paste_shortcut(&key("ctrl-c"), false));
    }

    #[test]
    fn validates_remote_clipboard_text() {
        use ClipboardPasteError::*;
        assert_eq!(
            prepare_clipboard_paste(Some("你好，远端\r\n")).as_deref(),
            Ok("你好，远端\r\n")
        );
        assert_eq!(prepare_clipboard_paste(Some("   ")).as_deref(), Ok("   "));
        assert_eq!(prepare_clipboard_paste(None).unwrap_err(), NoText);
        assert_eq!(prepare_clipboard_paste(Some("")).unwrap_err(), NoText);
        assert_eq!(
            prepare_clipboard_paste(Some("a\0b")).unwrap_err(),
            ContainsNul
        );
        let fits = "x".repeat(MAX_REMOTE_PASTE_BYTES);
        assert!(prepare_clipboard_paste(Some(&fits)).is_ok());
        let too_big = "x".repeat(MAX_REMOTE_PASTE_BYTES + 1);
        assert_eq!(
            prepare_clipboard_paste(Some(&too_big)).unwrap_err(),
            TooLarge
        );
    }
}
