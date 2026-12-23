//! Small native-window helpers that GPUI's cross-platform API does not expose.
//! Windows only: keep the window above others while it is being controlled,
//! restore it if the remote user minimizes it, and hide/show it for tray standby.

#[cfg(target_os = "windows")]
pub fn set_host_mode(hosting: bool) {
    imp::set_host_mode(hosting)
}

#[cfg(not(target_os = "windows"))]
pub fn set_host_mode(_hosting: bool) {}

/// Restore a minimized window and re-assert topmost. Returns true if it was
/// minimized. A no-op (false) on non-Windows targets.
#[cfg(target_os = "windows")]
pub fn ensure_host_visible() -> bool {
    imp::ensure_host_visible()
}

#[cfg(not(target_os = "windows"))]
pub fn ensure_host_visible() -> bool {
    false
}

/// Match the native Windows title bar to the app-picked appearance (which may
/// differ from the OS setting when the user pinned light/dark). Returns true
/// when applied (or on non-Windows builds, where there is nothing to do).
#[cfg(target_os = "windows")]
pub fn apply_titlebar_dark(dark: bool) -> bool {
    imp::apply_titlebar_dark(dark)
}

#[cfg(not(target_os = "windows"))]
pub fn apply_titlebar_dark(_dark: bool) -> bool {
    true
}

/// Hide the main window without destroying it, so the app keeps running in the
/// notification area. Returns false if the GPUI window could not be found.
#[cfg(target_os = "windows")]
pub fn hide_main_window() -> bool {
    imp::hide_main_window()
}

/// Show and foreground the main window after tray standby.
#[cfg(target_os = "windows")]
pub fn show_main_window() -> bool {
    imp::show_main_window()
}

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;

    type Hwnd = *mut c_void;
    type Bool = i32;

    const GW_OWNER: u32 = 4;
    const SWP_NOSIZE: u32 = 0x0001;
    const SWP_NOMOVE: u32 = 0x0002;
    const SWP_NOACTIVATE: u32 = 0x0010;
    const SW_HIDE: i32 = 0;
    const SW_SHOW: i32 = 5;
    const SW_RESTORE: i32 = 9;
    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: i32 = 0x0000_0080;
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const DWMWA_USE_IMMERSIVE_DARK_MODE_OLD: u32 = 19;

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: Hwnd, attr: u32, value: *const c_void, size: u32) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(
            callback: Option<unsafe extern "system" fn(Hwnd, isize) -> Bool>,
            lparam: isize,
        ) -> Bool;
        fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
        fn IsIconic(hwnd: Hwnd) -> Bool;
        fn GetWindow(hwnd: Hwnd, cmd: u32) -> Hwnd;
        fn GetWindowLongW(hwnd: Hwnd, index: i32) -> i32;
        fn GetClassNameW(hwnd: Hwnd, class_name: *mut u16, max_count: i32) -> i32;
        fn ShowWindow(hwnd: Hwnd, cmd: i32) -> Bool;
        fn SetForegroundWindow(hwnd: Hwnd) -> Bool;
        fn SetWindowPos(
            hwnd: Hwnd,
            insert_after: Hwnd,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            flags: u32,
        ) -> Bool;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcessId() -> u32;
    }

    struct Find {
        pid: u32,
        found: Option<Hwnd>,
    }

    unsafe extern "system" fn find_main_window(hwnd: Hwnd, lparam: isize) -> Bool {
        // SAFETY: lparam points at the live `Find` owned by `main_window`.
        let find = unsafe { &mut *(lparam as *mut Find) };
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        let unowned = unsafe { GetWindow(hwnd, GW_OWNER) }.is_null();
        let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) };
        // 托盘隐藏窗口也属于本进程且没有 owner，带 WS_EX_TOOLWINDOW。
        // 主窗口隐藏到托盘后 IsWindowVisible 为 false，仍需能被找到并重新 Show；
        // 用主窗口类名排除托盘窗口与 GPUI 维护的 Zed::PlatformWindow。
        let tool_window = (ex_style & WS_EX_TOOLWINDOW) != 0;
        let mut class_name = [0u16; 64];
        let class_len =
            unsafe { GetClassNameW(hwnd, class_name.as_mut_ptr(), class_name.len() as i32) };
        let expected: Vec<u16> = "Zed::Window".encode_utf16().collect();
        let is_main_class =
            class_len > 0 && class_name.get(..class_len as usize) == Some(expected.as_slice());
        if pid == find.pid && unowned && !tool_window && is_main_class {
            find.found = Some(hwnd);
            return 0;
        }
        1
    }

    fn main_window() -> Option<Hwnd> {
        let mut find = Find {
            pid: unsafe { GetCurrentProcessId() },
            found: None,
        };
        unsafe {
            EnumWindows(Some(find_main_window), (&mut find as *mut Find) as isize);
        }
        find.found
    }

    fn topmost_addr() -> Hwnd {
        (-1isize) as Hwnd
    }

    fn not_topmost_addr() -> Hwnd {
        (-2isize) as Hwnd
    }

    fn apply_z_order(hwnd: Hwnd, topmost: bool) {
        unsafe {
            SetWindowPos(
                hwnd,
                if topmost {
                    topmost_addr()
                } else {
                    not_topmost_addr()
                },
                0,
                0,
                0,
                0,
                SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn set_host_mode(hosting: bool) {
        if let Some(hwnd) = main_window() {
            apply_z_order(hwnd, hosting);
        }
    }

    pub fn ensure_host_visible() -> bool {
        let Some(hwnd) = main_window() else {
            return false;
        };
        let minimized = unsafe { IsIconic(hwnd) } != 0;
        if minimized {
            unsafe {
                ShowWindow(hwnd, SW_RESTORE);
            }
        }
        apply_z_order(hwnd, true);
        minimized
    }

    pub fn apply_titlebar_dark(dark: bool) -> bool {
        let Some(hwnd) = main_window() else {
            return false;
        };
        let value: Bool = i32::from(dark);
        let size = std::mem::size_of::<Bool>() as u32;
        // SAFETY: hwnd is a live top-level window of this process; value and
        // size match the DWM attribute contract (a BOOL).
        let mut hr = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&value as *const Bool).cast(),
                size,
            )
        };
        if hr < 0 {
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

    pub fn hide_main_window() -> bool {
        let Some(hwnd) = main_window() else {
            return false;
        };
        unsafe {
            ShowWindow(hwnd, SW_HIDE);
        }
        true
    }

    pub fn show_main_window() -> bool {
        let Some(hwnd) = main_window() else {
            return false;
        };
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            } else {
                ShowWindow(hwnd, SW_SHOW);
            }
            SetForegroundWindow(hwnd);
        }
        true
    }
}
