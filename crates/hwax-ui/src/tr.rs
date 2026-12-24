//! UI translations: `Tr` holds every user-visible string, `IT`/`EN` are its two instances, `tr()` the active one.
//! The active language is process-wide (worker threads format their errors with it too); `set` resolves `Lang::Auto` once.
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Auto,
    It,
    En,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::Auto, Lang::It, Lang::En];

    pub fn key(self) -> &'static str {
        match self {
            Lang::Auto => "auto",
            Lang::It => "it",
            Lang::En => "en",
        }
    }

    pub fn from_key(k: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|l| l.key() == k)
    }

    pub fn label(self) -> &'static str {
        match self {
            Lang::Auto => tr().automatic,
            Lang::It => "Italiano",
            Lang::En => "English",
        }
    }
}

const LANG_ITALIAN: u16 = 0x10;

/// Windows LANGID → UI language: any Italian sublanguage → Italian, everything else → English.
pub fn from_langid(id: u16) -> Lang {
    if id & 0x3ff == LANG_ITALIAN {
        Lang::It
    } else {
        Lang::En
    }
}

static EN_ON: AtomicBool = AtomicBool::new(false);

pub fn set(l: Lang) {
    // SAFETY: no arguments, no pointers.
    let l = if l == Lang::Auto { from_langid(unsafe { GetUserDefaultUILanguage() }) } else { l };
    EN_ON.store(l == Lang::En, Ordering::Relaxed);
}

pub fn tr() -> &'static Tr {
    if EN_ON.load(Ordering::Relaxed) {
        &EN
    } else {
        &IT
    }
}

/// Daemon (English) sensor-group names that appear in the fallback banner, in the order of `Tr::hidden`.
const HIDDEN_KEYS: [&[&str]; 5] = [
    &["CPU Temperatures"],
    &["CPU Package Power"],
    &["CPU Core Clocks & Power", "CPU Core Clocks (MSR)"],
    &["Motherboard Fans & Voltages"],
    &["RAM Temperatures"],
];
/// Daemon fallback reasons (prefix match, longest first), in the order of `Tr::reasons`.
const REASON_KEYS: [&str; 7] = [
    "PawnIO disabled in settings (driver unloaded)",
    "PawnIO disabled in settings (driver stays loaded until Windows restarts)",
    "PawnIO disabled in settings (driver still in use by another app)",
    "PawnIO disabled in settings",
    "PawnIO driver not installed",
    "PawnIO needs administrator rights",
    "PawnIO driver not running",
];

pub struct Tr {
    pub automatic: &'static str,
    pub all: &'static str,
    pub fav: &'static str,
    pub fav_add: &'static str,
    pub fav_remove: &'static str,
    pub hide_sensor: &'static str,
    pub unhide_sensor: &'static str,
    pub show_hidden: &'static str,
    pub hide_hidden: &'static str,
    pub show_hidden_n: fn(usize) -> String,
    pub hide_hidden_n: fn(usize) -> String,
    pub hidden_count: fn(usize) -> String,
    pub in_widget_tip: &'static str,
    pub move_up: &'static str,
    pub move_down: &'static str,
    pub reset_group_order: &'static str,
    pub reset_sensor_order: &'static str,
    pub drag_reorder_tip: &'static str,
    pub system: &'static str,
    pub power: &'static str,
    pub total_power: &'static str,
    pub network: &'static str,
    pub motherboard: &'static str,
    pub battery: &'static str,
    pub search_hint: &'static str,
    pub settings: &'static str,
    pub rec_start: &'static str,
    pub rec_stop: &'static str,
    pub rec_tip: &'static str,
    pub open_folder: &'static str,
    pub reset: &'static str,
    pub reset_tip: &'static str,
    pub columns: [&'static str; 6],
    pub n_sensors: fn(usize) -> String,
    pub connecting: &'static str,
    pub connected: &'static str,
    pub not_responding: &'static str,
    pub retry: fn(u64) -> String,
    pub sensors_read: fn(usize, usize) -> String,
    pub read_tip: &'static str,
    pub waiting_list: &'static str,
    pub connecting_daemon: &'static str,
    pub usermode: &'static str,
    pub dismiss_banner: &'static str,
    pub changelog_title: fn(&str) -> String,
    pub changelog_close: &'static str,
    pub changelog_items: &'static [&'static str],
    pub hidden_sensors: fn(&str) -> String,
    pub hidden: [&'static str; 5],
    pub reasons: [&'static str; 7],
    pub update_available: fn(&str) -> String,
    pub dl_pct: fn(u8) -> String,
    pub dl_verify: &'static str,
    pub dl_busy: &'static str,
    pub update_failed: fn(&str) -> String,
    pub install: &'static str,
    pub install_tip: &'static str,
    pub download: &'static str,
    pub start_failed: &'static str,
    pub temp_file: fn(&str) -> String,
    pub download_failed: fn(&str) -> String,
    pub hash_failed: &'static str,
    pub not_launched: &'static str,
    pub e_session: &'static str,
    pub e_connect: &'static str,
    pub e_request: &'static str,
    pub e_unreachable: &'static str,
    pub e_http: &'static str,
    pub e_read: &'static str,
    pub e_rejected: &'static str,
    pub closed: &'static str,
    pub bad_message: fn(&str) -> String,
    pub bad_threshold: &'static str,
    pub rec_err: fn(&str) -> String,
    pub no_documents: &'static str,
    pub save_labels: fn(&str) -> String,
    pub save_prefs: fn(&str) -> String,
    pub autostart_failed: fn(&str) -> String,
    pub alert_warn_chip: fn(&str, &str) -> String,
    pub alert_crit_chip: fn(&str, &str) -> String,
    pub alert_warn_tip: &'static str,
    pub alert_crit_tip: &'static str,
    pub alert_warn_hint: fn(&str) -> String,
    pub alert_crit_hint: fn(&str) -> String,
    pub balloon_body: fn(&str, &str, &str) -> String,
    pub alert_crit_body: fn(&str, &str, &str) -> String,
    pub rename: &'static str,
    pub restore: fn(&str) -> String,
    pub alert_warn_above: &'static str,
    pub alert_crit_above: &'static str,
    pub alert_remove_all: &'static str,
    pub interval: &'static str,
    pub interval_sub: &'static str,
    pub refresh_tip: &'static str,
    pub refresh_busy: &'static str,
    pub chart_title: &'static str,
    pub chart_add: &'static str,
    pub chart_remove: &'static str,
    pub chart_full: &'static str,
    pub chart_close: &'static str,
    pub widget_opacity: &'static str,
    pub widget_opacity_sub: &'static str,
    pub widget_layout: &'static str,
    pub widget_vertical: &'static str,
    pub widget_horizontal: &'static str,
    pub widget_labels: &'static str,
    pub widget_labels_sub: &'static str,
    pub widget_click_through: &'static str,
    pub widget_click_through_sub: &'static str,
    pub original_name: fn(&str) -> String,
    pub hint_sensor: &'static str,
    pub hint_group: &'static str,
    pub theme: &'static str,
    pub themes: [&'static str; 3],
    pub language: &'static str,
    pub close_to_tray: &'static str,
    pub close_to_tray_sub: &'static str,
    pub check_updates: &'static str,
    pub check_updates_sub: &'static str,
    pub notify_alerts: &'static str,
    pub notify_alerts_sub: &'static str,
    pub auto_record: &'static str,
    pub auto_record_sub: &'static str,
    pub autostart: &'static str,
    pub autostart_sub: &'static str,
    pub tray_value: &'static str,
    pub tray_auto: &'static str,
    pub tray_none: &'static str,
    pub tray_value_sub: &'static str,
    pub daemon_down: &'static str,
    pub loading: &'static str,
    pub external_access: &'static str,
    pub external_access_sub: &'static str,
    pub pawnio: &'static str,
    pub pawnio_active: fn(&str) -> String,
    pub pawnio_inactive: fn(&str) -> String,
    pub pawnio_sub: &'static str,
    pub pawnio_manage_label: &'static str,
    pub pawnio_manage_sub: &'static str,
    pub pawnio_install_btn: &'static str,
    pub pawnio_uninstall_btn: &'static str,
    pub pawnio_install_tip: &'static str,
    pub pawnio_uninstall_tip: &'static str,
    pub pawnio_installing: &'static str,
    pub pawnio_installing_pct: fn(u8) -> String,
    pub pawnio_uninstalling: &'static str,
    pub pawnio_uninstalling_wait: &'static str,
    pub pawnio_installed_ok: &'static str,
    pub pawnio_installed_reboot: &'static str,
    pub pawnio_uninstalled_ok: &'static str,
    pub pawnio_uninstalled_reboot: &'static str,
    pub pawnio_action_failed: fn(&str) -> String,
    pub pawnio_uac_cancelled: &'static str,
    pub pawnio_unsigned: &'static str,
    pub pawnio_publisher: fn(&str) -> String,
    pub pawnio_hash_failed: &'static str,
    pub pawnio_not_found: &'static str,
    pub pawnio_release_unavailable: &'static str,
    pub pawnio_exit_code: fn(u32) -> String,
    pub sections: [&'static str; 5],
    pub log_export: &'static str,
    pub log_export_sub: &'static str,
    pub log_export_btn: &'static str,
    pub log_export_failed: fn(&str) -> String,
    pub diag_copy: &'static str,
    pub diag_copy_sub: &'static str,
    pub diag_copy_btn: &'static str,
    pub diag_copied: &'static str,
    pub show_sensor_ids: &'static str,
    pub show_sensor_ids_sub: &'static str,
    pub open_app: &'static str,
    pub exit: &'static str,
    pub widget_tip: &'static str,
    pub widget_tray: &'static str,
    pub widget_restore: &'static str,
    pub widget_add: &'static str,
    pub widget_remove: &'static str,
    pub widget_full: &'static str,
    pub widget_empty: &'static str,
    pub tray_no_favorites: &'static str,
    pub svc_fix_btn: &'static str,
    pub svc_fix_tip: &'static str,
    pub svc_fix_busy: &'static str,
    pub svc_started: &'static str,
    pub svc_installed: &'static str,
    pub svc_running: &'static str,
    pub svc_failed: fn(&str) -> String,
    pub svc_exit_code: fn(u32) -> String,
    pub svc_daemon_missing: &'static str,
}

fn contains_ci(haystack: &str, needle: &str) -> bool {
    let (h, n) = (haystack.as_bytes(), needle.as_bytes());
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

/// IT names for the per-board motherboard labels ("<what> Temperature", "<header> Fan #N[ / Pump]").
fn mb_name_it(raw: &str) -> Option<String> {
    let is_num = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let numbered = |s: &str, prefix: &str| s.strip_prefix(prefix).filter(|n| is_num(n)).map(str::to_string);
    if let Some(what) = raw.strip_suffix(" Temperature") {
        let it = match what {
            "Motherboard" => "scheda madre".into(),
            "CPU Core" => "core CPU".into(),
            "CPU Socket" => "socket CPU".into(),
            "Chipset" => "chipset".into(),
            "Thermistor Sensor" => "termistore".into(),
            "DIMM Thermistor" => "termistore DIMM".into(),
            "CPU Calibrated" => "CPU calibrata".into(),
            "VRM MOS" => "MOS VRM".into(),
            "System (SYSTIN)" => "sistema (SYSTIN)".into(),
            "VSoC MOS" => "MOS VSoC".into(),
            "Virtual" => "virtuale".into(),
            _ => {
                let pairs = [("Thermistor Sensor #", "termistore #"), ("System #", "sistema #"), ("External #", "esterna #"), ("Auxiliary #", "ausiliaria #")];
                pairs.iter().find_map(|(en, it)| numbered(what, en).map(|n| format!("{it}{n}"))).unwrap_or_else(|| what.to_string())
            }
        };
        return Some(format!("Temperatura {it}"));
    }
    let (fan, pump) = raw.strip_suffix(" / Pump").map_or((raw, ""), |f| (f, " / Pompa"));
    let pairs = [("Chassis Fan #", "Ventola case #"), ("CPU Fan #", "Ventola CPU #"), ("System Fan #", "Ventola sistema #")];
    pairs.iter().find_map(|(en, it)| numbered(fan, en).map(|n| format!("{it}{n}{pump}")))
}

impl Tr {
    pub fn hidden<'a>(&self, s: &'a str) -> &'a str {
        HIDDEN_KEYS.iter().position(|k| k.contains(&s)).map_or(s, |i| self.hidden[i])
    }

    pub fn reason(&self, r: &str) -> String {
        REASON_KEYS.iter().position(|k| r.starts_with(k)).map_or_else(|| r.to_owned(), |i| self.reasons[i].to_owned())
    }

    /// Localized sensor display name. In English (or for unknown names / electrical rails) returns `raw` zero-alloc.
    pub fn sensor_name<'a>(&self, _id: &str, raw: &'a str) -> Cow<'a, str> {
        if std::ptr::eq(self, &EN) {
            return Cow::Borrowed(raw);
        }
        let is_digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let static_it = match raw {
            // CPU
            "CPU Total Load" => Some("Carico totale CPU"),
            "CPU Base Clock" => Some("Frequenza base CPU"),
            "CPU Active Clock" => Some("Frequenza attiva CPU"),
            "CPU Temperature (Tctl/Tdie)" => Some("Temperatura CPU (Tctl/Tdie)"),
            "CPU Package Temperature" => Some("Temperatura package CPU"),
            "CPU Package Power" => Some("Potenza package CPU"),
            "CPU Cores Power" => Some("Potenza core CPU"),
            "CPU Graphics Power" => Some("Potenza grafica integrata CPU"),
            "CPU Memory Power" => Some("Potenza memoria CPU"),
            "CPU Thermal Throttling" => Some("Throttling termico CPU"),
            "CPU Power Throttling" => Some("Throttling potenza CPU"),
            // GPU
            "GPU Core Temperature" => Some("Temperatura core GPU"),
            "GPU Hot Spot Temperature" => Some("Temperatura Hot Spot GPU"),
            "GPU Memory Junction Temperature" => Some("Temperatura memoria GPU"),
            "GPU Core Load" => Some("Carico core GPU"),
            "GPU Memory Controller Load" => Some("Carico controller memoria GPU"),
            "VRAM Used" => Some("VRAM utilizzata"),
            "VRAM Total" => Some("VRAM totale"),
            "GPU Core Clock" => Some("Frequenza core GPU"),
            "GPU Memory Clock" => Some("Frequenza memoria GPU"),
            "GPU Power" => Some("Potenza GPU"),
            "GPU Power (% TDP)" => Some("Potenza GPU (% TDP)"),
            "GPU Fan Speed" => Some("Velocità ventola GPU"),
            "GPU Thermal Throttling" => Some("Throttling termico GPU"),
            "GPU Power Throttling" => Some("Throttling potenza GPU"),
            // RAM/DIMM
            "Memory Load" => Some("Utilizzo memoria"),
            "Memory Used" => Some("Memoria utilizzata"),
            "Memory Available" => Some("Memoria disponibile"),
            "Memory Total" => Some("Memoria totale"),
            "Memory Commit Load" => Some("Utilizzo memoria virtuale"),
            "Memory Committed" => Some("Memoria virtuale impegnata"),
            // Storage
            "Drive Temperature" => Some("Temperatura disco"),
            "Read Rate" => Some("Velocità lettura"),
            "Write Rate" => Some("Velocità scrittura"),
            "Disk Activity" => Some("Attività disco"),
            "Critical Warning" => Some("Avviso critico SMART"),
            "Available Spare" => Some("Blocchi di riserva"),
            "Life Remaining" => Some("Vita residua SSD"),
            "Data Written" => Some("Dati scritti"),
            "Power-On Hours" => Some("Ore di accensione"),
            "Unsafe Shutdowns" => Some("Spegnimenti improvvisi"),
            "Media Errors" => Some("Errori supporto"),
            "Reallocated Sectors" => Some("Settori riallocati"),
            "Pending Sectors" => Some("Settori pendenti"),
            "Uncorrectable Sectors" => Some("Settori non correggibili"),
            // Network
            "Download" => Some("Download"),
            "Upload" => Some("Upload"),
            "Session Downloaded" => Some("Scaricati (sessione)"),
            "Session Uploaded" => Some("Caricati (sessione)"),
            // Battery
            "Battery Charge" => Some("Carica batteria"),
            "AC Power" => Some("Alimentazione esterna (AC)"),
            "Battery Remaining" => Some("Autonomia residua"),
            "Battery Health" => Some("Salute batteria"),
            "Battery Power" => Some("Potenza batteria"),
            "Battery Voltage" => Some("Tensione batteria"),
            // Motherboard (superio.rs)
            "CPU Temperature" => Some("Temperatura CPU"),
            "System Temperature" => Some("Temperatura sistema"),
            "MOS Temperature" => Some("Temperatura MOS"),
            "VR Temperature" => Some("Temperatura VRM"),
            "Chipset A Temperature" => Some("Temperatura Chipset A"),
            "Chipset B Temperature" => Some("Temperatura Chipset B"),
            "M.2 Temperature" => Some("Temperatura M.2"),
            "System (SYSTIN)" => Some("Sistema (SYSTIN)"),
            "CPU (CPUTIN)" => Some("CPU (CPUTIN)"),
            "CPU Fan" => Some("Ventola CPU"),
            "Pump Fan" => Some("Ventola pompa"),
            "CPU Optional Fan" => Some("Ventola CPU opzionale"),
            "Chassis Fan" => Some("Ventola case"),
            "Chipset Fan" => Some("Ventola chipset"),
            "EZ-Connect Fan" => Some("Ventola EZ-Connect"),
            "Extra Flow Fan" => Some("Ventola Extra Flow"),
            "AIO Pump" => Some("Pompa AIO"),
            "Water Pump" => Some("Pompa liquido"),
            "CMOS Battery" => Some("Batteria CMOS"),
            _ => None,
        };
        if let Some(s) = static_it {
            return Cow::Borrowed(s);
        }
        // Motherboard (superio_boards.rs) temperatures and numbered fan headers
        if _id.starts_with("mb.") {
            if let Some(s) = mb_name_it(raw) {
                return Cow::Owned(s);
            }
        }
        // Dynamic numbered names
        if let Some(n) = raw.strip_prefix("CPU Thread #").and_then(|s| s.strip_suffix(" Load")) {
            if is_digits(n) {
                return Cow::Owned(format!("Carico thread CPU #{n}"));
            }
        }
        if let Some(n) = raw.strip_prefix("CPU CCD").and_then(|s| s.strip_suffix(" Temperature")) {
            if is_digits(n) {
                return Cow::Owned(format!("Temperatura CPU CCD{n}"));
            }
        }
        // "Core #3 …", and Intel hybrid "P-Core #3 …" / "E-Core #3 …"
        if let Some((k, rest)) = ["Core", "P-Core", "E-Core"].into_iter().find_map(|k| Some((k, raw.strip_prefix(k)?.strip_prefix(" #")?))) {
            if let Some(n) = rest.strip_suffix(" Effective Clock").filter(|n| is_digits(n)) {
                return Cow::Owned(format!("{k} #{n} — Frequenza effettiva"));
            }
            if let Some(n) = rest.strip_suffix(" Clock").filter(|n| is_digits(n)) {
                return Cow::Owned(format!("{k} #{n} — Frequenza"));
            }
            if let Some(n) = rest.strip_suffix(" Power").filter(|n| is_digits(n)) {
                return Cow::Owned(format!("{k} #{n} — Potenza"));
            }
            if let Some(n) = rest.strip_suffix(" Temperature").filter(|n| is_digits(n)) {
                return Cow::Owned(format!("{k} #{n} — Temperatura"));
            }
        }
        if let Some(rest) = raw.strip_prefix("GPU Fan #") {
            if let Some(f) = rest.strip_suffix(" Speed").filter(|f| is_digits(f)) {
                return Cow::Owned(format!("Velocità ventola GPU #{f}"));
            }
            if is_digits(rest) {
                return Cow::Owned(format!("Ventola GPU #{rest}"));
            }
        }
        if let Some(rest) = raw.strip_prefix("DIMM #") {
            if let Some(k) = rest.strip_suffix(" Temperature").filter(|k| is_digits(k)) {
                return Cow::Owned(format!("Temperatura DIMM #{k}"));
            }
        }
        if let Some(rest) = raw.strip_prefix("DIMM ") {
            if let Some(k) = rest.strip_suffix(" Temperature").filter(|k| is_digits(k)) {
                return Cow::Owned(format!("Temperatura DIMM {k}"));
            }
        }
        if let Some(k) = raw.strip_prefix("Temperature #").filter(|k| is_digits(k)) {
            return Cow::Owned(format!("Temperatura #{k}"));
        }
        if let Some(k) = raw.strip_prefix("System Fan ").filter(|k| is_digits(k)) {
            return Cow::Owned(format!("Ventola sistema {k}"));
        }
        if let Some(k) = raw.strip_prefix("Fan ").filter(|k| is_digits(k)) {
            return Cow::Owned(format!("Ventola {k}"));
        }
        if let Some(k) = raw.strip_prefix("Voltage #").filter(|k| is_digits(k)) {
            return Cow::Owned(format!("Tensione #{k}"));
        }
        Cow::Borrowed(raw)
    }

    /// Localized series group label from the canonical English template.
    pub fn series_label<'a>(&self, raw: &'a str) -> &'a str {
        if std::ptr::eq(self, &EN) {
            return raw;
        }
        match raw {
            "CPU Thread Load" => "Carico thread CPU",
            "Core Effective Clock" => "Frequenza effettiva core",
            "Core Clock" => "Frequenza core",
            "Core Power" => "Potenza core",
            "Core Temperature" => "Temperatura core",
            "P-Core Effective Clock" => "Frequenza effettiva P-Core",
            "P-Core Clock" => "Frequenza P-Core",
            "P-Core Temperature" => "Temperatura P-Core",
            "E-Core Effective Clock" => "Frequenza effettiva E-Core",
            "E-Core Clock" => "Frequenza E-Core",
            "E-Core Temperature" => "Temperatura E-Core",
            "GPU Fan" => "Ventola GPU",
            "GPU Fan Speed" => "Velocità ventola GPU",
            "Temperature" => "Temperature",
            "Voltage" => "Tensioni",
            _ => raw,
        }
    }

    /// Concise 1-line localized technical explanation for every known HWAX sensor (zero allocations).
    pub fn sensor_desc(&self, id: &str, name: &str) -> Option<&'static str> {
        let en = std::ptr::eq(self, &EN);
        macro_rules! d {
            ($it:expr, $en:expr) => {
                return Some(if en { $en } else { $it })
            };
        }
        // Virtual
        if id == "ui.total_power" {
            d!("Somma stimata dei consumi di CPU e GPU", "Estimated combined CPU and GPU power draw");
        }
        // Battery
        if id.starts_with("battery.") {
            if id.ends_with(".charge") {
                d!("Livello di carica attuale della batteria", "Current battery charge level");
            }
            if id.ends_with(".ac") {
                d!("Stato dell'alimentazione esterna (AC)", "External AC power connection status");
            }
            if id.ends_with(".health") {
                d!("Capacità massima residua rispetto al nuovo", "Remaining full-charge capacity vs design");
            }
            if id.ends_with(".power") {
                d!("Potenza istantanea di carica o scarica", "Instantaneous charge or discharge rate");
            }
            if id.ends_with(".voltage") {
                d!("Tensione attuale del pacco batteria", "Current battery pack voltage");
            }
            if id.ends_with(".remaining_h") {
                d!("Autonomia stimata al consumo attuale", "Estimated remaining runtime at current draw");
            }
        }
        // Network
        if id.starts_with("net.") {
            if id.ends_with(".rx_kbps") || id.ends_with(".rx_mbps") {
                d!("Velocità di ricezione attuale dell'interfaccia", "Current download speed on this interface");
            }
            if id.ends_with(".tx_kbps") || id.ends_with(".tx_mbps") {
                d!("Velocità di invio attuale dell'interfaccia", "Current upload speed on this interface");
            }
            if id.ends_with(".rx_gb") {
                d!("Totale dati ricevuti dall'avvio dell'interfaccia", "Total data received since interface start");
            }
            if id.ends_with(".tx_gb") {
                d!("Totale dati inviati dall'avvio dell'interfaccia", "Total data sent since interface start");
            }
        }
        // Storage SMART, temperature & activity
        if id.starts_with("storage.") {
            if id.ends_with(".temp") {
                d!("Temperatura del controller o delle celle di memoria", "Drive controller or flash temperature");
            }
            if id.ends_with(".read_mbps") {
                d!("Velocità attuale di lettura dal disco", "Current disk read throughput");
            }
            if id.ends_with(".write_mbps") {
                d!("Velocità attuale di scrittura sul disco", "Current disk write throughput");
            }
            if id.ends_with(".active") {
                d!("Percentuale di tempo in cui il disco elabora I/O", "Percentage of time the drive is busy with I/O");
            }
            if id.ends_with(".written_gb") {
                d!("Quantità cumulativa di dati scritti sull'unità (TBW)", "Cumulative data written to the drive (TBW)");
            }
            if contains_ci(id, "realloc") {
                d!("Settori difettosi riallocati: un valore > 0 indica usura", "Reallocated bad sectors: values > 0 signal wear");
            }
            if contains_ci(id, "pending") {
                d!("Settori instabili in attesa di riallocazione", "Unstable sectors waiting to be reallocated");
            }
            if contains_ci(id, "uncorrectable") {
                d!("Settori con errori non correggibili dall'hardware", "Sectors with uncorrectable read/write errors");
            }
            if id.ends_with(".life") {
                d!("Percentuale di vita stimata residua dell'SSD", "Estimated remaining SSD endurance");
            }
            if id.ends_with(".spare") {
                d!("Blocchi di riserva rimasti per sostituire celle usurate", "Spare flash blocks left for worn cells");
            }
            if contains_ci(id, "power_on_h") {
                d!("Ore cumulative di accensione del disco", "Cumulative power-on hours of the drive");
            }
            if contains_ci(id, "unsafe_shutdowns") {
                d!("Spegnimenti improvvisi senza arresto pulito", "Abrupt power losses without clean shutdown");
            }
            if contains_ci(id, "media_errors") {
                d!("Errori di integrità dati rilevati dal controller NVMe", "Data integrity errors reported by the NVMe controller");
            }
            if contains_ci(id, "crit_warn") {
                d!("Maschera di avvisi critici SMART/NVMe (0 = ok)", "NVMe/SMART critical warning flags (0 = ok)");
            }
        }
        // GPU
        if id.starts_with("gpu.") {
            if id.ends_with(".temp.core") {
                d!("Temperatura principale del chip grafico", "Primary GPU die temperature");
            }
            if id.ends_with(".temp.hotspot") {
                d!("Punto più caldo interno al die della GPU", "Hottest internal junction point on the GPU die");
            }
            if id.ends_with(".temp.memory") {
                d!("Temperatura dei chip di memoria VRAM", "Temperature of the GPU VRAM memory chips");
            }
            if id.ends_with(".load.core") {
                d!("Percentuale di utilizzo del motore grafico GPU", "GPU graphics/compute engine utilization");
            }
            if id.ends_with(".load.memory") {
                d!("Percentuale di utilizzo del controller memoria VRAM", "GPU memory controller utilization");
            }
            if id.ends_with(".vram.used_mb") {
                d!("Memoria video attualmente allocata", "Video memory currently allocated");
            }
            if id.ends_with(".vram.total_mb") {
                d!("Capacità totale della memoria video dedicata", "Total capacity of dedicated video memory");
            }
            if id.ends_with(".clock.core") {
                d!("Frequenza operativa del chip grafico", "Operating frequency of the GPU core");
            }
            if id.ends_with(".clock.memory") {
                d!("Frequenza operativa della memoria video VRAM", "Operating frequency of the GPU VRAM");
            }
            if id.ends_with(".power.percent") {
                d!("Consumo della GPU rispetto al limite TDP", "GPU power draw relative to its power limit");
            }
            if id.ends_with(".power") {
                d!("Potenza assorbita dall'intera scheda video", "Total board power draw of the GPU");
            }
            if id.contains(".fan.") {
                if id.ends_with(".percent") {
                    d!("Velocità impostata della ventola GPU in percentuale", "GPU fan duty cycle percentage");
                }
                d!("Velocità di rotazione della ventola GPU", "GPU fan rotational speed");
            }
            if id.ends_with(".throttle.thermal") {
                d!("Limitazione delle frequenze GPU per temperatura", "GPU clock throttling due to temperature");
            }
            if id.ends_with(".throttle.power") {
                d!("Limitazione delle frequenze GPU per limite di potenza", "GPU clock throttling due to power limit");
            }
        }
        // CPU
        if id.starts_with("cpu.") {
            if id.ends_with(".load.total") {
                d!("Utilizzo complessivo di tutti i thread della CPU", "Combined utilization across all CPU threads");
            }
            if id.contains(".load.core.") {
                d!("Utilizzo del singolo thread logico della CPU", "Utilization of this logical CPU thread");
            }
            if id.ends_with(".clock.base") {
                d!("Frequenza nominale di riferimento della CPU", "Nominal base clock frequency of the CPU");
            }
            if id.ends_with(".clock.effective") {
                d!("Frequenza media mentre la CPU è attiva, riposo escluso", "Average clock while the CPU is active, idle time excluded");
            }
            if contains_ci(id, "tctl") {
                d!("Temperatura di controllo AMD usata per la ventola", "AMD control temperature used for fan scaling");
            }
            if contains_ci(id, "ccd") {
                d!("Temperatura del die dei core (CCD) AMD", "AMD core complex die (CCD) temperature");
            }
            if id.ends_with(".temp.package") {
                d!("Temperatura complessiva del package CPU", "Overall CPU package temperature");
            }
            if id.ends_with(".power.package") {
                d!("Assorbimento totale del package CPU", "Total power draw of the CPU package");
            }
            if id.ends_with(".throttle.thermal") {
                d!("Limitazione delle frequenze CPU per temperatura", "CPU clock throttling due to temperature");
            }
            if id.ends_with(".throttle.power") {
                d!("Limitazione delle frequenze CPU per limite TDP/corrente", "CPU clock throttling due to power/current limit");
            }
            if id.contains(".core.") {
                if id.ends_with(".clock") {
                    d!("Frequenza effettiva del singolo core CPU", "Operating clock of this individual CPU core");
                }
                if id.ends_with(".power") {
                    d!("Potenza stimata assorbita dal singolo core CPU", "Estimated power draw of this CPU core");
                }
                if id.ends_with(".temp") {
                    d!("Temperatura interna del singolo core CPU", "Internal die temperature of this CPU core");
                }
            }
        }
        // RAM / DIMM
        if id.starts_with("ram.") || contains_ci(id, "dimm") {
            if id.ends_with(".load") {
                d!("Percentuale di RAM fisica attualmente in uso", "Percentage of physical RAM currently in use");
            }
            if id.ends_with(".used_gb") {
                d!("Quantità di RAM fisica attualmente occupata", "Physical RAM currently allocated");
            }
            if id.ends_with(".available_gb") {
                d!("RAM fisica libera o immediatamente riutilizzabile", "Physical RAM free or immediately reclaimable");
            }
            if id.ends_with(".total_gb") {
                d!("Capacità totale della RAM utilizzabile dal sistema", "Total usable system RAM capacity");
            }
            if contains_ci(id, "commit_load") {
                d!("Percentuale di memoria virtuale (RAM + paging) impegnata", "Percentage of virtual memory (RAM + pagefile) committed");
            }
            if contains_ci(id, "committed_gb") {
                d!("Totale memoria virtuale impegnata dal sistema", "Total virtual memory committed by the system");
            }
            if contains_ci(id, "dimm") {
                d!("Temperatura del modulo di memoria DDR5", "Temperature of this DDR5 memory module");
            }
        }
        // Motherboard (Super I/O: match both id and human name)
        if id.starts_with("mb.") {
            if id.contains(".volt.") {
                if contains_ci(id, "vcore") || contains_ci(name, "vcore") {
                    d!("Tensione di alimentazione principale del processore", "Primary core supply voltage for the CPU");
                }
                if contains_ci(name, "nb/soc") || contains_ci(name, "soc") {
                    d!("Tensione del controller memoria e I/O integrato (SoC)", "Memory controller and integrated I/O (SoC) voltage");
                }
                if contains_ci(name, "vddio") {
                    d!("Tensione del bus di I/O della memoria DDR", "DDR memory I/O interface supply voltage");
                }
                if contains_ci(id, "3vsb") || contains_ci(name, "3vsb") {
                    d!("Linea di standby +3.3V sempre attiva a PC spento", "+3.3V standby rail active while powered off");
                }
                if contains_ci(id, "vbat") || contains_ci(name, "vbat") {
                    d!("Tensione della batteria tampone CMOS (~3.0 V)", "CMOS backup coin-cell battery voltage (~3.0 V)");
                }
                if contains_ci(name, "+12v") {
                    d!("Linea di alimentazione principale +12V dell'alimentatore", "Primary +12V power supply rail");
                }
                if contains_ci(name, "+5v") {
                    d!("Linea di alimentazione +5V per periferiche e logica", "+5V power supply rail for peripherals and logic");
                }
                if contains_ci(name, "+3.3v") || contains_ci(name, "avcc") || contains_ci(name, "3vcc") {
                    d!("Linea di alimentazione +3.3V della scheda madre", "+3.3V motherboard power supply rail");
                }
                d!("Tensione rilevata dal controller Super I/O della scheda madre", "Voltage rail reported by the motherboard Super I/O chip");
            }
            if id.contains(".fan.") {
                if contains_ci(name, "pump") {
                    d!("Velocità della pompa del sistema di raffreddamento a liquido", "Liquid-cooling pump rotational speed");
                }
                if contains_ci(name, "cpu") {
                    d!("Velocità della ventola collegata al connettore CPU", "Speed of the fan connected to the CPU header");
                }
                d!("Velocità della ventola collegata alla scheda madre", "Speed of the fan connected to the motherboard");
            }
            if id.contains(".temp.") {
                if contains_ci(name, "mos") || contains_ci(name, "vr") {
                    d!("Temperatura della sezione di alimentazione VRM", "Voltage regulator module (VRM) temperature");
                }
                if contains_ci(name, "chipset") {
                    d!("Temperatura del chipset della scheda madre", "Motherboard chipset temperature");
                }
                if contains_ci(name, "m.2") {
                    d!("Temperatura del sensore vicino allo slot M.2", "Temperature sensor near the M.2 slot");
                }
                if contains_ci(name, "cpu") {
                    d!("Temperatura CPU rilevata dal sensore della scheda madre", "CPU socket temperature read by the motherboard");
                }
                if contains_ci(name, "system") || contains_ci(name, "systin") {
                    d!("Temperatura ambiente interna rilevata sulla scheda madre", "Internal case/board temperature reported by the motherboard");
                }
                d!("Temperatura rilevata dal controller Super I/O della scheda madre", "Temperature reported by the motherboard Super I/O chip");
            }
        }
        None
    }
}

pub static IT: Tr = Tr {
    automatic: "Automatica",
    all: "Tutti",
    fav: "Preferiti",
    fav_add: "Aggiungi ai preferiti",
    fav_remove: "Rimuovi dai preferiti",
    hide_sensor: "Nascondi sensore",
    unhide_sensor: "Mostra sensore",
    show_hidden: "Mostra sensori nascosti",
    hide_hidden: "Nascondi sensori nascosti",
    show_hidden_n: |n| format!("Mostra sensori nascosti ({n})"),
    hide_hidden_n: |n| format!("Nascondi sensori nascosti ({n})"),
    hidden_count: |n| format!("· {n} nascosti"),
    in_widget_tip: "Visibile nel mini widget",
    move_up: "Sposta su",
    move_down: "Sposta giù",
    reset_group_order: "Ripristina ordine gruppi",
    reset_sensor_order: "Ripristina ordine sensori",
    drag_reorder_tip: "Trascina per riordinare",
    system: "Sistema",
    power: "Potenza",
    total_power: "Potenza totale (stimata)",
    network: "Rete",
    motherboard: "Scheda madre",
    battery: "Batteria",
    search_hint: "Cerca sensore…",
    settings: "Impostazioni",
    rec_start: "Registra",
    rec_stop: "Ferma",
    rec_tip: "Registra tutti i sensori in un file CSV (Documenti\\HWAX)",
    open_folder: "Apri cartella",
    reset: "Reset",
    reset_tip: "Azzera minimo, massimo e media",
    columns: ["SENSORE", "ATTUALE", "MIN", "MAX", "MEDIA", "GRAFICO"],
    n_sensors: |n| format!("{n} sensori"),
    connecting: "Connessione…",
    connected: "Connesso",
    not_responding: "Il servizio non risponde",
    retry: |s| format!("Daemon non raggiungibile, nuovo tentativo tra {s} s"),
    sensors_read: |n, r| format!("· {n} sensori · {r} letti"),
    read_tip: "Il daemon interroga solo i sensori visibili (gruppi aperti e filtri attivi).",
    waiting_list: "In attesa della lista sensori…",
    connecting_daemon: "Connessione al daemon HWAX…",
    usermode: "Modalità User-Mode attiva: PawnIO non rilevato.",
    dismiss_banner: "Nascondi per questa sessione",
    changelog_title: |v| format!("Novità in HWAX {v}"),
    changelog_close: "Chiudi",
    changelog_items: &[
        "Sicurezza: il servizio HWAX ora sta sempre in Programmi, protetto dalle modifiche anche se hai scelto un'altra cartella. Aggiornamento consigliato.",
        "\"Accesso esterno\" disattivato scollega sempre subito le altre app; il setup di PawnIO viene accettato solo dal suo editore.",
        "\"Copia diagnostica\" (Impostazioni > Diagnostica) ora dice anche quali chip sono stati trovati e perché qualcosa non viene letto.",
        "Nomi dei sensori per alcune schede ASRock e MSI 2016-2021. Il clock totale della CPU ora si chiama \"Frequenza attiva CPU\".",
        "Mini widget orizzontale con sigle (CPU, GPU, RAM…) e opzione \"non cliccabile\" per usarlo sopra i giochi.",
        "Menu rapido nell'icona della tray: valore dell'icona, orientamento del widget, click-through.",
        "Pulsante \"Avvia / ripara servizio\" quando il servizio HWAX non risponde.",
        "Sensori aggiornati da soli dopo lo sleep e quando colleghi o scolleghi un dispositivo.",
        "La finestra principale si riapre dove l'avevi lasciata.",
        "Supporto CPU Intel recenti (P-core/E-core), temperature DDR5 su Intel, nomi dei sensori per molte schede ASUS, ASRock, Gigabyte e MSI.",
        "GPU AMD: temperatura memoria e ventola in %. Nomi dei sensori in italiano anche su Stream Deck.",
    ],
    hidden_sensors: |l| format!("Sensori nascosti: {l}."),
    hidden: ["temperature CPU", "potenza CPU", "frequenze e potenza per core", "ventole e tensioni della scheda madre", "temperature della RAM"],
    reasons: [
        "disattivato nelle impostazioni (driver scaricato)",
        "disattivato nelle impostazioni; il driver resta in memoria fino al riavvio di Windows",
        "disattivato nelle impostazioni; il driver è ancora usato da un'altra app",
        "disattivato nelle impostazioni",
        "driver PawnIO non installato",
        "serve il servizio HWAX (diritti di amministratore)",
        "driver PawnIO non avviato",
    ],
    update_available: |v| format!("È disponibile HWAX {v}"),
    dl_pct: |p| format!("· download {p}%"),
    dl_verify: "· verifica e avvio dell'installer…",
    dl_busy: "· download in corso…",
    update_failed: |e| format!("Aggiornamento non riuscito: {e}."),
    install: "Installa",
    install_tip: "Scarica l'installer, ne verifica lo SHA-256 e lo avvia (richiede conferma di amministratore).",
    download: "GitHub",
    start_failed: "impossibile avviare il download",
    temp_file: |e| format!("file temporaneo: {e}"),
    download_failed: |e| format!("download non riuscito: {e}"),
    hash_failed: "verifica SHA-256 fallita, file scartato",
    not_launched: "installer non avviato (richiesta di amministratore rifiutata?)",
    e_session: "sessione",
    e_connect: "connessione",
    e_request: "richiesta",
    e_unreachable: "server non raggiungibile",
    e_http: "risposta HTTP non valida",
    e_read: "lettura interrotta",
    e_rejected: "dati rifiutati o troppo grandi",
    closed: "connessione chiusa dal daemon",
    bad_message: |e| format!("messaggio non valido dal daemon: {e}"),
    bad_threshold: "soglia avviso non valida",
    rec_err: |e| format!("registrazione: {e}"),
    no_documents: "cartella Documenti non trovata",
    save_labels: |e| format!("salvataggio etichette: {e}"),
    save_prefs: |e| format!("salvataggio impostazioni: {e}"),
    autostart_failed: |e| format!("avvio con Windows: {e}"),
    alert_warn_chip: |n, u| format!("avviso > {n} {u}"),
    alert_crit_chip: |n, u| format!("critico > {n} {u}"),
    alert_warn_tip: "Evidenzia il valore in giallo e invia una notifica di avviso quando supera la soglia",
    alert_crit_tip: "Evidenzia il valore in rosso e invia una notifica critica prioritaria quando supera la soglia",
    alert_warn_hint: |u| format!("Avviso (giallo) sopra (in {u})"),
    alert_crit_hint: |u| format!("Critico (rosso) sopra (in {u})"),
    balloon_body: |d, t, u| format!("{d} — soglia avviso {t} {u}"),
    alert_crit_body: |d, t, u| format!("{d} — SOGLIA CRITICA {t} {u}"),
    rename: "Rinomina…",
    restore: |o| format!("Ripristina \"{o}\""),
    alert_warn_above: "Soglia di avviso (giallo)…",
    alert_crit_above: "Soglia critica (rosso)…",
    alert_remove_all: "Rimuovi soglie",
    interval: "Intervallo di aggiornamento",
    interval_sub: "Frequenza di lettura dei sensori dal daemon.",
    refresh_tip: "Rileva di nuovo l'hardware (F5)",
    refresh_busy: "Attendi qualche secondo prima di aggiornare di nuovo",
    chart_title: "Grafico",
    chart_add: "Apri nel grafico",
    chart_remove: "Rimuovi dal grafico",
    chart_full: "Massimo 4 sensori nel grafico",
    chart_close: "Chiudi grafico",
    widget_opacity: "Opacità mini widget",
    widget_opacity_sub: "Trasparenza della finestra compatta sempre in primo piano.",
    widget_layout: "Orientamento mini widget",
    widget_vertical: "Verticale",
    widget_horizontal: "Orizzontale",
    widget_labels: "Etichette nel widget orizzontale",
    widget_labels_sub: "Sigla breve prima di ogni valore (CPU, GPU, RAM… o il nome personalizzato se corto).",
    widget_click_through: "Mini widget non cliccabile",
    widget_click_through_sub: "I clic passano alla finestra sottostante (es. giochi). Per uscire dal widget usa il menu dell'icona nella tray.",
    original_name: |o| format!("Nome originale: {o}"),
    hint_sensor: "Doppio clic per rinominare · clic destro per altre opzioni",
    hint_group: "Clic per comprimere · clic destro per rinominare",
    theme: "Tema",
    themes: ["Scuro", "Chiaro", "Sistema"],
    language: "Lingua",
    close_to_tray: "Chiudi nell'area di notifica",
    close_to_tray_sub: "Il pulsante di chiusura nasconde HWAX vicino all'orologio invece di uscire. Per uscire usa il menu dell'icona.",
    check_updates: "Controlla aggiornamenti",
    check_updates_sub: "Cerca nuove versioni su GitHub all'avvio e ogni 24 ore. Non scarica né installa nulla da solo.",
    notify_alerts: "Notifiche avvisi",
    notify_alerts_sub: "Mostra una notifica di Windows quando un sensore supera la soglia impostata (clic destro su un sensore → Soglia di avviso (giallo)… o Soglia critica (rosso)…).",
    auto_record: "Registra automaticamente le sessioni di gioco",
    auto_record_sub: "Avvia il CSV con GPU ≥ 70% per 60 s e lo ferma sotto 30% per 120 s. Non ferma mai registrazioni manuali.",
    autostart: "Avvia con Windows",
    autostart_sub: "Apre HWAX nascosto vicino all'orologio quando accedi a Windows.",
    tray_value: "Valore nell'icona",
    tray_auto: "Automatico (temp. CPU / GPU / carico CPU)",
    tray_none: "Nessuno (logo)",
    tray_value_sub: "Disegna il valore (intero, 0-999) nell'icona vicino all'orologio; colore ambra/rosso in base alla soglia.",
    daemon_down: "Daemon non connesso",
    loading: "Caricamento…",
    external_access: "Accesso esterno (Stream Deck e altre app)",
    external_access_sub: "Consente al plugin Stream Deck e ad altre app locali di leggere i sensori. La UI di HWAX funziona sempre.",
    pawnio: "Driver PawnIO (sensori CPU e scheda madre)",
    pawnio_active: |d| format!("Attivo — {d}"),
    pawnio_inactive: |r| format!("Non attivo — {r}"),
    pawnio_sub: "Spegnilo prima di giocare con anti-cheat come FACEIT: HWAX smette subito di usare il driver, ma Windows lo toglie dalla memoria solo al prossimo riavvio. Dopo il riavvio HWAX non lo carica più.",
    pawnio_manage_label: "Gestione driver PawnIO",
    pawnio_manage_sub: "Installa o rimuovi PawnIO direttamente da HWAX.",
    pawnio_install_btn: "Installa PawnIO",
    pawnio_uninstall_btn: "Disinstalla PawnIO",
    pawnio_install_tip: "Scarica la release ufficiale di PawnIO, verifica SHA-256 e firma digitale e lo installa (richiede conferma UAC). Avviso: può interferire con anti-cheat come FACEIT.",
    pawnio_uninstall_tip: "Disattiva PawnIO nel daemon e avvia la disinstallazione ufficiale (richiede conferma UAC). Potrebbe servire un riavvio per scaricare completamente il driver.",
    pawnio_installing: "Download e installazione di PawnIO in corso…",
    pawnio_installing_pct: |p| format!("Download PawnIO… {p}%"),
    pawnio_uninstalling: "Disinstallazione di PawnIO in corso…",
    pawnio_uninstalling_wait: "Disattivazione di PawnIO nel daemon prima della disinstallazione…",
    pawnio_installed_ok: "PawnIO installato correttamente.",
    pawnio_installed_reboot: "PawnIO installato: riavvia Windows per completare l'attivazione.",
    pawnio_uninstalled_ok: "PawnIO disinstallato correttamente.",
    pawnio_uninstalled_reboot: "PawnIO disinstallato: riavvia Windows per scaricare il driver dalla memoria.",
    pawnio_action_failed: |e| format!("Operazione PawnIO non riuscita: {e}"),
    pawnio_uac_cancelled: "Richiesta di amministratore (UAC) annullata dall'utente.",
    pawnio_unsigned: "Firma digitale Authenticode non valida o assente; operazione annullata.",
    pawnio_publisher: |p| format!("Il setup è firmato da un editore inatteso ({p}); operazione annullata."),
    pawnio_hash_failed: "Verifica SHA-256 fallita; file scaricato scartato.",
    pawnio_not_found: "Programma di disinstallazione di PawnIO non trovato.",
    pawnio_release_unavailable: "Impossibile recuperare l'ultima release ufficiale di PawnIO.",
    pawnio_exit_code: |c| format!("Installer terminato con codice {c}."),
    sections: ["Aspetto", "Avvio e finestra", "Monitoraggio", "Servizio HWAX", "Diagnostica"],
    log_export: "Log di HWAX",
    log_export_sub: "In caso di problemi esporta il log in Documenti\\HWAX e allegalo alla segnalazione.",
    log_export_btn: "Esporta log",
    log_export_failed: |e| format!("esportazione log: {e}"),
    diag_copy: "Diagnostica sensori",
    diag_copy_sub: "Copia negli appunti versione, stato del servizio e valore di ogni sensore (nessun dato personale): incollalo nella segnalazione di un problema hardware.",
    diag_copy_btn: "Copia diagnostica",
    diag_copied: "Copiato negli appunti.",
    show_sensor_ids: "Mostra ID tecnici nei tooltip",
    show_sensor_ids_sub: "Mostra l'identificativo interno del sensore (es. gpu.0.load.core) nei tooltip, utile per Stream Deck o diagnostica.",
    open_app: "Apri HWAX",
    exit: "Esci",
    widget_tip: "Modalità widget (sempre in primo piano)",
    widget_tray: "Mini widget",
    widget_restore: "Ripristina finestra",
    widget_add: "Mostra nel widget",
    widget_remove: "Rimuovi dal widget",
    widget_full: "Massimo 6 sensori nel widget",
    widget_empty: "Clic destro su un sensore per aggiungerlo",
    tray_no_favorites: "Nessun preferito (★ su un sensore)",
    svc_fix_btn: "Avvia / ripara servizio",
    svc_fix_tip: "Avvia il servizio HWAX se è fermo o lo registra di nuovo se manca. Windows chiederà conferma di amministratore (UAC).",
    svc_fix_busy: "Operazione sul servizio HWAX in corso…",
    svc_started: "Servizio HWAX avviato: riconnessione…",
    svc_installed: "Servizio HWAX registrato e avviato: riconnessione…",
    svc_running: "Il servizio HWAX è già in esecuzione: nuovo tentativo di connessione…",
    svc_failed: |e| format!("Servizio HWAX: {e}"),
    svc_exit_code: |c| format!("comando terminato con codice {c}."),
    svc_daemon_missing: "hwax-daemon.exe non trovato in Programmi\\HWAX: riesegui il setup.",
};

pub static EN: Tr = Tr {
    automatic: "Automatic",
    all: "All",
    fav: "Favorites",
    fav_add: "Add to favorites",
    fav_remove: "Remove from favorites",
    hide_sensor: "Hide sensor",
    unhide_sensor: "Unhide sensor",
    show_hidden: "Show hidden sensors",
    hide_hidden: "Hide hidden sensors",
    show_hidden_n: |n| format!("Show hidden sensors ({n})"),
    hide_hidden_n: |n| format!("Hide hidden sensors ({n})"),
    hidden_count: |n| format!("· {n} hidden"),
    in_widget_tip: "Shown in mini widget",
    move_up: "Move up",
    move_down: "Move down",
    reset_group_order: "Reset group order",
    reset_sensor_order: "Reset sensor order",
    drag_reorder_tip: "Drag to reorder",
    system: "System",
    power: "Power",
    total_power: "Total Power (estimated)",
    network: "Network",
    motherboard: "Motherboard",
    battery: "Battery",
    search_hint: "Search sensors…",
    settings: "Settings",
    rec_start: "Record",
    rec_stop: "Stop",
    rec_tip: "Record all sensors to a CSV file (Documents\\HWAX)",
    open_folder: "Open folder",
    reset: "Reset",
    reset_tip: "Reset min, max and average",
    columns: ["SENSOR", "CURRENT", "MIN", "MAX", "AVG", "GRAPH"],
    n_sensors: |n| format!("{n} sensors"),
    connecting: "Connecting…",
    connected: "Connected",
    not_responding: "Service not responding",
    retry: |s| format!("Daemon unreachable, retrying in {s} s"),
    sensors_read: |n, r| format!("· {n} sensors · {r} read"),
    read_tip: "The daemon only polls visible sensors (open groups and active filters).",
    waiting_list: "Waiting for the sensor list…",
    connecting_daemon: "Connecting to the HWAX daemon…",
    usermode: "User-mode active: PawnIO not detected.",
    dismiss_banner: "Dismiss for this session",
    changelog_title: |v| format!("What's new in HWAX {v}"),
    changelog_close: "Close",
    changelog_items: &[
        "Security: the HWAX service now always lives in Program Files, protected from changes even if you chose another folder. Update recommended.",
        "Turning \"External access\" off always disconnects other apps right away; the PawnIO setup is accepted only from its publisher.",
        "\"Copy diagnostics\" (Settings > Diagnostics) now also tells which chips were found and why something is not read.",
        "Sensor names for some 2016-2021 ASRock and MSI boards. The total CPU clock is now called \"CPU Active Clock\".",
        "Horizontal mini widget with short tags (CPU, GPU, RAM…) and a click-through option to use it over games.",
        "Quick tray icon menu: icon value, widget orientation, click-through.",
        "\"Start / repair service\" button when the HWAX service does not respond.",
        "Sensors refresh by themselves after sleep and when devices are plugged in or removed.",
        "The main window reopens where you left it.",
        "Recent Intel CPUs (P-core/E-core), DDR5 temperatures on Intel, sensor names for many ASUS, ASRock, Gigabyte and MSI boards.",
        "AMD GPUs: memory temperature and fan %. Localized sensor names on Stream Deck too.",
    ],
    hidden_sensors: |l| format!("Hidden sensors: {l}."),
    hidden: ["CPU temperatures", "CPU power", "per-core clocks and power", "motherboard fans and voltages", "RAM temperatures"],
    reasons: [
        "disabled in settings (driver unloaded)",
        "disabled in settings; the driver stays loaded until Windows restarts",
        "disabled in settings; the driver is still in use by another app",
        "disabled in settings",
        "PawnIO driver not installed",
        "needs the HWAX service (administrator rights)",
        "PawnIO driver not running",
    ],
    update_available: |v| format!("HWAX {v} is available"),
    dl_pct: |p| format!("· downloading {p}%"),
    dl_verify: "· verifying and starting the installer…",
    dl_busy: "· downloading…",
    update_failed: |e| format!("Update failed: {e}."),
    install: "Install",
    install_tip: "Downloads the installer, verifies its SHA-256 and runs it (requires administrator confirmation).",
    download: "GitHub",
    start_failed: "could not start the download",
    temp_file: |e| format!("temporary file: {e}"),
    download_failed: |e| format!("download failed: {e}"),
    hash_failed: "SHA-256 check failed, file discarded",
    not_launched: "installer not started (administrator request declined?)",
    e_session: "session",
    e_connect: "connection",
    e_request: "request",
    e_unreachable: "server unreachable",
    e_http: "invalid HTTP response",
    e_read: "read interrupted",
    e_rejected: "data rejected or too large",
    closed: "connection closed by the daemon",
    bad_message: |e| format!("invalid message from the daemon: {e}"),
    bad_threshold: "invalid alert threshold",
    rec_err: |e| format!("recording: {e}"),
    no_documents: "Documents folder not found",
    save_labels: |e| format!("saving labels: {e}"),
    save_prefs: |e| format!("saving settings: {e}"),
    autostart_failed: |e| format!("start with Windows: {e}"),
    alert_warn_chip: |n, u| format!("warn > {n} {u}"),
    alert_crit_chip: |n, u| format!("crit > {n} {u}"),
    alert_warn_tip: "Highlights the value in amber and sends a warning notification when exceeded",
    alert_crit_tip: "Highlights the value in red and sends a priority critical notification when exceeded",
    alert_warn_hint: |u| format!("Warning (amber) above (in {u})"),
    alert_crit_hint: |u| format!("Critical (red) above (in {u})"),
    balloon_body: |d, t, u| format!("{d} — warning threshold {t} {u}"),
    alert_crit_body: |d, t, u| format!("{d} — CRITICAL threshold {t} {u}"),
    rename: "Rename…",
    restore: |o| format!("Restore \"{o}\""),
    alert_warn_above: "Warning threshold (amber)…",
    alert_crit_above: "Critical threshold (red)…",
    alert_remove_all: "Remove thresholds",
    interval: "Refresh interval",
    interval_sub: "How often the daemon samples sensor values.",
    refresh_tip: "Re-scan hardware sensors (F5)",
    refresh_busy: "Wait a few seconds before scanning again",
    chart_title: "Chart",
    chart_add: "Open in chart",
    chart_remove: "Remove from chart",
    chart_full: "Maximum 4 sensors in chart",
    chart_close: "Close chart",
    widget_opacity: "Mini widget opacity",
    widget_opacity_sub: "Transparency of the always-on-top compact window.",
    widget_layout: "Mini widget layout",
    widget_vertical: "Vertical",
    widget_horizontal: "Horizontal",
    widget_labels: "Labels in horizontal widget",
    widget_labels_sub: "Short tag before each value (CPU, GPU, RAM… or your custom name if short).",
    widget_click_through: "Click-through mini widget",
    widget_click_through_sub: "Clicks pass to the window below (e.g. games). Use the tray icon menu to leave the widget.",
    original_name: |o| format!("Original name: {o}"),
    hint_sensor: "Double-click to rename · right-click for more options",
    hint_group: "Click to collapse · right-click to rename",
    theme: "Theme",
    themes: ["Dark", "Light", "System"],
    language: "Language",
    close_to_tray: "Close to the notification area",
    close_to_tray_sub: "The close button hides HWAX next to the clock instead of exiting. To exit, use the icon's menu.",
    check_updates: "Check for updates",
    check_updates_sub: "Looks for new versions on GitHub at startup and every 24 hours. Never downloads or installs anything on its own.",
    notify_alerts: "Alert notifications",
    notify_alerts_sub: "Shows a Windows notification when a sensor exceeds its threshold (right-click a sensor → Warning threshold (amber)… or Critical threshold (red)…).",
    auto_record: "Record gaming sessions automatically",
    auto_record_sub: "Starts CSV at GPU ≥ 70% for 60 s and stops below 30% for 120 s. Never stops manual recordings.",
    autostart: "Start with Windows",
    autostart_sub: "Opens HWAX hidden next to the clock when you sign in to Windows.",
    tray_value: "Value in the icon",
    tray_auto: "Automatic (CPU / GPU temp / CPU load)",
    tray_none: "None (logo)",
    tray_value_sub: "Draws the value (integer, 0-999) in the icon next to the clock; amber/red color depending on the threshold.",
    daemon_down: "Daemon not connected",
    loading: "Loading…",
    external_access: "External access (Stream Deck and other apps)",
    external_access_sub: "Lets the Stream Deck plugin and other local apps read the sensors. The HWAX UI always works.",
    pawnio: "PawnIO driver (CPU and motherboard sensors)",
    pawnio_active: |d| format!("Active — {d}"),
    pawnio_inactive: |r| format!("Inactive — {r}"),
    pawnio_sub: "Turn it off before playing with anti-cheat software such as FACEIT: HWAX stops using the driver immediately, but Windows only unloads it from memory at the next restart. After the restart HWAX no longer loads it.",
    pawnio_manage_label: "PawnIO driver management",
    pawnio_manage_sub: "Install or remove PawnIO directly from HWAX.",
    pawnio_install_btn: "Install PawnIO",
    pawnio_uninstall_btn: "Uninstall PawnIO",
    pawnio_install_tip: "Downloads the official PawnIO release, verifies its SHA-256 and digital signature, and installs it (requires UAC confirmation). Warning: may conflict with anti-cheat software such as FACEIT.",
    pawnio_uninstall_tip: "Disables PawnIO in the daemon and runs the official uninstaller (requires UAC confirmation). A Windows restart may be required to fully unload the driver.",
    pawnio_installing: "Downloading and installing PawnIO…",
    pawnio_installing_pct: |p| format!("Downloading PawnIO… {p}%"),
    pawnio_uninstalling: "Uninstalling PawnIO…",
    pawnio_uninstalling_wait: "Disabling PawnIO in the daemon before uninstalling…",
    pawnio_installed_ok: "PawnIO installed successfully.",
    pawnio_installed_reboot: "PawnIO installed: restart Windows to finish activating it.",
    pawnio_uninstalled_ok: "PawnIO uninstalled successfully.",
    pawnio_uninstalled_reboot: "PawnIO uninstalled: restart Windows to unload the driver from memory.",
    pawnio_action_failed: |e| format!("PawnIO operation failed: {e}"),
    pawnio_uac_cancelled: "Administrator confirmation (UAC) was cancelled.",
    pawnio_unsigned: "Authenticode digital signature is missing or invalid; operation aborted.",
    pawnio_publisher: |p| format!("The setup is signed by an unexpected publisher ({p}); operation aborted."),
    pawnio_hash_failed: "SHA-256 verification failed; downloaded file discarded.",
    pawnio_not_found: "PawnIO uninstaller not found.",
    pawnio_release_unavailable: "Could not fetch the latest official PawnIO release.",
    pawnio_exit_code: |c| format!("Installer exited with code {c}."),
    sections: ["Appearance", "Startup and window", "Monitoring", "HWAX service", "Diagnostics"],
    log_export: "HWAX log",
    log_export_sub: "If something goes wrong, export the log to Documents\\HWAX and attach it to your report.",
    log_export_btn: "Export log",
    log_export_failed: |e| format!("log export: {e}"),
    diag_copy: "Sensor diagnostics",
    diag_copy_sub: "Copies the version, service status and every sensor value to the clipboard (no personal data): paste it into a hardware issue report.",
    diag_copy_btn: "Copy diagnostics",
    diag_copied: "Copied to the clipboard.",
    show_sensor_ids: "Show technical IDs in tooltips",
    show_sensor_ids_sub: "Shows the internal sensor identifier (e.g. gpu.0.load.core) in tooltips, useful for Stream Deck or diagnostics.",
    open_app: "Open HWAX",
    exit: "Exit",
    widget_tip: "Mini widget mode (always on top)",
    widget_tray: "Mini widget",
    widget_restore: "Restore window",
    widget_add: "Show in widget",
    widget_remove: "Remove from widget",
    widget_full: "Maximum 6 sensors in widget",
    widget_empty: "Right-click a sensor to add it",
    tray_no_favorites: "No favorites (★ a sensor)",
    svc_fix_btn: "Start / repair service",
    svc_fix_tip: "Starts the HWAX service if it is stopped, or registers it again if it is missing. Windows will ask for administrator approval (UAC).",
    svc_fix_busy: "Working on the HWAX service…",
    svc_started: "HWAX service started: reconnecting…",
    svc_installed: "HWAX service registered and started: reconnecting…",
    svc_running: "The HWAX service is already running: retrying the connection…",
    svc_failed: |e| format!("HWAX service: {e}"),
    svc_exit_code: |c| format!("command exited with code {c}."),
    svc_daemon_missing: "hwax-daemon.exe not found in Program Files\\HWAX: run the setup again.",
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn langid_mapping_and_complete_translations() {
        for (id, l) in [(0x0410, Lang::It), (0x0810, Lang::It), (0x0409, Lang::En), (0x0407, Lang::En), (0, Lang::En)] {
            assert_eq!(from_langid(id), l, "{id:#x}");
        }
        assert_eq!(Lang::ALL.map(|l| Lang::from_key(l.key())), Lang::ALL.map(Some));
        for t in [&IT, &EN] {
            let fixed = [
                t.automatic,
                t.all,
                t.system,
                t.power,
                t.total_power,
                t.search_hint,
                t.settings,
                t.rec_start,
                t.reset_tip,
                t.auto_record,
                t.auto_record_sub,
                t.usermode,
                t.dismiss_banner,
                t.changelog_close,
                t.download,
                t.tray_auto,
                t.install_tip,
                t.pawnio_sub,
                t.pawnio_manage_label,
                t.pawnio_manage_sub,
                t.pawnio_install_btn,
                t.pawnio_uninstall_btn,
                t.pawnio_install_tip,
                t.pawnio_uninstall_tip,
                t.pawnio_installing,
                t.pawnio_uninstalling,
                t.pawnio_uninstalling_wait,
                t.pawnio_installed_ok,
                t.pawnio_installed_reboot,
                t.pawnio_uninstalled_ok,
                t.pawnio_uninstalled_reboot,
                t.pawnio_uac_cancelled,
                t.pawnio_unsigned,
                t.pawnio_hash_failed,
                t.pawnio_not_found,
                t.pawnio_release_unavailable,
                t.open_app,
                t.exit,
                t.fav,
                t.fav_add,
                t.fav_remove,
                t.hide_sensor,
                t.unhide_sensor,
                t.show_hidden,
                t.hide_hidden,
                t.in_widget_tip,
                t.move_up,
                t.move_down,
                t.reset_group_order,
                t.reset_sensor_order,
                t.drag_reorder_tip,
                t.show_sensor_ids,
                t.show_sensor_ids_sub,
                t.diag_copy,
                t.diag_copy_sub,
                t.diag_copy_btn,
                t.diag_copied,
                t.alert_warn_above,
                t.alert_crit_above,
                t.alert_warn_tip,
                t.alert_crit_tip,
                t.alert_remove_all,
                t.interval,
                t.interval_sub,
                t.refresh_tip,
                t.refresh_busy,
                t.chart_title,
                t.chart_add,
                t.chart_remove,
                t.chart_full,
                t.chart_close,
                t.widget_opacity,
                t.widget_opacity_sub,
                t.widget_layout,
                t.widget_vertical,
                t.widget_horizontal,
                t.widget_labels,
                t.widget_labels_sub,
                t.widget_click_through,
                t.widget_click_through_sub,
                t.tray_no_favorites,
                t.svc_fix_btn,
                t.svc_fix_tip,
                t.svc_fix_busy,
                t.svc_started,
                t.svc_installed,
                t.svc_running,
                t.svc_daemon_missing,
            ];
            let lists = t.columns.iter().chain(&t.hidden).chain(&t.reasons).chain(&t.themes).chain(&fixed);
            assert!(lists.clone().all(|s| !s.is_empty()) && lists.count() > 30);
            assert_eq!(t.download, "GitHub");
            assert!(!t.changelog_items.is_empty() && t.changelog_items.iter().all(|s| !s.is_empty()));
            assert!(
                (t.update_available)("9.9.9").contains("9.9.9")
                    && (t.changelog_title)("0.5.1").contains("0.5.1")
                    && (t.balloon_body)("D", "T", "U").contains(['D', 'T', 'U'])
                    && (t.alert_crit_body)("D", "T", "U").contains(['D', 'T', 'U'])
                    && (t.alert_warn_chip)("75", "°C").contains("75")
                    && (t.alert_crit_chip)("90", "°C").contains("90")
                    && (t.alert_warn_hint)("°C").contains("°C")
                    && (t.alert_crit_hint)("°C").contains("°C")
                    && (t.hidden_count)(3).contains('3')
                    && (t.show_hidden_n)(3).contains('3')
                    && (t.hide_hidden_n)(3).contains('3')
                    && (t.pawnio_installing_pct)(42).contains("42")
                    && (t.pawnio_action_failed)("err").contains("err")
                    && (t.pawnio_exit_code)(1603).contains("1603")
                    && (t.pawnio_publisher)("Acme").contains("Acme")
                    && (t.svc_failed)("err").contains("err")
                    && (t.svc_exit_code)(1060).contains("1060")
            );
            assert_eq!(t.reason("PawnIO driver not running"), t.reasons[6]);
            assert_eq!(t.hidden("CPU Core Clocks (MSR)"), t.hidden[2]);
            for (id, name) in [
                ("ui.total_power", "Total Power (estimated)"),
                ("storage.0.temp", "Drive Temperature"),
                ("storage.0.read_mbps", "Read Rate"),
                ("storage.0.write_mbps", "Write Rate"),
                ("storage.0.written_gb", "Data Written"),
                ("storage.0.smart.realloc", "Reallocated Sectors"),
                ("storage.0.smart.pending", "Pending Sectors"),
                ("storage.0.smart.uncorrectable", "Uncorrectable Sectors"),
                ("storage.0.life", "Life Remaining"),
                ("storage.0.spare", "Available Spare"),
                ("storage.0.power_on_h", "Power-On Hours"),
                ("storage.0.unsafe_shutdowns", "Unsafe Shutdowns"),
                ("storage.0.media_errors", "Media Errors"),
                ("storage.0.crit_warn", "Critical Warning"),
                ("storage.0.active", "Disk Activity"),
                ("cpu.0.load.total", "CPU Total Load"),
                ("cpu.0.load.core.0", "CPU Thread #0 Load"),
                ("cpu.0.clock.base", "CPU Base Clock"),
                ("cpu.0.core.0.clock", "Core #0 Effective Clock"),
                ("cpu.0.core.0.power", "Core #0 Power"),
                ("cpu.0.core.0.temp", "Core #0 Temperature"),
                ("cpu.0.temp.tctl", "CPU Temperature (Tctl/Tdie)"),
                ("cpu.0.temp.ccd0", "CPU CCD1 Temperature"),
                ("cpu.0.temp.package", "CPU Package Temperature"),
                ("cpu.0.power.package", "CPU Package Power"),
                ("cpu.0.clock.effective", "CPU Active Clock"),
                ("cpu.0.throttle.thermal", "CPU Thermal Throttling"),
                ("cpu.0.throttle.power", "CPU Power Throttling"),
                ("gpu.0.temp.core", "GPU Core Temperature"),
                ("gpu.0.temp.hotspot", "GPU Hot Spot Temperature"),
                ("gpu.0.temp.memory", "GPU Memory Junction Temperature"),
                ("gpu.0.load.core", "GPU Core Load"),
                ("gpu.0.load.memory", "GPU Memory Controller Load"),
                ("gpu.0.vram.used_mb", "VRAM Used"),
                ("gpu.0.vram.total_mb", "VRAM Total"),
                ("gpu.0.clock.core", "GPU Core Clock"),
                ("gpu.0.clock.memory", "GPU Memory Clock"),
                ("gpu.0.power", "GPU Power"),
                ("gpu.0.power.percent", "GPU Power (% TDP)"),
                ("gpu.0.fan.0.rpm", "GPU Fan Speed"),
                ("gpu.0.fan.0.percent", "GPU Fan #0"),
                ("gpu.0.throttle.thermal", "GPU Thermal Throttling"),
                ("gpu.0.throttle.power", "GPU Power Throttling"),
                ("ram.0.load", "Memory Load"),
                ("ram.0.used_gb", "Memory Used"),
                ("ram.0.available_gb", "Memory Available"),
                ("ram.0.total_gb", "Memory Total"),
                ("ram.0.commit_load", "Memory Commit Load"),
                ("ram.0.committed_gb", "Memory Committed"),
                ("ram.0.dimm.0.temp", "DIMM #0 Temperature"),
                ("net.0.rx_kbps", "Download"),
                ("net.0.tx_kbps", "Upload"),
                ("net.0.rx_gb", "Session Downloaded"),
                ("net.0.tx_gb", "Session Uploaded"),
                ("battery.0.charge", "Battery Charge"),
                ("battery.0.ac", "AC Power"),
                ("battery.0.health", "Battery Health"),
                ("battery.0.power", "Battery Power"),
                ("battery.0.voltage", "Battery Voltage"),
                ("battery.0.remaining_h", "Battery Remaining"),
                ("mb.0.volt.0", "Vcore"),
                ("mb.0.volt.1", "+12V"),
                ("mb.0.volt.2", "+5V"),
                ("mb.0.volt.3", "+3.3V"),
                ("mb.0.volt.4", "CPU NB/SoC"),
                ("mb.0.volt.5", "CPU VDDIO"),
                ("mb.0.volt.6", "Voltage #1"),
                ("mb.0.volt.3VSB", "3VSB"),
                ("mb.0.volt.VBAT", "VBAT"),
                ("mb.0.temp.0", "MOS Temperature"),
                ("mb.0.temp.1", "Chipset A Temperature"),
                ("mb.0.temp.2", "M.2 Temperature"),
                ("mb.0.temp.3", "CPU Temperature"),
                ("mb.0.temp.4", "System Temperature"),
                ("mb.0.temp.5", "Temperature #1"),
                ("mb.0.fan.0", "Pump Fan"),
                ("mb.0.fan.1", "CPU Fan"),
                ("mb.0.fan.2", "System Fan 1"),
            ] {
                assert!(t.sensor_desc(id, name).is_some_and(|s| !s.is_empty()), "missing desc for {id} ({name})");
            }
            assert!(t.sensor_desc("unknown.0.metric", "Unknown").is_none());
        }
        assert_ne!(IT.settings, EN.settings);
        assert_ne!(IT.sensor_desc("cpu.0.temp.tctl", "Tctl"), EN.sensor_desc("cpu.0.temp.tctl", "Tctl"));
        assert_ne!(IT.alert_warn_tip, EN.alert_warn_tip);
        assert_ne!(IT.alert_crit_tip, EN.alert_crit_tip);
        assert_ne!(IT.alert_warn_above, IT.alert_crit_above);
        assert_ne!(EN.alert_warn_above, EN.alert_crit_above);
    }

    #[test]
    fn sensor_name_and_series_label_translations() {
        // Static + dynamic IT translations
        for (raw, expected_it) in [
            ("CPU Total Load", "Carico totale CPU"),
            ("CPU Base Clock", "Frequenza base CPU"),
            ("CPU Active Clock", "Frequenza attiva CPU"),
            ("CPU Temperature (Tctl/Tdie)", "Temperatura CPU (Tctl/Tdie)"),
            ("CPU Package Temperature", "Temperatura package CPU"),
            ("CPU Package Power", "Potenza package CPU"),
            ("CPU Thermal Throttling", "Throttling termico CPU"),
            ("CPU Power Throttling", "Throttling potenza CPU"),
            ("CPU Thread #12 Load", "Carico thread CPU #12"),
            ("CPU CCD2 Temperature", "Temperatura CPU CCD2"),
            ("Core #3 Effective Clock", "Core #3 — Frequenza effettiva"),
            ("Core #3 Clock", "Core #3 — Frequenza"),
            ("Core #3 Power", "Core #3 — Potenza"),
            ("Core #3 Temperature", "Core #3 — Temperatura"),
            ("P-Core #0 Effective Clock", "P-Core #0 — Frequenza effettiva"),
            ("E-Core #12 Temperature", "E-Core #12 — Temperatura"),
            ("CPU Cores Power", "Potenza core CPU"),
            ("CPU Graphics Power", "Potenza grafica integrata CPU"),
            ("CPU Memory Power", "Potenza memoria CPU"),
            ("GPU Core Temperature", "Temperatura core GPU"),
            ("GPU Hot Spot Temperature", "Temperatura Hot Spot GPU"),
            ("GPU Memory Junction Temperature", "Temperatura memoria GPU"),
            ("GPU Core Load", "Carico core GPU"),
            ("GPU Memory Controller Load", "Carico controller memoria GPU"),
            ("VRAM Used", "VRAM utilizzata"),
            ("VRAM Total", "VRAM totale"),
            ("GPU Core Clock", "Frequenza core GPU"),
            ("GPU Memory Clock", "Frequenza memoria GPU"),
            ("GPU Power", "Potenza GPU"),
            ("GPU Power (% TDP)", "Potenza GPU (% TDP)"),
            ("GPU Fan Speed", "Velocità ventola GPU"),
            ("GPU Thermal Throttling", "Throttling termico GPU"),
            ("GPU Power Throttling", "Throttling potenza GPU"),
            ("GPU Fan #1 Speed", "Velocità ventola GPU #1"),
            ("GPU Fan #1", "Ventola GPU #1"),
            ("Memory Load", "Utilizzo memoria"),
            ("Memory Used", "Memoria utilizzata"),
            ("Memory Available", "Memoria disponibile"),
            ("Memory Total", "Memoria totale"),
            ("Memory Commit Load", "Utilizzo memoria virtuale"),
            ("Memory Committed", "Memoria virtuale impegnata"),
            ("DIMM 2 Temperature", "Temperatura DIMM 2"),
            ("DIMM #1 Temperature", "Temperatura DIMM #1"),
            ("Drive Temperature", "Temperatura disco"),
            ("Read Rate", "Velocità lettura"),
            ("Write Rate", "Velocità scrittura"),
            ("Disk Activity", "Attività disco"),
            ("Critical Warning", "Avviso critico SMART"),
            ("Available Spare", "Blocchi di riserva"),
            ("Life Remaining", "Vita residua SSD"),
            ("Data Written", "Dati scritti"),
            ("Power-On Hours", "Ore di accensione"),
            ("Unsafe Shutdowns", "Spegnimenti improvvisi"),
            ("Media Errors", "Errori supporto"),
            ("Reallocated Sectors", "Settori riallocati"),
            ("Pending Sectors", "Settori pendenti"),
            ("Uncorrectable Sectors", "Settori non correggibili"),
            ("Download", "Download"),
            ("Upload", "Upload"),
            ("Session Downloaded", "Scaricati (sessione)"),
            ("Session Uploaded", "Caricati (sessione)"),
            ("Battery Charge", "Carica batteria"),
            ("AC Power", "Alimentazione esterna (AC)"),
            ("Battery Remaining", "Autonomia residua"),
            ("Battery Health", "Salute batteria"),
            ("Battery Power", "Potenza batteria"),
            ("Battery Voltage", "Tensione batteria"),
            ("CPU Temperature", "Temperatura CPU"),
            ("System Temperature", "Temperatura sistema"),
            ("MOS Temperature", "Temperatura MOS"),
            ("VR Temperature", "Temperatura VRM"),
            ("Chipset A Temperature", "Temperatura Chipset A"),
            ("Chipset B Temperature", "Temperatura Chipset B"),
            ("M.2 Temperature", "Temperatura M.2"),
            ("System (SYSTIN)", "Sistema (SYSTIN)"),
            ("CPU (CPUTIN)", "CPU (CPUTIN)"),
            ("Temperature #4", "Temperatura #4"),
            ("CPU Fan", "Ventola CPU"),
            ("Pump Fan", "Ventola pompa"),
            ("System Fan 3", "Ventola sistema 3"),
            ("Fan 2", "Ventola 2"),
            ("Voltage #2", "Tensione #2"),
        ] {
            assert_eq!(IT.sensor_name("id", raw).as_ref(), expected_it, "IT {raw}");
            let en = EN.sensor_name("id", raw);
            assert!(matches!(en, Cow::Borrowed(_)), "EN should borrow {raw}");
            assert_eq!(en.as_ref(), raw);
        }
        // Electrical rails & unknown names stay unchanged (borrowed)
        for rail in [
            "Vcore",
            "+12V",
            "+5V",
            "+3.3V",
            "3VSB",
            "VBAT",
            "CPU NB/SoC",
            "CPU VDDIO",
            "+3.3V (3VCC)",
            "AVSB",
            "Custom Mystery Sensor",
        ] {
            let it = IT.sensor_name("mb.0.volt.0", rail);
            assert!(matches!(it, Cow::Borrowed(_)), "rail should borrow {rail}");
            assert_eq!(it.as_ref(), rail);
        }
        // Per-board motherboard labels (only for mb.* ids)
        for (raw, expected_it) in [
            ("Motherboard Temperature", "Temperatura scheda madre"),
            ("CPU Core Temperature", "Temperatura core CPU"),
            ("VRM Temperature", "Temperatura VRM"),
            ("PCIe x16 Temperature", "Temperatura PCIe x16"),
            ("System #2 Temperature", "Temperatura sistema #2"),
            ("Thermistor Sensor #3 Temperature", "Temperatura termistore #3"),
            ("System (SYSTIN) Temperature", "Temperatura sistema (SYSTIN)"),
            ("CPU Temperature", "Temperatura CPU"),
            ("Temperature #3", "Temperatura #3"),
            ("Chassis Fan #2", "Ventola case #2"),
            ("System Fan #4 / Pump", "Ventola sistema #4 / Pompa"),
            ("CPU Optional Fan", "Ventola CPU opzionale"),
            ("AIO Pump", "Pompa AIO"),
            ("CMOS Battery", "Batteria CMOS"),
            ("+3V Standby", "+3V Standby"),
        ] {
            assert_eq!(IT.sensor_name("mb.0.temp.n2", raw).as_ref(), expected_it, "IT {raw}");
            assert_eq!(EN.sensor_name("mb.0.temp.n2", raw).as_ref(), raw);
        }
        assert_eq!(IT.sensor_name("gpu.0.x", "Motherboard Temperature").as_ref(), "Motherboard Temperature");
        assert_eq!(IT.sensor_name("mb.0.fan.1", "Chassis Fan #x").as_ref(), "Chassis Fan #x");
        // Non-numeric tokens do not trigger dynamic rules
        assert_eq!(IT.sensor_name("x", "Fan foo").as_ref(), "Fan foo");
        assert_eq!(IT.sensor_name("x", "DIMM abc Temperature").as_ref(), "DIMM abc Temperature");
        // Series labels
        for (raw, expected_it) in [
            ("CPU Thread Load", "Carico thread CPU"),
            ("Core Effective Clock", "Frequenza effettiva core"),
            ("Core Clock", "Frequenza core"),
            ("Core Power", "Potenza core"),
            ("Core Temperature", "Temperatura core"),
            ("P-Core Temperature", "Temperatura P-Core"),
            ("E-Core Effective Clock", "Frequenza effettiva E-Core"),
            ("GPU Fan", "Ventola GPU"),
            ("GPU Fan Speed", "Velocità ventola GPU"),
            ("Temperature", "Temperature"),
            ("Voltage", "Tensioni"),
            ("Unknown Series", "Unknown Series"),
        ] {
            assert_eq!(IT.series_label(raw), expected_it, "IT series {raw}");
            assert_eq!(EN.series_label(raw), raw, "EN series {raw}");
        }
    }
}
