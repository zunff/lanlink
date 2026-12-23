//! Windows 右下角通知区域（系统托盘）图标与菜单。
//!
//! 直接使用 Win32 `Shell_NotifyIconW` + 一个隐藏顶层窗口；窗口由主线程创建，
//! 回调由 GPUI 的消息循环派发，`AppView` 的定时 tick 读取原子标志。

#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

type Hwnd = *mut c_void;
type Hinstance = *mut c_void;
type Hicon = *mut c_void;
type Hmenu = *mut c_void;
type Hbrush = *mut c_void;
type Hcursor = *mut c_void;

const WM_NULL: u32 = 0x0000;
const WM_COMMAND: u32 = 0x0111;
const WM_LBUTTONUP: u32 = 0x0202;
const WM_LBUTTONDBLCLK: u32 = 0x0203;
const WM_RBUTTONUP: u32 = 0x0205;
const WM_APP: u32 = 0x8000;
const WM_TRAY_CALLBACK: u32 = WM_APP + 1;

const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIF_MESSAGE: u32 = 0x1;
const NIF_ICON: u32 = 0x2;
const NIF_TIP: u32 = 0x4;

const MF_STRING: u32 = 0;
const MF_SEPARATOR: u32 = 0x0800;
const TPM_RIGHTBUTTON: u32 = 0x0002;
const TPM_BOTTOMALIGN: u32 = 0x0020;
const TPM_RETURNCMD: u32 = 0x0100;

const ID_OPEN: i32 = 1;
const ID_QUIT: i32 = 2;
const TRAY_ICON_ID: u32 = 1;
const IMAGE_ICON: u32 = 1;
const LR_LOADFROMFILE: u32 = 0x0010;
const SM_CXSMICON: i32 = 49;
const SM_CYSMICON: i32 = 50;

const TOOLTIP_ACTIVE: &str = "LanLink · 内网互联";
const TOOLTIP_STANDBY: &str = "LanLink · 后台待机中（点击打开）";
const ICON_ICO: &[u8] = include_bytes!("../assets/icon/lanlink.ico");

static OPEN_REQUESTED: AtomicBool = AtomicBool::new(false);
static QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    /// 左键单击图标，或右键菜单里的「打开主窗口」。
    Open,
    /// 右键菜单里的「退出 LanLink」。
    Quit,
}

#[repr(C)]
struct WndClassW {
    style: u32,
    lpfn_wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
    cb_cls_extra: i32,
    cb_wnd_extra: i32,
    h_instance: Hinstance,
    h_icon: Hicon,
    h_cursor: Hcursor,
    hbr_background: Hbrush,
    lpsz_menu_name: *const u16,
    lpsz_class_name: *const u16,
}

#[repr(C)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// Win32 `NOTIFYICONDATAW`（Vista+，64 位下 976 字节）。
#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    hwnd: Hwnd,
    u_id: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: Hicon,
    sz_tip: [u16; 128],
    dw_state: u32,
    dw_state_mask: u32,
    sz_info: [u16; 256],
    u_version: u32,
    sz_info_title: [u16; 64],
    dw_info_flags: u32,
    guid_item: Guid,
    h_balloon_icon: Hicon,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetModuleHandleW(module_name: *const u16) -> Hinstance;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterClassW(class: *const WndClassW) -> u16;
    fn UnregisterClassW(class_name: *const u16, instance: Hinstance) -> i32;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Hwnd,
        menu: Hmenu,
        instance: Hinstance,
        param: *mut c_void,
    ) -> Hwnd;
    fn DestroyWindow(hwnd: Hwnd) -> i32;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn GetSystemMetrics(index: i32) -> i32;
    fn LoadImageW(
        instance: Hinstance,
        name: *const u16,
        image_type: u32,
        width: i32,
        height: i32,
        flags: u32,
    ) -> Hicon;
    fn DestroyIcon(icon: Hicon) -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn CreatePopupMenu() -> Hmenu;
    fn AppendMenuW(menu: Hmenu, flags: u32, id: usize, item: *const u16) -> i32;
    fn TrackPopupMenu(
        menu: Hmenu,
        flags: u32,
        x: i32,
        y: i32,
        reserved: i32,
        hwnd: Hwnd,
        rect: *mut c_void,
    ) -> i32;
    fn DestroyMenu(menu: Hmenu) -> i32;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    fn PostMessageW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> i32;
}

#[link(name = "shell32")]
extern "system" {
    fn Shell_NotifyIconW(message: u32, data: *mut NotifyIconDataW) -> i32;
}

pub struct Tray {
    hwnd: Hwnd,
    icon: Hicon,
    h_instance: Hinstance,
    class_name: &'static [u16],
}

impl Tray {
    pub fn install() -> Result<Self, String> {
        let class_name = wide("LanLinkTrayWindow");
        let h_instance = unsafe { GetModuleHandleW(std::ptr::null()) };
        if h_instance.is_null() {
            return Err(format!(
                "GetModuleHandleW 失败：{}",
                io::Error::last_os_error()
            ));
        }
        let window_class = WndClassW {
            style: 0,
            lpfn_wnd_proc: Some(tray_wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance,
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_name.as_ptr(),
        };
        unsafe {
            RegisterClassW(&window_class);
        }
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                h_instance,
                std::ptr::null_mut(),
            )
        };
        if hwnd.is_null() {
            return Err(format!("创建托盘窗口失败：{}", io::Error::last_os_error()));
        }
        let icon = match load_tray_icon() {
            Ok(icon) => icon,
            Err(error) => {
                unsafe {
                    DestroyWindow(hwnd);
                }
                return Err(format!("加载托盘图标失败：{error}"));
            }
        };
        let mut data = empty_notify_data(hwnd);
        data.u_flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.u_callback_message = WM_TRAY_CALLBACK;
        data.h_icon = icon;
        copy_wide(&mut data.sz_tip, TOOLTIP_ACTIVE);
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &mut data) } != 0;
        if !added {
            let error = io::Error::last_os_error();
            unsafe {
                DestroyIcon(icon);
                DestroyWindow(hwnd);
            }
            return Err(format!("Shell_NotifyIcon(NIM_ADD) 失败：{error}"));
        }
        OPEN_REQUESTED.store(false, Ordering::SeqCst);
        QUIT_REQUESTED.store(false, Ordering::SeqCst);
        Ok(Self {
            hwnd,
            icon,
            h_instance,
            class_name: Box::leak(class_name.into_boxed_slice()),
        })
    }

    /// 前台显示时用普通提示，隐藏到托盘待机后提示用户可以点它回来。
    pub fn set_standby(&self, standby: bool) {
        let mut data = empty_notify_data(self.hwnd);
        data.u_flags = NIF_TIP;
        copy_wide(
            &mut data.sz_tip,
            if standby {
                TOOLTIP_STANDBY
            } else {
                TOOLTIP_ACTIVE
            },
        );
        if unsafe { Shell_NotifyIconW(NIM_MODIFY, &mut data) } == 0 {
            eprintln!("[lanlink] 更新托盘提示失败：{}", io::Error::last_os_error());
        }
    }

    /// 读取托盘图标点击与右键菜单选择。`Quit` 优先于同一批里的 `Open`。
    pub fn poll(&self) -> Option<TrayAction> {
        let open = OPEN_REQUESTED.swap(false, Ordering::SeqCst);
        let quit = QUIT_REQUESTED.swap(false, Ordering::SeqCst);
        if quit {
            Some(TrayAction::Quit)
        } else if open {
            Some(TrayAction::Open)
        } else {
            None
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let mut data = empty_notify_data(self.hwnd);
        data.u_flags = NIF_ICON;
        unsafe {
            if Shell_NotifyIconW(NIM_DELETE, &mut data) == 0 {
                eprintln!("[lanlink] 移除托盘图标失败");
            }
            DestroyIcon(self.icon);
            DestroyWindow(self.hwnd);
            UnregisterClassW(self.class_name.as_ptr(), self.h_instance);
        }
    }
}

fn empty_notify_data(hwnd: Hwnd) -> NotifyIconDataW {
    // SAFETY: NOTIFYICONDATAW 是纯 POD，全零是合法的空结构。
    let mut data: NotifyIconDataW = unsafe { std::mem::zeroed() };
    data.cb_size = size_of::<NotifyIconDataW>() as u32;
    data.hwnd = hwnd;
    data.u_id = TRAY_ICON_ID;
    data
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn copy_wide(buffer: &mut [u16], text: &str) {
    let limit = buffer.len().saturating_sub(1);
    for (slot, unit) in buffer.iter_mut().take(limit).zip(text.encode_utf16()) {
        *slot = unit;
    }
}

/// `Shell_NotifyIcon` 的菜单同步返回选中的命令 ID。
unsafe fn show_tray_menu(hwnd: Hwnd) {
    let mut point = Point { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut point) } == 0 {
        return;
    }
    let menu = unsafe { CreatePopupMenu() };
    if menu.is_null() {
        return;
    }
    let open = wide("打开主窗口");
    let quit = wide("退出 LanLink");
    unsafe {
        AppendMenuW(menu, MF_STRING, ID_OPEN as usize, open.as_ptr());
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(menu, MF_STRING, ID_QUIT as usize, quit.as_ptr());
        SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_BOTTOMALIGN,
            point.x,
            point.y,
            0,
            hwnd,
            std::ptr::null_mut(),
        );
        // 通知区域菜单关闭后按 Shell 文档补一条空消息，确保焦点/切换正确。
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(menu);
        match command {
            ID_OPEN => OPEN_REQUESTED.store(true, Ordering::SeqCst),
            ID_QUIT => QUIT_REQUESTED.store(true, Ordering::SeqCst),
            _ => {}
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: Hwnd,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let show_message = crate::single_instance::show_message_id();
    if show_message != 0 && msg == show_message {
        // 用户再次双击桌面快捷方式：把已有实例叫回前台。
        OPEN_REQUESTED.store(true, Ordering::SeqCst);
        return 0;
    }
    if msg == WM_TRAY_CALLBACK {
        match (lparam as u32) & 0xFFFF {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => OPEN_REQUESTED.store(true, Ordering::SeqCst),
            WM_RBUTTONUP => unsafe { show_tray_menu(hwnd) },
            _ => {}
        }
        return 0;
    }
    if msg == WM_COMMAND {
        match (wparam & 0xFFFF) as i32 {
            ID_OPEN => OPEN_REQUESTED.store(true, Ordering::SeqCst),
            ID_QUIT => QUIT_REQUESTED.store(true, Ordering::SeqCst),
            _ => {}
        }
        return 0;
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// `LoadImageW` 能从文件里取 ICO 的多尺寸资源；把内嵌的图标临时落到应用数据目录，
/// 加载成 HICON 后立刻删掉临时文件。
fn load_tray_icon() -> Result<Hicon, String> {
    let width = unsafe { GetSystemMetrics(SM_CXSMICON) };
    let height = unsafe { GetSystemMetrics(SM_CYSMICON) };
    let width = if (16..=256).contains(&width) {
        width
    } else {
        32
    };
    let height = if (16..=256).contains(&height) {
        height
    } else {
        32
    };

    // 优先应用数据目录；受限环境下依次退到系统临时目录、exe 所在目录。
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        candidates.push(PathBuf::from(appdata).join("LanLink"));
    }
    candidates.push(std::env::temp_dir());
    if let Some(directory) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(PathBuf::from))
    {
        candidates.push(directory);
    }
    let file_name = format!(".lanlink-tray-icon-{}.ico", std::process::id());
    let mut failures = Vec::new();
    let mut temp_path = None;
    for directory in candidates {
        if !directory.is_dir() {
            continue;
        }
        let path = directory.join(&file_name);
        match std::fs::write(&path, ICON_ICO) {
            Ok(()) => {
                temp_path = Some(path);
                break;
            }
            Err(error) => failures.push(format!("{}：{error}", path.display())),
        }
    }
    let temp_path =
        temp_path.ok_or_else(|| format!("无法写入图标临时文件（{}）", failures.join("；")))?;
    let wide_path: Vec<u16> = temp_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let icon = unsafe {
        LoadImageW(
            std::ptr::null_mut(),
            wide_path.as_ptr(),
            IMAGE_ICON,
            width,
            height,
            LR_LOADFROMFILE,
        )
    };
    let load_error = if icon.is_null() {
        Some(io::Error::last_os_error())
    } else {
        None
    };
    let _ = std::fs::remove_file(&temp_path);
    match load_error {
        Some(error) => Err(format!("LoadImageW 失败：{error}")),
        None => Ok(icon),
    }
}
