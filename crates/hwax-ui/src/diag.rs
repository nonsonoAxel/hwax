//! Diagnostic log in the install folder: the UI appends to `logs\hwax-ui.log` (the installer grants Users modify on
//! `logs`), the service to `logs\service\hwax-daemon.log`. `export` bundles all of them into one file for bug reports.
use crate::record::{documents, local_time};
use crate::tr::tr;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::Mutex;

const ROTATE: u64 = 1 << 20;
const CAP: u64 = 4 << 20;
static FILE: Mutex<Option<File>> = Mutex::new(None);

pub fn dir() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("logs"))
}

/// Service logs first (the ProgramData pair is its fallback when the install-dir folder cannot be hardened), then the UI's.
fn files() -> Vec<PathBuf> {
    let Some(d) = dir() else { return Vec::new() };
    let data = std::env::var_os("ProgramData").map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from).join("HWAX");
    let pair = |dir: &PathBuf, name: &str| [dir.join(format!("{name}.old")), dir.join(name)];
    [pair(&d.join("service"), "hwax-daemon.log"), pair(&data, "hwax-daemon.log"), pair(&d, "hwax-ui.log")]
        .into_iter()
        .flatten()
        .filter(|p| p.exists())
        .collect()
}

fn stamp() -> String {
    let [y, mo, d, h, mi, s, ms] = local_time();
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}.{ms:03}")
}

/// Opens the log (rotating it past 1 MiB) and logs panics; without a writable `logs` folder logging is a no-op.
pub fn init() {
    if let Some(p) = dir().map(|d| d.join("hwax-ui.log")) {
        if fs::metadata(&p).is_ok_and(|m| m.len() > ROTATE) {
            let _ = fs::rename(&p, p.with_extension("log.old"));
        }
        let f = fs::create_dir_all(p.parent().unwrap_or(&p)).and_then(|()| OpenOptions::new().create(true).append(true).open(&p));
        *FILE.lock().unwrap_or_else(|e| e.into_inner()) = f.ok();
    }
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        write("PANIC", &info.to_string());
        prev(info);
    }));
    write("INFO", &format!("HWAX {} started", env!("CARGO_PKG_VERSION")));
}

pub fn write(level: &str, msg: &str) {
    let mut g = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(f) = g.as_mut() else { return };
    if f.metadata().is_ok_and(|m| m.len() > CAP) {
        return;
    }
    let _ = write!(f, "{} {level:5} {}\r\n", stamp(), msg.replace(['\r', '\n'], " "));
}

/// Writes `Documents\HWAX\hwax-log-<date>-<time>.txt` with every log file; returns its path.
pub fn export() -> Result<PathBuf, String> {
    let err = |e: std::io::Error| e.to_string();
    let out = documents().ok_or(tr().no_documents)?.join("HWAX");
    fs::create_dir_all(&out).map_err(err)?;
    let [y, mo, d, h, mi, s, _] = local_time();
    let out = out.join(format!("hwax-log-{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}.txt"));
    let mut w = BufWriter::new(File::create(&out).map_err(err)?);
    write!(w, "HWAX {} log export, {}\r\n", env!("CARGO_PKG_VERSION"), stamp()).map_err(err)?;
    for p in files() {
        write!(w, "\r\n===== {} =====\r\n", p.display()).map_err(err)?;
        match fs::read(&p) {
            Ok(b) => w.write_all(&b).map_err(err)?,
            Err(e) => write!(w, "({e})\r\n").map_err(err)?,
        }
    }
    w.flush().map_err(err)?;
    Ok(out)
}
