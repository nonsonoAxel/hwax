#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod model;
mod net;
mod raster;
mod record;
mod shell;
mod theme;
mod tray;
mod update;

use egui::{vec2, Align, Color32, CornerRadius, FontId, Layout, Margin, Rect, RichText, Sense, Ui};
use egui_extras::{Column, TableBuilder};
use egui_plot::{Line, Plot, PlotPoints};
use hwax_protocol::{
    ClientMessage, DaemonSettings, KernelStatus, SensorCategory, SensorDescriptor, SensorId, SensorUnit, ServerMessage,
    DEFAULT_INTERVAL_MS,
};
use model::{AlertState, Pill, Prefs, Stats, HISTORY_LEN};
use net::NetEvent;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};
use theme::{accent, pal, semibold, ThemeChoice};
use tray::{Level, TrayState};

const ROW_H: f32 = 26.0;
const GROUP_H: f32 = 32.0;
const SERIES_MIN: usize = 4;
const MAX_QUERY_CHARS: usize = 64;

struct Editing {
    key: String,
    buf: String,
    focus: bool,
}

enum LabelAction {
    Start(String, String),
    Set(String, String),
    Cancel,
}

fn device_key(group_key: &str) -> String {
    format!("device:{group_key}")
}

fn sensor_key(id: &str) -> String {
    format!("sensor:{id}")
}

const ALERT_PREFIX: &str = "alert:";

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
    search: String,
    stats: Stats,
}

enum Item {
    One(usize),
    /// Sensors whose names differ only by `#N` (e.g. per-thread load); collapsed by default.
    Series { key: String, label: String, sensors: Vec<usize> },
}

struct Group {
    key: String,
    cat: SensorCategory,
    device: String,
    items: Vec<Item>,
}

enum Row {
    Group { g: usize, n: usize, open: bool },
    Series { g: usize, it: usize, n: usize, open: bool },
    Sensor { i: usize, depth: u8 },
}

struct App {
    tx: Sender<ClientMessage>,
    rx: Receiver<NetEvent>,
    conn: Conn,
    version: Option<String>,
    kernel: Option<KernelStatus>,
    last_error: Option<String>,
    list_ok: bool,
    sensors: Vec<Sensor>,
    index: HashMap<SensorId, usize>,
    groups: Vec<Group>,
    collapsed: HashSet<String>,
    /// Width of the right-hand toolbar controls in the previous frame (pills wrap before them).
    tool_right: f32,
    open_series: HashSet<String>,
    query: String,
    pill: Pill,
    sparkline: bool,
    history: HashMap<usize, VecDeque<f64>>,
    visible: Vec<usize>,
    visible_mask: Vec<bool>,
    sent: Option<Vec<SensorId>>,
    labels: model::Labels,
    editing: Option<Editing>,
    prefs: Prefs,
    theme_dirty: bool,
    next_sys_check: Instant,
    settings_open: bool,
    /// Last value confirmed by the daemon; switches never show an optimistic value.
    daemon: Option<DaemonSettings>,
    pending_settings: bool,
    updater: Option<update::Updater>,
    rec: Option<record::Recorder>,
    last_csv: Option<PathBuf>,
    alert_state: HashMap<SensorId, AlertState>,
    balloons: Vec<(String, String)>,
    tray_idx: Option<usize>,
}

const SYS_THEME_EVERY: Duration = Duration::from_secs(3);

impl App {
    fn new(wake: shell::Waker) -> Self {
        let (tx, rx) = net::spawn(wake);
        App {
            tx,
            rx,
            conn: Conn::Connecting,
            version: None,
            kernel: None,
            last_error: None,
            list_ok: false,
            sensors: Vec::new(),
            index: HashMap::new(),
            groups: Vec::new(),
            collapsed: HashSet::new(),
            tool_right: 340.0,
            open_series: HashSet::new(),
            query: String::new(),
            pill: Pill::All,
            sparkline: false,
            history: HashMap::new(),
            visible: Vec::new(),
            visible_mask: Vec::new(),
            sent: None,
            labels: model::Labels::load(),
            editing: None,
            prefs: Prefs::load(),
            theme_dirty: true,
            next_sys_check: Instant::now(),
            settings_open: false,
            daemon: None,
            pending_settings: false,
            updater: None,
            rec: None,
            last_csv: None,
            alert_state: HashMap::new(),
            balloons: Vec::new(),
            tray_idx: None,
        }
    }

    fn display_name(&self, i: usize) -> &str {
        let s = &self.sensors[i];
        self.labels.get(&sensor_key(&s.d.id)).unwrap_or(&s.d.name)
    }

    /// Temperatures: amber from 85 % / red from 95 % of the expected maximum (as in the value column); any sensor: amber at its alert threshold.
    fn level(&self, i: usize) -> Level {
        let s = &self.sensors[i];
        let Some(v) = s.stats.cur else { return Level::Normal };
        let hot = s.d.unit == SensorUnit::Celsius;
        if hot && v >= s.d.max_expected * 0.95 {
            Level::Bad
        } else if hot && v >= s.d.max_expected * 0.85 || self.prefs.alerts.get(&s.d.id).is_some_and(|t| v >= *t) {
            Level::Warn
        } else {
            Level::Normal
        }
    }

    /// Chosen sensor, or (automatic) the CPU package/Tctl temperature, else any CPU temperature.
    fn refresh_tray(&mut self) {
        self.tray_idx = match self.prefs.tray_sensor.as_deref() {
            Some("") => None,
            Some(id) => self.index.get(id).copied(),
            None => ["cpu.0.temp.package", "cpu.0.temp.tctl"]
                .iter()
                .find_map(|id| self.index.get(*id).copied())
                .or_else(|| self.sensors.iter().position(|s| s.d.category == SensorCategory::Cpu && s.d.unit == SensorUnit::Celsius)),
        };
    }

    fn tray_state(&mut self) -> TrayState {
        let icon = self.tray_idx.filter(|_| matches!(self.conn, Conn::Connected)).and_then(|i| {
            let s = &self.sensors[i];
            let n = s.stats.cur?.round().clamp(0.0, 999.0) as u32;
            Some((n, self.level(i), format!("HWAX — {} {n} {}", self.display_name(i), model::format_parts(0.0, s.d.unit).1)))
        });
        TrayState { icon, balloons: std::mem::take(&mut self.balloons) }
    }

    fn set_alert(&mut self, id: &str, text: &str) {
        match (text.trim().is_empty(), model::parse_threshold(text)) {
            (true, _) => drop(self.prefs.alerts.remove(id)),
            (false, Some(t)) => drop(self.prefs.alerts.insert(id.to_owned(), t)),
            (false, None) => return self.last_error = Some("soglia avviso non valida".into()),
        }
        self.alert_state.remove(id);
        if let Err(e) = self.prefs.save() {
            self.last_error = Some(e);
        }
    }

    fn check_alert(&mut self, id: &SensorId, i: usize, v: f64, now: Instant) {
        let Some(&thr) = self.prefs.alerts.get(id).filter(|_| self.prefs.notify_alerts && v.is_finite()) else { return };
        if self.alert_state.entry(id.clone()).or_default().update(v, thr, now) {
            let s = &self.sensors[i];
            let (n, u) = model::format_parts(v, s.d.unit);
            let (t, _) = model::format_parts(thr, s.d.unit);
            let msg = (format!("HWAX: {} {n} {u}", self.display_name(i)), format!("{} — soglia {t} {u}", s.d.device));
            self.balloons.push(msg);
        }
    }

    fn stop_recording(&mut self) {
        let Some(r) = self.rec.take() else { return };
        self.last_csv = Some(r.path.clone());
        if let Err(e) = r.finish() {
            self.last_error = Some(format!("registrazione: {e}"));
        }
    }

    fn toggle_recording(&mut self) {
        if self.rec.is_some() {
            return self.stop_recording();
        }
        match record::Recorder::start(self.sensors.iter().map(|s| &s.d)) {
            Ok(r) => {
                self.last_csv = None;
                self.rec = Some(r);
            }
            Err(e) => self.last_error = Some(e),
        }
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
                    self.conn = Conn::Connected;
                    self.list_ok = false;
                    self.sent = None;
                }
                NetEvent::Disconnected { retry_in, error } => {
                    self.conn = Conn::Retry { at: Instant::now() + retry_in, error };
                    self.sent = None;
                    self.pending_settings = false;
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
            ServerMessage::Tick { values, .. } => {
                if let Some(r) = &mut self.rec {
                    if let Err(e) = r.row(&values) {
                        self.last_error = Some(format!("registrazione: {e}"));
                        self.stop_recording();
                    }
                }
                let now = Instant::now();
                for (id, v) in values {
                    let Some(&i) = self.index.get(&id) else { continue };
                    self.sensors[i].stats.push(v);
                    self.check_alert(&id, i, v, now);
                    if self.sparkline && self.visible_mask.get(i).copied().unwrap_or(false) {
                        model::push_history(
                            self.history.entry(i).or_insert_with(|| VecDeque::with_capacity(HISTORY_LEN)),
                            v,
                        );
                    }
                }
            }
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
        for (i, d) in list.into_iter().enumerate() {
            let key = format!("{:?}|{}", d.category, d.device);
            if self.groups.last().is_none_or(|g| g.key != key) {
                self.groups.push(Group { key, cat: d.category, device: d.device.clone(), items: Vec::new() });
            }
            if let Some(g) = self.groups.last_mut() {
                g.items.push(Item::One(i));
            }
            self.index.insert(d.id.clone(), i);
            let stats = old.remove(&d.id).unwrap_or_default();
            if let Some(h) = hist.remove(&d.id) {
                self.history.insert(i, h);
            }
            self.sensors.push(Sensor { search: String::new(), d, stats });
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
        self.visible.clear();
        self.visible_mask = vec![false; self.sensors.len()];
        self.list_ok = true;
        self.sent = None;
        self.refresh_tray();
        self.refresh_search();
        self.compute_view();
    }

    fn refresh_search(&mut self) {
        for s in &mut self.sensors {
            let dk = device_key(&format!("{:?}|{}", s.d.category, s.d.device));
            let ls: Vec<&str> = [self.labels.get(&dk), self.labels.get(&sensor_key(&s.d.id))].into_iter().flatten().collect();
            s.search = model::search_key(&s.d, &ls);
        }
    }

    fn matches(&self, i: usize, q: &str) -> bool {
        let s = &self.sensors[i];
        self.pill.matches(s.d.category) && (q.is_empty() || s.search.contains(q))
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
                            rows.push(Row::Sensor { i: *i, depth: 0 });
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
                                rows.extend(m.iter().map(|&i| Row::Sensor { i, depth: 1 }));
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

    /// Visible sensors (none when minimized) plus what background features need: every sensor while recording,
    /// else the alert sensors (if notifications are on) and the tray-icon sensor.
    fn sync_subscription(&mut self, minimized: bool) {
        if !matches!(self.conn, Conn::Connected) || !self.list_ok {
            return;
        }
        let mut want = if minimized { Vec::new() } else { self.visible.clone() };
        let mut extra: Vec<usize> = if self.rec.is_some() {
            (0..self.sensors.len()).collect()
        } else if self.prefs.notify_alerts {
            self.prefs.alerts.keys().filter_map(|k| self.index.get(k).copied()).collect()
        } else {
            Vec::new()
        };
        extra.extend(self.tray_idx);
        let mut have = vec![false; self.sensors.len()];
        want.iter().for_each(|&i| have[i] = true);
        want.extend(extra.into_iter().filter(|&i| !std::mem::replace(&mut have[i], true)));
        let same = self.sent.as_ref().is_some_and(|s| {
            s.len() == want.len() && s.iter().zip(&want).all(|(id, &i)| *id == self.sensors[i].d.id)
        });
        if same {
            return;
        }
        let sensors: Vec<SensorId> = want.iter().map(|&i| self.sensors[i].d.id.clone()).collect();
        let msg = ClientMessage::Subscribe { interval_ms: DEFAULT_INTERVAL_MS, sensors: sensors.clone() };
        if self.tx.send(msg).is_ok() {
            self.sent = Some(sensors);
        }
    }

    fn banner(&self, ui: &mut Ui) {
        let Some(KernelStatus::FallbackUserMode { reason, hidden_sensors }) = &self.kernel else { return };
        egui::Frame::new()
            .fill(pal().banner_bg)
            .inner_margin(Margin::symmetric(14, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    theme::warn_icon(ui, pal().warn);
                    ui.label(RichText::new("Modalità User-Mode attiva: PawnIO non rilevato.").font(semibold(13.0)).color(pal().banner_title))
                        .on_hover_text(reason_it(reason));
                    ui.label(RichText::new(format!("Sensori nascosti: {}.", hidden_sensors.iter().map(|s| hidden_it(s)).collect::<Vec<_>>().join(", "))).size(13.0).color(pal().banner_text))
                        .on_hover_text(reason_it(reason));
                });
            });
    }

    fn update_banner(&mut self, ui: &mut Ui) {
        let Some(u) = self.updater.as_mut().filter(|_| self.prefs.check_updates) else { return };
        let Some((version, url, can_install)) = u.latest.as_ref().map(|r| (r.version.clone(), r.url.clone(), r.asset.is_some())) else { return };
        let mut install = false;
        egui::Frame::new().fill(pal().banner_bg).inner_margin(Margin::symmetric(14, 7)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let text = |t: String| RichText::new(t).size(13.0).color(pal().banner_text);
                ui.label(text(format!("È disponibile HWAX {version}")));
                match &u.install {
                    update::Install::Busy(p) => {
                        ui.label(text(match p {
                            Some(p) if *p < 100 => format!("· download {p}%"),
                            Some(_) => "· verifica e avvio dell'installer…".into(),
                            None => "· download in corso…".into(),
                        }));
                    }
                    st => {
                        if let update::Install::Failed(e) = st {
                            ui.label(RichText::new(format!("Aggiornamento non riuscito: {e}.")).size(13.0).color(pal().bad));
                        }
                        if can_install && ui.button("Installa").on_hover_text("Scarica l'installer, ne verifica lo SHA-256 e lo avvia (richiede conferma di amministratore).").clicked() {
                            install = true;
                        }
                        if ui.button("Scarica").clicked() {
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

    fn toolbar(&mut self, ui: &mut Ui) {
        let q = self.query.trim().to_lowercase();
        let counts: Vec<usize> = Pill::ALL
            .iter()
            .map(|p| self.sensors.iter().filter(|s| p.matches(s.d.category) && (q.is_empty() || s.search.contains(&q))).count())
            .collect();
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut self.query)
                .hint_text("Cerca sensore…")
                .desired_width(220.0)
                .char_limit(MAX_QUERY_CHARS)
                .margin(Margin { left: 28, right: 8, top: 5, bottom: 5 });
            let r = ui.add(edit);
            theme::search_icon(ui, r.rect.left_center() + vec2(14.0, -1.5), if r.has_focus() { pal().text } else { pal().text_faint });
            ui.add_space(6.0);
            ui.spacing_mut().item_spacing.x = 6.0;
            let w = (ui.available_width() - self.tool_right - 8.0).max(120.0);
            ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::left_to_right(Align::Center).with_main_wrap(true), |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                for (p, n) in Pill::ALL.into_iter().zip(counts) {
                    if theme::pill(ui, p.label(), n, self.pill == p, accent(p.category())).clicked() {
                        self.pill = p;
                    }
                }
            });
            self.tool_right = ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if theme::gear_button(ui, self.settings_open).on_hover_text("Impostazioni").clicked() {
                    self.settings_open = !self.settings_open;
                }
                let rec_label = match &self.rec {
                    Some(r) => RichText::new(format!("Ferma  {}", hms(r.since.elapsed().as_secs()))).color(pal().bad),
                    None => RichText::new("Registra"),
                };
                let can_rec = self.rec.is_some() || (self.list_ok && !self.sensors.is_empty());
                if ui.add_enabled(can_rec, egui::Button::new(rec_label)).on_hover_text("Registra tutti i sensori in un file CSV (Documenti\\HWAX)").clicked() {
                    self.toggle_recording();
                }
                if let Some(p) = self.last_csv.as_ref().filter(|_| self.rec.is_none()) {
                    if ui.button("Apri cartella").on_hover_text(p.display().to_string()).clicked() {
                        update::exec("explorer.exe", Some(&format!("/select,\"{}\"", p.display())));
                    }
                }
                if ui.button("Reset").on_hover_text("Azzera minimo, massimo e media").clicked() {
                    self.sensors.iter_mut().for_each(|s| s.stats.reset());
                }
                ui.add_space(4.0);
                if theme::switch(ui, &mut self.sparkline, "Sparkline").changed() && !self.sparkline {
                    self.history = HashMap::new();
                }
                ui.min_rect().width()
            }).inner;
        });
    }

    fn send_settings(&mut self, external_access: Option<bool>, pawnio_enabled: Option<bool>) {
        if self.tx.send(ClientMessage::SettingsSet { external_access, pawnio_enabled }).is_ok() {
            self.pending_settings = true;
        }
    }

    /// Modal "Impostazioni": Esc, click outside or × closes it.
    fn settings_modal(&mut self, ctx: &egui::Context) {
        let p = theme::pal();
        let frame = egui::Frame::popup(&ctx.global_style()).inner_margin(Margin::same(16));
        let mut close = false;
        let resp = egui::Modal::new(egui::Id::unique("settings")).frame(frame).show(ctx, |ui| {
            ui.set_width(430.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Impostazioni").font(semibold(16.0)).color(p.text));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| close = theme::close_button(ui).clicked());
            });
            ui.add_space(8.0);
            let sub = |t: &str| RichText::new(t).size(12.0).color(p.text_dim);
            ui.label(RichText::new("Tema").font(semibold(13.5)).color(p.text));
            ui.horizontal(|ui| {
                for (choice, label) in ThemeChoice::ALL {
                    if theme::chip(ui, label, self.prefs.theme == choice).clicked() && self.prefs.theme != choice {
                        if let Err(e) = self.prefs.set_theme(choice) {
                            self.last_error = Some(e);
                        }
                        self.theme_dirty = true;
                    }
                }
            });
            ui.separator();
            let mut flip = (false, false, false);
            ui.horizontal(|ui| {
                flip.0 = theme::toggle(ui, self.prefs.close_to_tray, "", true).clicked();
                ui.label(RichText::new("Chiudi nell'area di notifica").font(semibold(13.5)).color(p.text));
            });
            ui.label(sub("Il pulsante di chiusura nasconde HWAX vicino all'orologio invece di uscire. Per uscire usa il menu dell'icona."));
            ui.horizontal(|ui| {
                flip.1 = theme::toggle(ui, self.prefs.check_updates, "", true).clicked();
                ui.label(RichText::new("Controlla aggiornamenti").font(semibold(13.5)).color(p.text));
            });
            ui.label(sub("Cerca nuove versioni su GitHub all'avvio e ogni 24 ore. Non scarica né installa nulla da solo."));
            ui.horizontal(|ui| {
                flip.2 = theme::toggle(ui, self.prefs.notify_alerts, "", true).clicked();
                ui.label(RichText::new("Notifiche avvisi").font(semibold(13.5)).color(p.text));
            });
            ui.label(sub("Mostra una notifica di Windows quando un sensore supera la soglia impostata (clic destro su un sensore → Avvisami sopra…)."));
            let mut pick: Option<Option<String>> = None;
            ui.horizontal(|ui| {
                ui.label(RichText::new("Valore nell'icona").font(semibold(13.5)).color(p.text));
                let cur = match self.prefs.tray_sensor.as_deref() {
                    None => "Automatico (temperatura CPU)".to_owned(),
                    Some("") => "Nessuno (logo)".to_owned(),
                    Some(id) => self.index.get(id).map_or_else(|| id.to_owned(), |&i| self.display_name(i).to_owned()),
                };
                egui::ComboBox::from_id_salt("tray_sensor").selected_text(cur).width(230.0).show_ui(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        let sel = self.prefs.tray_sensor.as_deref();
                        for (v, label) in [(None, "Automatico (temperatura CPU)"), (Some(""), "Nessuno (logo)")] {
                            if ui.selectable_label(sel == v, label).clicked() {
                                pick = Some(v.map(str::to_owned));
                            }
                        }
                        for s in &self.sensors {
                            if ui.selectable_label(sel == Some(s.d.id.as_str()), format!("{} — {}", s.d.device, s.d.name)).clicked() {
                                pick = Some(Some(s.d.id.clone()));
                            }
                        }
                    });
                });
            });
            ui.label(sub("Disegna il valore (intero, 0-999) nell'icona vicino all'orologio; colore ambra/rosso in base alla soglia."));
            if let Some(t) = pick {
                self.prefs.tray_sensor = t;
                self.refresh_tray();
                if let Err(e) = self.prefs.save() {
                    self.last_error = Some(e);
                }
            }
            if flip != (false, false, false) {
                self.prefs.close_to_tray ^= flip.0;
                self.prefs.check_updates ^= flip.1;
                self.prefs.notify_alerts ^= flip.2;
                if flip.1 {
                    self.updater.iter().for_each(|u| u.enable(self.prefs.check_updates));
                }
                if let Err(e) = self.prefs.save() {
                    self.last_error = Some(e);
                }
            }
            ui.separator();
            let live = matches!(self.conn, Conn::Connected);
            let note = if !live { Some("Daemon non connesso") } else if self.daemon.is_none() { Some("Caricamento…") } else { None };
            let can = note.is_none() && !self.pending_settings;
            let cur = self.daemon.unwrap_or_default();
            let mut set = (None, None);
            ui.horizontal(|ui| {
                if theme::toggle(ui, cur.external_access, "", can).clicked() {
                    set.0 = Some(!cur.external_access);
                }
                ui.label(RichText::new("Accesso esterno (Stream Deck e altre app)").font(semibold(13.5)).color(p.text));
            });
            ui.label(sub("Consente al plugin Stream Deck e ad altre app locali di leggere i sensori. La UI di HWAX funziona sempre."));
            if let Some(n) = note {
                ui.label(RichText::new(n).size(12.0).color(p.warn));
            }
            ui.separator();
            ui.horizontal(|ui| {
                if theme::toggle(ui, cur.pawnio_enabled, "", can).clicked() {
                    set.1 = Some(!cur.pawnio_enabled);
                }
                ui.label(RichText::new("Driver PawnIO (sensori CPU e scheda madre)").font(semibold(13.5)).color(p.text));
            });
            match &self.kernel {
                Some(KernelStatus::Active { driver }) => {
                    ui.label(RichText::new(format!("Attivo — {driver}")).size(12.0).color(p.ok));
                }
                Some(KernelStatus::FallbackUserMode { reason, .. }) => {
                    ui.label(sub(&format!("Non attivo — {}", reason_it(reason))));
                }
                None => {}
            }
            ui.label(sub("Spegnilo prima di giocare con anti-cheat come FACEIT: HWAX smette subito di usare il driver, ma Windows lo toglie dalla memoria solo al prossimo riavvio. Dopo il riavvio HWAX non lo carica più."));
            if let Some(n) = note {
                ui.label(RichText::new(n).size(12.0).color(p.warn));
            }
            if set != (None, None) {
                self.send_settings(set.0, set.1);
            }
        });
        if close || resp.should_close() {
            self.settings_open = false;
        }
    }

    fn status_bar(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let small = |t: String| RichText::new(t).size(12.0).color(pal().text_dim);
            match &self.conn {
                Conn::Connecting => {
                    theme::dot(ui, pal().text_faint);
                    ui.label(small("Connessione…".into()));
                }
                Conn::Connected => {
                    theme::dot(ui, pal().ok);
                    ui.label(small("Connesso".into())).on_hover_text(net::ws_url());
                }
                Conn::Retry { at, error } => {
                    let secs = at.saturating_duration_since(Instant::now()).as_secs_f32().ceil();
                    theme::dot(ui, pal().bad);
                    ui.label(small(format!("Daemon non raggiungibile, nuovo tentativo tra {secs:.0} s"))).on_hover_text(error);
                }
            }
            if let Some(v) = &self.version {
                ui.label(small(format!("· daemon v{v}")));
            }
            let subscribed = self.sent.as_ref().map_or(0, Vec::len);
            ui.label(small(format!("· {} sensori · {} letti", self.sensors.len(), subscribed)))
                .on_hover_text("Il daemon interroga solo i sensori visibili (gruppi aperti e filtri attivi).");
            if let Some(e) = &self.last_error {
                ui.label(RichText::new(e).size(12.0).color(pal().bad));
            }
        });
    }

    fn table(&mut self, ui: &mut Ui, view: &[Row]) {
        let spark = self.sparkline;
        let name_w = ui.available_width();
        let mut tb = TableBuilder::new(ui)
            .striped(false)
            .resizable(true)
            .sense(Sense::click())
            .cell_layout(Layout::left_to_right(Align::Center))
            .column(Column::initial((name_w - 4.0 * 108.0 - if spark { 150.0 } else { 0.0 } - 56.0).max(300.0)).at_least(160.0).clip(true))
            .columns(Column::initial(108.0).at_least(84.0), 4);
        if spark {
            tb = tb.column(Column::initial(150.0).at_least(80.0));
        }
        // Filler keeps the table full-width: resizable columns store fixed widths.
        tb = tb.column(Column::remainder().resizable(false));
        let ncols = if spark { 6 } else { 5 };
        let mut toggle_group: Option<String> = None;
        let mut toggle_series: Option<String> = None;
        let (groups, sensors, history, labels, alerts) = (&self.groups, &self.sensors, &self.history, &self.labels, &self.prefs.alerts);
        let mut editing = self.editing.take();
        let mut acts: Vec<LabelAction> = Vec::new();
        tb.header(28.0, |mut h| {
            for (k, t) in ["SENSORE", "ATTUALE", "MIN", "MAX", "MEDIA", "GRAFICO"].into_iter().take(ncols).enumerate() {
                h.col(|ui| {
                    let text = RichText::new(t).size(11.0).color(pal().text_faint);
                    if k == 0 || k == 5 {
                        ui.add_space(12.0);
                        ui.label(text);
                    } else {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(UNIT_W + 10.0);
                            ui.label(text);
                        });
                    }
                });
            }
            h.col(|_| {});
        })
        .body(|mut body| {
            let mut stripe = false;
            for row in view {
                match *row {
                    Row::Group { g, n, open } => {
                        let grp = &groups[g];
                        let color = accent(Some(grp.cat));
                        let dkey = device_key(&grp.key);
                        let label = labels.get(&dkey);
                        let is_edit = editing.as_ref().is_some_and(|e| e.key == dkey);
                        stripe = false;
                        body.row(GROUP_H, |mut r| {
                            for k in 0..=ncols {
                                let (_, resp) = r.col(|ui| {
                                    let rect = ui.max_rect().expand2(vec2(4.0, 0.0));
                                    ui.painter().rect_filled(rect, 0.0, pal().surface);
                                    if k > 0 {
                                        return;
                                    }
                                    ui.painter().rect_filled(Rect::from_min_size(rect.min + vec2(4.0, 6.0), vec2(3.0, rect.height() - 12.0)), 2.0, color);
                                    ui.add_space(12.0);
                                    collapse_icon(ui, open);
                                    ui.label(RichText::new(model::category_label(grp.cat).to_uppercase()).font(semibold(11.5)).color(color));
                                    if let Some(ed) = editing.as_mut().filter(|_| is_edit) {
                                        label_editor(ui, ed, "", &mut acts);
                                        return;
                                    }
                                    ui.label(RichText::new(label.unwrap_or(&grp.device)).font(semibold(13.5)).color(pal().text));
                                    ui.label(RichText::new(n.to_string()).size(11.5).color(pal().text_faint));
                                });
                                // Cells sense clicks via `TableBuilder::sense`; `Response::interact` here would
                                // re-register the cell with last frame's (empty on frame 1) rect and kill hit-testing.
                                if !is_edit {
                                    let mut resp = resp;
                                    if resp.clicked() {
                                        toggle_group = Some(grp.key.clone());
                                    }
                                    if k == 0 {
                                        resp = resp.on_hover_text(name_hint(&grp.device, None, label.is_some()));
                                    }
                                    resp.context_menu(|ui| label_menu(ui, &dkey, label.unwrap_or(&grp.device), &grp.device, label.is_some(), None, &mut acts));
                                }
                            }
                        });
                    }
                    Row::Series { g, it, n, open } => {
                        let Item::Series { key, label, .. } = &groups[g].items[it] else { continue };
                        stripe = !stripe;
                        body.row(ROW_H, |mut r| {
                            for k in 0..=ncols {
                                let (_, resp) = r.col(|ui| {
                                    paint_stripe(ui, stripe);
                                    if k > 0 {
                                        return;
                                    }
                                    ui.add_space(24.0);
                                    collapse_icon(ui, open);
                                    ui.label(RichText::new(label).color(pal().text_dim));
                                    ui.label(RichText::new(format!("{n} sensori")).size(11.5).color(pal().text_faint));
                                });
                                if resp.clicked() {
                                    toggle_series = Some(key.clone());
                                }
                            }
                        });
                    }
                    Row::Sensor { i, depth } => {
                        let s = &sensors[i];
                        let skey = sensor_key(&s.d.id);
                        let akey = format!("{ALERT_PREFIX}{}", s.d.id);
                        let label = labels.get(&skey);
                        let thr = alerts.get(&s.d.id).copied();
                        let is_edit = editing.as_ref().is_some_and(|e| e.key == skey || e.key == akey);
                        stripe = !stripe;
                        body.row(ROW_H, |mut r| {
                            let (_, resp) = r.col(|ui| {
                                paint_stripe(ui, stripe);
                                ui.add_space(if depth == 0 { 30.0 } else { 50.0 });
                                if let Some(ed) = editing.as_mut().filter(|_| is_edit) {
                                    let hint = if ed.key == akey { format!("Avvisami sopra (in {})", model::format_parts(0.0, s.d.unit).1) } else { String::new() };
                                    label_editor(ui, ed, &hint, &mut acts);
                                    return;
                                }
                                let color = if label.is_some() { pal().text } else { pal().text_soft };
                                ui.label(RichText::new(label.unwrap_or(&s.d.name)).color(color));
                                if let Some(t) = thr {
                                    let (n, u) = model::format_parts(t, s.d.unit);
                                    theme::dot(ui, pal().warn);
                                    ui.label(RichText::new(format!("avviso > {n} {u}")).size(11.5).color(pal().text_faint)).on_hover_text("Notifica quando il valore supera la soglia");
                                }
                            });
                            if !is_edit {
                                if resp.double_clicked() {
                                    acts.push(LabelAction::Start(skey.clone(), label.unwrap_or(&s.d.name).to_owned()));
                                }
                                let resp = resp.on_hover_text(name_hint(&s.d.name, Some(&s.d.id), label.is_some()));
                                resp.context_menu(|ui| label_menu(ui, &skey, label.unwrap_or(&s.d.name), &s.d.name, label.is_some(), Some((&akey, thr)), &mut acts));
                            }
                            r.col(|ui| {
                                paint_stripe(ui, stripe);
                                if s.d.unit == SensorUnit::Percent {
                                    if let Some(v) = s.stats.cur {
                                        level_bar(ui, (v - s.d.min_expected) / (s.d.max_expected - s.d.min_expected), accent(Some(s.d.category)));
                                    }
                                }
                                value_cell(ui, s.stats.cur, s.d.unit, true, value_color(s));
                            });
                            for v in [s.stats.min(), s.stats.max(), s.stats.avg()] {
                                r.col(|ui| {
                                    paint_stripe(ui, stripe);
                                    value_cell(ui, v, s.d.unit, false, pal().text_dim);
                                });
                            }
                            if spark {
                                r.col(|ui| {
                                    paint_stripe(ui, stripe);
                                    sparkline(ui, i, history.get(&i), accent(Some(s.d.category)));
                                });
                            }
                            r.col(|ui| paint_stripe(ui, stripe));
                        });
                    }
                }
            }
        });
        self.editing = editing;
        for a in acts {
            match a {
                LabelAction::Start(key, buf) => self.editing = Some(Editing { key, buf, focus: true }),
                LabelAction::Cancel => self.editing = None,
                LabelAction::Set(key, v) => {
                    if self.editing.as_ref().is_some_and(|e| e.key == key) {
                        self.editing = None;
                    }
                    if let Some(id) = key.strip_prefix(ALERT_PREFIX) {
                        self.set_alert(id, &v);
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
            if !self.collapsed.remove(&k) {
                self.collapsed.insert(k);
            }
        }
        if let Some(k) = toggle_series {
            if !self.open_series.remove(&k) {
                self.open_series.insert(k);
            }
        }
    }
}

const UNIT_W: f32 = 34.0;

fn name_hint(original: &str, id: Option<&str>, renamed: bool) -> String {
    let mut s = if renamed { format!("Nome originale: {original}") } else { original.to_owned() };
    match id {
        Some(id) => s.push_str(&format!("\n{id}\nDoppio clic per rinominare · clic destro per altre opzioni")),
        None => s.push_str("\nClic per comprimere · clic destro per rinominare"),
    }
    s
}

/// `alert` = (editor key, current threshold) for sensor rows; devices have none.
fn label_menu(ui: &mut Ui, key: &str, current: &str, original: &str, renamed: bool, alert: Option<(&str, Option<f64>)>, acts: &mut Vec<LabelAction>) {
    if ui.button("Rinomina…").clicked() {
        acts.push(LabelAction::Start(key.to_owned(), current.to_owned()));
        ui.close();
    }
    if renamed && ui.button(format!("Ripristina \"{original}\"")).clicked() {
        acts.push(LabelAction::Set(key.to_owned(), String::new()));
        ui.close();
    }
    let Some((akey, thr)) = alert else { return };
    if ui.button("Avvisami sopra…").clicked() {
        acts.push(LabelAction::Start(akey.to_owned(), thr.map_or_else(String::new, |t| t.to_string())));
        ui.close();
    }
    if thr.is_some() && ui.button("Rimuovi avviso").clicked() {
        acts.push(LabelAction::Set(akey.to_owned(), String::new()));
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
        acts.push(if ui.input(|i| i.key_pressed(egui::Key::Escape)) { LabelAction::Cancel } else { LabelAction::Set(ed.key.clone(), ed.buf.clone()) });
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

/// Temperatures turn amber/red as they approach the sensor's expected maximum.
fn value_color(s: &Sensor) -> Color32 {
    match (s.d.unit, s.stats.cur) {
        (SensorUnit::Celsius, Some(v)) if v >= s.d.max_expected * 0.95 => pal().bad,
        (SensorUnit::Celsius, Some(v)) if v >= s.d.max_expected * 0.85 => pal().warn,
        _ => pal().text,
    }
}

fn level_bar(ui: &Ui, frac: f64, color: Color32) {
    if !frac.is_finite() {
        return;
    }
    let cell = ui.max_rect();
    let track = Rect::from_min_max(cell.left_bottom() + vec2(10.0, -5.0), cell.right_bottom() + vec2(-10.0, -3.0));
    let fill = Rect::from_min_size(track.min, vec2(track.width() * frac.clamp(0.0, 1.0) as f32, track.height()));
    ui.painter().rect_filled(track, CornerRadius::same(1), pal().surface_hi);
    ui.painter().rect_filled(fill, CornerRadius::same(1), color.gamma_multiply(0.85));
}

fn value_cell(ui: &mut Ui, v: Option<f64>, unit: SensorUnit, strong: bool, color: Color32) {
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.add_space(6.0);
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

impl shell::App for App {
    fn logic(&mut self, ctx: &egui::Context, minimized: bool) {
        self.apply_theme(ctx);
        self.drain();
        if let Some(u) = &mut self.updater {
            u.poll();
        }
        self.sync_subscription(minimized);
    }

    fn close_to_tray(&self) -> bool {
        self.prefs.close_to_tray
    }

    fn tray(&mut self) -> TrayState {
        self.tray_state()
    }

    fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let view = self.compute_view();
        egui::Panel::top("top").frame(egui::Frame::new().fill(pal().bg)).show(ui, |ui| {
            self.banner(ui);
            self.update_banner(ui);
            egui::Frame::new().inner_margin(Margin { left: 12, right: 12, top: 10, bottom: 10 }).show(ui, |ui| self.toolbar(ui));
        });
        egui::Panel::bottom("status")
            .frame(egui::Frame::new().fill(pal().bg).inner_margin(Margin::symmetric(12, 5)))
            .show(ui, |ui| self.status_bar(ui));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(pal().bg).inner_margin(Margin::symmetric(8, 0))).show(ui, |ui| {
            if self.sensors.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.label(RichText::new(if matches!(self.conn, Conn::Connected) {
                        "In attesa della lista sensori…"
                    } else {
                        "Connessione al daemon HWAX…"
                    })
                    .color(pal().text_dim));
                });
            } else {
                self.table(ui, &view);
            }
        });
        if self.settings_open {
            self.settings_modal(&ctx);
        }
        if self.rec.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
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
    let opts = shell::Options { title: "HWAX", size: [1120.0, 680.0], min_size: [640.0, 360.0], start_hidden };
    shell::run(opts, |ctx, wake, quit| {
        theme::install(ctx);
        let mut app = App::new(wake.clone());
        app.updater = Some(update::Updater::spawn(app.prefs.check_updates, wake, quit));
        app.apply_theme(ctx);
        app
    })
}

/// Italian text for the daemon's (English, protocol-level) fallback reasons.
fn hidden_it(s: &str) -> &str {
    match s {
        "CPU Temperatures" => "temperature CPU",
        "CPU Package Power" => "potenza CPU",
        "CPU Core Clocks & Power" | "CPU Core Clocks (MSR)" => "frequenze e potenza per core",
        "Motherboard Fans & Voltages" => "ventole e tensioni della scheda madre",
        _ => s,
    }
}

fn reason_it(reason: &str) -> String {
    const MAP: &[(&str, &str)] = &[
        ("PawnIO disabled in settings (driver unloaded)", "disattivato nelle impostazioni (driver scaricato)"),
        ("PawnIO disabled in settings (driver stays loaded until Windows restarts)", "disattivato nelle impostazioni; il driver resta in memoria fino al riavvio di Windows"),
        ("PawnIO disabled in settings (driver still in use by another app)", "disattivato nelle impostazioni; il driver è ancora usato da un'altra app"),
        ("PawnIO disabled in settings", "disattivato nelle impostazioni"),
        ("PawnIO driver not installed", "driver PawnIO non installato"),
        ("PawnIO needs administrator rights", "serve il servizio HWAX (diritti di amministratore)"),
        ("PawnIO driver not running", "driver PawnIO non avviato"),
    ];
    MAP.iter().find(|(k, _)| reason.starts_with(k)).map_or_else(|| reason.to_string(), |(_, v)| (*v).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, RawInput};

    fn frame(ctx: &egui::Context, app: &mut App, events: Vec<Event>) {
        let input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(980.0, 680.0))), events, ..Default::default() };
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
        (app.tx, app.rx, app.prefs, app.labels) = (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
        app.sparkline = true;
        app.set_sensors(["a", "b", "c"].map(|i| desc(i, SensorCategory::Cpu)).to_vec());
        for v in [40.0, 50.0] {
            app.on_message(ServerMessage::Tick { ts_ms: 0, values: [("a".to_string(), v), ("b".to_string(), v)].into() });
        }
        app.sent = Some(vec![]);
        app.set_sensors(["c", "a", "d"].map(|i| desc(i, SensorCategory::Cpu)).to_vec());
        let a = &app.sensors[app.index["a"]];
        assert_eq!((a.stats.cur, a.stats.min(), a.stats.max()), (Some(50.0), Some(40.0), Some(50.0)));
        assert_eq!(app.history[&app.index["a"]].len(), 2);
        assert!(!app.index.contains_key("b") && app.history.len() == 1 && app.sent.is_none());
        assert_eq!(app.visible.len(), 3);

        // Settings modal: gear opens it, switches send SettingsSet with the daemon's value flipped.
        app.conn = Conn::Connected;
        app.daemon = Some(DaemonSettings { external_access: true, pawnio_enabled: true });
        frame(&ctx, &mut app, vec![]);
        let open = (14..36).step_by(4).any(|y| {
            click(&ctx, &mut app, Pos2::new(954.0, y as f32), PointerButton::Primary);
            app.settings_open
        });
        assert!(open, "gear must open the settings modal");
        let msg = |sent: &Receiver<ClientMessage>| sent.try_iter().find(|m| matches!(m, ClientMessage::SettingsSet { .. }));
        let hit = |ctx: &egui::Context, app: &mut App, x: f32, from: i32, pred: &dyn Fn(&App) -> bool| {
            (from..640).step_by(3).find(|&y| {
                if !app.settings_open {
                    app.settings_open = true;
                    frame(ctx, app, vec![]);
                }
                click(ctx, app, Pos2::new(x, y as f32), PointerButton::Primary);
                pred(app)
            })
        };
        let y = hit(&ctx, &mut app, 292.0, 60, &|a| a.pending_settings).expect("external switch");
        assert_eq!(msg(&sent), Some(ClientMessage::SettingsSet { external_access: Some(false), pawnio_enabled: None }));
        app.on_message(ServerMessage::Settings(DaemonSettings { external_access: false, pawnio_enabled: true }));
        assert!(!app.pending_settings);
        assert!(hit(&ctx, &mut app, 292.0, y + 60, &|a| a.pending_settings).is_some(), "pawnio switch");
        assert_eq!(msg(&sent), Some(ClientMessage::SettingsSet { external_access: None, pawnio_enabled: Some(false) }));
        app.on_message(ServerMessage::Settings(DaemonSettings { external_access: false, pawnio_enabled: true }));
        assert!(hit(&ctx, &mut app, 370.0, 60, &|a| a.prefs.theme == ThemeChoice::Light).is_some(), "chip Chiaro");
        shell::App::logic(&mut app, &ctx, false);
        frame(&ctx, &mut app, vec![]);
        frame(&ctx, &mut app, vec![]);
        assert!(theme::is_light() && ctx.global_style().visuals.panel_fill == theme::LIGHT.bg);
        let esc = Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() };
        frame(&ctx, &mut app, vec![esc]);
        assert!(!app.settings_open, "Esc closes the modal");
    }

    #[test]
    fn table_rows_take_clicks_and_context_menu() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut app = App::new(std::sync::Arc::new(|| {}));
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
        let y = (60..300).step_by(4).map(|y| y as f32).find(|&y| {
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
        (app.tx, app.rx, app.prefs, app.labels) = (tx, std::sync::mpsc::channel().1, Prefs::default(), model::Labels::default());
        app.set_sensors(["a", "b", "c"].map(|i| desc(i, SensorCategory::Gpu)).to_vec());
        app.conn = Conn::Connected;
        let last = |sent: &Receiver<ClientMessage>| {
            sent.try_iter().filter_map(|m| if let ClientMessage::Subscribe { sensors, .. } = m { Some(sensors) } else { None }).last()
        };
        app.sync_subscription(true);
        assert_eq!(last(&sent), Some(vec![]));
        app.prefs.alerts.insert("b".into(), 90.0);
        app.prefs.tray_sensor = Some("c".into());
        app.refresh_tray();
        app.sync_subscription(true);
        assert_eq!(last(&sent), Some(vec!["b".to_string(), "c".to_string()]));
        app.on_message(ServerMessage::Tick { ts_ms: 0, values: [("b".to_string(), 95.0)].into() });
        let st = app.tray_state();
        assert_eq!((st.balloons.len(), st.icon.is_none()), (1, true));
        assert!(st.balloons[0].0.contains("S b") && st.balloons[0].0.contains("95"));
    }
}
