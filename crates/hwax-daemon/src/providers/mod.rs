#[cfg(not(feature = "nvml"))]
mod adlx;
mod battery;
mod cpu;
mod dimm;
#[cfg(not(feature = "nvml"))]
mod gpu;
#[cfg(not(feature = "nvml"))]
mod igcl;
mod memory;
mod network;
#[cfg(feature = "nvml")]
mod nvidia;
#[cfg(not(feature = "nvml"))]
mod nvapi;
mod pawnio;
mod pdh;
mod port;
pub mod report;
#[cfg(test)]
mod sim;
mod slots;
mod storage;
mod superio;

use crate::provider::HardwareProvider;
pub use pawnio::{kernel_status, set_disabled as pawnio_disabled};

/// Providers that need the PawnIO driver (removed together when the user disables it).
pub const PAWNIO_PROVIDERS: [&str; 3] = [pawnio::NAME, superio::NAME, dimm::NAME];
use hwax_protocol::{SensorCategory, SensorDescriptor, SensorUnit};

pub const MIB: f64 = 1024.0 * 1024.0;
pub const GIB: f64 = MIB * 1024.0;

pub fn pawnio(name: &str) -> Option<Box<dyn HardwareProvider>> {
    match name {
        pawnio::NAME => Some(Box::<pawnio::PawnCpu>::default()),
        superio::NAME => Some(Box::<superio::SuperIo>::default()),
        dimm::NAME => Some(Box::<dimm::Dimm>::default()),
        _ => None,
    }
}

pub fn all(pawnio_enabled: bool) -> Vec<Box<dyn HardwareProvider>> {
    let mut v: Vec<Box<dyn HardwareProvider>> = vec![
        Box::<cpu::Cpu>::default(),
        Box::new(memory::Memory),
        #[cfg(feature = "nvml")]
        Box::<nvidia::Nvidia>::default(),
        #[cfg(not(feature = "nvml"))]
        Box::<gpu::GpuKmt>::default(),
        Box::<storage::Storage>::default(),
        Box::<network::Network>::default(),
        Box::<battery::Battery>::default(),
    ];
    if pawnio_enabled {
        v.splice(1..1, PAWNIO_PROVIDERS.iter().filter_map(|n| pawnio(n)));
    }
    v
}

pub fn desc(
    id: String,
    device: &str,
    name: impl Into<String>,
    category: SensorCategory,
    unit: SensorUnit,
    min_expected: f64,
    max_expected: f64,
) -> SensorDescriptor {
    SensorDescriptor { id, device: device.to_string(), name: name.into(), category, unit, min_expected, max_expected }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// HKLM REG_SZ value.
pub fn reg_sz(key: &str, val: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
    let (key, val) = (wide(key), wide(val));
    let mut buf = [0u16; 512];
    let mut cb = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), val.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut cb)
    };
    (rc == 0).then(|| from_wide(&buf)).filter(|s| !s.is_empty())
}

pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n]).trim().to_string()
}

/// # Safety
/// `p` must be null or point to a NUL-terminated UTF-16 string.
pub unsafe fn from_pwstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    from_wide(std::slice::from_raw_parts(p, n))
}
