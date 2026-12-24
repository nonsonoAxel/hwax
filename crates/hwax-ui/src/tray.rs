//! Notification-area icon. A hidden top-level window (message-only windows miss the TaskbarCreated broadcast) lives on the UI thread, whose winit loop already pumps this thread's
//! messages: the WndProc runs inside it and forwards clicks as user events (no extra thread, no polling).
use crate::shell::Ev;
use core::cell::{Cell, RefCell};
use core::mem::{size_of, zeroed};
use core::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{CreateBitmap, DeleteObject};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_WARNING, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, LoadImageW, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, SetForegroundWindow, SetWindowLongPtrW, TrackPopupMenu, DBT_DEVICEARRIVAL,
    DBT_DEVICEREMOVECOMPLETE, DBT_DEVNODES_CHANGED, GWLP_USERDATA, HICON, HMENU, ICONINFO, IMAGE_ICON, LR_DEFAULTCOLOR,
    MENU_ITEM_FLAGS, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, PBT_APMRESUMEAUTOMATIC,
    PBT_APMRESUMESUSPEND, SM_CXSMICON, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_DEVICECHANGE, WM_LBUTTONUP, WM_NULL,
    WM_POWERBROADCAST, WM_RBUTTONUP, WNDCLASSW,
};
use winit::event_loop::EventLoopProxy;

const CALLBACK: u32 = WM_APP + 1;
const ID_OPEN: i32 = 1;
const ID_EXIT: i32 = 2;
const ID_WIDGET: i32 = 3;
const ID_HORIZONTAL: i32 = 4;
const ID_VERTICAL: i32 = 5;
const ID_TRAY_AUTO: i32 = 6;
const ID_TRAY_NONE: i32 = 7;
const ID_CLICK_THROUGH: i32 = 8;
/// Sensor items of the tray-value submenu: `ID_TRAY_SENSOR + index` into `TrayMenu::sensors`.
const ID_TRAY_SENSOR: i32 = 1000;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Snapshot of app state for the context menu, built only when it opens.
pub struct TrayMenu {
    /// Same meaning as `Prefs::tray_sensor`: `None` = automatic, `Some("")` = logo only, else a sensor id.
    pub tray_sensor: Option<String>,
    /// Sensors offered for the icon: `(id, label)`.
    pub sensors: Vec<(String, String)>,
    pub widget_shown: bool,
    pub widget_horizontal: bool,
    pub widget_click_through: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayCmd {
    Show,
    ToggleWidget,
    ToggleClickThrough,
    Quit,
    /// New `Prefs::tray_sensor` value.
    TraySensor(Option<String>),
    WidgetHorizontal(bool),
}

fn cmd_for(id: i32, m: &TrayMenu) -> Option<TrayCmd> {
    Some(match id {
        ID_OPEN => TrayCmd::Show,
        ID_WIDGET => TrayCmd::ToggleWidget,
        ID_CLICK_THROUGH => TrayCmd::ToggleClickThrough,
        ID_EXIT => TrayCmd::Quit,
        ID_HORIZONTAL => TrayCmd::WidgetHorizontal(true),
        ID_VERTICAL => TrayCmd::WidgetHorizontal(false),
        ID_TRAY_AUTO => TrayCmd::TraySensor(None),
        ID_TRAY_NONE => TrayCmd::TraySensor(Some(String::new())),
        _ => {
            let i = usize::try_from(id.checked_sub(ID_TRAY_SENSOR)?).ok()?;
            TrayCmd::TraySensor(Some(m.sensors.get(i)?.0.clone()))
        }
    })
}

/// Menu text: `&` would be taken as a mnemonic marker.
fn menu_text(s: &str) -> Vec<u16> {
    wide(&s.replace('&', "&&"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Normal,
    Warn,
    Bad,
}

/// What the app wants in the notification area this frame.
pub struct TrayState {
    /// Integer + level drawn into the icon, and its tooltip; `None` = plain logo.
    pub icon: Option<(u32, Level, String)>,
    /// `(title, body)` balloons to show once.
    pub balloons: Vec<(String, String)>,
}

struct Inner {
    proxy: EventLoopProxy<Ev>,
    logo: HICON,
    icon: Cell<HICON>,
    tip: RefCell<String>,
    taskbar_created: u32,
    show_existing: u32,
}

pub struct Tray {
    hwnd: HWND,
    inner: Box<Inner>,
    shown: Option<(u32, Level, String)>,
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    // SAFETY: plain-old-data struct, all-zero is a valid value.
    let mut nid: NOTIFYICONDATAW = unsafe { zeroed() };
    nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid
}

/// Copies as much of `s` as fits, keeping the final NUL.
fn put(dst: &mut [u16], s: &str) {
    let room = dst.len() - 1;
    for (d, c) in dst.iter_mut().zip(s.encode_utf16().take(room)) {
        *d = c;
    }
}

fn add(hwnd: HWND, icon: HICON, tip: &str) {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = CALLBACK;
    nid.hIcon = icon;
    put(&mut nid.szTip, tip);
    // SAFETY: `nid` is fully initialised and outlives the call.
    unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
}

fn modify(hwnd: HWND, icon: HICON, tip: &str) {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_ICON | NIF_TIP;
    nid.hIcon = icon;
    put(&mut nid.szTip, tip);
    // SAFETY: `nid` is fully initialised and outlives the call.
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
}

fn balloon(hwnd: HWND, title: &str, body: &str) {
    let mut nid = data(hwnd);
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = NIIF_WARNING;
    put(&mut nid.szInfoTitle, title);
    put(&mut nid.szInfo, body);
    // SAFETY: `nid` is fully initialised and outlives the call.
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &nid) };
}

/// 3x5 digit glyphs, one row per byte (bit 2 = left column).
const FONT: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 1, 1],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];

/// `px`x`px` BGRA pixels (0xAARRGGBB): opaque dark tile with the number (clamped to 999) centred, as large as fits.
fn pixels(px: usize, v: u32, level: Level) -> Vec<u32> {
    let fg = match level {
        Level::Normal => 0xFFF2F2F2,
        Level::Warn => 0xFFFFB020,
        Level::Bad => 0xFFFF5050,
    };
    let mut out = vec![0xFF1E1E22u32; px * px];
    let digits = v.min(999).to_string();
    let n = digits.len();
    let sy = ((px - 1) / 5).max(1);
    let sx = ((px - 1) / (4 * n - 1)).min(sy).max(1);
    let (x0, y0) = (px.saturating_sub((4 * n - 1) * sx) / 2, px.saturating_sub(5 * sy) / 2);
    for (i, d) in digits.bytes().enumerate() {
        for (r, row) in FONT[(d - b'0') as usize].iter().enumerate() {
            for c in 0..3 {
                if row >> (2 - c) & 1 == 0 {
                    continue;
                }
                for (dy, dx) in (0..sy).flat_map(|y| (0..sx).map(move |x| (y, x))) {
                    let (x, y) = (x0 + (i * 4 + c) * sx + dx, y0 + r * sy + dy);
                    if x < px && y < px {
                        out[y * px + x] = fg;
                    }
                }
            }
        }
    }
    out
}

/// Null on failure. GDI bitmaps are released right after the icon copies them.
fn render(v: u32, level: Level) -> HICON {
    // SAFETY: bitmaps are created from buffers valid for their size and deleted before returning.
    unsafe {
        let px = GetSystemMetrics(SM_CXSMICON).clamp(16, 64) as usize;
        let bits = pixels(px, v, level);
        let mask = vec![0u8; px.div_ceil(16) * 2 * px];
        let color = CreateBitmap(px as i32, px as i32, 1, 32, bits.as_ptr().cast());
        let mono = CreateBitmap(px as i32, px as i32, 1, 1, mask.as_ptr().cast());
        let info = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mono, hbmColor: color };
        let icon = if color.is_null() || mono.is_null() { null_mut() } else { CreateIconIndirect(&info) };
        DeleteObject(color);
        DeleteObject(mono);
        icon
    }
}

impl Tray {
    /// `None` only if the helper window cannot be created. A failed first `NIM_ADD` (shell not up yet) is retried on `TaskbarCreated`.
    pub fn new(proxy: EventLoopProxy<Ev>) -> Option<Tray> {
        // SAFETY: Win32 calls with valid, NUL-terminated wide strings; `inner` is boxed so its address stays stable until `Drop`.
        unsafe {
            let hinst = GetModuleHandleW(null());
            let class = wide("HWAXTray");
            let wc =
                WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst, lpszClassName: class.as_ptr(), ..zeroed() };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                0,
                class.as_ptr(),
                class.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            );
            if hwnd.is_null() {
                return None;
            }
            let px = GetSystemMetrics(SM_CXSMICON);
            let icon = LoadImageW(hinst, core::ptr::without_provenance::<u16>(1), IMAGE_ICON, px, px, LR_DEFAULTCOLOR)
                as HICON;
            let inner = Box::new(Inner {
                proxy,
                logo: icon,
                icon: Cell::new(icon),
                tip: RefCell::new("HWAX".into()),
                taskbar_created: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
                show_existing: crate::instance::show_message_id(),
            });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*inner as *const Inner as isize);
            add(hwnd, icon, "HWAX");
            Some(Tray { hwnd, inner, shown: None })
        }
    }

    /// `NIM_MODIFY` only when the integer, level or tooltip changed; the previous generated icon is destroyed after the swap.
    pub fn update(&mut self, st: TrayState) {
        if st.icon != self.shown {
            self.shown.clone_from(&st.icon);
            let (icon, tip) = match st.icon {
                Some((v, l, tip)) => (render(v, l), tip),
                None => (null_mut(), "HWAX".into()),
            };
            let icon = if icon.is_null() { self.inner.logo } else { icon };
            let old = self.inner.icon.replace(icon);
            modify(self.hwnd, icon, &tip);
            *self.inner.tip.borrow_mut() = tip;
            if old != self.inner.logo {
                // SAFETY: `old` was created by `render` and the shell no longer references it after the modify above.
                unsafe { DestroyIcon(old) };
            }
        }
        for (title, body) in st.balloons {
            balloon(self.hwnd, &title, &body);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: handles were created in `new`/`update` and are released exactly once.
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &data(self.hwnd));
            DestroyWindow(self.hwnd);
            if self.inner.icon.get() != self.inner.logo {
                DestroyIcon(self.inner.icon.get());
            }
            DestroyIcon(self.inner.logo);
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: USERDATA is null (before `new` sets it) or points at the live `Inner` owned by `Tray`.
    if let Some(t) = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Inner).as_ref() } {
        if msg == t.taskbar_created {
            add(hwnd, t.icon.get(), &t.tip.borrow());
            return 0;
        }
        if t.show_existing != 0 && msg == t.show_existing {
            let _ = t.proxy.send_event(Ev::Show);
            return 0;
        }
        if msg == CALLBACK {
            // The menu needs app state: the shell builds it from `Ev::TrayMenu` and calls `Tray::popup`.
            let ev = match lp as u32 & 0xFFFF {
                WM_LBUTTONUP => Some(Ev::Show),
                WM_RBUTTONUP => Some(Ev::TrayMenu),
                _ => None,
            };
            if let Some(ev) = ev {
                let _ = t.proxy.send_event(ev);
            }
            return 0;
        }
        // Broadcast to top-level windows, so this hidden one gets them without RegisterDeviceNotification.
        if msg == WM_POWERBROADCAST {
            if matches!(wp as u32, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND) {
                let _ = t.proxy.send_event(Ev::Resumed);
            }
            return 1;
        }
        if msg == WM_DEVICECHANGE {
            if matches!(wp as u32, DBT_DEVICEARRIVAL | DBT_DEVICEREMOVECOMPLETE | DBT_DEVNODES_CHANGED) {
                let _ = t.proxy.send_event(Ev::DevicesChanged);
            }
            return 1;
        }
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

impl Tray {
    /// Modal popup at the cursor; `SetForegroundWindow` + `WM_NULL` are required for it to dismiss on outside click.
    pub fn popup(&self, m: &TrayMenu) -> Option<TrayCmd> {
        let t = crate::tr::tr();
        let check = |on: bool| if on { MF_CHECKED } else { 0 };
        let sel = m.tray_sensor.as_deref();
        // SAFETY: the menus are created, tracked and destroyed within this call (destroying `root` frees its submenus).
        let cmd = unsafe {
            let item = |menu: HMENU, flags: MENU_ITEM_FLAGS, id: i32, text: &str| {
                AppendMenuW(menu, MF_STRING | flags, id as usize, menu_text(text).as_ptr());
            };
            let sensors = CreatePopupMenu();
            item(sensors, check(sel.is_none()), ID_TRAY_AUTO, t.tray_auto);
            item(sensors, check(sel == Some("")), ID_TRAY_NONE, t.tray_none);
            AppendMenuW(sensors, MF_SEPARATOR, 0, null());
            if m.sensors.is_empty() {
                item(sensors, MF_GRAYED, 0, t.tray_no_favorites);
            }
            for (i, (id, label)) in m.sensors.iter().enumerate() {
                item(sensors, check(sel == Some(id.as_str())), ID_TRAY_SENSOR + i as i32, label);
            }
            let layout = CreatePopupMenu();
            item(layout, check(m.widget_horizontal), ID_HORIZONTAL, t.widget_horizontal);
            item(layout, check(!m.widget_horizontal), ID_VERTICAL, t.widget_vertical);
            let root = CreatePopupMenu();
            item(root, 0, ID_OPEN, t.open_app);
            item(root, check(m.widget_shown), ID_WIDGET, t.widget_tray);
            item(root, check(m.widget_click_through), ID_CLICK_THROUGH, t.widget_click_through);
            AppendMenuW(root, MF_POPUP, layout as usize, menu_text(t.widget_layout).as_ptr());
            AppendMenuW(root, MF_POPUP, sensors as usize, menu_text(t.tray_value).as_ptr());
            AppendMenuW(root, MF_SEPARATOR, 0, null());
            item(root, 0, ID_EXIT, t.exit);
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            SetForegroundWindow(self.hwnd);
            let cmd = TrackPopupMenu(root, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, self.hwnd, null());
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
            DestroyMenu(root);
            cmd
        };
        cmd_for(cmd, m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_fit_every_icon_size() {
        for px in [16, 20, 24, 32, 48] {
            for v in [0, 7, 95, 100, 999, 5000] {
                let p = pixels(px, v, Level::Warn);
                assert_eq!(p.len(), px * px);
                assert!(p.contains(&0xFFFFB020) && p.contains(&0xFF1E1E22), "{px} {v}");
            }
        }
    }

    #[test]
    fn menu_ids_map_to_commands() {
        let m = TrayMenu {
            tray_sensor: None,
            sensors: vec![
                ("cpu.0.temp.package".into(), "CPU — Package".into()),
                ("gpu.0.temp.core".into(), "GPU".into()),
            ],
            widget_shown: false,
            widget_click_through: false,
            widget_horizontal: true,
        };
        assert_eq!(cmd_for(ID_OPEN, &m), Some(TrayCmd::Show));
        assert_eq!(cmd_for(ID_WIDGET, &m), Some(TrayCmd::ToggleWidget));
        assert_eq!(cmd_for(ID_CLICK_THROUGH, &m), Some(TrayCmd::ToggleClickThrough));
        assert_eq!(cmd_for(ID_EXIT, &m), Some(TrayCmd::Quit));
        assert_eq!(cmd_for(ID_HORIZONTAL, &m), Some(TrayCmd::WidgetHorizontal(true)));
        assert_eq!(cmd_for(ID_VERTICAL, &m), Some(TrayCmd::WidgetHorizontal(false)));
        assert_eq!(cmd_for(ID_TRAY_AUTO, &m), Some(TrayCmd::TraySensor(None)));
        assert_eq!(cmd_for(ID_TRAY_NONE, &m), Some(TrayCmd::TraySensor(Some(String::new()))));
        assert_eq!(cmd_for(ID_TRAY_SENSOR + 1, &m), Some(TrayCmd::TraySensor(Some("gpu.0.temp.core".into()))));
        // Dismissed menu (0), disabled placeholder, out-of-range and unknown ids do nothing.
        for id in [0, -1, 999, ID_TRAY_SENSOR + 2, i32::MAX] {
            assert_eq!(cmd_for(id, &m), None, "{id}");
        }
        assert_eq!(menu_text("A&B"), wide("A&&B"));
    }

    #[test]
    fn tooltip_follows_the_sensor_even_when_the_number_does_not_change() {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        let el = winit::event_loop::EventLoop::<Ev>::with_user_event().with_any_thread(true).build().unwrap();
        // No window: every Shell_NotifyIconW fails, so nothing appears in the notification area.
        let inner = Inner {
            proxy: el.create_proxy(),
            logo: null_mut(),
            icon: Cell::new(null_mut()),
            tip: RefCell::new("HWAX".into()),
            taskbar_created: 0,
            show_existing: 0,
        };
        let mut tray = Tray { hwnd: null_mut(), inner: Box::new(inner), shown: None };
        for tip in ["CPU 45", "GPU 45"] {
            tray.update(TrayState { icon: Some((45, Level::Normal, tip.into())), balloons: Vec::new() });
            assert_eq!(*tray.inner.tip.borrow(), tip);
        }
    }

    #[test]
    fn icon_is_created_and_released() {
        let icon = render(95, Level::Bad);
        assert!(!icon.is_null());
        // SAFETY: created just above and not used afterwards.
        unsafe { DestroyIcon(icon) };
    }
}
