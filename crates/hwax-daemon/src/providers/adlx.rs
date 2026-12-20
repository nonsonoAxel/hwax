//! AMD GPU power, hotspot/edge/memory temperature, and fan speed/duty via ADLX (`amdadlx64.dll` from System32).
//! Uses the official C vtables from `GPUOpen-LibrariesAndSDKs/ADLX`.
use std::ffi::c_void;
use std::rc::Rc;
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

const ADLX_OK: i32 = 0;

type RawFn = unsafe extern "system" fn() -> isize;
type QueryFullVersionFn = unsafe extern "C" fn(*mut u64) -> i32;
type InitializeFn = unsafe extern "C" fn(u64, *mut *mut IADLXSystem) -> i32;
type TerminateFn = unsafe extern "C" fn() -> i32;

#[repr(C)]
struct IADLXSystem {
    p_vtbl: *const IADLXSystemVtbl,
}

#[repr(C)]
struct IADLXSystemVtbl {
    _get_hybrid_graphics_type: *const c_void,
    get_gpus: unsafe extern "system" fn(*mut IADLXSystem, *mut *mut IADLXGPUList) -> i32,
    _unused_2_8: [*const c_void; 7],
    get_performance_monitoring_services:
        unsafe extern "system" fn(*mut IADLXSystem, *mut *mut IADLXPerformanceMonitoringServices) -> i32,
    _unused_10_11: [*const c_void; 2],
}

#[repr(C)]
struct IADLXGPUList {
    p_vtbl: *const IADLXGPUListVtbl,
}

#[repr(C)]
struct IADLXGPUListVtbl {
    _acquire: *const c_void,
    release: unsafe extern "system" fn(*mut IADLXGPUList) -> i32,
    _query_interface: *const c_void,
    size: unsafe extern "system" fn(*mut IADLXGPUList) -> u32,
    _unused_4_10: [*const c_void; 7],
    at_gpu_list: unsafe extern "system" fn(*mut IADLXGPUList, u32, *mut *mut IADLXGPU) -> i32,
    _add_back_gpu_list: *const c_void,
}

#[allow(clippy::upper_case_acronyms)]
#[repr(C)]
struct IADLXGPU {
    p_vtbl: *const IADLXGPUVtbl,
}

#[repr(C)]
struct IADLXGPUVtbl {
    _acquire: *const c_void,
    release: unsafe extern "system" fn(*mut IADLXGPU) -> i32,
    _query_interface: *const c_void,
    _unused_3_17: [*const c_void; 15],
    unique_id: unsafe extern "system" fn(*mut IADLXGPU, *mut i32) -> i32,
}

#[repr(C)]
struct IADLXPerformanceMonitoringServices {
    p_vtbl: *const IADLXPerformanceMonitoringServicesVtbl,
}

#[repr(C)]
struct IADLXPerformanceMonitoringServicesVtbl {
    _acquire: *const c_void,
    release: unsafe extern "system" fn(*mut IADLXPerformanceMonitoringServices) -> i32,
    _query_interface: *const c_void,
    _unused_3_17: [*const c_void; 15],
    get_current_gpu_metrics:
        unsafe extern "system" fn(*mut IADLXPerformanceMonitoringServices, *mut IADLXGPU, *mut *mut IADLXGPUMetrics) -> i32,
    _unused_19_22: [*const c_void; 4],
}

#[repr(C)]
struct IADLXGPUMetrics {
    p_vtbl: *const IADLXGPUMetricsVtbl,
}

#[repr(C)]
struct IADLXGPUMetricsVtbl {
    _acquire: *const c_void,
    release: unsafe extern "system" fn(*mut IADLXGPUMetrics) -> i32,
    query_interface: unsafe extern "system" fn(*mut IADLXGPUMetrics, *const u16, *mut *mut c_void) -> i32,
    _time_stamp: *const c_void,
    _gpu_usage: *const c_void,
    _gpu_clock_speed: *const c_void,
    _gpu_vram_clock_speed: *const c_void,
    gpu_temperature: unsafe extern "system" fn(*mut IADLXGPUMetrics, *mut f64) -> i32,
    gpu_hotspot_temperature: unsafe extern "system" fn(*mut IADLXGPUMetrics, *mut f64) -> i32,
    gpu_power: unsafe extern "system" fn(*mut IADLXGPUMetrics, *mut f64) -> i32,
    gpu_total_board_power: unsafe extern "system" fn(*mut IADLXGPUMetrics, *mut f64) -> i32,
    gpu_fan_speed: unsafe extern "system" fn(*mut IADLXGPUMetrics, *mut i32) -> i32,
    _unused_12_14: [*const c_void; 3],
}

/// `IADLXGPUMetrics3` (IPerformanceMonitoring3.h): `IADLXGPUMetrics1` adds the memory temperature and NPU slots,
/// `IADLXGPUMetrics2` the shared memory, `IADLXGPUMetrics3` the fan duty. Only the slots of the level obtained
/// through QueryInterface may be called.
#[repr(C)]
struct IADLXGPUMetrics3Vtbl {
    base: IADLXGPUMetricsVtbl,
    gpu_memory_temperature: unsafe extern "system" fn(*mut IADLXGPUMetrics, *mut f64) -> i32,
    _npu_frequency: *const c_void,
    _npu_activity_level: *const c_void,
    _gpu_shared_memory: *const c_void,
    gpu_fan_duty: unsafe extern "system" fn(*mut IADLXGPUMetrics, *mut i32) -> i32,
}

/// Extended metrics interface levels, highest first: (interface id, level).
const METRICS_EXT: [(&str, u8); 2] = [("IADLXGPUMetrics3", 3), ("IADLXGPUMetrics1", 1)];

struct AdlxRuntime {
    perf_services: *mut IADLXPerformanceMonitoringServices,
    terminate: TerminateFn,
    dll: HMODULE,
}

impl Drop for AdlxRuntime {
    fn drop(&mut self) {
        if !self.perf_services.is_null() {
            // SAFETY: perf_services is a valid ADLX interface pointer whose vtbl is checked non-null before Release.
            unsafe {
                let vtbl = (*self.perf_services).p_vtbl;
                if !vtbl.is_null() {
                    ((*vtbl).release)(self.perf_services);
                }
            }
        }
        // SAFETY: terminate was resolved from self.dll and ADLXInitialize succeeded before constructing AdlxRuntime.
        unsafe { (self.terminate)() };
        // SAFETY: self.dll is a valid module handle from LoadLibraryExW, freed after ADLXTerminate.
        unsafe { FreeLibrary(self.dll) };
    }
}

struct GpuListGuard(*mut IADLXGPUList);

impl Drop for GpuListGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: pointer returned by ADLX GetGPUs; vtbl checked non-null before Release.
            unsafe {
                let vtbl = (*self.0).p_vtbl;
                if !vtbl.is_null() {
                    ((*vtbl).release)(self.0);
                }
            }
        }
    }
}

struct GpuMetricsGuard(*mut IADLXGPUMetrics);

impl Drop for GpuMetricsGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: pointer returned by ADLX GetCurrentGPUMetrics; vtbl checked non-null before Release.
            unsafe {
                let vtbl = (*self.0).p_vtbl;
                if !vtbl.is_null() {
                    ((*vtbl).release)(self.0);
                }
            }
        }
    }
}

struct InitGuard {
    dll: HMODULE,
    terminate: Option<TerminateFn>,
}

impl Drop for InitGuard {
    fn drop(&mut self) {
        if let Some(term) = self.terminate {
            // SAFETY: ADLXInitialize succeeded and ownership was not yet transferred to AdlxRuntime.
            unsafe { term() };
        }
        if !self.dll.is_null() {
            // SAFETY: dll was loaded by LoadLibraryExW and ownership was not yet transferred.
            unsafe { FreeLibrary(self.dll) };
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AmdMetrics {
    pub power_w: Option<f64>,
    pub hotspot_c: Option<f64>,
    pub fan_rpm: Option<f64>,
    /// Edge temperature (fallback when the WDDM perf data has none).
    pub temp_c: Option<f64>,
    /// VRAM temperature (`IADLXGPUMetrics1`, RDNA2+ with recent drivers).
    pub mem_temp_c: Option<f64>,
    /// Fan duty in % (`IADLXGPUMetrics3`).
    pub fan_pct: Option<f64>,
}

pub struct AdlxGpu {
    pub bus: u32,
    gpu: *mut IADLXGPU,
    has_power: bool,
    has_hotspot: bool,
    has_fan_rpm: bool,
    has_temp: bool,
    has_mem_temp: bool,
    has_fan_pct: bool,
    /// Highest extended metrics interface the driver answered at probe (0 = none).
    ext: u8,
    // Dropped after `gpu` is released in Drop::drop.
    rt: Rc<AdlxRuntime>,
}

impl Drop for AdlxGpu {
    fn drop(&mut self) {
        if !self.gpu.is_null() {
            // SAFETY: self.gpu is released while self.rt is still alive (before ADLXTerminate / FreeLibrary).
            unsafe {
                let vtbl = (*self.gpu).p_vtbl;
                if !vtbl.is_null() {
                    ((*vtbl).release)(self.gpu);
                }
            }
            self.gpu = std::ptr::null_mut();
        }
    }
}

fn bus_from_unique_id(uid: i32) -> u32 {
    ((uid as u32) >> 8) & 0xFF
}

fn filter_power(v: f64) -> Option<f64> {
    (v.is_finite() && (0.0..=1500.0).contains(&v)).then_some(v)
}

fn filter_hotspot(v: f64) -> Option<f64> {
    (v.is_finite() && (1.0..=130.0).contains(&v)).then_some(v)
}

fn filter_fan_rpm(v: i32) -> Option<f64> {
    let f = f64::from(v);
    (f.is_finite() && (0.0..=10_000.0).contains(&f)).then_some(f)
}

fn filter_fan_pct(v: i32) -> Option<f64> {
    (0..=100).contains(&v).then_some(f64::from(v))
}

fn release_gpu(gpu: *mut IADLXGPU) {
    if !gpu.is_null() {
        // SAFETY: caller owns a reference to gpu; vtbl is checked non-null before Release.
        unsafe {
            let vtbl = (*gpu).p_vtbl;
            if !vtbl.is_null() {
                ((*vtbl).release)(gpu);
            }
        }
    }
}

/// One metrics sample plus the extended interface level that answered (`max_ext` caps the levels tried).
fn read_metrics_raw(perf: *mut IADLXPerformanceMonitoringServices, gpu: *mut IADLXGPU, max_ext: u8) -> Option<(AmdMetrics, u8)> {
    if perf.is_null() || gpu.is_null() {
        return None;
    }
    let mut metrics: *mut IADLXGPUMetrics = std::ptr::null_mut();
    // SAFETY: perf and gpu are valid ADLX pointers; p_vtbl is checked non-null before dispatch.
    let rc = unsafe {
        let p_vtbl = (*perf).p_vtbl;
        if p_vtbl.is_null() {
            return None;
        }
        ((*p_vtbl).get_current_gpu_metrics)(perf, gpu, &mut metrics)
    };
    if rc != ADLX_OK || metrics.is_null() {
        return None;
    }
    let _guard = GpuMetricsGuard(metrics);
    // SAFETY: metrics is non-null and guarded by GpuMetricsGuard; p_vtbl is checked non-null.
    let m_vtbl = unsafe { (*metrics).p_vtbl };
    if m_vtbl.is_null() {
        return None;
    }

    let mut tbp = 0.0f64;
    // SAFETY: m_vtbl is non-null and tbp is a valid out pointer.
    let tbp_ok = unsafe { ((*m_vtbl).gpu_total_board_power)(metrics, &mut tbp) } == ADLX_OK;
    let power_w = tbp_ok.then(|| filter_power(tbp)).flatten().or_else(|| {
        let mut pwr = 0.0f64;
        // SAFETY: m_vtbl is non-null and pwr is a valid out pointer.
        let ok = unsafe { ((*m_vtbl).gpu_power)(metrics, &mut pwr) } == ADLX_OK;
        ok.then(|| filter_power(pwr)).flatten()
    });

    let mut hs = 0.0f64;
    // SAFETY: m_vtbl is non-null and hs is a valid out pointer.
    let hs_ok = unsafe { ((*m_vtbl).gpu_hotspot_temperature)(metrics, &mut hs) } == ADLX_OK;
    let hotspot_c = hs_ok.then(|| filter_hotspot(hs)).flatten();

    let mut rpm = 0i32;
    // SAFETY: m_vtbl is non-null and rpm is a valid out pointer.
    let rpm_ok = unsafe { ((*m_vtbl).gpu_fan_speed)(metrics, &mut rpm) } == ADLX_OK;
    let fan_rpm = rpm_ok.then(|| filter_fan_rpm(rpm)).flatten();

    let mut t = 0.0f64;
    // SAFETY: m_vtbl is non-null and t is a valid out pointer.
    let t_ok = unsafe { ((*m_vtbl).gpu_temperature)(metrics, &mut t) } == ADLX_OK;
    let temp_c = t_ok.then(|| filter_hotspot(t)).flatten();

    let (level, mem_temp_c, fan_pct) = read_ext(metrics, m_vtbl, max_ext);
    Some((AmdMetrics { power_w, hotspot_c, fan_rpm, temp_c, mem_temp_c, fan_pct }, level))
}

/// Memory temperature and fan duty from the highest extended metrics interface up to `max_ext`.
fn read_ext(metrics: *mut IADLXGPUMetrics, m_vtbl: *const IADLXGPUMetricsVtbl, max_ext: u8) -> (u8, Option<f64>, Option<f64>) {
    for (iid, level) in METRICS_EXT.into_iter().filter(|&(_, l)| l <= max_ext) {
        let iid = super::wide(iid);
        let mut p: *mut c_void = std::ptr::null_mut();
        // SAFETY: m_vtbl is non-null; iid is a NUL-terminated UTF-16 interface name; p is a valid out pointer.
        if unsafe { ((*m_vtbl).query_interface)(metrics, iid.as_ptr(), &mut p) } != ADLX_OK || p.is_null() {
            continue;
        }
        let ext = p.cast::<IADLXGPUMetrics>();
        // Released through the base slots, which every extended vtable starts with.
        let _guard = GpuMetricsGuard(ext);
        // SAFETY: ext is non-null; QueryInterface for `iid` returned an interface whose vtable has the level's slots.
        let vt = unsafe { (*ext).p_vtbl }.cast::<IADLXGPUMetrics3Vtbl>();
        if vt.is_null() {
            return (0, None, None);
        }
        let mut mt = 0.0f64;
        // SAFETY: level >= 1 exposes GPUMemoryTemperature; mt is a valid out pointer.
        let mem = (unsafe { ((*vt).gpu_memory_temperature)(ext, &mut mt) } == ADLX_OK).then(|| filter_hotspot(mt)).flatten();
        let mut duty = 0i32;
        // SAFETY: only called when level 3 (IADLXGPUMetrics3) exposes GPUFanDuty; duty is a valid out pointer.
        let fan = (level >= 3 && unsafe { ((*vt).gpu_fan_duty)(ext, &mut duty) } == ADLX_OK).then(|| filter_fan_pct(duty)).flatten();
        return (level, mem, fan);
    }
    (0, None, None)
}

impl AdlxGpu {
    /// AMD GPUs exposing metrics through ADLX; empty without an AMD driver.
    pub fn probe() -> Vec<AdlxGpu> {
        let dll_name = super::wide("amdadlx64.dll");
        // SAFETY: LOAD_LIBRARY_SEARCH_SYSTEM32 restricts search strictly to System32 (LocalSystem safe).
        let dll = unsafe { LoadLibraryExW(dll_name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if dll.is_null() {
            return Vec::new();
        }
        let mut guard = InitGuard { dll, terminate: None };

        // SAFETY: dll is a valid module handle from LoadLibraryExW.
        let (Some(q_ver), Some(init), Some(term)) = (unsafe {
            (
                GetProcAddress(dll, c"ADLXQueryFullVersion".as_ptr().cast()),
                GetProcAddress(dll, c"ADLXInitialize".as_ptr().cast()),
                GetProcAddress(dll, c"ADLXTerminate".as_ptr().cast()),
            )
        }) else {
            return Vec::new();
        };

        // SAFETY: ADLX C exports use the `extern "C"` calling convention with these exact signatures.
        let (q_ver, init, term) = unsafe {
            (
                std::mem::transmute::<RawFn, QueryFullVersionFn>(q_ver),
                std::mem::transmute::<RawFn, InitializeFn>(init),
                std::mem::transmute::<RawFn, TerminateFn>(term),
            )
        };

        let mut full_ver = 0u64;
        // SAFETY: full_ver is a valid writable out pointer.
        if unsafe { q_ver(&mut full_ver) } != ADLX_OK {
            return Vec::new();
        }

        let mut system: *mut IADLXSystem = std::ptr::null_mut();
        // SAFETY: system is a valid writable out pointer.
        if unsafe { init(full_ver, &mut system) } != ADLX_OK || system.is_null() {
            return Vec::new();
        }
        guard.terminate = Some(term);

        // SAFETY: system is non-null from ADLXInitialize; p_vtbl is checked non-null.
        let sys_vtbl = unsafe { (*system).p_vtbl };
        if sys_vtbl.is_null() {
            return Vec::new();
        }

        let mut perf: *mut IADLXPerformanceMonitoringServices = std::ptr::null_mut();
        // SAFETY: sys_vtbl is non-null and perf is a valid out pointer.
        if unsafe { ((*sys_vtbl).get_performance_monitoring_services)(system, &mut perf) } != ADLX_OK || perf.is_null()
        {
            return Vec::new();
        }

        // Transfer dll, term, and perf ownership to AdlxRuntime.
        guard.dll = std::ptr::null_mut();
        guard.terminate = None;
        let rt = Rc::new(AdlxRuntime { perf_services: perf, terminate: term, dll });

        let mut gpu_list: *mut IADLXGPUList = std::ptr::null_mut();
        // SAFETY: system and sys_vtbl are valid for the lifetime of rt; gpu_list is a valid out pointer.
        if unsafe { ((*sys_vtbl).get_gpus)(system, &mut gpu_list) } != ADLX_OK || gpu_list.is_null() {
            return Vec::new();
        }
        let _list_guard = GpuListGuard(gpu_list);
        // SAFETY: gpu_list is non-null; p_vtbl is checked non-null.
        let list_vtbl = unsafe { (*gpu_list).p_vtbl };
        if list_vtbl.is_null() {
            return Vec::new();
        }

        // SAFETY: list_vtbl is non-null and gpu_list is guarded.
        let count = unsafe { ((*list_vtbl).size)(gpu_list) }.min(64);
        let mut out = Vec::new();
        for i in 0..count {
            let mut gpu: *mut IADLXGPU = std::ptr::null_mut();
            // SAFETY: list_vtbl is non-null and i < count.
            if unsafe { ((*list_vtbl).at_gpu_list)(gpu_list, i, &mut gpu) } != ADLX_OK || gpu.is_null() {
                continue;
            }
            // SAFETY: gpu is non-null; p_vtbl is checked non-null.
            let gpu_vtbl = unsafe { (*gpu).p_vtbl };
            if gpu_vtbl.is_null() {
                continue;
            }
            let mut uid = 0i32;
            // SAFETY: gpu_vtbl is non-null and uid is a valid out pointer.
            if unsafe { ((*gpu_vtbl).unique_id)(gpu, &mut uid) } != ADLX_OK {
                release_gpu(gpu);
                continue;
            }
            let Some((sample, ext)) = read_metrics_raw(rt.perf_services, gpu, u8::MAX) else {
                release_gpu(gpu);
                continue;
            };
            let g = AdlxGpu {
                bus: bus_from_unique_id(uid),
                gpu,
                has_power: sample.power_w.is_some(),
                has_hotspot: sample.hotspot_c.is_some(),
                has_fan_rpm: sample.fan_rpm.is_some(),
                has_temp: sample.temp_c.is_some(),
                has_mem_temp: sample.mem_temp_c.is_some(),
                has_fan_pct: sample.fan_pct.is_some(),
                ext,
                rt: Rc::clone(&rt),
            };
            // Dropping `g` releases the GPU interface.
            if g.has_power || g.has_hotspot || g.has_fan_rpm || g.has_temp || g.has_mem_temp || g.has_fan_pct {
                out.push(g);
            }
        }
        out
    }

    pub fn has_power(&self) -> bool {
        self.has_power
    }

    pub fn has_hotspot(&self) -> bool {
        self.has_hotspot
    }

    pub fn has_fan_rpm(&self) -> bool {
        self.has_fan_rpm
    }

    pub fn has_temp(&self) -> bool {
        self.has_temp
    }

    pub fn has_mem_temp(&self) -> bool {
        self.has_mem_temp
    }

    pub fn has_fan_pct(&self) -> bool {
        self.has_fan_pct
    }

    pub fn read_metrics(&mut self) -> Option<AmdMetrics> {
        read_metrics_raw(self.rt.perf_services, self.gpu, self.ext).map(|(m, _)| m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    #[test]
    fn vtable_sizes() {
        let p = size_of::<usize>();
        assert_eq!(size_of::<IADLXSystemVtbl>(), 12 * p);
        assert_eq!(size_of::<IADLXGPUListVtbl>(), 13 * p);
        assert_eq!(size_of::<IADLXGPUVtbl>(), 19 * p);
        assert_eq!(size_of::<IADLXPerformanceMonitoringServicesVtbl>(), 23 * p);
        assert_eq!(size_of::<IADLXGPUMetricsVtbl>(), 15 * p);
        assert_eq!(size_of::<IADLXGPUMetrics3Vtbl>(), 20 * p);
    }

    #[test]
    fn bus_from_unique_id_extraction() {
        assert_eq!(bus_from_unique_id(0x0000_0000), 0);
        assert_eq!(bus_from_unique_id(0x0000_0300), 3);
        assert_eq!(bus_from_unique_id(0x0000_FF00), 0xFF);
        assert_eq!(bus_from_unique_id(0x1234_5678), 0x56);
        assert_eq!(bus_from_unique_id(-0x0100), 0xFF);
    }

    #[test]
    fn metric_sanity_filtering() {
        assert_eq!(filter_power(0.0), Some(0.0));
        assert_eq!(filter_power(350.5), Some(350.5));
        assert_eq!(filter_power(1500.0), Some(1500.0));
        assert_eq!(filter_power(-0.1), None);
        assert_eq!(filter_power(1500.1), None);
        assert_eq!(filter_power(f64::NAN), None);
        assert_eq!(filter_power(f64::INFINITY), None);

        assert_eq!(filter_hotspot(0.9), None);
        assert_eq!(filter_hotspot(1.0), Some(1.0));
        assert_eq!(filter_hotspot(85.0), Some(85.0));
        assert_eq!(filter_hotspot(130.0), Some(130.0));
        assert_eq!(filter_hotspot(130.1), None);
        assert_eq!(filter_hotspot(f64::NAN), None);

        assert_eq!(filter_fan_rpm(-1), None);
        assert_eq!(filter_fan_rpm(0), Some(0.0));
        assert_eq!(filter_fan_rpm(1800), Some(1800.0));
        assert_eq!(filter_fan_rpm(10_000), Some(10_000.0));
        assert_eq!(filter_fan_rpm(10_001), None);

        assert_eq!(filter_fan_pct(-1), None);
        assert_eq!(filter_fan_pct(0), Some(0.0));
        assert_eq!(filter_fan_pct(100), Some(100.0));
        assert_eq!(filter_fan_pct(101), None);
    }

    #[test]
    fn probe_without_dll_is_safe() {
        // Must not panic or crash when amdadlx64.dll is absent or no AMD GPU is present.
        let _ = AdlxGpu::probe();
    }
}
