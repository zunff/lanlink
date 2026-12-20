//! Host permission / privilege introspection and prompts.
//!
//! * Windows: no screen-recording or accessibility gate exists for normal
//!   desktop apps, so those two fields are `None`. `elevated` reports whether
//!   the current process token is elevated (UAC "Run as administrator").
//! * macOS: `screen_recording` (CoreGraphics preflight) and `accessibility`
//!   (`AXIsProcessTrusted`) are reported; `elevated` is not meaningful and is
//!   `None`. `request_permissions()` asks the system to show the prompts.
//! * Other platforms: all fields are `None`, `request_permissions()` is a no-op.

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

    /// Trigger both system prompts. Neither call blocks on user interaction.
    pub(super) fn request() {
        // Screen Recording: shows the system prompt (or is a no-op if already
        // granted), and adds the app to System Settings → Privacy & Security.
        // SAFETY: argument-less CoreGraphics call.
        unsafe {
            let _ = CGRequestScreenCaptureAccess();
        }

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

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    #[test]
    fn other_platforms_report_all_none() {
        let status = permission_status();
        assert_eq!(status.screen_recording, None);
        assert_eq!(status.accessibility, None);
        assert_eq!(status.elevated, None);
    }
}
