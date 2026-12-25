//! CSV recording: one row per daemon tick in `Documents\HWAX\hwax-<date>-<time>.csv` (UTF-8 BOM, CRLF).
//! Separator and decimal mark follow the Windows regional settings, so Excel opens the file directly.
use crate::model::format_parts;
use crate::tr::tr;
use core::ffi::c_void;
use core::mem::zeroed;
use core::ptr::null_mut;
use hwax_protocol::{SensorDescriptor, SensorId};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, ErrorKind, Write};
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows_sys::Win32::Globalization::{GetLocaleInfoEx, GetUserDefaultLocaleName, LOCALE_SDECIMAL, LOCALE_SLIST};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;
use windows_sys::Win32::UI::Shell::{FOLDERID_Documents, SHGetKnownFolderPath};

const FLUSH_EVERY: Duration = Duration::from_secs(3);

pub struct Recorder {
    w: BufWriter<File>,
    cols: Vec<SensorId>,
    sep: char,
    dec: char,
    flushed: Instant,
    pub since: Instant,
    pub path: PathBuf,
}

pub fn documents() -> Option<PathBuf> {
    let mut p: *mut u16 = null_mut();
    // SAFETY: on success `p` is a NUL-terminated wide string owned by us until `CoTaskMemFree`.
    unsafe {
        if SHGetKnownFolderPath(&FOLDERID_Documents, 0, null_mut(), &mut p) < 0 {
            CoTaskMemFree(p as *const c_void);
            return None;
        }
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        let dir = PathBuf::from(std::ffi::OsString::from_wide(core::slice::from_raw_parts(p, len)));
        CoTaskMemFree(p as *const c_void);
        Some(dir)
    }
}

fn locale_char(kind: u32, default: char) -> char {
    let (mut name, mut buf) = ([0u16; 85], [0u16; 8]);
    // SAFETY: buffers are valid for the lengths passed.
    let n = unsafe {
        if GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) == 0 {
            return default;
        }
        GetLocaleInfoEx(name.as_ptr(), kind, buf.as_mut_ptr(), buf.len() as i32)
    };
    if n <= 0 {
        return default;
    }
    char::decode_utf16(buf).next().and_then(Result::ok).filter(|c| *c != '\0').unwrap_or(default)
}

pub fn local_time() -> [u16; 7] {
    // SAFETY: plain-old-data struct, all-zero is valid and `GetLocalTime` fills it.
    let t = unsafe {
        let mut t = zeroed();
        GetLocalTime(&mut t);
        t
    };
    [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds]
}

pub fn csv_field(s: &str, sep: char) -> String {
    // Device names come from hardware (e.g. a USB drive model string): never let Excel read them as a formula.
    if s.trim_start().starts_with(['=', '+', '-', '@', '\t', '\r']) {
        return csv_field(&format!("'{s}"), sep);
    }
    if s.contains([sep, '"', '\r', '\n']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_owned()
    }
}

/// `None` when the tick carries none of the recorded sensors; missing sensors are empty cells.
fn fmt_row(ts: &str, cols: &[SensorId], values: &BTreeMap<SensorId, f64>, sep: char, dec: char) -> Option<String> {
    let mut line = ts.to_owned();
    let mut any = false;
    for id in cols {
        line.push(sep);
        if let Some(v) = values.get(id).filter(|v| v.is_finite()) {
            any = true;
            let t = format!("{v:.3}");
            line.push_str(&if dec == '.' { t } else { t.replace('.', &dec.to_string()) });
        }
    }
    line.push_str("\r\n");
    any.then_some(line)
}

/// `<stem>.csv`, or `<stem>-2.csv`, `-3`… when taken (two recordings within a second): never an existing file.
fn create_free(dir: &Path, stem: &str) -> std::io::Result<(File, PathBuf)> {
    let mut n = 1;
    loop {
        let path = dir.join(if n == 1 { format!("{stem}.csv") } else { format!("{stem}-{n}.csv") });
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => return Ok((f, path)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists && n < 100 => n += 1,
            Err(e) => return Err(e),
        }
    }
}

impl Recorder {
    /// Columns are fixed at start, in the given order.
    pub fn start<'a>(sensors: impl Iterator<Item = &'a SensorDescriptor>) -> Result<Recorder, String> {
        let dir = documents().ok_or_else(|| (tr().rec_err)(tr().no_documents))?.join("HWAX");
        Recorder::start_in(&dir, sensors)
    }

    fn start_in<'a>(dir: &Path, sensors: impl Iterator<Item = &'a SensorDescriptor>) -> Result<Recorder, String> {
        let err = |e: std::io::Error| (tr().rec_err)(&e.to_string());
        std::fs::create_dir_all(dir).map_err(err)?;
        let [y, mo, d, h, mi, s, _] = local_time();
        let (file, path) = create_free(dir, &format!("hwax-{y:04}{mo:02}{d:02}-{h:02}{mi:02}{s:02}")).map_err(err)?;
        let (dec, mut sep) = (locale_char(LOCALE_SDECIMAL, '.'), locale_char(LOCALE_SLIST, ','));
        if !matches!(sep, ',' | ';') || sep == dec {
            sep = ';';
        }
        let (mut cols, mut head) = (Vec::new(), String::from("\u{feff}Timestamp"));
        for d in sensors {
            head.push(sep);
            head.push_str(&csv_field(&format!("{} / {} [{}]", d.device, d.name, format_parts(0.0, d.unit).1), sep));
            cols.push(d.id.clone());
        }
        head.push_str("\r\n");
        let mut w = BufWriter::new(file);
        w.write_all(head.as_bytes()).map_err(err)?;
        let now = Instant::now();
        Ok(Recorder { w, cols, sep, dec, flushed: now, since: now, path })
    }

    pub fn row(&mut self, values: &BTreeMap<SensorId, f64>) -> std::io::Result<()> {
        let [y, mo, d, h, mi, s, ms] = local_time();
        let ts = format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02}.{ms:03}");
        if let Some(line) = fmt_row(&ts, &self.cols, values, self.sep, self.dec) {
            self.w.write_all(line.as_bytes())?;
        }
        if self.flushed.elapsed() >= FLUSH_EVERY {
            self.flushed = Instant::now();
            self.w.flush()?;
        }
        Ok(())
    }

    /// Writes out rows buffered for `FLUSH_EVERY` even if no more rows come; `Some` = call again after that long.
    pub fn flush_due(&mut self, now: Instant) -> std::io::Result<Option<Duration>> {
        if self.w.buffer().is_empty() {
            return Ok(None);
        }
        let left = FLUSH_EVERY.saturating_sub(now.saturating_duration_since(self.flushed));
        if !left.is_zero() {
            return Ok(Some(left));
        }
        self.flushed = now;
        self.w.flush()?;
        Ok(None)
    }

    pub fn finish(mut self) -> std::io::Result<PathBuf> {
        self.w.flush()?;
        Ok(self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_recording_in_the_same_second_gets_its_own_file() {
        let dir = std::env::temp_dir().join(format!("hwax-test-rec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (_, first) = create_free(&dir, "hwax-x").unwrap();
        std::fs::write(&first, "kept").unwrap();
        let (_, second) = create_free(&dir, "hwax-x").unwrap();
        let (_, third) = create_free(&dir, "hwax-x").unwrap();
        assert_eq!([second, third], [dir.join("hwax-x-2.csv"), dir.join("hwax-x-3.csv")]);
        assert_eq!(std::fs::read_to_string(first).unwrap(), "kept");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn buffered_rows_reach_the_disk_without_further_rows() {
        let dir = std::env::temp_dir().join(format!("hwax-test-flush-{}", std::process::id()));
        let d = SensorDescriptor {
            id: "a".into(),
            device: "Dev".into(),
            name: "S".into(),
            category: hwax_protocol::SensorCategory::Cpu,
            unit: hwax_protocol::SensorUnit::Percent,
            min_expected: 0.0,
            max_expected: 100.0,
        };
        let mut r = Recorder::start_in(&dir, std::iter::once(&d)).unwrap();
        r.row(&[("a".to_string(), 7.0)].into()).unwrap();
        assert_eq!(std::fs::metadata(&r.path).unwrap().len(), 0);
        let now = Instant::now();
        assert!(r.flush_due(now).unwrap().is_some_and(|left| left <= FLUSH_EVERY));
        assert_eq!(r.flush_due(now + FLUSH_EVERY).unwrap(), None);
        assert!(std::fs::read_to_string(&r.path).unwrap().contains("000\r\n"));
        r.finish().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn csv_escaping_and_rows() {
        assert_eq!(csv_field("CPU / Load [%]", ','), "CPU / Load [%]");
        assert_eq!(csv_field("a,b \"x\"", ','), "\"a,b \"\"x\"\"\"");
        assert_eq!(csv_field("a;b", ','), "a;b");
        assert_eq!(csv_field("a;b", ';'), "\"a;b\"");
        assert_eq!(csv_field("l1\nl2", ';'), "\"l1\nl2\"");
        assert_eq!(csv_field("=HYPERLINK(1)", ','), "'=HYPERLINK(1)");
        assert_eq!(csv_field("-x;y", ';'), "\"'-x;y\"");
        let cols: Vec<SensorId> = ["a", "b", "c"].map(String::from).to_vec();
        let vals: BTreeMap<SensorId, f64> = [("a".to_string(), 1.5), ("c".to_string(), f64::NAN), ("z".to_string(), 9.0)].into();
        assert_eq!(fmt_row("T", &cols, &vals, ';', ',').as_deref(), Some("T;1,500;;\r\n"));
        assert_eq!(fmt_row("T", &cols, &BTreeMap::new(), ',', '.'), None);
    }
}
