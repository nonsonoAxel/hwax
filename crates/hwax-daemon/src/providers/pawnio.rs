//! Optional kernel-mode CPU sensors through the signed PawnIO driver (https://pawnio.eu).
//! AMD Zen (family 17h-1Ah): Tctl/Tdie + CCD temperatures (SMN), package power (RAPL energy MSR).
//! Intel (Core 2nd gen .. Core Ultra 200): package temperature (DTS vs TjMax) + RAPL power (package, cores, iGPU, DRAM).
//! Per core (thread pinned to the core): effective clock (APERF) on both vendors; AMD core power; Intel temperature,
//! with P-/E-core labels on hybrid parts (CPUID leaf 1Ah).
use super::cpu::cpu_name;
use super::report::{self, Section};
use super::{desc, reg_sz, wide};
use crate::provider::{HardwareProvider, Readings};
use anyhow::{anyhow, bail, Result};
use hwax_protocol::{KernelStatus, SensorCategory::Cpu as Cat, SensorDescriptor, SensorId, SensorUnit};
use std::arch::x86_64::{__cpuid, __cpuid_count};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::core::HRESULT;
use windows_sys::Win32::Foundation::{FreeLibrary, HANDLE, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32,
};
use windows_sys::Win32::System::SystemInformation::{GetLogicalProcessorInformationEx, RelationProcessorCore};
#[cfg(not(test))]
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
const INTEL_DRAM_ENERGY: u64 = 0x619;
const INTEL_PP0_ENERGY: u64 = 0x639;
const INTEL_PP1_ENERGY: u64 = 0x641;
const INTEL_APERF: u64 = 0xE8;
/// Optional Intel RAPL domains: (MSR, sensor id, name, max W). Not every part implements every domain.
const INTEL_RAPL_DOMAINS: [(u64, &str, &str, f64); 3] = [
    (INTEL_PP0_ENERGY, "cpu.0.power.cores", "CPU Cores Power", 250.0),
    (INTEL_PP1_ENERGY, "cpu.0.power.graphics", "CPU Graphics Power", 60.0),
    (INTEL_DRAM_ENERGY, "cpu.0.power.dram", "CPU Memory Power", 60.0),
];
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
        let m = Real { lib: self, h };
        let hr = unsafe { (m.lib.load)(m.h, blob.as_ptr(), blob.len()) };
        if hr < 0 {
            bail!("PawnIO module rejected this CPU (0x{hr:08X})");
        }
        #[cfg(not(test))]
        return Ok(Module(m));
        #[cfg(test)]
        return Ok(Module(Backend::Real(m)));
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

/// A loaded PawnIO module. Every hardware access of the providers goes through `exec`.
pub(super) struct Module(Backend);

struct Real {
    lib: Lib,
    h: HANDLE,
}

#[cfg(not(test))]
type Backend = Real;

/// Tests swap the driver for a simulated device (`providers/sim`).
#[cfg(test)]
enum Backend {
    Real(Real),
    Sim(Box<dyn super::sim::Device>),
}

impl Real {
    fn exec(&self, func: &[u8], input: &[u64], out: &mut [u64]) -> Option<usize> {
        let mut n = 0usize;
        let hr = unsafe { (self.lib.exec)(self.h, func.as_ptr(), input.as_ptr(), input.len(), out.as_mut_ptr(), out.len(), &mut n) };
        (hr >= 0).then_some(n)
    }
}

impl Module {
    /// Number of output cells written.
    pub(super) fn exec(&self, func: &[u8], input: &[u64], out: &mut [u64]) -> Option<usize> {
        #[cfg(not(test))]
        return self.0.exec(func, input, out);
        #[cfg(test)]
        return match &self.0 {
            Backend::Real(r) => r.exec(func, input, out),
            Backend::Sim(d) => d.exec(func, input, out),
        };
    }
    #[cfg(test)]
    pub(super) fn sim(device: impl super::sim::Device + 'static) -> Self {
        Module(Backend::Sim(Box::new(device)))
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

impl Drop for Real {
    fn drop(&mut self) {
        unsafe { (self.lib.close)(self.h) };
    }
}

#[derive(Clone, Copy)]
pub(super) enum Vendor {
    Amd { family: u32, model: u32 },
    Intel,
}

/// CPUID vendor string, display family, display model and stepping.
pub(super) fn cpu_signature() -> (String, u32, u32, u32) {
    let v = __cpuid(0);
    let mut id = [0u8; 12];
    for (i, r) in [v.ebx, v.edx, v.ecx].into_iter().enumerate() {
        id[i * 4..i * 4 + 4].copy_from_slice(&r.to_le_bytes());
    }
    let sig = __cpuid(1).eax;
    let base = (sig >> 8) & 0xF;
    let family = if base == 0xF { base + ((sig >> 20) & 0xFF) } else { base };
    let model = ((sig >> 4) & 0xF) | if base == 0x6 || base == 0xF { ((sig >> 16) & 0xF) << 4 } else { 0 };
    (String::from_utf8_lossy(&id).into_owned(), family, model, sig & 0xF)
}

fn cpu_vendor() -> Option<Vendor> {
    let (id, family, model, _) = cpu_signature();
    match id.as_str() {
        "AuthenticAMD" if (0x17..=0x1A).contains(&family) => Some(Vendor::Amd { family, model }),
        "GenuineIntel" => Some(Vendor::Intel),
        _ => None,
    }
}

/// Intel display model (family 6 extended model folded in).
fn intel_model() -> u32 {
    let sig = __cpuid(1).eax;
    ((sig >> 4) & 0xF) | (((sig >> 16) & 0xF) << 4)
}

/// Haswell-X, Broadwell-X, Skylake-X/Cascade/Cooper Lake, Ice Lake-X/D, Xeon Phi KNL/KNM: the DRAM RAPL domain
/// counts in a fixed 15.3 µJ unit instead of the unit MSR's ESU (Linux intel_rapl_msr.c `rapl_defaults_hsw_server`,
/// `.dram_domain_energy_unit = 15300` nJ).
fn intel_dram_fixed_unit(model: u32) -> bool {
    matches!(model, 0x3F | 0x4F | 0x55 | 0x6A | 0x6C | 0x57 | 0x85)
}

/// The SMBus controller is the CPU vendor's chipset: Intel PCH (i801) vs AMD FCH (PIIX4).
pub(super) fn intel_cpu() -> bool {
    matches!(cpu_vendor(), Some(Vendor::Intel))
}

/// AMD Tctl reports Tdie + offset on some early Zen parts. Same table and prefix match as Linux k10temp
/// (family 17h only): the Ryzen PRO variants and later generations get no offset.
fn tctl_offset(family: u32, name: &str) -> f64 {
    const TABLE: &[(&str, f64)] = &[
        ("AMD Ryzen 5 1600X", 20.0), ("AMD Ryzen 7 1700X", 20.0), ("AMD Ryzen 7 1800X", 20.0), ("AMD Ryzen 7 2700X", 10.0),
        ("AMD Ryzen Threadripper 19", 27.0), ("AMD Ryzen Threadripper 29", 27.0),
    ];
    let name = name.trim();
    if family != 0x17 {
        return 0.0;
    }
    TABLE.iter().find(|(k, _)| name.starts_with(k)).map_or(0.0, |&(_, o)| o)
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

/// MSR_TEMPERATURE_TARGET (0x1A2) bits 23:16 = TjMax, the reference of every DTS readout. The TCC activation
/// offset (bits 29:24) only moves where PROCHOT# asserts; Linux coretemp/intel_tcc ignore it for readouts too.
/// Unreadable or implausible values fall back to 100 °C like coretemp.
fn intel_tj_max(raw: Option<u64>) -> f64 {
    raw.map(|r| ((r >> 16) & 0xFF) as f64).filter(|t| (60.0..=130.0).contains(t)).unwrap_or(100.0)
}

/// IA32_PACKAGE_THERM_STATUS / IA32_THERM_STATUS bits 22:16 = degrees below TjMax.
fn intel_dts(tj_max: f64, r: u64) -> f64 {
    tj_max - ((r >> 16) & 0x7F) as f64
}

/// IA32_THERM_STATUS: the readout is only meaningful with bit 31 (Reading Valid) set.
fn intel_core_temp(tj_max: f64, r: u64) -> Option<f64> {
    (r >> 31 & 1 == 1).then(|| intel_dts(tj_max, r))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum CoreKind {
    Performance,
    Efficient,
}

/// CPUID leaf 1Ah EAX bits 31:24: 40h = Core (P-core), 20h = Atom (E-core, Meteor Lake LP E-cores included).
fn intel_core_kind(eax_1a: u32) -> Option<CoreKind> {
    match eax_1a >> 24 {
        0x40 => Some(CoreKind::Performance),
        0x20 => Some(CoreKind::Efficient),
        _ => None,
    }
}

/// CPUID.07H:EDX[15] (Hybrid), with leaf 1Ah available.
fn intel_hybrid() -> bool {
    __cpuid(0).eax >= 0x1A && __cpuid_count(7, 0).edx >> 15 & 1 == 1
}

fn core_label(kind: Option<CoreKind>) -> &'static str {
    match kind {
        Some(CoreKind::Performance) => "P-Core",
        Some(CoreKind::Efficient) => "E-Core",
        None => "Core",
    }
}

/// RAPL energy counters are 32-bit and wrap: `wrapping_sub` is exact across one wrap.
fn rapl_watts(prev: u32, cur: u32, unit_j: f64, dt: f64) -> Option<f64> {
    (dt > 0.05).then(|| f64::from(cur.wrapping_sub(prev)) * unit_j / dt)
}

/// RAPL power unit MSR bits 12:8: energy status unit = 1 / 2^ESU joules (same layout on AMD and Intel).
fn rapl_unit_j(unit_msr: u64) -> f64 {
    0.5f64.powi(((unit_msr >> 8) & 0x1F) as i32)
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
        Some(Energy { msr, unit_j: rapl_unit_j(unit), last: None })
    }
    /// Optional domains: a counter still at 0 since power-on is not implemented on this part.
    fn new_active(m: &Module, unit_msr: u64, msr: u64) -> Option<Self> {
        Self::new(m, unit_msr, msr).filter(|_| m.msr(msr).is_some_and(|e| e as u32 != 0))
    }
    /// Watts since the previous call (None on the first call).
    fn watts(&mut self, m: &Module) -> Option<f64> {
        let e = m.msr(self.msr)? as u32;
        let now = now();
        let w = self.last.and_then(|(pe, pt)| rapl_watts(pe, e, self.unit_j, now.duration_since(pt).as_secs_f64()));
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

/// Sample time of the energy and APERF counters (tests use a simulated clock).
fn now() -> Instant {
    #[cfg(not(test))]
    return Instant::now();
    #[cfg(test)]
    return super::sim::clock::now();
}

/// Runs `f` on the simulated logical processor `cpu`.
#[cfg(test)]
fn on_cpu<T>(cpu: u32, f: impl FnOnce() -> T) -> T {
    super::sim::msr::on_cpu(cpu, f)
}

/// Runs `f` on logical processor `cpu` (the poller thread is pinned for the call).
#[cfg(not(test))]
fn on_cpu<T>(cpu: u32, f: impl FnOnce() -> T) -> T {
    let prev = unsafe { SetThreadAffinityMask(GetCurrentThread(), 1usize << cpu) };
    let r = f();
    if prev != 0 {
        unsafe { SetThreadAffinityMask(GetCurrentThread(), prev) };
    }
    r
}

/// What the provider asks CPUID, the registry and Windows about the machine.
pub(super) struct CpuEnv {
    pub(super) vendor: Vendor,
    /// Processor name string (also the Tctl offset key).
    pub(super) name: String,
    /// Intel display model.
    pub(super) model: u32,
    pub(super) hybrid: bool,
    /// Logical processors of each physical core.
    pub(super) cores: Vec<Vec<u32>>,
    /// Per core: CPUID.1Ah EAX read on it (0 on non-hybrid parts).
    pub(super) leaf_1a: Vec<u32>,
}

struct Core {
    cpus: Vec<u32>,
    /// APERF MSR for the effective clock; None on Intel without APERF: PERF_STATUS ratio instead.
    aperf_msr: Option<u64>,
    aperf: Vec<Option<(u64, Instant)>>,
    energy: Option<Energy>,
}

impl Core {
    /// Mean effective clock (MHz) of the core's threads since the last sample: APERF counts at the actual clock
    /// only in C0, so ΔAPERF / Δt is the HWiNFO-style effective clock (idle time pulls it down). Same on AMD/Intel.
    fn effective_mhz(&mut self, m: &Module) -> Option<f64> {
        let msr = self.aperf_msr?;
        let mut sum = 0.0;
        let mut n = 0;
        for (i, &cpu) in self.cpus.iter().enumerate() {
            let Some(a) = on_cpu(cpu, || m.msr(msr)) else { continue };
            let now = now();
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
    rapl: Vec<(&'static str, Energy)>,
    cores: Vec<Core>,
}

impl PawnCpu {
    fn read(&mut self, id: &str) -> Option<f64> {
        let m = self.m.as_ref()?;
        if id == PKG_POWER_ID {
            return self.power.as_mut()?.watts(m);
        }
        if let Some((_, e)) = self.rapl.iter_mut().find(|(d, _)| *d == id) {
            return e.watts(m);
        }
        match self.vendor? {
            Vendor::Amd { .. } if id == TCTL_ID => m.smn(SMN_THM_TCON_CUR_TMP).map(|r| amd_tctl(r, self.tctl_offset)),
            Vendor::Amd { .. } if id == THROTTLE_THERMAL_ID => {
                m.smn(SMN_THM_TCON_CUR_TMP).map(|r| amd_throttle_thermal(amd_tctl(r, self.tctl_offset)))
            }
            Vendor::Amd { .. } => self.ccd.iter().find(|(c, _)| c == id).and_then(|&(_, a)| amd_ccd(m.smn(a)?)),
            Vendor::Intel if id == PKG_TEMP_ID => m.msr(INTEL_PKG_THERM).and_then(|r| intel_core_temp(self.tj_max, r)),
            Vendor::Intel if id == THROTTLE_THERMAL_ID => m.msr(INTEL_PKG_THERM).map(intel_throttle_thermal),
            Vendor::Intel if id == THROTTLE_POWER_ID => m.msr(INTEL_PKG_THERM).map(intel_throttle_power),
            Vendor::Intel => None,
        }
    }

    fn probe_cores(&mut self, m: &Module, env: &CpuEnv, out: &mut Vec<SensorDescriptor>) {
        let amd = matches!(env.vendor, Vendor::Amd { .. });
        let device = env.name.as_str();
        for (n, cpus) in env.cores.iter().cloned().enumerate() {
            let first = cpus[0];
            let id = |s: &str| format!("{CORE_PREFIX}{n}.{s}");
            let mut core = Core { aperf: vec![None; cpus.len()], aperf_msr: amd.then_some(AMD_APERF_RO), cpus, energy: None };
            if amd {
                if on_cpu(first, || m.msr(AMD_APERF_RO)).is_none() {
                    return;
                }
                out.push(desc(id("clock"), device, format!("Core #{n} Effective Clock"), Cat, SensorUnit::Mhz, 0.0, 6000.0));
                core.energy = on_cpu(first, || Energy::new_active(m, AMD_PWR_UNIT, AMD_CORE_ENERGY));
                if core.energy.is_some() {
                    out.push(desc(id("power"), device, format!("Core #{n} Power"), Cat, SensorUnit::Watt, 0.0, 30.0));
                }
            } else {
                if on_cpu(first, || m.msr(INTEL_PERF_STATUS)).is_none() {
                    return;
                }
                let kind = if env.hybrid { env.leaf_1a.get(n).copied().and_then(intel_core_kind) } else { None };
                let label = core_label(kind);
                core.aperf_msr = on_cpu(first, || m.msr(INTEL_APERF)).map(|_| INTEL_APERF);
                let clock = if core.aperf_msr.is_some() { "Effective Clock" } else { "Clock" };
                out.push(desc(id("clock"), device, format!("{label} #{n} {clock}"), Cat, SensorUnit::Mhz, 0.0, 6500.0));
                if on_cpu(first, || m.msr(INTEL_THERM_STATUS)).and_then(|r| intel_core_temp(self.tj_max, r)).is_some() {
                    out.push(desc(id("temp"), device, format!("{label} #{n} Temperature"), Cat, SensorUnit::Celsius, 20.0, self.tj_max));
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
                    Vendor::Intel if c.aperf_msr.is_none() => {
                        on_cpu(first, || m.msr(INTEL_PERF_STATUS)).map(|r| ((r >> 8) & 0xFF) as f64 * 100.0)
                    }
                    _ => c.effective_mhz(m),
                };
                v.map(|v| out.insert(id, v));
            }
            if let Some(id) = want("power") {
                if let Some(w) = c.energy.as_mut().and_then(|e| on_cpu(first, || e.watts(m))) {
                    out.insert(id, w);
                }
            }
            if let Some(id) = want("temp") {
                if let Some(t) = on_cpu(first, || m.msr(INTEL_THERM_STATUS)).and_then(|r| intel_core_temp(tj, r)) {
                    out.insert(id, t);
                }
            }
        }
    }

    fn probe_inner(&mut self) -> Result<Vec<SensorDescriptor>> {
        let vendor = cpu_vendor().ok_or_else(|| anyhow!("CPU not supported by the PawnIO provider"))?;
        let module = if matches!(vendor, Vendor::Amd { .. }) { "AMDFamily17" } else { "IntelMSR" };
        let failed = |e: &anyhow::Error| report::module(Section::CpuModule, module, Some(e));
        let lib = Lib::load().inspect_err(failed)?;
        let version = reg_sz(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\PawnIO", "DisplayVersion")
            .map_or_else(|| lib.version.clone(), |v| v.split('.').take(3).collect::<Vec<_>>().join("."));
        let m = lib.open_module(if matches!(vendor, Vendor::Amd { .. }) { AMD_MODULE } else { INTEL_MODULE }).inspect_err(failed)?;
        report::module(Section::CpuModule, module, None);
        let cores = core_topology();
        let hybrid = matches!(vendor, Vendor::Intel) && intel_hybrid();
        // CPUID runs on the current logical processor: pin to read each core's type.
        let leaf_1a = cores.iter().map(|c| if hybrid { on_cpu(c[0], || __cpuid(0x1A).eax) } else { 0 }).collect();
        let env = CpuEnv { vendor, name: cpu_name().unwrap_or_else(|| "CPU".into()), model: intel_model(), hybrid, cores, leaf_1a };
        let out = self.probe_with(m, &env)?;
        set_status(KernelStatus::Active { driver: format!("PawnIO {version}") });
        Ok(out)
    }

    pub(super) fn probe_with(&mut self, m: Module, env: &CpuEnv) -> Result<Vec<SensorDescriptor>> {
        let vendor = env.vendor;
        let device = env.name.as_str();
        let mut out = Vec::new();
        match vendor {
            Vendor::Amd { family, model } => {
                self.tctl_offset = tctl_offset(family, device);
                if m.smn(SMN_THM_TCON_CUR_TMP).is_some_and(|r| (1.0..125.0).contains(&amd_tctl(r, self.tctl_offset))) {
                    out.push(desc(TCTL_ID.into(), device, "CPU Temperature (Tctl/Tdie)", Cat, SensorUnit::Celsius, 20.0, 95.0));
                    out.push(desc(THROTTLE_THERMAL_ID.into(), device, "CPU Thermal Throttling", Cat, SensorUnit::Count, 0.0, 1.0));
                }
                // Zen 4 (19h model 60h+) and Zen 5 moved the CCD sensors.
                let base: u64 = if family >= 0x1A || (family == 0x19 && model >= 0x60) { 0x0005_9B08 } else { 0x0005_9954 };
                for i in 0..8u64 {
                    let addr = base + i * 4;
                    if m.smn(addr).and_then(amd_ccd).is_some() {
                        let id = format!("cpu.0.temp.ccd{}", i + 1);
                        out.push(desc(id.clone(), device, format!("CPU CCD{} Temperature", i + 1), Cat, SensorUnit::Celsius, 20.0, 95.0));
                        self.ccd.push((id, addr));
                    }
                }
                // Zen 1 parts may not implement the counter: a value stuck at 0 is not 0 W.
                self.power = Energy::new_active(&m, AMD_PWR_UNIT, AMD_PKG_ENERGY);
            }
            Vendor::Intel => {
                self.tj_max = intel_tj_max(m.msr(INTEL_TEMP_TARGET));
                if m.msr(INTEL_PKG_THERM).is_some() {
                    // Like coretemp: the readout counts only with Reading Valid (bit 31) set.
                    if m.msr(INTEL_PKG_THERM).and_then(|r| intel_core_temp(self.tj_max, r)).is_some() {
                        out.push(desc(PKG_TEMP_ID.into(), device, "CPU Package Temperature", Cat, SensorUnit::Celsius, 20.0, self.tj_max));
                    }
                    out.push(desc(THROTTLE_THERMAL_ID.into(), device, "CPU Thermal Throttling", Cat, SensorUnit::Count, 0.0, 1.0));
                    out.push(desc(THROTTLE_POWER_ID.into(), device, "CPU Power Throttling", Cat, SensorUnit::Count, 0.0, 1.0));
                }
                self.power = Energy::new(&m, INTEL_RAPL_UNIT, INTEL_PKG_ENERGY);
            }
        }
        if self.power.is_some() {
            out.push(desc(PKG_POWER_ID.into(), device, "CPU Package Power", Cat, SensorUnit::Watt, 0.0, 250.0));
            if matches!(vendor, Vendor::Intel) {
                for (msr, id, name, max) in INTEL_RAPL_DOMAINS {
                    if let Some(mut e) = Energy::new_active(&m, INTEL_RAPL_UNIT, msr) {
                        if msr == INTEL_DRAM_ENERGY && intel_dram_fixed_unit(env.model) {
                            e.unit_j = 15.3e-6;
                        }
                        out.push(desc(id.into(), device, name, Cat, SensorUnit::Watt, 0.0, max));
                        self.rapl.push((id, e));
                    }
                }
            }
        }
        self.probe_cores(&m, env, &mut out);
        if out.is_empty() {
            bail!("PawnIO loaded but no CPU sensor responded");
        }
        self.vendor = Some(vendor);
        self.m = Some(m);
        Ok(out)
    }
}

impl HardwareProvider for PawnCpu {
    fn name(&self) -> &'static str {
        NAME
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        report::reset(Section::CpuModule);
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
    fn tctl_offsets_match_k10temp() {
        assert_eq!(tctl_offset(0x17, "AMD Ryzen 7 1700X Eight-Core Processor"), 20.0);
        assert_eq!(tctl_offset(0x17, "  AMD Ryzen 5 1600X Six-Core Processor  "), 20.0);
        assert_eq!(tctl_offset(0x17, "AMD Ryzen 7 2700X Eight-Core Processor"), 10.0);
        assert_eq!(tctl_offset(0x17, "AMD Ryzen Threadripper 1950X 16-Core Processor"), 27.0);
        assert_eq!(tctl_offset(0x17, "AMD Ryzen Threadripper 2990WX 32-Core Processor"), 27.0);
        // No offset: non-X Zen/Zen+, Zen 2 Threadripper, PRO, newer families.
        assert_eq!(tctl_offset(0x17, "AMD Ryzen 7 1700 Eight-Core Processor"), 0.0);
        assert_eq!(tctl_offset(0x17, "AMD Ryzen 7 PRO 1700X Eight-Core Processor"), 0.0);
        assert_eq!(tctl_offset(0x17, "AMD Ryzen Threadripper 3970X 32-Core Processor"), 0.0);
        assert_eq!(tctl_offset(0x19, "AMD Ryzen 7 5700X 8-Core Processor"), 0.0);
    }

    #[test]
    fn dram_rapl_unit_models() {
        assert!(intel_dram_fixed_unit(0x55));
        assert!(intel_dram_fixed_unit(0x4F));
        assert!(intel_dram_fixed_unit(0x57));
        assert!(intel_dram_fixed_unit(0x85));
        assert!(!intel_dram_fixed_unit(0x9E));
        assert!(!intel_dram_fixed_unit(0xA7));
    }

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

    #[test]
    fn intel_temperature_decoding() {
        // i9-13900K: TjMax 100 in bits 23:16, TCC offset (bits 29:24) is not part of the DTS reference.
        assert_eq!(intel_tj_max(Some(100 << 16)), 100.0);
        assert_eq!(intel_tj_max(Some((5 << 24) | (100 << 16) | 0x0A00)), 100.0);
        assert_eq!(intel_tj_max(Some(105 << 16)), 105.0);
        // Core Ultra mobile parts report 110.
        assert_eq!(intel_tj_max(Some(110 << 16)), 110.0);
        // Unreadable / zero / garbage -> 100 like coretemp.
        assert_eq!(intel_tj_max(None), 100.0);
        assert_eq!(intel_tj_max(Some(0)), 100.0);
        assert_eq!(intel_tj_max(Some(0xFF << 16)), 100.0);

        // Package: readout 35 below TjMax, upper bits (log/status flags) ignored.
        assert_eq!(intel_dts(100.0, (35 << 16) | 0x8800_0003), 65.0);
        // Readout is 7 bits: bit 23 must not leak in.
        assert_eq!(intel_dts(100.0, (1 << 23) | (20 << 16)), 80.0);
        // Core: Reading Valid (bit 31) required.
        assert_eq!(intel_core_temp(100.0, (1 << 31) | (40 << 16)), Some(60.0));
        assert_eq!(intel_core_temp(100.0, 40 << 16), None);
    }

    #[test]
    fn intel_hybrid_core_kind() {
        // CPUID.1Ah EAX: core type in 31:24, native model id in 23:0.
        assert_eq!(intel_core_kind(0x4000_0001), Some(CoreKind::Performance));
        assert_eq!(intel_core_kind(0x2000_0001), Some(CoreKind::Efficient));
        assert_eq!(intel_core_kind(0), None);
        assert_eq!(core_label(Some(CoreKind::Performance)), "P-Core");
        assert_eq!(core_label(Some(CoreKind::Efficient)), "E-Core");
        assert_eq!(core_label(None), "Core");
    }

    #[test]
    fn rapl_decoding() {
        // Intel default ESU = 14 -> 61.035 uJ; AMD ESU = 16 -> 15.259 uJ.
        assert_eq!(rapl_unit_j(0x000A_0E03), 0.5f64.powi(14));
        assert_eq!(rapl_unit_j(0x000A_1003), 0.5f64.powi(16));
        let u = rapl_unit_j(0x0E00);
        // 1 s, 1_000_000 units -> ~61 W.
        let w = rapl_watts(1_000, 1_001_000, u, 1.0).unwrap();
        assert!((w - 61.035).abs() < 0.01, "{w}");
        // Wraparound of the 32-bit counter.
        let w = rapl_watts(u32::MAX - 499_999, 500_000, u, 1.0).unwrap();
        assert!((w - 61.035).abs() < 0.01, "{w}");
        assert_eq!(rapl_watts(0, 0, u, 1.0), Some(0.0));
        // Too short an interval.
        assert_eq!(rapl_watts(0, 100, u, 0.01), None);
    }
}
