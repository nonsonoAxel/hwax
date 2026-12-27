//! Where a device is plugged in: PCIe link and whether the port belongs to the CPU or the chipset.
//! Read from the PnP properties Windows fills when the device starts (no driver, no admin). The link is the one
//! negotiated then: a GPU that drops to PCIe 1.0 at idle still shows the real one.
use super::{from_wide, wide};
use hwax_protocol::{DevicePort, PcieLink, PortBus, PortRoot};
use std::ptr::null_mut;
use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Devices::Properties::{
    DEVPKEY_Device_Address, DEVPKEY_Device_BusNumber, DEVPKEY_Device_InstanceId, DEVPROP_TYPE_UINT32,
};
use windows_sys::Win32::Foundation::DEVPROPKEY;
use windows_sys::Win32::System::Ioctl::GUID_DEVINTERFACE_DISK;

/// DEVPKEY_PciDevice_* (pciprop.h).
const fn pci_key(pid: u32) -> DEVPROPKEY {
    DEVPROPKEY { fmtid: GUID::from_u128(0x3ab22e31_8264_4b4e_9af5_a8d2d8e33e62), pid }
}
const CURRENT_LINK_SPEED: DEVPROPKEY = pci_key(9);
const CURRENT_LINK_WIDTH: DEVPROPKEY = pci_key(10);
const MAX_LINK_SPEED: DEVPROPKEY = pci_key(11);
const MAX_LINK_WIDTH: DEVPROPKEY = pci_key(12);

#[cfg_attr(feature = "nvml", allow(dead_code))]
const DISPLAY_CLASS: &str = "{4d36e968-e325-11ce-bfc1-08002be10318}";
const AMD: u16 = 0x1022;
const AMD_GPU: u16 = 0x1002;
const INTEL: u16 = 0x8086;
const MAX_DEPTH: usize = 32;

/// A PCI bridge above a device.
#[derive(Clone, Copy, Debug)]
struct Bridge {
    vendor: u16,
    /// Device number on its bus.
    number: u32,
}

fn prop_u32(dev: u32, key: &DEVPROPKEY) -> Option<u32> {
    let (mut ty, mut v, mut size) = (0, 0u32, 4u32);
    // SAFETY: `v` is a writable buffer of the `size` bytes passed.
    let rc = unsafe { CM_Get_DevNode_PropertyW(dev, key, &mut ty, (&raw mut v).cast(), &mut size, 0) };
    (rc == CR_SUCCESS && ty == DEVPROP_TYPE_UINT32).then_some(v)
}

fn parent(dev: u32) -> Option<u32> {
    let mut p = 0;
    // SAFETY: `p` is a writable u32.
    (unsafe { CM_Get_Parent(&mut p, dev, 0) } == CR_SUCCESS).then_some(p)
}

fn instance_id(dev: u32) -> Option<String> {
    let mut buf = [0u16; MAX_DEVICE_ID_LEN as usize + 1];
    // SAFETY: `buf` is a writable buffer of the length passed.
    let rc = unsafe { CM_Get_Device_IDW(dev, buf.as_mut_ptr(), buf.len() as u32, 0) };
    (rc == CR_SUCCESS).then(|| from_wide(&buf))
}

fn locate(id: &str) -> Option<u32> {
    let (id, mut dev) = (wide(id), 0);
    // SAFETY: `id` is NUL-terminated and `dev` writable.
    (unsafe { CM_Locate_DevNodeW(&mut dev, id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) } == CR_SUCCESS).then_some(dev)
}

/// `PCI\VEN_1022&DEV_14DB&...` => 0x1022.
fn pci_vendor(id: &str) -> Option<u16> {
    u16::from_str_radix(id.strip_prefix(r"PCI\VEN_")?.get(..4)?, 16).ok()
}

/// Splits a double-NUL-terminated list.
fn multi_sz(buf: &[u16]) -> impl Iterator<Item = String> + '_ {
    buf.split(|&c| c == 0).filter(|s| !s.is_empty()).map(from_wide)
}

/// Who owns the root port. `bridges` goes from the device up to the root port, never empty.
/// `None` = can't tell (Thunderbolt, add-in switches, other CPU vendors).
fn root_of(bridges: &[Bridge]) -> Option<PortRoot> {
    let (root, between) = bridges.split_last()?;
    match root.vendor {
        // Radeon cards have a switch of their own (1002); AMD chipsets are a switch with the CPU vendor id.
        AMD if between.iter().all(|b| b.vendor == AMD_GPU) => Some(PortRoot::Cpu),
        AMD if between.iter().any(|b| b.vendor == AMD) => Some(PortRoot::Chipset),
        // Fixed device numbers: 1 and 6 are the CPU's ports, 1A-1D the PCH's.
        INTEL if matches!(root.number, 1 | 6) => Some(PortRoot::Cpu),
        INTEL if (0x1A..=0x1D).contains(&root.number) => Some(PortRoot::Chipset),
        _ => None,
    }
}

/// Not a port: device on the root bus, or behind the bridges AMD CPUs use for their own parts (iGPU, USB).
fn built_in(bridges: &[Bridge]) -> bool {
    bridges.last().is_none_or(|r| r.vendor == AMD && matches!(r.number, 7 | 8))
}

/// Radeon and Arc cards sit behind their own switch: the GPU's link is internal to the card, not the slot's.
fn own_switch(vendor: u16, bridges: &[Bridge]) -> bool {
    bridges.len() > 1 && matches!(vendor, AMD_GPU | INTEL) && bridges[0].vendor == vendor
}

fn link(dev: u32) -> Option<PcieLink> {
    let get = |key| prop_u32(dev, &key).and_then(|v| u8::try_from(v).ok()).filter(|&v| v > 0);
    let (generation, width) = (get(CURRENT_LINK_SPEED)?, get(CURRENT_LINK_WIDTH)?);
    Some(PcieLink {
        generation,
        width,
        max_generation: get(MAX_LINK_SPEED).unwrap_or(generation),
        max_width: get(MAX_LINK_WIDTH).unwrap_or(width),
    })
}

/// The first PCI device from `dev` up (itself included), its vendor and the bridges above it.
fn pci_chain(mut dev: u32) -> Option<(u32, u16, Vec<Bridge>)> {
    let mut found: Option<(u32, u16)> = None;
    let mut bridges = Vec::new();
    for _ in 0..MAX_DEPTH {
        let vendor = instance_id(dev).as_deref().and_then(pci_vendor);
        match (found, vendor) {
            (None, Some(v)) => found = Some((dev, v)),
            (Some(_), Some(vendor)) => bridges.push(Bridge { vendor, number: prop_u32(dev, &DEVPKEY_Device_Address)? >> 16 }),
            (Some(_), None) => break,
            (None, None) => {}
        }
        let Some(p) = parent(dev) else { break };
        dev = p;
    }
    found.map(|(d, v)| (d, v, bridges))
}

fn pcie(dev: u32) -> Option<DevicePort> {
    let (dev, vendor, bridges) = pci_chain(dev)?;
    if built_in(&bridges) {
        return None;
    }
    let link = if own_switch(vendor, &bridges) { None } else { link(dev) };
    let root = root_of(&bridges);
    (link.is_some() || root.is_some()).then_some(DevicePort { bus: PortBus::Pcie, link, gbps: None, root })
}

fn usb() -> DevicePort {
    DevicePort { bus: PortBus::Usb, link: None, gbps: None, root: None }
}

/// Display adapter at a PCI location.
#[cfg_attr(feature = "nvml", allow(dead_code))]
pub fn gpu(bus: u32, device: u32, function: u32) -> Option<DevicePort> {
    let filter = wide(DISPLAY_CLASS);
    let flags = CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT;
    let mut len = 0;
    // SAFETY: `filter` is NUL-terminated and `len` writable.
    if unsafe { CM_Get_Device_ID_List_SizeW(&mut len, filter.as_ptr(), flags) } != CR_SUCCESS {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` has the length passed.
    if unsafe { CM_Get_Device_ID_ListW(filter.as_ptr(), buf.as_mut_ptr(), len, flags) } != CR_SUCCESS {
        return None;
    }
    let dev = multi_sz(&buf).filter_map(|id| locate(&id)).find(|&d| {
        prop_u32(d, &DEVPKEY_Device_BusNumber) == Some(bus)
            && prop_u32(d, &DEVPKEY_Device_Address) == Some(device << 16 | function)
    })?;
    pcie(dev)
}

/// Network adapter by interface GUID.
pub fn network(guid: u128) -> Option<DevicePort> {
    let h = format!("{guid:032X}");
    let guid = format!("{{{}-{}-{}-{}-{}}}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]);
    let key = format!(r"SYSTEM\CurrentControlSet\Control\Network\{{4D36E972-E325-11CE-BFC1-08002BE10318}}\{guid}\Connection");
    let id = super::reg_sz(&key, "PnPInstanceId")?;
    if id.starts_with(r"USB\") {
        return Some(usb());
    }
    pci_vendor(&id)?;
    pcie(locate(&id)?)
}

/// Interface paths of the disks present, to match with their `PhysicalDriveN` number.
pub fn disk_interfaces() -> Vec<String> {
    let mut len = 0;
    // SAFETY: a null device id lists the whole class; `len` is writable.
    let rc = unsafe {
        CM_Get_Device_Interface_List_SizeW(&mut len, &GUID_DEVINTERFACE_DISK, null_mut(), CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
    };
    if rc != CR_SUCCESS {
        return Vec::new();
    }
    let mut buf = vec![0u16; len as usize];
    // SAFETY: `buf` has the length passed.
    let rc = unsafe {
        CM_Get_Device_Interface_ListW(&GUID_DEVINTERFACE_DISK, null_mut(), buf.as_mut_ptr(), len, CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
    };
    if rc == CR_SUCCESS { multi_sz(&buf).collect() } else { Vec::new() }
}

/// Disk by interface path. `sata_gbps`: link speed the drive reports, SATA only.
pub fn disk(interface: Option<&str>, bus: PortBus, sata_gbps: Option<f64>) -> Option<DevicePort> {
    let pci = || {
        let path = wide(interface?);
        let mut id = [0u16; MAX_DEVICE_ID_LEN as usize + 1];
        let (mut ty, mut size) = (0, size_of_val(&id) as u32);
        // SAFETY: `path` is NUL-terminated and `id` a writable buffer of `size` bytes.
        let rc = unsafe {
            CM_Get_Device_Interface_PropertyW(path.as_ptr(), &DEVPKEY_Device_InstanceId, &mut ty, id.as_mut_ptr().cast(), &mut size, 0)
        };
        if rc != CR_SUCCESS {
            return None;
        }
        pcie(locate(&from_wide(&id))?)
    };
    match bus {
        PortBus::Pcie => pci(),
        // The PCIe link would be the SATA controller's.
        PortBus::Sata => Some(DevicePort { bus, link: None, gbps: sata_gbps, root: pci().and_then(|p| p.root) }),
        PortBus::Usb => Some(usb()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(b: &[(u16, u32)]) -> Vec<Bridge> {
        b.iter().map(|&(vendor, number)| Bridge { vendor, number }).collect()
    }

    #[test]
    fn root_port_owner() {
        // X670E: M.2 on the CPU, and behind both chipset chips.
        assert_eq!(root_of(&chain(&[(AMD, 1)])), Some(PortRoot::Cpu));
        assert_eq!(root_of(&chain(&[(AMD, 0), (AMD, 0), (AMD, 8), (AMD, 0), (AMD, 2)])), Some(PortRoot::Chipset));
        // Radeon in the CPU slot, then in a chipset slot.
        assert_eq!(root_of(&chain(&[(AMD_GPU, 0), (AMD_GPU, 0), (AMD, 1)])), Some(PortRoot::Cpu));
        assert_eq!(root_of(&chain(&[(AMD_GPU, 0), (AMD_GPU, 0), (AMD, 0), (AMD, 0), (AMD, 2)])), Some(PortRoot::Chipset));
        // Intel: CPU slot, CPU M.2, PCH, Thunderbolt.
        assert_eq!(root_of(&chain(&[(INTEL, 1)])), Some(PortRoot::Cpu));
        assert_eq!(root_of(&chain(&[(INTEL, 6)])), Some(PortRoot::Cpu));
        assert_eq!(root_of(&chain(&[(INTEL, 0x1D)])), Some(PortRoot::Chipset));
        assert_eq!(root_of(&chain(&[(INTEL, 0), (INTEL, 7)])), None);
        // Third-party switch card, other CPU vendor.
        assert_eq!(root_of(&chain(&[(0x1B21, 0), (AMD, 1)])), None);
        assert_eq!(root_of(&chain(&[(0x17CB, 0)])), None);
    }

    #[test]
    fn built_in_parts_and_card_switches() {
        assert!(built_in(&[]));
        assert!(built_in(&chain(&[(AMD, 8)])));
        assert!(!built_in(&chain(&[(AMD, 1)])));
        assert!(!built_in(&chain(&[(INTEL, 8)])));
        assert!(own_switch(AMD_GPU, &chain(&[(AMD_GPU, 0), (AMD_GPU, 0), (AMD, 1)])));
        assert!(own_switch(INTEL, &chain(&[(INTEL, 1), (INTEL, 0), (INTEL, 1)])));
        assert!(!own_switch(INTEL, &chain(&[(INTEL, 0x1C)])));
        assert!(!own_switch(0x10DE, &chain(&[(AMD, 1)])));
    }

    #[test]
    fn ids_and_lists() {
        assert_eq!(pci_vendor(r"PCI\VEN_10DE&DEV_2C02"), Some(0x10DE));
        assert_eq!(pci_vendor(r"USB\VID_0BDA&PID_8156"), None);
        let list: Vec<u16> = "a\0bc\0\0".encode_utf16().collect();
        assert_eq!(multi_sz(&list).collect::<Vec<_>>(), ["a", "bc"]);
    }
}
