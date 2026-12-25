//! Intel GPU (Arc A/B, Core Ultra Xe iGPU) power, GPU/VRAM temperature, core clock, fan speed, and throttling via
//! IGCL (`ControlLib.dll` from System32). Load and VRAM come from D3DKMT (gpu.rs); temperature and clock here are
//! fallbacks for adapters whose WDDM perf data leaves them empty.
//! Struct layouts match `intel/drivers.gpu.control-library/master/include/igcl_api.h`.
use std::ffi::c_void;
use std::mem::size_of;
use std::rc::Rc;
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE, LUID};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

const CTL_RESULT_SUCCESS: u32 = 0;
const CTL_INIT_FLAG_USE_LEVEL_ZERO: u32 = 1;
const CTL_MAX_DEVICE_NAME_LEN: usize = 100;
const CTL_MAX_RESERVED_SIZE: usize = 108;
const CTL_PSU_COUNT: usize = 5;
const CTL_FAN_COUNT: usize = 5;

const CTL_UNITS_ANGULAR_SPEED_RPM: u32 = 9;
const CTL_UNITS_PERCENT: u32 = 11;

const CTL_DATA_TYPE_INT8: u32 = 0;
const CTL_DATA_TYPE_UINT8: u32 = 1;
const CTL_DATA_TYPE_INT16: u32 = 2;
const CTL_DATA_TYPE_UINT16: u32 = 3;
const CTL_DATA_TYPE_INT32: u32 = 4;
const CTL_DATA_TYPE_UINT32: u32 = 5;
const CTL_DATA_TYPE_INT64: u32 = 6;
const CTL_DATA_TYPE_UINT64: u32 = 7;
const CTL_DATA_TYPE_FLOAT: u32 = 8;
const CTL_DATA_TYPE_DOUBLE: u32 = 9;

type RawFn = unsafe extern "system" fn() -> isize;
type InitFn = unsafe extern "C" fn(*mut CtlInitArgs, *mut *mut c_void) -> u32;
type EnumDevicesFn = unsafe extern "C" fn(*mut c_void, *mut u32, *mut *mut c_void) -> u32;
type GetDevicePropsFn = unsafe extern "C" fn(*mut c_void, *mut CtlDeviceAdapterProperties) -> u32;
type PowerTelemetryGetFn = unsafe extern "C" fn(*mut c_void, *mut CtlPowerTelemetry) -> u32;
type CloseFn = unsafe extern "C" fn(*mut c_void) -> u32;

#[repr(C)]
#[derive(Default)]
struct CtlApplicationId {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[repr(C)]
struct CtlInitArgs {
    size: u32,
    version: u8,
    app_version: u32,
    flags: u32,
    supported_version: u32,
    app_uid: CtlApplicationId,
}

#[repr(C)]
#[derive(Default)]
struct CtlAdapterBdf {
    bus: u8,
    device: u8,
    function: u8,
}

#[repr(C)]
#[derive(Default)]
struct CtlFirmwareVersion {
    major: u64,
    minor: u64,
    build: u64,
}

#[repr(C)]
struct CtlDeviceAdapterProperties {
    size: u32,
    version: u8,
    p_device_id: *mut c_void,
    device_id_size: u32,
    device_type: u32,
    supported_subfunction_flags: u32,
    driver_version: u64,
    firmware_version: CtlFirmwareVersion,
    pci_vendor_id: u32,
    pci_device_id: u32,
    rev_id: u32,
    num_eus_per_sub_slice: u32,
    num_sub_slices_per_slice: u32,
    num_slices: u32,
    name: [u8; CTL_MAX_DEVICE_NAME_LEN],
    graphics_adapter_properties: u32,
    frequency: u32,
    pci_subsys_id: u16,
    pci_subsys_vendor_id: u16,
    adapter_bdf: CtlAdapterBdf,
    num_xe_cores: u32,
    reserved: [u8; CTL_MAX_RESERVED_SIZE],
}

/// 8-byte aligned storage matching `ctl_data_value_t` (a C union holding up to `u64`/`f64`).
#[repr(C, align(8))]
#[derive(Clone, Copy, Default)]
struct CtlDataValue([u8; 8]);

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CtlOcTelemetryItem {
    b_supported: u8,
    units: u32,
    data_type: u32,
    value: CtlDataValue,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CtlPsuInfo {
    b_supported: u8,
    psu_type: u32,
    energy_counter: CtlOcTelemetryItem,
    voltage: CtlOcTelemetryItem,
}

#[repr(C)]
struct CtlPowerTelemetry {
    size: u32,
    version: u8,
    time_stamp: CtlOcTelemetryItem,
    gpu_energy_counter: CtlOcTelemetryItem,
    gpu_voltage: CtlOcTelemetryItem,
    gpu_current_clock_frequency: CtlOcTelemetryItem,
    gpu_current_temperature: CtlOcTelemetryItem,
    global_activity_counter: CtlOcTelemetryItem,
    render_compute_activity_counter: CtlOcTelemetryItem,
    media_activity_counter: CtlOcTelemetryItem,
    gpu_power_limited: u8,
    gpu_temperature_limited: u8,
    gpu_current_limited: u8,
    gpu_voltage_limited: u8,
    gpu_utilization_limited: u8,
    vram_energy_counter: CtlOcTelemetryItem,
    vram_voltage: CtlOcTelemetryItem,
    vram_current_clock_frequency: CtlOcTelemetryItem,
    vram_current_effective_frequency: CtlOcTelemetryItem,
    vram_read_bandwidth_counter: CtlOcTelemetryItem,
    vram_write_bandwidth_counter: CtlOcTelemetryItem,
    vram_current_temperature: CtlOcTelemetryItem,
    vram_power_limited: u8,
    vram_temperature_limited: u8,
    vram_current_limited: u8,
    vram_voltage_limited: u8,
    vram_utilization_limited: u8,
    total_card_energy_counter: CtlOcTelemetryItem,
    psu: [CtlPsuInfo; CTL_PSU_COUNT],
    fan_speed: [CtlOcTelemetryItem; CTL_FAN_COUNT],
    gpu_vr_temp: CtlOcTelemetryItem,
    vram_vr_temp: CtlOcTelemetryItem,
    sa_vr_temp: CtlOcTelemetryItem,
    gpu_effective_clock: CtlOcTelemetryItem,
    gpu_over_voltage_percent: CtlOcTelemetryItem,
    gpu_power_percent: CtlOcTelemetryItem,
    gpu_temperature_percent: CtlOcTelemetryItem,
    vram_read_bandwidth: CtlOcTelemetryItem,
    vram_write_bandwidth: CtlOcTelemetryItem,
}

impl Default for CtlPowerTelemetry {
    fn default() -> Self {
        // SAFETY: CtlPowerTelemetry is a plain C struct where all-zero bytes are valid.
        unsafe { std::mem::zeroed() }
    }
}

struct IgclRuntime {
    api_handle: *mut c_void,
    telemetry_get: PowerTelemetryGetFn,
    close: CloseFn,
    dll: HMODULE,
}

impl Drop for IgclRuntime {
    fn drop(&mut self) {
        if !self.api_handle.is_null() {
            // SAFETY: api_handle was initialized by ctlInit and close was resolved from self.dll.
            unsafe { (self.close)(self.api_handle) };
        }
        if !self.dll.is_null() {
            // SAFETY: self.dll is a valid module handle from LoadLibraryExW, freed after ctlClose.
            unsafe { FreeLibrary(self.dll) };
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct IntelMetrics {
    pub power_w: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub gpu_clock_mhz: Option<f64>,
    pub vram_temp: Option<f64>,
    pub fan_rpm: Option<f64>,
    pub fan_pct: Option<f64>,
    pub throttle_thermal: bool,
    pub throttle_power: bool,
}

pub struct IgclGpu {
    pub bus: u32,
    device: *mut c_void,
    has_power: bool,
    has_gpu_temp: bool,
    has_gpu_clock: bool,
    has_vram_temp: bool,
    has_fan_rpm: bool,
    has_fan_pct: bool,
    use_total_card_energy: bool,
    last_energy: Option<(f64, f64)>,
    rt: Rc<IgclRuntime>,
}

fn decode_item(item: &CtlOcTelemetryItem) -> Option<f64> {
    if item.b_supported == 0 {
        return None;
    }
    let b = item.value.0;
    let v = match item.data_type {
        CTL_DATA_TYPE_INT8 => f64::from(i8::from_ne_bytes([b[0]])),
        CTL_DATA_TYPE_UINT8 => f64::from(b[0]),
        CTL_DATA_TYPE_INT16 => f64::from(i16::from_ne_bytes([b[0], b[1]])),
        CTL_DATA_TYPE_UINT16 => f64::from(u16::from_ne_bytes([b[0], b[1]])),
        CTL_DATA_TYPE_INT32 => f64::from(i32::from_ne_bytes([b[0], b[1], b[2], b[3]])),
        CTL_DATA_TYPE_UINT32 => f64::from(u32::from_ne_bytes([b[0], b[1], b[2], b[3]])),
        CTL_DATA_TYPE_INT64 => i64::from_ne_bytes(b) as f64,
        CTL_DATA_TYPE_UINT64 => u64::from_ne_bytes(b) as f64,
        CTL_DATA_TYPE_FLOAT => f64::from(f32::from_ne_bytes([b[0], b[1], b[2], b[3]])),
        CTL_DATA_TYPE_DOUBLE => f64::from_ne_bytes(b),
        _ => return None,
    };
    v.is_finite().then_some(v)
}

fn power_from_energy_delta(prev: (f64, f64), curr: (f64, f64)) -> Option<f64> {
    let (e0, t0) = prev;
    let (e1, t1) = curr;
    let dt = t1 - t0;
    let de = e1 - e0;
    if !dt.is_finite() || !de.is_finite() || dt <= 0.05 || dt >= 30.0 || de < 0.0 {
        return None;
    }
    let w = de / dt;
    (w.is_finite() && (0.0..=1500.0).contains(&w)).then_some(w)
}

fn filter_vram_temp(v: f64) -> Option<f64> {
    (v.is_finite() && (1.0..=130.0).contains(&v)).then_some(v)
}

/// GPU die temperature (°C); 0 means "not sampled" on idle iGPUs.
fn filter_gpu_temp(v: f64) -> Option<f64> {
    filter_vram_temp(v)
}

/// `gpuCurrentClockFrequency` is in MHz; Arc/Xe boost tops out around 3 GHz.
fn filter_gpu_clock(v: f64) -> Option<f64> {
    (v.is_finite() && (0.0..=5000.0).contains(&v)).then_some(v)
}

/// (RPM, percent): the item says which of the two it holds.
fn fan_speed(item: &CtlOcTelemetryItem) -> (Option<f64>, Option<f64>) {
    let v = decode_item(item);
    let within = |unit: u32, max: f64| v.filter(|v| item.units == unit && (0.0..=max).contains(v));
    (within(CTL_UNITS_ANGULAR_SPEED_RPM, 10_000.0), within(CTL_UNITS_PERCENT, 100.0))
}

/// Request for `ctlGetDeviceProperties`. As in Intel's sample, `pDeviceID` gets room for the adapter LUID.
fn device_properties(luid: &mut LUID) -> CtlDeviceAdapterProperties {
    // SAFETY: CtlDeviceAdapterProperties is a plain C struct where all-zero bytes are valid.
    let mut props: CtlDeviceAdapterProperties = unsafe { std::mem::zeroed() };
    props.size = size_of::<CtlDeviceAdapterProperties>() as u32;
    // Version 2 populates adapter_bdf.
    props.version = 2;
    props.p_device_id = std::ptr::from_mut(luid).cast();
    props.device_id_size = size_of::<LUID>() as u32;
    props
}

fn get_telemetry(rt: &IgclRuntime, device: *mut c_void) -> Option<CtlPowerTelemetry> {
    if device.is_null() {
        return None;
    }
    let mut t = CtlPowerTelemetry { size: size_of::<CtlPowerTelemetry>() as u32, version: 1, ..Default::default() };
    // SAFETY: device is a valid IGCL handle from ctlEnumerateDevices and t is initialized with its exact size.
    let rc = unsafe { (rt.telemetry_get)(device, &mut t) };
    (rc == CTL_RESULT_SUCCESS).then_some(t)
}

impl IgclGpu {
    /// Intel GPUs exposing telemetry through IGCL; empty without `ControlLib.dll`.
    pub fn probe() -> Vec<IgclGpu> {
        let dll_name = super::wide("ControlLib.dll");
        // SAFETY: LOAD_LIBRARY_SEARCH_SYSTEM32 restricts search strictly to System32 (LocalSystem safe).
        let dll = unsafe { LoadLibraryExW(dll_name.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        if dll.is_null() {
            return Vec::new();
        }
        // SAFETY: dll is a valid module handle from LoadLibraryExW.
        let (Some(init_p), Some(enum_p), Some(props_p), Some(telem_p), Some(close_p)) = (unsafe {
            (
                GetProcAddress(dll, c"ctlInit".as_ptr().cast()),
                GetProcAddress(dll, c"ctlEnumerateDevices".as_ptr().cast()),
                GetProcAddress(dll, c"ctlGetDeviceProperties".as_ptr().cast()),
                GetProcAddress(dll, c"ctlPowerTelemetryGet".as_ptr().cast()),
                GetProcAddress(dll, c"ctlClose".as_ptr().cast()),
            )
        }) else {
            // SAFETY: dll is valid and no API handle was created.
            unsafe { FreeLibrary(dll) };
            return Vec::new();
        };

        // SAFETY: IGCL C exports use CTL_APICALL (`__cdecl` / `extern "C"`) with these exact signatures.
        let (init, enum_devices, get_props, telemetry_get, close) = unsafe {
            (
                std::mem::transmute::<RawFn, InitFn>(init_p),
                std::mem::transmute::<RawFn, EnumDevicesFn>(enum_p),
                std::mem::transmute::<RawFn, GetDevicePropsFn>(props_p),
                std::mem::transmute::<RawFn, PowerTelemetryGetFn>(telem_p),
                std::mem::transmute::<RawFn, CloseFn>(close_p),
            )
        };

        let mut args = CtlInitArgs {
            size: size_of::<CtlInitArgs>() as u32,
            version: 0,
            app_version: (1u32 << 16) | 1,
            flags: CTL_INIT_FLAG_USE_LEVEL_ZERO,
            supported_version: 0,
            app_uid: CtlApplicationId::default(),
        };
        let mut api_handle: *mut c_void = std::ptr::null_mut();
        // SAFETY: args and api_handle are valid writable pointers matching ctlInit.
        if unsafe { init(&mut args, &mut api_handle) } != CTL_RESULT_SUCCESS || api_handle.is_null() {
            // SAFETY: ctlInit failed so only FreeLibrary is needed.
            unsafe { FreeLibrary(dll) };
            return Vec::new();
        }
        let rt = Rc::new(IgclRuntime { api_handle, telemetry_get, close, dll });

        let mut count = 0u32;
        // SAFETY: api_handle is valid; null buffer queries the device count.
        if unsafe { enum_devices(rt.api_handle, &mut count, std::ptr::null_mut()) } != CTL_RESULT_SUCCESS || count == 0 {
            return Vec::new();
        }
        let mut count = count.min(64);
        let mut handles: Vec<*mut c_void> = vec![std::ptr::null_mut(); count as usize];
        // SAFETY: handles has space for `count` pointers matching ctlEnumerateDevices.
        if unsafe { enum_devices(rt.api_handle, &mut count, handles.as_mut_ptr()) } != CTL_RESULT_SUCCESS {
            return Vec::new();
        }
        handles.truncate((count as usize).min(handles.len()));

        let mut out = Vec::new();
        for device in handles {
            if device.is_null() {
                continue;
            }
            let mut luid = LUID { LowPart: 0, HighPart: 0 };
            let mut props = device_properties(&mut luid);
            // SAFETY: device is non-null from ctlEnumerateDevices, props is sized properly and `luid` outlives the call.
            if unsafe { get_props(device, &mut props) } != CTL_RESULT_SUCCESS {
                continue;
            }
            let Some(t) = get_telemetry(&rt, device) else {
                continue;
            };
            let ts = decode_item(&t.time_stamp);
            let total_e = decode_item(&t.total_card_energy_counter);
            let gpu_e = decode_item(&t.gpu_energy_counter);
            let use_total_card_energy = total_e.is_some();
            let last_energy = ts.and_then(|time| total_e.or(gpu_e).map(|e| (e, time)));
            let has_power = last_energy.is_some();
            let has_gpu_temp = decode_item(&t.gpu_current_temperature).and_then(filter_gpu_temp).is_some();
            // A supported clock may legitimately read 0 MHz on an idle iGPU (RC6): `b_supported` is enough.
            let has_gpu_clock = decode_item(&t.gpu_current_clock_frequency).and_then(filter_gpu_clock).is_some();
            let has_vram_temp = decode_item(&t.vram_current_temperature).and_then(filter_vram_temp).is_some();
            let (fan_rpm, fan_pct) = fan_speed(&t.fan_speed[0]);

            out.push(IgclGpu {
                bus: u32::from(props.adapter_bdf.bus),
                device,
                has_power,
                has_gpu_temp,
                has_gpu_clock,
                has_vram_temp,
                has_fan_rpm: fan_rpm.is_some(),
                has_fan_pct: fan_pct.is_some(),
                use_total_card_energy,
                last_energy,
                rt: Rc::clone(&rt),
            });
        }
        out
    }

    pub fn has_power(&self) -> bool {
        self.has_power
    }

    pub fn has_gpu_temp(&self) -> bool {
        self.has_gpu_temp
    }

    pub fn has_gpu_clock(&self) -> bool {
        self.has_gpu_clock
    }

    pub fn has_vram_temp(&self) -> bool {
        self.has_vram_temp
    }

    pub fn has_fan_rpm(&self) -> bool {
        self.has_fan_rpm
    }

    pub fn has_fan_pct(&self) -> bool {
        self.has_fan_pct
    }

    pub fn has_throttle(&self) -> bool {
        true
    }

    pub fn read_metrics(&mut self) -> Option<IntelMetrics> {
        let t = get_telemetry(&self.rt, self.device)?;
        let energy_item = if self.use_total_card_energy { &t.total_card_energy_counter } else { &t.gpu_energy_counter };
        let power_w = match (decode_item(energy_item), decode_item(&t.time_stamp)) {
            (Some(e), Some(ts)) => {
                let curr = (e, ts);
                let w = self.last_energy.and_then(|prev| power_from_energy_delta(prev, curr));
                self.last_energy = Some(curr);
                w
            }
            _ => None,
        };
        let vram_temp = decode_item(&t.vram_current_temperature).and_then(filter_vram_temp);
        let (fan_rpm, fan_pct) = fan_speed(&t.fan_speed[0]);
        Some(IntelMetrics {
            power_w,
            gpu_temp: decode_item(&t.gpu_current_temperature).and_then(filter_gpu_temp),
            gpu_clock_mhz: decode_item(&t.gpu_current_clock_frequency).and_then(filter_gpu_clock),
            vram_temp,
            fan_rpm,
            fan_pct,
            throttle_thermal: t.gpu_temperature_limited != 0,
            throttle_power: t.gpu_power_limited != 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of};

    fn item_with(data_type: u32, bytes: [u8; 8]) -> CtlOcTelemetryItem {
        CtlOcTelemetryItem { b_supported: 1, units: 0, data_type, value: CtlDataValue(bytes) }
    }

    #[test]
    fn struct_layouts() {
        assert_eq!(size_of::<CtlOcTelemetryItem>(), 24);
        assert_eq!(align_of::<CtlOcTelemetryItem>(), 8);
        assert_eq!(offset_of!(CtlOcTelemetryItem, value), 16);

        assert_eq!(size_of::<CtlPsuInfo>(), 56);
        assert_eq!(align_of::<CtlPsuInfo>(), 8);

        assert_eq!(size_of::<CtlDeviceAdapterProperties>(), 320);
        assert_eq!(offset_of!(CtlDeviceAdapterProperties, name), 88);
        assert_eq!(offset_of!(CtlDeviceAdapterProperties, adapter_bdf), 200);
        assert_eq!(offset_of!(CtlDeviceAdapterProperties, num_xe_cores), 204);
        assert_eq!(offset_of!(CtlDeviceAdapterProperties, reserved), 208);

        assert_eq!(size_of::<CtlPowerTelemetry>(), 1024);
        assert_eq!(offset_of!(CtlPowerTelemetry, gpu_current_clock_frequency), 80);
        assert_eq!(offset_of!(CtlPowerTelemetry, gpu_current_temperature), 104);
        assert_eq!(offset_of!(CtlPowerTelemetry, gpu_power_limited), 200);
        assert_eq!(offset_of!(CtlPowerTelemetry, gpu_temperature_limited), 201);
        assert_eq!(offset_of!(CtlPowerTelemetry, vram_current_temperature), 352);
        assert_eq!(offset_of!(CtlPowerTelemetry, total_card_energy_counter), 384);
        assert_eq!(offset_of!(CtlPowerTelemetry, psu), 408);
        assert_eq!(offset_of!(CtlPowerTelemetry, fan_speed), 688);
    }

    #[test]
    fn telemetry_item_decoding() {
        let unsupported = CtlOcTelemetryItem { b_supported: 0, units: 0, data_type: CTL_DATA_TYPE_DOUBLE, value: CtlDataValue(42.0f64.to_ne_bytes()) };
        assert_eq!(decode_item(&unsupported), None);

        assert_eq!(decode_item(&item_with(CTL_DATA_TYPE_INT8, [(-5i8).to_ne_bytes()[0], 0, 0, 0, 0, 0, 0, 0])), Some(-5.0));
        assert_eq!(decode_item(&item_with(CTL_DATA_TYPE_UINT8, [250, 0, 0, 0, 0, 0, 0, 0])), Some(250.0));

        let i16b = (-1234i16).to_ne_bytes();
        assert_eq!(decode_item(&item_with(CTL_DATA_TYPE_INT16, [i16b[0], i16b[1], 0, 0, 0, 0, 0, 0])), Some(-1234.0));
        let u16b = 54321u16.to_ne_bytes();
        assert_eq!(decode_item(&item_with(CTL_DATA_TYPE_UINT16, [u16b[0], u16b[1], 0, 0, 0, 0, 0, 0])), Some(54321.0));

        let i32b = (-99_000i32).to_ne_bytes();
        assert_eq!(decode_item(&item_with(CTL_DATA_TYPE_INT32, [i32b[0], i32b[1], i32b[2], i32b[3], 0, 0, 0, 0])), Some(-99_000.0));
        let u32b = 3_000_000u32.to_ne_bytes();
        assert_eq!(decode_item(&item_with(CTL_DATA_TYPE_UINT32, [u32b[0], u32b[1], u32b[2], u32b[3], 0, 0, 0, 0])), Some(3_000_000.0));

        assert_eq!(decode_item(&item_with(CTL_DATA_TYPE_INT64, (-7_000_000_000i64).to_ne_bytes())), Some(-7_000_000_000.0));
        assert_eq!(decode_item(&item_with(CTL_DATA_TYPE_UINT64, 9_000_000_000u64.to_ne_bytes())), Some(9_000_000_000.0));

        let f32b = 12.5f32.to_ne_bytes();
        assert_eq!(decode_item(&item_with(CTL_DATA_TYPE_FLOAT, [f32b[0], f32b[1], f32b[2], f32b[3], 0, 0, 0, 0])), Some(12.5));
        assert_eq!(decode_item(&item_with(CTL_DATA_TYPE_DOUBLE, 73.25f64.to_ne_bytes())), Some(73.25));
        assert_eq!(decode_item(&item_with(CTL_DATA_TYPE_DOUBLE, f64::NAN.to_ne_bytes())), None);
        assert_eq!(decode_item(&item_with(99, [0; 8])), None);
    }

    #[test]
    fn energy_delta_math() {
        assert_eq!(power_from_energy_delta((100.0, 1.0), (250.0, 2.0)), Some(150.0));
        assert_eq!(power_from_energy_delta((100.0, 1.0), (100.0, 2.0)), Some(0.0));
        // Negative energy (wrap/reset).
        assert_eq!(power_from_energy_delta((200.0, 1.0), (100.0, 2.0)), None);
        // dt too small or too large.
        assert_eq!(power_from_energy_delta((100.0, 0.0), (105.0, 0.05)), None);
        assert_eq!(power_from_energy_delta((100.0, 1.0), (105.0, 1.04)), None);
        assert_eq!(power_from_energy_delta((100.0, 1.0), (200.0, 31.0)), None);
        // Exceeds sanity cap.
        assert_eq!(power_from_energy_delta((0.0, 0.0), (2000.0, 1.0)), None);
        // NaN / Inf.
        assert_eq!(power_from_energy_delta((f64::NAN, 0.0), (100.0, 1.0)), None);
        assert_eq!(power_from_energy_delta((0.0, 0.0), (100.0, f64::INFINITY)), None);
    }

    #[test]
    fn gpu_temp_and_clock_filters() {
        assert_eq!(filter_gpu_temp(54.0), Some(54.0));
        assert_eq!(filter_gpu_temp(0.0), None);
        assert_eq!(filter_gpu_temp(f64::NAN), None);
        assert_eq!(filter_gpu_clock(2850.0), Some(2850.0));
        assert_eq!(filter_gpu_clock(0.0), Some(0.0));
        assert_eq!(filter_gpu_clock(-1.0), None);
        assert_eq!(filter_gpu_clock(1e9), None);
    }

    #[test]
    fn fan_units_tell_rpm_from_percent() {
        let fan = |units, v: f64| CtlOcTelemetryItem { units, ..item_with(CTL_DATA_TYPE_DOUBLE, v.to_ne_bytes()) };
        assert_eq!(fan_speed(&fan(CTL_UNITS_ANGULAR_SPEED_RPM, 1450.0)), (Some(1450.0), None));
        assert_eq!(fan_speed(&fan(CTL_UNITS_PERCENT, 40.0)), (None, Some(40.0)));
        assert_eq!(fan_speed(&fan(CTL_UNITS_PERCENT, 140.0)), (None, None));
        assert_eq!(fan_speed(&fan(0, 40.0)), (None, None));
    }

    #[test]
    fn device_properties_ask_for_the_luid() {
        let mut luid = LUID { LowPart: 0, HighPart: 0 };
        let p = device_properties(&mut luid);
        assert_eq!((p.p_device_id, p.device_id_size), (std::ptr::from_mut(&mut luid).cast(), 8));
        assert_eq!((p.size, p.version), (320, 2));
    }

    #[test]
    fn probe_without_dll_is_safe() {
        // Must not panic or crash when ControlLib.dll is absent or no Intel GPU is present.
        let _ = IgclGpu::probe();
    }
}
