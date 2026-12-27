#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod alerts;
mod autostart;
mod bars;
mod cells;
mod chart;
mod diag;
mod host;
mod instance;
mod model;
mod net;
mod order;
mod pawnio_mgr;
mod raster;
mod record;
mod settings_ui;
mod shell;
mod svc;
mod table;
mod theme;
mod tr;
mod tray;
mod update;
mod view;
mod widget;

use egui::{vec2, Align, Color32, CornerRadius, FontId, Layout, Margin, Rect, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};
use egui_plot::{HLine, Line, LineStyle, Plot, PlotPoints};
use hwax_protocol::{
    ClientMessage, DaemonSettings, DeviceInfo, KernelStatus, SensorCategory, SensorDescriptor, SensorId, SensorUnit, ServerMessage,
};
use model::{
    AlertState, AlertThreshold, AutoRecord, AutoRecordAction, Pill, Prefs, Stats, CHART_HISTORY_LEN, HISTORY_LEN,
    MAX_CHART_SENSORS, TOTAL_POWER_ID,
};
use cells::{
    collapse_icon, label_editor, label_menu, level_bar, order_menu, paint_row_fx, paint_stripe, show_row_tooltip,
    val_block, value_cell, UNIT_W,
};
use chart::sparkline;
use net::NetEvent;
use order::{group_neighbors, item_neighbors, item_order_key};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};
use theme::{accent, pal, semibold, ThemeChoice};
use tr::{tr, Lang};
use tray::{Level, TrayState};
#[cfg(test)]
use widget::WIDGET_HORIZ_H;

const ROW_H: f32 = 26.0;
const TOOL_H: f32 = 30.0;
const SEARCH_MIN_W: f32 = 180.0;
const SEARCH_MAX_W: f32 = 260.0;
const GROUP_H: f32 = 32.0;
const SERIES_MIN: usize = 4;
const MAX_QUERY_CHARS: usize = 64;
const STATS_MIN_W: f32 = 720.0;
const STATS_SPARK_MIN_W: f32 = 870.0;

struct Editing {
    key: String,
    buf: String,
    focus: bool,
}

#[derive(Clone, PartialEq, Eq)]
enum DragKind {
    Group(String),
    Item { group_key: String, item_key: String },
}

struct DragState {
    kind: DragKind,
    orig_group_order: Vec<String>,
    orig_item_order: Option<(String, Vec<String>)>,
    moved: bool,
    grab_x: f32,
    grab_offset_y: f32,
    ghost_y: f32,
    line_y: Option<f32>,
    started_at: Instant,
    last_frame: Instant,
}

enum DragGhost<'a> {
    Group { accent: Color32, badge: &'static str, name: &'a str, count: usize },
    Item {
        accent: Color32,
        icon: model::SensorIcon,
        icon_col: Color32,
        name: Cow<'a, str>,
        val: Option<(String, &'static str, Color32)>,
    },
}

enum LabelAction {
    Start(String, String),
    Set(String, String),
    ClearAlerts(String),
    ToggleWidget(String),
    ToggleFavorite(String),
    ToggleHidden(String),
    ToggleChart(String),
    MoveGroup(String, String),
    MoveItem(String, String, String),
    ResetGroupOrder,
    ResetItemOrder(String),
    Cancel,
}

fn device_key(group_key: &str) -> String {
    format!("device:{group_key}")
}

fn sensor_key(id: &str) -> String {
    format!("sensor:{id}")
}

const ALERT_WARN_PREFIX: &str = "alert_warn:";
const ALERT_CRIT_PREFIX: &str = "alert_crit:";
const REFRESH_COOLDOWN: Duration = Duration::from_secs(3);
const DEVICE_REFRESH_DEBOUNCE: Duration = Duration::from_secs(2);
const RESUME_REFRESH_DELAY: Duration = Duration::from_secs(3);
const HW_REFRESH_MAX_WAIT: Duration = Duration::from_secs(10);
const SETTLE_FLASH_DUR: Duration = Duration::from_millis(320);
const DRAG_LIFT_SECS: f32 = 0.10;
const CHART_PANEL_H: f32 = 190.0;
const INTERVAL_CHOICES: [(u64, &str); 4] = [(250, "250 ms"), (500, "500 ms"), (1000, "1 s"), (2000, "2 s")];
const OPACITY_CHOICES: [(u8, &str); 4] = [(179, "70%"), (217, "85%"), (235, "92%"), (255, "100%")];

fn alert_state_key(is_crit: bool, id: &str) -> String {
    if is_crit {
        format!("crit:{id}")
    } else {
        format!("warn:{id}")
    }
}

fn hms(secs: u64) -> String {
    format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

enum Conn {
    Connecting,
    Connected,
    Retry { at: Instant, error: String },
}

struct Sensor {
    d: SensorDescriptor,
    icon: model::SensorIcon,
    search: String,
    stats: Stats,
}

enum Item {
    One(usize),
    /// Sensors whose names differ only by `#N` (e.g. per-thread load); collapsed by default.
    Series {
        key: String,
        label: String,
        sensors: Vec<usize>,
    },
}

struct Group {
    key: String,
    cat: Option<SensorCategory>,
    device: String,
    /// Where the device is plugged in; empty if unknown.
    port: String,
    items: Vec<Item>,
}

enum Row {
    Group { g: usize, n: usize, open: bool },
    Series { g: usize, it: usize, n: usize, open: bool },
    Sensor { g: usize, it: usize, i: usize, depth: u8 },
}

struct App {
    tx: Sender<ClientMessage>,
    /// Cuts the network thread's retry wait short.
    kick: Sender<()>,
    rx: Receiver<NetEvent>,
    conn: Conn,
    /// Connected but no readings: the service is stuck.
    ticks: model::TickWatch,
    svc: svc::SvcRepair,
    /// Pending `sensors.refresh` after resume / device hot-plug.
    hw_refresh: model::Debounce,
    version: Option<String>,
    kernel: Option<KernelStatus>,
    /// Daemon hardware probe report, shown only in the copied diagnostics.
    probe_report: Vec<String>,
    devices: Vec<DeviceInfo>,
    last_error: Option<String>,
    logged_error: Option<String>,
    list_ok: bool,
    sensors: Vec<Sensor>,
    index: HashMap<SensorId, usize>,
    groups: Vec<Group>,
    collapsed: HashSet<String>,
    /// Width of the category pills in the previous frame (search box wraps below them when tight).
    pills_w: f32,
    open_series: HashSet<String>,
    query: String,
    pill: Pill,
    sparkline: bool,
    history: HashMap<usize, VecDeque<f64>>,
    visible: Vec<usize>,
    visible_mask: Vec<bool>,
    sent: Option<Vec<SensorId>>,
    sent_interval_ms: Option<u64>,
    labels: model::Labels,
    editing: Option<Editing>,
    prefs: Prefs,
    show_hidden: bool,
    theme_dirty: bool,
    next_sys_check: Instant,
    settings_open: bool,
    changelog_open: bool,
    usermode_banner_dismissed: bool,
    /// Last value confirmed by the daemon; switches never show an optimistic value.
    daemon: Option<DaemonSettings>,
    pending_settings: bool,
    autostart: bool,
    updater: Option<update::Updater>,
    pawnio_mgr: Option<pawnio_mgr::PawnIoMgr>,
    pawnio_installed: bool,
    pending_pawnio_uninstall: Option<Instant>,
    rec: Option<record::Recorder>,
    last_csv: Option<PathBuf>,
    auto_rec: AutoRecord,
    total_power_idx: Option<usize>,
    power_components: Vec<usize>,
    gpu_load_sensors: Vec<usize>,
    alert_state: HashMap<String, AlertState>,
    balloons: Vec<(String, String)>,
    tray_idx: Option<usize>,
    compact: bool,
    widget_horiz_w: Option<f64>,
    widget_horiz_sig: Vec<usize>,
    drag_requested: bool,
    prefs_save_at: Option<Instant>,
    refresh_cooldown_until: Option<Instant>,
    /// While set, the subscription covers every sensor until this instant, then the diagnostics text is copied.
    diag_collect: Option<Instant>,
    diag_copied_until: Option<Instant>,
    chart_sensors: Vec<SensorId>,
    chart_history: HashMap<SensorId, VecDeque<(f64, f64)>>,
    chart_epoch: Instant,
    dragging: Option<DragState>,
    settle_flash: Option<(DragKind, Instant)>,
}

const SYS_THEME_EVERY: Duration = Duration::from_secs(3);

impl App {
    fn new(wake: shell::Waker) -> Self {
        let (tx, kick, rx) = net::spawn(wake.clone());
        let prefs = Prefs::load();
        let collapsed: HashSet<String> = prefs.collapsed_groups.iter().cloned().collect();
        App {
            tx,
            kick,
            rx,
            conn: Conn::Connecting,
            ticks: model::TickWatch::default(),
            svc: svc::SvcRepair::new(wake.clone()),
            hw_refresh: model::Debounce::default(),
            version: None,
            kernel: None,
            probe_report: Vec::new(),
            devices: Vec::new(),
            last_error: None,
            logged_error: None,
            list_ok: false,
            sensors: Vec::new(),
            index: HashMap::new(),
            groups: Vec::new(),
            collapsed,
            pills_w: 0.0,
            open_series: HashSet::new(),
            query: String::new(),
            pill: Pill::All,
            sparkline: false,
            history: HashMap::new(),
            visible: Vec::new(),
            visible_mask: Vec::new(),
            sent: None,
            sent_interval_ms: None,
            labels: model::Labels::load(),
            editing: None,
            prefs,
            show_hidden: false,
            theme_dirty: true,
            next_sys_check: Instant::now(),
            settings_open: false,
            changelog_open: false,
            usermode_banner_dismissed: false,
            daemon: None,
            pending_settings: false,
            autostart: autostart::enabled(),
            updater: None,
            pawnio_mgr: Some(pawnio_mgr::PawnIoMgr::new(wake.clone())),
            pawnio_installed: if cfg!(test) { false } else { pawnio_mgr::is_installed() },
            pending_pawnio_uninstall: None,
            rec: None,
            last_csv: None,
            auto_rec: AutoRecord::default(),
            total_power_idx: None,
            power_components: Vec::new(),
            gpu_load_sensors: Vec::new(),
            alert_state: HashMap::new(),
            balloons: Vec::new(),
            tray_idx: None,
            compact: false,
            widget_horiz_w: None,
            widget_horiz_sig: Vec::new(),
            drag_requested: false,
            prefs_save_at: None,
            refresh_cooldown_until: None,
            diag_collect: None,
            diag_copied_until: None,
            chart_sensors: Vec::new(),
            chart_history: HashMap::new(),
            chart_epoch: Instant::now(),
            dragging: None,
            settle_flash: None,
        }
    }

    fn schedule_prefs_save(&mut self) {
        self.prefs_save_at = Some(Instant::now() + Duration::from_millis(500));
    }

    fn can_refresh(&self, now: Instant) -> bool {
        matches!(self.conn, Conn::Connected) && self.refresh_cooldown_until.is_none_or(|at| now >= at)
    }

    fn request_refresh(&mut self, now: Instant) -> bool {
        if !self.can_refresh(now) {
            return false;
        }
        if self.tx.send(ClientMessage::SensorsRefresh).is_ok() {
            self.refresh_cooldown_until = Some(now + REFRESH_COOLDOWN);
            true
        } else {
            false
        }
    }

    /// Connected and the readings on screen are current.
    fn live(&self) -> bool {
        matches!(self.conn, Conn::Connected) && !self.ticks.stale()
    }

    fn watch_ticks(&mut self, ctx: &egui::Context) {
        let interval = Duration::from_millis(self.sent_interval_ms.unwrap_or_default());
        if let Some(left) = self.ticks.check(Instant::now(), interval) {
            ctx.request_repaint_after(left);
        }
    }

    /// Retry the daemon connection now instead of waiting out the backoff.
    fn reconnect_now(&mut self) {
        if matches!(self.conn, Conn::Retry { .. }) && self.kick.send(()).is_ok() {
            self.conn = Conn::Connecting;
        }
    }

    /// Sends the debounced hardware refresh once due and connected, respecting the manual-refresh cooldown.
    fn pump_hw_refresh(&mut self, ctx: &egui::Context) {
        let Some(due) = self.hw_refresh.due() else { return };
        let now = Instant::now();
        if now < due {
            return ctx.request_repaint_after(due - now);
        }
        // Not connected: fires right after the next `Connected` (drained just before this in `logic`).
        if !matches!(self.conn, Conn::Connected) {
            return;
        }
        if self.request_refresh(now) {
            self.hw_refresh.clear();
        } else if let Some(until) = self.refresh_cooldown_until.filter(|&u| u > now) {
            self.hw_refresh.defer(until);
            ctx.request_repaint_after(until - now);
        } else {
            self.hw_refresh.clear();
        }
    }

    fn toggle_favorite(&mut self, id: &str) {
        if !self.prefs.favorites.remove(id) && self.prefs.favorites.len() < model::MAX_FAVORITES {
            self.prefs.favorites.insert(id.to_owned());
        }
        if let Err(e) = self.prefs.save() {
            self.last_error = Some(e);
        }
    }

    fn toggle_hidden(&mut self, id: &str) {
        if !self.prefs.hidden.remove(id) && self.prefs.hidden.len() < model::MAX_HIDDEN {
            self.prefs.hidden.insert(id.to_owned());
        }
        if let Err(e) = self.prefs.save() {
            self.last_error = Some(e);
        }
    }

    fn display_name(&self, i: usize) -> Cow<'_, str> {
        let s = &self.sensors[i];
        self.labels.get(&sensor_key(&s.d.id)).map_or_else(|| tr().sensor_name(&s.d.id, &s.d.name), Cow::Borrowed)
    }

    /// Severity level for the tray icon, matching the table's semantic value status and alert threshold.
    fn level(&self, i: usize) -> Level {
        let s = &self.sensors[i];
        let Some(v) = s.stats.cur else { return Level::Normal };
        match model::value_status(&s.d, v, self.prefs.alerts.get(&s.d.id).copied()) {
            model::ValueStatus::Bad => Level::Bad,
            model::ValueStatus::Warn => Level::Warn,
            _ => Level::Normal,
        }
    }

    fn init_changelog(&mut self, current: &str) {
        if model::should_show_changelog(
            self.prefs.loaded_from_disk,
            self.prefs.last_seen_version.as_deref(),
            current,
        ) {
            self.changelog_open = true;
        } else if self.prefs.last_seen_version.as_deref() != Some(current) {
            self.prefs.last_seen_version = Some(current.to_owned());
            let _ = self.prefs.save();
        }
    }

    /// Chosen sensor, or (automatic) CPU temp → GPU temp → CPU load.
    fn refresh_tray(&mut self) {
        self.tray_idx = match self.prefs.tray_sensor.as_deref() {
            Some("") => None,
            Some(id) => self.index.get(id).copied(),
            None => ["cpu.0.temp.package", "cpu.0.temp.tctl"]
                .iter()
                .find_map(|id| self.index.get(*id).copied())
                .or_else(|| {
                    self.sensors
                        .iter()
                        .position(|s| s.d.category == SensorCategory::Cpu && s.d.unit == SensorUnit::Celsius)
                })
                .or_else(|| {
                    ["gpu.0.temp.core", "gpu.0.temp.gpu", "gpu.0.temp.edge"]
                        .iter()
                        .find_map(|id| self.index.get(*id).copied())
                })
                .or_else(|| {
                    self.sensors
                        .iter()
                        .position(|s| s.d.category == SensorCategory::Gpu && s.d.unit == SensorUnit::Celsius)
                })
                .or_else(|| self.index.get("cpu.0.load.total").copied())
                .or_else(|| {
                    self.sensors
                        .iter()
                        .position(|s| s.d.category == SensorCategory::Cpu && s.d.unit == SensorUnit::Percent)
                }),
        };
    }

    fn tray_state(&mut self) -> TrayState {
        let icon = self.tray_idx.filter(|_| self.live()).and_then(|i| {
            let s = &self.sensors[i];
            let n = s.stats.cur?.round().clamp(0.0, 999.0) as u32;
            Some((
                n,
                self.level(i),
                format!("HWAX — {} {n} {}", self.display_name(i), model::format_parts(0.0, s.d.unit).1),
            ))
        });
        TrayState { icon, balloons: std::mem::take(&mut self.balloons) }
    }

    /// Resolves the theme choice to the palette + egui style; `System` is re-read every few seconds.
    fn apply_theme(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let system = self.prefs.theme == ThemeChoice::System;
        if !self.theme_dirty && !(system && now >= self.next_sys_check) {
            return;
        }
        let forced = std::mem::take(&mut self.theme_dirty);
        self.next_sys_check = now + SYS_THEME_EVERY;
        let light = match self.prefs.theme {
            ThemeChoice::Dark => false,
            ThemeChoice::Light => true,
            ThemeChoice::System => theme::system_light().unwrap_or(false),
        };
        if !forced && light == theme::is_light() {
            return;
        }
        ctx.request_repaint();
        theme::set_light(light);
        ctx.set_theme(if light { egui::Theme::Light } else { egui::Theme::Dark });
    }

    fn drain(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                NetEvent::Connected => {
                    diag::write("INFO", "connected to the service");
                    self.conn = Conn::Connected;
                    self.ticks = model::TickWatch::default();
                    self.svc.reset();
                    self.list_ok = false;
                    self.sent = None;
                    self.sent_interval_ms = None;
                }
                NetEvent::Disconnected { retry_in, error } => {
                    if !matches!(&self.conn, Conn::Retry { error: e, .. } if *e == error) {
                        diag::write("WARN", &format!("service connection: {error}"));
                    }
                    self.conn = Conn::Retry { at: Instant::now() + retry_in, error };
                    self.ticks = model::TickWatch::default();
                    self.sent = None;
                    self.sent_interval_ms = None;
                    self.pending_settings = false;
                    self.probe_report.clear();
                }
                NetEvent::Msg(m) => self.on_message(m),
            }
        }
    }

    fn on_message(&mut self, m: ServerMessage) {
        match m {
            ServerMessage::Status { version, kernel_status } => {
                self.version = Some(version);
                self.kernel = Some(kernel_status);
            }
            ServerMessage::SensorsListResult { sensors, devices } => {
                self.devices = devices;
                self.set_sensors(sensors);
            }
            ServerMessage::Tick { mut values, .. } => {
                let now = Instant::now();
                self.ticks.tick(now);
                let t_sec = now.saturating_duration_since(self.chart_epoch).as_secs_f64();
                let mut power_tick = false;
                let mut max_gpu_load: Option<f64> = None;
                for (id, &v) in &values {
                    let Some(&i) = self.index.get(id) else { continue };
                    self.sensors[i].stats.push(v);
                    self.check_alert(id, i, v, now);
                    if self.sparkline && self.visible_mask.get(i).copied().unwrap_or(false) {
                        model::push_history(
                            self.history.entry(i).or_insert_with(|| VecDeque::with_capacity(HISTORY_LEN)),
                            v,
                        );
                    }
                    if !self.chart_sensors.is_empty() && self.chart_sensors.iter().any(|c| c == id) {
                        model::push_chart_history(
                            self.chart_history
                                .entry(id.clone())
                                .or_insert_with(|| VecDeque::with_capacity(CHART_HISTORY_LEN)),
                            t_sec,
                            v,
                        );
                    }
                    if v.is_finite() {
                        if model::is_total_power_component(id, self.sensors[i].d.unit) {
                            power_tick = true;
                        }
                        if model::is_gpu_core_load(id) {
                            max_gpu_load = Some(max_gpu_load.map_or(v, |m| m.max(v)));
                        }
                    }
                }
                let total_power = if power_tick {
                    self.total_power_idx.and_then(|tp| {
                        let sum = model::compute_total_power(
                            self.power_components.iter().map(|&ci| self.sensors[ci].stats.cur),
                        )?;
                        self.sensors[tp].stats.push(sum);
                        self.check_alert(TOTAL_POWER_ID, tp, sum, now);
                        if self.sparkline && self.visible_mask.get(tp).copied().unwrap_or(false) {
                            model::push_history(
                                self.history.entry(tp).or_insert_with(|| VecDeque::with_capacity(HISTORY_LEN)),
                                sum,
                            );
                        }
                        if self.chart_sensors.iter().any(|c| c == TOTAL_POWER_ID) {
                            model::push_chart_history(
                                self.chart_history
                                    .entry(TOTAL_POWER_ID.to_owned())
                                    .or_insert_with(|| VecDeque::with_capacity(CHART_HISTORY_LEN)),
                                t_sec,
                                sum,
                            );
                        }
                        Some(sum)
                    })
                } else {
                    None
                };
                if self.prefs.auto_record {
                    if self.rec.is_some() && !self.auto_rec.is_active() {
                        self.auto_rec.reset();
                    } else {
                        match self.auto_rec.update(max_gpu_load, now) {
                            AutoRecordAction::Start => {
                                if !self.start_recording() {
                                    self.auto_rec.reset();
                                }
                            }
                            AutoRecordAction::Stop => self.stop_recording(),
                            AutoRecordAction::None => {}
                        }
                    }
                }
                if let Some(r) = &mut self.rec {
                    if let Some(sum) = total_power {
                        values.insert(TOTAL_POWER_ID.to_owned(), sum);
                    }
                    if let Err(e) = r.row(&values) {
                        self.last_error = Some((tr().rec_err)(&e.to_string()));
                        self.stop_recording();
                    }
                }
            }
            ServerMessage::Diagnostics { lines } => self.probe_report = lines,
            ServerMessage::Settings(s) => {
                self.daemon = Some(s);
                self.pending_settings = false;
            }
            ServerMessage::Error { code, message } => {
                self.pending_settings = false;
                self.last_error = Some(format!("{code:?}: {message}"));
            }
        }
    }

    /// Replaces the sensor list at any time (first list, PawnIO toggle); stats/history survive by id.
    fn set_sensors(&mut self, mut list: Vec<SensorDescriptor>) {
        let mut hist: HashMap<SensorId, VecDeque<f64>> =
            self.history.drain().map(|(i, h)| (self.sensors[i].d.id.clone(), h)).collect();
        let mut old: HashMap<SensorId, Stats> = self.sensors.drain(..).map(|s| (s.d.id, s.stats)).collect();
        list.sort_by(|a, b| {
            (model::category_rank(a.category), &a.device).cmp(&(model::category_rank(b.category), &b.device))
        });
        self.groups.clear();
        self.index.clear();
        self.total_power_idx = None;
        self.power_components.clear();
        self.gpu_load_sensors.clear();
        let power_max: f64 =
            list.iter().filter(|d| model::is_total_power_component(&d.id, d.unit)).map(|d| d.max_expected).sum();
        if list.iter().any(|d| model::is_total_power_component(&d.id, d.unit)) {
            let t = tr();
            let d = SensorDescriptor {
                id: TOTAL_POWER_ID.into(),
                device: t.system.into(),
                name: t.total_power.into(),
                category: SensorCategory::Motherboard,
                unit: SensorUnit::Watt,
                min_expected: 0.0,
                max_expected: power_max.max(100.0),
            };
            self.groups.push(Group {
                key: "Virtual|Power".into(),
                cat: None,
                device: t.power.into(),
                port: String::new(),
                items: vec![Item::One(0)],
            });
            self.index.insert(d.id.clone(), 0);
            let stats = old.remove(&d.id).unwrap_or_default();
            if let Some(h) = hist.remove(&d.id) {
                self.history.insert(0, h);
            }
            let icon = model::sensor_icon(&d);
            self.sensors.push(Sensor { search: String::new(), d, icon, stats });
            self.total_power_idx = Some(0);
        }
        for d in list {
            let i = self.sensors.len();
            let key = format!("{:?}|{}", d.category, d.device);
            if self.groups.last().is_none_or(|g| g.key != key) {
                self.groups.push(Group {
                    key,
                    cat: Some(d.category),
                    device: d.device.clone(),
                    port: String::new(),
                    items: Vec::new(),
                });
            }
            if let Some(g) = self.groups.last_mut() {
                // Devices of the same model share a group: list each different port once.
                if let Some(port) = model::device_port(&self.devices, &d.id).map(|p| p.to_string()) {
                    if !g.port.split(" / ").any(|p| p == port) {
                        if !g.port.is_empty() {
                            g.port.push_str(" / ");
                        }
                        g.port.push_str(&port);
                    }
                }
                g.items.push(Item::One(i));
            }
            if model::is_total_power_component(&d.id, d.unit) {
                self.power_components.push(i);
            }
            if model::is_gpu_core_load(&d.id) {
                self.gpu_load_sensors.push(i);
            }
            self.index.insert(d.id.clone(), i);
            let stats = old.remove(&d.id).unwrap_or_default();
            if let Some(h) = hist.remove(&d.id) {
                self.history.insert(i, h);
            }
            let icon = model::sensor_icon(&d);
            self.sensors.push(Sensor { search: String::new(), d, icon, stats });
        }
        for g in &mut self.groups {
            let templates: Vec<Option<String>> = g
                .items
                .iter()
                .map(|it| match it {
                    Item::One(i) => model::series_template(&self.sensors[*i].d.name),
                    Item::Series { .. } => None,
                })
                .collect();
            let mut items: Vec<Item> = Vec::new();
            for (it, t) in std::mem::take(&mut g.items).into_iter().zip(&templates) {
                let (Item::One(i), Some(t)) = (&it, t) else {
                    items.push(it);
                    continue;
                };
                if templates.iter().filter(|x| x.as_ref() == Some(t)).count() < SERIES_MIN {
                    items.push(it);
                    continue;
                }
                let key = format!("{}|{t}", g.key);
                match items.iter_mut().find(|x| matches!(x, Item::Series { key: k, .. } if *k == key)) {
                    Some(Item::Series { sensors, .. }) => sensors.push(*i),
                    _ => items.push(Item::Series { key, label: t.clone(), sensors: vec![*i] }),
                }
            }
            g.items = items;
        }
        self.apply_custom_order();
        self.visible.clear();
        self.visible_mask = vec![false; self.sensors.len()];
        self.list_ok = true;
        self.sent = None;
        self.sent_interval_ms = None;
        self.refresh_tray();
        self.refresh_search();
        self.compute_view();
    }
}

struct OrderMenu<'a> {
    up: Option<LabelAction>,
    down: Option<LabelAction>,
    reset_group: bool,
    reset_items: Option<&'a str>,
}

struct SensorMenu<'a> {
    wkey: &'a str,
    ckey: &'a str,
    thr: Option<AlertThreshold>,
    id: &'a str,
    is_fav: bool,
    is_hidden: bool,
    in_chart: bool,
    chart_full: bool,
    in_widget: bool,
    full: bool,
}

fn main() -> Result<(), winit::error::EventLoopError> {
    let start_hidden = std::env::args().any(|a| a == "--tray");
    let Some(_instance_guard) = instance::acquire(start_hidden) else {
        return Ok(());
    };
    diag::init();
    let opts = shell::Options { title: "HWAX", size: [1120.0, 680.0], min_size: [640.0, 360.0], start_hidden };
    shell::run(opts, |ctx, wake, quit| {
        theme::install(ctx);
        let mut app = App::new(wake.clone());
        app.init_changelog(env!("CARGO_PKG_VERSION"));
        tr::set(app.prefs.lang);
        app.updater = Some(update::Updater::spawn(app.prefs.check_updates, wake, quit));
        app.apply_theme(ctx);
        app
    })
}

#[cfg(test)]
mod app_tests;
#[cfg(test)]
mod demo;
