use crate::theme::ThemeChoice;
use crate::tr::{tr, Lang};
use hwax_protocol::{SensorCategory, SensorDescriptor, SensorUnit};
use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const HISTORY_LEN: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pill {
    All,
    Cpu,
    Gpu,
    Ram,
    Storage,
    Net,
    Mb,
}

impl Pill {
    pub const ALL: [Pill; 7] = [Pill::All, Pill::Cpu, Pill::Gpu, Pill::Ram, Pill::Storage, Pill::Net, Pill::Mb];

    pub fn label(self) -> &'static str {
        match self {
            Pill::All => tr().all,
            Pill::Cpu => "CPU",
            Pill::Gpu => "GPU",
            Pill::Ram => "RAM",
            Pill::Storage => "Storage",
            Pill::Net => tr().network,
            Pill::Mb => tr().motherboard,
        }
    }

    pub fn category(self) -> Option<SensorCategory> {
        match self {
            Pill::All => None,
            Pill::Cpu => Some(SensorCategory::Cpu),
            Pill::Gpu => Some(SensorCategory::Gpu),
            Pill::Ram => Some(SensorCategory::Memory),
            Pill::Storage => Some(SensorCategory::Storage),
            Pill::Net => Some(SensorCategory::Network),
            Pill::Mb => Some(SensorCategory::Motherboard),
        }
    }

    pub fn matches(self, c: SensorCategory) -> bool {
        match self {
            Pill::All => true,
            Pill::Cpu => c == SensorCategory::Cpu,
            Pill::Gpu => c == SensorCategory::Gpu,
            Pill::Ram => c == SensorCategory::Memory,
            Pill::Storage => c == SensorCategory::Storage,
            Pill::Net => c == SensorCategory::Network,
            Pill::Mb => c == SensorCategory::Motherboard,
        }
    }
}

pub fn category_rank(c: SensorCategory) -> u8 {
    match c {
        SensorCategory::Cpu => 0,
        SensorCategory::Gpu => 1,
        SensorCategory::Memory => 2,
        SensorCategory::Storage => 3,
        SensorCategory::Network => 4,
        SensorCategory::Motherboard => 5,
        SensorCategory::Battery => 6,
    }
}

pub fn category_label(c: SensorCategory) -> &'static str {
    match c {
        SensorCategory::Cpu => "CPU",
        SensorCategory::Gpu => "GPU",
        SensorCategory::Memory => "RAM",
        SensorCategory::Storage => "Storage",
        SensorCategory::Network => tr().network,
        SensorCategory::Motherboard => tr().motherboard,
        SensorCategory::Battery => tr().battery,
    }
}

/// Lowercased haystack for live search (name, device, id, user labels).
pub fn search_key(d: &SensorDescriptor, labels: &[&str]) -> String {
    let mut s = format!("{}\n{}\n{}", d.name, d.device, d.id);
    for l in labels {
        s.push('\n');
        s.push_str(l);
    }
    s.to_lowercase()
}

pub const MAX_LABEL_CHARS: usize = 64;

/// User renames, keyed `device:<group key>` / `sensor:<id>`, stored in `%APPDATA%\HWAX\labels.json`.
#[derive(Default)]
pub struct Labels {
    map: BTreeMap<String, String>,
    path: Option<PathBuf>,
}

impl Labels {
    pub fn load() -> Self {
        let path = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("HWAX").join("labels.json"));
        let map = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<BTreeMap<String, String>>(&b).ok())
            .unwrap_or_default();
        Labels { map, path }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.map.get(key).map(String::as_str)
    }

    /// Empty (after trim) removes the label. Returns the save error, if any.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        let v: String = value.trim().chars().take(MAX_LABEL_CHARS).collect();
        if v.is_empty() {
            self.map.remove(key);
        } else {
            self.map.insert(key.to_owned(), v);
        }
        let Some(path) = &self.path else { return Ok(()) };
        let json = serde_json::to_vec_pretty(&self.map).map_err(|e| e.to_string())?;
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(path, json))
            .map_err(|e| (tr().save_labels)(&e.to_string()))
    }
}

pub const MAX_WIDGET_SENSORS: usize = 6;

/// UI preferences in `%APPDATA%\HWAX\ui.json` (`{"theme":"dark"|"light"|"system","close_to_tray":bool,"check_updates":bool,
/// "notify_alerts":bool,"auto_record":bool,"lang":"auto"|"it"|"en","tray_sensor":"<id>"|"","alerts":{"<id>":threshold},
/// "widget_sensors":["<id>"],"widget_pos":[x,y]}`); missing/invalid keys → defaults (theme dark, flags on except `auto_record` off,
/// `lang` auto, `tray_sensor` absent = automatic CPU temperature, `""` = plain logo, no alerts,
/// `widget_sensors` absent = automatic CPU + GPU temperature).
pub struct Prefs {
    pub theme: ThemeChoice,
    pub close_to_tray: bool,
    pub check_updates: bool,
    pub notify_alerts: bool,
    pub auto_record: bool,
    pub lang: Lang,
    pub tray_sensor: Option<String>,
    pub alerts: BTreeMap<String, f64>,
    pub widget_sensors: Option<Vec<String>>,
    pub widget_pos: Option<[i32; 2]>,
    path: Option<PathBuf>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            theme: ThemeChoice::default(),
            close_to_tray: true,
            check_updates: true,
            notify_alerts: true,
            auto_record: false,
            lang: Lang::default(),
            tray_sensor: None,
            alerts: BTreeMap::new(),
            widget_sensors: None,
            widget_pos: None,
            path: None,
        }
    }
}

impl Prefs {
    pub fn load() -> Self {
        let path = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("HWAX").join("ui.json"));
        let prefs = path.as_ref().and_then(|p| std::fs::read(p).ok()).map(|b| parse(&b)).unwrap_or_default();
        Prefs { path, ..prefs }
    }

    pub fn set_theme(&mut self, t: ThemeChoice) -> Result<(), String> {
        self.theme = t;
        self.save()
    }

    /// Stores the choice and applies it to the whole UI at once.
    pub fn set_lang(&mut self, l: Lang) -> Result<(), String> {
        self.lang = l;
        crate::tr::set(l);
        self.save()
    }

    /// Persists atomically (temp file + rename). Returns the save error, if any.
    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else { return Ok(()) };
        let tmp = path.with_extension("json.tmp");
        let json = serde_json::to_vec_pretty(&serde_json::json!({
            "theme": self.theme.key(), "close_to_tray": self.close_to_tray, "check_updates": self.check_updates,
            "notify_alerts": self.notify_alerts, "auto_record": self.auto_record, "lang": self.lang.key(),
            "tray_sensor": self.tray_sensor, "alerts": self.alerts,
            "widget_sensors": self.widget_sensors, "widget_pos": self.widget_pos,
        }))
        .map_err(|e| e.to_string())?;
        path.parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&tmp, json))
            .and_then(|()| std::fs::rename(&tmp, path))
            .map_err(|e| (tr().save_prefs)(&e.to_string()))
    }
}

fn parse(bytes: &[u8]) -> Prefs {
    let v = serde_json::from_slice::<serde_json::Value>(bytes).unwrap_or_default();
    let flag = |k, def| v.get(k).and_then(serde_json::Value::as_bool).unwrap_or(def);
    let theme = v.get("theme").and_then(|t| ThemeChoice::from_key(t.as_str()?)).unwrap_or_default();
    let alerts = v
        .get("alerts")
        .and_then(serde_json::Value::as_object)
        .map(|m| m.iter().filter_map(|(k, t)| Some((k.clone(), t.as_f64().filter(|t| t.is_finite())?))).collect())
        .unwrap_or_default();
    let lang = v.get("lang").and_then(|l| Lang::from_key(l.as_str()?)).unwrap_or_default();
    let tray_sensor = v.get("tray_sensor").and_then(serde_json::Value::as_str).map(str::to_owned);
    let widget_sensors = v.get("widget_sensors").and_then(serde_json::Value::as_array).map(|arr| {
        let mut out = Vec::new();
        for item in arr {
            if let Some(s) = item.as_str().filter(|s| !s.is_empty()) {
                if !out.iter().any(|x| x == s) {
                    out.push(s.to_owned());
                    if out.len() == MAX_WIDGET_SENSORS {
                        break;
                    }
                }
            }
        }
        out
    });
    let widget_pos = v.get("widget_pos").and_then(serde_json::Value::as_array).and_then(|arr| {
        if arr.len() != 2 {
            return None;
        }
        let x = i32::try_from(arr[0].as_i64()?).ok()?;
        let y = i32::try_from(arr[1].as_i64()?).ok()?;
        Some([x, y])
    });
    Prefs {
        theme,
        close_to_tray: flag("close_to_tray", true),
        check_updates: flag("check_updates", true),
        notify_alerts: flag("notify_alerts", true),
        auto_record: flag("auto_record", false),
        lang,
        tray_sensor,
        alerts,
        widget_sensors,
        widget_pos,
        path: None,
    }
}

/// Clamps `pos` so a `size` window stays inside the nearest monitor in `monitors` (`(origin, size)` in physical px).
pub fn clamp_widget_pos(pos: [i32; 2], size: [u32; 2], monitors: &[([i32; 2], [u32; 2])]) -> [i32; 2] {
    let mut best: Option<(i128, [i32; 2])> = None;
    for &([mx, my], [mw, mh]) in monitors {
        let max_x = mx.saturating_add(mw.saturating_sub(size[0]) as i32);
        let max_y = my.saturating_add(mh.saturating_sub(size[1]) as i32);
        let cx = pos[0].clamp(mx, max_x.max(mx));
        let cy = pos[1].clamp(my, max_y.max(my));
        let dx = i128::from(cx) - i128::from(pos[0]);
        let dy = i128::from(cy) - i128::from(pos[1]);
        let dist = dx * dx + dy * dy;
        if best.is_none_or(|(d, _)| dist < d) {
            best = Some((dist, [cx, cy]));
        }
    }
    best.map_or(pos, |(_, p)| p)
}

pub const ALERT_COOLDOWN: Duration = Duration::from_secs(300);

/// Per-sensor threshold latch: fires on a rising crossing, re-arms below `threshold - 3%`, at most once per `ALERT_COOLDOWN`.
#[derive(Default)]
pub struct AlertState {
    fired: bool,
    last: Option<Instant>,
}

impl AlertState {
    pub fn update(&mut self, v: f64, threshold: f64, now: Instant) -> bool {
        if v >= threshold {
            if self.fired {
                return false;
            }
            self.fired = true;
            let due = self.last.is_none_or(|t| now.duration_since(t) >= ALERT_COOLDOWN);
            if due {
                self.last = Some(now);
            }
            return due;
        }
        if v < threshold - threshold.abs() * 0.03 {
            self.fired = false;
        }
        false
    }
}

/// Threshold typed by the user (decimal comma accepted); `None` if not a finite number.
pub fn parse_threshold(s: &str) -> Option<f64> {
    s.trim().replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Icon glyph category for a sensor row (drawn as lightweight vector primitives in `theme::sensor_icon`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SensorIcon {
    Temp,
    Load,
    Clock,
    Power,
    Volt,
    Fan,
    Memory,
    Storage,
    NetDown,
    NetUp,
    DiskRead,
    DiskWrite,
    Time,
    Health,
}

/// Maps a sensor descriptor to its row icon with zero heap allocations.
pub fn sensor_icon(d: &SensorDescriptor) -> SensorIcon {
    match d.unit {
        SensorUnit::Celsius => SensorIcon::Temp,
        SensorUnit::Percent => {
            if d.id.contains(".fan.") {
                SensorIcon::Fan
            } else if d.id.contains(".power") {
                SensorIcon::Power
            } else if d.category == SensorCategory::Storage && (d.id.ends_with(".life") || d.id.ends_with(".spare")) {
                SensorIcon::Health
            } else {
                SensorIcon::Load
            }
        }
        SensorUnit::Mhz => SensorIcon::Clock,
        SensorUnit::Watt => SensorIcon::Power,
        SensorUnit::Volt => SensorIcon::Volt,
        SensorUnit::Rpm => SensorIcon::Fan,
        SensorUnit::Megabyte | SensorUnit::Gigabyte => {
            if d.category == SensorCategory::Storage {
                SensorIcon::Storage
            } else {
                SensorIcon::Memory
            }
        }
        SensorUnit::Kbps => {
            if d.id.ends_with(".tx_kbps") {
                SensorIcon::NetUp
            } else {
                SensorIcon::NetDown
            }
        }
        SensorUnit::Mbps => {
            if d.id.ends_with(".write_mbps") {
                SensorIcon::DiskWrite
            } else if d.id.ends_with(".read_mbps") {
                SensorIcon::DiskRead
            } else if d.id.ends_with(".tx_mbps") {
                SensorIcon::NetUp
            } else {
                SensorIcon::NetDown
            }
        }
        SensorUnit::Hour => SensorIcon::Time,
        SensorUnit::Count => SensorIcon::Health,
    }
}

/// Semantic status tone for a sensor value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueStatus {
    Neutral,
    Cool,
    Ok,
    Warn,
    Bad,
}

/// Classifies a sensor reading into a semantic status tone, taking an optional user alert threshold into account.
pub fn value_status(d: &SensorDescriptor, v: f64, alert: Option<f64>) -> ValueStatus {
    if !v.is_finite() {
        return ValueStatus::Neutral;
    }
    let has_max = d.max_expected.is_finite() && d.max_expected > 0.0;
    let base = match d.unit {
        SensorUnit::Celsius => {
            let (mut cool_max, mut warn_at, mut bad_at): (f64, f64, f64) = if d.category == SensorCategory::Storage {
                (40.0, 55.0, 70.0)
            } else if d.id.ends_with(".temp.hotspot")
                || d.id.ends_with(".temp.memory")
                || (d.max_expected.is_finite() && d.max_expected >= 105.0)
            {
                (50.0, 80.0, 95.0)
            } else {
                (45.0, 70.0, 85.0)
            };
            if has_max {
                bad_at = bad_at.min(d.max_expected * 0.95);
                warn_at = warn_at.min(d.max_expected * 0.85).min(bad_at);
                cool_max = cool_max.min(warn_at);
            }
            if v >= bad_at {
                ValueStatus::Bad
            } else if v >= warn_at {
                ValueStatus::Warn
            } else if v <= cool_max {
                ValueStatus::Cool
            } else {
                ValueStatus::Ok
            }
        }
        SensorUnit::Percent => {
            if d.category == SensorCategory::Storage && (d.id.ends_with(".life") || d.id.ends_with(".spare")) {
                if v < 20.0 {
                    ValueStatus::Bad
                } else if v < 50.0 {
                    ValueStatus::Warn
                } else {
                    ValueStatus::Ok
                }
            } else if v >= 90.0 {
                ValueStatus::Bad
            } else if v >= 70.0 {
                ValueStatus::Warn
            } else if v < 25.0 {
                ValueStatus::Cool
            } else {
                ValueStatus::Ok
            }
        }
        SensorUnit::Count => {
            if d.category == SensorCategory::Storage {
                if v < 0.5 {
                    ValueStatus::Ok
                } else if d.id.ends_with(".uncorrectable") || d.id.ends_with(".pending") || v >= 10.0 {
                    ValueStatus::Bad
                } else {
                    ValueStatus::Warn
                }
            } else {
                ValueStatus::Neutral
            }
        }
        SensorUnit::Megabyte | SensorUnit::Gigabyte => {
            if d.id.ends_with(".total_mb") || d.id.ends_with(".total_gb") || d.category == SensorCategory::Storage {
                ValueStatus::Neutral
            } else if has_max {
                let frac = v / d.max_expected;
                if d.id.ends_with(".available_gb") || d.id.ends_with(".available_mb") {
                    if frac <= 0.10 {
                        ValueStatus::Bad
                    } else if frac <= 0.25 {
                        ValueStatus::Warn
                    } else {
                        ValueStatus::Ok
                    }
                } else if frac >= 0.90 {
                    ValueStatus::Bad
                } else if frac >= 0.70 {
                    ValueStatus::Warn
                } else if frac < 0.25 {
                    ValueStatus::Cool
                } else {
                    ValueStatus::Ok
                }
            } else {
                ValueStatus::Neutral
            }
        }
        SensorUnit::Watt => {
            if has_max {
                let frac = v / d.max_expected;
                if frac >= 0.92 {
                    ValueStatus::Bad
                } else if frac >= 0.75 {
                    ValueStatus::Warn
                } else if frac < 0.25 {
                    ValueStatus::Cool
                } else {
                    ValueStatus::Ok
                }
            } else {
                ValueStatus::Neutral
            }
        }
        SensorUnit::Rpm => {
            if v <= 0.0 {
                ValueStatus::Cool
            } else if has_max {
                let frac = v / d.max_expected;
                if frac >= 0.90 {
                    ValueStatus::Bad
                } else if frac >= 0.70 {
                    ValueStatus::Warn
                } else {
                    ValueStatus::Ok
                }
            } else {
                ValueStatus::Neutral
            }
        }
        SensorUnit::Mhz | SensorUnit::Volt | SensorUnit::Kbps | SensorUnit::Mbps | SensorUnit::Hour => {
            ValueStatus::Neutral
        }
    };
    if alert.is_some_and(|t| t.is_finite() && v >= t) && base != ValueStatus::Bad {
        ValueStatus::Warn
    } else {
        base
    }
}

/// Number and unit separately, so the unit can be drawn dimmer.
pub fn format_parts(v: f64, unit: SensorUnit) -> (String, &'static str) {
    match unit {
        SensorUnit::Percent => (format!("{v:.1}"), "%"),
        SensorUnit::Celsius => (format!("{v:.1}"), "°C"),
        SensorUnit::Mhz => (format!("{v:.0}"), "MHz"),
        SensorUnit::Watt => (format!("{v:.1}"), "W"),
        SensorUnit::Volt => (format!("{v:.3}"), "V"),
        SensorUnit::Rpm => (format!("{v:.0}"), "RPM"),
        SensorUnit::Megabyte => (format!("{v:.0}"), "MB"),
        SensorUnit::Gigabyte => (format!("{v:.2}"), "GB"),
        SensorUnit::Kbps => (format!("{v:.1}"), "KB/s"),
        SensorUnit::Mbps => (format!("{v:.2}"), "MB/s"),
        SensorUnit::Hour => (format!("{v:.0}"), "h"),
        SensorUnit::Count => (format!("{v:.0}"), ""),
    }
}

/// `"CPU Thread #12 Load"` → `"CPU Thread Load"`: names that differ only by `#N` form one sub-group.
pub fn series_template(name: &str) -> Option<String> {
    let at = name.find('#')?;
    let digits = name[at + 1..].bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0).then(|| format!("{}{}", name[..at].trim_end(), &name[at + 1 + digits..]))
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Stats {
    pub cur: Option<f64>,
    min: f64,
    max: f64,
    sum: f64,
    n: u64,
}

impl Stats {
    pub fn push(&mut self, v: f64) {
        if !v.is_finite() {
            return;
        }
        self.cur = Some(v);
        if self.n == 0 {
            self.min = v;
            self.max = v;
        } else {
            self.min = self.min.min(v);
            self.max = self.max.max(v);
        }
        self.sum += v;
        self.n += 1;
    }

    pub fn reset(&mut self) {
        *self = Stats { cur: self.cur, ..Stats::default() };
    }

    pub fn min(&self) -> Option<f64> {
        (self.n > 0).then_some(self.min)
    }

    pub fn max(&self) -> Option<f64> {
        (self.n > 0).then_some(self.max)
    }

    pub fn avg(&self) -> Option<f64> {
        (self.n > 0).then(|| self.sum / self.n as f64)
    }
}

/// Fixed-size ring: never grows past `HISTORY_LEN`.
pub fn push_history(buf: &mut VecDeque<f64>, v: f64) {
    if !v.is_finite() {
        return;
    }
    if buf.len() == HISTORY_LEN {
        buf.pop_front();
    }
    buf.push_back(v);
}

/// Virtual sensor id for estimated total power (never sent to the daemon).
pub const TOTAL_POWER_ID: &str = "ui.total_power";

pub fn is_virtual_sensor(id: &str) -> bool {
    id.starts_with("ui.")
}

/// True for CPU package power (`cpu.0.power.package`) and GPU board power (`gpu.{i}.power`) in Watts.
pub fn is_total_power_component(id: &str, unit: SensorUnit) -> bool {
    if unit != SensorUnit::Watt {
        return false;
    }
    if id == "cpu.0.power.package" {
        return true;
    }
    id.strip_prefix("gpu.")
        .and_then(|s| s.strip_suffix(".power"))
        .is_some_and(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit()))
}

/// Sums finite component power readings; `None` if no component has a finite reading yet.
pub fn compute_total_power(values: impl IntoIterator<Item = Option<f64>>) -> Option<f64> {
    let (mut sum, mut any) = (0.0, false);
    for v in values.into_iter().flatten() {
        if v.is_finite() {
            sum += v;
            any = true;
        }
    }
    any.then_some(sum)
}

/// True for GPU core load sensors (`gpu.{i}.load.core`).
pub fn is_gpu_core_load(id: &str) -> bool {
    id.strip_prefix("gpu.")
        .and_then(|s| s.strip_suffix(".load.core"))
        .is_some_and(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_digit()))
}

pub const AUTO_REC_START_PCT: f64 = 70.0;
pub const AUTO_REC_STOP_PCT: f64 = 30.0;
pub const AUTO_REC_START_DUR: Duration = Duration::from_secs(60);
pub const AUTO_REC_STOP_DUR: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoRecordAction {
    None,
    Start,
    Stop,
}

/// Hysteresis state machine for automatic gaming-session CSV recording:
/// starts when max GPU core load stays >= 70% for 60 s, stops when it stays < 30% for 120 s.
#[derive(Debug, Default)]
pub struct AutoRecord {
    active: bool,
    high_since: Option<Instant>,
    low_since: Option<Instant>,
}

impl AutoRecord {
    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn update(&mut self, max_gpu_load: Option<f64>, now: Instant) -> AutoRecordAction {
        let Some(load) = max_gpu_load.filter(|v| v.is_finite()) else { return AutoRecordAction::None };
        if !self.active {
            self.low_since = None;
            if load >= AUTO_REC_START_PCT {
                let since = *self.high_since.get_or_insert(now);
                if now.duration_since(since) >= AUTO_REC_START_DUR {
                    self.active = true;
                    self.high_since = None;
                    return AutoRecordAction::Start;
                }
            } else {
                self.high_since = None;
            }
        } else {
            self.high_since = None;
            if load < AUTO_REC_STOP_PCT {
                let since = *self.low_since.get_or_insert(now);
                if now.duration_since(since) >= AUTO_REC_STOP_DUR {
                    self.active = false;
                    self.low_since = None;
                    return AutoRecordAction::Stop;
                }
            } else {
                self.low_since = None;
            }
        }
        AutoRecordAction::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_ring_and_pills() {
        let mut s = Stats::default();
        assert_eq!((s.min(), s.max(), s.avg()), (None, None, None));
        for v in [10.0, 30.0, f64::NAN, 20.0] {
            s.push(v);
        }
        assert_eq!((s.cur, s.min(), s.max(), s.avg()), (Some(20.0), Some(10.0), Some(30.0), Some(20.0)));
        s.reset();
        assert_eq!((s.cur, s.min(), s.avg()), (Some(20.0), None, None));
        s.push(5.0);
        assert_eq!((s.min(), s.max()), (Some(5.0), Some(5.0)));

        let mut h = VecDeque::with_capacity(HISTORY_LEN);
        for i in 0..150 {
            push_history(&mut h, i as f64);
        }
        assert_eq!(h.len(), HISTORY_LEN);
        assert_eq!((h.front(), h.back()), (Some(&90.0), Some(&149.0)));

        assert!(Pill::Ram.matches(SensorCategory::Memory));
        assert!(Pill::Net.matches(SensorCategory::Network));
        assert!(!Pill::Cpu.matches(SensorCategory::Gpu));
        assert!(Pill::ALL.iter().filter(|p| p.matches(SensorCategory::Motherboard)).eq([&Pill::All, &Pill::Mb]));
        assert_eq!(format_parts(1.5, SensorUnit::Mbps), ("1.50".into(), "MB/s"));
        assert_eq!(series_template("CPU Thread #12 Load").as_deref(), Some("CPU Thread Load"));
        assert_eq!(series_template("GPU Fan #0").as_deref(), Some("GPU Fan"));
        assert_eq!(series_template("CPU Total Load"), None);
    }

    #[test]
    fn prefs_roundtrip_and_tolerance() {
        let dir = std::env::temp_dir().join(format!("hwax-prefs-{}", std::process::id()));
        let mut p = Prefs { path: Some(dir.join("ui.json")), ..Prefs::default() };
        p.set_theme(ThemeChoice::System).unwrap();
        assert_eq!(parse(&std::fs::read(dir.join("ui.json")).unwrap()).theme, ThemeChoice::System);
        assert!(!dir.join("ui.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
        for bad in [&b""[..], b"{", b"[]", br#"{"theme":"neon"}"#, br#"{"theme":3,"auto_record":"yes"}"#] {
            let d = parse(bad);
            assert_eq!(
                (d.theme, d.close_to_tray, d.check_updates, d.auto_record),
                (ThemeChoice::Dark, true, true, false)
            );
        }
        let l = parse(br#"{"theme":"light","close_to_tray":false,"notify_alerts":false,"auto_record":true,"tray_sensor":"","alerts":{"a":90,"b":"x"}}"#);
        assert_eq!(
            (l.theme, l.close_to_tray, l.check_updates, l.notify_alerts, l.auto_record),
            (ThemeChoice::Light, false, true, false, true)
        );
        assert_eq!((l.tray_sensor.as_deref(), l.alerts.len(), l.alerts.get("a")), (Some(""), 1, Some(&90.0)));
        assert!(parse(b"{}").tray_sensor.is_none());
    }

    #[test]
    fn alert_hysteresis_and_cooldown() {
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut a = AlertState::default();
        let r: Vec<bool> =
            [(80.0, 0), (95.0, 1), (96.0, 2), (91.0, 3), (95.0, 4), (80.0, 5), (95.0, 6), (80.0, 400), (95.0, 401)]
                .iter()
                .map(|&(v, s)| a.update(v, 90.0, at(s)))
                .collect();
        assert_eq!(r, [false, true, false, false, false, false, false, false, true]);
        assert_eq!(parse_threshold(" 87,5 "), Some(87.5));
        assert_eq!((parse_threshold("x"), parse_threshold("inf")), (None, None));
    }

    #[test]
    fn total_power_components_and_sum() {
        assert!(is_virtual_sensor(TOTAL_POWER_ID));
        assert!(!is_virtual_sensor("cpu.0.power.package"));
        assert!(is_total_power_component("cpu.0.power.package", SensorUnit::Watt));
        assert!(is_total_power_component("gpu.0.power", SensorUnit::Watt));
        assert!(is_total_power_component("gpu.12.power", SensorUnit::Watt));
        assert!(!is_total_power_component("cpu.0.power.package", SensorUnit::Celsius));
        assert!(!is_total_power_component("gpu.0.power.limit", SensorUnit::Watt));
        assert!(!is_total_power_component("gpu.x.power", SensorUnit::Watt));
        assert_eq!(compute_total_power([None, Some(f64::NAN), Some(f64::INFINITY)]), None);
        assert_eq!(compute_total_power([Some(65.5), Some(210.25), None]), Some(275.75));
        assert_eq!(compute_total_power([Some(42.0), Some(f64::NAN)]), Some(42.0));
    }

    #[test]
    fn auto_record_hysteresis() {
        assert!(is_gpu_core_load("gpu.0.load.core") && is_gpu_core_load("gpu.1.load.core"));
        assert!(!is_gpu_core_load("gpu.0.load.memory") && !is_gpu_core_load("gpu.x.load.core"));
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        let mut ar = AutoRecord::default();
        // High for 59 s then dips below 70%: must not start.
        assert_eq!(ar.update(Some(75.0), at(0)), AutoRecordAction::None);
        assert_eq!(ar.update(Some(80.0), at(59)), AutoRecordAction::None);
        assert_eq!(ar.update(Some(69.9), at(60)), AutoRecordAction::None);
        assert!(!ar.is_active());
        // High for 60 s continuously -> Start.
        assert_eq!(ar.update(Some(70.0), at(61)), AutoRecordAction::None);
        assert_eq!(ar.update(Some(f64::NAN), at(90)), AutoRecordAction::None);
        assert_eq!(ar.update(Some(90.0), at(120)), AutoRecordAction::None);
        assert_eq!(ar.update(Some(90.0), at(121)), AutoRecordAction::Start);
        assert!(ar.is_active());
        // Deadband [30, 70) and short dips < 30% must not stop.
        assert_eq!(ar.update(Some(45.0), at(200)), AutoRecordAction::None);
        assert_eq!(ar.update(Some(20.0), at(201)), AutoRecordAction::None);
        assert_eq!(ar.update(Some(25.0), at(320)), AutoRecordAction::None);
        assert_eq!(ar.update(Some(30.0), at(321)), AutoRecordAction::None);
        // Below 30% for 120 s continuously -> Stop.
        assert_eq!(ar.update(Some(10.0), at(322)), AutoRecordAction::None);
        assert_eq!(ar.update(Some(10.0), at(441)), AutoRecordAction::None);
        assert_eq!(ar.update(Some(10.0), at(442)), AutoRecordAction::Stop);
        assert!(!ar.is_active());
    }

    #[test]
    fn widget_prefs_roundtrip_and_clamp() {
        let dir = std::env::temp_dir().join(format!("hwax-widget-prefs-{}", std::process::id()));
        let p = Prefs {
            path: Some(dir.join("ui.json")),
            widget_sensors: Some(vec!["a".into(), "b".into()]),
            widget_pos: Some([-120, 40]),
            ..Prefs::default()
        };
        p.save().unwrap();
        let loaded = parse(&std::fs::read(dir.join("ui.json")).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(loaded.widget_sensors, Some(vec!["a".to_string(), "b".to_string()]));
        assert_eq!(loaded.widget_pos, Some([-120, 40]));

        let capped =
            parse(br#"{"widget_sensors":["s1","s1","",2,"s2","s3","s4","s5","s6","s7"],"widget_pos":[10,20,30]}"#);
        assert_eq!(capped.widget_sensors.as_ref().map(Vec::len), Some(MAX_WIDGET_SENSORS));
        assert_eq!(capped.widget_pos, None);
        let bad = parse(br#"{"widget_sensors":"x","widget_pos":"y"}"#);
        assert_eq!((bad.widget_sensors, bad.widget_pos), (None, None));

        let mons = [([0, 0], [1920, 1080]), ([1920, 0], [1920, 1080])];
        assert_eq!(clamp_widget_pos([2000, 100], [240, 100], &mons), [2000, 100]);
        assert_eq!(clamp_widget_pos([5000, -50], [240, 100], &mons), [3600, 0]);
        assert_eq!(clamp_widget_pos([-300, 1200], [240, 100], &mons), [0, 980]);
        assert_eq!(clamp_widget_pos([i32::MIN, i32::MIN], [240, 100], &mons), [0, 0]);
    }

    fn mk_desc(id: &str, category: SensorCategory, unit: SensorUnit, max_expected: f64) -> SensorDescriptor {
        SensorDescriptor {
            id: id.into(),
            device: "Dev".into(),
            name: id.into(),
            category,
            unit,
            min_expected: 0.0,
            max_expected,
        }
    }

    #[test]
    fn sensor_icon_mapping() {
        let cases = [
            ("cpu.0.temp.package", SensorCategory::Cpu, SensorUnit::Celsius, SensorIcon::Temp),
            ("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent, SensorIcon::Load),
            ("gpu.0.fan.0", SensorCategory::Gpu, SensorUnit::Percent, SensorIcon::Fan),
            ("gpu.0.power.pct", SensorCategory::Gpu, SensorUnit::Percent, SensorIcon::Power),
            ("storage.0.life", SensorCategory::Storage, SensorUnit::Percent, SensorIcon::Health),
            ("storage.0.spare", SensorCategory::Storage, SensorUnit::Percent, SensorIcon::Health),
            ("storage.0.busy", SensorCategory::Storage, SensorUnit::Percent, SensorIcon::Load),
            ("cpu.0.clock.core", SensorCategory::Cpu, SensorUnit::Mhz, SensorIcon::Clock),
            ("cpu.0.power.package", SensorCategory::Cpu, SensorUnit::Watt, SensorIcon::Power),
            ("cpu.0.volt.core", SensorCategory::Cpu, SensorUnit::Volt, SensorIcon::Volt),
            ("mb.0.fan.0", SensorCategory::Motherboard, SensorUnit::Rpm, SensorIcon::Fan),
            ("gpu.0.vram.used_mb", SensorCategory::Gpu, SensorUnit::Megabyte, SensorIcon::Memory),
            ("ram.0.used_gb", SensorCategory::Memory, SensorUnit::Gigabyte, SensorIcon::Memory),
            ("storage.0.written_gb", SensorCategory::Storage, SensorUnit::Gigabyte, SensorIcon::Storage),
            ("net.0.rx_kbps", SensorCategory::Network, SensorUnit::Kbps, SensorIcon::NetDown),
            ("net.0.tx_kbps", SensorCategory::Network, SensorUnit::Kbps, SensorIcon::NetUp),
            ("net.0.rx_mbps", SensorCategory::Network, SensorUnit::Mbps, SensorIcon::NetDown),
            ("net.0.tx_mbps", SensorCategory::Network, SensorUnit::Mbps, SensorIcon::NetUp),
            ("storage.0.read_mbps", SensorCategory::Storage, SensorUnit::Mbps, SensorIcon::DiskRead),
            ("storage.0.write_mbps", SensorCategory::Storage, SensorUnit::Mbps, SensorIcon::DiskWrite),
            ("storage.0.power_on_hours", SensorCategory::Storage, SensorUnit::Hour, SensorIcon::Time),
            ("storage.0.smart.realloc", SensorCategory::Storage, SensorUnit::Count, SensorIcon::Health),
        ];
        for (id, cat, unit, expected) in cases {
            assert_eq!(sensor_icon(&mk_desc(id, cat, unit, 100.0)), expected, "id={id}");
        }
    }

    #[test]
    fn value_status_classification() {
        // CPU / GPU core temps.
        let cpu_t = mk_desc("cpu.0.temp.package", SensorCategory::Cpu, SensorUnit::Celsius, 100.0);
        assert_eq!(value_status(&cpu_t, 40.0, None), ValueStatus::Cool);
        assert_eq!(value_status(&cpu_t, 45.0, None), ValueStatus::Cool);
        assert_eq!(value_status(&cpu_t, 55.0, None), ValueStatus::Ok);
        assert_eq!(value_status(&cpu_t, 70.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&cpu_t, 85.0, None), ValueStatus::Bad);

        // Storage temps.
        let st_t = mk_desc("storage.0.temp", SensorCategory::Storage, SensorUnit::Celsius, 100.0);
        assert_eq!(value_status(&st_t, 40.0, None), ValueStatus::Cool);
        assert_eq!(value_status(&st_t, 41.0, None), ValueStatus::Ok);
        assert_eq!(value_status(&st_t, 58.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&st_t, 70.0, None), ValueStatus::Bad);

        // GPU hotspot / memory temps and high max_expected >= 105.0.
        for d in [
            mk_desc("gpu.0.temp.hotspot", SensorCategory::Gpu, SensorUnit::Celsius, 100.0),
            mk_desc("gpu.0.temp.memory", SensorCategory::Gpu, SensorUnit::Celsius, 100.0),
            mk_desc("gpu.0.temp.core", SensorCategory::Gpu, SensorUnit::Celsius, 110.0),
        ] {
            assert_eq!(value_status(&d, 45.0, None), ValueStatus::Cool);
            assert_eq!(value_status(&d, 75.0, None), ValueStatus::Ok);
            assert_eq!(value_status(&d, 85.0, None), ValueStatus::Warn);
            assert_eq!(value_status(&d, 95.0, None), ValueStatus::Bad);
        }

        // Low max_expected scales thresholds down.
        let low_t = mk_desc("mb.0.temp.0", SensorCategory::Motherboard, SensorUnit::Celsius, 60.0);
        assert_eq!(value_status(&low_t, 45.0, None), ValueStatus::Cool);
        assert_eq!(value_status(&low_t, 48.0, None), ValueStatus::Ok);
        assert_eq!(value_status(&low_t, 51.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&low_t, 57.0, None), ValueStatus::Bad);

        // Inverted NVMe life / spare.
        for id in ["storage.0.life", "storage.0.spare"] {
            let d = mk_desc(id, SensorCategory::Storage, SensorUnit::Percent, 100.0);
            assert_eq!(value_status(&d, 19.9, None), ValueStatus::Bad);
            assert_eq!(value_status(&d, 20.0, None), ValueStatus::Warn);
            assert_eq!(value_status(&d, 49.9, None), ValueStatus::Warn);
            assert_eq!(value_status(&d, 50.0, None), ValueStatus::Ok);
            assert_eq!(value_status(&d, 100.0, None), ValueStatus::Ok);
        }

        // Normal Percent.
        let load = mk_desc("cpu.0.load.total", SensorCategory::Cpu, SensorUnit::Percent, 100.0);
        assert_eq!(value_status(&load, 10.0, None), ValueStatus::Cool);
        assert_eq!(value_status(&load, 25.0, None), ValueStatus::Ok);
        assert_eq!(value_status(&load, 70.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&load, 90.0, None), ValueStatus::Bad);

        // SMART Count vs non-storage Count.
        let realloc = mk_desc("storage.0.smart.realloc", SensorCategory::Storage, SensorUnit::Count, 0.0);
        let pending = mk_desc("storage.0.smart.pending", SensorCategory::Storage, SensorUnit::Count, 0.0);
        let uncorr = mk_desc("storage.0.smart.uncorrectable", SensorCategory::Storage, SensorUnit::Count, 0.0);
        let other_cnt = mk_desc("cpu.0.count", SensorCategory::Cpu, SensorUnit::Count, 0.0);
        assert_eq!(value_status(&realloc, 0.0, None), ValueStatus::Ok);
        assert_eq!(value_status(&realloc, 1.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&realloc, 9.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&realloc, 10.0, None), ValueStatus::Bad);
        assert_eq!(value_status(&pending, 0.0, None), ValueStatus::Ok);
        assert_eq!(value_status(&pending, 1.0, None), ValueStatus::Bad);
        assert_eq!(value_status(&uncorr, 0.0, None), ValueStatus::Ok);
        assert_eq!(value_status(&uncorr, 1.0, None), ValueStatus::Bad);
        assert_eq!(value_status(&other_cnt, 5.0, None), ValueStatus::Neutral);

        // Static totals and storage written_gb -> Neutral.
        assert_eq!(
            value_status(&mk_desc("gpu.0.vram.total_mb", SensorCategory::Gpu, SensorUnit::Megabyte, 8192.0), 8192.0, None),
            ValueStatus::Neutral
        );
        assert_eq!(
            value_status(&mk_desc("ram.0.total_gb", SensorCategory::Memory, SensorUnit::Gigabyte, 32.0), 32.0, None),
            ValueStatus::Neutral
        );
        assert_eq!(
            value_status(&mk_desc("storage.0.written_gb", SensorCategory::Storage, SensorUnit::Gigabyte, 1000.0), 500.0, None),
            ValueStatus::Neutral
        );

        // Inverted available_gb vs used_gb / vram.used_mb.
        let avail = mk_desc("ram.0.available_gb", SensorCategory::Memory, SensorUnit::Gigabyte, 32.0);
        assert_eq!(value_status(&avail, 3.2, None), ValueStatus::Bad);
        assert_eq!(value_status(&avail, 8.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&avail, 16.0, None), ValueStatus::Ok);

        let used = mk_desc("ram.0.used_gb", SensorCategory::Memory, SensorUnit::Gigabyte, 32.0);
        assert_eq!(value_status(&used, 4.0, None), ValueStatus::Cool);
        assert_eq!(value_status(&used, 16.0, None), ValueStatus::Ok);
        assert_eq!(value_status(&used, 22.4, None), ValueStatus::Warn);
        assert_eq!(value_status(&used, 28.8, None), ValueStatus::Bad);

        let vram = mk_desc("gpu.0.vram.used_mb", SensorCategory::Gpu, SensorUnit::Megabyte, 10000.0);
        assert_eq!(value_status(&vram, 1000.0, None), ValueStatus::Cool);
        assert_eq!(value_status(&vram, 5000.0, None), ValueStatus::Ok);
        assert_eq!(value_status(&vram, 7000.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&vram, 9000.0, None), ValueStatus::Bad);

        // Watt & RPM.
        let watt = mk_desc("gpu.0.power", SensorCategory::Gpu, SensorUnit::Watt, 200.0);
        assert_eq!(value_status(&watt, 20.0, None), ValueStatus::Cool);
        assert_eq!(value_status(&watt, 100.0, None), ValueStatus::Ok);
        assert_eq!(value_status(&watt, 150.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&watt, 184.0, None), ValueStatus::Bad);

        let rpm = mk_desc("mb.0.fan.0", SensorCategory::Motherboard, SensorUnit::Rpm, 2000.0);
        assert_eq!(value_status(&rpm, 0.0, None), ValueStatus::Cool);
        assert_eq!(value_status(&rpm, 1000.0, None), ValueStatus::Ok);
        assert_eq!(value_status(&rpm, 1400.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&rpm, 1800.0, None), ValueStatus::Bad);

        // Neutral units.
        for unit in [SensorUnit::Mhz, SensorUnit::Volt, SensorUnit::Kbps, SensorUnit::Mbps, SensorUnit::Hour] {
            assert_eq!(value_status(&mk_desc("x", SensorCategory::Cpu, unit, 100.0), 50.0, None), ValueStatus::Neutral);
        }

        // User alert promotion and non-finite alert ignored.
        assert_eq!(value_status(&cpu_t, 40.0, Some(35.0)), ValueStatus::Warn);
        assert_eq!(value_status(&cpu_t, 55.0, Some(50.0)), ValueStatus::Warn);
        assert_eq!(value_status(&cpu_t, 90.0, Some(50.0)), ValueStatus::Bad);
        assert_eq!(value_status(&cpu_t, 40.0, Some(f64::NAN)), ValueStatus::Cool);
        assert_eq!(value_status(&cpu_t, 40.0, Some(f64::NEG_INFINITY)), ValueStatus::Cool);

        // NaN/Inf values and zero/negative/non-finite max_expected.
        assert_eq!(value_status(&cpu_t, f64::NAN, Some(10.0)), ValueStatus::Neutral);
        assert_eq!(value_status(&cpu_t, f64::INFINITY, None), ValueStatus::Neutral);
        for bad_max in [0.0, -50.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                value_status(&mk_desc("gpu.0.power", SensorCategory::Gpu, SensorUnit::Watt, bad_max), 50.0, None),
                ValueStatus::Neutral
            );
            assert_eq!(
                value_status(&mk_desc("ram.0.used_gb", SensorCategory::Memory, SensorUnit::Gigabyte, bad_max), 8.0, None),
                ValueStatus::Neutral
            );
            assert_eq!(
                value_status(&mk_desc("mb.0.fan.0", SensorCategory::Motherboard, SensorUnit::Rpm, bad_max), 800.0, None),
                ValueStatus::Neutral
            );
            assert_eq!(
                value_status(&mk_desc("mb.0.fan.0", SensorCategory::Motherboard, SensorUnit::Rpm, bad_max), 0.0, None),
                ValueStatus::Cool
            );
        }
    }
}
