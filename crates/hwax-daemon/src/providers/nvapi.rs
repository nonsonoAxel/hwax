//! NVIDIA board power (client OC policy, layout from LibreHardwareMonitor PR #2594) and thermal sensors
//! (NvAPI_GPU_GetThermalSensors, layout from LibreHardwareMonitor) through NVAPI.
use std::ffi::c_void;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

type QueryFn = unsafe extern "C" fn(u32) -> *const c_void;
type InitFn = unsafe extern "C" fn() -> i32;
type EnumFn = unsafe extern "C" fn(*mut [*mut c_void; 64], *mut u32) -> i32;
type BufFn = unsafe extern "C" fn(*mut c_void, *mut u8) -> i32;
type BusFn = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;

const INFO_STRIDE: usize = 10604;
const MEAS_STRIDE: usize = 14184;
const DOMAINS: usize = 256;
const BOARD_POWER: usize = 2;
const UNCAPPED: u32 = 1_001_000;
/// (info version, info size, info base, measurement version, measurement size, measurement base)
const MODES: [(u32, usize, usize, u32, usize, usize); 2] = [
    (0x000F_4BF4, 0x0005_4BF4, 1088, 0x000B_00B8, 0x000B_00B8, 4536),
    (0x002B_A030, 0x002B_A030, 1200, 0x004B_3850, 0x0049_3850, 4664),
];

/// NV_GPU_ARCH_INFO_V2: version (u32), architecture_id (u32), implementation_id (u32), revision_id (u32).
const ARCH_BUF_SIZE: usize = 16;
const ARCH_VER_2: u32 = (2 << 16) | (ARCH_BUF_SIZE as u32);
const ARCH_VER_1: u32 = (1 << 16) | (ARCH_BUF_SIZE as u32);
const ARCH_ADA: u32 = 0x190;
const ARCH_BLACKWELL: u32 = 0x1A0;

/// NvThermalSensors: version (u32), mask (u32), reserved ([i32; 8]), temperatures ([i32; 32]) in 1/256 °C.
const THERMAL_BUF_SIZE: usize = 4 + 4 + 8 * 4 + 32 * 4;
const THERMAL_VER: u32 = (2 << 16) | (THERMAL_BUF_SIZE as u32);
const THERMAL_TEMPS_OFF: usize = 4 + 4 + 8 * 4;
const THERMAL_TEMP_COUNT: usize = 32;

/// NV_GPU_PERF_STATUS_V1: version (u32 @0), flags (u32 @4), timer (u64 @8), limits (u32 @16).
const PERF_STATUS_SIZE: usize = 0x550;
const PERF_STATUS_VER: u32 = (1 << 16) | (PERF_STATUS_SIZE as u32);
const PERF_LIMITS_OFF: usize = 16;
const PERF_LIMIT_POWER: u32 = 0x01;
const PERF_LIMIT_THERMAL: u32 = 0x02;

/// Byte buffer with the alignment of the NVAPI structs it stands for (they hold u32/i32 fields).
#[repr(C, align(8))]
struct Aligned<const N: usize>([u8; N]);

impl<const N: usize> std::ops::Deref for Aligned<N> {
    type Target = [u8; N];
    fn deref(&self) -> &[u8; N] {
        &self.0
    }
}

impl<const N: usize> std::ops::DerefMut for Aligned<N> {
    fn deref_mut(&mut self) -> &mut [u8; N] {
        &mut self.0
    }
}

fn field(b: &[u8], off: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(off..off + 4)?.try_into().ok()?))
}

fn plausible_temp(c: f64) -> bool {
    (1.0..=125.0).contains(&c)
}

fn temp_at(buf: &[u8], idx: usize) -> Option<f64> {
    if idx >= THERMAL_TEMP_COUNT {
        return None;
    }
    let raw = field(buf, THERMAL_TEMPS_OFF + idx * 4)?;
    let c = f64::from(raw) / 256.0;
    plausible_temp(c).then_some(c)
}

/// (hotspot index, memory junction index) in `NvThermalSensors.Temperatures`, matching LibreHardwareMonitor.
fn thermal_indices(arch_id: Option<u32>) -> (Option<usize>, Option<usize>) {
    match arch_id {
        Some(a) if a >= ARCH_BLACKWELL => (None, Some(2)),
        Some(ARCH_ADA) => (Some(1), Some(7)),
        _ => (Some(1), Some(9)),
    }
}

fn parse_perf_limits(buf: &[u8]) -> Option<(bool, bool)> {
    let limits = u32::from_le_bytes(buf.get(PERF_LIMITS_OFF..PERF_LIMITS_OFF + 4)?.try_into().ok()?);
    Some(((limits & PERF_LIMIT_THERMAL) != 0, (limits & PERF_LIMIT_POWER) != 0))
}

struct PowerPart {
    meas: BufFn,
    mode: usize,
    buf: Vec<u8>,
    limit_w: f64,
}

struct ThermalPart {
    get: BufFn,
    mask: u32,
    hotspot_idx: Option<usize>,
    memory_idx: Option<usize>,
    buf: Aligned<THERMAL_BUF_SIZE>,
}

struct ThrottlePart {
    get: BufFn,
    buf: Aligned<PERF_STATUS_SIZE>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct GpuThermals {
    pub hotspot: Option<f64>,
    pub memory: Option<f64>,
}

pub struct NvGpu {
    gpu: *mut c_void,
    pub bus: u32,
    power: Option<PowerPart>,
    thermals: Option<ThermalPart>,
    throttle: Option<ThrottlePart>,
}

// SAFETY: the GPU handle is an opaque NVAPI token, used from one thread at a time.
unsafe impl Send for NvGpu {}

impl NvGpu {
    /// NVIDIA GPUs exposing board power and/or thermal sensors; empty without an NVIDIA driver.
    pub fn probe() -> Vec<NvGpu> {
        // SAFETY: nvapi64.dll from System32; every pointer is checked before use and buffers are sized as the driver expects.
        unsafe {
            let dll =
                LoadLibraryExW(super::wide("nvapi64.dll").as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            if dll.is_null() {
                return Vec::new();
            }
            let Some(q) = GetProcAddress(dll, c"nvapi_QueryInterface".as_ptr().cast()) else { return Vec::new() };
            let q: QueryFn = std::mem::transmute::<unsafe extern "system" fn() -> isize, QueryFn>(q);
            let (init, enumg, bus) = (q(0x0150_E828), q(0xE5AC_921F), q(0x1BE0_B8E5));
            if [init, enumg, bus].iter().any(|p| p.is_null()) {
                return Vec::new();
            }
            let init = std::mem::transmute::<*const c_void, InitFn>(init);
            let enumg = std::mem::transmute::<*const c_void, EnumFn>(enumg);
            let bus = std::mem::transmute::<*const c_void, BusFn>(bus);
            if init() != 0 {
                return Vec::new();
            }
            let (info_p, meas_p) = (q(0x67F3_1384), q(0x31B7_A4CD));
            let power_fns = (!info_p.is_null() && !meas_p.is_null()).then(|| {
                (
                    std::mem::transmute::<*const c_void, BufFn>(info_p),
                    std::mem::transmute::<*const c_void, BufFn>(meas_p),
                )
            });
            let thermal_p = q(0x65FE_3AAD);
            let thermal_fn = (!thermal_p.is_null()).then(|| std::mem::transmute::<*const c_void, BufFn>(thermal_p));
            let arch_p = q(0xD826_5D24);
            let arch_fn = (!arch_p.is_null()).then(|| std::mem::transmute::<*const c_void, BufFn>(arch_p));
            let throttle_p = q(0x3D35_8A0C);
            let throttle_fn = (!throttle_p.is_null()).then(|| std::mem::transmute::<*const c_void, BufFn>(throttle_p));

            let (mut gpus, mut n) = ([std::ptr::null_mut(); 64], 0u32);
            if enumg(&mut gpus, &mut n) != 0 {
                return Vec::new();
            }
            gpus[..(n as usize).min(64)]
                .iter()
                .filter_map(|&g| {
                    let mut b = 0;
                    (bus(g, &mut b) == 0).then_some(())?;
                    let power = power_fns.and_then(|(info, meas)| Self::probe_power(g, info, meas));
                    let arch = arch_fn.and_then(|f| Self::query_arch(g, f));
                    let thermals = thermal_fn.and_then(|f| Self::probe_thermals(g, f, arch));
                    let throttle = throttle_fn.and_then(|f| Self::probe_throttle(g, f));
                    (power.is_some() || thermals.is_some() || throttle.is_some())
                        .then_some(NvGpu { gpu: g, bus: b, power, thermals, throttle })
                })
                .collect()
        }
    }

    unsafe fn query_arch(gpu: *mut c_void, get_arch: BufFn) -> Option<u32> {
        for ver in [ARCH_VER_2, ARCH_VER_1] {
            let mut buf = Aligned([0u8; ARCH_BUF_SIZE]);
            buf[..4].copy_from_slice(&ver.to_le_bytes());
            // SAFETY: buf is 16 bytes matching NV_GPU_ARCH_INFO_V1/V2.
            if unsafe { get_arch(gpu, buf.as_mut_ptr()) } == 0 {
                return field(&buf[..], 4).map(|v| v as u32);
            }
        }
        None
    }

    unsafe fn probe_power(gpu: *mut c_void, info: BufFn, meas: BufFn) -> Option<PowerPart> {
        for (mode, &(iv, isz, ibase, _, msz, mbase)) in MODES.iter().enumerate() {
            let mut ib = vec![0u8; isz.max(ibase + INFO_STRIDE * DOMAINS)];
            ib[..4].copy_from_slice(&iv.to_le_bytes());
            ib[4..36].fill(0xFF);
            // SAFETY: ib is sized to at least the driver's info struct size for this version.
            if unsafe { info(gpu, ib.as_mut_ptr()) } != 0
                || ib.get(4 + BOARD_POWER / 8).copied().unwrap_or(0) & (1 << (BOARD_POWER % 8)) == 0
            {
                continue;
            }
            let rec = ibase + INFO_STRIDE * BOARD_POWER;
            let max = field(&ib, rec + 20)? as u32;
            if max == 0 || max >= UNCAPPED || field(&ib, rec + 8)? != 0 {
                continue;
            }
            let mut part = PowerPart {
                meas,
                mode,
                buf: vec![0u8; msz.max(mbase + MEAS_STRIDE * (BOARD_POWER + 1) + 16)],
                limit_w: f64::from(max) / 1000.0,
            };
            if part.read_raw(gpu).is_some_and(|(t, _)| Some(t) == field(&ib, rec)) {
                return Some(part);
            }
        }
        None
    }

    unsafe fn probe_thermals(gpu: *mut c_void, get: BufFn, arch_id: Option<u32>) -> Option<ThermalPart> {
        let mut mask = 0u32;
        let mut buf = Aligned([0u8; THERMAL_BUF_SIZE]);
        for bit in 0..32u32 {
            buf.fill(0);
            buf[..4].copy_from_slice(&THERMAL_VER.to_le_bytes());
            buf[4..8].copy_from_slice(&(1u32 << bit).to_le_bytes());
            // SAFETY: buf is 168 bytes matching NvThermalSensors version 2.
            if unsafe { get(gpu, buf.as_mut_ptr()) } == 0 {
                mask |= 1u32 << bit;
            } else {
                break;
            }
        }
        if mask == 0 {
            return None;
        }
        let (h_cand, m_cand) = thermal_indices(arch_id);
        let mut part = ThermalPart { get, mask, hotspot_idx: h_cand, memory_idx: m_cand, buf };
        let sample = part.read(gpu)?;
        part.hotspot_idx = h_cand.filter(|_| sample.hotspot.is_some());
        part.memory_idx = m_cand.filter(|_| sample.memory.is_some());
        (part.hotspot_idx.is_some() || part.memory_idx.is_some()).then_some(part)
    }

    unsafe fn probe_throttle(gpu: *mut c_void, get: BufFn) -> Option<ThrottlePart> {
        let mut part = ThrottlePart { get, buf: Aligned([0u8; PERF_STATUS_SIZE]) };
        part.read(gpu)?;
        Some(part)
    }

    pub fn power_limit_w(&self) -> Option<f64> {
        self.power.as_ref().map(|p| p.limit_w)
    }

    pub fn has_hotspot(&self) -> bool {
        self.thermals.as_ref().is_some_and(|t| t.hotspot_idx.is_some())
    }

    pub fn has_memory_temp(&self) -> bool {
        self.thermals.as_ref().is_some_and(|t| t.memory_idx.is_some())
    }

    pub fn has_throttle(&self) -> bool {
        self.throttle.is_some()
    }

    /// Board power in watts.
    pub fn read_power(&mut self) -> Option<f64> {
        self.power.as_mut()?.read_raw(self.gpu).map(|(_, mw)| f64::from(mw) / 1000.0).filter(|w| *w > 0.0)
    }

    /// Hot spot and memory junction temperatures in °C.
    pub fn read_thermals(&mut self) -> Option<GpuThermals> {
        self.thermals.as_mut()?.read(self.gpu)
    }

    /// Current throttling flags: `(thermal, power)`.
    pub fn read_throttle(&mut self) -> Option<(bool, bool)> {
        self.throttle.as_mut()?.read(self.gpu)
    }
}

impl PowerPart {
    fn read_raw(&mut self, gpu: *mut c_void) -> Option<(i32, i32)> {
        let (_, _, _, mv, _, mbase) = MODES[self.mode];
        let used = mbase + MEAS_STRIDE * (BOARD_POWER + 1);
        self.buf.get_mut(..used)?.fill(0);
        self.buf.get_mut(..4)?.copy_from_slice(&mv.to_le_bytes());
        *self.buf.get_mut(4 + BOARD_POWER / 8)? = 1 << (BOARD_POWER % 8);
        // SAFETY: buffer is at least the size the driver writes for this version.
        if unsafe { (self.meas)(gpu, self.buf.as_mut_ptr()) } != 0 {
            return None;
        }
        let rec = mbase + MEAS_STRIDE * BOARD_POWER;
        Some((field(&self.buf, rec)?, field(&self.buf, rec + 8)?))
    }
}

impl ThermalPart {
    fn read(&mut self, gpu: *mut c_void) -> Option<GpuThermals> {
        self.buf.fill(0);
        self.buf[..4].copy_from_slice(&THERMAL_VER.to_le_bytes());
        self.buf[4..8].copy_from_slice(&self.mask.to_le_bytes());
        // SAFETY: self.buf is 168 bytes matching NvThermalSensors version 2.
        if unsafe { (self.get)(gpu, self.buf.as_mut_ptr()) } != 0 {
            return None;
        }
        Some(GpuThermals {
            hotspot: self.hotspot_idx.and_then(|i| temp_at(&self.buf[..], i)),
            memory: self.memory_idx.and_then(|i| temp_at(&self.buf[..], i)),
        })
    }
}

impl ThrottlePart {
    fn read(&mut self, gpu: *mut c_void) -> Option<(bool, bool)> {
        self.buf.fill(0);
        self.buf[..4].copy_from_slice(&PERF_STATUS_VER.to_le_bytes());
        // SAFETY: self.buf is 0x550 bytes (8-byte aligned), matching NV_GPU_PERF_STATUS_V1.
        if unsafe { (self.get)(gpu, self.buf.as_mut_ptr()) } != 0 {
            return None;
        }
        parse_perf_limits(&self.buf[..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thermal_buffer_bounds_and_scaling() {
        let mut buf = [0u8; THERMAL_BUF_SIZE];
        buf[THERMAL_TEMPS_OFF + 4..THERMAL_TEMPS_OFF + 8].copy_from_slice(&(65 * 256i32).to_le_bytes());
        assert_eq!(temp_at(&buf, 1), Some(65.0));
        assert_eq!(temp_at(&buf, 0), None);
        assert_eq!(temp_at(&buf, THERMAL_TEMP_COUNT), None);
        assert_eq!(temp_at(&buf[..THERMAL_TEMPS_OFF], 0), None);
        assert!(!plausible_temp(0.0));
        assert!(!plausible_temp(126.0));
        assert!(plausible_temp(42.5));
    }

    #[test]
    fn thermal_indices_by_arch() {
        assert_eq!(thermal_indices(Some(ARCH_BLACKWELL)), (None, Some(2)));
        assert_eq!(thermal_indices(Some(0x1B0)), (None, Some(2)));
        assert_eq!(thermal_indices(Some(ARCH_ADA)), (Some(1), Some(7)));
        assert_eq!(thermal_indices(Some(0x170)), (Some(1), Some(9)));
        assert_eq!(thermal_indices(None), (Some(1), Some(9)));
    }

    #[test]
    fn perf_limits_decoding() {
        let mut buf = [0u8; PERF_STATUS_SIZE];
        assert_eq!(parse_perf_limits(&buf), Some((false, false)));
        buf[PERF_LIMITS_OFF..PERF_LIMITS_OFF + 4].copy_from_slice(&0x01u32.to_le_bytes());
        assert_eq!(parse_perf_limits(&buf), Some((false, true)));
        buf[PERF_LIMITS_OFF..PERF_LIMITS_OFF + 4].copy_from_slice(&0x02u32.to_le_bytes());
        assert_eq!(parse_perf_limits(&buf), Some((true, false)));
        buf[PERF_LIMITS_OFF..PERF_LIMITS_OFF + 4].copy_from_slice(&0x03u32.to_le_bytes());
        assert_eq!(parse_perf_limits(&buf), Some((true, true)));
        buf[PERF_LIMITS_OFF..PERF_LIMITS_OFF + 4].copy_from_slice(&0xFCu32.to_le_bytes());
        assert_eq!(parse_perf_limits(&buf), Some((false, false)));
        assert_eq!(parse_perf_limits(&buf[..PERF_LIMITS_OFF + 3]), None);
    }

    #[test]
    #[ignore = "needs an NVIDIA GPU; prints throttling status"]
    fn throttle_dump() {
        let mut g = NvGpu::probe();
        println!("gpus {}", g.len());
        for p in &mut g {
            let (bus, has, throttle) = (p.bus, p.has_throttle(), p.read_throttle());
            println!("bus {bus} has_throttle {has} throttle {throttle:?}");
        }
    }

    #[test]
    #[ignore = "needs an NVIDIA GPU; prints board power next to nvidia-smi"]
    fn board_power_dump() {
        let mut g = NvGpu::probe();
        println!("gpus {}", g.len());
        for _ in 0..10 {
            for p in &mut g {
                let (w, lim, bus) = (p.read_power(), p.power_limit_w(), p.bus);
                let smi = std::process::Command::new("nvidia-smi")
                    .args(["--query-gpu=power.draw.instant", "--format=csv,noheader"])
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
                println!("bus {bus} nvapi {w:?} W (limit {lim:?}) | smi {smi:?}");
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
    }

    #[test]
    #[ignore = "needs an NVIDIA GPU; prints hotspot and memory junction temperatures next to core temperature"]
    fn thermal_sensors_dump() {
        let mut g = NvGpu::probe();
        println!("gpus {}", g.len());
        for p in &mut g {
            let core = std::process::Command::new("nvidia-smi")
                .args(["--query-gpu=temperature.gpu", "--format=csv,noheader"])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned());
            let t = p.read_thermals();
            let mask = p.thermals.as_ref().map(|th| th.mask);
            println!(
                "bus {} mask {mask:?} hotspot {:?} °C | memory {:?} °C | core {:?} °C",
                p.bus,
                t.and_then(|v| v.hotspot),
                t.and_then(|v| v.memory),
                core
            );
            if let Some(th) = &p.thermals {
                let slots: Vec<(usize, f64)> =
                    (0..THERMAL_TEMP_COUNT).filter_map(|i| temp_at(&th.buf[..], i).map(|c| (i, c))).collect();
                println!("  plausible slots: {slots:?}");
            }
        }
    }
}
