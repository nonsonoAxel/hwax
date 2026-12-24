use super::{desc, from_wide};
use crate::provider::{HardwareProvider, Readings};
use anyhow::Result;
use hwax_protocol::{SensorCategory::Battery as Cat, SensorDescriptor, SensorId, SensorUnit as U};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
    SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO,
    SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Power::{
    BatteryDeviceName, BatteryInformation, GetSystemPowerStatus, BATTERY_INFORMATION,
    BATTERY_QUERY_INFORMATION, BATTERY_STATUS, BATTERY_WAIT_STATUS, GUID_DEVICE_BATTERY,
    IOCTL_BATTERY_QUERY_INFORMATION, IOCTL_BATTERY_QUERY_STATUS, IOCTL_BATTERY_QUERY_TAG,
    SYSTEM_POWER_STATUS,
};

/// `BATTERY_INFORMATION.Capabilities`: capacity and rate are in unspecified units, not mWh / mW.
const BATTERY_CAPACITY_RELATIVE: u32 = 0x4000_0000;
const BATTERY_FLAG_NO_BATTERY: u8 = 128;
const BATTERY_FLAG_UNKNOWN: u8 = 255;
const STATUS_MIN_INTERVAL: Duration = Duration::from_secs(5);

struct DevInfoSet(HDEVINFO);

impl Drop for DevInfoSet {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid HDEVINFO returned by SetupDiGetClassDevsW and not closed elsewhere.
        unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

struct BatteryHandle(HANDLE);

impl Drop for BatteryHandle {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid HANDLE returned by CreateFileW and not closed elsewhere.
        unsafe { CloseHandle(self.0) };
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct BatteryStatusVals {
    power_w: Option<f64>,
    voltage_v: Option<f64>,
}

struct BatteryDetail {
    handle: BatteryHandle,
    tag: u32,
    device_name: Option<String>,
    health_pct: Option<f64>,
    relative: bool,
    status_cache: Option<(Instant, Option<BatteryStatusVals>)>,
}

#[derive(Default)]
pub struct Battery {
    detail: Option<BatteryDetail>,
}

fn power_status() -> Option<SYSTEM_POWER_STATUS> {
    // SAFETY: SYSTEM_POWER_STATUS is a plain C struct valid when zero-initialized.
    let mut sps: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // SAFETY: `sps` is a valid writable SYSTEM_POWER_STATUS pointer.
    let ok = unsafe { GetSystemPowerStatus(&mut sps) };
    (ok != 0).then_some(sps)
}

fn decode_health_pct(designed: u32, full_charged: u32) -> Option<f64> {
    if designed == 0 {
        return None;
    }
    Some((f64::from(full_charged) / f64::from(designed) * 100.0).clamp(0.0, 100.0))
}

fn decode_power_w(rate_mw: i32) -> Option<f64> {
    if rate_mw == i32::MIN {
        return None;
    }
    Some((i64::from(rate_mw).unsigned_abs() as f64) / 1000.0)
}

fn decode_voltage_v(voltage_mv: u32) -> Option<f64> {
    if voltage_mv == u32::MAX {
        return None;
    }
    Some(f64::from(voltage_mv) / 1000.0)
}

fn decode_status(status: &BATTERY_STATUS, relative: bool) -> BatteryStatusVals {
    let power_w = decode_power_w(status.Rate).filter(|_| !relative);
    BatteryStatusVals { power_w, voltage_v: decode_voltage_v(status.Voltage) }
}

fn query_tag(handle: HANDLE) -> Option<u32> {
    let wait = 0u32;
    let mut tag = 0u32;
    let mut ret = 0u32;
    // SAFETY: `wait` and `tag` are stack u32 buffers matching the exact byte sizes passed to DeviceIoControl.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_BATTERY_QUERY_TAG,
            (&wait as *const u32).cast(),
            size_of::<u32>() as u32,
            (&mut tag as *mut u32).cast(),
            size_of::<u32>() as u32,
            &mut ret,
            null_mut(),
        )
    };
    (ok != 0 && tag != 0).then_some(tag)
}

fn query_device_name(handle: HANDLE, tag: u32) -> Option<String> {
    let bqi = BATTERY_QUERY_INFORMATION { BatteryTag: tag, InformationLevel: BatteryDeviceName, AtRate: 0 };
    let mut buf = [0u16; 256];
    let mut ret = 0u32;
    // SAFETY: `bqi` and `buf` are stack buffers whose exact byte sizes are passed to DeviceIoControl.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_BATTERY_QUERY_INFORMATION,
            (&bqi as *const BATTERY_QUERY_INFORMATION).cast(),
            size_of::<BATTERY_QUERY_INFORMATION>() as u32,
            buf.as_mut_ptr().cast(),
            (buf.len() * size_of::<u16>()) as u32,
            &mut ret,
            null_mut(),
        )
    };
    if ok == 0 {
        return None;
    }
    let units = ((ret as usize) / size_of::<u16>()).min(buf.len());
    Some(from_wide(&buf[..units])).filter(|s| !s.is_empty())
}

fn query_information(handle: HANDLE, tag: u32) -> Option<BATTERY_INFORMATION> {
    let bqi = BATTERY_QUERY_INFORMATION { BatteryTag: tag, InformationLevel: BatteryInformation, AtRate: 0 };
    let mut info = BATTERY_INFORMATION::default();
    let mut ret = 0u32;
    // SAFETY: `bqi` and `info` are stack structs whose exact byte sizes are passed to DeviceIoControl.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_BATTERY_QUERY_INFORMATION,
            (&bqi as *const BATTERY_QUERY_INFORMATION).cast(),
            size_of::<BATTERY_QUERY_INFORMATION>() as u32,
            (&mut info as *mut BATTERY_INFORMATION).cast(),
            size_of::<BATTERY_INFORMATION>() as u32,
            &mut ret,
            null_mut(),
        )
    };
    if ok == 0 || (ret as usize) < size_of::<BATTERY_INFORMATION>() {
        return None;
    }
    Some(info)
}

fn query_status(handle: HANDLE, tag: u32, relative: bool) -> Option<BatteryStatusVals> {
    let wait = BATTERY_WAIT_STATUS { BatteryTag: tag, Timeout: 0, PowerState: 0, LowCapacity: 0, HighCapacity: 0 };
    let mut status = BATTERY_STATUS { PowerState: 0, Capacity: 0, Voltage: u32::MAX, Rate: i32::MIN };
    let mut ret = 0u32;
    // SAFETY: `wait` and `status` are stack structs whose exact byte sizes are passed to DeviceIoControl.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_BATTERY_QUERY_STATUS,
            (&wait as *const BATTERY_WAIT_STATUS).cast(),
            size_of::<BATTERY_WAIT_STATUS>() as u32,
            (&mut status as *mut BATTERY_STATUS).cast(),
            size_of::<BATTERY_STATUS>() as u32,
            &mut ret,
            null_mut(),
        )
    };
    if ok == 0 || (ret as usize) < size_of::<BATTERY_STATUS>() {
        return None;
    }
    Some(decode_status(&status, relative))
}

fn open_first_battery() -> Option<BatteryDetail> {
    // GUID_DEVICE_BATTERY shares the same GUID value as GUID_DEVCLASS_BATTERY ({72631E54-78A4-11D0-BCF7-00AA00B7B32A}).
    // SAFETY: GUID_DEVICE_BATTERY is a valid static GUID; null enumerator and hwnd are valid.
    let hdev = unsafe {
        SetupDiGetClassDevsW(&GUID_DEVICE_BATTERY, null(), null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE)
    };
    if hdev == 0 || hdev == INVALID_HANDLE_VALUE as isize {
        return None;
    }
    let dev_set = DevInfoSet(hdev);

    let mut idx = 0u32;
    loop {
        let mut iface = SP_DEVICE_INTERFACE_DATA {
            cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        // SAFETY: `dev_set.0` is a valid HDEVINFO and `iface.cbSize` is initialized.
        let ok = unsafe { SetupDiEnumDeviceInterfaces(dev_set.0, null(), &GUID_DEVICE_BATTERY, idx, &mut iface) };
        if ok == 0 {
            return None;
        }
        idx += 1;

        let mut needed = 0u32;
        // SAFETY: Querying required buffer size by passing null detail pointer and size 0.
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(dev_set.0, &iface, null_mut(), 0, &mut needed, null_mut());
        }
        if needed < size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32 || needed > 4096 {
            continue;
        }

        // u64-backed buffer guarantees proper alignment for SP_DEVICE_INTERFACE_DETAIL_DATA_W.
        let mut buf = vec![0u64; (needed as usize).div_ceil(size_of::<u64>())];
        let detail_ptr = buf.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        // SAFETY: `buf` is at least `needed` bytes (>= size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>()) and 8-byte aligned.
        unsafe {
            (*detail_ptr).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
        }
        // SAFETY: `detail_ptr` points to a buffer of `needed` bytes with initialized `cbSize`.
        let ok = unsafe {
            SetupDiGetDeviceInterfaceDetailW(dev_set.0, &iface, detail_ptr, needed, &mut needed, null_mut())
        };
        if ok == 0 {
            continue;
        }

        let path_off = std::mem::offset_of!(SP_DEVICE_INTERFACE_DETAIL_DATA_W, DevicePath);
        if (needed as usize) <= path_off {
            continue;
        }
        let path_bytes = (needed as usize - path_off).min(buf.len() * size_of::<u64>() - path_off);
        // SAFETY: `DevicePath` is within `buf` starting at `path_off` for `path_bytes` bytes (UTF-16 aligned).
        let path_ptr = unsafe { buf.as_ptr().cast::<u8>().add(path_off).cast::<u16>() };
        // SAFETY: `path_ptr` points to at least `path_bytes / 2` readable u16 elements inside `buf`.
        let path_slice = unsafe { std::slice::from_raw_parts(path_ptr, path_bytes / size_of::<u16>()) };
        let path_str = from_wide(path_slice);
        if path_str.is_empty() {
            continue;
        }
        let path_w = super::wide(&path_str);
        // Strictly read-only handle wrapped in RAII Drop.
        // SAFETY: `path_w` is a valid NUL-terminated UTF-16 device path.
        let h = unsafe {
            CreateFileW(path_w.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut())
        };
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            continue;
        }
        let handle = BatteryHandle(h);
        let Some(tag) = query_tag(handle.0) else {
            continue;
        };
        let device_name = query_device_name(handle.0, tag);
        let info = query_information(handle.0, tag);
        let health_pct = info.and_then(|i| decode_health_pct(i.DesignedCapacity, i.FullChargedCapacity));
        let relative = info.is_some_and(|i| i.Capabilities & BATTERY_CAPACITY_RELATIVE != 0);
        let status = query_status(handle.0, tag, relative);
        return Some(BatteryDetail {
            handle,
            tag,
            device_name,
            health_pct,
            relative,
            status_cache: Some((Instant::now(), status)),
        });
    }
}

/// Sensors read from `GetSystemPowerStatus`. `BatteryLifeTime` is -1 on AC power, so the remaining runtime is
/// always offered and only has a value while discharging.
fn base_descriptors(sps: &SYSTEM_POWER_STATUS, dev: &str) -> Vec<SensorDescriptor> {
    let mut out = Vec::new();
    if sps.BatteryLifePercent <= 100 {
        out.push(desc("battery.0.charge".into(), dev, "Battery Charge", Cat, U::Percent, 0.0, 100.0));
    }
    if sps.ACLineStatus == 0 || sps.ACLineStatus == 1 {
        out.push(desc("battery.0.ac".into(), dev, "AC Power", Cat, U::Count, 0.0, 1.0));
    }
    out.push(desc("battery.0.remaining_h".into(), dev, "Battery Remaining", Cat, U::Hour, 0.0, 24.0));
    out
}

impl HardwareProvider for Battery {
    fn name(&self) -> &'static str {
        "battery"
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        let Some(sps) = power_status() else {
            return Ok(Vec::new());
        };
        if (sps.BatteryFlag & BATTERY_FLAG_NO_BATTERY) != 0 || sps.BatteryFlag == BATTERY_FLAG_UNKNOWN {
            return Ok(Vec::new());
        }

        self.detail = open_first_battery();
        let dev = self
            .detail
            .as_ref()
            .and_then(|d| d.device_name.as_deref())
            .unwrap_or("System Battery")
            .to_string();

        let mut out = base_descriptors(&sps, &dev);
        if let Some(d) = &self.detail {
            if d.health_pct.is_some() {
                out.push(desc("battery.0.health".into(), &dev, "Battery Health", Cat, U::Percent, 0.0, 100.0));
            }
            if let Some((_, Some(st))) = d.status_cache {
                if st.power_w.is_some() {
                    out.push(desc("battery.0.power".into(), &dev, "Battery Power", Cat, U::Watt, 0.0, 150.0));
                }
                if st.voltage_v.is_some() {
                    out.push(desc("battery.0.voltage".into(), &dev, "Battery Voltage", Cat, U::Volt, 0.0, 25.0));
                }
            }
        }
        Ok(out)
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let mut out = Readings::new();
        let want_base = requested
            .iter()
            .any(|id| matches!(id.as_str(), "battery.0.charge" | "battery.0.ac" | "battery.0.remaining_h"));
        if want_base {
            if let Some(sps) = power_status() {
                for id in requested {
                    match id.as_str() {
                        "battery.0.charge" if sps.BatteryLifePercent <= 100 => {
                            out.insert(id.clone(), f64::from(sps.BatteryLifePercent));
                        }
                        "battery.0.ac" if sps.ACLineStatus == 0 || sps.ACLineStatus == 1 => {
                            out.insert(id.clone(), f64::from(sps.ACLineStatus));
                        }
                        "battery.0.remaining_h" if sps.BatteryLifeTime != u32::MAX => {
                            out.insert(id.clone(), f64::from(sps.BatteryLifeTime) / 3600.0);
                        }
                        _ => {}
                    }
                }
            }
        }

        let want_health = requested.iter().any(|id| id == "battery.0.health");
        let want_status = requested.iter().any(|id| matches!(id.as_str(), "battery.0.power" | "battery.0.voltage"));
        if let Some(d) = self.detail.as_mut() {
            if want_health {
                if let Some(h) = d.health_pct {
                    out.insert("battery.0.health".into(), h);
                }
            }
            if want_status {
                let now = Instant::now();
                let st = match d.status_cache {
                    Some((t, st)) if now.duration_since(t) < STATUS_MIN_INTERVAL => st,
                    _ => {
                        let st = query_status(d.handle.0, d.tag, d.relative);
                        d.status_cache = Some((now, st));
                        st
                    }
                };
                if let Some(st) = st {
                    for id in requested {
                        match id.as_str() {
                            "battery.0.power" => {
                                if let Some(w) = st.power_w {
                                    out.insert(id.clone(), w);
                                }
                            }
                            "battery.0.voltage" => {
                                if let Some(v) = st.voltage_v {
                                    out.insert(id.clone(), v);
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_pct_decoding() {
        assert_eq!(decode_health_pct(0, 50_000), None);
        assert!((decode_health_pct(50_000, 42_500).unwrap() - 85.0).abs() < 1e-9);
        assert_eq!(decode_health_pct(50_000, 55_000), Some(100.0));
        assert_eq!(decode_health_pct(50_000, 0), Some(0.0));
    }

    #[test]
    fn remaining_runtime_is_offered_when_started_on_ac() {
        let sps = SYSTEM_POWER_STATUS { ACLineStatus: 1, BatteryLifePercent: 80, BatteryLifeTime: u32::MAX, ..Default::default() };
        assert!(base_descriptors(&sps, "Battery").iter().any(|d| d.id == "battery.0.remaining_h"));
    }

    #[test]
    fn relative_battery_has_no_power_in_watts() {
        let status = BATTERY_STATUS { PowerState: 0, Capacity: 100, Voltage: 12_000, Rate: -200 };
        assert_eq!(decode_status(&status, false).power_w, Some(0.2));
        assert_eq!(decode_status(&status, true).power_w, None);
        assert_eq!(decode_status(&status, true).voltage_v, Some(12.0));
    }

    #[test]
    fn power_and_voltage_decoding() {
        assert_eq!(decode_power_w(i32::MIN), None);
        assert_eq!(decode_power_w(-15_250), Some(15.25));
        assert_eq!(decode_power_w(45_000), Some(45.0));
        assert_eq!(decode_power_w(0), Some(0.0));
        assert_eq!(decode_voltage_v(u32::MAX), None);
        assert_eq!(decode_voltage_v(12_400), Some(12.4));
    }
}
