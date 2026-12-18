//! UI translations: `Tr` holds every user-visible string, `IT`/`EN` are its two instances, `tr()` the active one.
//! The active language is process-wide (worker threads format their errors with it too); `set` resolves `Lang::Auto` once.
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
    pub show_hidden_sub: &'static str,
    pub hidden_count: fn(usize) -> String,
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
    pub retry: fn(u64) -> String,
    pub sensors_read: fn(usize, usize) -> String,
    pub read_tip: &'static str,
    pub waiting_list: &'static str,
    pub connecting_daemon: &'static str,
    pub usermode: &'static str,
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
    pub alert_tip: &'static str,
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
    pub sections: [&'static str; 5],
    pub log_export: &'static str,
    pub log_export_sub: &'static str,
    pub log_export_btn: &'static str,
    pub log_export_failed: fn(&str) -> String,
    pub open_app: &'static str,
    pub exit: &'static str,
    pub widget_tip: &'static str,
    pub widget_tray: &'static str,
    pub widget_restore: &'static str,
    pub widget_add: &'static str,
    pub widget_remove: &'static str,
    pub widget_full: &'static str,
    pub widget_empty: &'static str,
}

fn contains_ci(haystack: &str, needle: &str) -> bool {
    let (h, n) = (haystack.as_bytes(), needle.as_bytes());
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

impl Tr {
    pub fn hidden<'a>(&self, s: &'a str) -> &'a str {
        HIDDEN_KEYS.iter().position(|k| k.contains(&s)).map_or(s, |i| self.hidden[i])
    }

    pub fn reason(&self, r: &str) -> String {
        REASON_KEYS.iter().position(|k| r.starts_with(k)).map_or_else(|| r.to_owned(), |i| self.reasons[i].to_owned())
    }

    /// Concise 1-line localized technical explanation for well-known sensor IDs (zero allocations).
    pub fn sensor_desc(&self, id: &str) -> Option<&'static str> {
        let en = std::ptr::eq(self, &EN);
        macro_rules! d {
            ($it:expr, $en:expr) => {
                return Some(if en { $en } else { $it })
            };
        }
        // Battery
        if id.starts_with("battery.") {
            if id.ends_with(".charge") {
                d!("Livello di carica attuale della batteria", "Current battery charge level");
            }
            if id.ends_with(".health") {
                d!("Capacità massima residua rispetto al nuovo", "Remaining full-charge capacity vs design");
            }
            if id.ends_with(".power") {
                d!("Potenza istantanea di carica o scarica", "Instantaneous charge or discharge rate");
            }
            if id.ends_with(".remaining_h") {
                d!("Autonomia stimata al consumo attuale", "Estimated remaining runtime at current draw");
            }
        }
        // Network
        if id.ends_with(".rx_gb") {
            d!("Totale dati ricevuti dall'avvio dell'interfaccia", "Total data received since interface start");
        }
        if id.ends_with(".tx_gb") {
            d!("Totale dati inviati dall'avvio dell'interfaccia", "Total data sent since interface start");
        }
        // Storage volumes
        if id.starts_with("storage.vol.") {
            if id.ends_with(".used_pct") {
                d!("Percentuale di spazio occupato sul volume", "Percentage of disk space used on this volume");
            }
            if id.ends_with(".used_gb") {
                d!("Spazio attualmente occupato sul volume", "Space currently used on this volume");
            }
            if id.ends_with(".free_gb") {
                d!("Spazio libero disponibile sul volume", "Free space available on this volume");
            }
        }
        // Storage SMART & activity
        if id.starts_with("storage.") {
            if id.ends_with(".active") {
                d!("Percentuale di tempo in cui il disco elabora I/O", "Percentage of time the drive is busy with I/O");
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
            if id.ends_with(".temp.hotspot") {
                d!("Punto più caldo interno al die della GPU", "Hottest internal junction point on the GPU die");
            }
            if id.ends_with(".temp.memory") {
                d!("Temperatura dei chip di memoria VRAM", "Temperature of the GPU VRAM memory chips");
            }
            if id.ends_with(".vram.used_mb") {
                d!("Memoria video attualmente allocata", "Video memory currently allocated");
            }
            if id.ends_with(".vram.total_mb") {
                d!("Capacità totale della memoria video dedicata", "Total capacity of dedicated video memory");
            }
            if id.ends_with(".power.percent") {
                d!("Consumo della GPU rispetto al limite TDP", "GPU power draw relative to its power limit");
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
            if id.ends_with(".clock.effective") {
                d!("Frequenza media effettiva considerando il riposo", "Average effective clock accounting for sleep states");
            }
            if id.ends_with(".throttle.thermal") {
                d!("Limitazione delle frequenze CPU per temperatura", "CPU clock throttling due to temperature");
            }
            if id.ends_with(".throttle.power") {
                d!("Limitazione delle frequenze CPU per limite TDP/corrente", "CPU clock throttling due to power/current limit");
            }
        }
        // RAM
        if id.starts_with("ram.") || contains_ci(id, "dimm") {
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
        // Motherboard voltages
        if contains_ci(id, "vcore") {
            d!("Tensione di alimentazione principale del processore", "Primary core supply voltage for the CPU");
        }
        if contains_ci(id, "3vsb") {
            d!("Linea di standby +3.3V sempre attiva a PC spento", "+3.3V standby rail active while powered off");
        }
        if contains_ci(id, "vbat") {
            d!("Tensione della batteria tampone CMOS (~3.0 V)", "CMOS backup coin-cell battery voltage (~3.0 V)");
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
    show_hidden_sub: "Rende visibili temporaneamente i sensori nascosti (dimmed) per poterli riattivare.",
    hidden_count: |n| format!("· {n} nascosti"),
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
    retry: |s| format!("Daemon non raggiungibile, nuovo tentativo tra {s} s"),
    sensors_read: |n, r| format!("· {n} sensori · {r} letti"),
    read_tip: "Il daemon interroga solo i sensori visibili (gruppi aperti e filtri attivi).",
    waiting_list: "In attesa della lista sensori…",
    connecting_daemon: "Connessione al daemon HWAX…",
    usermode: "Modalità User-Mode attiva: PawnIO non rilevato.",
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
    download: "Scarica",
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
    alert_tip: "Notifica quando il valore supera la soglia",
    alert_warn_hint: |u| format!("Avviso sopra (in {u})"),
    alert_crit_hint: |u| format!("Critico sopra (in {u})"),
    balloon_body: |d, t, u| format!("{d} — soglia avviso {t} {u}"),
    alert_crit_body: |d, t, u| format!("{d} — SOGLIA CRITICA {t} {u}"),
    rename: "Rinomina…",
    restore: |o| format!("Ripristina \"{o}\""),
    alert_warn_above: "Avvisami sopra…",
    alert_crit_above: "Soglia critica…",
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
    notify_alerts_sub: "Mostra una notifica di Windows quando un sensore supera la soglia impostata (clic destro su un sensore → Avvisami sopra…).",
    auto_record: "Registra automaticamente le sessioni di gioco",
    auto_record_sub: "Avvia il CSV con GPU ≥ 70% per 60 s e lo ferma sotto 30% per 120 s. Non ferma mai registrazioni manuali.",
    autostart: "Avvia con Windows",
    autostart_sub: "Apre HWAX nascosto vicino all'orologio quando accedi a Windows.",
    tray_value: "Valore nell'icona",
    tray_auto: "Automatico (temperatura CPU)",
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
    sections: ["Aspetto", "Avvio e finestra", "Monitoraggio", "Servizio HWAX", "Diagnostica"],
    log_export: "Log di HWAX",
    log_export_sub: "In caso di problemi esporta il log in Documenti\\HWAX e allegalo alla segnalazione.",
    log_export_btn: "Esporta log",
    log_export_failed: |e| format!("esportazione log: {e}"),
    open_app: "Apri HWAX",
    exit: "Esci",
    widget_tip: "Modalità widget (sempre in primo piano)",
    widget_tray: "Mini widget",
    widget_restore: "Ripristina finestra",
    widget_add: "Mostra nel widget",
    widget_remove: "Rimuovi dal widget",
    widget_full: "Massimo 6 sensori nel widget",
    widget_empty: "Clic destro su un sensore per aggiungerlo",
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
    show_hidden_sub: "Temporarily displays hidden sensors (dimmed) so you can restore them.",
    hidden_count: |n| format!("· {n} hidden"),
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
    retry: |s| format!("Daemon unreachable, retrying in {s} s"),
    sensors_read: |n, r| format!("· {n} sensors · {r} read"),
    read_tip: "The daemon only polls visible sensors (open groups and active filters).",
    waiting_list: "Waiting for the sensor list…",
    connecting_daemon: "Connecting to the HWAX daemon…",
    usermode: "User-mode active: PawnIO not detected.",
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
    download: "Download",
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
    alert_tip: "Notifies when the value exceeds the threshold",
    alert_warn_hint: |u| format!("Alert above (in {u})"),
    alert_crit_hint: |u| format!("Critical above (in {u})"),
    balloon_body: |d, t, u| format!("{d} — warning threshold {t} {u}"),
    alert_crit_body: |d, t, u| format!("{d} — CRITICAL threshold {t} {u}"),
    rename: "Rename…",
    restore: |o| format!("Restore \"{o}\""),
    alert_warn_above: "Alert above…",
    alert_crit_above: "Critical above…",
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
    notify_alerts_sub: "Shows a Windows notification when a sensor exceeds its threshold (right-click a sensor → Alert above…).",
    auto_record: "Record gaming sessions automatically",
    auto_record_sub: "Starts CSV at GPU ≥ 70% for 60 s and stops below 30% for 120 s. Never stops manual recordings.",
    autostart: "Start with Windows",
    autostart_sub: "Opens HWAX hidden next to the clock when you sign in to Windows.",
    tray_value: "Value in the icon",
    tray_auto: "Automatic (CPU temperature)",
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
    sections: ["Appearance", "Startup and window", "Monitoring", "HWAX service", "Diagnostics"],
    log_export: "HWAX log",
    log_export_sub: "If something goes wrong, export the log to Documents\\HWAX and attach it to your report.",
    log_export_btn: "Export log",
    log_export_failed: |e| format!("log export: {e}"),
    open_app: "Open HWAX",
    exit: "Exit",
    widget_tip: "Mini widget mode (always on top)",
    widget_tray: "Mini widget",
    widget_restore: "Restore window",
    widget_add: "Show in widget",
    widget_remove: "Remove from widget",
    widget_full: "Maximum 6 sensors in widget",
    widget_empty: "Right-click a sensor to add it",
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
                t.install_tip,
                t.pawnio_sub,
                t.open_app,
                t.exit,
                t.fav,
                t.fav_add,
                t.fav_remove,
                t.hide_sensor,
                t.unhide_sensor,
                t.show_hidden,
                t.show_hidden_sub,
                t.alert_warn_above,
                t.alert_crit_above,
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
            ];
            let lists = t.columns.iter().chain(&t.hidden).chain(&t.reasons).chain(&t.themes).chain(&fixed);
            assert!(lists.clone().all(|s| !s.is_empty()) && lists.count() > 30);
            assert!(
                (t.update_available)("9.9.9").contains("9.9.9")
                    && (t.balloon_body)("D", "T", "U").contains(['D', 'T', 'U'])
                    && (t.alert_crit_body)("D", "T", "U").contains(['D', 'T', 'U'])
                    && (t.alert_warn_chip)("75", "°C").contains("75")
                    && (t.alert_crit_chip)("90", "°C").contains("90")
                    && (t.alert_warn_hint)("°C").contains("°C")
                    && (t.alert_crit_hint)("°C").contains("°C")
                    && (t.hidden_count)(3).contains('3')
            );
            assert_eq!(t.reason("PawnIO driver not running"), t.reasons[6]);
            assert_eq!(t.hidden("CPU Core Clocks (MSR)"), t.hidden[2]);
            for id in [
                "storage.0.smart.realloc",
                "storage.0.smart.pending",
                "storage.0.smart.uncorrectable",
                "storage.0.life",
                "storage.0.spare",
                "storage.0.power_on_h",
                "storage.0.unsafe_shutdowns",
                "storage.0.media_errors",
                "storage.0.crit_warn",
                "storage.0.active",
                "storage.vol.C.used_pct",
                "storage.vol.C.used_gb",
                "storage.vol.C.free_gb",
                "cpu.0.temp.tctl",
                "cpu.0.temp.ccd0",
                "cpu.0.temp.package",
                "cpu.0.power.package",
                "cpu.0.clock.effective",
                "cpu.0.throttle.thermal",
                "cpu.0.throttle.power",
                "gpu.0.temp.hotspot",
                "gpu.0.temp.memory",
                "gpu.0.vram.used_mb",
                "gpu.0.vram.total_mb",
                "gpu.0.power.percent",
                "gpu.0.throttle.thermal",
                "gpu.0.throttle.power",
                "ram.0.commit_load",
                "ram.0.committed_gb",
                "ram.0.dimm.0.temp",
                "net.0.rx_gb",
                "net.0.tx_gb",
                "battery.0.charge",
                "battery.0.health",
                "battery.0.power",
                "battery.0.remaining_h",
                "mb.0.volt.VCORE",
                "mb.0.volt.3VSB",
                "mb.0.volt.VBAT",
            ] {
                assert!(t.sensor_desc(id).is_some_and(|s| !s.is_empty()), "missing desc for {id}");
            }
            assert!(t.sensor_desc("unknown.0.metric").is_none());
        }
        assert_ne!(IT.settings, EN.settings);
        assert_ne!(IT.sensor_desc("cpu.0.temp.tctl"), EN.sensor_desc("cpu.0.temp.tctl"));
    }
}
