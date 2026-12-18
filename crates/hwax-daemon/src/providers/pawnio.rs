//! Optional kernel-mode CPU sensors through the signed PawnIO driver (https://pawnio.eu).
//! AMD Zen (family 17h-1Ah): Tctl/Tdie + CCD temperatures (SMN), package power (RAPL energy MSR).
//! Intel: package temperature (DTS) + package power (RAPL).
//! Per core (thread pinned to the core): AMD effective clock (APERF) + power; Intel clock (PERF_STATUS) + temperature.
use super::cpu::cpu_name;
use super::{desc, reg_sz, wide};
use crate::provider::{HardwareProvider, Readings};
use anyhow::{anyhow, bail, Result};
use hwax_protocol::{KernelStatus, SensorCategory::Cpu as Cat, SensorDescriptor, SensorId, SensorUnit};
use std::arch::x86_64::__cpuid;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::core::HRESULT;
use windows_sys::Win32::Foundation::{FreeLibrary, HANDLE, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::SystemInformation::{GetLogicalProcessorInformationEx, RelationProcessorCore};
use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadAffinityMask};

static AMD_MODULE: &[u8] = include_bytes!("../../pawnio/AMDFamily17.bin");
static INTEL_MODULE: &[u8] = include_bytes!("../../pawnio/IntelMSR.bin");
static STATUS: Mutex<Option<KernelStatus>> = Mutex::new(None);
pub const NAME: &str = "pawnio";

const E_ACCESSDENIED: HRESULT = 0x8007_0005_u32 as i32;
const TCTL_ID: &str = "cpu.0.temp.tctl";
const PKG_TEMP_ID: &str = "cpu.0.temp.package";
const PKG_POWER_ID: &str = "cpu.0.power.package";
const THROTTLE_THERMAL_ID: &str = "cpu.0.throttle.thermal";
const THROTTLE_POWER_ID: &str = "cpu.0.throttle.power";
const AMD_THROTTLE_TEMP_C: f64 = 95.0;
const SMN_THM_TCON_CUR_TMP: u64 = 0x0005_9800;
const AMD_PWR_UNIT: u64 = 0xC001_0299;
const AMD_PKG_ENERGY: u64 = 0xC001_029B;
const INTEL_TEMP_TARGET: u64 = 0x1A2;
const INTEL_PKG_THERM: u64 = 0x1B1;
const INTEL_RAPL_UNIT: u64 = 0x606;
const INTEL_PKG_ENERGY: u64 = 0x611;
const AMD_CORE_ENERGY: u64 = 0xC001_029A;
const AMD_APERF_RO: u64 = 0xC000_00E8;
const INTEL_PERF_STATUS: u64 = 0x198;
const INTEL_THERM_STATUS: u64 = 0x19C;
const CORE_PREFIX: &str = "cpu.0.core";

fn fallback(reason: String) -> KernelStatus {
    let hidden = ["CPU Temperatures", "CPU Package Power", "CPU Core Clocks & Power", "Motherboard Fans & Voltages", "RAM Temperatures"];
    KernelStatus::FallbackUserMode { reason, hidden_sensors: hidden.map(String::from).to_vec() }
}

fn set_status(k: KernelStatus) {
    *STATUS.lock().unwrap_or_else(|e| e.into_inner()) = Some(k);
}

/// Valid after the hardware probe.
pub fn kernel_status() -> KernelStatus {
    STATUS.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_else(|| fallback("PawnIO provider not probed".into()))
}

/// Disabled by the user: our handles must already be closed. Unloads the driver when no one else uses it.
pub fn set_disabled() {
    let reason = match stop_driver() {
        Some(Stop::Unloaded) => "PawnIO disabled in settings (driver unloaded)",
        Some(Stop::UntilReboot) => "PawnIO disabled in settings (driver stays loaded until Windows restarts)",
        Some(Stop::InUse) => "PawnIO disabled in settings (driver still in use by another app)",
        None => "PawnIO disabled in settings",
    };
    set_status(fallback(reason.into()));
}

enum Stop {
    Unloaded,
    /// PawnIO.sys rejects SERVICE_CONTROL_STOP (ERROR_INVALID_SERVICE_CONTROL): it only goes away on reboot.
    UntilReboot,
    InUse,
}

/// None: not installed / no rights.
fn stop_driver() -> Option<Stop> {
    use windows_service::service::{ServiceAccess, ServiceState};
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    let mgr = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).ok()?;
    let svc = mgr.open_service("PawnIO", ServiceAccess::STOP | ServiceAccess::QUERY_STATUS).ok()?;
    if svc.query_status().ok()?.current_state == ServiceState::Stopped {
        return Some(Stop::Unloaded);
    }
    if let Err(windows_service::Error::Winapi(e)) = svc.stop() {
        const ERROR_INVALID_SERVICE_CONTROL: i32 = 1052;
        return Some(if e.raw_os_error() == Some(ERROR_INVALID_SERVICE_CONTROL) { Stop::UntilReboot } else { Stop::InUse });
    }
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(3) {
        if svc.query_status().is_ok_and(|s| s.current_state == ServiceState::Stopped) {
            return Some(Stop::Unloaded);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Some(Stop::InUse)
}

type OpenFn = unsafe extern "system" fn(*mut HANDLE) -> HRESULT;
type LoadFn = unsafe extern "system" fn(HANDLE, *const u8, usize) -> HRESULT;
type ExecFn = unsafe extern "system" fn(HANDLE, *const u8, *const u64, usize, *mut u64, usize, *mut usize) -> HRESULT;
type CloseFn = unsafe extern "system" fn(HANDLE) -> HRESULT;
type VersionFn = unsafe extern "system" fn(*mut u32) -> HRESULT;
type RawFn = unsafe extern "system" fn() -> isize;

pub(super) struct Lib {
    dll: HMODULE,
    open: OpenFn,
    load: LoadFn,
    exec: ExecFn,
    close: CloseFn,
    version: String,
}

impl Lib {
    pub(super) fn load() -> Result<Self> {
        let dir = reg_sz(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO", "InstallLocation")
            .or_else(|| std::env::var("ProgramFiles").ok().map(|p| format!(r"{p}\PawnIO")))
            .filter(|d| std::path::Path::new(d).is_absolute())
            .ok_or_else(|| anyhow!("PawnIO driver not installed"))?;
        // Absolute path in an admin-only directory: no DLL search-order hijacking.
        let path = wide(&format!(r"{}\PawnIOLib.dll", dir.trim_end_matches('\\')));
        let dll = unsafe { LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if dll.is_null() {
            bail!("PawnIO driver not installed");
        }
        let sym = |name: &[u8]| unsafe { GetProcAddress(dll, name.as_ptr()) };
        let (Some(open), Some(load), Some(exec), Some(close)) =
            (sym(b"pawnio_open\0"), sym(b"pawnio_load\0"), sym(b"pawnio_execute\0"), sym(b"pawnio_close\0"))
        else {
            unsafe { FreeLibrary(dll) };
            bail!("PawnIOLib.dll is missing exports (incompatible PawnIO version)");
        };
        let mut v = 0u32;
        let version = match sym(b"pawnio_version\0") {
            Some(f) if unsafe { std::mem::transmute::<RawFn, VersionFn>(f)(&mut v) } >= 0 => format!("{}.{}.{}", v >> 16, (v >> 8) & 0xFF, v & 0xFF),
            _ => "unknown".into(),
        };
        unsafe {
            Ok(Lib {
                dll,
                open: std::mem::transmute::<RawFn, OpenFn>(open),
                load: std::mem::transmute::<RawFn, LoadFn>(load),
                exec: std::mem::transmute::<RawFn, ExecFn>(exec),
                close: std::mem::transmute::<RawFn, CloseFn>(close),
                version,
            })
        }
    }

    pub(super) fn open_module(self, blob: &[u8]) -> Result<Module> {
        let mut h: HANDLE = std::ptr::null_mut();
        let mut hr = unsafe { (self.open)(&mut h) };
        if hr < 0 && hr != E_ACCESSDENIED && start_driver() {
            hr = unsafe { (self.open)(&mut h) };
        }
        if hr == E_ACCESSDENIED {
            bail!("PawnIO needs administrator rights (run HWAX as a service)");
        }
        if hr < 0 {
            bail!("PawnIO driver not running (0x{hr:08X})");
        }
        let m = Module { lib: self, h };
        let hr = unsafe { (m.lib.load)(m.h, blob.as_ptr(), blob.len()) };
        if hr < 0 {
            bail!("PawnIO module rejected this CPU (0x{hr:08X})");
        }
        Ok(m)
    }
}

impl Drop for Lib {
    fn drop(&mut self) {
        unsafe { FreeLibrary(self.dll) };
    }
}

/// The driver is demand-start; LocalSystem may start it.
fn start_driver() -> bool {
    use windows_service::service::{ServiceAccess, ServiceState};
    use windows_service::service_manager::{ServiceManager, ServiceManagerAccess};
    let Ok(mgr) = ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT) else { return false };
    let Ok(svc) = mgr.open_service("PawnIO", ServiceAccess::START | ServiceAccess::QUERY_STATUS) else { return false };
    if svc.start::<&str>(&[]).is_err() {
        return false;
    }
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(3) {
        if svc.query_status().is_ok_and(|s| s.current_state == ServiceState::Running) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

pub(super) struct Module {
    lib: Lib,
    h: HANDLE,
}

impl Module {
    /// Number of output cells written.
    pub(super) fn exec(&self, func: &[u8], input: &[u64], out: &mut [u64]) -> Option<usize> {
        let mut n = 0usize;
        let hr = unsafe { (self.lib.exec)(self.h, func.as_ptr(), input.as_ptr(), input.len(), out.as_mut_ptr(), out.len(), &mut n) };
        (hr >= 0).then_some(n)
    }
    fn exec1(&self, func: &[u8], arg: u64) -> Option<u64> {
        let mut o = [0u64];
        (self.exec(func, &[arg], &mut o)? == 1).then_some(o[0])
    }
    fn msr(&self, msr: u64) -> Option<u64> {
        self.exec1(b"ioctl_read_msr\0", msr)
    }
    fn smn(&self, addr: u64) -> Option<u32> {
        self.exec1(b"ioctl_read_smn\0", addr).map(|v| v as u32)
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        unsafe { (self.lib.close)(self.h) };
    }
}

#[derive(Clone, Copy)]
enum Vendor {
    Amd { family: u32, model: u32 },
    Intel,
}

fn cpu_vendor() -> Option<Vendor> {
    let v = __cpuid(0);
    let mut id = [0u8; 12];
    for (i, r) in [v.ebx, v.edx, v.ecx].into_iter().enumerate() {
        id[i * 4..i * 4 + 4].copy_from_slice(&r.to_le_bytes());
    }
    let sig = __cpuid(1).eax;
    let base = (sig >> 8) & 0xF;
    let family = if base == 0xF { base + ((sig >> 20) & 0xFF) } else { base };
    let model = ((sig >> 4) & 0xF) | if base == 0x6 || base == 0xF { ((sig >> 16) & 0xF) << 4 } else { 0 };
    match &id {
        b"AuthenticAMD" if (0x17..=0x1A).contains(&family) => Some(Vendor::Amd { family, model }),
        b"GenuineIntel" => Some(Vendor::Intel),
        _ => None,
    }
}

/// AMD Tctl reports Tdie + offset on some early Zen parts.
fn tctl_offset(name: &str) -> f64 {
    const TABLE: &[(&str, f64)] = &[
        ("1600X", 20.0), ("1700X", 20.0), ("1800X", 20.0), ("2700X", 10.0),
        ("Threadripper 19", 27.0), ("Threadripper 29", 27.0),
    ];
    TABLE.iter().find(|(k, _)| name.contains(k)).map_or(0.0, |&(_, o)| o)
}

fn amd_tctl(raw: u32, offset: f64) -> f64 {
    let t = f64::from((raw >> 21) & 0x7FF) / 8.0;
    if raw & 0x8_0000 != 0 { t - 49.0 - offset } else { t - offset }
}

/// CCD temperature register: bit 11 = valid, bits 10:0 = (T + 49) * 8.
fn amd_ccd(raw: u32) -> Option<f64> {
    let t = f64::from(raw & 0x7FF) / 8.0 - 49.0;
    (raw & 0x800 != 0 && t > 0.0 && t < 125.0).then_some(t)
}

/// IA32_PACKAGE_THERM_STATUS (0x1B1): bit 0 = thermal throttling, bit 10 = power limitation.
fn intel_throttle_thermal(r: u64) -> f64 {
    if r & 0x01 != 0 { 1.0 } else { 0.0 }
}

fn intel_throttle_power(r: u64) -> f64 {
    if r & (1 << 10) != 0 { 1.0 } else { 0.0 }
}

fn amd_throttle_thermal(tctl_c: f64) -> f64 {
    if tctl_c >= AMD_THROTTLE_TEMP_C { 1.0 } else { 0.0 }
}

struct Energy {
    msr: u64,
    unit_j: f64,
    last: Option<(u32, Instant)>,
}

impl Energy {
    fn new(m: &Module, unit_msr: u64, msr: u64) -> Option<Self> {
        let unit = m.msr(unit_msr)?;
        m.msr(msr)?;
        Some(Energy { msr, unit_j: 0.5f64.powi(((unit >> 8) & 0x1F) as i32), last: None })
    }
    /// Watts since the previous call (None on the first call).
    fn watts(&mut self, m: &Module) -> Option<f64> {
        let e = m.msr(self.msr)? as u32;
        let now = Instant::now();
        let w = self.last.and_then(|(pe, pt)| {
            let dt = now.duration_since(pt).as_secs_f64();
            (dt > 0.05).then(|| f64::from(e.wrapping_sub(pe)) * self.unit_j / dt)
        });
        self.last = Some((e, now));
        w
    }
}

/// Logical processors (group 0) of each physical core, in OS order.
fn core_topology() -> Vec<Vec<u32>> {
    let mut len = 0u32;
    unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, std::ptr::null_mut(), &mut len) };
    let mut buf = vec![0u8; len as usize];
    if len == 0 || unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, buf.as_mut_ptr().cast(), &mut len) } == 0 {
        return Vec::new();
    }
    let mut cores = Vec::new();
    let mut off = 0usize;
    // SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX: Size @4, GroupCount @30, GroupMask[0] { Mask @32, Group @40 }.
    while off + 42 <= buf.len() {
        let rd = |o: usize, n: usize| buf[off + o..off + o + n].iter().rev().fold(0u64, |a, &b| a << 8 | u64::from(b));
        let size = rd(4, 4) as usize;
        if size == 0 {
            break;
        }
        if rd(30, 2) >= 1 && rd(40, 2) == 0 {
            let mask = rd(32, 8);
            cores.push((0..64).filter(|b| mask >> b & 1 == 1).collect());
        }
        off += size;
    }
    cores
}

/// Runs `f` on logical processor `cpu` (the poller thread is pinned for the call).
fn on_cpu<T>(cpu: u32, f: impl FnOnce() -> T) -> T {
    let prev = unsafe { SetThreadAffinityMask(GetCurrentThread(), 1usize << cpu) };
    let r = f();
    if prev != 0 {
        unsafe { SetThreadAffinityMask(GetCurrentThread(), prev) };
    }
    r
}

struct Core {
    cpus: Vec<u32>,
    aperf: Vec<Option<(u64, Instant)>>,
    energy: Option<Energy>,
}

impl Core {
    /// AMD: mean effective clock (MHz) of the core's threads since the last sample.
    fn effective_mhz(&mut self, m: &Module) -> Option<f64> {
        let mut sum = 0.0;
        let mut n = 0;
        for (i, &cpu) in self.cpus.iter().enumerate() {
            let Some(a) = on_cpu(cpu, || m.msr(AMD_APERF_RO)) else { continue };
            let now = Instant::now();
            if let Some((pa, pt)) = self.aperf[i] {
                let dt = now.duration_since(pt).as_secs_f64();
                if dt > 0.05 && dt < 5.0 {
                    sum += a.wrapping_sub(pa) as f64 / dt / 1e6;
                    n += 1;
                }
            }
            self.aperf[i] = Some((a, now));
        }
        (n > 0).then(|| sum / f64::from(n))
    }
}

#[derive(Default)]
pub struct PawnCpu {
    m: Option<Module>,
    vendor: Option<Vendor>,
    tctl_offset: f64,
    ccd: Vec<(SensorId, u64)>,
    tj_max: f64,
    power: Option<Energy>,
    cores: Vec<Core>,
}

impl PawnCpu {
    fn read(&mut self, id: &str) -> Option<f64> {
        let m = self.m.as_ref()?;
        if id == PKG_POWER_ID {
            return self.power.as_mut()?.watts(m);
        }
        match self.vendor? {
            Vendor::Amd { .. } if id == TCTL_ID => m.smn(SMN_THM_TCON_CUR_TMP).map(|r| amd_tctl(r, self.tctl_offset)),
            Vendor::Amd { .. } if id == THROTTLE_THERMAL_ID => {
                m.smn(SMN_THM_TCON_CUR_TMP).map(|r| amd_throttle_thermal(amd_tctl(r, self.tctl_offset)))
            }
            Vendor::Amd { .. } => self.ccd.iter().find(|(c, _)| c == id).and_then(|&(_, a)| amd_ccd(m.smn(a)?)),
            Vendor::Intel if id == PKG_TEMP_ID => m.msr(INTEL_PKG_THERM).map(|r| self.tj_max - ((r >> 16) & 0x7F) as f64),
            Vendor::Intel if id == THROTTLE_THERMAL_ID => m.msr(INTEL_PKG_THERM).map(intel_throttle_thermal),
            Vendor::Intel if id == THROTTLE_POWER_ID => m.msr(INTEL_PKG_THERM).map(intel_throttle_power),
            Vendor::Intel => None,
        }
    }

    fn probe_cores(&mut self, m: &Module, vendor: Vendor, device: &str, out: &mut Vec<SensorDescriptor>) {
        let amd = matches!(vendor, Vendor::Amd { .. });
        for (n, cpus) in core_topology().into_iter().enumerate() {
            let first = cpus[0];
            let id = |s: &str| format!("{CORE_PREFIX}{n}.{s}");
            let mut core = Core { aperf: vec![None; cpus.len()], cpus, energy: None };
            if amd {
                if on_cpu(first, || m.msr(AMD_APERF_RO)).is_none() {
                    return;
                }
                out.push(desc(id("clock"), device, format!("Core #{n} Effective Clock"), Cat, SensorUnit::Mhz, 0.0, 6000.0));
                core.energy = on_cpu(first, || Energy::new(m, AMD_PWR_UNIT, AMD_CORE_ENERGY));
                if core.energy.is_some() {
                    out.push(desc(id("power"), device, format!("Core #{n} Power"), Cat, SensorUnit::Watt, 0.0, 30.0));
                }
            } else {
                if on_cpu(first, || m.msr(INTEL_PERF_STATUS)).is_none() {
                    return;
                }
                out.push(desc(id("clock"), device, format!("Core #{n} Clock"), Cat, SensorUnit::Mhz, 0.0, 6000.0));
                if self.tj_max > 0.0 && on_cpu(first, || m.msr(INTEL_THERM_STATUS)).is_some_and(|r| r >> 31 == 1) {
                    out.push(desc(id("temp"), device, format!("Core #{n} Temperature"), Cat, SensorUnit::Celsius, 20.0, self.tj_max));
                }
            }
            self.cores.push(core);
        }
    }

    fn poll_cores(&mut self, requested: &[SensorId], out: &mut Readings) {
        let (Some(m), Some(vendor), tj) = (self.m.as_ref(), self.vendor, self.tj_max) else { return };
        for (n, c) in self.cores.iter_mut().enumerate() {
            let want = |s: &str| {
                let id = format!("{CORE_PREFIX}{n}.{s}");
                requested.contains(&id).then_some(id)
            };
            let first = c.cpus[0];
            if let Some(id) = want("clock") {
                let v = match vendor {
                    Vendor::Amd { .. } => c.effective_mhz(m),
                    Vendor::Intel => on_cpu(first, || m.msr(INTEL_PERF_STATUS)).map(|r| ((r >> 8) & 0xFF) as f64 * 100.0),
                };
                v.map(|v| out.insert(id, v));
            }
            if let Some(id) = want("power") {
                if let Some(w) = c.energy.as_mut().and_then(|e| on_cpu(first, || e.watts(m))) {
                    out.insert(id, w);
                }
            }
            if let Some(id) = want("temp") {
                if let Some(r) = on_cpu(first, || m.msr(INTEL_THERM_STATUS)).filter(|r| r >> 31 == 1) {
                    out.insert(id, tj - ((r >> 16) & 0x7F) as f64);
                }
            }
        }
    }

    fn probe_inner(&mut self) -> Result<Vec<SensorDescriptor>> {
        let vendor = cpu_vendor().ok_or_else(|| anyhow!("CPU not supported by the PawnIO provider"))?;
        let lib = Lib::load()?;
        let version = reg_sz(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO", "DisplayVersion")
            .map_or_else(|| lib.version.clone(), |v| v.split('.').take(3).collect::<Vec<_>>().join("."));
        let m = lib.open_module(if matches!(vendor, Vendor::Amd { .. }) { AMD_MODULE } else { INTEL_MODULE })?;
        let device = cpu_name().unwrap_or_else(|| "CPU".into());
        let mut out = Vec::new();
        match vendor {
            Vendor::Amd { family, model } => {
                self.tctl_offset = tctl_offset(&device);
                if m.smn(SMN_THM_TCON_CUR_TMP).is_some_and(|r| (1.0..125.0).contains(&amd_tctl(r, self.tctl_offset))) {
                    out.push(desc(TCTL_ID.into(), &device, "CPU Temperature (Tctl/Tdie)", Cat, SensorUnit::Celsius, 20.0, 95.0));
                    out.push(desc(THROTTLE_THERMAL_ID.into(), &device, "CPU Thermal Throttling", Cat, SensorUnit::Count, 0.0, 1.0));
                }
                // Zen 4 (19h model 60h+) and Zen 5 moved the CCD sensors.
                let base: u64 = if family >= 0x1A || (family == 0x19 && model >= 0x60) { 0x0005_9B08 } else { 0x0005_9954 };
                for i in 0..8u64 {
                    let addr = base + i * 4;
                    if m.smn(addr).and_then(amd_ccd).is_some() {
                        let id = format!("cpu.0.temp.ccd{}", i + 1);
                        out.push(desc(id.clone(), &device, format!("CPU CCD{} Temperature", i + 1), Cat, SensorUnit::Celsius, 20.0, 95.0));
                        self.ccd.push((id, addr));
                    }
                }
                self.power = Energy::new(&m, AMD_PWR_UNIT, AMD_PKG_ENERGY);
            }
            Vendor::Intel => {
                self.tj_max = m.msr(INTEL_TEMP_TARGET).map_or(100.0, |r| ((r >> 16) & 0xFF) as f64);
                if m.msr(INTEL_PKG_THERM).is_some() {
                    if self.tj_max > 0.0 {
                        out.push(desc(PKG_TEMP_ID.into(), &device, "CPU Package Temperature", Cat, SensorUnit::Celsius, 20.0, self.tj_max));
                    }
                    out.push(desc(THROTTLE_THERMAL_ID.into(), &device, "CPU Thermal Throttling", Cat, SensorUnit::Count, 0.0, 1.0));
                    out.push(desc(THROTTLE_POWER_ID.into(), &device, "CPU Power Throttling", Cat, SensorUnit::Count, 0.0, 1.0));
                }
                self.power = Energy::new(&m, INTEL_RAPL_UNIT, INTEL_PKG_ENERGY);
            }
        }
        if self.power.is_some() {
            out.push(desc(PKG_POWER_ID.into(), &device, "CPU Package Power", Cat, SensorUnit::Watt, 0.0, 250.0));
        }
        self.probe_cores(&m, vendor, &device, &mut out);
        if out.is_empty() {
            bail!("PawnIO loaded but no CPU sensor responded");
        }
        self.vendor = Some(vendor);
        self.m = Some(m);
        set_status(KernelStatus::Active { driver: format!("PawnIO {version}") });
        Ok(out)
    }
}

impl HardwareProvider for PawnCpu {
    fn name(&self) -> &'static str {
        NAME
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        self.probe_inner().inspect_err(|e| {
            set_status(fallback(e.to_string()));
        })
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let mut out: Readings = requested.iter().filter(|id| !id.starts_with(CORE_PREFIX)).filter_map(|id| Some((id.clone(), self.read(id)?))).collect();
        if requested.iter().any(|id| id.starts_with(CORE_PREFIX)) {
            self.poll_cores(requested, &mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amd_decoding() {
        assert_eq!(amd_tctl(400 << 21, 0.0), 50.0);
        assert_eq!(amd_tctl((400 << 21) | 0x8_0000, 0.0), 1.0);
        assert_eq!(amd_tctl(480 << 21, 10.0), 50.0);
        assert_eq!(amd_ccd(0x800 | ((50 + 49) * 8)), Some(50.0));
        assert_eq!(amd_ccd((50 + 49) * 8), None);
        assert_eq!(amd_ccd(0x800), None);
    }

    #[test]
    fn throttle_decoding() {
        assert_eq!(intel_throttle_thermal(0), 0.0);
        assert_eq!(intel_throttle_thermal(0x01), 1.0);
        assert_eq!(intel_throttle_thermal(1 << 10), 0.0);
        assert_eq!(intel_throttle_thermal((1 << 10) | 0x01), 1.0);

        assert_eq!(intel_throttle_power(0), 0.0);
        assert_eq!(intel_throttle_power(0x01), 0.0);
        assert_eq!(intel_throttle_power(1 << 10), 1.0);
        assert_eq!(intel_throttle_power((1 << 10) | 0x01), 1.0);

        assert_eq!(amd_throttle_thermal(94.9), 0.0);
        assert_eq!(amd_throttle_thermal(95.0), 1.0);
        assert_eq!(amd_throttle_thermal(100.0), 1.0);
    }
}
