use super::pdh::{Counter, Query};
use super::{desc, wide, MIB};
use crate::provider::{HardwareProvider, Readings};
use anyhow::Result;
use hwax_protocol::{SensorCategory::Storage as Cat, SensorDescriptor, SensorId, SensorUnit as U};
use std::collections::BTreeMap;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use tracing::warn;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::Win32::System::Ioctl::*;
use windows_sys::Win32::System::IO::DeviceIoControl;

const MAX_DISKS: u32 = 32;
const TEMP_MIN_INTERVAL: Duration = Duration::from_millis(5000);
const HEALTH_MIN_INTERVAL: Duration = Duration::from_secs(60);
const HEALTH: [(&str, &str, U, f64); 3] = [
    ("life", "Life Remaining", U::Percent, 100.0),
    ("spare", "Available Spare", U::Percent, 100.0),
    ("written_gb", "Data Written", U::Gigabyte, 500_000.0),
];

struct Disk {
    handle: HANDLE,
    temp_cache: Option<(Instant, Option<f64>)>,
    health_cache: Option<(Instant, Option<[f64; 3]>)>,
}

impl Drop for Disk {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.handle) };
    }
}

struct IoQuery {
    q: Query,
    read: Counter,
    write: Counter,
}

#[derive(Default)]
pub struct Storage {
    disks: BTreeMap<u32, Disk>,
    io: Option<IoQuery>,
}

fn open_disk(n: u32) -> Option<HANDLE> {
    let path = wide(&format!(r"\\.\PhysicalDrive{n}"));
    // Zero access rights: enough for IOCTL_STORAGE_QUERY_PROPERTY, no admin needed.
    let h = unsafe {
        CreateFileW(path.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut())
    };
    (h != INVALID_HANDLE_VALUE && !h.is_null()).then_some(h)
}

fn query_property(h: HANDLE, prop: STORAGE_PROPERTY_ID, buf: &mut [u64]) -> usize {
    let q = STORAGE_PROPERTY_QUERY { PropertyId: prop, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
    let mut ret = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&q as *const STORAGE_PROPERTY_QUERY).cast(),
            size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            buf.as_mut_ptr().cast(),
            (buf.len() * 8) as u32,
            &mut ret,
            null_mut(),
        )
    };
    if ok == 0 {
        0
    } else {
        (ret as usize).min(buf.len() * 8)
    }
}

fn read_model(h: HANDLE) -> Option<String> {
    let mut buf = [0u64; 128];
    let len = query_property(h, StorageDeviceProperty, &mut buf);
    if len < size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
        return None;
    }
    let d = unsafe { &*buf.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>() };
    let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len) };
    let off = d.ProductIdOffset as usize;
    if off == 0 || off >= len {
        return None;
    }
    let s = &bytes[off..];
    let s = &s[..s.iter().position(|&b| b == 0).unwrap_or(s.len())];
    Some(String::from_utf8_lossy(s).trim().to_string()).filter(|s| !s.is_empty())
}

fn read_temp(h: HANDLE) -> Option<f64> {
    let mut buf = [0u64; 64];
    let len = query_property(h, StorageDeviceTemperatureProperty, &mut buf);
    if len < size_of::<STORAGE_TEMPERATURE_DATA_DESCRIPTOR>() {
        return None;
    }
    let d = unsafe { &*buf.as_ptr().cast::<STORAGE_TEMPERATURE_DATA_DESCRIPTOR>() };
    let t = d.TemperatureInfo[0].Temperature;
    (d.InfoCount > 0 && t > 0 && t < 150).then_some(f64::from(t))
}

/// NVMe SMART / Health log (page 0x02) via StorageDeviceProtocolSpecificProperty, ProtocolTypeNvme, NVMeDataTypeLogPage.
fn read_health(h: HANDLE) -> Option<[f64; 3]> {
    const HDR: usize = 8 + 40;
    const LEN: usize = HDR + 512;
    let mut buf = [0u64; LEN / 8];
    let b = unsafe { std::slice::from_raw_parts_mut(buf.as_mut_ptr().cast::<u8>(), LEN) };
    for (i, w) in [50u32, 0, 3, 2, 0x02, 0, 40, 512].iter().enumerate() {
        b[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    let mut ret = 0u32;
    let ok = unsafe {
        DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            b.as_ptr().cast(),
            LEN as u32,
            b.as_mut_ptr().cast(),
            LEN as u32,
            &mut ret,
            null_mut(),
        )
    };
    if ok == 0 || (ret as usize) < HDR + 64 {
        return None;
    }
    let off = 8 + u32::from_le_bytes(b[24..28].try_into().ok()?) as usize;
    parse_health(b[..(ret as usize).min(LEN)].get(off..off.checked_add(64)?)?)
}

fn parse_health(log: &[u8]) -> Option<[f64; 3]> {
    let (spare, used) = (log[3], log[5]);
    if spare > 100 {
        return None;
    }
    let units = u128::from_le_bytes(log[48..64].try_into().ok()?);
    Some([f64::from(100u8.saturating_sub(used)), f64::from(spare), units as f64 * 512_000.0 / 1e9])
}

/// PhysicalDisk instance names look like "0 C:" or "1 D: E:".
fn disk_index(instance: &str) -> Option<u32> {
    instance.split_whitespace().next()?.parse().ok()
}

fn io_query() -> Result<IoQuery> {
    let q = Query::open()?;
    let read = q.add(r"\PhysicalDisk(*)\Disk Read Bytes/sec")?;
    let write = q.add(r"\PhysicalDisk(*)\Disk Write Bytes/sec")?;
    q.collect();
    Ok(IoQuery { q, read, write })
}

impl HardwareProvider for Storage {
    fn name(&self) -> &'static str {
        "storage"
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        let mut models = BTreeMap::new();
        for n in 0..MAX_DISKS {
            let Some(h) = open_disk(n) else { continue };
            models.insert(n, read_model(h).unwrap_or_else(|| format!("Disk {n}")));
            let now = Instant::now();
            let temp = read_temp(h).map(|t| (now, Some(t)));
            let health = read_health(h).map(|v| (now, Some(v)));
            if temp.is_none() && health.is_none() {
                unsafe { CloseHandle(h) };
                continue;
            }
            self.disks.insert(n, Disk { handle: h, temp_cache: temp, health_cache: health });
        }
        let mut out = Vec::new();
        for (&n, d) in &self.disks {
            if d.temp_cache.is_some() {
                out.push(desc(
                    format!("storage.{n}.temp"),
                    &models[&n],
                    "Drive Temperature",
                    Cat,
                    U::Celsius,
                    20.0,
                    85.0,
                ));
            }
            if d.health_cache.is_some() {
                for (key, name, unit, hi) in HEALTH {
                    out.push(desc(format!("storage.{n}.{key}"), &models[&n], name, Cat, unit, 0.0, hi));
                }
            }
        }
        match io_query() {
            Ok(io) => {
                let mut idx: Vec<u32> = io.read.instances().iter().filter_map(|n| disk_index(n)).collect();
                idx.sort_unstable();
                idx.dedup();
                for n in idx {
                    let dev = models.get(&n).cloned().unwrap_or_else(|| format!("Disk {n}"));
                    out.push(desc(format!("storage.{n}.read_mbps"), &dev, "Read Rate", Cat, U::Mbps, 0.0, 7000.0));
                    out.push(desc(format!("storage.{n}.write_mbps"), &dev, "Write Rate", Cat, U::Mbps, 0.0, 7000.0));
                }
                self.io = Some(io);
            }
            Err(e) => warn!(error = %e, "disk activity counters unavailable"),
        }
        Ok(out)
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let mut out = Readings::new();
        let wants_io = requested.iter().any(|id| id.ends_with("_mbps"));
        if let Some(io) = self.io.as_ref().filter(|io| wants_io && io.q.collect()) {
            for (counter, suffix) in [(io.read, "read_mbps"), (io.write, "write_mbps")] {
                for (name, v) in counter.array() {
                    let (Some(v), Some(n)) = (v, disk_index(&name)) else {
                        continue;
                    };
                    let id = format!("storage.{n}.{suffix}");
                    if requested.contains(&id) {
                        out.insert(id, v / MIB);
                    }
                }
            }
        }
        let now = Instant::now();
        for id in requested {
            let Some((n, key)) = id.strip_prefix("storage.").and_then(|r| r.split_once('.')) else {
                continue;
            };
            let Some(n) = n.parse::<u32>().ok() else {
                continue;
            };
            let Some(disk) = self.disks.get_mut(&n) else {
                continue;
            };
            if let Some(i) = HEALTH.iter().position(|h| h.0 == key) {
                let v = match disk.health_cache {
                    Some((t, v)) if now.duration_since(t) < HEALTH_MIN_INTERVAL => v,
                    _ => {
                        let v = read_health(disk.handle);
                        disk.health_cache = Some((now, v));
                        v
                    }
                };
                if let Some(v) = v {
                    out.insert(id.clone(), v[i]);
                }
                continue;
            }
            if key != "temp" {
                continue;
            }
            let v = match disk.temp_cache {
                Some((t, v)) if now.duration_since(t) < TEMP_MIN_INTERVAL => v,
                _ => {
                    let v = read_temp(disk.handle);
                    disk.temp_cache = Some((now, v));
                    v
                }
            };
            if let Some(v) = v {
                out.insert(id.clone(), v);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn nvme_health_log() {
        let mut log = [0u8; 64];
        log[3] = 100;
        log[5] = 7;
        log[48..51].copy_from_slice(&[0x40, 0x42, 0x0F]);
        assert_eq!(super::parse_health(&log), Some([93.0, 100.0, 512.0]));
        log[3] = 0xFF;
        assert_eq!(super::parse_health(&log), None);
    }
}

#[cfg(test)]
#[test]
#[ignore]
fn nvme_health_dump() {
    for n in 0..6 {
        if let Some(h) = open_disk(n) {
            println!("disk {n}: {:?}", read_health(h));
            unsafe { CloseHandle(h) };
        }
    }
}
