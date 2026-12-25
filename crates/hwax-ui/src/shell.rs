//! Minimal winit + egui-winit + softbuffer host (replaces eframe to avoid loading a GPU driver).
use crate::raster::Raster;
use crate::tray::{Tray, TrayCmd, TrayMenu, TrayState};
use egui::ViewportId;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::monitor::MonitorHandle;
use winit::window::{Window, WindowId, WindowLevel};

pub struct CompactSpec {
    pub size: [f64; 2],
    pub pos: Option<[i32; 2]>,
    pub alpha: u8,
    /// Mouse input passes through the widget (WS_EX_TRANSPARENT | WS_EX_LAYERED via winit's cursor hit-test).
    pub click_through: bool,
}

pub trait App {
    /// Runs before every frame and also while minimized (no UI pass then).
    fn logic(&mut self, ctx: &egui::Context, minimized: bool);
    fn ui(&mut self, ui: &mut egui::Ui);
    fn close_to_tray(&self) -> bool;
    /// Polled after `logic`; balloons in the returned state are consumed.
    fn tray(&mut self) -> TrayState;
    fn compact(&self) -> Option<CompactSpec>;
    fn on_toggle_widget(&mut self);
    fn on_widget_moved(&mut self, pos: [i32; 2]);
    fn take_drag(&mut self) -> bool;
    fn widget_pos(&self) -> Option<[i32; 2]>;
    /// Flips the widget click-through preference (Settings toggle or `Ev::ToggleClickThrough` from the tray).
    fn on_toggle_click_through(&mut self);
    /// Saved main-window outer position (physical px) and inner size (logical px).
    fn main_geometry(&self) -> (Option<[i32; 2]>, Option<[f64; 2]>);
    /// Main window (not the widget) moved or resized; the app persists it debounced.
    fn on_main_geometry(&mut self, pos: [i32; 2], size: [f64; 2]);
    fn flush_prefs(&mut self);
    /// State for the tray context menu, built when it opens.
    fn tray_menu(&self) -> TrayMenu;
    /// Tray menu choices other than show / widget / quit, which the shell handles.
    fn on_tray_cmd(&mut self, cmd: TrayCmd);
    /// System resumed from sleep / devices were plugged or removed. Returns when `logic` next needs to run.
    fn on_resumed(&mut self) -> Option<Instant>;
    fn on_devices_changed(&mut self) -> Option<Instant>;
}

pub struct Options {
    pub title: &'static str,
    pub size: [f64; 2],
    pub min_size: [f64; 2],
    /// Start hidden in the tray (ignored when the tray icon is unavailable).
    pub start_hidden: bool,
}

/// Wake-ups for the event loop; `Show`/`TrayMenu`/`Resumed`/`DevicesChanged` come from the tray window.
pub enum Ev {
    Repaint(Instant),
    Show,
    ToggleWidget,
    /// Flips widget click-through; the way back when the widget itself ignores the mouse.
    ToggleClickThrough,
    Quit,
    TrayMenu,
    Resumed,
    DevicesChanged,
}

struct SavedNormal {
    pos: Option<PhysicalPosition<i32>>,
    size: PhysicalSize<u32>,
    maximized: bool,
}

struct Gfx {
    window: Rc<Window>,
    surface: softbuffer::Surface<Rc<Window>, Rc<Window>>,
    state: egui_winit::State,
    /// Title-bar theme last applied (follows the app theme, not Windows).
    light: Option<bool>,
}

struct Shell<A> {
    opts: Options,
    ctx: egui::Context,
    app: A,
    gfx: Option<Gfx>,
    raster: Raster,
    next: Option<Instant>,
    tray: Option<Tray>,
    hidden: bool,
    compact: bool,
    compact_size: Option<[f64; 2]>,
    compact_alpha: Option<u8>,
    compact_click_through: bool,
    saved_normal: Option<SavedNormal>,
}

/// Rough non-client frame (borders + title bar, logical px) added to the inner size when fitting the main window.
const FRAME_EST: [f64; 2] = [16.0, 39.0];

pub type Waker = Arc<dyn Fn() + Send + Sync>;

pub fn run<A: App>(
    opts: Options,
    make: impl FnOnce(&egui::Context, Waker, Waker) -> A,
) -> Result<(), winit::error::EventLoopError> {
    let event_loop = EventLoop::<Ev>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let ctx = egui::Context::default();
    ctx.set_request_repaint_callback(move |info| {
        if let Some(at) = Instant::now().checked_add(info.delay) {
            let _ = proxy.send_event(Ev::Repaint(at));
        }
    });
    let wake_proxy = event_loop.create_proxy();
    let waker: Waker = Arc::new(move || {
        let _ = wake_proxy.send_event(Ev::Repaint(Instant::now()));
    });
    let quit_proxy = event_loop.create_proxy();
    let quit: Waker = Arc::new(move || {
        let _ = quit_proxy.send_event(Ev::Quit);
    });
    let tray = Tray::new(event_loop.create_proxy());
    let hidden = opts.start_hidden && tray.is_some();
    let app = make(&ctx, waker, quit);
    let mut shell = Shell {
        opts,
        ctx,
        app,
        gfx: None,
        raster: Raster::default(),
        next: Some(Instant::now()),
        tray,
        hidden,
        compact: false,
        compact_size: None,
        compact_alpha: None,
        compact_click_through: false,
        saved_normal: None,
    };
    event_loop.run_app(&mut shell)
}

fn monitor_rects(monitors: impl Iterator<Item = MonitorHandle>) -> Vec<([i32; 2], [u32; 2])> {
    monitors
        .map(|m| {
            let p = m.position();
            let s = m.size();
            ([p.x, p.y], [s.width, s.height])
        })
        .collect()
}

fn set_window_alpha(window: &Window, alpha: Option<u8>) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetLayeredWindowAttributes, SetWindowLongPtrW, GWL_EXSTYLE, LWA_ALPHA, WS_EX_LAYERED,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::Win32(h) = handle.as_raw() else { return };
    let hwnd = h.hwnd.get() as HWND;
    // SAFETY: `hwnd` is the live window handle owned by winit.
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        match alpha {
            Some(a) => {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED as isize);
                SetLayeredWindowAttributes(hwnd, 0, a, LWA_ALPHA);
            }
            None => {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED as isize));
            }
        }
    }
}

/// Logic without a ui pass (hidden or minimized window). Returns what it asked the platform to do (clipboard).
pub(crate) fn logic_only(ctx: &egui::Context, logic: impl FnOnce(&egui::Context)) -> Vec<egui::OutputCommand> {
    // `run_logic` forgets the repaint requests already served; without it egui never forwards the same delay twice.
    ctx.run_logic(&egui::RawInput::default(), logic).platform_output.commands
}

impl<A: App> Shell<A> {
    fn minimized(&self) -> bool {
        self.hidden
            || self.gfx.as_ref().is_none_or(|g| {
                let s = g.window.inner_size();
                g.window.is_minimized().unwrap_or(false) || s.width == 0 || s.height == 0
            })
    }

    fn show(&mut self) {
        let Some(g) = &self.gfx else { return };
        self.hidden = false;
        g.window.set_visible(true);
        g.window.set_minimized(false);
        g.window.focus_window();
        self.next = Some(Instant::now());
    }

    /// Reports the normal (non-widget) window's current geometry; the app debounces the `ui.json` write.
    /// Skipped while hidden, minimized or maximized so the restored geometry is always a normal one.
    fn record_main_geometry(&mut self) {
        let Some(g) = &self.gfx else { return };
        if self.hidden
            || self.compact
            || !g.window.is_visible().unwrap_or(true)
            || g.window.is_minimized().unwrap_or(false)
            || g.window.is_maximized()
        {
            return;
        }
        let size = g.window.inner_size();
        let Ok(pos) = g.window.outer_position() else { return };
        if size.width == 0 || size.height == 0 {
            return;
        }
        let logical = size.to_logical::<f64>(g.window.scale_factor());
        self.app.on_main_geometry([pos.x, pos.y], [logical.width, logical.height]);
    }

    fn sync_window(&mut self) {
        let want = self.app.compact();
        let Some(g) = &self.gfx else { return };
        match (self.compact, want) {
            (false, Some(spec)) => {
                let maximized = g.window.is_maximized();
                if maximized {
                    g.window.set_maximized(false);
                }
                let size = g.window.inner_size();
                if size.width > 0 && size.height > 0 {
                    self.saved_normal = Some(SavedNormal { pos: g.window.outer_position().ok(), size, maximized });
                }
                self.compact = true;
                self.compact_size = Some(spec.size);
                g.window.set_decorations(false);
                g.window.set_resizable(false);
                g.window.set_window_level(WindowLevel::AlwaysOnTop);
                g.window.set_min_inner_size(Some(LogicalSize::new(160.0, 32.0)));
                let _ = g.window.request_inner_size(LogicalSize::new(spec.size[0], spec.size[1]));
                let sf = g.window.scale_factor();
                let phys = [(spec.size[0] * sf).round() as u32, (spec.size[1] * sf).round() as u32];
                let mons = monitor_rects(g.window.available_monitors());
                let target = spec.pos.unwrap_or_else(|| {
                    g.window.current_monitor().or_else(|| g.window.primary_monitor()).map_or([24, 24], |m| {
                        let p = m.position();
                        let s = m.size();
                        [p.x + s.width as i32 - phys[0] as i32 - 24, p.y + 24]
                    })
                });
                let clamped = crate::model::clamp_widget_pos(target, phys, &mons);
                g.window.set_outer_position(PhysicalPosition::new(clamped[0], clamped[1]));
                if spec.pos != Some(clamped) {
                    self.app.on_widget_moved(clamped);
                }
                let a = spec.alpha.clamp(140, 255);
                self.compact_alpha = Some(a);
                // winit rewrites the whole ex-style on hit-test changes: set it before the alpha's WS_EX_LAYERED.
                self.compact_click_through = spec.click_through;
                if spec.click_through {
                    let _ = g.window.set_cursor_hittest(false);
                }
                set_window_alpha(&g.window, Some(a));
                if self.hidden {
                    self.hidden = false;
                    g.window.set_visible(true);
                    g.window.set_minimized(false);
                }
                self.next = Some(Instant::now());
            }
            (true, Some(spec)) => {
                if self.compact_size != Some(spec.size) {
                    self.compact_size = Some(spec.size);
                    let _ = g.window.request_inner_size(LogicalSize::new(spec.size[0], spec.size[1]));
                    self.next = Some(Instant::now());
                }
                let a = spec.alpha.clamp(140, 255);
                let click_changed = self.compact_click_through != spec.click_through;
                if click_changed {
                    self.compact_click_through = spec.click_through;
                    let _ = g.window.set_cursor_hittest(!spec.click_through);
                }
                if self.compact_alpha != Some(a) || click_changed {
                    self.compact_alpha = Some(a);
                    set_window_alpha(&g.window, Some(a));
                }
            }
            (true, None) => {
                self.compact = false;
                self.compact_size = None;
                self.compact_alpha = None;
                self.app.flush_prefs();
                if std::mem::take(&mut self.compact_click_through) {
                    let _ = g.window.set_cursor_hittest(true);
                }
                set_window_alpha(&g.window, None);
                g.window.set_window_level(WindowLevel::Normal);
                g.window.set_decorations(true);
                g.window.set_resizable(true);
                g.window.set_min_inner_size(Some(LogicalSize::new(self.opts.min_size[0], self.opts.min_size[1])));
                if let Some(saved) = self.saved_normal.take() {
                    // Move first: crossing to a monitor with another scale rescales the size (winit, `WM_DPICHANGED`).
                    if let Some(pos) = saved.pos {
                        // Its monitor may have been unplugged while the widget was up.
                        let mons = monitor_rects(g.window.available_monitors());
                        let [x, y] = crate::model::restore_pos([pos.x, pos.y], [saved.size.width, saved.size.height], &mons);
                        g.window.set_outer_position(PhysicalPosition::new(x, y));
                    }
                    let _ = g.window.request_inner_size(saved.size);
                    if saved.maximized {
                        g.window.set_maximized(true);
                    }
                } else {
                    let _ = g.window.request_inner_size(LogicalSize::new(self.opts.size[0], self.opts.size[1]));
                }
                self.next = Some(Instant::now());
            }
            (false, None) => {}
        }
    }

    fn frame(&mut self) {
        let minimized = self.minimized();
        if minimized {
            let app = &mut self.app;
            let commands = logic_only(&self.ctx, |ctx| app.logic(ctx, true));
            // The clipboard needs no visible window; waiting for a ui pass would delay it until the window is opened.
            for c in commands {
                if let (egui::OutputCommand::CopyText(text), Some(g)) = (c, self.gfx.as_mut()) {
                    g.state.set_clipboard_text(text);
                }
            }
        } else {
            self.app.logic(&self.ctx, false);
        }
        let st = self.app.tray();
        if let Some(t) = &mut self.tray {
            t.update(st);
        }
        let Some(g) = self.gfx.as_mut() else { return };
        let light = crate::theme::is_light();
        if g.light != Some(light) {
            g.light = Some(light);
            g.window.set_theme(Some(if light { winit::window::Theme::Light } else { winit::window::Theme::Dark }));
        }
        if minimized {
            return;
        }
        let size = g.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        let mut input = g.state.take_egui_input(&g.window);
        if let Some(vp) = input.viewports.get_mut(&ViewportId::ROOT) {
            egui_winit::update_viewport_info(vp, &self.ctx, &g.window, false);
        }
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(input, |ui| app.ui(ui));
        g.state.handle_platform_output(&g.window, out.platform_output);
        let drag = self.app.take_drag();
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        self.raster.set_textures(&out.textures_delta);
        if g.surface.resize(w, h).is_ok() {
            if let Ok(mut buf) = g.surface.buffer_mut() {
                let clear =
                    if self.compact { crate::theme::DARK.bg } else { self.ctx.global_style().visuals.panel_fill };
                self.raster.render(&mut buf, w.get() as usize, h.get() as usize, &prims, out.pixels_per_point, clear);
                let _ = buf.present();
            }
        }
        self.raster.free_textures(&out.textures_delta);
        out.textures_delta.clear();
        if drag {
            let _ = g.window.drag_window();
        }
        self.sync_window();
    }
}

impl<A: App> ApplicationHandler<Ev> for Shell<A> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let (saved_pos, saved_size) = self.app.main_geometry();
        let mut size = saved_size.unwrap_or(self.opts.size);
        let mut pos = None;
        if let Some(p) = saved_pos {
            // Same clamping as the widget: a window saved on an unplugged monitor comes back on screen.
            let mons = monitor_rects(el.available_monitors());
            let sf = el
                .available_monitors()
                .find(|m| {
                    let (mp, ms) = (m.position(), m.size());
                    (mp.x..mp.x.saturating_add(ms.width as i32)).contains(&p[0])
                        && (mp.y..mp.y.saturating_add(ms.height as i32)).contains(&p[1])
                })
                .or_else(|| el.primary_monitor())
                .map_or(1.0, |m| m.scale_factor());
            let outer = [0, 1].map(|k| ((size[k] + FRAME_EST[k]) * sf).round() as u32);
            let (fp, fs) = crate::model::fit_window(p, outer, &mons);
            if fs != outer {
                size = [
                    (f64::from(fs[0]) / sf - FRAME_EST[0]).max(self.opts.min_size[0]),
                    (f64::from(fs[1]) / sf - FRAME_EST[1]).max(self.opts.min_size[1]),
                ];
            }
            pos = Some(PhysicalPosition::new(fp[0], fp[1]));
        }
        let mut attrs = Window::default_attributes()
            .with_title(self.opts.title)
            .with_visible(!self.hidden)
            .with_window_icon(winit::platform::windows::IconExtWindows::from_resource(1, None).ok())
            .with_inner_size(LogicalSize::new(size[0], size[1]))
            .with_min_inner_size(LogicalSize::new(self.opts.min_size[0], self.opts.min_size[1]));
        if let Some(p) = pos {
            attrs = attrs.with_position(p);
        }
        let window = match el.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(_) => return el.exit(),
        };
        let surface =
            softbuffer::Context::new(window.clone()).and_then(|c| softbuffer::Surface::new(&c, window.clone()));
        let Ok(surface) = surface else { return el.exit() };
        let state = egui_winit::State::new(
            self.ctx.clone(),
            ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        );
        if let Some(pos) = self.app.widget_pos() {
            let sf = window.scale_factor();
            let clamped = crate::model::clamp_widget_pos(
                pos,
                [(240.0 * sf).round() as u32, (120.0 * sf).round() as u32],
                &monitor_rects(window.available_monitors()),
            );
            if clamped != pos {
                self.app.on_widget_moved(clamped);
                self.app.flush_prefs();
            }
        }
        self.gfx = Some(Gfx { window, surface, state, light: None });
        self.next = Some(Instant::now());
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::Moved(_) | WindowEvent::Resized(_)) && !self.compact {
            self.record_main_geometry();
        }
        let Some(g) = self.gfx.as_mut() else { return };
        match event {
            WindowEvent::CloseRequested if self.tray.is_some() && self.app.close_to_tray() => {
                self.app.flush_prefs();
                g.window.set_visible(false);
                self.hidden = true;
                self.next = Some(Instant::now());
                return;
            }
            WindowEvent::CloseRequested => {
                self.app.flush_prefs();
                return el.exit();
            }
            WindowEvent::Moved(pos) if self.compact && !self.hidden && !g.window.is_minimized().unwrap_or(false) => {
                self.app.on_widget_moved([pos.x, pos.y]);
                return;
            }
            WindowEvent::RedrawRequested => {
                self.next = None;
                return self.frame();
            }
            _ => {}
        }
        let resp = g.state.on_window_event(&g.window, &event);
        if resp.repaint || matches!(event, WindowEvent::Resized(_)) {
            self.next = Some(Instant::now());
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ev: Ev) {
        match ev {
            Ev::Repaint(at) => self.next = Some(self.next.map_or(at, |n| n.min(at))),
            Ev::Show => self.show(),
            Ev::ToggleWidget => {
                self.app.on_toggle_widget();
                // Also when minimized: resizing a minimized window does not stick, restoring brings the old frame back.
                if self.minimized() {
                    self.show();
                }
                self.sync_window();
                self.next = Some(Instant::now());
            }
            Ev::ToggleClickThrough => {
                self.app.on_toggle_click_through();
                self.sync_window();
                self.next = Some(Instant::now());
            }
            Ev::Quit => {
                self.app.flush_prefs();
                el.exit();
            }
            Ev::TrayMenu => {
                let Some(t) = &self.tray else { return };
                // Nested modal loop: winit buffers events for its windows until this handler returns.
                match t.popup(&self.app.tray_menu()) {
                    Some(TrayCmd::Show) => self.show(),
                    Some(TrayCmd::ToggleWidget) => self.user_event(el, Ev::ToggleWidget),
                    Some(TrayCmd::ToggleClickThrough) => self.user_event(el, Ev::ToggleClickThrough),
                    Some(TrayCmd::Quit) => self.user_event(el, Ev::Quit),
                    Some(cmd) => {
                        self.app.on_tray_cmd(cmd);
                        self.sync_window();
                        self.next = Some(Instant::now());
                    }
                    None => {}
                }
            }
            Ev::Resumed | Ev::DevicesChanged => {
                let at = if matches!(ev, Ev::Resumed) { self.app.on_resumed() } else { self.app.on_devices_changed() };
                if let Some(at) = at {
                    self.next = Some(self.next.map_or(at, |n| n.min(at)));
                }
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        match self.next {
            Some(at) if at <= Instant::now() => {
                self.next = None;
                if self.minimized() {
                    self.frame();
                } else if let Some(g) = &self.gfx {
                    g.window.request_redraw();
                }
                el.set_control_flow(ControlFlow::Wait);
            }
            Some(at) => el.set_control_flow(ControlFlow::WaitUntil(at)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A timer asked for by `logic` must reach the event loop every time, not only the first.
    #[test]
    fn hidden_logic_can_ask_for_the_same_timer_again() {
        let ctx = egui::Context::default();
        let wakes = Arc::new(AtomicUsize::new(0));
        let seen = wakes.clone();
        ctx.set_request_repaint_callback(move |info| {
            if !info.delay.is_zero() {
                seen.fetch_add(1, Ordering::Relaxed);
            }
        });
        // A new context owes one immediate repaint: let it pass.
        logic_only(&ctx, |_| {});
        for n in 1..=3 {
            logic_only(&ctx, |ctx| ctx.request_repaint_after(std::time::Duration::from_secs(1)));
            assert_eq!(wakes.load(Ordering::Relaxed), n);
        }
    }
}
