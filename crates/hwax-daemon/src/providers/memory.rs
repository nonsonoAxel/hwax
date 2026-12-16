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

impl HardwareProvider for Memory {
    fn name(&self) -> &'static str {
        "memory"
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        let total = status().context("GlobalMemoryStatusEx failed")?.ullTotalPhys as f64 / GIB;
        let dev = device(total);
        Ok(vec![
            desc("ram.0.load".into(), &dev, "Memory Load", Cat, SensorUnit::Percent, 0.0, 100.0),
            desc("ram.0.used_gb".into(), &dev, "Memory Used", Cat, SensorUnit::Gigabyte, 0.0, total),
            desc("ram.0.available_gb".into(), &dev, "Memory Available", Cat, SensorUnit::Gigabyte, 0.0, total),
        ])
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let Some(m) = status() else { return Readings::new() };
        let (total, avail) = (m.ullTotalPhys as f64, m.ullAvailPhys as f64);
        requested
            .iter()
            .filter_map(|id| {
                let v = match id.as_str() {
                    "ram.0.load" => (total - avail) / total * 100.0,
                    "ram.0.used_gb" => (total - avail) / GIB,
                    "ram.0.available_gb" => avail / GIB,
                    _ => return None,
                };
                Some((id.clone(), v))
            })
            .collect()
    }
}
