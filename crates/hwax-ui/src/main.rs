#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod diag;
mod instance;
mod model;
mod net;
mod pawnio_mgr;
mod raster;
mod record;
mod shell;
mod svc;
mod theme;
mod tr;
mod tray;
mod update;

use egui::{vec2, Align, Color32, CornerRadius, FontId, Layout, Margin, Rect, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};
use egui_plot::{HLine, Line, LineStyle, Plot, PlotPoints};
use hwax_protocol::{
    ClientMessage, DaemonSettings, KernelStatus, SensorCategory, SensorDescriptor, SensorId, SensorUnit, ServerMessage,
};
use model::{
    AlertState, AlertThreshold, AutoRecord, AutoRecordAction, Pill, Prefs, Stats, CHART_HISTORY_LEN, HISTORY_LEN,
    MAX_CHART_SENSORS, TOTAL_POWER_ID,
};
use net::NetEvent;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};
use theme::{accent, pal, semibold, ThemeChoice};
use tr::{tr, Lang};
use tray::{Level, TrayState};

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
    svc: svc::SvcRepair,
    /// Pending `sensors.refresh` after resume / device hot-plug.
    hw_refresh: model::Debounce,
    version: Option<String>,
    kernel: Option<KernelStatus>,
    /// Daemon hardware probe report, shown only in the copied diagnostics.
    probe_report: Vec<String>,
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

const WIDGET_W: f64 = 256.0;
const WIDGET_ROW_H: f32 = 24.0;
const WIDGET_HORIZ_H: f64 = 34.0;
/// Width estimate per tag character (semibold 9.5 px caps) for the first horizontal-widget frame.
const WIDGET_TAG_CHAR_W: f64 = 6.5;

fn horiz_sensor_width(unit: SensorUnit) -> f64 {
    match unit {
        SensorUnit::Percent => 66.0,
        SensorUnit::Celsius | SensorUnit::Watt => 68.0,
        SensorUnit::Hour => 70.0,
        SensorUnit::Volt | SensorUnit::Gigabyte => 72.0,
        SensorUnit::Mhz | SensorUnit::Rpm | SensorUnit::Megabyte => 78.0,
        SensorUnit::Kbps => 80.0,
        SensorUnit::Mbps => 88.0,
        SensorUnit::Count => 48.0,
    }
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
            svc: svc::SvcRepair::new(wake.clone()),
            hw_refresh: model::Debounce::default(),
            version: None,
            kernel: None,
            probe_report: Vec::new(),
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

    /// After a failed connection attempt, and while a repair is running or its outcome is pending a reconnect.
    fn show_service_fix(&self) -> bool {
        match self.conn {
            Conn::Connected => false,
            Conn::Retry { .. } => true,
            Conn::Connecting => *self.svc.op() != svc::RepairOp::Idle,
        }
    }

    /// "Start / repair service" button and its outcome, shown while the daemon is unreachable.
    fn service_fix_ui(&mut self, ui: &mut Ui) {
        let t = tr();
        let busy = *self.svc.op() == svc::RepairOp::Busy;
        if ui.add_enabled(!busy, egui::Button::new(t.svc_fix_btn)).on_hover_text(t.svc_fix_tip).clicked() {
            self.svc.start();
        }
        let (text, col) = match self.svc.op() {
            svc::RepairOp::Idle => return,
            svc::RepairOp::Busy => (Cow::Borrowed(t.svc_fix_busy), pal().text_dim),
            svc::RepairOp::Done(svc::Fix::Start) => (Cow::Borrowed(t.svc_started), pal().ok),
            svc::RepairOp::Done(svc::Fix::Install) => (Cow::Borrowed(t.svc_installed), pal().ok),
            svc::RepairOp::Done(svc::Fix::None) => (Cow::Borrowed(t.svc_running), pal().text_dim),
            svc::RepairOp::Failed(e) => (Cow::Owned((t.svc_failed)(e)), pal().bad),
        };
        ui.add(egui::Label::new(RichText::new(text.as_ref()).size(12.0).color(col)).truncate());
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

    fn toggle_chart_sensor(&mut self, id: &str) {
        if let Some(pos) = self.chart_sensors.iter().position(|x| x == id) {
            self.chart_sensors.remove(pos);
            self.chart_history.remove(id);
        } else if self.chart_sensors.len() < MAX_CHART_SENSORS {
            self.chart_sensors.push(id.to_owned());
        }
    }

    fn default_widget_indices(&self) -> Vec<usize> {
        let cpu = ["cpu.0.temp.package", "cpu.0.temp.tctl"].iter().find_map(|id| self.index.get(*id).copied()).or_else(
            || self.sensors.iter().position(|s| s.d.category == SensorCategory::Cpu && s.d.unit == SensorUnit::Celsius),
        );
        let gpu = ["gpu.0.temp.core", "gpu.0.temp.gpu", "gpu.0.temp.edge"]
            .iter()
            .find_map(|id| self.index.get(*id).copied())
            .or_else(|| {
                self.sensors.iter().position(|s| s.d.category == SensorCategory::Gpu && s.d.unit == SensorUnit::Celsius)
            });
        [cpu, gpu].into_iter().flatten().collect()
    }

    fn widget_indices(&self) -> Vec<usize> {
        match &self.prefs.widget_sensors {
            Some(ids) => {
                ids.iter().filter_map(|id| self.index.get(id).copied()).take(model::MAX_WIDGET_SENSORS).collect()
            }
            None => self.default_widget_indices(),
        }
    }

    fn toggle_widget_sensor(&mut self, id: &str) {
        if self.prefs.widget_sensors.is_none() {
            let defaults = self.default_widget_indices().into_iter().map(|i| self.sensors[i].d.id.clone()).collect();
            self.prefs.widget_sensors = Some(defaults);
        }
        let list = self.prefs.widget_sensors.as_mut().unwrap();
        if let Some(pos) = list.iter().position(|x| x == id) {
            list.remove(pos);
        } else if list.len() < model::MAX_WIDGET_SENSORS {
            list.push(id.to_owned());
        }
        if let Err(e) = self.prefs.save() {
            self.last_error = Some(e);
        }
    }

    fn compact_spec(&self) -> shell::CompactSpec {
        let ids = self.widget_indices();
        let size = if self.prefs.widget_horizontal {
            let est = if ids.is_empty() {
                180.0
            } else {
                let tags = |i: usize| {
                    if self.prefs.widget_labels {
                        self.widget_tag(i).chars().count() as f64 * WIDGET_TAG_CHAR_W + 4.0
                    } else {
                        0.0
                    }
                };
                (106.0 + ids.iter().map(|&i| horiz_sensor_width(self.sensors[i].d.unit) + tags(i)).sum::<f64>())
                    .clamp(160.0, 960.0)
            };
            let w = self.widget_horiz_w.filter(|_| self.widget_horiz_sig == ids).unwrap_or(est).clamp(160.0, 960.0);
            [w, WIDGET_HORIZ_H]
        } else {
            [WIDGET_W, 44.0 + ids.len().max(1) as f64 * (f64::from(WIDGET_ROW_H) + 2.0)]
        };
        shell::CompactSpec {
            size,
            pos: self.prefs.widget_pos,
            alpha: self.prefs.widget_alpha.clamp(140, 255),
            click_through: self.prefs.widget_click_through,
        }
    }

    /// Short tag for sensor `i` in the horizontal widget (short rename, else derived from its id).
    fn widget_tag(&self, i: usize) -> &str {
        let s = &self.sensors[i];
        model::widget_tag(&s.d.id, s.d.category, self.labels.get(&sensor_key(&s.d.id)))
    }

    fn toggle_click_through(&mut self) {
        self.prefs.widget_click_through = !self.prefs.widget_click_through;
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
        let icon = self.tray_idx.filter(|_| matches!(self.conn, Conn::Connected)).and_then(|i| {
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

    fn set_alert(&mut self, id: &str, is_crit: bool, text: &str) {
        let parsed = if text.trim().is_empty() {
            None
        } else if let Some(t) = model::parse_threshold(text) {
            Some(t)
        } else {
            self.last_error = Some(tr().bad_threshold.into());
            return;
        };
        let mut entry = self.prefs.alerts.get(id).copied().unwrap_or_default();
        if is_crit {
            entry.crit = parsed;
        } else {
            entry.warn = parsed;
        }
        if let Some(s) = entry.sanitized() {
            self.prefs.alerts.insert(id.to_owned(), s);
        } else {
            self.prefs.alerts.remove(id);
        }
        self.alert_state.remove(&alert_state_key(is_crit, id));
        if let Err(e) = self.prefs.save() {
            self.last_error = Some(e);
        }
    }

    fn clear_alerts(&mut self, id: &str) {
        self.prefs.alerts.remove(id);
        self.alert_state.remove(&alert_state_key(false, id));
        self.alert_state.remove(&alert_state_key(true, id));
        if let Err(e) = self.prefs.save() {
            self.last_error = Some(e);
        }
    }

    fn check_alert(&mut self, id: &str, i: usize, v: f64, now: Instant) {
        let Some(&thr) = self.prefs.alerts.get(id).filter(|_| self.prefs.notify_alerts && v.is_finite()) else {
            return;
        };
        let crit_fired = thr
            .crit
            .is_some_and(|c| self.alert_state.entry(alert_state_key(true, id)).or_default().update(v, c, now));
        let warn_fired = thr
            .warn
            .is_some_and(|w| self.alert_state.entry(alert_state_key(false, id)).or_default().update(v, w, now));
        if crit_fired {
            if let Some(c) = thr.crit {
                let s = &self.sensors[i];
                let (n, u) = model::format_parts(v, s.d.unit);
                let (t, _) = model::format_parts(c, s.d.unit);
                let msg =
                    (format!("HWAX: {} {n} {u}", self.display_name(i)), (tr().alert_crit_body)(&s.d.device, &t, u));
                self.balloons.push(msg);
            }
        } else if warn_fired && !thr.crit.is_some_and(|c| v >= c) {
            if let Some(w) = thr.warn {
                let s = &self.sensors[i];
                let (n, u) = model::format_parts(v, s.d.unit);
                let (t, _) = model::format_parts(w, s.d.unit);
                let msg = (format!("HWAX: {} {n} {u}", self.display_name(i)), (tr().balloon_body)(&s.d.device, &t, u));
                self.balloons.push(msg);
            }
        }
    }

    fn start_recording(&mut self) -> bool {
        match record::Recorder::start(self.sensors.iter().map(|s| &s.d)) {
            Ok(r) => {
                self.last_csv = None;
                self.rec = Some(r);
                true
            }
            Err(e) => {
                self.last_error = Some(e);
                false
            }
        }
    }

    fn stop_recording(&mut self) {
        self.auto_rec.reset();
        let Some(r) = self.rec.take() else { return };
        self.last_csv = Some(r.path.clone());
        if let Err(e) = r.finish() {
            self.last_error = Some((tr().rec_err)(&e.to_string()));
        }
    }

    fn toggle_recording(&mut self) {
        if self.rec.is_some() {
            return self.stop_recording();
        }
        self.start_recording();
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
            ServerMessage::SensorsListResult { sensors } => self.set_sensors(sensors),
            ServerMessage::Tick { mut values, .. } => {
                let now = Instant::now();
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
                self.groups.push(Group { key, cat: Some(d.category), device: d.device.clone(), items: Vec::new() });
            }
            if let Some(g) = self.groups.last_mut() {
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

    fn apply_custom_order(&mut self) {
        model::apply_order(&mut self.groups, &self.prefs.group_order, |g| g.key.as_str());
        let sensors = &self.sensors;
        for g in &mut self.groups {
            if let Some(order) = self.prefs.item_order.get(&g.key) {
                if !order.is_empty() && g.items.len() >= 2 {
                    g.items.sort_by_key(|it| {
                        let k = item_order_key(sensors, it);
                        order.iter().position(|o| o == k).unwrap_or(usize::MAX)
                    });
                }
            }
        }
    }

    fn sort_groups_default(&mut self) {
        self.groups.sort_by(|a, b| {
            (a.cat.map_or(0u8, |c| model::category_rank(c) + 1), a.device.as_str())
                .cmp(&(b.cat.map_or(0u8, |c| model::category_rank(c) + 1), b.device.as_str()))
        });
    }

    fn sort_group_items_default(&mut self, group_key: &str) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.key == group_key) {
            g.items.sort_by_key(|it| match it {
                Item::One(i) => *i,
                Item::Series { sensors, .. } => sensors.first().copied().unwrap_or(usize::MAX),
            });
        }
    }

    fn apply_move_group(&mut self, src: &str, dst: &str) -> bool {
        let cur: Vec<String> = self.groups.iter().map(|g| g.key.clone()).collect();
        if let Some(next) =
            model::reorder_keys_preserving(&cur, &self.prefs.group_order, src, dst, model::MAX_GROUP_ORDER)
        {
            self.prefs.group_order = next;
            self.apply_custom_order();
            true
        } else {
            false
        }
    }

    fn apply_move_item(&mut self, group_key: &str, src: &str, dst: &str) -> bool {
        if !self.prefs.item_order.contains_key(group_key)
            && self.prefs.item_order.len() >= model::MAX_ITEM_ORDER_GROUPS
        {
            return false;
        }
        let Some(g) = self.groups.iter().find(|g| g.key == group_key) else { return false };
        let cur: Vec<String> = g.items.iter().map(|it| item_order_key(&self.sensors, it).to_owned()).collect();
        let existing = self.prefs.item_order.get(group_key).map_or(&[][..], Vec::as_slice);
        if let Some(next) =
            model::reorder_keys_preserving(&cur, existing, src, dst, model::MAX_ITEM_ORDER_PER_GROUP)
        {
            self.prefs.item_order.insert(group_key.to_owned(), next);
            self.apply_custom_order();
            true
        } else {
            false
        }
    }

    fn move_group(&mut self, src: &str, dst: &str) {
        if self.apply_move_group(src, dst) {
            self.settle_flash = Some((DragKind::Group(src.to_owned()), Instant::now()));
            self.schedule_prefs_save();
        }
    }

    fn move_item(&mut self, group_key: &str, src: &str, dst: &str) {
        if self.apply_move_item(group_key, src, dst) {
            self.settle_flash = Some((
                DragKind::Item { group_key: group_key.to_owned(), item_key: src.to_owned() },
                Instant::now(),
            ));
            self.schedule_prefs_save();
        }
    }

    fn cancel_drag(&mut self, drag: DragState) {
        self.prefs.group_order = drag.orig_group_order;
        if self.prefs.group_order.is_empty() {
            self.sort_groups_default();
        }
        if let Some((gk, orig)) = drag.orig_item_order {
            if orig.is_empty() {
                self.prefs.item_order.remove(&gk);
                self.sort_group_items_default(&gk);
            } else {
                self.prefs.item_order.insert(gk, orig);
            }
        }
        self.apply_custom_order();
    }

    fn reset_group_order(&mut self) {
        self.prefs.group_order.clear();
        self.sort_groups_default();
        self.schedule_prefs_save();
    }

    fn reset_item_order(&mut self, group_key: &str) {
        if self.prefs.item_order.remove(group_key).is_some() {
            self.sort_group_items_default(group_key);
            self.schedule_prefs_save();
        }
    }

    fn refresh_virtual_labels(&mut self) {
        let t = tr();
        if let Some(tp) = self.total_power_idx {
            self.sensors[tp].d.device = t.system.into();
            self.sensors[tp].d.name = t.total_power.into();
        }
        if let Some(g) = self.groups.iter_mut().find(|g| g.cat.is_none()) {
            g.device = t.power.into();
        }
        self.refresh_search();
    }

    fn refresh_search(&mut self) {
        let t = tr();
        for s in &mut self.sensors {
            let gkey = if model::is_virtual_sensor(&s.d.id) {
                "Virtual|Power".to_owned()
            } else {
                format!("{:?}|{}", s.d.category, s.d.device)
            };
            let dk = device_key(&gkey);
            let loc = t.sensor_name(&s.d.id, &s.d.name);
            let mut ls: Vec<&str> = Vec::with_capacity(3);
            if let Some(l) = self.labels.get(&dk) {
                ls.push(l);
            }
            if let Some(l) = self.labels.get(&sensor_key(&s.d.id)) {
                ls.push(l);
            }
            if loc != s.d.name {
                ls.push(loc.as_ref());
            }
            s.search = model::search_key(&s.d, &ls);
        }
    }

    fn matches_pill(&self, s: &Sensor, p: Pill) -> bool {
        if p == Pill::Fav {
            self.prefs.favorites.contains(&s.d.id)
        } else {
            sensor_matches_pill(s, p)
        }
    }

    fn matches(&self, i: usize, q: &str) -> bool {
        let s = &self.sensors[i];
        if !self.show_hidden && self.prefs.hidden.contains(&s.d.id) {
            return false;
        }
        self.matches_pill(s, self.pill) && (q.is_empty() || s.search.contains(q))
    }

    /// Rows to draw; `visible` (= the subscription) excludes collapsed groups and series.
    fn compute_view(&mut self) -> Vec<Row> {
        let q = self.query.trim().to_lowercase();
        let mut view = Vec::new();
        let mut visible = Vec::new();
        for (g, grp) in self.groups.iter().enumerate() {
            let open = !self.collapsed.contains(&grp.key);
            let (mut rows, mut n) = (Vec::new(), 0);
            for (it, item) in grp.items.iter().enumerate() {
                match item {
                    Item::One(i) if self.matches(*i, &q) => {
                        n += 1;
                        if open {
                            rows.push(Row::Sensor { g, it, i: *i, depth: 0 });
                            visible.push(*i);
                        }
                    }
                    Item::One(_) => {}
                    Item::Series { key, sensors, .. } => {
                        let m: Vec<usize> = sensors.iter().copied().filter(|&i| self.matches(i, &q)).collect();
                        if m.is_empty() {
                            continue;
                        }
                        n += m.len();
                        let s_open = !q.is_empty() || self.open_series.contains(key);
                        if open {
                            rows.push(Row::Series { g, it, n: m.len(), open: s_open });
                            if s_open {
                                rows.extend(m.iter().map(|&i| Row::Sensor { g, it, i, depth: 1 }));
                                visible.extend(m);
                            }
                        }
                    }
                }
            }
            if n > 0 {
                view.push(Row::Group { g, n, open });
                view.extend(rows);
            }
        }
        self.visible_mask.iter_mut().for_each(|m| *m = false);
        for &i in &visible {
            self.visible_mask[i] = true;
        }
        self.visible = visible;
        if self.sparkline {
            let mask = &self.visible_mask;
            self.history.retain(|&i, _| mask[i]);
        }
        view
    }

    /// Visible sensors (widget list in compact mode, none when minimized) plus what background features need:
    /// every sensor while recording, else the alert sensors (if notifications are on), auto-record GPU load sensors,
    /// and the tray-icon sensor. Virtual sensors expand to their real components and are never sent to the daemon.
    fn sync_subscription(&mut self, minimized: bool) {
        if !matches!(self.conn, Conn::Connected) || !self.list_ok {
            return;
        }
        let mut want = if minimized {
            Vec::new()
        } else if self.compact {
            self.widget_indices()
        } else {
            self.visible.clone()
        };
        let mut extra: Vec<usize> = if self.rec.is_some() || self.diag_collect.is_some() {
            (0..self.sensors.len()).collect()
        } else if self.prefs.notify_alerts {
            self.prefs.alerts.keys().filter_map(|k| self.index.get(k).copied()).collect()
        } else {
            Vec::new()
        };
        if self.prefs.auto_record {
            extra.extend(&self.gpu_load_sensors);
        }
        if !minimized {
            extra.extend(self.chart_sensors.iter().filter_map(|id| self.index.get(id).copied()));
        }
        extra.extend(self.tray_idx);
        let mut have = vec![false; self.sensors.len()];
        want.iter().for_each(|&i| have[i] = true);
        want.extend(extra.into_iter().filter(|&i| !std::mem::replace(&mut have[i], true)));
        if let Some(tp) = self.total_power_idx {
            if have[tp] {
                for &ci in &self.power_components {
                    if !std::mem::replace(&mut have[ci], true) {
                        want.push(ci);
                    }
                }
            }
        }
        want.retain(|&i| !model::is_virtual_sensor(&self.sensors[i].d.id));
        let interval_ms = hwax_protocol::clamp_interval(self.prefs.interval_ms);
        let same = self.sent_interval_ms == Some(interval_ms)
            && self
                .sent
                .as_ref()
                .is_some_and(|s| s.len() == want.len() && s.iter().zip(&want).all(|(id, &i)| *id == self.sensors[i].d.id));
        if same {
            return;
        }
        let sensors: Vec<SensorId> = want.iter().map(|&i| self.sensors[i].d.id.clone()).collect();
        let msg = ClientMessage::Subscribe { interval_ms, sensors: sensors.clone() };
        if self.tx.send(msg).is_ok() {
            self.sent = Some(sensors);
            self.sent_interval_ms = Some(interval_ms);
        }
    }

    fn banner(&mut self, ui: &mut Ui) {
        if self.usermode_banner_dismissed {
            return;
        }
        let Some(KernelStatus::FallbackUserMode { reason, hidden_sensors }) = &self.kernel else { return };
        let mut dismiss = false;
        egui::Frame::new().fill(pal().banner_bg).inner_margin(Margin::symmetric(14, 7)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    dismiss = theme::close_button(ui).on_hover_text(tr().dismiss_banner).clicked();
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            theme::warn_icon(ui, pal().warn);
                            ui.label(RichText::new(tr().usermode).font(semibold(13.0)).color(pal().banner_title))
                                .on_hover_text(tr().reason(reason));
                            ui.label(
                                RichText::new((tr().hidden_sensors)(
                                    &hidden_sensors.iter().map(|s| tr().hidden(s)).collect::<Vec<_>>().join(", "),
                                ))
                                .size(13.0)
                                .color(pal().banner_text),
                            )
                            .on_hover_text(tr().reason(reason));
                        });
                    });
                });
            });
        });
        if dismiss {
            self.usermode_banner_dismissed = true;
        }
    }

    fn update_banner(&mut self, ui: &mut Ui) {
        let Some(u) = self.updater.as_mut().filter(|_| self.prefs.check_updates) else { return };
        let Some((version, url, can_install)) =
            u.latest.as_ref().map(|r| (r.version.clone(), r.url.clone(), r.asset.is_some()))
        else {
            return;
        };
        let (mut install, t) = (false, tr());
        egui::Frame::new().fill(pal().banner_bg).inner_margin(Margin::symmetric(14, 7)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let text = |t: String| RichText::new(t).size(13.0).color(pal().banner_text);
                ui.label(text((t.update_available)(&version)));
                match &u.install {
                    update::Install::Busy(p) => {
                        ui.label(text(match p {
                            Some(p) if *p < 100 => (t.dl_pct)(*p),
                            Some(_) => t.dl_verify.into(),
                            None => t.dl_busy.into(),
                        }));
                    }
                    st => {
                        if let update::Install::Failed(e) = st {
                            ui.label(RichText::new((t.update_failed)(e)).size(13.0).color(pal().bad));
                        }
                        if can_install && ui.button(t.install).on_hover_text(t.install_tip).clicked() {
                            install = true;
                        }
                        if ui.button(t.download).clicked() {
                            update::open(&url);
                        }
                    }
                }
            });
        });
        if install {
            u.install();
        }
    }

    fn search_box(&mut self, ui: &mut Ui, width: f32) {
        let edit = egui::TextEdit::singleline(&mut self.query)
            .hint_text(tr().search_hint)
            .desired_width(width)
            .char_limit(MAX_QUERY_CHARS)
            .margin(Margin { left: 28, right: 8, top: 5, bottom: 5 });
        let r = ui.add(edit);
        theme::search_icon(
            ui,
            r.rect.left_center() + vec2(14.0, -1.5),
            if r.has_focus() { pal().text } else { pal().text_faint },
        );
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let q = self.query.trim().to_lowercase();
        let counts: Vec<usize> = Pill::ALL
            .iter()
            .map(|&p| {
                self.sensors
                    .iter()
                    .filter(|s| {
                        (self.show_hidden || !self.prefs.hidden.contains(&s.d.id))
                            && self.matches_pill(s, p)
                            && (q.is_empty() || s.search.contains(&q))
                    })
                    .count()
            })
            .collect();
        let avail = ui.available_width();
        let one_row = self.pills_w + SEARCH_MIN_W + 16.0 <= avail;
        if one_row {
            ui.allocate_ui_with_layout(vec2(avail, TOOL_H), Layout::left_to_right(Align::Center), |ui| {
                ui.set_height(TOOL_H);
                self.pills_w = self.pills(ui, &counts);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let sw = (ui.available_width() - 8.0).clamp(SEARCH_MIN_W, SEARCH_MAX_W);
                    self.search_box(ui, sw);
                });
            });
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                self.pills_w = self.pills(ui, &counts);
            });
            ui.add_space(6.0);
            ui.allocate_ui_with_layout(vec2(avail, TOOL_H), Layout::left_to_right(Align::Center), |ui| {
                ui.set_height(TOOL_H);
                self.search_box(ui, avail.clamp(140.0, 420.0));
            });
        }
    }

    /// Draws the category pills; returns their total width laid out on one line.
    fn pills(&mut self, ui: &mut Ui, counts: &[usize]) -> f32 {
        ui.spacing_mut().item_spacing.x = 6.0;
        let show_fav = !self.prefs.favorites.is_empty() || self.pill == Pill::Fav;
        let show_bat =
            self.sensors.iter().any(|s| s.d.category == SensorCategory::Battery) || self.pill == Pill::Battery;
        let mut w = -6.0;
        for (p, &n) in Pill::ALL.into_iter().zip(counts) {
            if (p == Pill::Fav && !show_fav) || (p == Pill::Battery && !show_bat) {
                continue;
            }
            let r = theme::pill(ui, p.label(), n, self.pill == p, accent(p.category()));
            w += r.rect.width() + 6.0;
            if r.clicked() {
                self.pill = p;
            }
        }
        w
    }

    fn send_settings(&mut self, external_access: Option<bool>, pawnio_enabled: Option<bool>) {
        if self.tx.send(ClientMessage::SettingsSet { external_access, pawnio_enabled }).is_ok() {
            self.pending_settings = true;
        }
    }

    /// Modal "Impostazioni": Esc, click outside or × closes it.
    fn settings_modal(&mut self, ctx: &egui::Context) {
        let (p, t) = (theme::pal(), tr());
        let frame = egui::Frame::popup(&ctx.global_style())
            .fill(p.surface)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin { left: 20, right: 20, top: 16, bottom: 20 });
        let max_h = (ctx.content_rect().height() - 120.0).max(240.0);
        let mut close = false;
        let resp = egui::Modal::new(egui::Id::unique("settings")).frame(frame).show(ctx, |ui| {
            ui.set_width(540.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(t.settings).font(semibold(18.0)).color(p.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| close = theme::close_button(ui).clicked());
            });
            egui::ScrollArea::vertical().max_height(max_h).min_scrolled_height(max_h).auto_shrink([false, true]).show(
                ui,
                |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    self.settings_body(ui, ctx);
                },
            );
        });
        if close || resp.should_close() {
            self.settings_open = false;
        }
    }

    /// Modal post-aggiornamento: Esc, click fuori, × o pulsante Chiudi lo chiudono e salvano `last_seen_version`.
    fn changelog_modal(&mut self, ctx: &egui::Context) {
        let (p, t) = (theme::pal(), tr());
        let version = env!("CARGO_PKG_VERSION");
        let frame = egui::Frame::popup(&ctx.global_style())
            .fill(p.surface)
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin { left: 20, right: 20, top: 16, bottom: 20 });
        let mut close = false;
        let resp = egui::Modal::new(egui::Id::unique("changelog")).frame(frame).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new((t.changelog_title)(version)).font(semibold(18.0)).color(p.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| close = theme::close_button(ui).clicked());
            });
            ui.add_space(12.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            for item in t.changelog_items {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(RichText::new("•").font(semibold(13.5)).color(p.text_dim));
                    ui.add(egui::Label::new(RichText::new(*item).size(13.5).color(p.text)).wrap());
                });
            }
            ui.add_space(16.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(t.changelog_close).clicked() {
                    close = true;
                }
            });
        });
        if close || resp.should_close() {
            self.changelog_open = false;
            self.prefs.last_seen_version = Some(version.to_owned());
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
    }

    fn settings_body(&mut self, ui: &mut Ui, ctx: &egui::Context) {
        let (p, t) = (theme::pal(), tr());
        let dim = p.text_dim;
        theme::card(ui, t.sections[0], |ui| {
            theme::setting_row(ui, true, t.theme, &[], 260.0, |ui| {
                for choice in ThemeChoice::ALL.into_iter().rev() {
                    if theme::chip(ui, choice.label(), self.prefs.theme == choice).clicked()
                        && self.prefs.theme != choice
                    {
                        if let Err(e) = self.prefs.set_theme(choice) {
                            self.last_error = Some(e);
                        }
                        self.theme_dirty = true;
                    }
                }
            });
            theme::setting_row(ui, false, t.language, &[], 200.0, |ui| {
                for choice in Lang::ALL.into_iter().rev() {
                    if theme::chip(ui, choice.label(), self.prefs.lang == choice).clicked() && self.prefs.lang != choice
                    {
                        if let Err(e) = self.prefs.set_lang(choice) {
                            self.last_error = Some(e);
                        }
                        self.refresh_virtual_labels();
                        ctx.request_repaint();
                    }
                }
            });
        });
        // close_to_tray, check_updates, notify_alerts, auto_record
        let mut flip = [false; 4];
        let mut autostart_flip = false;
        theme::card(ui, t.sections[1], |ui| {
            theme::setting_row(ui, true, t.autostart, &[(t.autostart_sub, dim)], 42.0, |ui| {
                autostart_flip = theme::toggle(ui, self.autostart, "", true).clicked();
            });
            theme::setting_row(ui, false, t.close_to_tray, &[(t.close_to_tray_sub, dim)], 42.0, |ui| {
                flip[0] = theme::toggle(ui, self.prefs.close_to_tray, "", true).clicked();
            });
            theme::setting_row(ui, false, t.check_updates, &[(t.check_updates_sub, dim)], 42.0, |ui| {
                flip[1] = theme::toggle(ui, self.prefs.check_updates, "", true).clicked();
            });
        });
        let mut pick: Option<Option<String>> = None;
        let mut pick_interval: Option<u64> = None;
        let mut pick_alpha: Option<u8> = None;
        let mut pick_horiz: Option<bool> = None;
        let (mut flip_labels, mut flip_click) = (false, false);
        theme::card(ui, t.sections[2], |ui| {
            theme::setting_row(ui, true, t.notify_alerts, &[(t.notify_alerts_sub, dim)], 42.0, |ui| {
                flip[2] = theme::toggle(ui, self.prefs.notify_alerts, "", true).clicked();
            });
            theme::setting_row(ui, false, t.auto_record, &[(t.auto_record_sub, dim)], 42.0, |ui| {
                flip[3] = theme::toggle(ui, self.prefs.auto_record, "", true).clicked();
            });
            theme::setting_row(ui, false, t.interval, &[(t.interval_sub, dim)], 270.0, |ui| {
                for &(ms, label) in INTERVAL_CHOICES.iter().rev() {
                    if theme::chip(ui, label, self.prefs.interval_ms == ms).clicked() && self.prefs.interval_ms != ms {
                        pick_interval = Some(ms);
                    }
                }
            });
            theme::setting_row(ui, false, t.tray_value, &[(t.tray_value_sub, dim)], 220.0, |ui| {
                let cur = match self.prefs.tray_sensor.as_deref() {
                    None => t.tray_auto.to_owned(),
                    Some("") => t.tray_none.to_owned(),
                    Some(id) => self.index.get(id).map_or_else(|| id.to_owned(), |&i| self.display_name(i).into_owned()),
                };
                egui::ComboBox::from_id_salt("tray_sensor").selected_text(cur).width(220.0).show_ui(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        let sel = self.prefs.tray_sensor.as_deref();
                        for (v, label) in [(None, t.tray_auto), (Some(""), t.tray_none)] {
                            if ui.selectable_label(sel == v, label).clicked() {
                                pick = Some(v.map(str::to_owned));
                            }
                        }
                        for (i, s) in self.sensors.iter().enumerate() {
                            let label = format!("{} — {}", s.d.device, self.display_name(i));
                            if ui.selectable_label(sel == Some(s.d.id.as_str()), label).clicked() {
                                pick = Some(Some(s.d.id.clone()));
                            }
                        }
                    });
                });
            });
            theme::setting_row(ui, false, t.widget_opacity, &[(t.widget_opacity_sub, dim)], 260.0, |ui| {
                for &(a, label) in OPACITY_CHOICES.iter().rev() {
                    if theme::chip(ui, label, self.prefs.widget_alpha == a).clicked() && self.prefs.widget_alpha != a {
                        pick_alpha = Some(a);
                    }
                }
            });
            theme::setting_row(ui, false, t.widget_layout, &[], 220.0, |ui| {
                for (h, label) in [(true, t.widget_horizontal), (false, t.widget_vertical)] {
                    if theme::chip(ui, label, self.prefs.widget_horizontal == h).clicked()
                        && self.prefs.widget_horizontal != h
                    {
                        pick_horiz = Some(h);
                    }
                }
            });
            theme::setting_row(ui, false, t.widget_labels, &[(t.widget_labels_sub, dim)], 42.0, |ui| {
                flip_labels = theme::toggle(ui, self.prefs.widget_labels, "", true).clicked();
            });
            theme::setting_row(ui, false, t.widget_click_through, &[(t.widget_click_through_sub, dim)], 42.0, |ui| {
                flip_click = theme::toggle(ui, self.prefs.widget_click_through, "", true).clicked();
            });
        });
        if flip_labels {
            self.prefs.widget_labels = !self.prefs.widget_labels;
            self.widget_horiz_w = None;
            self.widget_horiz_sig.clear();
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        if flip_click {
            self.toggle_click_through();
        }
        if let Some(ms) = pick_interval {
            self.prefs.interval_ms = hwax_protocol::clamp_interval(ms);
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        if let Some(a) = pick_alpha {
            self.prefs.widget_alpha = a.clamp(140, 255);
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        if let Some(h) = pick_horiz {
            self.prefs.widget_horizontal = h;
            self.widget_horiz_w = None;
            self.widget_horiz_sig.clear();
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        if autostart_flip {
            // UI tests click through this modal; they must never touch the real HKCU Run key.
            match if cfg!(test) { Ok(()) } else { autostart::set(!self.autostart) } {
                Ok(()) => self.autostart = !self.autostart,
                Err(e) => self.last_error = Some((t.autostart_failed)(&e)),
            }
        }
        if let Some(t) = pick {
            self.prefs.tray_sensor = t;
            self.refresh_tray();
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        if flip.contains(&true) {
            self.prefs.close_to_tray ^= flip[0];
            self.prefs.check_updates ^= flip[1];
            self.prefs.notify_alerts ^= flip[2];
            self.prefs.auto_record ^= flip[3];
            if flip[1] {
                self.updater.iter().for_each(|u| u.enable(self.prefs.check_updates));
            }
            if flip[3] && !self.prefs.auto_record {
                if self.auto_rec.is_active() {
                    self.stop_recording();
                } else {
                    self.auto_rec.reset();
                }
            }
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        let live = matches!(self.conn, Conn::Connected);
        let note = if !live {
            Some(t.daemon_down)
        } else if self.daemon.is_none() {
            Some(t.loading)
        } else {
            None
        };
        let can = note.is_none() && !self.pending_settings;
        let cur = self.daemon.unwrap_or_default();
        let mut set = (None, None);
        let mut pawnio_click: Option<pawnio_mgr::Action> = None;
        let pawnio_status = match &self.kernel {
            Some(KernelStatus::Active { driver }) => Some(((t.pawnio_active)(driver), p.ok)),
            Some(KernelStatus::FallbackUserMode { reason, .. }) => {
                Some(((t.pawnio_inactive)(&t.reason(reason)), p.warn))
            }
            None => None,
        };
        let pawnio_active = matches!(self.kernel, Some(KernelStatus::Active { .. }));
        let show_uninstall = self.pawnio_installed || pawnio_active;
        let waiting_uninstall = self.pending_pawnio_uninstall.is_some();
        let mgr_op = self.pawnio_mgr.as_ref().map_or(&pawnio_mgr::PawnIoOp::Idle, pawnio_mgr::PawnIoMgr::op);
        let pawnio_busy = waiting_uninstall || matches!(mgr_op, pawnio_mgr::PawnIoOp::Busy(..));
        let pawnio_op_note: Option<(String, Color32)> = if waiting_uninstall {
            Some((t.pawnio_uninstalling_wait.into(), p.warn))
        } else {
            match mgr_op {
                pawnio_mgr::PawnIoOp::Idle => None,
                pawnio_mgr::PawnIoOp::Busy(pawnio_mgr::Action::Install, Some(pct)) => {
                    Some(((t.pawnio_installing_pct)(*pct), p.warn))
                }
                pawnio_mgr::PawnIoOp::Busy(pawnio_mgr::Action::Install, None) => {
                    Some((t.pawnio_installing.into(), p.warn))
                }
                pawnio_mgr::PawnIoOp::Busy(pawnio_mgr::Action::Uninstall, _) => {
                    Some((t.pawnio_uninstalling.into(), p.warn))
                }
                pawnio_mgr::PawnIoOp::Done { action: pawnio_mgr::Action::Install, reboot: false } => {
                    Some((t.pawnio_installed_ok.into(), p.ok))
                }
                pawnio_mgr::PawnIoOp::Done { action: pawnio_mgr::Action::Install, reboot: true } => {
                    Some((t.pawnio_installed_reboot.into(), p.warn))
                }
                pawnio_mgr::PawnIoOp::Done { action: pawnio_mgr::Action::Uninstall, reboot: false } => {
                    Some((t.pawnio_uninstalled_ok.into(), p.ok))
                }
                pawnio_mgr::PawnIoOp::Done { action: pawnio_mgr::Action::Uninstall, reboot: true } => {
                    Some((t.pawnio_uninstalled_reboot.into(), p.warn))
                }
                pawnio_mgr::PawnIoOp::Failed(e) => Some(((t.pawnio_action_failed)(e), p.bad)),
            }
        };
        theme::card(ui, t.sections[3], |ui| {
            let mut notes = vec![(t.external_access_sub, dim)];
            notes.extend(note.map(|n| (n, p.warn)));
            theme::setting_row(ui, true, t.external_access, &notes, 42.0, |ui| {
                if theme::toggle(ui, cur.external_access, "", can).clicked() {
                    set.0 = Some(!cur.external_access);
                }
            });
            let mut notes: Vec<(&str, egui::Color32)> = Vec::with_capacity(2);
            notes.extend(pawnio_status.as_ref().map(|(s, c)| (s.as_str(), *c)));
            notes.push((t.pawnio_sub, dim));
            theme::setting_row(ui, false, t.pawnio, &notes, 42.0, |ui| {
                if theme::toggle(ui, cur.pawnio_enabled, "", can).clicked() {
                    set.1 = Some(!cur.pawnio_enabled);
                }
            });
            let tip = if show_uninstall { t.pawnio_uninstall_tip } else { t.pawnio_install_tip };
            let btn_label = if show_uninstall { t.pawnio_uninstall_btn } else { t.pawnio_install_btn };
            let mut notes: Vec<(&str, egui::Color32)> = Vec::with_capacity(3);
            notes.push((t.pawnio_manage_sub, dim));
            notes.push((tip, dim));
            notes.extend(pawnio_op_note.as_ref().map(|(s, c)| (s.as_str(), *c)));
            theme::setting_row(ui, false, t.pawnio_manage_label, &notes, 160.0, |ui| {
                if ui.add_enabled(!pawnio_busy, egui::Button::new(btn_label)).on_hover_text(tip).clicked() {
                    pawnio_click = Some(if show_uninstall {
                        pawnio_mgr::Action::Uninstall
                    } else {
                        pawnio_mgr::Action::Install
                    });
                }
            });
        });
        if set != (None, None) {
            self.send_settings(set.0, set.1);
        }
        if !cfg!(test) {
            match pawnio_click {
                Some(pawnio_mgr::Action::Install) => {
                    if let Some(mgr) = &mut self.pawnio_mgr {
                        mgr.start_install();
                    }
                }
                Some(pawnio_mgr::Action::Uninstall) => {
                    if live && self.daemon.is_some_and(|d| d.pawnio_enabled) {
                        self.send_settings(None, Some(false));
                        self.pending_pawnio_uninstall = Some(Instant::now());
                    } else if let Some(mgr) = &mut self.pawnio_mgr {
                        mgr.start_uninstall();
                    }
                }
                None => {}
            }
        }
        let mut export = false;
        let mut diag_click = false;
        let mut show_ids_flip = false;
        let diag_busy = self.diag_collect.is_some();
        let diag_done = self.diag_copied_until.is_some_and(|u| Instant::now() < u);
        theme::card(ui, t.sections[4], |ui| {
            let hint = diag::dir().map(|d| d.display().to_string()).unwrap_or_default();
            theme::setting_row(ui, true, t.log_export, &[(t.log_export_sub, dim), (&hint, dim)], 120.0, |ui| {
                export = ui.button(t.log_export_btn).clicked();
            });
            let mut notes = vec![(t.diag_copy_sub, dim)];
            if diag_done {
                notes.push((t.diag_copied, p.ok));
            }
            theme::setting_row(ui, false, t.diag_copy, &notes, 130.0, |ui| {
                diag_click = ui.add_enabled(!diag_busy, egui::Button::new(t.diag_copy_btn)).clicked();
            });
            theme::setting_row(ui, false, t.show_sensor_ids, &[(t.show_sensor_ids_sub, dim)], 42.0, |ui| {
                show_ids_flip = theme::toggle(ui, self.prefs.show_sensor_ids, "", true).clicked();
            });
        });
        if show_ids_flip {
            self.prefs.show_sensor_ids = !self.prefs.show_sensor_ids;
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
        if diag_click {
            self.start_diagnostics(ui.ctx());
        }
        if export && !cfg!(test) {
            match diag::export() {
                Ok(p) => {
                    update::exec("explorer.exe", Some(&format!("/select,\"{}\"", p.display())));
                }
                Err(e) => self.last_error = Some((t.log_export_failed)(&e)),
            }
        }
    }

    /// Connected: subscribe to every sensor for a couple of ticks (rates need two polls), then copy. Otherwise copy now.
    fn start_diagnostics(&mut self, ctx: &egui::Context) {
        if matches!(self.conn, Conn::Connected) && self.list_ok {
            let wait = Duration::from_millis(hwax_protocol::clamp_interval(self.prefs.interval_ms) * 2 + 500);
            self.diag_collect = Some(Instant::now() + wait);
            ctx.request_repaint_after(wait);
        } else {
            self.copy_diagnostics(ctx);
        }
    }

    fn copy_diagnostics(&mut self, ctx: &egui::Context) {
        self.diag_collect = None;
        let conn = match &self.conn {
            Conn::Connected => "connected".to_owned(),
            Conn::Connecting => "connecting".to_owned(),
            Conn::Retry { error, .. } => format!("not connected ({error})"),
        };
        let rows: Vec<_> =
            self.sensors.iter().filter(|s| !model::is_virtual_sensor(&s.d.id)).map(|s| (&s.d, s.stats.cur)).collect();
        let text = diag::diagnostics_text(&diag::windows_version(), &conn, self.version.as_deref(), self.kernel.as_ref(), &self.probe_report, &rows);
        ctx.copy_text(text);
        let shown = Duration::from_secs(4);
        self.diag_copied_until = Some(Instant::now() + shown);
        ctx.request_repaint_after(shown);
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        let t = tr();
        let avail = ui.available_width();
        let top = ui.max_rect().top() - 6.0;
        let x0 = ui.max_rect().left() - 12.0;
        let x1 = ui.max_rect().right() + 12.0;
        ui.painter().hline(x0..=x1, top + 0.5, egui::Stroke::new(1.0, pal().line));
        ui.allocate_ui_with_layout(vec2(avail, TOOL_H), Layout::right_to_left(Align::Center), |ui| {
            if theme::gear_button(ui, self.settings_open).on_hover_text(t.settings).clicked() {
                let opening = !self.settings_open;
                self.settings_open = opening;
                if opening && !cfg!(test) {
                    self.pawnio_installed = pawnio_mgr::is_installed();
                }
            }
            if theme::widget_button(ui, self.compact).on_hover_text(t.widget_tip).clicked() {
                self.compact = !self.compact;
                self.settings_open = false;
                if !self.compact {
                    self.widget_horiz_w = None;
                    self.widget_horiz_sig.clear();
                }
            }
            let now = Instant::now();
            let can_refresh = self.can_refresh(now);
            let r_tip = if can_refresh { t.refresh_tip } else { t.refresh_busy };
            if theme::refresh_button(ui, can_refresh).on_hover_text(r_tip).clicked() {
                self.request_refresh(now);
            }
            let n_hidden = self.prefs.hidden.len();
            let h_tip = match (self.show_hidden, n_hidden > 0) {
                (true, true) => (t.hide_hidden_n)(n_hidden),
                (true, false) => t.hide_hidden.into(),
                (false, true) => (t.show_hidden_n)(n_hidden),
                (false, false) => t.show_hidden.into(),
            };
            if theme::hidden_button(ui, self.show_hidden, n_hidden).on_hover_text(h_tip).clicked() {
                self.show_hidden = !self.show_hidden;
            }
            let rec_label = match &self.rec {
                Some(r) => RichText::new(format!("{}  {}", t.rec_stop, hms(r.since.elapsed().as_secs())))
                    .color(pal().bad),
                None => RichText::new(t.rec_start),
            };
            let can_rec = self.rec.is_some() || (self.list_ok && !self.sensors.is_empty());
            if ui.add_enabled(can_rec, egui::Button::new(rec_label)).on_hover_text(t.rec_tip).clicked() {
                self.toggle_recording();
            }
            if let Some(p) = self.last_csv.as_ref().filter(|_| self.rec.is_none()) {
                if ui.button(t.open_folder).on_hover_text(p.display().to_string()).clicked() {
                    update::exec("explorer.exe", Some(&format!("/select,\"{}\"", p.display())));
                }
            }
            if ui.button(t.reset).on_hover_text(t.reset_tip).clicked() {
                self.sensors.iter_mut().for_each(|s| s.stats.reset());
            }
            ui.add_space(4.0);
            if theme::switch(ui, &mut self.sparkline, "Sparkline").changed() && !self.sparkline {
                self.history = HashMap::new();
            }
            ui.add_space(8.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let small = |t: String| RichText::new(t).size(12.0).color(pal().text_dim);
                match &self.conn {
                    Conn::Connecting => {
                        theme::dot(ui, pal().text_faint);
                        ui.label(small(t.connecting.into()));
                    }
                    Conn::Connected => {
                        theme::dot(ui, pal().ok);
                        ui.label(small(t.connected.into())).on_hover_text(net::ws_url());
                    }
                    Conn::Retry { at, error } => {
                        let secs = at.saturating_duration_since(Instant::now()).as_secs_f32().ceil();
                        theme::dot(ui, pal().bad);
                        ui.label(small((t.retry)(secs as u64))).on_hover_text(error);
                    }
                }
                if !self.sensors.is_empty() && self.show_service_fix() {
                    self.service_fix_ui(ui);
                }
                if avail >= 820.0 {
                    if let Some(v) = &self.version {
                        ui.label(small(format!("· daemon v{v}")));
                    }
                }
                if avail >= 700.0 {
                    let subscribed = self.sent.as_ref().map_or(0, Vec::len);
                    ui.label(small((t.sensors_read)(self.sensors.len(), subscribed))).on_hover_text(t.read_tip);
                }
                if n_hidden > 0 {
                    let col = if self.show_hidden { accent(Some(SensorCategory::Cpu)) } else { pal().text_faint };
                    let resp = ui
                        .add(
                            egui::Label::new(RichText::new((t.hidden_count)(n_hidden)).size(12.0).color(col))
                                .sense(Sense::click()),
                        )
                        .on_hover_text(t.show_hidden);
                    if resp.clicked() {
                        self.show_hidden = !self.show_hidden;
                    }
                }
                if let Some(e) = &self.last_error {
                    ui.add(egui::Label::new(RichText::new(e).size(12.0).color(pal().bad)).truncate())
                        .on_hover_text(e);
                }
            });
        });
    }

    fn chart_panel(&mut self, ui: &mut Ui) {
        let (p, t) = (pal(), tr());
        let colors = [p.accents[0], p.accents[1], p.accents[2], p.accents[3]];
        let mut remove_id: Option<String> = None;
        let mut close_all = false;
        egui::Frame::new()
            .fill(p.surface)
            .stroke(egui::Stroke::new(1.0, p.line))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_height(CHART_PANEL_H - 16.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(RichText::new(t.chart_title).font(semibold(13.0)).color(p.text));
                    for (ci, id) in self.chart_sensors.iter().enumerate() {
                        let col = colors[ci % colors.len()];
                        let Some(&idx) = self.index.get(id) else { continue };
                        let s = &self.sensors[idx];
                        let name = self.display_name(idx);
                        let fmt = |v: Option<f64>| {
                            v.map_or_else(
                                || "—".to_owned(),
                                |val| {
                                    let (n, u) = model::format_parts(val, s.d.unit);
                                    if u.is_empty() { n } else { format!("{n}{u}") }
                                },
                            )
                        };
                        let stats_txt = format!(
                            "{} · min {} · max {} · avg {}",
                            fmt(s.stats.cur),
                            fmt(s.stats.min()),
                            fmt(s.stats.max()),
                            fmt(s.stats.avg())
                        );
                        egui::Frame::new()
                            .fill(p.bg)
                            .stroke(egui::Stroke::new(1.0, col.gamma_multiply(0.5)))
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                theme::dot(ui, col);
                                ui.label(RichText::new(name.as_ref()).font(semibold(11.5)).color(p.text))
                                    .on_hover_text(stats_txt.clone());
                                ui.label(RichText::new(stats_txt).size(11.0).color(p.text_dim));
                                let (xr, xresp) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::click());
                                let xc = xr.center();
                                let xcol = if xresp.hovered() { p.text } else { p.text_faint };
                                ui.painter()
                                    .line_segment([xc + vec2(-3.0, -3.0), xc + vec2(3.0, 3.0)], egui::Stroke::new(1.3, xcol));
                                ui.painter()
                                    .line_segment([xc + vec2(-3.0, 3.0), xc + vec2(3.0, -3.0)], egui::Stroke::new(1.3, xcol));
                                if xresp.on_hover_text(t.chart_remove).clicked() {
                                    remove_id = Some(id.clone());
                                }
                            });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        close_all = theme::close_button(ui).on_hover_text(t.chart_close).clicked();
                    });
                });
                ui.add_space(4.0);
                let plot_h = (ui.available_height()).max(60.0);
                Plot::new("multi_chart")
                    .height(plot_h)
                    .show_background(false)
                    .allow_drag(false)
                    .allow_zoom(false)
                    .allow_scroll(false)
                    .allow_boxed_zoom(false)
                    .allow_double_click_reset(false)
                    .show(ui, |plot_ui| {
                        for (ci, id) in self.chart_sensors.iter().enumerate() {
                            let col = colors[ci % colors.len()];
                            if let Some(buf) = self.chart_history.get(id) {
                                let pts: PlotPoints = buf.iter().map(|&(tx, vy)| [tx, vy]).collect();
                                let label = self.index.get(id).map_or(Cow::Borrowed(id.as_str()), |&idx| self.display_name(idx));
                                plot_ui.line(Line::new(label.as_ref(), pts).width(1.8).color(col));
                            }
                            if let Some(thr) = self.prefs.alerts.get(id) {
                                if let Some(w) = thr.warn.filter(|v| v.is_finite()) {
                                    plot_ui.hline(
                                        HLine::new("", w)
                                            .color(p.warn.gamma_multiply(0.8))
                                            .style(LineStyle::dashed_dense())
                                            .width(1.2),
                                    );
                                }
                                if let Some(c) = thr.crit.filter(|v| v.is_finite()) {
                                    plot_ui.hline(
                                        HLine::new("", c)
                                            .color(p.bad.gamma_multiply(0.8))
                                            .style(LineStyle::dashed_dense())
                                            .width(1.2),
                                    );
                                }
                            }
                        }
                    });
            });
        if close_all {
            self.chart_sensors.clear();
            self.chart_history.clear();
        } else if let Some(id) = remove_id {
            self.toggle_chart_sensor(&id);
        }
    }

    fn table(&mut self, ui: &mut Ui, view: &[Row]) {
        let (spark, tx) = (self.sparkline, tr());
        let show_stats = ui.available_width() >= if spark { STATS_SPARK_MIN_W } else { STATS_MIN_W };
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        let (pointer_pos, primary_released, primary_down, esc) = ui.input(|i| {
            (
                i.pointer.latest_pos().or_else(|| i.pointer.interact_pos()),
                i.pointer.any_released(),
                i.pointer.primary_down(),
                i.key_pressed(egui::Key::Escape),
            )
        });
        let table_rect = ui.max_rect();
        let table_x_range = table_rect.x_range();
        if esc {
            if let Some(drag) = self.dragging.take() {
                self.cancel_drag(drag);
            }
        }
        let active_flash: Option<(DragKind, f32)> = match &self.settle_flash {
            Some((k, at)) => {
                let elapsed = now.saturating_duration_since(*at);
                if elapsed >= SETTLE_FLASH_DUR {
                    self.settle_flash = None;
                    None
                } else {
                    let t = 1.0 - (elapsed.as_secs_f32() / SETTLE_FLASH_DUR.as_secs_f32()).clamp(0.0, 1.0);
                    ctx.request_repaint_after(Duration::from_millis(16));
                    Some((k.clone(), t * t))
                }
            }
            None => None,
        };
        let mut tb = TableBuilder::new(ui)
            .id_salt(("sensors", show_stats, spark))
            .striped(false)
            .resizable(true)
            .sense(Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::remainder().at_least(140.0).clip(true).resizable(false))
            .columns(Column::initial(108.0).at_least(84.0), if show_stats { 4 } else { 1 });
        if spark {
            tb = tb.column(Column::initial(150.0).at_least(80.0));
        }
        // Name column takes the leftover width (shrinks with the window); value columns keep their resized widths.
        tb = tb.column(Column::exact(0.0).resizable(false));
        let mut hdrs: Vec<(&'static str, bool)> = Vec::with_capacity(6);
        hdrs.push((tx.columns[0], false));
        hdrs.push((tx.columns[1], true));
        if show_stats {
            hdrs.push((tx.columns[2], true));
            hdrs.push((tx.columns[3], true));
            hdrs.push((tx.columns[4], true));
        }
        if spark {
            hdrs.push((tx.columns[5], false));
        }
        let ncols = hdrs.len();
        let mut toggle_group: Option<String> = None;
        let mut toggle_series: Option<String> = None;
        let active_drag = self.dragging.as_ref().map(|d| d.kind.clone());
        let mut drag_start: Option<(DragKind, f32, f32)> = None;
        let mut drop_group_idx: Option<usize> = None;
        let mut drop_item_target: Option<(usize, usize)> = None;
        let mut group_y_bounds: Vec<(usize, f32, f32)> = Vec::new();
        let mut item_y_bounds: Vec<(usize, usize, f32, f32)> = Vec::new();
        let mut ghost: Option<(DragGhost<'_>, f32)> = None;
        let (
            groups,
            sensors,
            history,
            labels,
            alerts,
            favorites,
            hidden,
            chart_sensors,
            group_order,
            item_order,
            show_sensor_ids,
        ) = (
            &self.groups,
            &self.sensors,
            &self.history,
            &self.labels,
            &self.prefs.alerts,
            &self.prefs.favorites,
            &self.prefs.hidden,
            &self.chart_sensors,
            &self.prefs.group_order,
            &self.prefs.item_order,
            self.prefs.show_sensor_ids,
        );
        let has_custom_group_order = !group_order.is_empty();
        let widget_set: HashSet<usize> = self.widget_indices().into_iter().collect();
        let widget_full = widget_set.len() >= model::MAX_WIDGET_SENSORS;
        let chart_full = chart_sensors.len() >= MAX_CHART_SENSORS;
        let mut editing = self.editing.take();
        let mut acts: Vec<LabelAction> = Vec::new();
        let mut record_drag_bounds = |g: usize, it: Option<usize>, top: f32, bottom: f32| {
            let Some(drag) = active_drag.as_ref() else { return };
            match drag {
                DragKind::Group(src) => {
                    if let Some(b) = group_y_bounds.iter_mut().find(|x| x.0 == g) {
                        b.1 = b.1.min(top);
                        b.2 = b.2.max(bottom);
                    } else {
                        group_y_bounds.push((g, top, bottom));
                    }
                    if groups[g].key != *src && pointer_pos.is_some_and(|p| p.y >= top && p.y <= bottom) {
                        drop_group_idx = Some(g);
                    }
                }
                DragKind::Item { group_key, item_key } => {
                    let Some(it) = it else { return };
                    if groups[g].key != *group_key {
                        return;
                    }
                    if let Some(b) = item_y_bounds.iter_mut().find(|x| x.0 == g && x.1 == it) {
                        b.2 = b.2.min(top);
                        b.3 = b.3.max(bottom);
                    } else {
                        item_y_bounds.push((g, it, top, bottom));
                    }
                    let cur_key = item_order_key(sensors, &groups[g].items[it]);
                    if cur_key != item_key.as_str() && pointer_pos.is_some_and(|p| p.y >= top && p.y <= bottom) {
                        drop_item_target = Some((g, it));
                    }
                }
            }
        };
        let mut table_painter: Option<egui::Painter> = None;
        tb.header(28.0, |mut h| {
            for &(t, is_val) in &hdrs {
                h.col(|ui| {
                    let text = RichText::new(t).size(11.0).color(pal().text_faint);
                    if !is_val {
                        ui.add_space(12.0);
                        ui.label(text);
                    } else {
                        ui.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(val_block(ui.max_rect()))
                                .layout(Layout::right_to_left(Align::Center)),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                ui.add_space(UNIT_W);
                                ui.label(text);
                            },
                        );
                    }
                });
            }
            h.col(|_| {});
        })
        .body(|mut body| {
            table_painter = Some(body.ui_mut().painter().clone());
            let mut stripe = false;
            for row in view {
                match *row {
                    Row::Group { g, n, open } => {
                        let grp = &groups[g];
                        let color = accent(grp.cat);
                        let badge = grp.cat.map_or(tx.system, model::category_label);
                        let dkey = device_key(&grp.key);
                        let label = labels.get(&dkey);
                        let is_edit = editing.as_ref().is_some_and(|e| e.key == dkey);
                        let is_drag_src = matches!(active_drag.as_ref(), Some(DragKind::Group(k)) if k == &grp.key);
                        let flash_t = match active_flash.as_ref() {
                            Some((DragKind::Group(k), t)) if k == &grp.key => *t,
                            _ => 0.0,
                        };
                        let content_dim = if is_drag_src { 0.35 } else { 1.0 };
                        let can_drag = !is_edit && groups.len() > 1;
                        if is_drag_src {
                            ghost = Some((
                                DragGhost::Group {
                                    accent: color,
                                    badge,
                                    name: label.unwrap_or(&grp.device),
                                    count: n,
                                },
                                GROUP_H,
                            ));
                        }
                        stripe = false;
                        body.row(GROUP_H, |mut r| {
                            for k in 0..=ncols {
                                let (_, resp) = r.col(|ui| {
                                    let rect = ui.max_rect().expand2(vec2(4.0, 0.0));
                                    ui.painter().rect_filled(rect, 0.0, pal().surface);
                                    paint_row_fx(ui, rect, color, is_drag_src, flash_t);
                                    if k > 0 {
                                        return;
                                    }
                                    record_drag_bounds(g, None, rect.top(), rect.bottom());
                                    ui.painter().rect_filled(
                                        Rect::from_min_size(rect.min + vec2(4.0, 6.0), vec2(3.0, rect.height() - 12.0)),
                                        2.0,
                                        color.gamma_multiply(content_dim),
                                    );
                                    ui.add_space(8.0);
                                    if can_drag {
                                        let grip = theme::drag_grip(ui, pal().text_faint.gamma_multiply(content_dim), is_drag_src)
                                            .on_hover_text(tx.drag_reorder_tip)
                                            .on_hover_cursor(egui::CursorIcon::Grab);
                                        if grip.drag_started() {
                                            drag_start = Some((DragKind::Group(grp.key.clone()), rect.top(), GROUP_H));
                                        }
                                    } else {
                                        ui.add_space(10.0);
                                    }
                                    collapse_icon(ui, open);
                                    ui.label(
                                        RichText::new(badge.to_uppercase())
                                            .font(semibold(11.5))
                                            .color(color.gamma_multiply(content_dim)),
                                    );
                                    if let Some(ed) = editing.as_mut().filter(|_| is_edit) {
                                        label_editor(ui, ed, "", &mut acts);
                                        return;
                                    }
                                    ui.label(
                                        RichText::new(label.unwrap_or(&grp.device))
                                            .font(semibold(13.5))
                                            .color(pal().text.gamma_multiply(content_dim)),
                                    );
                                    ui.label(
                                        RichText::new(n.to_string())
                                            .size(11.5)
                                            .color(pal().text_faint.gamma_multiply(content_dim)),
                                    );
                                });
                                // Cells sense clicks via `TableBuilder::sense`; `Response::interact` here would
                                // re-register the cell with last frame's (empty on frame 1) rect and kill hit-testing.
                                if !is_edit {
                                    let mut resp = resp;
                                    if resp.clicked() && active_drag.is_none() && drag_start.is_none() {
                                        toggle_group = Some(grp.key.clone());
                                    }
                                    if k == 0 && active_drag.is_none() {
                                        resp = resp.on_hover_ui(|ui| {
                                            show_row_tooltip(ui, &grp.device, None, label.is_some(), show_sensor_ids);
                                        });
                                    }
                                    resp.context_menu(|ui| {
                                        label_menu(
                                            ui,
                                            &dkey,
                                            label.unwrap_or(&grp.device),
                                            &grp.device,
                                            label.is_some(),
                                            None,
                                            &mut acts,
                                        );
                                        let (prev, next) = group_neighbors(view, g);
                                        order_menu(
                                            ui,
                                            OrderMenu {
                                                up: prev.map(|pg| {
                                                    LabelAction::MoveGroup(grp.key.clone(), groups[pg].key.clone())
                                                }),
                                                down: next.map(|ng| {
                                                    LabelAction::MoveGroup(grp.key.clone(), groups[ng].key.clone())
                                                }),
                                                reset_group: has_custom_group_order,
                                                reset_items: item_order
                                                    .contains_key(&grp.key)
                                                    .then_some(grp.key.as_str()),
                                            },
                                            &mut acts,
                                        );
                                    });
                                }
                            }
                        });
                    }
                    Row::Series { g, it, n, open } => {
                        let Item::Series { key, label, sensors: series_sensors } = &groups[g].items[it] else {
                            continue;
                        };
                        let gkey = &groups[g].key;
                        let gcolor = accent(groups[g].cat);
                        let series_disp = tx.series_label(label);
                        let is_drag_grp = matches!(active_drag.as_ref(), Some(DragKind::Group(k)) if k == gkey);
                        let is_drag_item = matches!(
                            active_drag.as_ref(),
                            Some(DragKind::Item { group_key, item_key }) if group_key == gkey && item_key == key
                        );
                        let is_drag_src = is_drag_grp || is_drag_item;
                        let flash_t = match active_flash.as_ref() {
                            Some((DragKind::Group(k), t)) if k == gkey => *t,
                            Some((DragKind::Item { group_key, item_key }, t))
                                if group_key == gkey && item_key == key =>
                            {
                                *t
                            }
                            _ => 0.0,
                        };
                        let content_dim = if is_drag_src { 0.35 } else { 1.0 };
                        let can_drag = groups[g].items.len() > 1;
                        if is_drag_item {
                            let icon = series_sensors.first().map_or(model::SensorIcon::Load, |&fi| sensors[fi].icon);
                            ghost = Some((
                                DragGhost::Item {
                                    accent: gcolor,
                                    icon,
                                    icon_col: theme::icon_color(pal(), icon),
                                    name: Cow::Borrowed(series_disp),
                                    val: None,
                                },
                                ROW_H,
                            ));
                        }
                        stripe = !stripe;
                        body.row(ROW_H, |mut r| {
                            for k in 0..=ncols {
                                let (_, resp) = r.col(|ui| {
                                    paint_stripe(ui, stripe);
                                    let rect = ui.max_rect().expand2(vec2(4.0, 0.0));
                                    paint_row_fx(ui, rect, gcolor, is_drag_src, flash_t);
                                    if k > 0 {
                                        return;
                                    }
                                    record_drag_bounds(g, Some(it), rect.top(), rect.bottom());
                                    ui.add_space(12.0);
                                    if can_drag {
                                        let grip =
                                            theme::drag_grip(ui, pal().text_faint.gamma_multiply(content_dim), is_drag_item)
                                                .on_hover_text(tx.drag_reorder_tip)
                                                .on_hover_cursor(egui::CursorIcon::Grab);
                                        if grip.drag_started() {
                                            drag_start = Some((
                                                DragKind::Item { group_key: gkey.clone(), item_key: key.clone() },
                                                rect.top(),
                                                ROW_H,
                                            ));
                                        }
                                    } else {
                                        ui.add_space(10.0);
                                    }
                                    collapse_icon(ui, open);
                                    if let Some(&first) = series_sensors.first() {
                                        let icon = sensors[first].icon;
                                        theme::sensor_icon(
                                            ui,
                                            icon,
                                            theme::icon_color(pal(), icon).gamma_multiply(content_dim),
                                        );
                                    }
                                    ui.label(RichText::new(series_disp).color(pal().text_dim.gamma_multiply(content_dim)));
                                    ui.label(
                                        RichText::new((tx.n_sensors)(n))
                                            .size(11.5)
                                            .color(pal().text_faint.gamma_multiply(content_dim)),
                                    );
                                });
                                if resp.clicked() && active_drag.is_none() && drag_start.is_none() {
                                    toggle_series = Some(key.clone());
                                }
                                resp.context_menu(|ui| {
                                    let (prev, next) = item_neighbors(view, g, it);
                                    order_menu(
                                        ui,
                                        OrderMenu {
                                            up: prev.map(|pit| {
                                                LabelAction::MoveItem(
                                                    gkey.clone(),
                                                    key.clone(),
                                                    item_order_key(sensors, &groups[g].items[pit]).to_owned(),
                                                )
                                            }),
                                            down: next.map(|nit| {
                                                LabelAction::MoveItem(
                                                    gkey.clone(),
                                                    key.clone(),
                                                    item_order_key(sensors, &groups[g].items[nit]).to_owned(),
                                                )
                                            }),
                                            reset_group: false,
                                            reset_items: item_order.contains_key(gkey).then_some(gkey.as_str()),
                                        },
                                        &mut acts,
                                    );
                                });
                            }
                        });
                    }
                    Row::Sensor { g, it, i, depth } => {
                        let s = &sensors[i];
                        let gkey = &groups[g].key;
                        let skey = sensor_key(&s.d.id);
                        let wkey = format!("{ALERT_WARN_PREFIX}{}", s.d.id);
                        let ckey = format!("{ALERT_CRIT_PREFIX}{}", s.d.id);
                        let label = labels.get(&skey);
                        let default_name = tx.sensor_name(&s.d.id, &s.d.name);
                        let display = label.map_or_else(|| default_name.clone(), Cow::Borrowed);
                        let thr = alerts.get(&s.d.id).copied();
                        let is_fav = favorites.contains(&s.d.id);
                        let is_hidden = hidden.contains(&s.d.id);
                        let in_widget = widget_set.contains(&i);
                        let in_chart = chart_sensors.iter().any(|c| c == &s.d.id);
                        let cur_status =
                            s.stats.cur.map_or(model::ValueStatus::Neutral, |v| model::value_status(&s.d, v, thr));
                        let is_edit =
                            editing.as_ref().is_some_and(|e| e.key == skey || e.key == wkey || e.key == ckey);
                        let gcolor = accent(groups[g].cat);
                        let is_drag_grp = matches!(active_drag.as_ref(), Some(DragKind::Group(k)) if k == gkey);
                        let is_drag_item = depth == 0
                            && matches!(
                                active_drag.as_ref(),
                                Some(DragKind::Item { group_key, item_key }) if group_key == gkey && item_key == &s.d.id
                            );
                        let is_drag_src = is_drag_grp || is_drag_item;
                        let flash_t = match active_flash.as_ref() {
                            Some((DragKind::Group(k), t)) if k == gkey => *t,
                            Some((DragKind::Item { group_key, item_key }, t))
                                if depth == 0 && group_key == gkey && item_key == &s.d.id =>
                            {
                                *t
                            }
                            _ => 0.0,
                        };
                        let can_drag = depth == 0 && !is_edit && groups[g].items.len() > 1;
                        let dim = (if is_hidden { 0.45 } else { 1.0 }) * (if is_drag_src { 0.35 } else { 1.0 });
                        if is_drag_item {
                            let icon_col = match cur_status {
                                model::ValueStatus::Bad => pal().bad,
                                model::ValueStatus::Warn => pal().warn,
                                _ => theme::icon_color(pal(), s.icon),
                            };
                            let val = s.stats.cur.map(|v| {
                                let (n, u) = model::format_parts(v, s.d.unit);
                                (n, u, theme::status_color(pal(), cur_status))
                            });
                            ghost = Some((
                                DragGhost::Item {
                                    accent: gcolor,
                                    icon: s.icon,
                                    icon_col,
                                    name: display.clone(),
                                    val,
                                },
                                ROW_H,
                            ));
                        }
                        stripe = !stripe;
                        body.row(ROW_H, |mut r| {
                            let (_, resp) = r.col(|ui| {
                                paint_stripe(ui, stripe);
                                let rect = ui.max_rect().expand2(vec2(4.0, 0.0));
                                paint_row_fx(ui, rect, gcolor, is_drag_src, flash_t);
                                record_drag_bounds(g, Some(it), rect.top(), rect.bottom());
                                if depth == 0 {
                                    ui.add_space(10.0);
                                    if can_drag {
                                        let grip = theme::drag_grip(ui, pal().text_faint.gamma_multiply(dim), is_drag_item)
                                            .on_hover_text(tx.drag_reorder_tip)
                                            .on_hover_cursor(egui::CursorIcon::Grab);
                                        if grip.drag_started() {
                                            drag_start = Some((
                                                DragKind::Item {
                                                    group_key: gkey.clone(),
                                                    item_key: s.d.id.clone(),
                                                },
                                                rect.top(),
                                                ROW_H,
                                            ));
                                        }
                                    } else {
                                        ui.add_space(10.0);
                                    }
                                } else {
                                    ui.add_space(42.0);
                                }
                                let icon_color = match cur_status {
                                    model::ValueStatus::Bad => pal().bad,
                                    model::ValueStatus::Warn => pal().warn,
                                    _ => theme::icon_color(pal(), s.icon),
                                }
                                .gamma_multiply(dim);
                                theme::sensor_icon(ui, s.icon, icon_color);
                                if is_fav {
                                    theme::star_icon(ui, true, pal().warn.gamma_multiply(dim));
                                }
                                if let Some(ed) = editing.as_mut().filter(|_| is_edit) {
                                    let unit_lbl = model::format_parts(0.0, s.d.unit).1;
                                    let hint = if ed.key == wkey {
                                        (tx.alert_warn_hint)(unit_lbl)
                                    } else if ed.key == ckey {
                                        (tx.alert_crit_hint)(unit_lbl)
                                    } else {
                                        String::new()
                                    };
                                    label_editor(ui, ed, &hint, &mut acts);
                                    return;
                                }
                                let color =
                                    if label.is_some() { pal().text } else { pal().text_soft }.gamma_multiply(dim);
                                ui.label(RichText::new(display.as_ref()).color(color));
                                if in_widget {
                                    theme::widget_badge_icon(ui, accent(Some(SensorCategory::Cpu)).gamma_multiply(dim))
                                        .on_hover_text(tx.in_widget_tip);
                                }
                                if let Some(w) = thr.and_then(|t| t.warn) {
                                    let (n, u) = model::format_parts(w, s.d.unit);
                                    theme::dot(ui, pal().warn.gamma_multiply(dim));
                                    ui.label(
                                        RichText::new((tx.alert_warn_chip)(&n, u))
                                            .size(11.5)
                                            .color(pal().text_faint.gamma_multiply(dim)),
                                    )
                                    .on_hover_text(tx.alert_warn_tip);
                                }
                                if let Some(c) = thr.and_then(|t| t.crit) {
                                    let (n, u) = model::format_parts(c, s.d.unit);
                                    theme::dot(ui, pal().bad.gamma_multiply(dim));
                                    ui.label(
                                        RichText::new((tx.alert_crit_chip)(&n, u))
                                            .size(11.5)
                                            .color(pal().text_faint.gamma_multiply(dim)),
                                    )
                                    .on_hover_text(tx.alert_crit_tip);
                                }
                            });
                            if !is_edit {
                                if resp.double_clicked() {
                                    acts.push(LabelAction::Start(skey.clone(), display.as_ref().to_owned()));
                                }
                                let resp = if active_drag.is_none() {
                                    resp.on_hover_ui(|ui| {
                                        show_row_tooltip(
                                            ui,
                                            &s.d.name,
                                            Some(&s.d.id),
                                            label.is_some(),
                                            show_sensor_ids,
                                        );
                                    })
                                } else {
                                    resp
                                };
                                resp.context_menu(|ui| {
                                    label_menu(
                                        ui,
                                        &skey,
                                        display.as_ref(),
                                        default_name.as_ref(),
                                        label.is_some(),
                                        Some(SensorMenu {
                                            wkey: &wkey,
                                            ckey: &ckey,
                                            thr,
                                            id: &s.d.id,
                                            is_fav,
                                            is_hidden,
                                            in_chart,
                                            chart_full,
                                            in_widget,
                                            full: widget_full,
                                        }),
                                        &mut acts,
                                    );
                                    if depth == 0 {
                                        let (prev, next) = item_neighbors(view, g, it);
                                        order_menu(
                                            ui,
                                            OrderMenu {
                                                up: prev.map(|pit| {
                                                    LabelAction::MoveItem(
                                                        gkey.clone(),
                                                        s.d.id.clone(),
                                                        item_order_key(sensors, &groups[g].items[pit]).to_owned(),
                                                    )
                                                }),
                                                down: next.map(|nit| {
                                                    LabelAction::MoveItem(
                                                        gkey.clone(),
                                                        s.d.id.clone(),
                                                        item_order_key(sensors, &groups[g].items[nit]).to_owned(),
                                                    )
                                                }),
                                                reset_group: false,
                                                reset_items: item_order.contains_key(gkey).then_some(gkey.as_str()),
                                            },
                                            &mut acts,
                                        );
                                    }
                                });
                            }
                            r.col(|ui| {
                                paint_stripe(ui, stripe);
                                paint_row_fx(ui, ui.max_rect().expand2(vec2(4.0, 0.0)), gcolor, is_drag_src, flash_t);
                                if s.d.unit == SensorUnit::Percent {
                                    if let Some(v) = s.stats.cur {
                                        let bar_color = match cur_status {
                                            model::ValueStatus::Bad => pal().bad,
                                            model::ValueStatus::Warn => pal().warn,
                                            _ => accent(Some(s.d.category)),
                                        }
                                        .gamma_multiply(dim);
                                        level_bar(
                                            ui,
                                            (v - s.d.min_expected) / (s.d.max_expected - s.d.min_expected),
                                            bar_color,
                                        );
                                    }
                                }
                                value_cell(
                                    ui,
                                    s.stats.cur,
                                    s.d.unit,
                                    true,
                                    theme::status_color(pal(), cur_status).gamma_multiply(dim),
                                );
                            });
                            if show_stats {
                                for (col_idx, v) in [s.stats.min(), s.stats.max(), s.stats.avg()].into_iter().enumerate()
                                {
                                    let col_color = if col_idx == 1 {
                                        match v.map(|val| model::value_status(&s.d, val, thr)) {
                                            Some(model::ValueStatus::Bad) => pal().bad,
                                            Some(model::ValueStatus::Warn) => pal().warn,
                                            _ => pal().text_dim,
                                        }
                                    } else {
                                        pal().text_dim
                                    }
                                    .gamma_multiply(dim);
                                    r.col(|ui| {
                                        paint_stripe(ui, stripe);
                                        paint_row_fx(
                                            ui,
                                            ui.max_rect().expand2(vec2(4.0, 0.0)),
                                            gcolor,
                                            is_drag_src,
                                            flash_t,
                                        );
                                        value_cell(ui, v, s.d.unit, false, col_color);
                                    });
                                }
                            }
                            if spark {
                                let color = if model::is_virtual_sensor(&s.d.id) {
                                    accent(None)
                                } else {
                                    accent(Some(s.d.category))
                                }
                                .gamma_multiply(dim);
                                r.col(|ui| {
                                    paint_stripe(ui, stripe);
                                    paint_row_fx(
                                        ui,
                                        ui.max_rect().expand2(vec2(4.0, 0.0)),
                                        gcolor,
                                        is_drag_src,
                                        flash_t,
                                    );
                                    sparkline(ui, i, history.get(&i), color);
                                });
                            }
                            r.col(|ui| {
                                paint_stripe(ui, stripe);
                                paint_row_fx(ui, ui.max_rect().expand2(vec2(4.0, 0.0)), gcolor, is_drag_src, flash_t);
                            });
                        });
                    }
                }
            }
        });
        let mut live_swap_group: Option<(String, String)> = None;
        let mut live_swap_item: Option<(String, String, String)> = None;
        let mut pending_move_group: Option<(String, String)> = None;
        let mut pending_move_item: Option<(String, String, String)> = None;
        if let Some(drag) = active_drag.as_ref() {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            let mut drop_bar: Option<(f32, Color32)> = None;
            if let Some(pos) = pointer_pos {
                match drag {
                    DragKind::Group(src) => {
                        if let (Some(src_g), Some(tg)) = (groups.iter().position(|g| g.key == *src), drop_group_idx) {
                            let src_h = group_y_bounds
                                .iter()
                                .find(|x| x.0 == src_g)
                                .map_or(GROUP_H, |&(_, t, b)| b - t);
                            if let Some(&(_, dst_top, dst_bot)) = group_y_bounds.iter().find(|x| x.0 == tg) {
                                let dst_h = dst_bot - dst_top;
                                let threshold = src_h.min(dst_h);
                                let in_swap = if src_g > tg {
                                    pos.y <= dst_top + threshold
                                } else {
                                    pos.y >= dst_bot - threshold
                                };
                                if in_swap {
                                    live_swap_group = Some((src.clone(), groups[tg].key.clone()));
                                } else {
                                    let y = if src_g > tg { dst_top } else { dst_bot };
                                    drop_bar = Some((y, accent(groups[tg].cat)));
                                    pending_move_group = Some((src.clone(), groups[tg].key.clone()));
                                }
                            }
                        }
                    }
                    DragKind::Item { group_key, item_key } => {
                        if let Some((tg, tit)) = drop_item_target {
                            if groups[tg].key == *group_key {
                                if let Some(src_it) = groups[tg]
                                    .items
                                    .iter()
                                    .position(|it| item_order_key(sensors, it) == item_key.as_str())
                                {
                                    let src_h = item_y_bounds
                                        .iter()
                                        .find(|x| x.0 == tg && x.1 == src_it)
                                        .map_or(ROW_H, |&(_, _, t, b)| b - t);
                                    if let Some(&(_, _, dst_top, dst_bot)) =
                                        item_y_bounds.iter().find(|x| x.0 == tg && x.1 == tit)
                                    {
                                        let dst_h = dst_bot - dst_top;
                                        let threshold = src_h.min(dst_h);
                                        let in_swap = if src_it > tit {
                                            pos.y <= dst_top + threshold
                                        } else {
                                            pos.y >= dst_bot - threshold
                                        };
                                        let dst_key =
                                            item_order_key(sensors, &groups[tg].items[tit]).to_owned();
                                        if in_swap {
                                            live_swap_item =
                                                Some((group_key.clone(), item_key.clone(), dst_key));
                                        } else {
                                            let y = if src_it > tit { dst_top } else { dst_bot };
                                            drop_bar = Some((y, accent(groups[tg].cat)));
                                            pending_move_item =
                                                Some((group_key.clone(), item_key.clone(), dst_key));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(d) = self.dragging.as_mut() {
                let dt = now.saturating_duration_since(d.last_frame).as_secs_f32().clamp(0.001, 0.05);
                if live_swap_group.is_some() || live_swap_item.is_some() {
                    d.line_y = None;
                } else if let Some((target_y, col)) = drop_bar {
                    let alpha = 1.0 - (-24.0 * dt).exp();
                    let ly = d.line_y.map_or(target_y, |cur| cur + (target_y - cur) * alpha);
                    d.line_y = Some(ly);
                    if let Some(painter) = table_painter.as_ref() {
                        let x0 = table_x_range.min + 4.0;
                        let x1 = table_x_range.max - 4.0;
                        painter.hline(x0..=x1, ly, egui::Stroke::new(2.5, col));
                        painter.circle_filled(egui::pos2(x0, ly), 3.5, col);
                        painter.circle_filled(egui::pos2(x1, ly), 3.5, col);
                    }
                    if (ly - target_y).abs() > 0.5 {
                        ctx.request_repaint_after(Duration::from_millis(16));
                    }
                } else {
                    d.line_y = None;
                }
                if let (Some((ghost_data, row_h)), Some(pos)) = (ghost, pointer_pos) {
                    let target_y =
                        (pos.y - d.grab_offset_y).clamp(table_rect.top(), (table_rect.bottom() - row_h).max(table_rect.top()));
                    let alpha = 1.0 - (-28.0 * dt).exp();
                    d.ghost_y += (target_y - d.ghost_y) * alpha;
                    let lift = (now.saturating_duration_since(d.started_at).as_secs_f32() / DRAG_LIFT_SECS).clamp(0.0, 1.0);
                    let card_x = table_x_range.min + 14.0 + ((pos.x - d.grab_x) * 0.10).clamp(-14.0, 14.0);
                    let card_w = (table_rect.width() - 28.0).clamp(180.0, 560.0);
                    let g_accent = match &ghost_data {
                        DragGhost::Group { accent, .. } | DragGhost::Item { accent, .. } => *accent,
                    };
                    let frame = egui::Frame::new()
                        .fill(pal().surface_hi)
                        .stroke(egui::Stroke::new(1.2, g_accent.gamma_multiply(0.85 * lift)))
                        .corner_radius(CornerRadius::same(7))
                        .shadow(egui::Shadow {
                            offset: [0, 4],
                            blur: 10,
                            spread: 0,
                            color: Color32::from_black_alpha((95.0 * lift) as u8),
                        })
                        .inner_margin(Margin::symmetric(10, 5));
                    egui::Area::new(egui::Id::unique("drag_ghost"))
                        .order(egui::Order::Foreground)
                        .interactable(false)
                        .fixed_pos(egui::pos2(card_x, d.ghost_y))
                        .show(&ctx, |ui| {
                            frame.show(ui, |ui| {
                                ui.set_min_width(card_w);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    theme::drag_grip(ui, pal().text_dim, true);
                                    match &ghost_data {
                                        DragGhost::Group { accent, badge, name, count } => {
                                            ui.label(
                                                RichText::new(badge.to_uppercase()).font(semibold(11.5)).color(*accent),
                                            );
                                            ui.label(RichText::new(*name).font(semibold(13.5)).color(pal().text));
                                            ui.label(
                                                RichText::new(count.to_string()).size(11.5).color(pal().text_faint),
                                            );
                                        }
                                        DragGhost::Item { icon, icon_col, name, val, .. } => {
                                            theme::sensor_icon(ui, *icon, *icon_col);
                                            ui.label(RichText::new(name.as_ref()).color(pal().text));
                                            if let Some((num, u, col)) = val {
                                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                                    ui.spacing_mut().item_spacing.x = 4.0;
                                                    if !u.is_empty() {
                                                        ui.label(
                                                            RichText::new(*u).size(11.5).color(pal().text_faint),
                                                        );
                                                    }
                                                    ui.label(RichText::new(num).font(semibold(13.0)).color(*col));
                                                });
                                            }
                                        }
                                    }
                                });
                            });
                        });
                    if lift < 1.0 || (d.ghost_y - target_y).abs() > 0.5 {
                        ctx.request_repaint_after(Duration::from_millis(16));
                    }
                }
                d.last_frame = now;
            }
        }
        if let Some((kind, row_top, row_h)) = drag_start {
            let orig_item_order = match &kind {
                DragKind::Group(_) => None,
                DragKind::Item { group_key, .. } => {
                    Some((group_key.clone(), self.prefs.item_order.get(group_key).cloned().unwrap_or_default()))
                }
            };
            let pos = pointer_pos.unwrap_or_else(|| egui::pos2(table_x_range.min + 14.0, row_top + row_h * 0.5));
            self.dragging = Some(DragState {
                kind,
                orig_group_order: self.prefs.group_order.clone(),
                orig_item_order,
                moved: false,
                grab_x: pos.x,
                grab_offset_y: (pos.y - row_top).clamp(0.0, row_h),
                ghost_y: row_top,
                line_y: None,
                started_at: now,
                last_frame: now,
            });
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if primary_released || !primary_down {
            if let Some(mut drag) = self.dragging.take() {
                if let Some((src, dst)) = pending_move_group {
                    drag.moved |= self.apply_move_group(&src, &dst);
                } else if let Some((gk, src, dst)) = pending_move_item {
                    drag.moved |= self.apply_move_item(&gk, &src, &dst);
                }
                if drag.moved {
                    self.settle_flash = Some((drag.kind, now));
                    self.schedule_prefs_save();
                    ctx.request_repaint_after(Duration::from_millis(16));
                }
            }
        } else if let Some((src, dst)) = live_swap_group {
            if self.apply_move_group(&src, &dst) {
                if let Some(d) = self.dragging.as_mut() {
                    d.moved = true;
                }
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        } else if let Some((gk, src, dst)) = live_swap_item {
            if self.apply_move_item(&gk, &src, &dst) {
                if let Some(d) = self.dragging.as_mut() {
                    d.moved = true;
                }
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        }
        self.editing = editing;
        for a in acts {
            match a {
                LabelAction::Start(key, buf) => self.editing = Some(Editing { key, buf, focus: true }),
                LabelAction::Cancel => self.editing = None,
                LabelAction::ClearAlerts(id) => self.clear_alerts(&id),
                LabelAction::ToggleWidget(id) => self.toggle_widget_sensor(&id),
                LabelAction::ToggleFavorite(id) => self.toggle_favorite(&id),
                LabelAction::ToggleHidden(id) => self.toggle_hidden(&id),
                LabelAction::ToggleChart(id) => self.toggle_chart_sensor(&id),
                LabelAction::MoveGroup(src, dst) => self.move_group(&src, &dst),
                LabelAction::MoveItem(gk, src, dst) => self.move_item(&gk, &src, &dst),
                LabelAction::ResetGroupOrder => self.reset_group_order(),
                LabelAction::ResetItemOrder(gk) => self.reset_item_order(&gk),
                LabelAction::Set(key, v) => {
                    if self.editing.as_ref().is_some_and(|e| e.key == key) {
                        self.editing = None;
                    }
                    if let Some(id) = key.strip_prefix(ALERT_WARN_PREFIX) {
                        self.set_alert(id, false, &v);
                    } else if let Some(id) = key.strip_prefix(ALERT_CRIT_PREFIX) {
                        self.set_alert(id, true, &v);
                    } else {
                        if let Err(e) = self.labels.set(&key, &v) {
                            self.last_error = Some(e);
                        }
                        self.refresh_search();
                    }
                }
            }
        }
        if let Some(k) = toggle_group {
            if self.collapsed.remove(&k) {
                self.prefs.collapsed_groups.remove(&k);
            } else {
                if self.prefs.collapsed_groups.len() < model::MAX_COLLAPSED {
                    self.prefs.collapsed_groups.insert(k.clone());
                }
                self.collapsed.insert(k);
            }
            self.schedule_prefs_save();
        }
        if let Some(k) = toggle_series {
            if !self.open_series.remove(&k) {
                self.open_series.insert(k);
            }
        }
    }
}

const UNIT_W: f32 = 34.0;
const VAL_W: f32 = 104.0;

fn item_order_key<'a>(sensors: &'a [Sensor], item: &'a Item) -> &'a str {
    match item {
        Item::One(i) => &sensors[*i].d.id,
        Item::Series { key, .. } => key.as_str(),
    }
}

fn group_neighbors(view: &[Row], g: usize) -> (Option<usize>, Option<usize>) {
    let (mut prev, mut seen) = (None, false);
    for row in view {
        if let Row::Group { g: cur, .. } = *row {
            if seen {
                return (prev, Some(cur));
            }
            if cur == g {
                seen = true;
            } else {
                prev = Some(cur);
            }
        }
    }
    (prev, None)
}

fn item_neighbors(view: &[Row], g: usize, it: usize) -> (Option<usize>, Option<usize>) {
    let (mut prev, mut seen) = (None, false);
    for row in view {
        let cur_it = match *row {
            Row::Series { g: rg, it: rit, .. } if rg == g => Some(rit),
            Row::Sensor { g: rg, it: rit, depth: 0, .. } if rg == g => Some(rit),
            _ => None,
        };
        if let Some(cur) = cur_it {
            if seen {
                return (prev, Some(cur));
            }
            if cur == it {
                seen = true;
            } else {
                prev = Some(cur);
            }
        }
    }
    (prev, None)
}

struct OrderMenu<'a> {
    up: Option<LabelAction>,
    down: Option<LabelAction>,
    reset_group: bool,
    reset_items: Option<&'a str>,
}

fn order_menu(ui: &mut Ui, m: OrderMenu<'_>, acts: &mut Vec<LabelAction>) {
    if m.up.is_none() && m.down.is_none() && !m.reset_group && m.reset_items.is_none() {
        return;
    }
    let t = tr();
    ui.separator();
    if let Some(a) = m.up {
        if ui.button(t.move_up).clicked() {
            acts.push(a);
            ui.close();
        }
    }
    if let Some(a) = m.down {
        if ui.button(t.move_down).clicked() {
            acts.push(a);
            ui.close();
        }
    }
    if m.reset_group && ui.button(t.reset_group_order).clicked() {
        acts.push(LabelAction::ResetGroupOrder);
        ui.close();
    }
    if let Some(gk) = m.reset_items {
        if ui.button(t.reset_sensor_order).clicked() {
            acts.push(LabelAction::ResetItemOrder(gk.to_owned()));
            ui.close();
        }
    }
}

fn sensor_matches_pill(s: &Sensor, p: Pill) -> bool {
    if model::is_virtual_sensor(&s.d.id) {
        p == Pill::All
    } else {
        p.matches(s.d.category)
    }
}

fn paint_row_fx(ui: &Ui, rect: Rect, color: Color32, is_drag_src: bool, flash_t: f32) {
    let p = ui.painter();
    if is_drag_src {
        p.rect_filled(rect, 0.0, color.gamma_multiply(0.10));
        let border = egui::Stroke::new(1.0, color.gamma_multiply(0.45));
        p.hline(rect.x_range(), rect.top() + 0.5, border);
        p.hline(rect.x_range(), rect.bottom() - 0.5, border);
    } else if flash_t > 0.0 {
        p.rect_filled(rect, 0.0, color.gamma_multiply(0.22 * flash_t));
    }
}

fn show_row_tooltip(ui: &mut Ui, original: &str, id: Option<&str>, renamed: bool, show_id: bool) {
    let t = tr();
    ui.set_max_width(320.0);
    ui.spacing_mut().item_spacing.y = 3.0;
    let display = id.map_or(Cow::Borrowed(original), |id| t.sensor_name(id, original));
    let title = if renamed { (t.original_name)(display.as_ref()) } else { display.into_owned() };
    ui.label(RichText::new(title).font(semibold(12.5)).color(pal().text));
    if let Some(id) = id {
        if let Some(desc) = t.sensor_desc(id, original) {
            ui.add(egui::Label::new(RichText::new(desc).size(12.0).color(pal().text_soft)).wrap());
        }
        if show_id {
            ui.label(RichText::new(id).font(FontId::monospace(11.0)).color(pal().text_faint));
        }
        ui.label(RichText::new(t.hint_sensor).size(11.0).color(pal().text_faint));
    } else {
        ui.label(RichText::new(t.hint_group).size(11.0).color(pal().text_faint));
    }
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

/// `sensor` is `Some` for sensor rows (alert + fav/hide/chart/widget actions); devices have none.
fn label_menu(
    ui: &mut Ui,
    key: &str,
    current: &str,
    original: &str,
    renamed: bool,
    sensor: Option<SensorMenu<'_>>,
    acts: &mut Vec<LabelAction>,
) {
    let t = tr();
    if ui.button(t.rename).clicked() {
        acts.push(LabelAction::Start(key.to_owned(), current.to_owned()));
        ui.close();
    }
    if renamed && ui.button((t.restore)(original)).clicked() {
        acts.push(LabelAction::Set(key.to_owned(), String::new()));
        ui.close();
    }
    let Some(s) = sensor else { return };
    if ui.button(if s.is_fav { t.fav_remove } else { t.fav_add }).clicked() {
        acts.push(LabelAction::ToggleFavorite(s.id.to_owned()));
        ui.close();
    }
    let chart_btn = if s.in_chart {
        ui.button(t.chart_remove)
    } else {
        ui.add_enabled(!s.chart_full, egui::Button::new(t.chart_add)).on_disabled_hover_text(t.chart_full)
    };
    if chart_btn.clicked() {
        acts.push(LabelAction::ToggleChart(s.id.to_owned()));
        ui.close();
    }
    let btn = if s.in_widget {
        ui.button(t.widget_remove)
    } else {
        ui.add_enabled(!s.full, egui::Button::new(t.widget_add)).on_disabled_hover_text(t.widget_full)
    };
    if btn.clicked() {
        acts.push(LabelAction::ToggleWidget(s.id.to_owned()));
        ui.close();
    }
    ui.separator();
    if ui.button(t.alert_warn_above).on_hover_text(t.alert_warn_tip).clicked() {
        let cur = s.thr.and_then(|a| a.warn).map_or_else(String::new, |v| v.to_string());
        acts.push(LabelAction::Start(s.wkey.to_owned(), cur));
        ui.close();
    }
    if ui.button(t.alert_crit_above).on_hover_text(t.alert_crit_tip).clicked() {
        let cur = s.thr.and_then(|a| a.crit).map_or_else(String::new, |v| v.to_string());
        acts.push(LabelAction::Start(s.ckey.to_owned(), cur));
        ui.close();
    }
    if s.thr.is_some_and(|a| !a.is_empty()) && ui.button(t.alert_remove_all).clicked() {
        acts.push(LabelAction::ClearAlerts(s.id.to_owned()));
        ui.close();
    }
    ui.separator();
    if ui.button(if s.is_hidden { t.unhide_sensor } else { t.hide_sensor }).clicked() {
        acts.push(LabelAction::ToggleHidden(s.id.to_owned()));
        ui.close();
    }
}

/// Enter or click-away saves, Escape cancels; an empty name restores the original (an empty alert threshold removes it).
fn label_editor(ui: &mut Ui, ed: &mut Editing, hint: &str, acts: &mut Vec<LabelAction>) {
    let r = ui.add(
        egui::TextEdit::singleline(&mut ed.buf)
            .hint_text(hint)
            .char_limit(model::MAX_LABEL_CHARS)
            .desired_width((ui.available_width() - 12.0).clamp(80.0, 320.0))
            .margin(Margin::symmetric(6, 2)),
    );
    if ed.focus {
        r.request_focus();
        ed.focus = false;
    }
    if r.lost_focus() {
        acts.push(if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            LabelAction::Cancel
        } else {
            LabelAction::Set(ed.key.clone(), ed.buf.clone())
        });
    }
}

fn paint_stripe(ui: &Ui, on: bool) {
    if on {
        ui.painter().rect_filled(ui.max_rect().expand2(vec2(4.0, 0.0)), 0.0, ui.visuals().faint_bg_color);
    }
}

fn collapse_icon(ui: &mut Ui, open: bool) {
    let (_, icon) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
    egui::collapsing_header::paint_default_icon(ui, if open { 1.0 } else { 0.0 }, &icon);
}

fn level_bar(ui: &Ui, frac: f64, color: Color32) {
    if !frac.is_finite() {
        return;
    }
    let b = val_block(ui.max_rect());
    let track = Rect::from_min_max(b.left_bottom() + vec2(0.0, -5.0), b.right_bottom() + vec2(0.0, -3.0));
    let fill = Rect::from_min_size(track.min, vec2(track.width() * frac.clamp(0.0, 1.0) as f32, track.height()));
    ui.painter().rect_filled(track, CornerRadius::same(1), pal().surface_hi);
    ui.painter().rect_filled(fill, CornerRadius::same(1), color.gamma_multiply(0.85));
}

/// Number + unit block, centered in its column, so values line up on the decimal and stay centered when resized.
fn val_block(cell: Rect) -> Rect {
    Rect::from_center_size(cell.center(), vec2(VAL_W.min(cell.width() - 8.0).max(0.0), cell.height()))
}

fn value_cell(ui: &mut Ui, v: Option<f64>, unit: SensorUnit, strong: bool, color: Color32) {
    let b = val_block(ui.max_rect());
    ui.scope_builder(egui::UiBuilder::new().max_rect(b).layout(Layout::right_to_left(Align::Center)), |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let Some(v) = v else {
            ui.add_space(UNIT_W + 4.0);
            ui.label(RichText::new("—").color(pal().text_faint));
            return;
        };
        let (num, u) = model::format_parts(v, unit);
        ui.allocate_ui_with_layout(vec2(UNIT_W, ROW_H), Layout::left_to_right(Align::Center), |ui| {
            ui.label(RichText::new(u).size(11.5).color(pal().text_faint));
        });
        let font = if strong { semibold(13.5) } else { FontId::proportional(13.5) };
        ui.label(RichText::new(num).font(font).color(color));
    });
}

fn sparkline(ui: &mut Ui, i: usize, buf: Option<&VecDeque<f64>>, color: Color32) {
    let Some(buf) = buf.filter(|b| !b.is_empty()) else { return };
    let pts: PlotPoints = buf.iter().enumerate().map(|(x, &y)| [x as f64, y]).collect();
    Plot::new(("spark", i))
        .height(ROW_H - 6.0)
        .width(ui.available_width() - 8.0)
        .show_axes(false)
        .show_grid(false)
        .show_background(false)
        .show_x(false)
        .show_y(false)
        .allow_drag(false)
        .allow_zoom(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .allow_double_click_reset(false)
        .include_x(0.0)
        .include_x((HISTORY_LEN - 1) as f64)
        .show(ui, |p| p.line(Line::new("", pts).width(1.5).color(color)));
}

impl App {
    fn widget_ui(&mut self, ui: &mut Ui) {
        let p = &theme::DARK;
        let t = tr();
        let horiz = self.prefs.widget_horizontal;
        let margin = if horiz { Margin::symmetric(8, 4) } else { Margin::symmetric(10, 8) };
        let frame = egui::Frame::new().fill(p.bg).stroke(egui::Stroke::new(1.0, p.line)).inner_margin(margin);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 2.0);
            ui.spacing_mut().interact_size.y = 18.0;
            let mut close_rect = Rect::NOTHING;
            let mut layout_rect = Rect::NOTHING;
            let mut flip_layout = false;
            let dot_col = match self.conn {
                Conn::Connected => p.ok,
                Conn::Connecting => p.text_faint,
                Conn::Retry { .. } => p.bad,
            };
            let ids = self.widget_indices();
            if horiz {
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), ui.available_height().max(22.0)),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let (dr, _) = ui.allocate_exact_size(vec2(7.0, 14.0), Sense::hover());
                        ui.painter().circle_filled(dr.center(), 3.0, dot_col);
                        ui.label(RichText::new("HWAX").font(semibold(11.0)).color(p.text_dim));
                        ui.add_space(4.0);
                        for (idx_pos, i) in ids.iter().enumerate() {
                            let s = &self.sensors[*i];
                            let st = s.stats.cur.map_or(model::ValueStatus::Neutral, |v| {
                                model::value_status(&s.d, v, self.prefs.alerts.get(&s.d.id).copied())
                            });
                            let icon_col = match st {
                                model::ValueStatus::Bad => p.bad,
                                model::ValueStatus::Warn => p.warn,
                                _ => theme::icon_color(p, s.icon),
                            };
                            theme::sensor_icon(ui, s.icon, icon_col);
                            if self.prefs.widget_labels {
                                ui.label(RichText::new(self.widget_tag(*i)).font(semibold(9.5)).color(p.text_dim));
                            }
                            if let Some(v) = s.stats.cur {
                                let (num, u) = model::format_parts(v, s.d.unit);
                                let col = theme::status_color(p, st);
                                ui.label(RichText::new(num).font(semibold(12.5)).color(col))
                                    .on_hover_text(self.display_name(*i).as_ref());
                                if !u.is_empty() {
                                    ui.label(RichText::new(u).size(10.5).color(p.text_faint));
                                }
                            } else {
                                ui.label(RichText::new("—").size(12.0).color(p.text_faint))
                                    .on_hover_text(self.display_name(*i).as_ref());
                            }
                            if idx_pos + 1 < ids.len() {
                                ui.add_space(8.0);
                            }
                        }
                        let content_w = f64::from((ui.cursor().left() - ui.max_rect().left()).max(0.0));
                        let needed = (content_w + 8.0 + 40.0 + 18.0).clamp(160.0, 960.0);
                        if self.widget_horiz_sig != ids {
                            self.widget_horiz_sig = ids.clone();
                            self.widget_horiz_w = Some((needed + 2.0).ceil().clamp(160.0, 960.0));
                        } else if let Some(cur) = self.widget_horiz_w {
                            if needed > cur {
                                self.widget_horiz_w = Some((needed + 2.0).ceil().clamp(160.0, 960.0));
                            } else if cur - needed > 12.0 {
                                self.widget_horiz_w = Some((needed + 4.0).ceil().clamp(160.0, 960.0));
                            }
                        } else {
                            self.widget_horiz_w = Some((needed + 2.0).ceil().clamp(160.0, 960.0));
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let (rect, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                            close_rect = rect;
                            if resp.hovered() {
                                ui.painter().rect_filled(rect, CornerRadius::same(4), p.surface_hi);
                            }
                            let c = rect.center();
                            let col = if resp.hovered() { p.text } else { p.text_dim };
                            ui.painter()
                                .line_segment([c + vec2(-3.5, -3.5), c + vec2(3.5, 3.5)], egui::Stroke::new(1.4, col));
                            ui.painter()
                                .line_segment([c + vec2(-3.5, 3.5), c + vec2(3.5, -3.5)], egui::Stroke::new(1.4, col));
                            if resp.on_hover_text(t.widget_restore).clicked() {
                                self.compact = false;
                                self.widget_horiz_w = None;
                                self.widget_horiz_sig.clear();
                            }
                            let lresp = theme::layout_button(ui, horiz);
                            layout_rect = lresp.rect;
                            if lresp.on_hover_text(t.widget_vertical).clicked() {
                                flip_layout = true;
                            }
                        });
                    },
                );
            } else {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 20.0), Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let (dr, _) = ui.allocate_exact_size(vec2(7.0, 14.0), Sense::hover());
                    ui.painter().circle_filled(dr.center(), 3.0, dot_col);
                    ui.label(RichText::new("HWAX").font(semibold(11.0)).color(p.text_dim));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let (rect, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                        close_rect = rect;
                        if resp.hovered() {
                            ui.painter().rect_filled(rect, CornerRadius::same(4), p.surface_hi);
                        }
                        let c = rect.center();
                        let col = if resp.hovered() { p.text } else { p.text_dim };
                        ui.painter()
                            .line_segment([c + vec2(-3.5, -3.5), c + vec2(3.5, 3.5)], egui::Stroke::new(1.4, col));
                        ui.painter()
                            .line_segment([c + vec2(-3.5, 3.5), c + vec2(3.5, -3.5)], egui::Stroke::new(1.4, col));
                        if resp.on_hover_text(t.widget_restore).clicked() {
                            self.compact = false;
                            self.widget_horiz_w = None;
                            self.widget_horiz_sig.clear();
                        }
                        let lresp = theme::layout_button(ui, horiz);
                        layout_rect = lresp.rect;
                        if lresp.on_hover_text(t.widget_horizontal).clicked() {
                            flip_layout = true;
                        }
                    });
                });
                ui.add_space(2.0);
                if ids.is_empty() {
                    let msg = if !matches!(self.conn, Conn::Connected) { t.connecting } else { t.widget_empty };
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), WIDGET_ROW_H),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.label(RichText::new(msg).size(11.5).color(p.text_dim));
                        },
                    );
                } else {
                    for i in ids {
                        let s = &self.sensors[i];
                        let name = self.display_name(i);
                        let st = s.stats.cur.map_or(model::ValueStatus::Neutral, |v| {
                            model::value_status(&s.d, v, self.prefs.alerts.get(&s.d.id).copied())
                        });
                        let icon_col = match st {
                            model::ValueStatus::Bad => p.bad,
                            model::ValueStatus::Warn => p.warn,
                            _ => theme::icon_color(p, s.icon),
                        };
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), WIDGET_ROW_H),
                            Layout::right_to_left(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                if let Some(v) = s.stats.cur {
                                    let (num, u) = model::format_parts(v, s.d.unit);
                                    let col = theme::status_color(p, st);
                                    ui.label(RichText::new(u).size(11.0).color(p.text_faint));
                                    ui.label(RichText::new(num).font(semibold(13.5)).color(col));
                                } else {
                                    ui.label(RichText::new("—").size(13.0).color(p.text_faint));
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    theme::sensor_icon(ui, s.icon, icon_col);
                                    ui.add(
                                        egui::Label::new(RichText::new(name.as_ref()).size(12.5).color(p.text_soft))
                                            .truncate(),
                                    );
                                });
                            },
                        );
                    }
                }
            }
            if flip_layout {
                self.prefs.widget_horizontal = !self.prefs.widget_horizontal;
                self.widget_horiz_w = None;
                self.widget_horiz_sig.clear();
                self.schedule_prefs_save();
            }
            let over_btn = ui.input(|i| {
                i.pointer.latest_pos().is_some_and(|pos| close_rect.contains(pos) || layout_rect.contains(pos))
            });
            if !over_btn {
                if ui.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary)) {
                    self.compact = false;
                    self.widget_horiz_w = None;
                    self.widget_horiz_sig.clear();
                } else if ui.input(|i| i.pointer.primary_down() && i.pointer.is_decidedly_dragging()) {
                    self.drag_requested = true;
                }
            }
        });
    }
}

impl shell::App for App {
    fn logic(&mut self, ctx: &egui::Context, minimized: bool) {
        self.apply_theme(ctx);
        self.drain();
        if self.svc.poll() {
            self.reconnect_now();
        }
        self.pump_hw_refresh(ctx);
        if let Some(u) = &mut self.updater {
            u.poll();
        }
        if let Some((action, reboot)) = self.pawnio_mgr.as_mut().and_then(pawnio_mgr::PawnIoMgr::poll) {
            match action {
                pawnio_mgr::Action::Install => {
                    self.pawnio_installed = if cfg!(test) { true } else { pawnio_mgr::is_installed() };
                    if matches!(self.conn, Conn::Connected) && !reboot {
                        if self.daemon.is_some_and(|d| !d.pawnio_enabled) {
                            self.send_settings(None, Some(true));
                        } else {
                            self.request_refresh(Instant::now());
                        }
                    }
                }
                pawnio_mgr::Action::Uninstall => {
                    self.pawnio_installed = if cfg!(test) { false } else { pawnio_mgr::is_installed() };
                    if matches!(self.conn, Conn::Connected) {
                        self.request_refresh(Instant::now());
                    }
                }
            }
        }
        if let Some(since) = self.pending_pawnio_uninstall {
            let ready = self.daemon.is_some_and(|d| !d.pawnio_enabled)
                || !matches!(self.conn, Conn::Connected)
                || since.elapsed() >= Duration::from_secs(2);
            if ready {
                self.pending_pawnio_uninstall = None;
                if !cfg!(test) {
                    if let Some(mgr) = &mut self.pawnio_mgr {
                        mgr.start_uninstall();
                    }
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        if self.prefs_save_at.is_some_and(|at| Instant::now() >= at) {
            self.flush_prefs();
        }
        self.sync_subscription(minimized);
        if self.logged_error != self.last_error {
            if let Some(e) = &self.last_error {
                diag::write("ERROR", e);
            }
            self.logged_error.clone_from(&self.last_error);
        }
    }

    fn close_to_tray(&self) -> bool {
        self.prefs.close_to_tray
    }

    fn tray(&mut self) -> TrayState {
        self.tray_state()
    }

    fn compact(&self) -> Option<shell::CompactSpec> {
        self.compact.then(|| self.compact_spec())
    }

    fn on_toggle_widget(&mut self) {
        self.compact = !self.compact;
        self.settings_open = false;
        if !self.compact {
            self.widget_horiz_w = None;
            self.widget_horiz_sig.clear();
        }
    }

    fn on_widget_moved(&mut self, pos: [i32; 2]) {
        if self.prefs.widget_pos != Some(pos) {
            self.prefs.widget_pos = Some(pos);
            self.schedule_prefs_save();
        }
    }

    fn take_drag(&mut self) -> bool {
        std::mem::take(&mut self.drag_requested)
    }

    fn widget_pos(&self) -> Option<[i32; 2]> {
        self.prefs.widget_pos
    }

    fn on_toggle_click_through(&mut self) {
        self.toggle_click_through();
    }

    fn main_geometry(&self) -> (Option<[i32; 2]>, Option<[f64; 2]>) {
        (self.prefs.main_pos, self.prefs.main_size)
    }

    fn on_main_geometry(&mut self, pos: [i32; 2], size: [f64; 2]) {
        let size = model::sanitize_main_size(size).or(self.prefs.main_size);
        if self.prefs.main_pos != Some(pos) || self.prefs.main_size != size {
            self.prefs.main_pos = Some(pos);
            self.prefs.main_size = size;
            self.schedule_prefs_save();
        }
    }

    fn flush_prefs(&mut self) {
        if self.prefs_save_at.take().is_some() {
            if let Err(e) = self.prefs.save() {
                self.last_error = Some(e);
            }
        }
    }

    fn tray_menu(&self) -> tray::TrayMenu {
        let label = |i: usize| format!("{} — {}", self.sensors[i].d.device, self.display_name(i));
        let mut sensors: Vec<(String, String)> = self
            .prefs
            .favorites
            .iter()
            .filter_map(|id| self.index.get(id).map(|&i| (id.clone(), label(i))))
            .collect();
        // A non-favorite pick from Settings stays visible (and checked) here.
        if let Some((id, &i)) = self
            .prefs
            .tray_sensor
            .as_deref()
            .filter(|id| !self.prefs.favorites.contains(*id))
            .and_then(|id| self.index.get_key_value(id))
        {
            sensors.insert(0, (id.clone(), label(i)));
        }
        tray::TrayMenu {
            tray_sensor: self.prefs.tray_sensor.clone(),
            sensors,
            widget_shown: self.compact,
            widget_horizontal: self.prefs.widget_horizontal,
            widget_click_through: self.prefs.widget_click_through,
        }
    }

    fn on_tray_cmd(&mut self, cmd: tray::TrayCmd) {
        match cmd {
            tray::TrayCmd::TraySensor(v) if self.prefs.tray_sensor != v => {
                self.prefs.tray_sensor = v;
                self.refresh_tray();
            }
            tray::TrayCmd::WidgetHorizontal(h) if self.prefs.widget_horizontal != h => {
                self.prefs.widget_horizontal = h;
                self.widget_horiz_w = None;
                self.widget_horiz_sig.clear();
            }
            _ => return,
        }
        if let Err(e) = self.prefs.save() {
            self.last_error = Some(e);
        }
    }

    fn on_resumed(&mut self) -> Option<Instant> {
        diag::write("INFO", "resumed from sleep");
        self.reconnect_now();
        // Drivers and the daemon's providers need a moment after resume before a re-probe is useful.
        self.hw_refresh.bump(Instant::now(), RESUME_REFRESH_DELAY, HW_REFRESH_MAX_WAIT);
        self.hw_refresh.due()
    }

    fn on_devices_changed(&mut self) -> Option<Instant> {
        self.hw_refresh.bump(Instant::now(), DEVICE_REFRESH_DEBOUNCE, HW_REFRESH_MAX_WAIT);
        self.hw_refresh.due()
    }

    fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if self.compact {
            self.widget_ui(ui);
            if matches!(self.conn, Conn::Retry { .. }) {
                ctx.request_repaint_after(Duration::from_millis(500));
            }
            self.sync_subscription(false);
            return;
        }
        if self.editing.is_none() && !self.settings_open && ctx.input(|i| i.key_pressed(egui::Key::F5)) {
            self.request_refresh(Instant::now());
        }
        let view = self.compute_view();
        egui::Panel::top("top").frame(egui::Frame::new().fill(pal().bg)).show(ui, |ui| {
            self.banner(ui);
            self.update_banner(ui);
            egui::Frame::new()
                .inner_margin(Margin { left: 12, right: 12, top: 8, bottom: 8 })
                .show(ui, |ui| self.toolbar(ui));
        });
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(pal().bg).inner_margin(Margin::symmetric(12, 6)))
            .show(ui, |ui| self.status_bar(ui));
        if !self.chart_sensors.is_empty() {
            egui::Panel::bottom("chart")
                .exact_size(CHART_PANEL_H)
                .frame(egui::Frame::new().fill(pal().bg).inner_margin(Margin { left: 8, right: 8, top: 4, bottom: 0 }))
                .show(ui, |ui| self.chart_panel(ui));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pal().bg).inner_margin(Margin::symmetric(8, 0)))
            .show(ui, |ui| {
                if self.sensors.is_empty() && self.show_service_fix() {
                    ui.vertical_centered(|ui| {
                        ui.add_space((ui.available_height() / 2.0 - 40.0).max(0.0));
                        ui.label(RichText::new(tr().connecting_daemon).color(pal().text_dim));
                        ui.add_space(8.0);
                        self.service_fix_ui(ui);
                    });
                } else if self.sensors.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new(if matches!(self.conn, Conn::Connected) {
                                tr().waiting_list
                            } else {
                                tr().connecting_daemon
                            })
                            .color(pal().text_dim),
                        );
                    });
                } else {
                    self.table(ui, &view);
                }
            });
        if self.settings_open {
            self.settings_modal(&ctx);
        } else if self.changelog_open {
            self.changelog_modal(&ctx);
        }
        if self.rec.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
        if let Some(until) = self.refresh_cooldown_until {
            let now = Instant::now();
            if until > now {
                ctx.request_repaint_after(until - now);
            }
        }
        if self.diag_collect.is_some_and(|at| Instant::now() >= at) {
            self.copy_diagnostics(&ctx);
        }
        if matches!(self.conn, Conn::Retry { .. }) {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
        self.compute_view();
        self.sync_subscription(false);
    }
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
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, RawInput};

    thread_local! {
        static SCREEN: std::cell::Cell<egui::Vec2> = const { std::cell::Cell::new(egui::Vec2::new(980.0, 680.0)) };
    }

    fn frame(ctx: &egui::Context, app: &mut App, events: Vec<Event>) {
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN.get())), events, ..Default::default() };
        ctx.run_ui(input, |ui| shell::App::ui(app, ui)).textures_delta.clear();
    }

    fn click(ctx: &egui::Context, app: &mut App, pos: Pos2, button: PointerButton) {
        let ev = |pressed| Event::PointerButton { pos, button, pressed, modifiers: Default::default() };
        for events in [vec![Event::PointerMoved(pos)], vec![ev(true)], vec![ev(false)], vec![]] {
            frame(ctx, app, events);
        }
    }

    fn desc(id: &str, cat: SensorCategory) -> SensorDescriptor {
        SensorDescriptor {
            id: id.into(),
            device: "Dev".into(),
            name: format!("S {id}"),
            category: cat,
            unit: SensorUnit::Celsius,
            min_expected: 0.0,
            max_expected: 100.0,
        }
    }

    #[test]
    fn sensor_list_swap_keeps_stats_and_settings_panel_works() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut app = App::new(std::sync::Arc::new(|| {}));
        let (tx, sent) = std::sync::mpsc::channel();
        (app.tx, app.rx, app.prefs, app.labels) =
            (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
        app.sparkline = true;
        app.set_sensors(["a", "b", "c"].map(|i| desc(i, SensorCategory::Cpu)).to_vec());
        for v in [40.0, 50.0] {
            app.on_message(ServerMessage::Tick {
                ts_ms: 0,
                values: [("a".to_string(), v), ("b".to_string(), v)].into(),
            });
        }
        app.sent = Some(vec![]);
        app.set_sensors(["c", "a", "d"].map(|i| desc(i, SensorCategory::Cpu)).to_vec());
        let a = &app.sensors[app.index["a"]];
        assert_eq!((a.stats.cur, a.stats.min(), a.stats.max()), (Some(50.0), Some(40.0), Some(50.0)));
        assert_eq!(app.history[&app.index["a"]].len(), 2);
        assert!(!app.index.contains_key("b") && app.history.len() == 1 && app.sent.is_none());
        assert_eq!(app.visible.len(), 3);

        // Settings modal: gear opens it, switches send SettingsSet with the daemon's value flipped.
        SCREEN.set(vec2(980.0, 680.0));
        app.conn = Conn::Connected;
        app.daemon = Some(DaemonSettings { external_access: true, pawnio_enabled: true });
        frame(&ctx, &mut app, vec![]);
        let open = (642..676).step_by(4).any(|y| {
            click(&ctx, &mut app, Pos2::new(954.0, y as f32), PointerButton::Primary);
            app.settings_open
        });
        assert!(open, "gear must open the settings modal");
        // Tall enough that the whole modal fits without scrolling.
        SCREEN.set(vec2(980.0, 1400.0));
        frame(&ctx, &mut app, vec![]);
        let msg =
            |sent: &Receiver<ClientMessage>| sent.try_iter().find(|m| matches!(m, ClientMessage::SettingsSet { .. }));
        let hit = |ctx: &egui::Context, app: &mut App, x: f32, from: i32, pred: &dyn Fn(&App) -> bool| {
            (from..1400).step_by(3).find(|&y| {
                if !app.settings_open {
                    app.settings_open = true;
                    frame(ctx, app, vec![]);
                }
                click(ctx, app, Pos2::new(x, y as f32), PointerButton::Primary);
                pred(app)
            })
        };
        let y = hit(&ctx, &mut app, 720.0, 60, &|a| a.pending_settings).expect("external switch");
        assert_eq!(msg(&sent), Some(ClientMessage::SettingsSet { external_access: Some(false), pawnio_enabled: None }));
        app.on_message(ServerMessage::Settings(DaemonSettings { external_access: false, pawnio_enabled: true }));
        assert!(!app.pending_settings);
        assert!(hit(&ctx, &mut app, 720.0, y + 40, &|a| a.pending_settings).is_some(), "pawnio switch");
        assert_eq!(msg(&sent), Some(ClientMessage::SettingsSet { external_access: None, pawnio_enabled: Some(false) }));
        app.on_message(ServerMessage::Settings(DaemonSettings { external_access: false, pawnio_enabled: true }));
        assert!(hit(&ctx, &mut app, 632.0, 60, &|a| a.prefs.theme == ThemeChoice::Light).is_some(), "chip Chiaro");
        shell::App::logic(&mut app, &ctx, false);
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![]);
        assert!(theme::is_light() && ctx.global_style().visuals.panel_fill == theme::LIGHT.bg);
        let esc = Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(&ctx, &mut app, vec![esc]);
        assert!(!app.settings_open, "Esc closes the modal");
    }

    #[test]
    fn table_rows_take_clicks_and_context_menu() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        SCREEN.set(vec2(980.0, 680.0));
        let mut app = App::new(std::sync::Arc::new(|| {}));
        app.prefs = Prefs::default();
        app.collapsed.clear();
        app.labels = model::Labels::default();
        let d = |id: &str| SensorDescriptor {
            id: id.into(),
            device: "Dev".into(),
            name: format!("Load {id}"),
            category: SensorCategory::Cpu,
            unit: SensorUnit::Percent,
            min_expected: 0.0,
            max_expected: 100.0,
        };
        app.set_sensors(["a", "b", "#0", "#1", "#2", "#3"].map(d).to_vec());
        frame(&ctx, &mut app, vec![]);
        let y = (56..300).step_by(4).map(|y| y as f32).find(|&y| {
            click(&ctx, &mut app, Pos2::new(150.0, y), PointerButton::Primary);
            !app.collapsed.is_empty()
        });
        let y = y.expect("clicking the group row never collapsed it");
        click(&ctx, &mut app, Pos2::new(600.0, y), PointerButton::Primary);
        assert!(app.collapsed.is_empty(), "click on a value column of the group row must toggle too");
        click(&ctx, &mut app, Pos2::new(80.0, y + GROUP_H + 0.5 * ROW_H), PointerButton::Secondary);
        assert!(egui::Popup::is_any_open(&ctx), "right-click on a sensor must open the rename menu");
        let sensor = Pos2::new(80.0, y + GROUP_H + 0.5 * ROW_H);
        let hit = (6..40).step_by(3).any(|dy| {
            click(&ctx, &mut app, sensor, PointerButton::Secondary);
            click(&ctx, &mut app, sensor + vec2(30.0, dy as f32), PointerButton::Primary);
            app.editing.is_some()
        });
        assert!(hit, "\"Rinomina…\" must start inline editing");
        let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
        frame(&ctx, &mut app, vec![key(egui::Key::A, egui::Modifiers::COMMAND)]);
        frame(&ctx, &mut app, vec![Event::Text("Disco dati".into())]);
        frame(&ctx, &mut app, vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
        frame(&ctx, &mut app, vec![]);
        assert!(app.editing.is_none());
        assert_eq!(app.labels.get("sensor:a"), Some("Disco dati"));
        assert!(app.sensors[app.index["a"]].search.contains("disco dati"));
        let series = Pos2::new(80.0, y + GROUP_H + 2.5 * ROW_H);
        click(&ctx, &mut app, series, PointerButton::Primary);
        assert_eq!(app.open_series.len(), 1, "click on a series row must expand it");
    }

    #[test]
    fn hidden_window_keeps_alert_and_tray_sensors_subscribed() {
        let mut app = App::new(std::sync::Arc::new(|| {}));
        let (tx, sent) = std::sync::mpsc::channel();
        (app.tx, app.rx, app.prefs, app.labels) =
            (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
        app.set_sensors(["a", "b", "c"].map(|i| desc(i, SensorCategory::Gpu)).to_vec());
        app.conn = Conn::Connected;
        let last = |sent: &Receiver<ClientMessage>| {
            sent.try_iter()
                .filter_map(|m| if let ClientMessage::Subscribe { sensors, .. } = m { Some(sensors) } else { None })
                .last()
        };
        app.prefs.tray_sensor = Some("".into());
        app.refresh_tray();
        app.sync_subscription(true);
        assert_eq!(last(&sent), Some(vec![]));
        app.prefs.alerts.insert("b".into(), AlertThreshold { warn: Some(90.0), crit: None });
        app.prefs.tray_sensor = Some("c".into());
        app.refresh_tray();
        app.sync_subscription(true);
        assert_eq!(last(&sent), Some(vec!["b".to_string(), "c".to_string()]));
        app.on_message(ServerMessage::Tick { ts_ms: 0, values: [("b".to_string(), 95.0)].into() });
        let st = app.tray_state();
        assert_eq!((st.balloons.len(), st.icon.is_none()), (1, true));
        assert!(st.balloons[0].0.contains("S b") && st.balloons[0].0.contains("95"));
    }

    #[test]
    fn compact_widget_toggle_restore_and_subscription() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        SCREEN.set(vec2(980.0, 680.0));
        let mut app = App::new(std::sync::Arc::new(|| {}));
        let (tx, sent) = std::sync::mpsc::channel();
        (app.tx, app.rx, app.prefs, app.labels) =
            (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
        app.set_sensors(vec![
            desc("cpu.0.temp.package", SensorCategory::Cpu),
            desc("gpu.0.temp.core", SensorCategory::Gpu),
            desc("ram.0.load", SensorCategory::Memory),
        ]);
        app.conn = Conn::Connected;
        frame(&ctx, &mut app, vec![]);
        // Bottom status bar widget button (left of gear at x=954 in 980px viewport)
        let entered = (642..676).step_by(4).any(|y| {
            click(&ctx, &mut app, Pos2::new(918.0, y as f32), PointerButton::Primary);
            app.compact
        });
        assert!(entered, "widget button must enter compact mode");
        // Compact mode subscribes only to widget sensors (default CPU + GPU temps)
        app.sync_subscription(false);
        let sub = sent
            .try_iter()
            .filter_map(|m| if let ClientMessage::Subscribe { sensors, .. } = m { Some(sensors) } else { None })
            .last();
        assert_eq!(sub, Some(vec!["cpu.0.temp.package".to_string(), "gpu.0.temp.core".to_string()]));

        // Render compact widget at its actual logical size and click the top-right restore (X) button
        let spec = app.compact_spec();
        let wframe = |ctx: &egui::Context, app: &mut App, events: Vec<Event>| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(spec.size[0] as f32, spec.size[1] as f32))),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| shell::App::ui(app, ui)).textures_delta.clear();
        };
        wframe(&ctx, &mut app, vec![]);
        let close_pos = Pos2::new(spec.size[0] as f32 - 20.0, 19.0);
        let ev = |pressed| Event::PointerButton {
            pos: close_pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        for events in [vec![Event::PointerMoved(close_pos)], vec![ev(true)], vec![ev(false)], vec![]] {
            wframe(&ctx, &mut app, events);
        }
        assert!(!app.compact, "clicking widget X must restore normal mode");
    }

    #[test]
    fn total_power_virtual_sensor_and_auto_record_subscription() {
        let mut app = App::new(std::sync::Arc::new(|| {}));
        let (tx, sent) = std::sync::mpsc::channel();
        (app.tx, app.rx, app.prefs, app.labels) =
            (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
        let mk = |id: &str, cat: SensorCategory, unit: SensorUnit| SensorDescriptor {
            id: id.into(),
            device: "Dev".into(),
            name: id.into(),
            category: cat,
            unit,
            min_expected: 0.0,
            max_expected: 300.0,
        };
        app.set_sensors(vec![
            mk("cpu.0.power.package", SensorCategory::Cpu, SensorUnit::Watt),
            mk("gpu.0.power", SensorCategory::Gpu, SensorUnit::Watt),
            mk("gpu.0.load.core", SensorCategory::Gpu, SensorUnit::Percent),
        ]);
        app.conn = Conn::Connected;
        assert_eq!(app.total_power_idx, Some(0));
        let last = |sent: &Receiver<ClientMessage>| {
            sent.try_iter()
                .filter_map(|m| if let ClientMessage::Subscribe { sensors, .. } = m { Some(sensors) } else { None })
                .last()
        };
        // Visible: virtual sensor is never sent in Subscribe, its real components are.
        app.sync_subscription(false);
        let sub = last(&sent).expect("subscribe");
        assert!(!sub.iter().any(|id| id == TOTAL_POWER_ID));
        assert!(sub.contains(&"cpu.0.power.package".to_string()) && sub.contains(&"gpu.0.power".to_string()));
        // Minimized with tray = ui.total_power and auto_record = true: subscribes to power components + gpu load, never ui.total_power.
        app.prefs.tray_sensor = Some(TOTAL_POWER_ID.into());
        app.prefs.auto_record = true;
        app.refresh_tray();
        app.sync_subscription(true);
        let sub = last(&sent).expect("subscribe hidden");
        assert!(!sub.iter().any(|id| id == TOTAL_POWER_ID));
        assert!(sub.contains(&"cpu.0.power.package".to_string()));
        assert!(sub.contains(&"gpu.0.power".to_string()));
        assert!(sub.contains(&"gpu.0.load.core".to_string()));
        // Tick updates virtual total power stats and tray state.
        app.on_message(ServerMessage::Tick {
            ts_ms: 0,
            values: [("cpu.0.power.package".to_string(), 65.0), ("gpu.0.power".to_string(), 210.0)].into(),
        });
        let tp = &app.sensors[0];
        assert_eq!(
            (tp.stats.cur, tp.stats.min(), tp.stats.max(), tp.stats.avg()),
            (Some(275.0), Some(275.0), Some(275.0), Some(275.0))
        );
        let st = app.tray_state();
        assert_eq!(st.icon.as_ref().map(|(n, _, _)| *n), Some(275));
    }

    #[test]
    fn favorites_hide_filtering_and_subscription() {
        let mut app = App::new(std::sync::Arc::new(|| {}));
        let (tx, sent) = std::sync::mpsc::channel();
        (app.tx, app.rx, app.prefs, app.labels) =
            (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
        app.set_sensors(["a", "b", "c"].map(|i| desc(i, SensorCategory::Cpu)).to_vec());
        app.conn = Conn::Connected;
        app.toggle_favorite("a");
        app.toggle_hidden("b");
        app.compute_view();
        assert_eq!(app.visible.len(), 2);
        assert!(!app.visible.iter().any(|&i| app.sensors[i].d.id == "b"));
        app.sync_subscription(false);
        let sub = sent
            .try_iter()
            .filter_map(|m| if let ClientMessage::Subscribe { sensors, .. } = m { Some(sensors) } else { None })
            .last()
            .unwrap();
        assert_eq!(sub, vec!["a".to_string(), "c".to_string()]);
        // Favorites pill shows only favorited (and non-hidden) sensors.
        app.pill = Pill::Fav;
        app.compute_view();
        assert_eq!(app.visible.len(), 1);
        assert_eq!(app.sensors[app.visible[0]].d.id, "a");
        // Show hidden makes hidden sensors reappear.
        app.pill = Pill::All;
        app.show_hidden = true;
        app.compute_view();
        assert_eq!(app.visible.len(), 3);
    }

    #[test]
    fn dual_alerts_warn_and_crit_notifications() {
        let mut app = App::new(std::sync::Arc::new(|| {}));
        (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
        app.set_sensors(vec![desc("a", SensorCategory::Cpu)]);
        app.set_alert("a", false, "70");
        app.set_alert("a", true, "90");
        assert_eq!(
            app.prefs.alerts.get("a"),
            Some(&AlertThreshold { warn: Some(70.0), crit: Some(90.0) })
        );
        let t0 = Instant::now();
        app.check_alert("a", 0, 75.0, t0);
        assert_eq!(app.balloons.len(), 1);
        assert!(!app.balloons[0].1.to_lowercase().contains("crit"));
        app.check_alert("a", 0, 95.0, t0 + Duration::from_secs(1));
        assert_eq!(app.balloons.len(), 2);
        assert!(app.balloons[1].1.to_lowercase().contains("crit"));
        // Jumping straight over both thresholds emits only the critical notification.
        app.clear_alerts("a");
        assert!(!app.prefs.alerts.contains_key("a"));
        app.set_alert("a", false, "70");
        app.set_alert("a", true, "90");
        app.balloons.clear();
        app.check_alert("a", 0, 95.0, t0 + Duration::from_secs(10));
        assert_eq!(app.balloons.len(), 1);
        assert!(app.balloons[0].1.to_lowercase().contains("crit"));
    }

    #[test]
    fn refresh_cooldown_and_interval_resubscribe() {
        let mut app = App::new(std::sync::Arc::new(|| {}));
        let (tx, sent) = std::sync::mpsc::channel();
        (app.tx, app.rx, app.prefs, app.labels) =
            (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
        app.set_sensors(vec![desc("a", SensorCategory::Cpu)]);
        app.conn = Conn::Connected;
        let t0 = Instant::now();
        assert!(app.request_refresh(t0));
        assert!(!app.request_refresh(t0 + Duration::from_secs(1)));
        assert!(app.request_refresh(t0 + Duration::from_secs(3)));
        let refreshes = sent.try_iter().filter(|m| matches!(m, ClientMessage::SensorsRefresh)).count();
        assert_eq!(refreshes, 2);

        app.sync_subscription(false);
        app.prefs.interval_ms = 500;
        app.sync_subscription(false);
        let intervals: Vec<u64> = sent
            .try_iter()
            .filter_map(|m| if let ClientMessage::Subscribe { interval_ms, .. } = m { Some(interval_ms) } else { None })
            .collect();
        assert_eq!(intervals, vec![1000, 500]);
    }

    #[test]
    fn chart_panel_add_remove_subscription_and_history_cap() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut app = App::new(std::sync::Arc::new(|| {}));
        let (tx, sent) = std::sync::mpsc::channel();
        (app.tx, app.rx, app.prefs, app.labels) =
            (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
        app.set_sensors(["a", "b", "c", "d", "e"].map(|i| desc(i, SensorCategory::Cpu)).to_vec());
        app.conn = Conn::Connected;
        for id in ["a", "b", "c", "d", "e"] {
            app.toggle_chart_sensor(id);
        }
        assert_eq!(app.chart_sensors.len(), MAX_CHART_SENSORS);
        assert!(!app.chart_sensors.iter().any(|id| id == "e"));
        // Collapse the group; charted sensors must remain subscribed!
        app.collapsed.insert(app.groups[0].key.clone());
        app.compute_view();
        assert!(app.visible.is_empty());
        app.sync_subscription(false);
        let sub = sent
            .try_iter()
            .filter_map(|m| if let ClientMessage::Subscribe { sensors, .. } = m { Some(sensors) } else { None })
            .last()
            .unwrap();
        assert_eq!(sub.len(), MAX_CHART_SENSORS);
        for k in 0..(CHART_HISTORY_LEN + 20) {
            app.on_message(ServerMessage::Tick { ts_ms: k as u64, values: [("a".to_string(), k as f64)].into() });
        }
        assert_eq!(app.chart_history["a"].len(), CHART_HISTORY_LEN);
        // Render chart panel frame without panic.
        app.prefs.alerts.insert("a".into(), AlertThreshold { warn: Some(70.0), crit: Some(90.0) });
        frame(&ctx, &mut app, vec![]);
        // Removing clears history.
        app.toggle_chart_sensor("a");
        assert!(!app.chart_history.contains_key("a"));
        assert_eq!(app.chart_sensors.len(), MAX_CHART_SENSORS - 1);
    }

    #[test]
    fn horizontal_widget_spec_and_alpha() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut app = App::new(std::sync::Arc::new(|| {}));
        // Default labels have no path: renames below never touch the real `labels.json`.
        (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
        app.prefs.widget_alpha = 179;
        app.prefs.widget_horizontal = true;
        app.set_sensors(vec![
            desc("cpu.0.temp.package", SensorCategory::Cpu),
            desc("gpu.0.temp.core", SensorCategory::Gpu),
        ]);
        app.compact = true;
        let spec2 = app.compact_spec();
        assert_eq!(spec2.alpha, 179);
        assert_eq!(spec2.size[1], WIDGET_HORIZ_H);
        assert!(spec2.size[0] >= 200.0 && spec2.size[0] < 320.0, "2x Celsius est={}", spec2.size[0]);
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(spec2.size[0] as f32, spec2.size[1] as f32))),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| shell::App::ui(&mut app, ui)).textures_delta.clear();
        assert!(app.widget_horiz_w.is_some_and(|w| (160.0..320.0).contains(&w)), "2x Celsius measured={:?}", app.widget_horiz_w);

        // 4 sensors: 1 x Celsius + 3 x Percent (like the screenshot)
        let pct = |id: &str, cat: SensorCategory| SensorDescriptor { unit: SensorUnit::Percent, ..desc(id, cat) };
        app.widget_horiz_w = None;
        app.widget_horiz_sig.clear();
        app.set_sensors(vec![
            desc("cpu.0.temp.package", SensorCategory::Cpu),
            pct("cpu.0.load.total", SensorCategory::Cpu),
            pct("gpu.0.load.core", SensorCategory::Gpu),
            pct("ram.0.load", SensorCategory::Memory),
        ]);
        app.prefs.widget_sensors = Some(vec![
            "cpu.0.temp.package".into(),
            "cpu.0.load.total".into(),
            "gpu.0.load.core".into(),
            "ram.0.load".into(),
        ]);
        assert_eq!(app.widget_indices().len(), 4);
        for (i, v) in [64.0, 23.0, 88.0, 57.0].into_iter().enumerate() {
            app.sensors[i].stats.cur = Some(v);
        }
        let measure = |app: &mut App| {
            let spec = app.compact_spec();
            assert_eq!(spec.size[1], WIDGET_HORIZ_H);
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(spec.size[0] as f32, spec.size[1] as f32))),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| shell::App::ui(app, ui)).textures_delta.clear();
            (spec.size[0], app.widget_horiz_w.unwrap_or_default())
        };
        // Default: short tags (CPU/CPU/GPU/RAM) before each value, still compact.
        assert!(app.prefs.widget_labels);
        let (est_l, meas_l) = measure(&mut app);
        assert!(est_l < 500.0, "4 sensors + labels est={est_l}");
        assert!((160.0..500.0).contains(&meas_l), "4 sensors + labels measured={meas_l}");
        assert!((est_l - meas_l).abs() < 60.0, "labels estimate {est_l} vs measured {meas_l}");
        // Without tags the widget shrinks back to the 0.6.0 width.
        app.prefs.widget_labels = false;
        app.widget_horiz_w = None;
        app.widget_horiz_sig.clear();
        let (est, meas) = measure(&mut app);
        assert!(est < 420.0, "4 sensors est={est}");
        assert!((160.0..420.0).contains(&meas) && meas < meas_l, "4 sensors measured={meas} (labels {meas_l})");
        // A short rename (<= 6 chars) replaces the derived tag; the measured width follows the content.
        app.prefs.widget_labels = true;
        app.labels.set("sensor:gpu.0.load.core", "3D").unwrap();
        let (_, meas_r) = measure(&mut app);
        assert!(meas_r <= meas_l + 4.0 && meas_r > meas, "renamed tag measured={meas_r}");
        assert_eq!(app.widget_tag(2), "3D");
        assert_eq!(app.widget_tag(1), "CPU");
        assert!(!app.compact_spec().click_through);
        app.prefs.widget_click_through = true;
        assert!(app.compact_spec().click_through);
    }

    #[test]
    fn main_geometry_and_click_through_prefs() {
        let mut app = App::new(std::sync::Arc::new(|| {}));
        app.prefs = Prefs::default();
        assert_eq!(shell::App::main_geometry(&app), (None, None));
        shell::App::on_main_geometry(&mut app, [10, 20], [1000.0, 700.0]);
        assert_eq!(shell::App::main_geometry(&app), (Some([10, 20]), Some([1000.0, 700.0])));
        assert!(app.prefs_save_at.is_some(), "geometry changes are saved debounced");
        app.prefs_save_at = None;
        shell::App::on_main_geometry(&mut app, [10, 20], [1000.0, 700.0]);
        assert!(app.prefs_save_at.is_none(), "unchanged geometry must not schedule a write");
        shell::App::on_main_geometry(&mut app, [30, 40], [f64::NAN, 5.0]);
        assert_eq!(shell::App::main_geometry(&app), (Some([30, 40]), Some([1000.0, 700.0])));
        assert!(!app.prefs.widget_click_through);
        shell::App::on_toggle_click_through(&mut app);
        assert!(app.prefs.widget_click_through);
        shell::App::on_toggle_click_through(&mut app);
        assert!(!app.prefs.widget_click_through);
    }

    #[test]
    fn toolbar_hidden_button_toggles_show_hidden() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        SCREEN.set(vec2(980.0, 680.0));
        let mut app = App::new(std::sync::Arc::new(|| {}));
        (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
        app.collapsed.clear();
        app.set_sensors(["a", "b"].map(|i| desc(i, SensorCategory::Cpu)).to_vec());
        app.prefs.widget_sensors = Some(vec!["a".into()]);
        app.toggle_hidden("b");
        app.compute_view();
        assert_eq!(app.visible.len(), 1);
        frame(&ctx, &mut app, vec![]);
        // Bottom status bar right-to-left (980px viewport): gear (~954), widget (~918), refresh (~882), hidden (~846).
        let pos = (642..676).step_by(4).find_map(|y| {
            let p = Pos2::new(846.0, y as f32);
            click(&ctx, &mut app, p, PointerButton::Primary);
            app.show_hidden.then_some(p)
        });
        let pos = pos.expect("toolbar hidden button must toggle show_hidden on");
        app.compute_view();
        assert_eq!(app.visible.len(), 2);
        click(&ctx, &mut app, pos, PointerButton::Primary);
        assert!(!app.show_hidden, "clicking hidden button again must toggle show_hidden off");
        app.compute_view();
        assert_eq!(app.visible.len(), 1);
    }

    #[test]
    fn group_and_sensor_reordering_persists_and_resets() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        SCREEN.set(vec2(980.0, 680.0));
        let mut app = App::new(std::sync::Arc::new(|| {}));
        (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
        app.collapsed.clear();
        let mk = |id: &str, dev: &str, name: &str, cat: SensorCategory| SensorDescriptor {
            id: id.into(),
            device: dev.into(),
            name: name.into(),
            category: cat,
            unit: SensorUnit::Celsius,
            min_expected: 0.0,
            max_expected: 100.0,
        };
        let list = vec![
            mk("cpu.0.temp", "CPU0", "Pkg", SensorCategory::Cpu),
            mk("cpu.0.t0", "CPU0", "Core #0", SensorCategory::Cpu),
            mk("cpu.0.t1", "CPU0", "Core #1", SensorCategory::Cpu),
            mk("cpu.0.t2", "CPU0", "Core #2", SensorCategory::Cpu),
            mk("cpu.0.t3", "CPU0", "Core #3", SensorCategory::Cpu),
            mk("cpu.0.extra", "CPU0", "Extra", SensorCategory::Cpu),
            mk("gpu.0.temp", "GPU0", "Core", SensorCategory::Gpu),
            mk("storage.0.temp", "NVMe0", "Temp", SensorCategory::Storage),
        ];
        app.set_sensors(list.clone());
        app.prefs.widget_sensors = Some(vec!["gpu.0.temp".into()]);
        assert_eq!(app.groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), vec![
            "Cpu|CPU0",
            "Gpu|GPU0",
            "Storage|NVMe0"
        ]);
        // Move GPU before CPU.
        app.move_group("Gpu|GPU0", "Cpu|CPU0");
        assert_eq!(app.groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), vec![
            "Gpu|GPU0",
            "Cpu|CPU0",
            "Storage|NVMe0"
        ]);
        // Reorder items inside CPU group (move Extra before Pkg, and Series before Extra).
        app.move_item("Cpu|CPU0", "cpu.0.extra", "cpu.0.temp");
        assert_eq!(item_order_key(&app.sensors, &app.groups[1].items[0]), "cpu.0.extra");
        let series_key = item_order_key(&app.sensors, &app.groups[1].items[2]).to_owned();
        assert!(series_key.contains("Core"));
        app.move_item("Cpu|CPU0", &series_key, "cpu.0.extra");
        assert_eq!(item_order_key(&app.sensors, &app.groups[1].items[0]), series_key);
        // Verify compute_view() reflects new group & item ordering and renders cleanly with widget badge.
        let view = app.compute_view();
        assert!(matches!(view[0], Row::Group { g: 0, .. }));
        assert_eq!(app.groups[0].key, "Gpu|GPU0");
        frame(&ctx, &mut app, vec![]);
        // Reload sensors via set_sensors(): custom group and item ordering must persist.
        app.set_sensors(list);
        assert_eq!(app.groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), vec![
            "Gpu|GPU0",
            "Cpu|CPU0",
            "Storage|NVMe0"
        ]);
        assert_eq!(item_order_key(&app.sensors, &app.groups[1].items[0]), series_key);
        // Reset item order and group order back to defaults.
        app.reset_item_order("Cpu|CPU0");
        assert_eq!(item_order_key(&app.sensors, &app.groups[1].items[0]), "cpu.0.temp");
        app.reset_group_order();
        assert_eq!(app.groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), vec![
            "Cpu|CPU0",
            "Gpu|GPU0",
            "Storage|NVMe0"
        ]);
    }

    #[test]
    fn drag_cancel_restores_original_order_and_settle_flash() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        SCREEN.set(vec2(980.0, 680.0));
        let mut app = App::new(std::sync::Arc::new(|| {}));
        (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
        app.collapsed.clear();
        let mk = |id: &str, dev: &str, name: &str, cat: SensorCategory| SensorDescriptor {
            id: id.into(),
            device: dev.into(),
            name: name.into(),
            category: cat,
            unit: SensorUnit::Celsius,
            min_expected: 0.0,
            max_expected: 100.0,
        };
        app.set_sensors(vec![
            mk("cpu.0.temp", "CPU0", "Pkg", SensorCategory::Cpu),
            mk("cpu.0.extra", "CPU0", "Extra", SensorCategory::Cpu),
            mk("gpu.0.temp", "GPU0", "Core", SensorCategory::Gpu),
            mk("storage.0.temp", "NVMe0", "Temp", SensorCategory::Storage),
        ]);
        app.on_message(ServerMessage::Tick {
            ts_ms: 0,
            values: [("cpu.0.extra".to_string(), 55.0)].into(),
        });
        let now = Instant::now();
        // Group drag: live swap then cancel restores default empty group_order.
        let gdrag = DragState {
            kind: DragKind::Group("Gpu|GPU0".into()),
            orig_group_order: Vec::new(),
            orig_item_order: None,
            moved: true,
            grab_x: 100.0,
            grab_offset_y: 12.0,
            ghost_y: 160.0,
            line_y: None,
            started_at: now,
            last_frame: now,
        };
        let p_down = |pos| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        };
        assert!(app.apply_move_group("Gpu|GPU0", "Cpu|CPU0"));
        assert_eq!(app.groups[0].key, "Gpu|GPU0");
        app.dragging = Some(gdrag);
        frame(&ctx, &mut app, vec![p_down(Pos2::new(100.0, 160.0)), Event::PointerMoved(Pos2::new(110.0, 140.0))]);
        let taken = app.dragging.take().expect("drag stays active while primary button is down");
        app.cancel_drag(taken);
        assert!(app.prefs.group_order.is_empty());
        assert_eq!(app.groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(), vec![
            "Cpu|CPU0",
            "Gpu|GPU0",
            "Storage|NVMe0"
        ]);
        // Item drag: live swap then cancel restores default item order and removes empty key.
        let idrag = DragState {
            kind: DragKind::Item { group_key: "Cpu|CPU0".into(), item_key: "cpu.0.extra".into() },
            orig_group_order: Vec::new(),
            orig_item_order: Some(("Cpu|CPU0".into(), Vec::new())),
            moved: true,
            grab_x: 100.0,
            grab_offset_y: 10.0,
            ghost_y: 140.0,
            line_y: None,
            started_at: now,
            last_frame: now,
        };
        assert!(app.apply_move_item("Cpu|CPU0", "cpu.0.extra", "cpu.0.temp"));
        assert_eq!(item_order_key(&app.sensors, &app.groups[0].items[0]), "cpu.0.extra");
        app.dragging = Some(idrag);
        frame(&ctx, &mut app, vec![Event::PointerMoved(Pos2::new(120.0, 130.0))]);
        let taken = app.dragging.take().expect("item drag stays active while primary button is down");
        app.cancel_drag(taken);
        assert!(!app.prefs.item_order.contains_key("Cpu|CPU0"));
        assert_eq!(item_order_key(&app.sensors, &app.groups[0].items[0]), "cpu.0.temp");
        // Context-menu move sets settle_flash; rendering with active glow succeeds without panic.
        app.move_group("Gpu|GPU0", "Cpu|CPU0");
        assert!(matches!(app.settle_flash, Some((DragKind::Group(_), _))));
        frame(&ctx, &mut app, vec![]);
        app.move_item("Cpu|CPU0", "cpu.0.extra", "cpu.0.temp");
        assert!(matches!(app.settle_flash, Some((DragKind::Item { .. }, _))));
        frame(&ctx, &mut app, vec![]);
        // Rich tooltip renders cleanly with show_sensor_ids false and true.
        for show_id in [false, true] {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                show_row_tooltip(ui, "GPU Core Load", Some("gpu.0.load.core"), false, show_id);
            })
            .textures_delta
            .clear();
        }
    }

    #[test]
    fn refresh_tray_fallback_chain() {
        let mut app = App::new(std::sync::Arc::new(|| {}));
        app.prefs = Prefs::default();
        let mk = |id: &str, cat: SensorCategory, unit: SensorUnit| SensorDescriptor {
            id: id.into(),
            device: "Dev".into(),
            name: id.into(),
            category: cat,
            unit,
            min_expected: 0.0,
            max_expected: 100.0,
        };
        fn tray_id(app: &App) -> Option<&str> {
            app.tray_idx.map(|i| app.sensors[i].d.id.as_str())
        }

        // 1. CPU package preferred over everything else.
        app.set_sensors(vec![
            mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
            mk("gpu.0.temp.core", SensorCategory::Gpu, SensorUnit::Celsius),
            mk("cpu.0.temp.other", SensorCategory::Cpu, SensorUnit::Celsius),
            mk("cpu.0.temp.tctl", SensorCategory::Cpu, SensorUnit::Celsius),
            mk("cpu.0.temp.package", SensorCategory::Cpu, SensorUnit::Celsius),
        ]);
        app.refresh_tray();
        assert_eq!(tray_id(&app), Some("cpu.0.temp.package"));

        // 2. Fallback to cpu.0.temp.tctl, then any Cpu+Celsius.
        app.set_sensors(vec![
            mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
            mk("gpu.0.temp.core", SensorCategory::Gpu, SensorUnit::Celsius),
            mk("cpu.0.temp.other", SensorCategory::Cpu, SensorUnit::Celsius),
            mk("cpu.0.temp.tctl", SensorCategory::Cpu, SensorUnit::Celsius),
        ]);
        app.refresh_tray();
        assert_eq!(tray_id(&app), Some("cpu.0.temp.tctl"));
        app.set_sensors(vec![
            mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
            mk("gpu.0.temp.core", SensorCategory::Gpu, SensorUnit::Celsius),
            mk("cpu.0.temp.other", SensorCategory::Cpu, SensorUnit::Celsius),
        ]);
        app.refresh_tray();
        assert_eq!(tray_id(&app), Some("cpu.0.temp.other"));

        // 3. Fallback to GPU temp (core -> gpu -> edge -> any Gpu+Celsius).
        app.set_sensors(vec![
            mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
            mk("gpu.0.temp.other", SensorCategory::Gpu, SensorUnit::Celsius),
            mk("gpu.0.temp.edge", SensorCategory::Gpu, SensorUnit::Celsius),
            mk("gpu.0.temp.gpu", SensorCategory::Gpu, SensorUnit::Celsius),
            mk("gpu.0.temp.core", SensorCategory::Gpu, SensorUnit::Celsius),
        ]);
        app.refresh_tray();
        assert_eq!(tray_id(&app), Some("gpu.0.temp.core"));
        app.set_sensors(vec![
            mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
            mk("gpu.0.temp.other", SensorCategory::Gpu, SensorUnit::Celsius),
            mk("gpu.0.temp.edge", SensorCategory::Gpu, SensorUnit::Celsius),
            mk("gpu.0.temp.gpu", SensorCategory::Gpu, SensorUnit::Celsius),
        ]);
        app.refresh_tray();
        assert_eq!(tray_id(&app), Some("gpu.0.temp.gpu"));
        app.set_sensors(vec![
            mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
            mk("gpu.0.temp.other", SensorCategory::Gpu, SensorUnit::Celsius),
            mk("gpu.0.temp.edge", SensorCategory::Gpu, SensorUnit::Celsius),
        ]);
        app.refresh_tray();
        assert_eq!(tray_id(&app), Some("gpu.0.temp.edge"));
        app.set_sensors(vec![
            mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
            mk("gpu.0.temp.other", SensorCategory::Gpu, SensorUnit::Celsius),
        ]);
        app.refresh_tray();
        assert_eq!(tray_id(&app), Some("gpu.0.temp.other"));

        // 4. Fallback to CPU load (cpu.0.load.total -> any Cpu+Percent).
        app.set_sensors(vec![
            mk("cpu.0.load.core.0", SensorCategory::Cpu, SensorUnit::Percent),
            mk("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent),
        ]);
        app.refresh_tray();
        assert_eq!(tray_id(&app), Some("cpu.0.load.total"));
        app.set_sensors(vec![mk("cpu.0.load.core.0", SensorCategory::Cpu, SensorUnit::Percent)]);
        app.refresh_tray();
        assert_eq!(tray_id(&app), Some("cpu.0.load.core.0"));

        // 5. None if none match.
        app.set_sensors(vec![mk("ram.0.load", SensorCategory::Memory, SensorUnit::Percent)]);
        app.refresh_tray();
        assert_eq!(tray_id(&app), None);
    }

    #[test]
    fn usermode_banner_dismisses_for_session_only() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        SCREEN.set(vec2(640.0, 480.0));
        let mut app = App::new(std::sync::Arc::new(|| {}));
        app.prefs = Prefs::default();
        app.kernel = Some(KernelStatus::FallbackUserMode {
            reason: "PawnIO driver not installed".into(),
            hidden_sensors: vec!["CPU Temperatures".into(), "Motherboard Fans & Voltages".into()],
        });
        assert!(!app.usermode_banner_dismissed);
        frame(&ctx, &mut app, vec![]);
        // Close button is anchored on the right edge of the banner even at minimum window width (640 px).
        let dismissed = (10..42).step_by(4).any(|y| {
            click(&ctx, &mut app, Pos2::new(614.0, y as f32), PointerButton::Primary);
            app.usermode_banner_dismissed
        });
        assert!(dismissed, "clicking banner X must dismiss it for the current session");
        // Fresh App instance shows the banner again (not persisted in Prefs).
        let fresh = App::new(std::sync::Arc::new(|| {}));
        assert!(!fresh.usermode_banner_dismissed);
    }

    #[test]
    fn changelog_init_and_modal_close_persists_version() {
        let dir = std::env::temp_dir().join(format!("hwax-ui-changelog-{}", std::process::id()));
        let path = dir.join("ui.json");
        let cur = env!("CARGO_PKG_VERSION");

        // Fresh install: does not open, saves current version.
        let mut app = App::new(std::sync::Arc::new(|| {}));
        assert!(!app.changelog_open);
        app.prefs = Prefs::default().with_path(path.clone());
        app.init_changelog(cur);
        assert!(!app.changelog_open);
        assert_eq!(app.prefs.last_seen_version.as_deref(), Some(cur));
        assert!(path.exists());

        // Upgrade from existing ui.json without last_seen_version: opens modal.
        let mut app = App::new(std::sync::Arc::new(|| {}));
        let mut prefs = Prefs::default().with_path(path.clone());
        prefs.loaded_from_disk = true;
        prefs.last_seen_version = None;
        app.prefs = prefs;
        app.init_changelog(cur);
        assert!(app.changelog_open);

        // Closing modal via Esc updates last_seen_version and closes it.
        let ctx = egui::Context::default();
        theme::install(&ctx);
        SCREEN.set(vec2(980.0, 680.0));
        frame(&ctx, &mut app, vec![]);
        frame(
            &ctx,
            &mut app,
            vec![Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert!(!app.changelog_open);
        assert_eq!(app.prefs.last_seen_version.as_deref(), Some(cur));
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains(&format!(r#""last_seen_version": "{cur}""#)));

        // Re-running init_changelog with the same version does not reopen.
        app.prefs.loaded_from_disk = true;
        app.init_changelog(cur);
        assert!(!app.changelog_open);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn localized_display_name_rename_precedence_search_and_series_key() {
        struct LangGuard(bool);
        impl Drop for LangGuard {
            fn drop(&mut self) {
                tr::set(if self.0 { Lang::En } else { Lang::It });
            }
        }
        let _guard = LangGuard(std::ptr::eq(tr(), &tr::EN));

        let mut app = App::new(std::sync::Arc::new(|| {}));
        (app.prefs, app.labels) = (Prefs::default(), model::Labels::default());
        let mk = |id: &str, dev: &str, name: &str, cat: SensorCategory| SensorDescriptor {
            id: id.into(),
            device: dev.into(),
            name: name.into(),
            category: cat,
            unit: SensorUnit::Percent,
            min_expected: 0.0,
            max_expected: 100.0,
        };
        app.set_sensors(vec![
            mk("cpu.0.load.total", "Ryzen", "CPU Total Load", SensorCategory::Cpu),
            mk("cpu.0.load.core.0", "Ryzen", "CPU Thread #0 Load", SensorCategory::Cpu),
            mk("cpu.0.load.core.1", "Ryzen", "CPU Thread #1 Load", SensorCategory::Cpu),
            mk("cpu.0.load.core.2", "Ryzen", "CPU Thread #2 Load", SensorCategory::Cpu),
            mk("cpu.0.load.core.3", "Ryzen", "CPU Thread #3 Load", SensorCategory::Cpu),
        ]);
        let total_idx = app.index["cpu.0.load.total"];
        let series_key_before = app.groups[0]
            .items
            .iter()
            .find_map(|it| match it {
                Item::Series { key, .. } => Some(key.clone()),
                _ => None,
            })
            .expect("expected CPU Thread series");
        assert_eq!(series_key_before, "Cpu|Ryzen|CPU Thread Load");

        // Switch IT -> EN -> IT
        tr::set(Lang::It);
        app.refresh_virtual_labels();
        assert_eq!(app.display_name(total_idx).as_ref(), "Carico totale CPU");
        assert!(app.sensors[total_idx].search.contains("carico totale cpu"));
        assert!(app.sensors[total_idx].search.contains("cpu total load"));
        assert_eq!(tr().series_label("CPU Thread Load"), "Carico thread CPU");

        tr::set(Lang::En);
        app.refresh_virtual_labels();
        assert_eq!(app.display_name(total_idx).as_ref(), "CPU Total Load");
        assert!(!app.sensors[total_idx].search.contains("carico totale cpu"));
        assert!(app.sensors[total_idx].search.contains("cpu total load"));
        assert_eq!(tr().series_label("CPU Thread Load"), "CPU Thread Load");

        // User rename takes precedence over automatic translation in both languages
        app.labels.set(&sensor_key("cpu.0.load.total"), "Il mio carico").unwrap();
        tr::set(Lang::It);
        app.refresh_virtual_labels();
        assert_eq!(app.display_name(total_idx).as_ref(), "Il mio carico");
        tr::set(Lang::En);
        app.refresh_virtual_labels();
        assert_eq!(app.display_name(total_idx).as_ref(), "Il mio carico");

        // Series canonical key remains unchanged across language switches
        let series_key_after = app.groups[0]
            .items
            .iter()
            .find_map(|it| match it {
                Item::Series { key, .. } => Some(key.clone()),
                _ => None,
            })
            .expect("expected CPU Thread series after lang switch");
        assert_eq!(series_key_after, series_key_before);
    }
}
