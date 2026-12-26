//! Host permission / privilege introspection and prompts.
//!
//! * Windows: no screen-recording or accessibility gate exists for normal
//!   desktop apps, so those two fields are `None`. `elevated` reports whether
//!   the current process token is elevated (UAC "Run as administrator").
//! * macOS: `screen_recording` (CoreGraphics preflight) and `accessibility`
//!   (`AXIsProcessTrusted`) are reported; `elevated` is not meaningful and is
//!   `None`. `request_permissions()` asks the system to show the prompts.
//! * Other platforms: all fields are `None`, `request_permissions()` is a no-op.

use anyhow::Result;

/// Permission / privilege snapshot for the current process.
///
/// `None` means "not applicable / not known on this platform", never "denied".
#[derive(Clone, Debug, Default)]
pub struct PermissionStatus {
    /// macOS: screen-recording permission. Windows: `None` (always allowed).
    pub screen_recording: Option<bool>,
    /// macOS: Accessibility (AX) trust, needed for synthetic input.
    /// Windows: `None` (synthetic input works without a permission grant).
    pub accessibility: Option<bool>,
    /// Windows: whether the process token is elevated (administrator).
    /// macOS: `None`.
    pub elevated: Option<bool>,
}

impl PermissionStatus {
    /// Whether either macOS privacy gate is explicitly known to be closed.
    /// `None` means "not applicable / unknown", so Windows never triggers the
    /// macOS onboarding guide.
    pub fn needs_onboarding(&self) -> bool {
        self.screen_recording == Some(false) || self.accessibility == Some(false)
    }

    /// Capture is allowed when the platform has no gate (`None`) or the macOS
    /// Screen Recording switch is on.
    pub fn can_capture_screen(&self) -> bool {
        self.screen_recording != Some(false)
    }

    /// Input injection is allowed when the platform has no gate (`None`) or
    /// the macOS Accessibility switch is on.
    pub fn can_inject_input(&self) -> bool {
        self.accessibility != Some(false)
    }
}

/// A macOS privacy permission shown in LanLink's onboarding / settings UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PermissionKind {
    ScreenRecording,
    Accessibility,
    LocalNetwork,
}

/// Must match `CFBundleIdentifier` in `packaging/macos/Info.plist`. TCC grants
/// and `tccutil reset` are scoped to this bundle identifier.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const MACOS_BUNDLE_ID: &str = "com.lanlink.desktop";

/// TCC service names accepted by `tccutil reset` for the two privacy gates
/// LanLink uses. Keep these exact: `ScreenCapture` is not a typo for the
/// `screencapture` command.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const TCC_RESET_SERVICES: [&str; 2] = ["ScreenCapture", "Accessibility"];

impl PermissionKind {
    pub fn label(self) -> &'static str {
        match self {
            PermissionKind::ScreenRecording => "屏幕录制",
            PermissionKind::Accessibility => "辅助功能",
            PermissionKind::LocalNetwork => "本地网络",
        }
    }
}

/// System Settings deep link used by the macOS launcher. Kept outside the
/// `cfg(target_os = "macos")` block so its exact anchors are covered by unit
/// tests on every host.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn permission_settings_url(kind: PermissionKind) -> String {
    let anchor = match kind {
        PermissionKind::ScreenRecording => "Privacy_ScreenCapture",
        PermissionKind::Accessibility => "Privacy_Accessibility",
        // Apple does not document a stable deep link for every macOS release's
        // Local Network pane; the privacy list is the reliable landing page.
        PermissionKind::LocalNetwork => "Privacy",
    };
    format!("x-apple.systempreferences:com.apple.preference.security?{anchor}")
}

/// Snapshot the current permission/privilege state. Cheap; safe to call often
/// (e.g. when the app regains focus) from any thread.
pub fn permission_status() -> PermissionStatus {
    #[cfg(target_os = "windows")]
    {
        PermissionStatus {
            // Windows has no screen-capture or input-injection permission gate
            // for ordinary desktop processes. Reporting `None` means "not
            // applicable", which lets the UI avoid nagging the user.
            screen_recording: None,
            accessibility: None,
            elevated: Some(is_process_elevated()),
        }
    }

    #[cfg(target_os = "macos")]
    {
        PermissionStatus {
            screen_recording: Some(macos::screen_recording_granted()),
            accessibility: Some(macos::accessibility_granted()),
            elevated: None,
        }
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        PermissionStatus::default()
    }
}

/// Ask the OS to prompt the user for the permissions needed by this crate.
///
/// * macOS: requests Screen Recording (shows the system prompt / registers the
///   app in System Settings) and asks for Accessibility via
///   `AXIsProcessTrustedWithOptions` with the "prompt" option set. The calls
///   return immediately; the user then has to flip the switches in
///   System Settings → Privacy & Security. Prompting is asynchronous, so call
///   [`permission_status`] again later to observe the result.
/// * Windows and other platforms: no-op.
///
/// Never panics and never blocks on user input.
pub fn request_permissions() {
    #[cfg(target_os = "macos")]
    {
        macos::request();
    }
    // Windows: nothing to request.
}

/// Ask macOS for one specific permission. Unlike [`request_permissions`], this
/// does not trigger the prompt for the other gate. Local Network has no public
/// request API; callers should open its System Settings pane instead.
pub fn request_permission(kind: PermissionKind) {
    #[cfg(target_os = "macos")]
    {
        macos::request_one(kind);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = kind;
    }
}

/// Clear macOS's stored Screen Recording and Accessibility decisions for
/// LanLink only.
///
/// This is the repair path for a stale grant: an older build's grant can still
/// show as enabled in System Settings while the current (differently signed)
/// binary is denied. After clearing, callers must request both permissions
/// again; Screen Recording only takes effect after the app is restarted.
///
/// Returns an error on non-macOS hosts. Never affects any other application.
pub fn reset_permissions() -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::reset()
    }
    #[cfg(not(target_os = "macos"))]
    {
        anyhow::bail!("重置系统授权仅适用于 macOS")
    }
}

/// Open the exact macOS Privacy & Security pane for `kind`.
///
/// Returns an error on non-macOS hosts. The macOS implementation only launches
/// System Settings and returns immediately; the user still flips the switch.
pub fn open_permission_settings(kind: PermissionKind) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::open_settings(kind)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = kind;
        anyhow::bail!("系统权限设置仅适用于 macOS")
    }
}

// ---------------------------------------------------------------------------
// Windows: token elevation
// ---------------------------------------------------------------------------

/// Returns `true` when the current process token has `TokenElevation` set,
/// i.e. the process is running with the administrator token enabled (UAC
/// elevation). Fails closed (`false`) if the token cannot be queried.
#[cfg(target_os = "windows")]
fn is_process_elevated() -> bool {
    use std::mem::size_of;
    use std::ptr;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    // SAFETY: every pointer passed below points to a valid, correctly sized
    // local; `token` is closed on every path after a successful open.
    unsafe {
        let mut token: HANDLE = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }

        let mut elevation = TOKEN_ELEVATION::default();
        let mut returned_len: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned_len,
        );

        CloseHandle(token);

        ok != 0 && elevation.TokenIsElevated != 0
    }
}

// ---------------------------------------------------------------------------
// macOS: Screen Recording + Accessibility
// ---------------------------------------------------------------------------

#[cfg(target_os = "macos")]
mod macos {
    //! Minimal FFI for the two macOS privacy gates. Kept deliberately small
    //! and in one place; the same approach as enigo's own `has_permission()`
    //! (which is exercised by enigo's macOS users) is used for the
    //! Accessibility prompt dictionary.

    use core_foundation::base::TCFType;
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::string::{CFString, CFStringRef};
    use std::process::Command;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> u8;
        fn AXIsProcessTrustedWithOptions(options: CFDictionaryRef) -> u8;
        static kAXTrustedCheckOptionPrompt: CFStringRef;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGPreflightScreenCaptureAccess() -> u8;
        fn CGRequestScreenCaptureAccess() -> u8;
    }

    /// Screen Recording permission without prompting (macOS 10.15+).
    pub(super) fn screen_recording_granted() -> bool {
        // SAFETY: argument-less CoreGraphics query, safe from any thread.
        unsafe { CGPreflightScreenCaptureAccess() != 0 }
    }

    /// Accessibility (AX) trust without prompting.
    pub(super) fn accessibility_granted() -> bool {
        // SAFETY: argument-less ApplicationServices query, safe from any thread.
        unsafe { AXIsProcessTrusted() != 0 }
    }

    fn request_screen_recording() {
        // Shows the system prompt (or is a no-op if already granted), and adds
        // the app to System Settings → Privacy & Security → Screen Recording.
        // SAFETY: argument-less CoreGraphics call.
        unsafe {
            let _ = CGRequestScreenCaptureAccess();
        }
    }

    fn request_accessibility() {
        // Accessibility: AXIsProcessTrustedWithOptions with the
        // `kAXTrustedCheckOptionPrompt = true` pair shows the "allow app to
        // control this computer" prompt. Mirrors enigo 0.6.1's own
        // `has_permission()` implementation (same crates, same call).
        unsafe {
            let key = kAXTrustedCheckOptionPrompt;
            // SAFETY: `kAXTrustedCheckOptionPrompt` is a framework-provided
            // constant CFString; enigo adopts it with the same rule.
            let key = CFString::wrap_under_create_rule(key);
            let value = CFBoolean::true_value();
            let options = CFDictionary::from_CFType_pairs(&[(key, value)]);
            let _ = AXIsProcessTrustedWithOptions(options.as_concrete_TypeRef());
        }
    }

    /// Trigger both system prompts. Neither call blocks on user interaction.
    pub(super) fn request() {
        request_screen_recording();
        request_accessibility();
    }

    pub(super) fn request_one(kind: super::PermissionKind) {
        match kind {
            super::PermissionKind::ScreenRecording => request_screen_recording(),
            super::PermissionKind::Accessibility => request_accessibility(),
            // No public request API. Opening the Local Network pane is the
            // documented user flow on macOS 15+.
            super::PermissionKind::LocalNetwork => {}
        }
    }

    pub(super) fn open_settings(kind: super::PermissionKind) -> anyhow::Result<()> {
        let url = super::permission_settings_url(kind);
        let status = Command::new("open")
            .arg(&url)
            .status()
            .map_err(|e| anyhow::anyhow!("无法打开系统设置：{e}"))?;
        if !status.success() {
            anyhow::bail!("系统设置没有接受「{}」的跳转链接", kind.label());
        }
        Ok(())
    }

    /// Forget only LanLink's TCC decisions so the next request creates clean
    /// rows for the currently running build. `tccutil` is the supported
    /// command-line interface for this; it needs no Full Disk Access.
    pub(super) fn reset() -> anyhow::Result<()> {
        for service in super::TCC_RESET_SERVICES {
            let output = Command::new("/usr/bin/tccutil")
                .args(["reset", service, super::MACOS_BUNDLE_ID])
                .output()
                .map_err(|e| anyhow::anyhow!("无法运行 tccutil：{e}"))?;
            if !output.status.success() {
                let detail = String::from_utf8_lossy(&output.stderr);
                anyhow::bail!("重置系统授权失败（{service}）：{}", detail.trim());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_status_is_all_none() {
        let status = PermissionStatus::default();
        assert_eq!(status.screen_recording, None);
        assert_eq!(status.accessibility, None);
        assert_eq!(status.elevated, None);
        assert!(!status.needs_onboarding());
        assert!(status.can_capture_screen());
        assert!(status.can_inject_input());
    }

    #[test]
    fn closed_permissions_are_reported_as_needing_attention() {
        let denied = PermissionStatus {
            screen_recording: Some(false),
            accessibility: Some(true),
            elevated: None,
        };
        assert!(denied.needs_onboarding());
        assert!(!denied.can_capture_screen());
        assert!(denied.can_inject_input());

        let granted = PermissionStatus {
            screen_recording: Some(true),
            accessibility: Some(true),
            elevated: None,
        };
        assert!(!granted.needs_onboarding());
        assert!(granted.can_capture_screen());
        assert!(granted.can_inject_input());
    }

    #[test]
    fn permission_buttons_target_the_right_system_settings_panes() {
        assert_eq!(
            permission_settings_url(PermissionKind::ScreenRecording),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
        );
        assert_eq!(
            permission_settings_url(PermissionKind::Accessibility),
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility"
        );
        assert_eq!(
            permission_settings_url(PermissionKind::LocalNetwork),
            "x-apple.systempreferences:com.apple.preference.security?Privacy"
        );
        assert_eq!(PermissionKind::ScreenRecording.label(), "屏幕录制");
        assert_eq!(PermissionKind::Accessibility.label(), "辅助功能");
        assert_eq!(PermissionKind::LocalNetwork.label(), "本地网络");
    }

    #[test]
    fn macos_reset_targets_only_lanlink_bundle() {
        assert_eq!(MACOS_BUNDLE_ID, "com.lanlink.desktop");
        assert_eq!(TCC_RESET_SERVICES, ["ScreenCapture", "Accessibility"]);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_status_reports_elevation_but_no_permission_gates() {
        let status = permission_status();
        assert_eq!(status.screen_recording, None);
        assert_eq!(status.accessibility, None);
        assert!(status.elevated.is_some(), "Windows must report elevation");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_request_permissions_is_a_noop() {
        request_permissions();
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn permission_settings_are_macos_only() {
        assert!(open_permission_settings(PermissionKind::Accessibility).is_err());
        assert!(reset_permissions().is_err());
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    #[test]
    fn other_platforms_report_all_none() {
        let status = permission_status();
        assert_eq!(status.screen_recording, None);
        assert_eq!(status.accessibility, None);
        assert_eq!(status.elevated, None);
    }
}
