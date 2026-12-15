//! Notification-area icon. A hidden top-level window (message-only windows miss the TaskbarCreated broadcast) lives on the UI thread, whose winit loop already pumps this thread's
//! messages: the WndProc runs inside it and forwards clicks as user events (no extra thread, no polling).
use crate::shell::Ev;
use core::mem::{size_of, zeroed};
use core::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, GetCursorPos,
    GetSystemMetrics, GetWindowLongPtrW, LoadImageW, PostMessageW, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow,
    SetWindowLongPtrW, TrackPopupMenu, GWLP_USERDATA, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, MF_STRING, SM_CXSMICON,
    TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSW,
};
use winit::event_loop::EventLoopProxy;

const CALLBACK: u32 = WM_APP + 1;
const ID_OPEN: i32 = 1;
const ID_EXIT: i32 = 2;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

struct Inner {
    proxy: EventLoopProxy<Ev>,
    icon: HICON,
    taskbar_created: u32,
}

pub struct Tray {
    hwnd: HWND,
    inner: Box<Inner>,
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    // SAFETY: plain-old-data struct, all-zero is a valid value.
    let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid
}

fn add(hwnd: HWND, icon: HICON) {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = CALLBACK;
    nid.hIcon = icon;
    for (d, s) in nid.szTip.iter_mut().zip("HWAX".encode_utf16()) {
        *d = s;
    }
    // SAFETY: `nid` is fully initialised and outlives the call.
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
}

impl Tray {
    /// `None` only if the helper window cannot be created. A failed first `NIM_ADD` (shell not up yet) is retried on `TaskbarCreated`.
    pub fn new(proxy: EventLoopProxy<Ev>) -> Option<Tray> {
        // SAFETY: Win32 calls with valid, NUL-terminated wide strings; `inner` is boxed so its address stays stable until `Drop`.
        unsafe {
            let hinst = GetModuleHandleW(null());
            let class = wide("HWAXTray");
            let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst, lpszClassName: class.as_ptr(), ..zeroed() };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(0, class.as_ptr(), class.as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), hinst, null());
            if hwnd.is_null() {
                return None;
            }
            let px = GetSystemMetrics(SM_CXSMICON);
            let icon = LoadImageW(hinst, core::ptr::without_provenance::<u16>(1), IMAGE_ICON, px, px, LR_DEFAULTCOLOR) as HICON;
            let inner = Box::new(Inner { proxy, icon, taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*inner as *const Inner as isize);
            add(hwnd, icon);
            Some(Tray { hwnd, inner })
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: handles were created in `new` and are released exactly once.
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &data(self.hwnd));
            DestroyWindow(self.hwnd);
            DestroyIcon(self.inner.icon);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: USERDATA is null (before `new` sets it) or points at the live `Inner` owned by `Tray`.
    if let Some(t) = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Inner).as_ref() } {
        if msg == t.taskbar_created {
            add(hwnd, t.icon);
            return 0;
        }
        if msg == CALLBACK {
            let ev = match lp as u32 & 0xFFFF {
                WM_LBUTTONUP => Some(Ev::Show),
                WM_RBUTTONUP => menu(hwnd),
                _ => None,
            };
            if let Some(ev) = ev {
                let _ = t.proxy.send_event(ev);
            }
            return 0;
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

/// Modal popup at the cursor; `SetForegroundWindow` + `WM_NULL` are required for it to dismiss on outside click.
fn menu(hwnd: HWND) -> Option<Ev> {
    // SAFETY: the menu is created, tracked and destroyed within this call.
    let cmd = unsafe {
        let m = CreatePopupMenu();
        AppendMenuW(m, MF_STRING, ID_OPEN as usize, wide("Apri HWAX").as_ptr());
        AppendMenuW(m, MF_STRING, ID_EXIT as usize, wide("Esci").as_ptr());
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, null());
        PostMessageW(hwnd, WM_NULL, 0, 0);
        DestroyMenu(m);
        cmd
    };
    match cmd {
        ID_OPEN => Some(Ev::Show),
        ID_EXIT => Some(Ev::Quit),
        _ => None,
    }
}

