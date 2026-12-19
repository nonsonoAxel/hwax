//! Single-instance guard via a per-session named mutex.
//! A second interactive launch asks the running instance to show its window and exits;
//! `--tray` launches stay silent and exit immediately.
use crate::tray::wide;
use core::ptr::{null, null_mut};
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, PostMessageW, RegisterWindowMessageW,
};

const MUTEX_NAME: &str = r"Local\HWAX-SingleInstance-6E0B5C1A-3F7D-4C8E-9A51-0D2B7F4E8C31";
const SHOW_MSG_NAME: &str = "HWAXShowWindow";
const TRAY_CLASS: &str = "HWAXTray";

pub fn show_message_id() -> u32 {
    // SAFETY: `wide` produces a valid NUL-terminated UTF-16 string.
    unsafe { RegisterWindowMessageW(wide(SHOW_MSG_NAME).as_ptr()) }
}

pub struct Guard(HANDLE);

impl Drop for Guard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: handle is owned by `Guard` and closed exactly once.
            unsafe { CloseHandle(self.0) };
        }
    }
}

pub fn acquire(start_hidden: bool) -> Option<Guard> {
    acquire_named(MUTEX_NAME, start_hidden)
}

fn acquire_named(name: &str, start_hidden: bool) -> Option<Guard> {
    // SAFETY: Win32 mutex creation with valid NUL-terminated wide string.
    let h = unsafe { CreateMutexW(null(), 0, wide(name).as_ptr()) };
    if h.is_null() {
        // Don't block startup if the OS refuses to create the mutex.
        return Some(Guard(null_mut()));
    }
    // SAFETY: called immediately after `CreateMutexW`.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: we own this duplicate handle and won't use it again.
        unsafe { CloseHandle(h) };
        if !start_hidden {
            signal_existing();
        }
        return None;
    }
    Some(Guard(h))
}

fn signal_existing() {
    let class = wide(TRAY_CLASS);
    let msg = show_message_id();
    for attempt in 0..10 {
        // SAFETY: `class` is a valid NUL-terminated UTF-16 string.
        let hwnd = unsafe { FindWindowW(class.as_ptr(), null()) };
        if !hwnd.is_null() {
            let mut pid = 0u32;
            // SAFETY: `hwnd` was just returned by `FindWindowW` and `pid` is valid writable memory.
            unsafe {
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid != 0 {
                    AllowSetForegroundWindow(pid);
                }
                if msg != 0 {
                    PostMessageW(hwnd, msg, 0, 0);
                }
            }
            return;
        }
        if attempt < 9 {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn mutex_enforces_single_instance_and_releases_on_drop() {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!(r"Local\HWAX-SingleInstance-Test-{}-{id}", std::process::id());

        let first = acquire_named(&name, true);
        assert!(first.is_some());

        let second = acquire_named(&name, true);
        assert!(second.is_none());

        drop(first);

        let third = acquire_named(&name, true);
        assert!(third.is_some());
    }
}
