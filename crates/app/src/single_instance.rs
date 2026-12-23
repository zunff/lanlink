//! Windows single-instance guard.
//!
//! The first LanLink process owns a named mutex for the rest of its life
//! (including tray standby). Launching the exe again broadcasts the registered
//! "show main window" message handled by the tray window and exits, instead of
//! starting a second server that fights over TCP/UDP ports.

#![cfg(target_os = "windows")]

use std::ffi::c_void;
use std::io;
use std::sync::OnceLock;

type Handle = *mut c_void;

const ERROR_ALREADY_EXISTS: i32 = 183;
const HWND_BROADCAST: Handle = 0xFFFF as Handle;
const MUTEX_NAME: &str = "Local\\LanLink.Desktop.SingleInstance.v1";
const SHOW_MESSAGE_NAME: &str = "LanLink.Desktop.ShowMainWindow.v1";

static SHOW_MESSAGE: OnceLock<u32> = OnceLock::new();

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(attributes: *mut c_void, initial_owner: i32, name: *const u16) -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn RegisterWindowMessageW(name: *const u16) -> u32;
    fn PostMessageW(hwnd: Handle, msg: u32, wparam: usize, lparam: isize) -> i32;
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Keeps the named mutex alive for the lifetime of the first instance.
pub struct InstanceGuard {
    mutex: Handle,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if !self.mutex.is_null() {
            unsafe {
                CloseHandle(self.mutex);
            }
        }
    }
}

/// Returns `Ok(Some(guard))` for the first instance, `Ok(None)` when another
/// instance already owns the mutex (after asking it to show its window), or an
/// error only when the mutex could not be created at all.
pub fn acquire_or_activate_existing() -> io::Result<Option<InstanceGuard>> {
    let name = wide(MUTEX_NAME);
    let mutex = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
    if mutex.is_null() {
        return Err(io::Error::last_os_error());
    }
    let already_running = io::Error::last_os_error().raw_os_error() == Some(ERROR_ALREADY_EXISTS);
    if already_running {
        unsafe {
            CloseHandle(mutex);
        }
        notify_existing_instance();
        Ok(None)
    } else {
        Ok(Some(InstanceGuard { mutex }))
    }
}

/// Registered window message shared by all LanLink processes in the session.
pub fn show_message_id() -> u32 {
    *SHOW_MESSAGE.get_or_init(|| {
        let name = wide(SHOW_MESSAGE_NAME);
        unsafe { RegisterWindowMessageW(name.as_ptr()) }
    })
}

fn notify_existing_instance() {
    let message = show_message_id();
    if message != 0 {
        unsafe {
            // Broadcast is received by the first instance's hidden tray window.
            PostMessageW(HWND_BROADCAST, message, 0, 0);
        }
    }
}
