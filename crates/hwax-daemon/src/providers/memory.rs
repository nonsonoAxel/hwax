use super::{desc, GIB};
use crate::provider::{HardwareProvider, Readings};
use anyhow::{Context, Result};
use hwax_protocol::{SensorCategory::Memory as Cat, SensorDescriptor, SensorId, SensorUnit};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

pub struct Memory;

fn status() -> Option<MEMORYSTATUSEX> {
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0 && m.ullTotalPhys > 0).then_some(m)
}

/// Shared group name so DIMM temperatures sit under the same RAM device as load/usage.
pub(super) fn device(total_gb: f64) -> String {
    format!("System RAM ({total_gb:.0} GB)")
}

pub(super) fn status_device() -> String {
    device(status().map_or(0.0, |m| m.ullTotalPhys as f64 / GIB))
}

/// Returns (commit_load_pct, committed_gb, total_commit_gb) if total_page_file > 0.
fn commit_metrics(total_page_file: u64, avail_page_file: u64) -> Option<(f64, f64, f64)> {
    if total_page_file == 0 {
        return None;
    }
    let committed = total_page_file.saturating_sub(avail_page_file);
    let total_commit_gb = total_page_file as f64 / GIB;
    let committed_gb = committed as f64 / GIB;
    let load = committed as f64 / total_page_file as f64 * 100.0;
    Some((load, committed_gb, total_commit_gb))
}

impl HardwareProvider for Memory {
    fn name(&self) -> &'static str {
        "memory"
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        let m = status().context("GlobalMemoryStatusEx failed")?;
        let total = m.ullTotalPhys as f64 / GIB;
        let dev = device(total);
        let mut out = vec![
            desc("ram.0.load".into(), &dev, "Memory Load", Cat, SensorUnit::Percent, 0.0, 100.0),
            desc("ram.0.used_gb".into(), &dev, "Memory Used", Cat, SensorUnit::Gigabyte, 0.0, total),
            desc("ram.0.available_gb".into(), &dev, "Memory Available", Cat, SensorUnit::Gigabyte, 0.0, total),
        ];
        if let Some((_, _, total_commit_gb)) = commit_metrics(m.ullTotalPageFile, m.ullAvailPageFile) {
            out.push(desc("ram.0.commit_load".into(), &dev, "Memory Commit Load", Cat, SensorUnit::Percent, 0.0, 100.0));
            out.push(desc(
                "ram.0.committed_gb".into(),
                &dev,
                "Memory Committed",
                Cat,
                SensorUnit::Gigabyte,
                0.0,
                total_commit_gb,
            ));
        }
        Ok(out)
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let Some(m) = status() else { return Readings::new() };
        let (total, avail) = (m.ullTotalPhys as f64, m.ullAvailPhys as f64);
        let commit = commit_metrics(m.ullTotalPageFile, m.ullAvailPageFile);
        requested
            .iter()
            .filter_map(|id| {
                let v = match id.as_str() {
                    "ram.0.load" => (total - avail) / total * 100.0,
                    "ram.0.used_gb" => (total - avail) / GIB,
                    "ram.0.available_gb" => avail / GIB,
                    "ram.0.commit_load" => commit?.0,
                    "ram.0.committed_gb" => commit?.1,
                    _ => return None,
                };
                Some((id.clone(), v))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commit_metrics_guards_zero_and_saturates() {
        assert_eq!(commit_metrics(0, 0), None);
        assert_eq!(commit_metrics(0, 1024), None);

        let total = 32 * 1024 * 1024 * 1024u64;
        let avail = 24 * 1024 * 1024 * 1024u64;
        let (load, committed_gb, total_gb) = commit_metrics(total, avail).unwrap();
        assert!((load - 25.0).abs() < 1e-9);
        assert!((committed_gb - 8.0).abs() < 1e-9);
        assert!((total_gb - 32.0).abs() < 1e-9);

        // avail > total should saturate to 0 instead of underflowing.
        let (load, committed_gb, total_gb) = commit_metrics(total, total + 4096).unwrap();
        assert_eq!(load, 0.0);
        assert_eq!(committed_gb, 0.0);
        assert!((total_gb - 32.0).abs() < 1e-9);
    }
}
