//! Minimal winit + egui-winit + softbuffer host (replaces eframe to avoid loading a GPU driver).
use crate::raster::Raster;
use crate::tray::{Tray, TrayState};
use egui::ViewportId;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

pub trait App {
    /// Runs before every frame and also while minimized (no UI pass then).
    fn logic(&mut self, ctx: &egui::Context, minimized: bool);
    fn ui(&mut self, ui: &mut egui::Ui);
    fn close_to_tray(&self) -> bool;
    /// Polled after `logic`; balloons in the returned state are consumed.
    fn tray(&mut self) -> TrayState;
}

pub struct Options {
    pub title: &'static str,
    pub size: [f64; 2],
    pub min_size: [f64; 2],
    /// Start hidden in the tray (ignored when the tray icon is unavailable).
    pub start_hidden: bool,
}

/// Wake-ups for the event loop; `Show`/`Quit` come from the tray.
pub enum Ev {
    Repaint(Instant),
    Show,
    Quit,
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
}

pub type Waker = Arc<dyn Fn() + Send + Sync>;

pub fn run<A: App>(opts: Options, make: impl FnOnce(&egui::Context, Waker, Waker) -> A) -> Result<(), winit::error::EventLoopError> {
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
    let mut shell = Shell { opts, ctx, app, gfx: None, raster: Raster::default(), next: Some(Instant::now()), tray, hidden };
    event_loop.run_app(&mut shell)
}

impl<A: App> Shell<A> {
    fn minimized(&self) -> bool {
        self.hidden || self.gfx.as_ref().is_none_or(|g| {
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

    fn frame(&mut self) {
        let minimized = self.minimized();
        self.app.logic(&self.ctx, minimized);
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
        let prims = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        self.raster.set_textures(&out.textures_delta);
        if g.surface.resize(w, h).is_ok() {
            if let Ok(mut buf) = g.surface.buffer_mut() {
                let clear = self.ctx.global_style().visuals.panel_fill;
                self.raster.render(&mut buf, w.get() as usize, h.get() as usize, &prims, out.pixels_per_point, clear);
                let _ = buf.present();
            }
        }
        self.raster.free_textures(&out.textures_delta);
        out.textures_delta.clear();
    }
}

impl<A: App> ApplicationHandler<Ev> for Shell<A> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(self.opts.title)
            .with_visible(!self.hidden)
            .with_window_icon(winit::platform::windows::IconExtWindows::from_resource(1, None).ok())
            .with_inner_size(LogicalSize::new(self.opts.size[0], self.opts.size[1]))
            .with_min_inner_size(LogicalSize::new(self.opts.min_size[0], self.opts.min_size[1]));
        let window = match el.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(_) => return el.exit(),
        };
        let surface = softbuffer::Context::new(window.clone()).and_then(|c| softbuffer::Surface::new(&c, window.clone()));
        let Ok(surface) = surface else { return el.exit() };
        let state = egui_winit::State::new(
            self.ctx.clone(),
            ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        );
        self.gfx = Some(Gfx { window, surface, state, light: None });
        self.next = Some(Instant::now());
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(g) = self.gfx.as_mut() else { return };
        match event {
            WindowEvent::CloseRequested if self.tray.is_some() && self.app.close_to_tray() => {
                g.window.set_visible(false);
                self.hidden = true;
                self.next = Some(Instant::now());
                return;
            }
            WindowEvent::CloseRequested => return el.exit(),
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
            Ev::Quit => el.exit(),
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
