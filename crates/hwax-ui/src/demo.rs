//! Draws the real UI with a simulated PC into video/PNG files, for the README and the promo video.
//! Needs `ffmpeg` in PATH: `HWAX_DEMO_DIR=<dir> cargo test -p hwax-ui demo -- --ignored`
use super::*;
use crate::tr::Lang;
use egui::{Event, PointerButton, Pos2, RawInput, Shape, ViewportId};
use std::collections::BTreeMap;
use std::f64::consts::TAU;
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};

const FPS: f64 = 30.0;
/// Simulated seconds between two sensor updates.
const TICK: f64 = 0.25;

const CPU: &str = "AMD Ryzen 7 9700X 8-Core Processor";
const GPU: &str = "NVIDIA GeForce RTX 5070 Ti";
const RAM: &str = "System RAM (32 GB)";
const SSD: &str = "NVMe SSD 2TB";
const NET: &str = "2.5GbE Ethernet";
const MB: &str = "X870E Motherboard";

type Row5 = (&'static str, &'static str, SensorUnit, f64, f64);

fn machine() -> Vec<SensorDescriptor> {
    use SensorCategory as C;
    use SensorUnit as U;
    let table: [(&str, C, &[Row5]); 6] = [
        (CPU, C::Cpu, &[
            ("cpu.0.temp.tctl", "CPU Temperature (Tctl/Tdie)", U::Celsius, 20.0, 95.0),
            ("cpu.0.load.total", "CPU Total Load", U::Percent, 0.0, 100.0),
            ("cpu.0.power.package", "CPU Package Power", U::Watt, 0.0, 250.0),
            ("cpu.0.clock.effective", "CPU Active Clock", U::Mhz, 0.0, 6000.0),
        ]),
        (GPU, C::Gpu, &[
            ("gpu.0.temp.core", "GPU Core Temperature", U::Celsius, 20.0, 88.0),
            ("gpu.0.temp.memory", "GPU Memory Junction Temperature", U::Celsius, 20.0, 110.0),
            ("gpu.0.load.core", "GPU Core Load", U::Percent, 0.0, 100.0),
            ("gpu.0.vram.used_mb", "VRAM Used", U::Megabyte, 0.0, 16384.0),
            ("gpu.0.clock.core", "GPU Core Clock", U::Mhz, 0.0, 3090.0),
            ("gpu.0.power", "GPU Power", U::Watt, 0.0, 350.0),
            ("gpu.0.fan.0.rpm", "GPU Fan Speed", U::Rpm, 0.0, 3000.0),
        ]),
        (RAM, C::Memory, &[
            ("ram.0.load", "Memory Load", U::Percent, 0.0, 100.0),
            ("ram.0.used_gb", "Memory Used", U::Gigabyte, 0.0, 31.4),
            ("ram.dimm.1.temp", "DIMM 2 Temperature", U::Celsius, 20.0, 95.0),
        ]),
        (SSD, C::Storage, &[
            ("storage.0.temp", "Drive Temperature", U::Celsius, 20.0, 85.0),
            ("storage.0.life", "Life Remaining", U::Percent, 0.0, 100.0),
            ("storage.0.read_mbps", "Read Rate", U::Mbps, 0.0, 7000.0),
            ("storage.0.write_mbps", "Write Rate", U::Mbps, 0.0, 7000.0),
        ]),
        (NET, C::Network, &[
            ("net.0.rx_kbps", "Download", U::Kbps, 0.0, 305_175.0),
            ("net.0.tx_kbps", "Upload", U::Kbps, 0.0, 305_175.0),
        ]),
        (MB, C::Motherboard, &[
            ("mb.0.fan.0", "CPU Fan", U::Rpm, 0.0, 3000.0),
            ("mb.0.fan.1", "Pump Fan", U::Rpm, 0.0, 3000.0),
            ("mb.0.temp.4", "MOS Temperature", U::Celsius, 20.0, 110.0),
        ]),
    ];
    let mut out = Vec::new();
    for (device, category, rows) in table {
        for &(id, name, unit, min_expected, max_expected) in rows {
            out.push(SensorDescriptor { id: id.into(), device: device.into(), name: name.into(), category, unit, min_expected, max_expected });
        }
    }
    for n in 0..16 {
        out.push(SensorDescriptor {
            id: format!("cpu.0.load.core.{n}"),
            device: CPU.into(),
            name: format!("CPU Thread #{n} Load"),
            category: C::Cpu,
            unit: U::Percent,
            min_expected: 0.0,
            max_expected: 100.0,
        });
    }
    out
}

fn ports() -> Vec<DeviceInfo> {
    use hwax_protocol::{DevicePort, PcieLink, PortBus, PortRoot};
    [("gpu.0", 5, 16, PortRoot::Cpu), ("storage.0", 5, 4, PortRoot::Cpu), ("net.0", 2, 1, PortRoot::Chipset)]
        .map(|(id, generation, width, root)| {
            let link = PcieLink { generation, width, max_generation: generation, max_width: width };
            DeviceInfo { id: id.into(), port: DevicePort { bus: PortBus::Pcie, link: Some(link), gbps: None, root: Some(root) } }
        })
        .to_vec()
}

/// Slow drift plus ripple in -1..=1, repeatable.
fn wob(t: f64, seed: f64) -> f64 {
    ((t * 0.9 + seed * 1.7).sin() * 0.5 + (t * 2.3 + seed * 3.1).sin() * 0.3 + (t * 5.1 + seed * 0.7).sin() * 0.2).clamp(-1.0, 1.0)
}

/// A PC whose load follows `game` (0 = desktop, 1 = playing); temperatures lag behind it.
struct Pc {
    heat: f64,
}

impl Pc {
    fn tick(&mut self, t: f64, game: f64) -> BTreeMap<SensorId, f64> {
        self.heat += (game - self.heat) * 0.06;
        let (g, h) = (game, self.heat);
        let mut v: BTreeMap<SensorId, f64> = [
            ("cpu.0.temp.tctl", 43.0 + 30.0 * h + 2.2 * wob(t, 1.0)),
            ("cpu.0.load.total", 4.0 + 49.0 * g + (2.0 + 6.0 * g) * wob(t, 2.0)),
            ("cpu.0.power.package", 24.0 + 66.0 * g + (2.0 + 5.0 * g) * wob(t, 3.0)),
            ("cpu.0.clock.effective", 3400.0 + 1850.0 * g + 90.0 * wob(t, 4.0)),
            ("gpu.0.temp.core", 36.0 + 29.0 * h + 0.9 * wob(t, 5.0)),
            ("gpu.0.temp.memory", 40.0 + 32.0 * h + 0.9 * wob(t, 6.0)),
            ("gpu.0.load.core", (3.0 + 94.0 * g + (2.0 + 1.5 * g) * wob(t, 7.0)).clamp(0.0, 99.0)),
            ("gpu.0.vram.used_mb", 1450.0 + 9300.0 * h + 40.0 * wob(t, 8.0)),
            ("gpu.0.clock.core", 420.0 + 2320.0 * g + 35.0 * wob(t, 9.0)),
            ("gpu.0.power", 22.0 + 246.0 * g + (2.0 + 11.0 * g) * wob(t, 10.0)),
            ("gpu.0.fan.0.rpm", if h > 0.35 { 1480.0 * h + 14.0 * wob(t, 11.0) } else { 0.0 }),
            ("ram.0.load", 34.0 + 21.0 * h + 0.4 * wob(t, 12.0)),
            ("ram.0.used_gb", (34.0 + 21.0 * h + 0.4 * wob(t, 12.0)) * 0.314),
            ("ram.dimm.1.temp", 38.0 + 7.0 * h),
            ("storage.0.temp", 39.0 + 8.0 * h),
            ("storage.0.life", 99.0),
            ("storage.0.read_mbps", (6.0 + 420.0 * g * (0.5 + 0.5 * wob(t, 13.0))).max(0.0)),
            ("storage.0.write_mbps", 3.0 + 9.0 * (0.5 + 0.5 * wob(t, 14.0))),
            ("net.0.rx_kbps", 90.0 + 1900.0 * g * (0.6 + 0.4 * wob(t, 15.0))),
            ("net.0.tx_kbps", 30.0 + 260.0 * g * (0.6 + 0.4 * wob(t, 16.0))),
            ("mb.0.fan.0", 720.0 + 640.0 * h + 9.0 * wob(t, 17.0)),
            ("mb.0.fan.1", 1850.0 + 420.0 * h + 9.0 * wob(t, 18.0)),
            ("mb.0.temp.4", 41.0 + 13.0 * h),
        ]
        .map(|(k, x)| (k.to_owned(), x))
        .into();
        for n in 0..16 {
            let x = 4.0 + 49.0 * g + (3.0 + 22.0 * g) * wob(t, 20.0 + f64::from(n));
            v.insert(format!("cpu.0.load.core.{n}"), x.clamp(0.0, 100.0));
        }
        v
    }
}

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn texts(s: &Shape, out: &mut Vec<(String, Rect)>) {
    match s {
        Shape::Text(t) => out.push((t.galley.text().to_owned(), t.visual_bounding_rect())),
        Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
        _ => {}
    }
}

/// One off-screen window: steps simulated time, feeds the UI and (once `record` is on) writes every frame.
struct Film {
    ctx: egui::Context,
    app: App,
    raster: raster::Raster,
    size: egui::Vec2,
    ppp: f32,
    t: f64,
    next_tick: f64,
    pc: Pc,
    /// Keeps the subscription channel open, so the status bar counts the sensors being read.
    _sent: Receiver<ClientMessage>,
    /// Simulated load over time.
    game: fn(f64) -> f64,
    cursor: Pos2,
    labels: Vec<(String, Rect)>,
    out: Option<Child>,
    /// `x y pressed` per recorded frame (logical px): the video draws the pointer itself.
    track: String,
    buf: Vec<u32>,
}

impl Film {
    fn new(size: egui::Vec2, ppp: f32, game: fn(f64) -> f64) -> Self {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        tr::set(Lang::En);
        let mut app = App::new(std::sync::Arc::new(|| {}));
        let (tx, sent) = std::sync::mpsc::channel();
        (app.tx, app.rx) = (tx, std::sync::mpsc::channel().1);
        // Default prefs have no file: nothing is saved to the real ones.
        app.prefs = Prefs::default();
        (app.prefs.theme, app.prefs.lang) = (ThemeChoice::Dark, Lang::En);
        app.collapsed.clear();
        app.labels = model::Labels::default();
        app.conn = Conn::Connected;
        app.kernel = Some(KernelStatus::Active { driver: "PawnIO 2.2.0".into() });
        app.version = Some(env!("CARGO_PKG_VERSION").into());
        app.daemon = Some(DaemonSettings { external_access: true, pawnio_enabled: true });
        app.pawnio_installed = true;
        app.devices = ports();
        app.set_sensors(machine());
        Film {
            ctx,
            app,
            raster: raster::Raster::default(),
            size,
            ppp,
            t: 0.0,
            next_tick: 0.0,
            pc: Pc { heat: 0.0 },
            _sent: sent,
            game,
            cursor: Pos2::new(-50.0, -50.0),
            labels: Vec::new(),
            out: None,
            track: String::new(),
            buf: Vec::new(),
        }
    }

    fn px(&self) -> (usize, usize) {
        // Even sizes: 4:2:0 video needs them.
        let e = |v: f32| (v * self.ppp / 2.0).round() as usize * 2;
        (e(self.size.x), e(self.size.y))
    }

    fn feed(&mut self) {
        let values = self.pc.tick(self.t, (self.game)(self.t));
        self.app.on_message(ServerMessage::Tick { ts_ms: 0, values });
        // The chart uses wall-clock time: put the last point where the simulated clock is.
        for h in self.app.chart_history.values_mut() {
            if let Some(p) = h.back_mut() {
                p.0 = self.t;
            }
        }
        self.app.balloons.clear();
    }

    fn step(&mut self, events: Vec<Event>, down: bool) {
        while self.t >= self.next_tick {
            self.feed();
            self.next_tick += TICK;
        }
        shell::App::logic(&mut self.app, &self.ctx, false);
        let (w, h) = self.px();
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.t),
            events,
            ..Default::default()
        };
        input.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(self.ppp);
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(input, |ui| shell::App::ui(app, ui));
        self.labels.clear();
        for s in &out.shapes {
            texts(&s.shape, &mut self.labels);
        }
        let prims = self.ctx.tessellate(std::mem::take(&mut out.shapes), out.pixels_per_point);
        self.raster.set_textures(&out.textures_delta);
        self.buf.resize(w * h, 0);
        let clear = if self.app.compact { theme::DARK.bg } else { self.ctx.global_style().visuals.panel_fill };
        self.raster.render(&mut self.buf, w, h, &prims, out.pixels_per_point, clear);
        self.raster.free_textures(&out.textures_delta);
        out.textures_delta.clear();
        if let Some(c) = &mut self.out {
            let rgb: Vec<u8> = self.buf.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]).collect();
            c.stdin.as_mut().unwrap().write_all(&rgb).unwrap();
            self.track.push_str(&format!("{:.1} {:.1} {}\n", self.cursor.x, self.cursor.y, u8::from(down)));
        }
        self.t += 1.0 / FPS;
    }

    fn wait(&mut self, secs: f64) {
        for _ in 0..(secs * FPS).round() as usize {
            self.step(vec![], false);
        }
    }

    /// Skips simulated time without drawing.
    fn skip(&mut self, secs: f64) {
        self.t += secs;
        while self.t >= self.next_tick {
            let now = std::mem::replace(&mut self.t, self.next_tick);
            self.feed();
            self.t = now;
            self.next_tick += TICK;
        }
        self.step(vec![], false);
        self.step(vec![], false);
    }

    fn find(&self, text: &str) -> Pos2 {
        let r = self.labels.iter().find(|(s, _)| s == text);
        r.unwrap_or_else(|| panic!("{text:?} is not on screen: {:?}", self.labels.iter().map(|l| &l.0).collect::<Vec<_>>())).1.center()
    }

    fn glide(&mut self, to: Pos2, secs: f64) {
        let from = self.cursor;
        let n = (secs * FPS).round() as usize;
        for i in 1..=n {
            self.cursor = from + (to - from) * smooth(i as f64 / n as f64) as f32;
            self.step(vec![Event::PointerMoved(self.cursor)], false);
        }
    }

    fn click(&mut self, button: PointerButton) {
        for pressed in [true, false] {
            let ev = Event::PointerButton { pos: self.cursor, button, pressed, modifiers: Default::default() };
            self.step(vec![ev], pressed);
            self.wait(0.07);
        }
    }

    fn ffmpeg(&self, dir: &Path, name: &str, args: &[&str]) -> Child {
        let (w, h) = self.px();
        Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", &format!("{w}x{h}"), "-r", &FPS.to_string(), "-i", "-"])
            .args(args)
            .arg(dir.join(name))
            .stdin(Stdio::piped())
            .spawn()
            .expect("ffmpeg must be in PATH")
    }

    fn record(&mut self, dir: &Path, name: &str) {
        self.out = Some(self.ffmpeg(dir, &format!("{name}.mkv"), &["-c:v", "libx264rgb", "-crf", "0", "-preset", "ultrafast"]));
    }

    fn cut(&mut self, dir: &Path, name: &str) {
        let mut c = self.out.take().unwrap();
        drop(c.stdin.take());
        assert!(c.wait().unwrap().success());
        std::fs::write(dir.join(format!("{name}.track")), std::mem::take(&mut self.track)).unwrap();
    }

    fn png(&mut self, dir: &Path, name: &str) {
        self.out = Some(self.ffmpeg(dir, name, &["-frames:v", "1", "-update", "1"]));
        self.step(vec![], false);
        let mut c = self.out.take().unwrap();
        drop(c.stdin.take());
        assert!(c.wait().unwrap().success());
        self.track.clear();
    }

    fn chart(&mut self, ids: &[&str]) {
        for id in ids {
            self.app.toggle_chart_sensor(id);
        }
    }
}

/// Desktop for two seconds, then a game starts.
fn game_start(t: f64) -> f64 {
    smooth((t - 32.0) / 2.5)
}

fn playing(t: f64) -> f64 {
    0.93 + 0.07 * (t / 7.0 * TAU).sin()
}

fn film_main(dir: &Path) {
    let mut f = Film::new(vec2(1120.0, 700.0), 1.5, game_start);
    f.app.sparkline = true;
    f.skip(30.0);
    f.cursor = Pos2::new(760.0, 640.0);
    f.record(dir, "main");
    f.wait(1.6);
    f.glide(f.find("CPU Temperature (Tctl/Tdie)"), 0.7);
    f.wait(0.15);
    f.click(PointerButton::Secondary);
    f.wait(0.35);
    let item = f.find(tr().chart_add);
    f.glide(item, 0.45);
    f.click(PointerButton::Primary);
    f.wait(0.3);
    f.glide(f.find("GPU Core Temperature"), 0.6);
    f.click(PointerButton::Secondary);
    f.wait(0.3);
    let item = f.find(tr().chart_add);
    f.glide(item, 0.4);
    f.click(PointerButton::Primary);
    f.glide(Pos2::new(905.0, 480.0), 0.7);
    f.wait(5.0);
    f.cut(dir, "main");
}

fn film_widget(dir: &Path, name: &str, horizontal: bool) {
    let mut f = Film::new(vec2(400.0, 200.0), 3.0, playing);
    f.app.prefs.widget_horizontal = horizontal;
    f.app.prefs.widget_sensors =
        Some(["cpu.0.temp.tctl", "gpu.0.temp.core", "gpu.0.load.core", "gpu.0.power"].map(String::from).to_vec());
    f.app.compact = true;
    f.skip(40.0);
    f.step(vec![], false);
    let s = f.app.compact_spec().size;
    f.size = vec2(s[0] as f32, s[1] as f32);
    f.step(vec![], false);
    f.png(dir, &format!("{name}.png"));
    f.record(dir, name);
    f.wait(6.0);
    f.cut(dir, name);
}

fn stills(dir: &Path) {
    let mut f = Film::new(vec2(1120.0, 700.0), 2.0, playing);
    f.app.sparkline = true;
    f.chart(&["cpu.0.temp.tctl", "gpu.0.temp.core"]);
    f.skip(75.0);
    f.png(dir, "main-dark.png");
    f.app.prefs.theme = ThemeChoice::Light;
    f.app.theme_dirty = true;
    f.wait(0.5);
    f.png(dir, "main-light.png");
    f.record(dir, "light");
    f.wait(4.0);
    f.cut(dir, "light");
    f.app.prefs.theme = ThemeChoice::Dark;
    f.app.theme_dirty = true;
    f.record(dir, "dark");
    f.wait(4.0);
    f.cut(dir, "dark");
    f.app.settings_open = true;
    f.wait(0.6);
    f.png(dir, "settings.png");
}

#[test]
#[ignore = "writes videos and images, needs ffmpeg and HWAX_DEMO_DIR"]
fn demo() {
    let dir = PathBuf::from(std::env::var_os("HWAX_DEMO_DIR").expect("set HWAX_DEMO_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    // The theme is per thread: every scene gets its own.
    std::thread::scope(|s| {
        s.spawn(|| film_main(&dir));
        s.spawn(|| film_widget(&dir, "widget-horizontal", true));
        s.spawn(|| film_widget(&dir, "widget-vertical", false));
        s.spawn(|| stills(&dir));
    });
}
