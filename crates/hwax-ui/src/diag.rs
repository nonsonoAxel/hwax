//! Diagnostic log: the UI appends to `logs\hwax-ui.log` in its install folder (the installer grants Users modify on
//! `logs`), the service to `Program Files\HWAX\service-logs\hwax-daemon.log`. `export` bundles all of them into one file
//! for bug reports.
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

/// Service logs first (the ProgramData pair is its fallback when its own folder cannot be hardened), then the UI's.
fn files() -> Vec<PathBuf> {
    let Some(d) = dir() else { return Vec::new() };
    let data = std::env::var_os("ProgramData").map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from).join("HWAX");
    let pair = |dir: &PathBuf, name: &str| [dir.join(format!("{name}.old")), dir.join(name)];
    let service = crate::svc::daemon_dir().unwrap_or_default().join("service-logs");
    [pair(&service, "hwax-daemon.log"), pair(&data, "hwax-daemon.log"), pair(&d, "hwax-ui.log")]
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

/// `10.0.<build>.<UBR> <display version>` from the registry; no user-specific data. `"unknown"` if unreadable.
pub fn windows_version() -> String {
    use std::ptr::null_mut;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(KEY);
    let text = |name: &str| {
        let name = wide(name);
        let mut buf = [0u16; 64];
        let mut bytes = std::mem::size_of_val(&buf) as u32;
        let rc = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null_mut(), buf.as_mut_ptr().cast(), &mut bytes)
        };
        let n = (bytes as usize / 2).saturating_sub(1).min(buf.len());
        (rc == 0).then(|| String::from_utf16_lossy(&buf[..n]))
    };
    let ubr = {
        let name = wide("UBR");
        let (mut v, mut bytes) = (0u32, 4u32);
        let rc = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, null_mut(), (&raw mut v).cast(), &mut bytes)
        };
        (rc == 0).then_some(v)
    };
    let Some(build) = text("CurrentBuildNumber") else { return "unknown".into() };
    let mut s = format!("10.0.{build}");
    if let Some(u) = ubr {
        s.push_str(&format!(".{u}"));
    }
    if let Some(v) = text("DisplayVersion") {
        s.push_str(&format!(" {v}"));
    }
    s
}

/// Plain-text report with the daemon's probe report and the sensor table of `hwax-daemon --dump` (columns sized to
/// their content), built from what the UI already received.
/// Sensors without a value render as `-`. Contains no user name, host name, path or serial number.
pub fn diagnostics_text(
    windows: &str,
    connection: &str,
    daemon_version: Option<&str>,
    kernel: Option<&hwax_protocol::KernelStatus>,
    probe: &[String],
    rows: &[(&hwax_protocol::SensorDescriptor, Option<f64>)],
) -> String {
    let mut s = format!("HWAX {} diagnostics\nWindows {windows}\n", env!("CARGO_PKG_VERSION"));
    s.push_str(&format!("Service: {connection}, version {}\n", daemon_version.unwrap_or("-")));
    match kernel {
        Some(k) => s.push_str(&format!("{k:?}\n")),
        None => s.push_str("kernel status unknown\n"),
    }
    for line in probe {
        s.push_str(line);
        s.push('\n');
    }
    let width = |f: fn(&hwax_protocol::SensorDescriptor) -> &str| rows.iter().map(|(d, _)| f(d).chars().count()).max().unwrap_or(0);
    let (id, device, name) = (width(|d| &d.id), width(|d| &d.device), width(|d| &d.name));
    for (d, v) in rows {
        let val = v.map_or_else(|| "-".into(), |x| format!("{x:.3} {:?}", d.unit));
        s.push_str(&format!("{:<id$} {:<device$} {:<name$} {val}\n", d.id, d.device, d.name));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::diagnostics_text;
    use hwax_protocol::{KernelStatus, SensorCategory, SensorDescriptor, SensorUnit};

    fn d(id: &str, name: &str, unit: SensorUnit) -> SensorDescriptor {
        SensorDescriptor {
            id: id.into(),
            device: "Dev".into(),
            name: name.into(),
            category: SensorCategory::Cpu,
            unit,
            min_expected: 0.0,
            max_expected: 100.0,
        }
    }

    #[test]
    fn windows_version_reads_build() {
        assert!(super::windows_version().starts_with("10.0."));
    }

    #[test]
    fn report_matches_dump_format_and_marks_missing_values() {
        let (a, b) = (d("cpu.0.temp", "CPU Temp", SensorUnit::Celsius), d("cpu.0.power", "CPU Power", SensorUnit::Watt));
        let k = KernelStatus::Active { driver: "pawnio".into() };
        let t = diagnostics_text("10.0.26100.1 24H2", "connected", Some("0.7.0"), Some(&k), &[], &[(&a, Some(45.0)), (&b, None)]);
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines[0], format!("HWAX {} diagnostics", env!("CARGO_PKG_VERSION")));
        assert_eq!(lines[1], "Windows 10.0.26100.1 24H2");
        assert_eq!(lines[2], "Service: connected, version 0.7.0");
        assert_eq!(lines[3], r#"Active { driver: "pawnio" }"#);
        assert_eq!(lines[4], "cpu.0.temp  Dev CPU Temp  45.000 Celsius");
        assert_eq!(lines[5], "cpu.0.power Dev CPU Power -");
        assert_eq!(lines.len(), 6);
        let none = diagnostics_text("unknown", "not connected", None, None, &[], &[]);
        assert!(none.contains("version -") && none.contains("kernel status unknown"));
    }

    #[test]
    fn probe_report_precedes_a_table_aligned_to_long_names() {
        let a = d("cpu.0.temp", "CPU Temp", SensorUnit::Celsius);
        let mut b = d("cpu.0.clock.effective", "CPU Active Clock", SensorUnit::Mhz);
        b.device = "AMD Ryzen 7 9800X3D 8-Core Processor".into();
        let probe = ["CPU: AuthenticAMD".to_string()];
        let t = diagnostics_text("unknown", "connected", None, None, &probe, &[(&a, Some(45.0)), (&b, Some(5.0))]);
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines[4], "CPU: AuthenticAMD");
        assert_eq!(lines[5].find("45.000"), lines[6].find("5.000 Mhz"));
        assert_eq!(lines[5].find("CPU Temp"), lines[6].find("CPU Active Clock"));
    }
}
