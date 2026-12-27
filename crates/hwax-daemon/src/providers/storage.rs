use super::pdh::{Counter, Query};
use super::{desc, port, wide, MIB};
use crate::provider::{HardwareProvider, Readings};
use anyhow::Result;
use hwax_protocol::{DeviceInfo, PortBus, SensorCategory::Storage as Cat, SensorDescriptor, SensorId, SensorUnit as U};
use std::collections::BTreeMap;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use tracing::warn;
use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    BusTypeAta, BusTypeNvme, BusTypeSata, BusTypeUsb, CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Ioctl::*;
use windows_sys::Win32::System::IO::DeviceIoControl;

const MAX_DISKS: u32 = 32;
const TEMP_MIN_INTERVAL: Duration = Duration::from_millis(5000);
const HEALTH_MIN_INTERVAL: Duration = Duration::from_secs(60);
const NVME_LOG_MIN_LEN: usize = 176;
const HEALTH: [(&str, &str, U, f64); 7] = [
    ("crit_warn", "Critical Warning", U::Count, 255.0),
    ("spare", "Available Spare", U::Percent, 100.0),
    ("life", "Life Remaining", U::Percent, 100.0),
    ("written_gb", "Data Written", U::Gigabyte, 500_000.0),
    ("power_on_h", "Power-On Hours", U::Hour, 50_000.0),
    ("unsafe_shutdowns", "Unsafe Shutdowns", U::Count, 1000.0),
    ("media_errors", "Media Errors", U::Count, 100.0),
];
const ATA_HEALTH: [(u8, &str, &str, U, f64); 4] = [
    (9, "power_on_h", "Power-On Hours", U::Hour, 50_000.0),
    (5, "realloc", "Reallocated Sectors", U::Count, 100.0),
    (197, "pending", "Pending Sectors", U::Count, 100.0),
    (198, "uncorrectable", "Uncorrectable Sectors", U::Count, 100.0),
];
// Fixed read-only ATA SMART READ DATA task file registers (cmd 0xB0, feature 0xD0, LBA 0x4F/0xC2).
const ATA_SMART_READ_DATA_REGS: IDEREGS = IDEREGS {
    bFeaturesReg: READ_ATTRIBUTES as u8,
    bSectorCountReg: 1,
    bSectorNumberReg: 1,
    bCylLowReg: SMART_CYL_LOW as u8,
    bCylHighReg: SMART_CYL_HI as u8,
    bDriveHeadReg: 0xA0,
    bCommandReg: SMART_CMD as u8,
    bReserved: 0,
};
// IDENTIFY DEVICE, read-only.
const ATA_IDENTIFY_REGS: IDEREGS = IDEREGS {
    bFeaturesReg: 0,
    bSectorCountReg: 1,
    bSectorNumberReg: 1,
    bCylLowReg: 0,
    bCylHighReg: 0,
    bDriveHeadReg: 0xA0,
    bCommandReg: ID_CMD as u8,
    bReserved: 0,
};
const _: () = {
    assert!(ATA_IDENTIFY_REGS.bCommandReg == 0xEC);
    assert!(ATA_SMART_READ_DATA_REGS.bCommandReg == 0xB0);
    assert!(ATA_SMART_READ_DATA_REGS.bFeaturesReg == 0xD0);
    assert!(ATA_SMART_READ_DATA_REGS.bCylLowReg == 0x4F);
    assert!(ATA_SMART_READ_DATA_REGS.bCylHighReg == 0xC2);
};

#[derive(Clone, Copy, Debug, PartialEq)]
struct AtaSmart {
    health: [Option<f64>; 4],
    temp: Option<f64>,
}

struct Disk {
    handle: HANDLE,
    temp_cache: Option<(Instant, Option<f64>)>,
    health_cache: Option<(Instant, Option<[f64; 7]>)>,
    ata_cache: Option<(Instant, Option<AtaSmart>)>,
    uses_ata_temp: bool,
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
    active: Counter,
    active_is_idle: bool,
}

#[derive(Default)]
pub struct Storage {
    disks: BTreeMap<u32, Disk>,
    io: Option<IoQuery>,
    ports: Vec<DeviceInfo>,
}

fn open_disk(n: u32, access: u32) -> Option<HANDLE> {
    open_path(&format!(r"\\.\PhysicalDrive{n}"), access)
}

fn open_path(path: &str, access: u32) -> Option<HANDLE> {
    let path = wide(path);
    // SAFETY: path is a valid NUL-terminated UTF-16 string.
    let h = unsafe {
        CreateFileW(path.as_ptr(), access, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut())
    };
    (h != INVALID_HANDLE_VALUE && !h.is_null()).then_some(h)
}

/// N of `\\.\PhysicalDriveN` for a disk interface path.
fn disk_number(interface: &str) -> Option<u32> {
    let h = open_path(interface, 0)?;
    let mut n = STORAGE_DEVICE_NUMBER::default();
    let mut ret = 0u32;
    // SAFETY: h is valid and closed here; n is a writable buffer of the size passed.
    let ok = unsafe {
        let ok = DeviceIoControl(
            h,
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            null(),
            0,
            (&raw mut n).cast(),
            size_of::<STORAGE_DEVICE_NUMBER>() as u32,
            &mut ret,
            null_mut(),
        );
        CloseHandle(h);
        ok
    };
    (ok != 0).then_some(n.DeviceNumber)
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

fn read_device_info(h: HANDLE) -> (Option<String>, Option<PortBus>) {
    let mut buf = [0u64; 128];
    let len = query_property(h, StorageDeviceProperty, &mut buf);
    if len < size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
        return (None, None);
    }
    // SAFETY: buf is 8-byte aligned and len >= size_of::<STORAGE_DEVICE_DESCRIPTOR>().
    let d = unsafe { &*buf.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>() };
    let bus = match d.BusType {
        t if t == BusTypeNvme => Some(PortBus::Pcie),
        t if t == BusTypeAta || t == BusTypeSata => Some(PortBus::Sata),
        t if t == BusTypeUsb => Some(PortBus::Usb),
        _ => None,
    };
    // SAFETY: len <= buf.len() * 8, so the byte slice stays within buf.
    let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len) };
    let off = d.ProductIdOffset as usize;
    let model = if off == 0 || off >= len {
        None
    } else {
        let s = &bytes[off..];
        let s = &s[..s.iter().position(|&b| b == 0).unwrap_or(s.len())];
        Some(String::from_utf8_lossy(s).trim().to_string()).filter(|s| !s.is_empty())
    };
    (model, bus)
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
fn read_health(h: HANDLE) -> Option<[f64; 7]> {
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
    if ok == 0 || (ret as usize) < HDR + NVME_LOG_MIN_LEN {
        return None;
    }
    let off = 8 + u32::from_le_bytes(b[24..28].try_into().ok()?) as usize;
    parse_health(b[..(ret as usize).min(LEN)].get(off..off.checked_add(NVME_LOG_MIN_LEN)?)?)
}

fn parse_health(log: &[u8]) -> Option<[f64; 7]> {
    if log.len() < NVME_LOG_MIN_LEN {
        return None;
    }
    let (crit_warn, spare, used) = (log[0], log[3], log[5]);
    if spare > 100 {
        return None;
    }
    let units = u128::from_le_bytes(log[48..64].try_into().ok()?);
    let power_on_h = u128::from_le_bytes(log[128..144].try_into().ok()?);
    let unsafe_shutdowns = u128::from_le_bytes(log[144..160].try_into().ok()?);
    let media_errors = u128::from_le_bytes(log[160..176].try_into().ok()?);
    Some([
        f64::from(crit_warn),
        f64::from(spare),
        f64::from(100u8.saturating_sub(used)),
        units as f64 * 512_000.0 / 1e9,
        power_on_h as f64,
        unsafe_shutdowns as f64,
        media_errors as f64,
    ])
}

/// SMART_RCV_DRIVE_DATA needs a read/write handle: opened only for this read and closed right after, so the
/// LocalSystem service never keeps a writable handle to a physical disk.
fn read_ata(n: u32) -> Option<AtaSmart> {
    let h = open_disk(n, GENERIC_READ | GENERIC_WRITE)?;
    let v = ata_command(h, n, ATA_SMART_READ_DATA_REGS).as_ref().and_then(|p| parse_ata_smart(p));
    // SAFETY: h is a valid handle from open_disk, not used afterwards.
    unsafe { CloseHandle(h) };
    v
}

/// Negotiated SATA speed in Gb/s, same handle rules as `read_ata`.
fn read_sata_gbps(n: u32) -> Option<f64> {
    let h = open_disk(n, GENERIC_READ | GENERIC_WRITE)?;
    let v = ata_command(h, n, ATA_IDENTIFY_REGS).as_ref().and_then(parse_sata_gbps);
    // SAFETY: h is a valid handle from open_disk, not used afterwards.
    unsafe { CloseHandle(h) };
    v
}

/// IDENTIFY DEVICE word 77, bits 3:1: current Serial ATA signal speed (0 = not reported).
fn parse_sata_gbps(page: &[u8; 512]) -> Option<f64> {
    match page[154] >> 1 & 0x7 {
        1 => Some(1.5),
        2 => Some(3.0),
        3 => Some(6.0),
        _ => None,
    }
}

/// One 512-byte read-only ATA command via SMART_RCV_DRIVE_DATA (requires GENERIC_READ | GENERIC_WRITE).
fn ata_command(h: HANDLE, drive: u32, regs: IDEREGS) -> Option<[u8; 512]> {
    const IN_LEN: usize = size_of::<SENDCMDINPARAMS>() - 1;
    const OUT_HDR: usize = size_of::<SENDCMDOUTPARAMS>() - 1;
    const PAGE_LEN: usize = READ_ATTRIBUTE_BUFFER_SIZE as usize;
    const _: () = {
        assert!(OUT_HDR == 16);
        assert!(PAGE_LEN == 512);
    };
    let in_params = SENDCMDINPARAMS {
        cBufferSize: READ_ATTRIBUTE_BUFFER_SIZE,
        irDriveRegs: regs,
        bDriveNumber: u8::try_from(drive).ok()?,
        ..Default::default()
    };
    let mut out = [0u8; OUT_HDR + PAGE_LEN];
    let mut ret = 0u32;
    // SAFETY: in_params and out are stack-allocated buffers whose exact byte sizes are passed to DeviceIoControl.
    let ok = unsafe {
        DeviceIoControl(
            h,
            SMART_RCV_DRIVE_DATA,
            (&in_params as *const SENDCMDINPARAMS).cast(),
            IN_LEN as u32,
            out.as_mut_ptr().cast(),
            out.len() as u32,
            &mut ret,
            null_mut(),
        )
    };
    // Byte 4 of SENDCMDOUTPARAMS is DriverStatus.bDriverError (0 = SMART_NO_ERROR).
    if ok == 0 || (ret as usize) < OUT_HDR + PAGE_LEN || out[4] != 0 {
        return None;
    }
    out[OUT_HDR..].try_into().ok()
}

fn parse_ata_smart(page: &[u8]) -> Option<AtaSmart> {
    if page.len() != 512 || page.iter().fold(0u8, |acc, &b| acc.wrapping_add(b)) != 0 {
        return None;
    }
    let table = page.get(2..362)?;
    let mut health = [None; 4];
    let mut temp_194 = None;
    let mut temp_190 = None;
    for entry in table.as_chunks::<12>().0 {
        let id = entry[0];
        if id == 0 {
            continue;
        }
        if id == 194 {
            if temp_194.is_none() && (1..=120).contains(&entry[5]) {
                temp_194 = Some(f64::from(entry[5]));
            }
            continue;
        }
        if id == 190 {
            if temp_190.is_none() && (1..=120).contains(&entry[5]) {
                temp_190 = Some(f64::from(entry[5]));
            }
            continue;
        }
        if let Some(i) = ATA_HEALTH.iter().position(|a| a.0 == id) {
            if health[i].is_none() {
                let raw = u32::from_le_bytes([entry[5], entry[6], entry[7], entry[8]]);
                health[i] = Some(f64::from(raw));
            }
        }
    }
    let temp = temp_194.or(temp_190);
    (health.iter().any(Option::is_some) || temp.is_some()).then_some(AtaSmart { health, temp })
}

/// PhysicalDisk instance names look like "0 C:" or "1 D: E:".
fn disk_index(instance: &str) -> Option<u32> {
    instance.split_whitespace().next()?.parse().ok()
}

fn active_from_idle(idle_pct: f64) -> Option<f64> {
    idle_pct.is_finite().then(|| (100.0 - idle_pct).clamp(0.0, 100.0))
}

fn io_query() -> Result<IoQuery> {
    let q = Query::open()?;
    let read = q.add(r"\PhysicalDisk(*)\Disk Read Bytes/sec")?;
    let write = q.add(r"\PhysicalDisk(*)\Disk Write Bytes/sec")?;
    let (active, active_is_idle) = match q.add(r"\PhysicalDisk(*)\% Idle Time") {
        Ok(c) => (c, true),
        Err(_) => (q.add(r"\PhysicalDisk(*)\% Disk Time")?, false),
    };
    q.collect();
    Ok(IoQuery { q, read, write, active, active_is_idle })
}

impl HardwareProvider for Storage {
    fn name(&self) -> &'static str {
        "storage"
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        let mut models = BTreeMap::new();
        let interfaces: BTreeMap<u32, String> =
            port::disk_interfaces().into_iter().filter_map(|p| Some((disk_number(&p)?, p))).collect();
        for n in 0..MAX_DISKS {
            // Zero access rights: enough for IOCTL_STORAGE_QUERY_PROPERTY, no admin needed.
            let Some(h) = open_disk(n, 0) else { continue };
            let (model, bus) = read_device_info(h);
            let is_ata = bus == Some(PortBus::Sata);
            let gbps = is_ata.then(|| read_sata_gbps(n)).flatten();
            if let Some(port) = bus.and_then(|b| port::disk(interfaces.get(&n).map(String::as_str), b, gbps)) {
                self.ports.push(DeviceInfo { id: format!("storage.{n}"), port });
            }
            models.insert(n, model.unwrap_or_else(|| format!("Disk {n}")));
            let now = Instant::now();
            let temp = read_temp(h).map(|t| (now, Some(t)));
            let health = (!is_ata).then(|| read_health(h)).flatten().map(|v| (now, Some(v)));
            let ata_val = is_ata.then(|| read_ata(n)).flatten();
            let ata_cache = ata_val.map(|v| (now, Some(v)));
            let uses_ata_temp = temp.is_none() && ata_val.and_then(|a| a.temp).is_some();
            if temp.is_none() && health.is_none() && ata_cache.is_none() {
                // SAFETY: h is a valid handle from open_disk and is not retained.
                unsafe { CloseHandle(h) };
                continue;
            }
            self.disks.insert(n, Disk { handle: h, temp_cache: temp, health_cache: health, ata_cache, uses_ata_temp });
        }
        let mut out = Vec::new();
        for (&n, d) in &self.disks {
            if d.temp_cache.is_some() || d.uses_ata_temp {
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
            if let Some((_, Some(ata))) = d.ata_cache {
                for ((_, key, name, unit, hi), v) in ATA_HEALTH.iter().zip(ata.health) {
                    if v.is_some() {
                        out.push(desc(format!("storage.{n}.{key}"), &models[&n], *name, Cat, *unit, 0.0, *hi));
                    }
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
                    out.push(desc(format!("storage.{n}.active"), &dev, "Disk Activity", Cat, U::Percent, 0.0, 100.0));
                }
                self.io = Some(io);
            }
            Err(e) => warn!(error = %e, "disk activity counters unavailable"),
        }
        Ok(out)
    }

    fn devices(&self) -> Vec<DeviceInfo> {
        self.ports.clone()
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let mut out = Readings::new();
        let wants_io = requested.iter().any(|id| id.ends_with("_mbps") || id.ends_with(".active"));
        if let Some(io) = self.io.as_ref().filter(|io| wants_io && io.q.collect()) {
            for (counter, suffix, clamp_pct) in
                [(io.read, "read_mbps", false), (io.write, "write_mbps", false), (io.active, "active", true)]
            {
                for (name, v) in counter.array() {
                    let (Some(v), Some(n)) = (v, disk_index(&name)) else {
                        continue;
                    };
                    let id = format!("storage.{n}.{suffix}");
                    if requested.contains(&id) {
                        let val = if clamp_pct {
                            if io.active_is_idle {
                                let Some(val) = active_from_idle(v) else {
                                    continue;
                                };
                                val
                            } else {
                                if !v.is_finite() {
                                    continue;
                                }
                                v.clamp(0.0, 100.0)
                            }
                        } else {
                            v / MIB
                        };
                        out.insert(id, val);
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
            if let Some(i) = ATA_HEALTH.iter().position(|a| a.1 == key) {
                let v = match disk.ata_cache {
                    Some((t, v)) if now.duration_since(t) < HEALTH_MIN_INTERVAL => v,
                    _ => {
                        let v = read_ata(n);
                        disk.ata_cache = Some((now, v));
                        v
                    }
                };
                if let Some(val) = v.and_then(|a| a.health[i]) {
                    out.insert(id.clone(), val);
                }
                continue;
            }
            if key != "temp" {
                continue;
            }
            let v = if disk.uses_ata_temp {
                let ata = match disk.ata_cache {
                    Some((t, v)) if now.duration_since(t) < HEALTH_MIN_INTERVAL => v,
                    _ => {
                        let v = read_ata(n);
                        disk.ata_cache = Some((now, v));
                        v
                    }
                };
                ata.and_then(|a| a.temp)
            } else {
                match disk.temp_cache {
                    Some((t, v)) if now.duration_since(t) < TEMP_MIN_INTERVAL => v,
                    _ => {
                        let v = read_temp(disk.handle);
                        disk.temp_cache = Some((now, v));
                        v
                    }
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
    use super::*;

    fn finish_ata_checksum(page: &mut [u8; 512]) {
        let sum = page[..511].iter().fold(0u8, |acc, &b| acc.wrapping_add(b));
        page[511] = sum.wrapping_neg();
    }

    fn set_ata_attr(page: &mut [u8; 512], slot: usize, id: u8, raw: u32) {
        let off = 2 + slot * 12;
        page[off] = id;
        page[off + 5..off + 9].copy_from_slice(&raw.to_le_bytes());
    }

    #[test]
    fn sata_speed() {
        let mut page = [0u8; 512];
        assert_eq!(parse_sata_gbps(&page), None);
        for (raw, gbps) in [(0x02, 1.5), (0x04, 3.0), (0x86, 6.0)] {
            page[154] = raw;
            assert_eq!(parse_sata_gbps(&page), Some(gbps));
        }
    }

    #[test]
    fn nvme_health_log() {
        let mut log = [0u8; 176];
        log[0] = 0x04; // crit_warn
        log[3] = 100; // spare
        log[5] = 7; // used -> life = 93
        log[48..51].copy_from_slice(&[0x40, 0x42, 0x0F]); // 1_000_000 units -> 512.0 GB
        log[128..144].copy_from_slice(&4200u128.to_le_bytes()); // power_on_h
        log[144..160].copy_from_slice(&13u128.to_le_bytes()); // unsafe_shutdowns
        log[160..176].copy_from_slice(&2u128.to_le_bytes()); // media_errors
        assert_eq!(parse_health(&log), Some([4.0, 100.0, 93.0, 512.0, 4200.0, 13.0, 2.0]));
        log[3] = 0xFF;
        assert_eq!(parse_health(&log), None);
        assert_eq!(parse_health(&log[..175]), None);
        assert_eq!(parse_health(&log[..64]), None);
    }

    #[test]
    fn ata_smart_page() {
        let mut page = [0u8; 512];
        set_ata_attr(&mut page, 0, 5, 3);
        set_ata_attr(&mut page, 1, 9, 12_345);
        page[2 + 12 + 9] = 0xAB; // upper 16 bits ignored for raw low 32 bits
        set_ata_attr(&mut page, 2, 197, 1);
        set_ata_attr(&mut page, 29, 198, 2);
        set_ata_attr(&mut page, 3, 194, 0x001E_002A); // low byte 0x2A = 42 C
        set_ata_attr(&mut page, 4, 190, 38); // ignored when 194 is valid
        finish_ata_checksum(&mut page);
        assert_eq!(
            parse_ata_smart(&page),
            Some(AtaSmart { health: [Some(12_345.0), Some(3.0), Some(1.0), Some(2.0)], temp: Some(42.0) })
        );
        page[511] = page[511].wrapping_add(1);
        assert_eq!(parse_ata_smart(&page), None);
        assert_eq!(parse_ata_smart(&page[..511]), None);
    }

    #[test]
    fn ata_smart_temp_fallback_and_bounds() {
        // Fallback to 190 when 194 is absent.
        let mut page = [0u8; 512];
        set_ata_attr(&mut page, 0, 190, 37);
        finish_ata_checksum(&mut page);
        assert_eq!(parse_ata_smart(&page), Some(AtaSmart { health: [None; 4], temp: Some(37.0) }));

        // Fallback to 190 when 194 is out of range (0 or >120).
        let mut page = [0u8; 512];
        set_ata_attr(&mut page, 0, 194, 121);
        set_ata_attr(&mut page, 1, 190, 41);
        finish_ata_checksum(&mut page);
        assert_eq!(parse_ata_smart(&page), Some(AtaSmart { health: [None; 4], temp: Some(41.0) }));

        // Reject both when out of range.
        let mut page = [0u8; 512];
        set_ata_attr(&mut page, 0, 194, 0);
        set_ata_attr(&mut page, 1, 190, 200);
        finish_ata_checksum(&mut page);
        assert_eq!(parse_ata_smart(&page), None);
    }

    #[test]
    fn active_from_idle_bounds_and_inversion() {
        assert_eq!(active_from_idle(0.0), Some(100.0));
        assert_eq!(active_from_idle(100.0), Some(0.0));
        let v = active_from_idle(80.1).unwrap();
        assert!((v - 19.9).abs() < 1e-9, "expected ~19.9, got {v}");
        assert_eq!(active_from_idle(102.5), Some(0.0));
        assert_eq!(active_from_idle(-5.0), Some(100.0));
        assert_eq!(active_from_idle(f64::NAN), None);
        assert_eq!(active_from_idle(f64::INFINITY), None);
        assert_eq!(active_from_idle(f64::NEG_INFINITY), None);
    }
}

#[cfg(test)]
#[test]
#[ignore]
fn nvme_health_dump() {
    for n in 0..6 {
        if let Some(h) = open_disk(n, 0) {
            println!("disk {n}: {:?}", read_health(h));
            unsafe { CloseHandle(h) };
        }
    }
}
