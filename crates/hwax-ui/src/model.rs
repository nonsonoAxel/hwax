use crate::theme::ThemeChoice;
use crate::tr::{tr, Lang};
use hwax_protocol::{DeviceInfo, DevicePort, SensorCategory, SensorDescriptor, SensorUnit};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const HISTORY_LEN: usize = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pill {
    All,
    Fav,
    Cpu,
    Gpu,
    Ram,
    Storage,
    Net,
    Mb,
    Battery,
}

impl Pill {
    pub const ALL: [Pill; 9] =
        [Pill::All, Pill::Fav, Pill::Cpu, Pill::Gpu, Pill::Ram, Pill::Storage, Pill::Net, Pill::Mb, Pill::Battery];

    pub fn label(self) -> &'static str {
        match self {
            Pill::All => tr().all,
            Pill::Fav => tr().fav,
            Pill::Cpu => "CPU",
            Pill::Gpu => "GPU",
            Pill::Ram => "RAM",
            Pill::Storage => "Storage",
            Pill::Net => tr().network,
            Pill::Mb => tr().motherboard,
            Pill::Battery => tr().battery,
        }
    }

    pub fn category(self) -> Option<SensorCategory> {
        match self {
            Pill::All | Pill::Fav => None,
            Pill::Cpu => Some(SensorCategory::Cpu),
            Pill::Gpu => Some(SensorCategory::Gpu),
            Pill::Ram => Some(SensorCategory::Memory),
            Pill::Storage => Some(SensorCategory::Storage),
            Pill::Net => Some(SensorCategory::Network),
            Pill::Mb => Some(SensorCategory::Motherboard),
            Pill::Battery => Some(SensorCategory::Battery),
        }
    }

    pub fn matches(self, c: SensorCategory) -> bool {
        match self {
            Pill::All => true,
            Pill::Fav => false,
            Pill::Cpu => c == SensorCategory::Cpu,
            Pill::Gpu => c == SensorCategory::Gpu,
            Pill::Ram => c == SensorCategory::Memory,
            Pill::Storage => c == SensorCategory::Storage,
            Pill::Net => c == SensorCategory::Network,
            Pill::Mb => c == SensorCategory::Motherboard,
            Pill::Battery => c == SensorCategory::Battery,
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
/// Port of the device a sensor belongs to (`storage.0.temp` => `storage.0`).
pub fn device_port<'a>(devices: &'a [DeviceInfo], sensor_id: &str) -> Option<&'a DevicePort> {
    devices.iter().find(|d| sensor_id.strip_prefix(d.id.as_str()).is_some_and(|r| r.starts_with('.'))).map(|d| &d.port)
}

pub fn search_key(d: &SensorDescriptor, labels: &[&str]) -> String {
    let mut s = format!("{}\n{}\n{}", d.name, d.device, d.id);
    for l in labels {
        s.push('\n');
        s.push_str(l);
    }
    s.to_lowercase()
}

pub const MAX_LABEL_CHARS: usize = 64;

/// File in `%APPDATA%\HWAX`; none in tests, which must not read or change the settings of this PC's user.
fn user_file(name: &str) -> Option<PathBuf> {
    std::env::var_os("APPDATA").filter(|_| !cfg!(test)).map(|d| PathBuf::from(d).join("HWAX").join(name))
}

/// Temp file + rename: a crash or a full disk leaves the old file.
fn write_atomic(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

/// What one of the UI's JSON files held (`None` = missing or unreadable), whether it was there, and where to save it.
/// A file that cannot be read or parsed is set aside as `<name>.json.bad`, so the next save does not erase it.
fn load_or_set_aside<T>(path: Option<PathBuf>, parse: impl FnOnce(&[u8]) -> Option<T>) -> (Option<T>, bool, Option<PathBuf>) {
    let Some(p) = &path else { return (None, false, None) };
    let value = match std::fs::read(p) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (None, false, path),
        read => read.ok().and_then(|b| parse(&b)),
    };
    if value.is_some() {
        return (value, true, path);
    }
    match std::fs::rename(p, p.with_extension("json.bad")) {
        Ok(()) => {
            crate::diag::write("WARN", &format!("unreadable {} kept as .bad", p.file_name().unwrap_or_default().to_string_lossy()));
            (None, true, path)
        }
        // Still in place: never write over it.
        Err(e) => {
            crate::diag::write("WARN", &format!("unreadable settings file, not saving over it: {e}"));
            (None, true, None)
        }
    }
}

/// User renames, keyed `device:<group key>` / `sensor:<id>`, stored in `%APPDATA%\HWAX\labels.json`.
#[derive(Default)]
pub struct Labels {
    map: BTreeMap<String, String>,
    path: Option<PathBuf>,
}

impl Labels {
    pub fn load() -> Self {
        Labels::load_from(user_file("labels.json"))
    }

    fn load_from(path: Option<PathBuf>) -> Self {
        let (map, _, path) = load_or_set_aside(path, |b| serde_json::from_slice(b).ok());
        Labels { map: map.unwrap_or_default(), path }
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
        write_atomic(path, &json).map_err(|e| (tr().save_labels)(&e.to_string()))
    }
}

pub const MAX_WIDGET_SENSORS: usize = 6;
pub const MAX_FAVORITES: usize = 64;
pub const MAX_HIDDEN: usize = 512;
pub const MAX_COLLAPSED: usize = 128;
pub const MAX_GROUP_ORDER: usize = 128;
pub const MAX_ITEM_ORDER_GROUPS: usize = 128;
pub const MAX_ITEM_ORDER_PER_GROUP: usize = 256;
pub const DEFAULT_WIDGET_ALPHA: u8 = 235;
/// Longest user rename used verbatim as a horizontal-widget tag.
pub const MAX_WIDGET_TAG: usize = 6;
pub const CHART_HISTORY_LEN: usize = 300;
pub const MAX_CHART_SENSORS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AlertThreshold {
    pub warn: Option<f64>,
    pub crit: Option<f64>,
}

impl AlertThreshold {
    pub fn is_empty(self) -> bool {
        self.warn.is_none() && self.crit.is_none()
    }

    pub fn sanitized(self) -> Option<Self> {
        let s = AlertThreshold { warn: self.warn.filter(|v| v.is_finite()), crit: self.crit.filter(|v| v.is_finite()) };
        (!s.is_empty()).then_some(s)
    }
}

/// UI preferences in `%APPDATA%\HWAX\ui.json` (`{"theme":"dark"|"light"|"system","close_to_tray":bool,"check_updates":bool,
/// "notify_alerts":bool,"auto_record":bool,"lang":"auto"|"it"|"en","tray_sensor":"<id>"|"",
/// "alerts":{"<id>":{"warn":f64,"crit":f64} | threshold},"favorites":["<id>"],"hidden":["<id>"],
/// "collapsed_groups":["<key>"],"group_order":["<key>"],"item_order":{"<gkey>":["<ikey>"]},
/// "interval_ms":u64,"widget_sensors":["<id>"],"widget_pos":[x,y],
/// "widget_alpha":u8,"widget_horizontal":bool,"widget_labels":bool,"widget_click_through":bool,
/// "main_pos":[x,y],"main_size":[w,h],"show_sensor_ids":bool,"last_seen_version":"<ver>"|null}`).
pub struct Prefs {
    pub theme: ThemeChoice,
    pub close_to_tray: bool,
    pub check_updates: bool,
    pub notify_alerts: bool,
    pub auto_record: bool,
    pub lang: Lang,
    pub tray_sensor: Option<String>,
    pub alerts: BTreeMap<String, AlertThreshold>,
    pub favorites: BTreeSet<String>,
    pub hidden: BTreeSet<String>,
    pub collapsed_groups: BTreeSet<String>,
    pub group_order: Vec<String>,
    pub item_order: BTreeMap<String, Vec<String>>,
    pub interval_ms: u64,
    pub widget_sensors: Option<Vec<String>>,
    pub widget_pos: Option<[i32; 2]>,
    pub widget_alpha: u8,
    pub widget_horizontal: bool,
    /// Short tag (CPU/GPU/RAM… or a short rename) before each value in the horizontal widget.
    pub widget_labels: bool,
    /// Widget ignores the mouse (WS_EX_TRANSPARENT); turned off from Settings or the tray.
    pub widget_click_through: bool,
    /// Main window outer position (physical px) and inner size (logical px), restored on launch.
    pub main_pos: Option<[i32; 2]>,
    pub main_size: Option<[f64; 2]>,
    pub show_sensor_ids: bool,
    pub last_seen_version: Option<String>,
    pub loaded_from_disk: bool,
    path: Option<PathBuf>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            theme: ThemeChoice::default(),
            close_to_tray: false,
            check_updates: true,
            notify_alerts: true,
            auto_record: false,
            lang: Lang::default(),
            tray_sensor: None,
            alerts: BTreeMap::new(),
            favorites: BTreeSet::new(),
            hidden: BTreeSet::new(),
            collapsed_groups: BTreeSet::new(),
            group_order: Vec::new(),
            item_order: BTreeMap::new(),
            interval_ms: hwax_protocol::DEFAULT_INTERVAL_MS,
            widget_sensors: None,
            widget_pos: None,
            widget_alpha: DEFAULT_WIDGET_ALPHA,
            widget_horizontal: false,
            widget_labels: true,
            widget_click_through: false,
            main_pos: None,
            main_size: None,
            show_sensor_ids: false,
            last_seen_version: None,
            loaded_from_disk: false,
            path: None,
        }
    }
}

impl Prefs {
    pub fn load() -> Self {
        Prefs::load_from(user_file("ui.json"))
    }

    fn load_from(path: Option<PathBuf>) -> Self {
        let (prefs, loaded_from_disk, path) = load_or_set_aside(path, |b| {
            serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(b).ok().map(|_| parse(b))
        });
        Prefs { path, loaded_from_disk, ..prefs.unwrap_or_default() }
    }

    #[cfg(test)]
    pub fn with_path(mut self, path: PathBuf) -> Self {
        self.path = Some(path);
        self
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
        let mut alerts_obj = serde_json::Map::new();
        for (k, t) in &self.alerts {
            if let Some(s) = t.sanitized() {
                let mut entry = serde_json::Map::new();
                if let Some(w) = s.warn {
                    entry.insert("warn".into(), serde_json::json!(w));
                }
                if let Some(c) = s.crit {
                    entry.insert("crit".into(), serde_json::json!(c));
                }
                alerts_obj.insert(k.clone(), serde_json::Value::Object(entry));
            }
        }
        let favorites: Vec<&str> = self.favorites.iter().take(MAX_FAVORITES).map(String::as_str).collect();
        let hidden: Vec<&str> = self.hidden.iter().take(MAX_HIDDEN).map(String::as_str).collect();
        let collapsed: Vec<&str> = self.collapsed_groups.iter().take(MAX_COLLAPSED).map(String::as_str).collect();
        let group_order: Vec<&str> = self.group_order.iter().take(MAX_GROUP_ORDER).map(String::as_str).collect();
        let mut item_order_obj = serde_json::Map::new();
        for (g, list) in &self.item_order {
            if item_order_obj.len() >= MAX_ITEM_ORDER_GROUPS {
                break;
            }
            if g.is_empty() {
                continue;
            }
            let vals: Vec<serde_json::Value> = list
                .iter()
                .filter(|s| !s.is_empty())
                .take(MAX_ITEM_ORDER_PER_GROUP)
                .map(|s| serde_json::Value::String(s.clone()))
                .collect();
            if !vals.is_empty() {
                item_order_obj.insert(g.clone(), serde_json::Value::Array(vals));
            }
        }
        let json = serde_json::to_vec_pretty(&serde_json::json!({
            "theme": self.theme.key(), "close_to_tray": self.close_to_tray, "check_updates": self.check_updates,
            "notify_alerts": self.notify_alerts, "auto_record": self.auto_record, "lang": self.lang.key(),
            "tray_sensor": self.tray_sensor, "alerts": alerts_obj,
            "favorites": favorites, "hidden": hidden, "collapsed_groups": collapsed,
            "group_order": group_order, "item_order": item_order_obj,
            "interval_ms": hwax_protocol::clamp_interval(self.interval_ms),
            "widget_sensors": self.widget_sensors, "widget_pos": self.widget_pos,
            "widget_alpha": self.widget_alpha.clamp(140, 255),
            "widget_horizontal": self.widget_horizontal,
            "widget_labels": self.widget_labels,
            "widget_click_through": self.widget_click_through,
            "main_pos": self.main_pos,
            "main_size": self.main_size.and_then(sanitize_main_size),
            "show_sensor_ids": self.show_sensor_ids,
            "last_seen_version": self.last_seen_version,
        }))
        .map_err(|e| e.to_string())?;
        write_atomic(path, &json).map_err(|e| (tr().save_prefs)(&e.to_string()))
    }
}

fn parse_set(v: &serde_json::Value, key: &str, cap: usize) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Some(arr) = v.get(key).and_then(serde_json::Value::as_array) {
        for item in arr {
            if let Some(s) = item.as_str().filter(|s| !s.is_empty()) {
                if out.len() >= cap {
                    break;
                }
                out.insert(s.to_owned());
            }
        }
    }
    out
}

fn parse_order_list(arr: &[serde_json::Value], cap: usize) -> Vec<String> {
    let mut out = Vec::new();
    for item in arr {
        if let Some(s) = item.as_str().filter(|s| !s.is_empty()) {
            if !out.iter().any(|x| x == s) {
                out.push(s.to_owned());
                if out.len() >= cap {
                    break;
                }
            }
        }
    }
    out
}

/// Stably sorts `slice` according to `order`; keys absent from `order` stay at the end in relative order.
pub fn apply_order<T, F: Fn(&T) -> &str>(slice: &mut [T], order: &[String], key: F) {
    if order.is_empty() || slice.len() < 2 {
        return;
    }
    slice.sort_by_key(|item| {
        let k = key(item);
        order.iter().position(|o| o == k).unwrap_or(usize::MAX)
    });
}

/// Moves `src` to `dst`'s position in `current_keys`, preserving any unknown keys from `existing_order`.
pub fn reorder_keys_preserving(
    current_keys: &[String],
    existing_order: &[String],
    src: &str,
    dst: &str,
    cap: usize,
) -> Option<Vec<String>> {
    if src == dst || cap == 0 {
        return None;
    }
    let src_idx = current_keys.iter().position(|k| k == src)?;
    let dst_idx = current_keys.iter().position(|k| k == dst)?;
    let mut out = current_keys.to_vec();
    let moved = out.remove(src_idx);
    out.insert(dst_idx, moved);
    for k in existing_order {
        if out.len() >= cap {
            break;
        }
        if !k.is_empty() && !out.iter().any(|x| x == k) {
            out.push(k.clone());
        }
    }
    out.truncate(cap);
    Some(out)
}

fn parse_alert(val: &serde_json::Value) -> Option<AlertThreshold> {
    if let Some(n) = val.as_f64() {
        return n.is_finite().then_some(AlertThreshold { warn: Some(n), crit: None });
    }
    let obj = val.as_object()?;
    let warn = obj.get("warn").and_then(serde_json::Value::as_f64);
    let crit = obj.get("crit").and_then(serde_json::Value::as_f64);
    AlertThreshold { warn, crit }.sanitized()
}

const MAX_VERSION_CHARS: usize = 32;

fn parse_semver(s: &str) -> Option<[u64; 3]> {
    let mut v = [0; 3];
    for (slot, p) in v.iter_mut().zip(s.trim_start_matches('v').splitn(3, '.')) {
        *slot = p[..p.bytes().take_while(u8::is_ascii_digit).count()].parse().ok()?;
    }
    Some(v)
}

/// Shows the post-update changelog only when upgrading from an existing `ui.json` to a newer version.
pub fn should_show_changelog(loaded_from_disk: bool, last_seen: Option<&str>, current: &str) -> bool {
    if !loaded_from_disk {
        return false;
    }
    let Some(prev) = last_seen.map(str::trim).filter(|s| !s.is_empty()) else {
        return last_seen.is_none();
    };
    match (parse_semver(prev), parse_semver(current)) {
        (Some(p), Some(c)) => c > p,
        _ => prev != current,
    }
}

fn parse(bytes: &[u8]) -> Prefs {
    let v = serde_json::from_slice::<serde_json::Value>(bytes).unwrap_or_default();
    let flag = |k, def| v.get(k).and_then(serde_json::Value::as_bool).unwrap_or(def);
    let theme = v.get("theme").and_then(|t| ThemeChoice::from_key(t.as_str()?)).unwrap_or_default();
    let alerts = v
        .get("alerts")
        .and_then(serde_json::Value::as_object)
        .map(|m| m.iter().filter_map(|(k, t)| Some((k.clone(), parse_alert(t)?))).collect())
        .unwrap_or_default();
    let lang = v.get("lang").and_then(|l| Lang::from_key(l.as_str()?)).unwrap_or_default();
    let tray_sensor = v.get("tray_sensor").and_then(serde_json::Value::as_str).map(str::to_owned);
    let favorites = parse_set(&v, "favorites", MAX_FAVORITES);
    let hidden = parse_set(&v, "hidden", MAX_HIDDEN);
    let collapsed_groups = parse_set(&v, "collapsed_groups", MAX_COLLAPSED);
    let group_order = v
        .get("group_order")
        .and_then(serde_json::Value::as_array)
        .map(|arr| parse_order_list(arr, MAX_GROUP_ORDER))
        .unwrap_or_default();
    let item_order = v
        .get("item_order")
        .and_then(serde_json::Value::as_object)
        .map(|m| {
            let mut out = BTreeMap::new();
            for (k, val) in m {
                if out.len() >= MAX_ITEM_ORDER_GROUPS {
                    break;
                }
                if k.is_empty() {
                    continue;
                }
                if let Some(arr) = val.as_array() {
                    let list = parse_order_list(arr, MAX_ITEM_ORDER_PER_GROUP);
                    if !list.is_empty() {
                        out.insert(k.clone(), list);
                    }
                }
            }
            out
        })
        .unwrap_or_default();
    let interval_ms = v
        .get("interval_ms")
        .and_then(serde_json::Value::as_u64)
        .map(hwax_protocol::clamp_interval)
        .unwrap_or(hwax_protocol::DEFAULT_INTERVAL_MS);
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
    let pos = |k| {
        v.get(k).and_then(serde_json::Value::as_array).and_then(|arr| {
            if arr.len() != 2 {
                return None;
            }
            let x = i32::try_from(arr[0].as_i64()?).ok()?;
            let y = i32::try_from(arr[1].as_i64()?).ok()?;
            Some([x, y])
        })
    };
    let widget_pos = pos("widget_pos");
    let main_pos = pos("main_pos");
    let main_size = v
        .get("main_size")
        .and_then(serde_json::Value::as_array)
        .filter(|arr| arr.len() == 2)
        .and_then(|arr| sanitize_main_size([arr[0].as_f64()?, arr[1].as_f64()?]));
    let widget_alpha = v
        .get("widget_alpha")
        .and_then(serde_json::Value::as_u64)
        .map(|a| a.clamp(140, 255) as u8)
        .unwrap_or(DEFAULT_WIDGET_ALPHA);
    let last_seen_version = v
        .get("last_seen_version")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(MAX_VERSION_CHARS).collect());
    Prefs {
        theme,
        close_to_tray: flag("close_to_tray", false),
        check_updates: flag("check_updates", true),
        notify_alerts: flag("notify_alerts", true),
        auto_record: flag("auto_record", false),
        lang,
        tray_sensor,
        alerts,
        favorites,
        hidden,
        collapsed_groups,
        group_order,
        item_order,
        interval_ms,
        widget_sensors,
        widget_pos,
        widget_alpha,
        widget_horizontal: flag("widget_horizontal", false),
        widget_labels: flag("widget_labels", true),
        widget_click_through: flag("widget_click_through", false),
        main_pos,
        main_size,
        show_sensor_ids: flag("show_sensor_ids", false),
        last_seen_version,
        loaded_from_disk: false,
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

/// Where to put a window back: unchanged while any of it is on a monitor (snapped windows hang a few pixels
/// outside), else moved onto the nearest one.
pub fn restore_pos(pos: [i32; 2], size: [u32; 2], monitors: &[([i32; 2], [u32; 2])]) -> [i32; 2] {
    let span = |p: i32, len: u32| (i64::from(p), i64::from(p) + i64::from(len));
    let meets = |a: (i64, i64), b: (i64, i64)| a.0 < b.1 && b.0 < a.1;
    let on_screen = monitors
        .iter()
        .any(|&([mx, my], [mw, mh])| meets(span(pos[0], size[0]), span(mx, mw)) && meets(span(pos[1], size[1]), span(my, mh)));
    if on_screen {
        pos
    } else {
        clamp_widget_pos(pos, size, monitors)
    }
}

/// Rejects non-finite or absurd main-window sizes (logical px) read from or written to `ui.json`.
pub fn sanitize_main_size(s: [f64; 2]) -> Option<[f64; 2]> {
    s.iter().all(|v| v.is_finite() && (100.0..=16384.0).contains(v)).then_some(s)
}

/// Fits a `size` window at `pos` onto the nearest monitor: the position as in `clamp_widget_pos`, then the
/// size shrinks so the window does not extend past that monitor (all physical px).
pub fn fit_window(pos: [i32; 2], size: [u32; 2], monitors: &[([i32; 2], [u32; 2])]) -> ([i32; 2], [u32; 2]) {
    let p = clamp_widget_pos(pos, size, monitors);
    let inside = |&&([mx, my], [mw, mh]): &&([i32; 2], [u32; 2])| {
        (i64::from(mx)..i64::from(mx) + i64::from(mw)).contains(&i64::from(p[0]))
            && (i64::from(my)..i64::from(my) + i64::from(mh)).contains(&i64::from(p[1]))
    };
    let Some(&([mx, my], [mw, mh])) = monitors.iter().find(inside) else { return (p, size) };
    let room_w = u32::try_from(i64::from(mx) + i64::from(mw) - i64::from(p[0])).unwrap_or(0);
    let room_h = u32::try_from(i64::from(my) + i64::from(mh) - i64::from(p[1])).unwrap_or(0);
    (p, [size[0].min(room_w), size[1].min(room_h)])
}

/// Compact tag shown before a value in the horizontal widget: the user's rename when it fits in
/// `MAX_WIDGET_TAG` chars, otherwise derived from the sensor id (falling back to its category).
pub fn widget_tag<'a>(id: &str, category: SensorCategory, custom: Option<&'a str>) -> &'a str {
    if let Some(c) = custom.map(str::trim).filter(|c| !c.is_empty() && c.chars().count() <= MAX_WIDGET_TAG) {
        return c;
    }
    let mut parts = id.split('.');
    let head = parts.next().unwrap_or_default();
    let metric = parts.nth(1).unwrap_or_default();
    match head {
        "cpu" => "CPU",
        "gpu" if metric == "vram" || id.contains("mem") => "VRAM",
        "gpu" => "GPU",
        "ram" => "RAM",
        "storage" if metric.starts_with("read") => "RD",
        "storage" if metric.starts_with("write") => "WR",
        "storage" => "DISK",
        "net" if metric.starts_with("rx") => "RX",
        "net" if metric.starts_with("tx") => "TX",
        "net" => "NET",
        "fan" => "FAN",
        "battery" => "BAT",
        "mb" => "MB",
        _ => match category {
            SensorCategory::Cpu => "CPU",
            SensorCategory::Gpu => "GPU",
            SensorCategory::Memory => "RAM",
            SensorCategory::Storage => "DISK",
            SensorCategory::Network => "NET",
            SensorCategory::Motherboard => "MB",
            SensorCategory::Battery => "BAT",
        },
    }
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
    Battery,
    Throttle,
}

/// Maps a sensor descriptor to its row icon with zero heap allocations.
pub fn sensor_icon(d: &SensorDescriptor) -> SensorIcon {
    if d.id.contains(".throttle.") {
        return SensorIcon::Throttle;
    }
    if d.category == SensorCategory::Battery {
        return if d.id.ends_with(".power") {
            SensorIcon::Power
        } else if d.id.ends_with(".voltage") {
            SensorIcon::Volt
        } else if d.id.ends_with(".remaining_h") {
            SensorIcon::Time
        } else if d.id.ends_with(".health") {
            SensorIcon::Health
        } else {
            SensorIcon::Battery
        };
    }
    if d.category == SensorCategory::Network && d.unit == SensorUnit::Gigabyte {
        return if d.id.ends_with(".tx_gb") { SensorIcon::NetUp } else { SensorIcon::NetDown };
    }
    if d.category == SensorCategory::Storage && d.id.ends_with(".active") {
        return SensorIcon::Load;
    }
    if d.category == SensorCategory::Storage
        && (d.id.ends_with(".crit_warn") || d.id.ends_with(".media_errors") || d.id.ends_with(".unsafe_shutdowns"))
    {
        return SensorIcon::Health;
    }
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

/// Classifies a sensor reading into a semantic status tone, taking optional dual user alert thresholds into account.
pub fn value_status(d: &SensorDescriptor, v: f64, alert: Option<AlertThreshold>) -> ValueStatus {
    if !v.is_finite() {
        return ValueStatus::Neutral;
    }
    let has_max = d.max_expected.is_finite() && d.max_expected > 0.0;
    let base = if d.id.contains(".throttle.") {
        if v < 0.5 {
            ValueStatus::Ok
        } else {
            ValueStatus::Bad
        }
    } else if d.category == SensorCategory::Battery {
        if d.id.ends_with(".charge") {
            if v <= 15.0 {
                ValueStatus::Bad
            } else if v <= 30.0 {
                ValueStatus::Warn
            } else if v >= 80.0 {
                ValueStatus::Ok
            } else {
                ValueStatus::Cool
            }
        } else if d.id.ends_with(".health") {
            if v < 60.0 {
                ValueStatus::Bad
            } else if v < 80.0 {
                ValueStatus::Warn
            } else {
                ValueStatus::Ok
            }
        } else if d.id.ends_with(".ac") {
            if v >= 0.5 {
                ValueStatus::Ok
            } else {
                ValueStatus::Cool
            }
        } else {
            ValueStatus::Neutral
        }
    } else {
        match d.unit {
            SensorUnit::Celsius => {
                let (mut cool_max, mut warn_at, mut bad_at): (f64, f64, f64) = if d.category == SensorCategory::Storage
                {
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
                    if d.id.ends_with(".unsafe_shutdowns") {
                        ValueStatus::Neutral
                    } else if d.id.ends_with(".media_errors") || d.id.ends_with(".crit_warn") {
                        if v < 0.5 {
                            ValueStatus::Ok
                        } else {
                            ValueStatus::Bad
                        }
                    } else if v < 0.5 {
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
                if (d.category == SensorCategory::Network && d.unit == SensorUnit::Gigabyte)
                    || d.id.ends_with(".total_mb")
                    || d.id.ends_with(".total_gb")
                    || d.category == SensorCategory::Storage
                {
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
        }
    };
    if alert.and_then(|a| a.crit).is_some_and(|c| c.is_finite() && v >= c) {
        ValueStatus::Bad
    } else if alert.and_then(|a| a.warn).is_some_and(|w| w.is_finite() && v >= w) && base != ValueStatus::Bad {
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
        (self.n > 0).then_some(self.sum / self.n as f64)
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

/// Fixed-size timestamped ring for the expanded multi-sensor chart.
pub fn push_chart_history(buf: &mut VecDeque<(f64, f64)>, t: f64, v: f64) {
    if !t.is_finite() || !v.is_finite() {
        return;
    }
    if buf.len() == CHART_HISTORY_LEN {
        buf.pop_front();
    }
    buf.push_back((t, v));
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

/// Notices a service that is connected but has stopped sending readings.
#[derive(Default)]
pub struct TickWatch {
    since: Option<Instant>,
    stale: bool,
}

/// Trailing debounce for bursts of system events (device hot-plug, resume): each `bump` pushes the deadline
/// to `now + delay`, never past `first + max`, so a steady stream still fires.
#[derive(Default)]
pub struct Debounce {
    first: Option<Instant>,
    due: Option<Instant>,
}

impl TickWatch {
    const MIN: Duration = Duration::from_secs(15);
    const TICKS: u32 = 5;
    /// A check this far past its time means this process was not running (sleep), not that the service was silent.
    const LATE: Duration = Duration::from_secs(2);

    /// After each subscription: waits for ticks only while something is subscribed.
    pub fn subscribed(&mut self, now: Instant, any: bool) {
        if any {
            self.since.get_or_insert(now);
        } else {
            *self = TickWatch::default();
        }
    }

    pub fn tick(&mut self, now: Instant) {
        self.stale = false;
        if self.since.is_some() {
            self.since = Some(now);
        }
    }

    /// `Instant` runs during sleep: after a resume the wait starts again.
    pub fn resumed(&mut self, now: Instant) {
        if !self.stale {
            self.tick(now);
        }
    }

    pub fn stale(&self) -> bool {
        self.stale
    }

    /// Marks the readings stale once due; `Some` = call again after that long.
    pub fn check(&mut self, now: Instant, interval: Duration) -> Option<Duration> {
        let since = self.since.filter(|_| !self.stale)?;
        let limit = (interval * Self::TICKS).max(Self::MIN);
        let quiet = now.saturating_duration_since(since);
        if quiet < limit {
            return Some(limit - quiet);
        }
        if quiet > limit + Self::LATE {
            self.since = Some(now);
            return Some(limit);
        }
        self.stale = true;
        None
    }
}

impl Debounce {
    pub fn bump(&mut self, now: Instant, delay: Duration, max: Duration) {
        let first = *self.first.get_or_insert(now);
        let at = (now + delay).min(first + max.max(delay));
        self.due = Some(self.due.map_or(at, |d| d.max(at)));
    }

    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// Moves a pending deadline later (e.g. past a cooldown) without starting a new burst.
    pub fn defer(&mut self, at: Instant) {
        if let Some(d) = &mut self.due {
            *d = (*d).max(at);
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_pos_brings_a_window_back_from_a_removed_monitor() {
        let mons = [([0, 0], [1920, 1080])];
        assert_eq!(restore_pos([-7, 0], [700, 400], &mons), [-7, 0]);
        assert_eq!(restore_pos([1900, 500], [700, 400], &mons), [1900, 500]);
        assert_eq!(restore_pos([2500, 100], [700, 400], &mons), [1220, 100]);
        assert_eq!(restore_pos([100, -900], [700, 400], &mons), [100, 0]);
        assert_eq!(restore_pos([2500, 100], [700, 400], &[]), [2500, 100]);
    }

    #[test]
    fn debounce_coalesces_bursts_and_caps_the_wait() {
        let (t0, s) = (Instant::now(), Duration::from_secs);
        let mut d = Debounce::default();
        assert_eq!(d.due(), None);
        d.bump(t0, s(2), s(10));
        assert_eq!(d.due(), Some(t0 + s(2)));
        // A burst keeps pushing the deadline out...
        for k in 1..=4 {
            d.bump(t0 + s(k), s(2), s(10));
        }
        assert_eq!(d.due(), Some(t0 + s(6)));
        // ...but never past first + max.
        for k in 5..=20 {
            d.bump(t0 + s(k), s(2), s(10));
        }
        assert_eq!(d.due(), Some(t0 + s(10)));
        // A shorter delay never pulls an existing deadline earlier (device event right after resume).
        let mut r = Debounce::default();
        r.bump(t0, s(3), s(10));
        r.bump(t0 + Duration::from_millis(100), Duration::from_millis(500), s(10));
        assert_eq!(r.due(), Some(t0 + s(3)));
        // Deferral (cooldown) only moves later; clear starts over.
        r.defer(t0 + s(1));
        assert_eq!(r.due(), Some(t0 + s(3)));
        r.defer(t0 + s(5));
        assert_eq!(r.due(), Some(t0 + s(5)));
        r.clear();
        r.defer(t0 + s(9));
        assert_eq!(r.due(), None);
        r.bump(t0 + s(20), s(2), s(10));
        assert_eq!(r.due(), Some(t0 + s(22)));
    }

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
        assert!(Pill::Battery.matches(SensorCategory::Battery));
        assert!(!Pill::Fav.matches(SensorCategory::Cpu));
        assert!(!Pill::Cpu.matches(SensorCategory::Gpu));
        assert!(Pill::ALL.iter().filter(|p| p.matches(SensorCategory::Motherboard)).eq([&Pill::All, &Pill::Mb]));
        assert_eq!(Pill::ALL.iter().filter(|p| p.matches(SensorCategory::Battery)).count(), 2);
        assert_eq!(format_parts(1.5, SensorUnit::Mbps), ("1.50".into(), "MB/s"));
        assert_eq!(series_template("CPU Thread #12 Load").as_deref(), Some("CPU Thread Load"));
        assert_eq!(series_template("GPU Fan #0").as_deref(), Some("GPU Fan"));
        assert_eq!(series_template("CPU Total Load"), None);

        let mut ch = VecDeque::with_capacity(CHART_HISTORY_LEN);
        push_chart_history(&mut ch, f64::NAN, 10.0);
        push_chart_history(&mut ch, 1.0, f64::INFINITY);
        assert!(ch.is_empty());
        for i in 0..(CHART_HISTORY_LEN + 50) {
            push_chart_history(&mut ch, i as f64, (i * 2) as f64);
        }
        assert_eq!(ch.len(), CHART_HISTORY_LEN);
        assert_eq!((ch.front().copied(), ch.back().copied()), (Some((50.0, 100.0)), Some((349.0, 698.0))));
    }

    #[test]
    fn prefs_roundtrip_and_tolerance() {
        let dir = std::env::temp_dir().join(format!("hwax-prefs-{}", std::process::id()));
        let mut p = Prefs { path: Some(dir.join("ui.json")), ..Prefs::default() };
        p.favorites.insert("cpu.0.temp.package".into());
        p.hidden.insert("mb.0.volt.0".into());
        p.collapsed_groups.insert("Storage|NVMe".into());
        p.group_order = vec!["Gpu|RTX".into(), "Cpu|Ryzen".into()];
        p.item_order.insert("Gpu|RTX".into(), vec!["gpu.0.temp.core".into(), "gpu.0.load.core".into()]);
        p.alerts.insert("cpu.0.temp.package".into(), AlertThreshold { warn: Some(75.0), crit: Some(90.0) });
        p.alerts.insert("gpu.0.temp.core".into(), AlertThreshold { warn: None, crit: Some(88.0) });
        p.interval_ms = 500;
        p.widget_alpha = 180;
        p.widget_horizontal = true;
        p.show_sensor_ids = true;
        p.set_theme(ThemeChoice::System).unwrap();
        let loaded = parse(&std::fs::read(dir.join("ui.json")).unwrap());
        assert_eq!(loaded.theme, ThemeChoice::System);
        assert_eq!(loaded.favorites, p.favorites);
        assert_eq!(loaded.hidden, p.hidden);
        assert_eq!(loaded.collapsed_groups, p.collapsed_groups);
        assert_eq!(loaded.group_order, p.group_order);
        assert_eq!(loaded.item_order, p.item_order);
        assert_eq!(loaded.alerts, p.alerts);
        assert_eq!(
            (loaded.interval_ms, loaded.widget_alpha, loaded.widget_horizontal, loaded.show_sensor_ids),
            (500, 180, true, true)
        );
        assert!(!dir.join("ui.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
        for bad in [&b""[..], b"{", b"[]", br#"{"theme":"neon"}"#, br#"{"theme":3,"auto_record":"yes"}"#] {
            let d = parse(bad);
            assert_eq!(
                (d.theme, d.close_to_tray, d.check_updates, d.auto_record),
                (ThemeChoice::Dark, false, true, false)
            );
            assert_eq!(
                (d.interval_ms, d.widget_alpha, d.widget_horizontal, d.show_sensor_ids),
                (hwax_protocol::DEFAULT_INTERVAL_MS, DEFAULT_WIDGET_ALPHA, false, false)
            );
        }
        assert!(!parse(br#"{"show_sensor_ids":"yes"}"#).show_sensor_ids);
        assert!(parse(br#"{"close_to_tray":true}"#).close_to_tray);
        // Backward-compatible legacy numeric alerts + new object alerts + invalid entries filtered out.
        let l = parse(
            br#"{"theme":"light","close_to_tray":false,"notify_alerts":false,"auto_record":true,"tray_sensor":"","alerts":{"a":90,"b":"x","c":{"warn":70,"crit":85},"d":{"warn":null,"crit":"bad"},"e":{"crit":95}}}"#,
        );
        assert_eq!(
            (l.theme, l.close_to_tray, l.check_updates, l.notify_alerts, l.auto_record),
            (ThemeChoice::Light, false, true, false, true)
        );
        assert_eq!(l.tray_sensor.as_deref(), Some(""));
        assert_eq!(l.alerts.len(), 3);
        assert_eq!(l.alerts.get("a"), Some(&AlertThreshold { warn: Some(90.0), crit: None }));
        assert_eq!(l.alerts.get("c"), Some(&AlertThreshold { warn: Some(70.0), crit: Some(85.0) }));
        assert_eq!(l.alerts.get("e"), Some(&AlertThreshold { warn: None, crit: Some(95.0) }));
        assert!(parse(b"{}").tray_sensor.is_none());

        // Caps and clamping.
        let many = |n: usize| (0..n).map(|i| format!("\"s{i}\"")).collect::<Vec<_>>().join(",");
        let raw = format!(
            r#"{{"favorites":[{}],"hidden":[{}],"collapsed_groups":[{}],"interval_ms":10,"widget_alpha":50}}"#,
            many(MAX_FAVORITES + 10),
            many(MAX_HIDDEN + 10),
            many(MAX_COLLAPSED + 10)
        );
        let c = parse(raw.as_bytes());
        assert_eq!(c.favorites.len(), MAX_FAVORITES);
        assert_eq!(c.hidden.len(), MAX_HIDDEN);
        assert_eq!(c.collapsed_groups.len(), MAX_COLLAPSED);
        assert_eq!(c.interval_ms, hwax_protocol::MIN_INTERVAL_MS);
        assert_eq!(c.widget_alpha, 140);
        let hi = parse(br#"{"interval_ms":999999,"widget_alpha":999}"#);
        assert_eq!(hi.interval_ms, hwax_protocol::MAX_INTERVAL_MS);
        assert_eq!(hi.widget_alpha, 255);

        // Order deduplication and caps.
        let dup = parse(
            br#"{"group_order":["g1","","g2","g1",42],"item_order":{"":["a"],"empty":[],"G":["s1","s1","","s2",9]}}"#,
        );
        assert_eq!(dup.group_order, vec!["g1", "g2"]);
        assert_eq!(dup.item_order.len(), 1);
        assert_eq!(dup.item_order.get("G"), Some(&vec!["s1".to_string(), "s2".to_string()]));
        let many_groups: String = (0..(MAX_ITEM_ORDER_GROUPS + 10))
            .map(|i| format!(r#""g{i}":[{}]"#, many(MAX_ITEM_ORDER_PER_GROUP + 5)))
            .collect::<Vec<_>>()
            .join(",");
        let order_cap = parse(
            format!(r#"{{"group_order":[{}],"item_order":{{{many_groups}}}}}"#, many(MAX_GROUP_ORDER + 10)).as_bytes(),
        );
        assert_eq!(order_cap.group_order.len(), MAX_GROUP_ORDER);
        assert_eq!(order_cap.item_order.len(), MAX_ITEM_ORDER_GROUPS);
        assert!(order_cap.item_order.values().all(|v| v.len() == MAX_ITEM_ORDER_PER_GROUP));
    }

    #[test]
    fn order_apply_and_reorder_preserving() {
        let mut groups = vec!["Cpu|A", "Gpu|B", "Storage|C", "Memory|D"];
        apply_order(&mut groups, &["Gpu|B".into(), "Storage|C".into()], |g| g);
        assert_eq!(groups, vec!["Gpu|B", "Storage|C", "Cpu|A", "Memory|D"]);

        let cur = vec!["Cpu|A".to_string(), "Gpu|B".to_string(), "Storage|C".to_string()];
        let existing = vec!["Disconnected|Z".to_string(), "Gpu|B".to_string()];
        assert_eq!(reorder_keys_preserving(&cur, &existing, "Gpu|B", "Gpu|B", 10), None);
        assert_eq!(reorder_keys_preserving(&cur, &existing, "Missing", "Cpu|A", 10), None);
        assert_eq!(reorder_keys_preserving(&cur, &existing, "Cpu|A", "Missing", 10), None);
        assert_eq!(
            reorder_keys_preserving(&cur, &existing, "Gpu|B", "Cpu|A", 10),
            Some(vec!["Gpu|B".into(), "Cpu|A".into(), "Storage|C".into(), "Disconnected|Z".into()])
        );
        assert_eq!(
            reorder_keys_preserving(&cur, &existing, "Cpu|A", "Storage|C", 3),
            Some(vec!["Gpu|B".into(), "Storage|C".into(), "Cpu|A".into()])
        );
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

    #[test]
    fn widget_labels_click_through_and_main_geometry_prefs() {
        let d = Prefs::default();
        assert!(d.widget_labels && !d.widget_click_through && d.main_pos.is_none() && d.main_size.is_none());
        let dir = std::env::temp_dir().join(format!("hwax-main-geom-{}", std::process::id()));
        let p = Prefs {
            path: Some(dir.join("ui.json")),
            widget_labels: false,
            widget_click_through: true,
            main_pos: Some([-1900, 30]),
            main_size: Some([1100.0, 720.5]),
            ..Prefs::default()
        };
        p.save().unwrap();
        let loaded = parse(&std::fs::read(dir.join("ui.json")).unwrap());
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!loaded.widget_labels && loaded.widget_click_through);
        assert_eq!((loaded.main_pos, loaded.main_size), (Some([-1900, 30]), Some([1100.0, 720.5])));

        let old = parse(br#"{"theme":"dark"}"#);
        assert!(old.widget_labels && !old.widget_click_through && old.main_pos.is_none() && old.main_size.is_none());
        for bad in [
            &br#"{"main_pos":[1],"main_size":[800]}"#[..],
            br#"{"main_pos":"x","main_size":{"w":1}}"#,
            br#"{"main_pos":[1e20,0],"main_size":[50,600]}"#,
            br#"{"main_size":[800,1e9],"widget_labels":"yes","widget_click_through":1}"#,
        ] {
            let b = parse(bad);
            assert_eq!((b.main_pos, b.main_size), (None, None));
            assert!(b.widget_labels && !b.widget_click_through);
        }
        assert_eq!(sanitize_main_size([f64::NAN, 600.0]), None);
    }

    #[test]
    fn fit_window_clamps_position_and_size() {
        let mons = [([0, 0], [1920, 1080]), ([1920, 0], [2560, 1440])];
        // Fits: unchanged.
        assert_eq!(fit_window([100, 50], [1000, 700], &mons), ([100, 50], [1000, 700]));
        // Off-screen (monitor unplugged): pulled onto the nearest monitor.
        assert_eq!(fit_window([6000, 200], [1000, 700], &mons), ([3480, 200], [1000, 700]));
        assert_eq!(fit_window([-5000, -5000], [1000, 700], &mons), ([0, 0], [1000, 700]));
        // Larger than the monitor: placed at its origin and shrunk to it.
        assert_eq!(fit_window([10, 10], [2500, 1300], &mons), ([0, 0], [1920, 1080]));
        // No monitors known: unchanged.
        assert_eq!(fit_window([7, 8], [9, 10], &[]), ([7, 8], [9, 10]));
    }

    #[test]
    fn widget_tag_derivation_and_rename() {
        use SensorCategory as C;
        let cases = [
            ("cpu.0.temp.package", C::Cpu, "CPU"),
            ("cpu.0.load.total", C::Cpu, "CPU"),
            ("gpu.0.load.core", C::Gpu, "GPU"),
            ("gpu.0.temp.hotspot", C::Gpu, "GPU"),
            ("gpu.0.vram.used_mb", C::Gpu, "VRAM"),
            ("gpu.1.temp.memory", C::Gpu, "VRAM"),
            ("ram.0.load", C::Memory, "RAM"),
            ("ram.dimm.0.temp", C::Memory, "RAM"),
            ("storage.0.active", C::Storage, "DISK"),
            ("storage.1.read_mbps", C::Storage, "RD"),
            ("storage.1.write_mbps", C::Storage, "WR"),
            ("net.0.rx_kbps", C::Network, "RX"),
            ("net.0.tx_gb", C::Network, "TX"),
            ("fan.2.rpm", C::Motherboard, "FAN"),
            ("battery.0.charge", C::Battery, "BAT"),
            ("mb.0.vcore", C::Motherboard, "MB"),
            ("total.power", C::Cpu, "CPU"),
            ("x", C::Network, "NET"),
        ];
        for (id, cat, want) in cases {
            assert_eq!(widget_tag(id, cat, None), want, "{id}");
        }
        assert_eq!(widget_tag("cpu.0.load.total", C::Cpu, Some(" Cores ")), "Cores");
        assert_eq!(widget_tag("cpu.0.load.total", C::Cpu, Some("Kühler")), "Kühler");
        assert_eq!(widget_tag("cpu.0.load.total", C::Cpu, Some("My CPU load")), "CPU");
        assert_eq!(widget_tag("gpu.0.load.core", C::Gpu, Some("   ")), "GPU");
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
            ("storage.0.active", SensorCategory::Storage, SensorUnit::Percent, SensorIcon::Load),
            ("storage.0.crit_warn", SensorCategory::Storage, SensorUnit::Count, SensorIcon::Health),
            ("storage.0.media_errors", SensorCategory::Storage, SensorUnit::Count, SensorIcon::Health),
            ("storage.0.unsafe_shutdowns", SensorCategory::Storage, SensorUnit::Count, SensorIcon::Health),
            ("net.0.rx_gb", SensorCategory::Network, SensorUnit::Gigabyte, SensorIcon::NetDown),
            ("net.0.tx_gb", SensorCategory::Network, SensorUnit::Gigabyte, SensorIcon::NetUp),
            ("cpu.0.throttle.thermal", SensorCategory::Cpu, SensorUnit::Count, SensorIcon::Throttle),
            ("gpu.0.throttle.power", SensorCategory::Gpu, SensorUnit::Count, SensorIcon::Throttle),
            ("battery.0.charge", SensorCategory::Battery, SensorUnit::Percent, SensorIcon::Battery),
            ("battery.0.ac", SensorCategory::Battery, SensorUnit::Count, SensorIcon::Battery),
            ("battery.0.power", SensorCategory::Battery, SensorUnit::Watt, SensorIcon::Power),
            ("battery.0.voltage", SensorCategory::Battery, SensorUnit::Volt, SensorIcon::Volt),
            ("battery.0.remaining_h", SensorCategory::Battery, SensorUnit::Hour, SensorIcon::Time),
            ("battery.0.health", SensorCategory::Battery, SensorUnit::Percent, SensorIcon::Health),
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

        // User alert promotion (warn + crit) and non-finite alerts ignored.
        let warn_only = |w| Some(AlertThreshold { warn: Some(w), crit: None });
        let crit_only = |c| Some(AlertThreshold { warn: None, crit: Some(c) });
        let both = |w, c| Some(AlertThreshold { warn: Some(w), crit: Some(c) });
        assert_eq!(value_status(&cpu_t, 40.0, warn_only(35.0)), ValueStatus::Warn);
        assert_eq!(value_status(&cpu_t, 55.0, warn_only(50.0)), ValueStatus::Warn);
        assert_eq!(value_status(&cpu_t, 90.0, warn_only(50.0)), ValueStatus::Bad);
        assert_eq!(value_status(&cpu_t, 40.0, crit_only(35.0)), ValueStatus::Bad);
        assert_eq!(value_status(&cpu_t, 60.0, both(55.0, 75.0)), ValueStatus::Warn);
        assert_eq!(value_status(&cpu_t, 76.0, both(55.0, 75.0)), ValueStatus::Bad);
        assert_eq!(value_status(&cpu_t, 40.0, warn_only(f64::NAN)), ValueStatus::Cool);
        assert_eq!(value_status(&cpu_t, 40.0, both(f64::NEG_INFINITY, f64::INFINITY)), ValueStatus::Cool);

        // Throttle sensors.
        for id in ["cpu.0.throttle.thermal", "gpu.0.throttle.power"] {
            let d = mk_desc(id, SensorCategory::Cpu, SensorUnit::Count, 1.0);
            assert_eq!(value_status(&d, 0.0, None), ValueStatus::Ok);
            assert_eq!(value_status(&d, 1.0, None), ValueStatus::Bad);
        }

        // Battery sensors.
        let b_chg = mk_desc("battery.0.charge", SensorCategory::Battery, SensorUnit::Percent, 100.0);
        assert_eq!(value_status(&b_chg, 15.0, None), ValueStatus::Bad);
        assert_eq!(value_status(&b_chg, 25.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&b_chg, 50.0, None), ValueStatus::Cool);
        assert_eq!(value_status(&b_chg, 80.0, None), ValueStatus::Ok);
        let b_hlth = mk_desc("battery.0.health", SensorCategory::Battery, SensorUnit::Percent, 100.0);
        assert_eq!(value_status(&b_hlth, 59.0, None), ValueStatus::Bad);
        assert_eq!(value_status(&b_hlth, 75.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&b_hlth, 85.0, None), ValueStatus::Ok);
        let b_ac = mk_desc("battery.0.ac", SensorCategory::Battery, SensorUnit::Count, 1.0);
        assert_eq!(value_status(&b_ac, 1.0, None), ValueStatus::Ok);
        assert_eq!(value_status(&b_ac, 0.0, None), ValueStatus::Cool);
        for (id, unit) in [
            ("battery.0.power", SensorUnit::Watt),
            ("battery.0.voltage", SensorUnit::Volt),
            ("battery.0.remaining_h", SensorUnit::Hour),
        ] {
            assert_eq!(value_status(&mk_desc(id, SensorCategory::Battery, unit, 100.0), 10.0, None), ValueStatus::Neutral);
        }

        // Storage SMART / volume / network GB.
        assert_eq!(
            value_status(&mk_desc("storage.0.unsafe_shutdowns", SensorCategory::Storage, SensorUnit::Count, 0.0), 5.0, None),
            ValueStatus::Neutral
        );
        for id in ["storage.0.media_errors", "storage.0.crit_warn"] {
            let d = mk_desc(id, SensorCategory::Storage, SensorUnit::Count, 0.0);
            assert_eq!(value_status(&d, 0.0, None), ValueStatus::Ok);
            assert_eq!(value_status(&d, 1.0, None), ValueStatus::Bad);
        }
        assert_eq!(
            value_status(&mk_desc("net.0.rx_gb", SensorCategory::Network, SensorUnit::Gigabyte, 100.0), 50.0, None),
            ValueStatus::Neutral
        );
        assert_eq!(
            value_status(&mk_desc("net.0.tx_gb", SensorCategory::Network, SensorUnit::Gigabyte, 100.0), 50.0, None),
            ValueStatus::Neutral
        );
        let commit_pct = mk_desc("ram.0.commit_load", SensorCategory::Memory, SensorUnit::Percent, 100.0);
        assert_eq!(value_status(&commit_pct, 10.0, None), ValueStatus::Cool);
        assert_eq!(value_status(&commit_pct, 75.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&commit_pct, 92.0, None), ValueStatus::Bad);
        let commit_gb = mk_desc("ram.0.committed_gb", SensorCategory::Memory, SensorUnit::Gigabyte, 64.0);
        assert_eq!(value_status(&commit_gb, 8.0, None), ValueStatus::Cool);
        assert_eq!(value_status(&commit_gb, 50.0, None), ValueStatus::Warn);
        assert_eq!(value_status(&commit_gb, 60.0, None), ValueStatus::Bad);

        // NaN/Inf values and zero/negative/non-finite max_expected.
        assert_eq!(value_status(&cpu_t, f64::NAN, warn_only(10.0)), ValueStatus::Neutral);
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

    #[test]
    fn last_seen_version_roundtrip_and_changelog_logic() {
        let dir = std::env::temp_dir().join(format!("hwax-changelog-prefs-{}", std::process::id()));
        let path = dir.join("ui.json");
        let p = Prefs {
            path: Some(path.clone()),
            last_seen_version: Some("0.5.1".into()),
            loaded_from_disk: true,
            ..Prefs::default()
        };
        p.save().unwrap();
        let raw = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let raw_str = std::str::from_utf8(&raw).unwrap();
        assert!(!raw_str.contains("loaded_from_disk"), "loaded_from_disk must not be serialized");
        let loaded = parse(&raw);
        assert_eq!(loaded.last_seen_version.as_deref(), Some("0.5.1"));
        assert!(!loaded.loaded_from_disk);

        // Trim, empty, non-string, invalid JSON, truncation.
        assert_eq!(parse(br#"{"last_seen_version":"  0.5.0  "}"#).last_seen_version.as_deref(), Some("0.5.0"));
        assert_eq!(parse(br#"{"last_seen_version":""}"#).last_seen_version, None);
        assert_eq!(parse(br#"{"last_seen_version":"   "}"#).last_seen_version, None);
        assert_eq!(parse(br#"{"last_seen_version":123}"#).last_seen_version, None);
        assert_eq!(parse(br#"{"last_seen_version":null}"#).last_seen_version, None);
        assert_eq!(parse(b"{not json").last_seen_version, None);
        let long = format!(r#"{{"last_seen_version":"{}"}}"#, "1".repeat(50));
        assert_eq!(parse(long.as_bytes()).last_seen_version.as_deref().map(str::len), Some(32));

        // Clean install -> never show.
        assert!(!should_show_changelog(false, None, "0.5.1"));
        assert!(!should_show_changelog(false, Some("0.5.0"), "0.5.1"));
        // Existing ui.json from <= 0.5.0 without last_seen_version -> show.
        assert!(should_show_changelog(true, None, "0.5.1"));
        // Semver upgrade / same / downgrade / v-prefix.
        assert!(should_show_changelog(true, Some("0.5.0"), "0.5.1"));
        assert!(!should_show_changelog(true, Some("0.5.0"), "0.5.0"));
        assert!(!should_show_changelog(true, Some("0.6.0"), "0.5.0"));
        assert!(!should_show_changelog(true, Some("v0.5.0"), "0.5.0"));
        assert!(should_show_changelog(true, Some("v0.5.0"), "0.5.1"));
        // Empty string and non-semver fallback.
        assert!(!should_show_changelog(true, Some(""), "0.5.1"));
        assert!(should_show_changelog(true, Some("nightly"), "0.5.1"));
        assert!(!should_show_changelog(true, Some("nightly"), "nightly"));
    }
}

#[cfg(test)]
mod set_aside_tests {
    use super::*;

    #[test]
    fn unreadable_settings_files_survive_the_next_save() {
        let dir = std::env::temp_dir().join(format!("hwax-test-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (ui, names) = (dir.join("ui.json"), dir.join("labels.json"));

        let missing = Prefs::load_from(Some(ui.clone()));
        assert!(!missing.loaded_from_disk && !dir.join("ui.json.bad").exists());

        for broken in ["{\"theme\":", "[]"] {
            std::fs::write(&ui, broken).unwrap();
            let p = Prefs::load_from(Some(ui.clone()));
            p.save().unwrap();
            assert_eq!(std::fs::read_to_string(dir.join("ui.json.bad")).unwrap(), broken);
        }

        std::fs::write(&names, "{oops").unwrap();
        Labels::load_from(Some(names.clone())).set("sensor:a", "A").unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("labels.json.bad")).unwrap(), "{oops");
        assert_eq!(Labels::load_from(Some(names)).get("sensor:a"), Some("A"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[cfg(test)]
mod tick_watch_tests {
    use super::*;

    #[test]
    fn stale_only_when_subscribed_awake_and_quiet_for_long() {
        let (t0, s) = (Instant::now(), Duration::from_secs);
        let mut w = TickWatch::default();
        assert_eq!(w.check(t0, s(1)), None);
        w.subscribed(t0, true);
        // A new subscription while waiting does not start over.
        w.subscribed(t0 + s(10), true);
        assert_eq!(w.check(t0 + s(10), s(1)), Some(s(5)));
        assert_eq!((w.check(t0 + s(15), s(1)), w.stale()), (None, true));
        w.tick(t0 + s(40));
        assert_eq!((w.check(t0 + s(40), s(10)), w.stale()), (Some(s(50)), false));
        // Woken long after it was due: the PC slept.
        assert_eq!((w.check(t0 + s(4000), s(1)), w.stale()), (Some(s(15)), false));
        w.resumed(t0 + s(4014));
        assert_eq!(w.check(t0 + s(4015), s(1)), Some(s(14)));
        w.subscribed(t0 + s(4016), false);
        assert_eq!((w.check(t0 + s(5000), s(1)), w.stale()), (None, false));
    }
}
