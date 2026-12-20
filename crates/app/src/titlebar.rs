//! Native title-bar appearance sync.
//!
//! On Windows, egui's built-in "sync window theme" path sends
//! `ViewportCommand::SetTheme`, which egui-winit forwards to winit's
//! `Window::set_theme`. winit 0.30 implements that through the legacy
//! `SetWindowTheme` + `SetWindowCompositionAttribute(WCA_USEDARKMODECOLORS)`
//! route and a `WM_NCACTIVATE` nudge. On Windows 11 that nudge does not
//! repaint the caption reliably while the window is **not focused**: after
//! cycling 跟随系统 → 浅色 → 深色, the app content turns dark but the title bar
//! can stay light (or show dark-on-dark text) until the window is activated.
//! `SystemDefault` happened to recover later because the OS re-applied the
//! system theme on activation, which is why the mismatch looked delayed.
//!
//! We therefore own the caption on Windows:
//! * [`apply`] sets `DWMWA_USE_IMMERSIVE_DARK_MODE` with
//!   `DwmSetWindowAttribute` — the documented API, which updates even an
//!   unfocused title bar immediately;
//! * [`crate::theme::install`] turns egui's window-theme sync off on Windows
//!   so nothing overwrites our value afterwards;
//! * `LanLinkApp::sync_theme` calls [`apply`] whenever the *effective* light /
//!   dark appearance changes (explicit selection or `System` following the
//!   host), and once more on the following frame / after a host-theme change
//!   to win against winit's own `WM_SETTINGCHANGE` handler.
//!
//! On other platforms this module is a no-op and egui's window-theme sync
//! (macOS / Wayland / X11) keeps working as before.

#[cfg(target_os = "windows")]
pub fn apply(dark: bool) -> bool {
    imp::apply(dark)
}

#[cfg(not(target_os = "windows"))]
pub fn apply(_dark: bool) -> bool {
    true
}

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;

    // Plain Win32 types: HWND / BOOL / LPARAM. Avoids a direct windows-sys
    // dependency in the app crate (and keeps Cargo.lock untouched).
    type Hwnd = *mut c_void;
    type Bool = i32;

    /// `GW_OWNER` — used to pick the unowned top-level eframe window.
    const GW_OWNER: u32 = 4;
    /// `DWMWA_USE_IMMERSIVE_DARK_MODE` (Windows 10 2004+ / Windows 11).
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    /// Same attribute before it was renamed (Windows 10 1903 / 1909).
    const DWMWA_USE_IMMERSIVE_DARK_MODE_OLD: u32 = 19;

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(
            callback: Option<unsafe extern "system" fn(Hwnd, isize) -> Bool>,
            lparam: isize,
        ) -> Bool;
        fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
        fn IsWindowVisible(hwnd: Hwnd) -> Bool;
        fn GetWindow(hwnd: Hwnd, cmd: u32) -> Hwnd;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcessId() -> u32;
    }

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: Hwnd, attr: u32, value: *const c_void, size: u32) -> i32;
    }

    struct Find {
        pid: u32,
        found: Option<Hwnd>,
    }

    unsafe extern "system" fn find_main_window(hwnd: Hwnd, lparam: isize) -> Bool {
        // SAFETY: `lparam` is the `&mut Find` we passed to `EnumWindows`; it
        // outlives this callback.
        let find = unsafe { &mut *(lparam as *mut Find) };
        let mut pid = 0u32;
        // SAFETY: `hwnd` was supplied by EnumWindows; `pid` is a valid out ptr.
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        // SAFETY: `hwnd` came from Windows in this enumeration.
        let visible = unsafe { IsWindowVisible(hwnd) } != 0;
        // SAFETY: same.
        let unowned = unsafe { GetWindow(hwnd, GW_OWNER) }.is_null();
        if pid == find.pid && visible && unowned {
            find.found = Some(hwnd);
            return 0; // stop enumeration; first match is the eframe main window
        }
        1
    }

    fn main_window() -> Option<Hwnd> {
        let mut find = Find {
            // SAFETY: no preconditions.
            pid: unsafe { GetCurrentProcessId() },
            found: None,
        };
        // SAFETY: EnumWindows reads our callback and hands it a pointer to
        // `find`, which lives for the entire call. The callback only reads
        // process ids / window flags and stores an HWND.
        unsafe {
            EnumWindows(Some(find_main_window), (&mut find as *mut Find) as isize);
        }
        find.found
    }

    /// Set the caption to dark or light. Returns `true` if the window was
    /// found and DWM accepted the attribute (or there is nothing to do on a
    /// non-Windows build). When the window is not created yet it returns
    /// `false`, so the caller retries on the next frame.
    pub fn apply(dark: bool) -> bool {
        let Some(hwnd) = main_window() else {
            return false;
        };
        let value: Bool = i32::from(dark);
        let size = std::mem::size_of::<Bool>() as u32;
        // SAFETY: `hwnd` is a live top-level window owned by this process;
        // `value` is a BOOL and `size` its exact byte size.
        let mut hr = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&value as *const Bool).cast(),
                size,
            )
        };
        if hr < 0 {
            // Older Windows 10 builds know the attribute under id 19.
            // SAFETY: same as above.
            hr = unsafe {
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE_OLD,
                    (&value as *const Bool).cast(),
                    size,
                )
            };
        }
        hr >= 0
    }
}
