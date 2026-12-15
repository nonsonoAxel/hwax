use hwax_protocol::DaemonSettings;
use std::fs;
use std::path::PathBuf;
use tracing::warn;

/// `%ProgramData%\HWAX`: logs and settings (written by the LocalSystem service).
pub fn data_dir() -> PathBuf {
    std::env::var_os("ProgramData").map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from).join("HWAX")
}

fn path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn load() -> DaemonSettings {
    fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn save(s: &DaemonSettings) {
    let p = path();
    let tmp = p.with_extension("json.tmp");
    let res = fs::create_dir_all(data_dir())
        .and_then(|()| fs::write(&tmp, serde_json::to_vec_pretty(s).unwrap_or_default()))
        .and_then(|()| fs::rename(&tmp, &p));
    if let Err(e) = res {
        warn!(error = %e, path = %p.display(), "settings not saved (kept in memory)");
    }
}
