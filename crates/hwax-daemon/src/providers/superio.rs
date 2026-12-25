//! Motherboard Super I/O (fans, voltages, temperatures) through PawnIO's signed LpcIO module.
//! Supported: Nuvoton NCT6687D (MSI boards), Nuvoton NCT6791D..NCT6799D / NCT6796D-S / NCT6701D,
//! ITE IT86xx/IT87xx environment controllers (main and secondary chip).
//! Register maps and per-board labels/dividers (SMBIOS board vendor + product, `superio_boards.rs`) from
//! LibreHardwareMonitor / Linux hwmon; unknown boards get LHM's generic names. Other chips expose nothing.
#[path = "superio_boards.rs"]
mod boards;

use super::desc;
use super::report::{self, Section};
use boards::{Family, Labels, Vendor};
use super::pawnio::{Lib, Module};
use crate::provider::{HardwareProvider, Readings};
use anyhow::{bail, Result};
use hwax_protocol::{SensorCategory::Motherboard as Cat, SensorDescriptor, SensorId, SensorUnit as U};
use std::cell::Cell;
use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

static LPC_MODULE: &[u8] = include_bytes!("../../pawnio/LpcIO.bin");
pub const NAME: &str = "superio";

const NCT6687D: u16 = 0xD592;
const HWM_LDN: u64 = 0x0B;
const ITE_EC_LDN: u64 = 0x04;
const EC_PAGE: u64 = 4;
const EC_INDEX: u64 = 5;
const EC_DATA: u64 = 6;
const EC_PAGE_FREE: u64 = 0xFF;
const NUVOTON_VENDOR: u16 = 0x5CA3;

/// Named mutexes shared by HWiNFO, LibreHardwareMonitor, etc. to serialise Super I/O (ISA) and SMBus access.
pub(super) struct IsaLock(HANDLE);

pub(super) const ISA_MUTEX: &str = r"Global\Access_ISABUS.HTP.Method";
pub(super) const SMBUS_MUTEX: &str = r"Global\Access_SMBUS.HTP.Method";

impl IsaLock {
    pub(super) fn new(name: &str) -> Option<Self> {
        let mut sd = std::ptr::null_mut();
        // Everyone may wait on and release it (other monitoring tools must keep working when we create it first), not change its DACL.
        let sddl = super::wide("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x00100001;;;WD)");
        let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) };
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
        let name = super::wide(name);
        let h = unsafe { CreateMutexW(if ok != 0 { &sa } else { std::ptr::null() }, 0, name.as_ptr()) };
        if ok != 0 {
            unsafe { LocalFree(sd) };
        }
        (!h.is_null()).then_some(IsaLock(h))
    }
    /// No OS mutex: always free.
    #[cfg(test)]
    pub(super) fn sim() -> Self {
        IsaLock(std::ptr::null_mut())
    }
    pub(super) fn hold(&self) -> Option<IsaGuard<'_>> {
        #[cfg(test)]
        if self.0.is_null() {
            return Some(IsaGuard(self));
        }
        matches!(unsafe { WaitForSingleObject(self.0, 100) }, WAIT_OBJECT_0 | WAIT_ABANDONED).then_some(IsaGuard(self))
    }
}

impl Drop for IsaLock {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

pub(super) struct IsaGuard<'a>(&'a IsaLock);

impl Drop for IsaGuard<'_> {
    fn drop(&mut self) {
        unsafe { ReleaseMutex(self.0 .0) };
    }
}

struct Ite {
    id: u16,
    name: &'static str,
    volts: usize,
    temps: usize,
    fans: usize,
    gain: f64,
}

const fn ite(id: u16, name: &'static str, volts: usize, temps: usize, fans: usize, gain: f64) -> Ite {
    Ite { id, name, volts, temps, fans, gain }
}

const ITE: &[Ite] = &[
    ite(0x8613, "IT8613E", 10, 4, 5, 0.012),
    ite(0x8620, "IT8620E", 9, 3, 5, 0.012),
    ite(0x8625, "IT8625E", 7, 3, 6, 0.011),
    ite(0x8628, "IT8628E", 10, 6, 6, 0.012),
    ite(0x8631, "IT8631E", 9, 2, 2, 0.012),
    ite(0x8638, "IT8638E", 9, 2, 2, 0.012),
    ite(0x8655, "IT8655E", 9, 6, 3, 0.0109),
    ite(0x8665, "IT8665E", 9, 6, 6, 0.0109),
    ite(0x8686, "IT8686E", 10, 7, 6, 0.012),
    ite(0x8688, "IT8688E", 11, 6, 6, 0.012),
    ite(0x8689, "IT8689E", 10, 6, 6, 0.012),
    ite(0x8695, "IT87952E", 9, 3, 3, 0.011),
    ite(0x8696, "IT8696E", 10, 6, 6, 0.012),
    ite(0x8721, "IT8721F", 9, 3, 5, 0.012),
    ite(0x8728, "IT8728F", 9, 3, 5, 0.012),
    ite(0x8733, "IT8792E", 9, 3, 3, 0.011),
    ite(0x8771, "IT8771E", 9, 3, 5, 0.012),
    ite(0x8772, "IT8772E", 9, 3, 5, 0.012),
    ite(0x8790, "IT8790E", 9, 3, 5, 0.016),
];

/// Secondary-chip ITE parts (LHM `GetIteConfigurationsC`): IT87952E, IT8792E, IT8790E.
fn ite_second(d: &Ite) -> bool {
    matches!(d.id, 0x8695 | 0x8733 | 0x8790)
}

/// One NCT679x temperature channel (LHM `TemperatureSourceData`): `src` is the source it is labelled with
/// (0 = none), `reg` the value register (0 = none), `half`/`bit` the half-degree bit (`bit` <= 0 = none),
/// `sreg` the register naming the source actually monitored (0 = fixed `src`), `alt` a whole-degree
/// fallback register for `src` (0 = none).
#[derive(Clone, Copy)]
struct TSrc {
    src: u8,
    reg: u16,
    half: u16,
    bit: i8,
    sreg: u16,
    alt: u16,
}

const fn ts(src: u8, reg: u16, half: u16, bit: i8, sreg: u16, alt: u16) -> TSrc {
    TSrc { src, reg, half, bit, sreg, alt }
}
const fn tf(src: u8, reg: u16) -> TSrc {
    ts(src, reg, 0, -1, 0, 0)
}

// LHM `SourceNct67Xxd`.
const SYSTIN: u8 = 1;
const CPUTIN: u8 = 2;
const AUX0: u8 = 3;
const AUX1: u8 = 4;
const AUX2: u8 = 5;
const AUX3: u8 = 6;
const AUX4: u8 = 7;
const SMB0: u8 = 8;
const SMB1: u8 = 9;
const TSENSOR: u8 = 10;
const PECI0: u8 = 16;
const PECI1: u8 = 17;
const PCH_CPU_MAX: u8 = 18;
const PCH_CHIP: u8 = 19;
const PCH_CPU: u8 = 20;
const PCH_MCH: u8 = 21;
const DIMM0: u8 = 22;
const PECI0_CAL: u8 = 28;
const PECI1_CAL: u8 = 29;
const VIRTUAL: u8 = 31;
const SPARE: u8 = 32;
const SPARE2: u8 = 33;
const AUX5: u8 = 34;
const BYTE0: u8 = 26;

/// NCT6791D/2D/3D/5D (LHM group A).
const T_GROUP_A: &[TSrc] = &[
    ts(PECI0, 0x073, 0x074, 7, 0x100, 0),
    ts(CPUTIN, 0x075, 0x076, 7, 0x200, 0x491),
    ts(SYSTIN, 0x077, 0x078, 7, 0x300, 0x490),
    ts(AUX0, 0x079, 0x07A, 7, 0x800, 0x492),
    ts(AUX1, 0x07B, 0x07C, 7, 0x900, 0x493),
    ts(AUX2, 0x07D, 0x07E, 7, 0xA00, 0x494),
    ts(AUX3, 0x4A0, 0x49E, 6, 0xB00, 0x495),
    ts(AUX4, 0x027, 0, -1, 0x621, 0),
    ts(PECI1, 0x672, 0, -1, 0xC27, 0),
    ts(PCH_CPU_MAX, 0x674, 0, -1, 0xC28, 0x400),
    ts(PCH_CHIP, 0x676, 0, -1, 0xC29, 0x401),
    ts(PCH_CPU, 0x678, 0, -1, 0xC2A, 0x402),
    ts(PCH_MCH, 0x67A, 0, -1, 0xC2B, 0x404),
    tf(DIMM0, 0x405),
    tf(DIMM0 + 1, 0x406),
    tf(DIMM0 + 2, 0x407),
    tf(DIMM0 + 3, 0x408),
    ts(SMB0, 0x150, 0x151, 7, 0x622, 0),
    ts(SMB1, 0x670, 0, -1, 0xC26, 0),
    tf(BYTE0, 0x419),
    tf(BYTE0 + 1, 0x41A),
    tf(PECI0_CAL, 0x4F4),
    tf(PECI1_CAL, 0x4F5),
    tf(VIRTUAL, 0),
    tf(SPARE, 0),
    tf(SPARE2, 0),
];

/// NCT6792DA (LHM default table).
const T_LEGACY: &[TSrc] = &[
    ts(PECI0, 0x027, 0, -1, 0x621, 0),
    ts(CPUTIN, 0x073, 0x074, 7, 0x100, 0x491),
    ts(SYSTIN, 0x075, 0x076, 7, 0x200, 0x490),
    ts(AUX0, 0x077, 0x078, 7, 0x300, 0x492),
    ts(AUX1, 0x079, 0x07A, 7, 0x800, 0x493),
    ts(AUX2, 0x07B, 0x07C, 7, 0x900, 0x494),
    ts(AUX3, 0x150, 0x151, 7, 0x622, 0x495),
];

/// The PECI_0..AUXTIN4 channels shared by groups B and D.
macro_rules! nct_core_temps {
    () => {
        [
            ts(PECI0, 0x073, 0x074, 7, 0x100, 0),
            ts(CPUTIN, 0x075, 0x076, 7, 0x200, 0x491),
            ts(SYSTIN, 0x077, 0x078, 7, 0x300, 0x490),
            ts(AUX0, 0x079, 0x07A, 7, 0x800, 0x492),
            ts(AUX1, 0x07B, 0x07C, 7, 0x900, 0x493),
            ts(AUX2, 0x07D, 0x07E, 7, 0xA00, 0x494),
            ts(AUX3, 0x4A0, 0x49E, 6, 0xB00, 0x495),
            ts(AUX4, 0x027, 0, -1, 0x621, 0),
        ]
    };
}

/// SMBus master, PECI_1, PCH, DIMM, byte, calibrated and virtual channels shared by groups B and D.
macro_rules! nct_tail_temps {
    () => {
        [
            ts(SMB0, 0x150, 0x151, 7, 0x622, 0),
            ts(SMB1, 0x670, 0, -1, 0xC26, 0),
            ts(PECI1, 0x672, 0, -1, 0xC27, 0),
            ts(PCH_CPU_MAX, 0x674, 0, -1, 0xC28, 0x400),
            ts(PCH_CHIP, 0x676, 0, -1, 0xC29, 0x401),
            ts(PCH_CPU, 0x678, 0, -1, 0xC2A, 0x402),
            ts(PCH_MCH, 0x67A, 0, -1, 0xC2B, 0x404),
            tf(DIMM0, 0x405),
            tf(DIMM0 + 1, 0x406),
            tf(DIMM0 + 2, 0x407),
            tf(DIMM0 + 3, 0x408),
            tf(BYTE0, 0x419),
            tf(BYTE0 + 1, 0x41A),
            tf(PECI0_CAL, 0x4F4),
            tf(PECI1_CAL, 0x4F5),
            tf(VIRTUAL, 0),
            tf(SPARE, 0),
            tf(SPARE2, 0),
        ]
    };
}

const fn concat<const A: usize, const B: usize, const N: usize>(a: [TSrc; A], mid: Option<TSrc>, b: [TSrc; B]) -> [TSrc; N] {
    let mut out = [tf(0, 0); N];
    let mut i = 0;
    while i < A {
        out[i] = a[i];
        i += 1;
    }
    let off = match mid {
        Some(m) => {
            out[A] = m;
            A + 1
        }
        None => A,
    };
    let mut j = 0;
    while j < B {
        out[off + j] = b[j];
        j += 1;
    }
    out
}

/// NCT6796D/6796D-R/6797D (LHM group B).
const T_GROUP_B: &[TSrc] = &concat::<8, 18, 26>(nct_core_temps!(), None, nct_tail_temps!());
/// NCT6798D/6799D (LHM group D): group B plus TSENSOR at index 8.
const T_GROUP_D: &[TSrc] = &concat::<8, 18, 27>(nct_core_temps!(), Some(ts(TSENSOR, 0x4A2, 0x4A1, 7, 0xC00, 0x496)), nct_tail_temps!());

/// NCT6796D-S (ASRock boards that report the NCT6799D id).
const T_6796DS: &[TSrc] = &[
    ts(CPUTIN, 0x073, 0x074, 7, 0x100, 0x491),
    ts(SYSTIN, 0x075, 0x076, 7, 0x200, 0x490),
    ts(AUX0, 0x077, 0x078, 7, 0x300, 0x492),
    ts(AUX1, 0x079, 0x07A, 7, 0x800, 0x493),
    ts(AUX2, 0x07B, 0x07C, 7, 0x900, 0x494),
    ts(AUX3, 0x07D, 0x07E, 7, 0xA00, 0x495),
    ts(AUX4, 0x027, 0, 4, 0xC16, 0x496),
    ts(AUX5, 0x449, 0, 4, 0x100, 0x4A2),
    ts(SMB0, 0x150, 0x151, 7, 0x622, 0),
    tf(PECI0, 0x720),
    tf(VIRTUAL, 0),
];

/// NCT6701D: whole-degree registers, fixed-source ones read first.
const T_6701D: &[TSrc] = &[
    ts(PECI0, 0x073, 0, -1, 0x100, 0),
    tf(CPUTIN, 0x491),
    tf(SYSTIN, 0x490),
    tf(AUX0, 0x492),
    tf(AUX1, 0x493),
    tf(AUX2, 0x494),
    tf(AUX3, 0x495),
    ts(AUX4, 0x027, 0, -1, 0x621, 0),
    ts(PECI1, 0x672, 0, -1, 0xC27, 0),
    ts(PCH_CPU_MAX, 0x674, 0, -1, 0xC28, 0x400),
    ts(PCH_CHIP, 0x676, 0, -1, 0xC29, 0x401),
    ts(PCH_CPU, 0x678, 0, -1, 0xC2A, 0x402),
    ts(PCH_MCH, 0x67A, 0, -1, 0xC2B, 0x404),
    tf(DIMM0, 0x405),
    tf(DIMM0 + 1, 0x406),
    tf(DIMM0 + 2, 0x407),
    tf(DIMM0 + 3, 0x408),
    ts(SMB0, 0x150, 0, -1, 0x622, 0),
    ts(SMB1, 0x670, 0, -1, 0xC26, 0),
    tf(BYTE0, 0x419),
    tf(BYTE0 + 1, 0x41A),
    tf(PECI0_CAL, 0x4F4),
    tf(PECI1_CAL, 0x4F5),
    tf(VIRTUAL, 0),
    ts(SPARE, 0x07B, 0, -1, 0x900, 0),
    tf(SPARE2, 0),
    tf(0, 0x409),
    tf(0, 0x4A2),
    tf(0, 0xC2F),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum TAlg {
    /// NCT679x: half-degree values, source register masked to 5 bits.
    Routed,
    /// NCT6701D.
    Nct6701,
}

struct Nct {
    id: u16,
    name: &'static str,
    fans: usize,
    temps: &'static [TSrc],
    alg: TAlg,
}

const fn nct(id: u16, name: &'static str, fans: usize, temps: &'static [TSrc], alg: TAlg) -> Nct {
    Nct { id, name, fans, temps, alg }
}

/// Keyed by chip id << 8 | revision.
const NCT679X: &[Nct] = &[
    nct(0xC803, "NCT6791D", 6, T_GROUP_A, TAlg::Routed),
    nct(0xC911, "NCT6792D", 6, T_GROUP_A, TAlg::Routed),
    nct(0xC913, "NCT6792DA", 6, T_LEGACY, TAlg::Routed),
    nct(0xD121, "NCT6793D", 6, T_GROUP_A, TAlg::Routed),
    nct(0xD352, "NCT6795D", 6, T_GROUP_A, TAlg::Routed),
    nct(0xD423, "NCT6796D", 6, T_GROUP_B, TAlg::Routed),
    nct(0xD42A, "NCT6796DR", 7, T_GROUP_B, TAlg::Routed),
    nct(0xD451, "NCT6797D", 7, T_GROUP_B, TAlg::Routed),
    nct(0xD42B, "NCT6798D", 7, T_GROUP_D, TAlg::Routed),
    nct(0xD802, "NCT6799D", 7, T_GROUP_D, TAlg::Routed),
    nct(0xD806, "NCT6701D", 7, T_6701D, TAlg::Nct6701),
];
const NCT6796DS: Nct = nct(0xD802, "NCT6796D-S", 7, T_6796DS, TAlg::Routed);
const NCT6701D: u16 = 0xD806;

/// The NCT6799D id is an NCT6796D-S and the NCT6796D-R id an NCT5585D (unsupported) on these ASRock boards.
fn nct_model(id: u16, board: &BoardId) -> Option<&'static Nct> {
    let ds_board = board.vendor == Vendor::Asrock && boards::matches(&["B650M-HDV/M.2*", "X870E Nova WiFi"], &board.product);
    match id {
        0xD802 if ds_board => Some(&NCT6796DS),
        0xD42A if board.vendor == Vendor::Asrock && boards::matches(&["X870E Nova WiFi"], &board.product) => None,
        _ => NCT679X.iter().find(|n| n.id == id),
    }
}

/// Voltage inputs: register 0x480 + index, 8 mV/LSB.
const N_VOLT_BASE: u16 = 0x480;
const N_VOLTS: usize = 16;
/// 13-bit fan pulse counters.
const N_FANS: &[u16] = &[0x4B0, 0x4B2, 0x4B4, 0x4B6, 0x4B8, 0x4BA, 0x4CC];
const N_VBAT: u16 = 0x488;
const N_VBAT_CTRL: u16 = 0x5D;

/// SMBIOS baseboard identity (registry copy under `HARDWARE\DESCRIPTION\System\BIOS`).
pub(super) struct BoardId {
    vendor: Vendor,
    product: String,
    intel: bool,
}

impl BoardId {
    #[cfg(test)]
    pub(super) fn new(manufacturer: &str, product: &str) -> Self {
        BoardId { vendor: boards::vendor(manufacturer), product: product.into(), intel: false }
    }

    #[cfg(test)]
    pub(super) fn with_intel_cpu(self) -> Self {
        BoardId { intel: true, ..self }
    }

    fn read() -> Self {
        const KEY: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
        let manufacturer = super::reg_sz(KEY, "BaseBoardManufacturer").unwrap_or_default();
        BoardId { vendor: boards::vendor(&manufacturer), product: super::reg_sz(KEY, "BaseBoardProduct").unwrap_or_default(), intel: super::pawnio::intel_cpu() }
    }
}

const ITE_VIN: [u16; 13] = [0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2F, 0x2C, 0x2D, 0x2E];
/// Position of AVCC3 in `ITE_VIN`.
const ITE_AVCC3: usize = 9;
const ITE_FAN_LO: [u16; 6] = [0x0D, 0x0E, 0x0F, 0x80, 0x82, 0x4C];
const ITE_FAN_HI: [u16; 6] = [0x18, 0x19, 0x1A, 0x81, 0x83, 0x4D];

#[derive(Clone, Copy)]
enum Fam {
    Nct6687,
    Nct679(&'static Nct),
    Ite(&'static Ite),
}

struct Chip {
    fam: Fam,
    name: &'static str,
    slot: u64,
    base: u64,
}

impl Chip {
    fn port(&self) -> u64 {
        if self.slot == 0 {
            0x2E
        } else {
            0x4E
        }
    }
}

struct Lpc {
    m: Module,
    /// Slot whose BARs the module currently allows (selecting a slot clears them).
    cur: Cell<Option<u64>>,
    /// Raw chip ids read by the current slot's detection (Nuvoton entry, ITE entry), for the diagnostics report.
    ids: Cell<(Option<u16>, Option<u16>)>,
}

impl Lpc {
    fn new(m: Module) -> Self {
        Lpc { m, cur: Cell::new(None), ids: Cell::default() }
    }
    fn call(&self, f: &[u8], input: &[u64]) -> Option<()> {
        self.m.exec(f, input, &mut []).map(|_| ())
    }
    fn get(&self, f: &[u8], arg: u64) -> Option<u8> {
        let mut o = [0u64];
        (self.m.exec(f, &[arg], &mut o)? == 1).then_some(o[0] as u8)
    }
    fn outb(&self, port: u64, v: u64) -> Option<()> {
        self.call(b"ioctl_pio_outb\0", &[port, v])
    }
    fn inb(&self, port: u64) -> Option<u8> {
        self.get(b"ioctl_pio_inb\0", port)
    }
    fn sio_in(&self, reg: u64) -> Option<u8> {
        self.get(b"ioctl_superio_inb\0", reg)
    }
    fn sio_out(&self, reg: u64, v: u64) -> Option<()> {
        self.call(b"ioctl_superio_outb\0", &[reg, v])
    }
    fn id(&self) -> Option<u16> {
        Some(u16::from(self.sio_in(0x20)?) << 8 | u16::from(self.sio_in(0x21)?))
    }
    fn word(&self, reg: u64) -> Option<u16> {
        Some(u16::from(self.sio_in(reg)?) << 8 | u16::from(self.sio_in(reg + 1)?))
    }
    /// Base address register read twice (chips glitch while the BIOS is still configuring them).
    fn stable_base(&self) -> Option<u16> {
        let a = self.word(0x60)?;
        std::thread::sleep(std::time::Duration::from_millis(1));
        (self.word(0x60)? == a).then_some(a)
    }

    fn enter(&self, port: u64, ite: bool) -> Option<()> {
        if !ite {
            self.outb(port, 0x87)?;
            return self.outb(port, 0x87);
        }
        // A secondary ITE already in configuration mode must not be entered again.
        if port == 0x4E && self.id().is_some_and(|i| i != 0xFFFF) {
            return Some(());
        }
        for b in [0x87, 0x01, 0x55, if port == 0x4E { 0xAA } else { 0x55 }] {
            self.outb(port, b)?;
        }
        Some(())
    }
    fn leave(&self, port: u64, ite: bool) {
        if !ite {
            let _ = self.outb(port, 0xAA);
        } else if port != 0x4E {
            let _ = self.outb(port, 0x02).and_then(|()| self.outb(port + 1, 0x02));
        }
    }

    fn detect(&self, board: &BoardId) -> Vec<Chip> {
        self.cur.set(None);
        (0..2)
            .filter_map(|slot| {
                self.ids.set((None, None));
                let chip = self.chip_at(slot, board);
                let (nuvoton, ite) = self.ids.get();
                let found = chip.as_ref().map(|c| (c.name, matches!(c.fam, Fam::Ite(_))));
                let known = nuvoton.is_some_and(|i| i == NCT6687D || nct_model(i, board).is_some())
                    || ite.is_some_and(|i| ITE.iter().any(|d| d.id == i));
                report::add(Section::SuperIo, report::sio_slot(slot, found, nuvoton, ite, known));
                chip
            })
            .collect()
    }

    fn chip_at(&self, slot: u64, board: &BoardId) -> Option<Chip> {
        let port = if slot == 0 { 0x2E } else { 0x4E };
        self.call(b"ioctl_select_slot\0", &[slot])?;
        self.enter(port, false)?;
        let nuvoton = self.nuvoton(board);
        self.leave(port, false);
        if let Some((fam, name, base)) = nuvoton {
            return Some(Chip { fam, name, slot, base });
        }
        self.enter(port, true)?;
        let found = self.ite();
        self.leave(port, true);
        found.map(|(d, base)| Chip { fam: Fam::Ite(d), name: d.name, slot, base })
    }

    /// In Nuvoton config mode: identify the chip and read its HWM base.
    fn nuvoton(&self, board: &BoardId) -> Option<(Fam, &'static str, u64)> {
        let id = self.id();
        self.ids.set((id, None));
        let id = id?;
        if id == NCT6687D {
            self.sio_out(0x07, HWM_LDN)?;
            let base = u64::from(self.word(0x60)? & 0xFFF8);
            return (base != 0).then_some((Fam::Nct6687, "NCT6687D", base));
        }
        let n = nct_model(id, board)?;
        self.sio_out(0x07, HWM_LDN)?;
        // Some NCT6701D firmware leaves the HWM logical device disabled: LHM enables it, we leave it alone.
        if n.id == NCT6701D && self.sio_in(0x30).is_none_or(|a| a == 0xFF || a & 1 == 0) {
            return None;
        }
        let a = self.stable_base()?;
        self.clear_lock();
        (a >= 0x100 && a & 0xF000 == 0).then_some((Fam::Nct679(n), n.name, u64::from(a & 0xFFF8)))
    }

    /// In ITE config mode: identify the chip and read its environment controller base.
    fn ite(&self) -> Option<(&'static Ite, u64)> {
        let id = self.id();
        self.ids.set((self.ids.get().0, id));
        let id = id?;
        let d = ITE.iter().find(|d| d.id == id)?;
        self.sio_out(0x07, ITE_EC_LDN)?;
        let a = self.stable_base()?;
        (a >= 0x100 && a & 0xF007 == 0).then_some((d, u64::from(a)))
    }

    /// Nuvoton NCT679x hide the HWM I/O space while bit 4 of the global option register 0x28 is set.
    fn clear_lock(&self) {
        if let Some(o) = self.sio_in(0x28).filter(|o| o & 0x10 != 0) {
            let _ = self.sio_out(0x28, u64::from(o & !0x10));
        }
    }

    /// Selects the chip's slot and lets the module learn its BARs (needed after every slot switch).
    fn attach(&self, c: &Chip) -> Option<()> {
        if self.cur.get() == Some(c.slot) {
            return Some(());
        }
        let ite = matches!(c.fam, Fam::Ite(_));
        self.call(b"ioctl_select_slot\0", &[c.slot])?;
        self.cur.set(None); // selecting a slot drops the module's port list
        self.enter(c.port(), ite)?;
        // Only a successful discovery counts: a failed one leaves the module allowing no monitoring port.
        let r = self.call(b"ioctl_find_bars\0", &[]).inspect(|_| self.cur.set(Some(c.slot)));
        self.leave(c.port(), ite);
        r
    }

    /// Attach plus the per-chip state that must hold before every read sequence.
    fn prepare(&self, c: &Chip) -> bool {
        if self.attach(c).is_none() {
            return false;
        }
        match c.fam {
            Fam::Nct6687 => true,
            Fam::Nct679(_) => {
                if self.vendor_ok(c) {
                    return true;
                }
                if self.enter(c.port(), false).is_some() {
                    self.clear_lock();
                    self.leave(c.port(), false);
                }
                self.vendor_ok(c)
            }
            // IT8655E/IT8665E: bank bits of register 0x06 can be left non-zero after resume.
            Fam::Ite(d) if matches!(d.id, 0x8655 | 0x8665) => {
                self.read(c, 0x06).is_some_and(|v| self.outb(c.base + EC_INDEX, 0x06).and_then(|()| self.outb(c.base + EC_DATA, u64::from(v & 0x9F))).is_some())
            }
            Fam::Ite(_) => true,
        }
    }

    fn vendor_ok(&self, c: &Chip) -> bool {
        matches!((self.read(c, 0x804F), self.read(c, 0x004F)), (Some(h), Some(l)) if u16::from(h) << 8 | u16::from(l) == NUVOTON_VENDOR)
    }

    fn read(&self, c: &Chip, addr: u16) -> Option<u8> {
        match c.fam {
            Fam::Nct6687 => self.ec(c.base, addr),
            Fam::Nct679(_) => {
                self.outb(c.base + EC_INDEX, 0x4E)?;
                self.outb(c.base + EC_DATA, u64::from(addr >> 8))?;
                self.outb(c.base + EC_INDEX, u64::from(addr & 0xFF))?;
                self.inb(c.base + EC_DATA)
            }
            Fam::Ite(_) => {
                self.outb(c.base + EC_INDEX, u64::from(addr))?;
                self.inb(c.base + EC_DATA)
            }
        }
    }

    fn pair(&self, c: &Chip, a: u16, b: Option<u16>) -> Option<(u8, u8)> {
        Some((self.read(c, a)?, b.map_or(Some(0), |b| self.read(c, b))?))
    }

    /// NCT6687D embedded-controller space: page/index/data ports, page 0xFF = free.
    fn ec(&self, base: u64, addr: u16) -> Option<u8> {
        let mut tries = 0;
        while self.inb(base + EC_PAGE)? != EC_PAGE_FREE as u8 {
            tries += 1;
            if tries > 250 {
                return None;
            }
        }
        self.outb(base + EC_PAGE, EC_PAGE_FREE)?;
        self.outb(base + EC_PAGE, u64::from(addr >> 8))?;
        self.outb(base + EC_INDEX, u64::from(addr & 0xFF))?;
        let v = self.inb(base + EC_DATA);
        self.outb(base + EC_PAGE, EC_PAGE_FREE)?;
        v
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Temp,
    Volt(f64),
    Fan,
    /// Signed whole degrees (ITE).
    TempB,
    /// Unsigned byte times volts per LSB (scale already includes the divider).
    VoltB(f64),
    /// NCT679x 13-bit pulse counter: (high << 5 | low & 0x1F).
    Fan13,
    /// ITE 16-bit tach counter: (high << 8 | low), low register first.
    FanIte,
    /// Entry of the chip's NCT679x temperature source table (see `nct_temps`).
    NctTemp(u8),
}

struct Reg {
    id: SensorId,
    ci: usize,
    a: u16,
    b: Option<u16>,
    kind: Kind,
}

/// `x` is the byte at the first register, `y` the byte at the second one (0 when there is none).
fn decode(kind: Kind, x: u8, y: u8) -> Option<f64> {
    Some(match kind {
        Kind::Temp => f64::from(x as i8) + if y & 0x80 != 0 { 0.5 } else { 0.0 },
        Kind::Volt(mult) => (f64::from(x) * 16.0 + f64::from(y >> 4)) * 0.001 * mult,
        Kind::Fan => f64::from(u16::from(x) << 8 | u16::from(y)),
        Kind::TempB => f64::from(x as i8),
        Kind::VoltB(scale) => f64::from(x) * scale,
        Kind::Fan13 => match u32::from(x) << 5 | u32::from(y & 0x1F) {
            0x1FFF.. => 0.0,
            0..0x15 => return None,
            n => 1.35e6 / f64::from(n),
        },
        Kind::FanIte => match u32::from(y) << 8 | u32::from(x) {
            0xFFFF => 0.0,
            0..=0x3F => return None,
            n => 1.35e6 / f64::from(n * 2),
        },
        Kind::NctTemp(_) => return None,
    })
}

fn plausible(kind: Kind, v: f64) -> bool {
    match kind {
        Kind::Temp | Kind::TempB | Kind::NctTemp(_) => (1.0..120.0).contains(&v),
        Kind::Volt(_) | Kind::VoltB(_) => v > 0.2 && v < 15.0,
        Kind::Fan | Kind::Fan13 | Kind::FanIte => v > 0.0 && v < 10000.0,
    }
}

/// NCT6701D whole-degree reading; 0x00, 0xA0 and 0x7E..0x80 mean "no sensor".
fn decode_6701(raw: u8) -> Option<f64> {
    (!matches!(raw, 0x00 | 0xA0 | 0x7E..=0x80)).then_some(f64::from(raw as i8))
}

/// LHM `Nct677X.UpdateSensors` temperature pass. Each channel is read once and its value stored at every
/// table entry labelled with the source the channel actually monitors (first valid reading per source
/// wins); whole-degree alternate registers then fill sources no channel delivered.
fn nct_temps(t: &[TSrc], alg: TAlg, mut read: impl FnMut(u16) -> Option<u8>) -> Vec<Option<f64>> {
    let mut out = vec![None; t.len()];
    let mut seen = 0u64;
    let bit = |s: u8| 1u64 << (s & 63);
    let mapped = |s: u8| s != 0 && t.iter().any(|e| e.src == s);
    let mut order: Vec<usize> = (0..t.len()).collect();
    if alg == TAlg::Nct6701 {
        // Fixed-source registers first: a source-selected one (e.g. 0x073, a fan control input) can differ.
        order.sort_by_key(|&i| t[i].sreg != 0);
    }
    for i in order {
        let e = t[i];
        if alg == TAlg::Nct6701 && e.src == 0 {
            out[i] = if e.reg == 0 { None } else { read(e.reg).and_then(decode_6701) };
            continue;
        }
        if e.reg == 0 {
            continue;
        }
        let src = if e.sreg == 0 {
            e.src
        } else {
            let Some(s) = read(e.sreg) else { continue };
            if alg == TAlg::Routed {
                s & 0x1F
            } else {
                s
            }
        };
        // A source no entry is labelled with is stored nowhere and blocks no alternate register.
        if !mapped(src) || seen & bit(src) != 0 {
            continue;
        }
        let temp = match alg {
            TAlg::Routed => {
                let Some(x) = read(e.reg) else { continue };
                let mut v = i32::from(x as i8) << 1;
                if e.bit > 0 {
                    let Some(h) = read(e.half) else { continue };
                    v |= i32::from((h >> e.bit) & 1);
                }
                Some(f64::from(v) * 0.5).filter(|t| (-55.0..=125.0).contains(t))
            }
            TAlg::Nct6701 => match read(e.reg).and_then(decode_6701) {
                Some(t) => Some(t),
                None => continue,
            },
        };
        if temp.is_some() {
            seen |= bit(src);
        }
        for (j, d) in t.iter().enumerate() {
            if d.src == src {
                out[j] = temp;
            }
        }
    }
    for (i, e) in t.iter().enumerate() {
        if e.alt == 0 || e.src == 0 || seen & bit(e.src) != 0 {
            continue;
        }
        if let Some(x) = read(e.alt) {
            let v = f64::from(x as i8);
            out[i] = (v > 0.0 && v <= 125.0).then_some(v);
        }
    }
    out
}

/// ITE inputs 7 (3VSB) and 8 (VBAT) are measured through a fixed /2 divider inside the chip.
fn ite_scale(d: &Ite, input: usize) -> f64 {
    d.gain * if matches!(input, 7 | 8) { 2.0 } else { 1.0 }
}

/// Display name of a board-table temperature ("CPU" -> "CPU Temperature").
fn temp_name(n: &str) -> String {
    if n.starts_with("Temperature #") || n.ends_with("Temperature") {
        n.to_string()
    } else {
        format!("{n} Temperature")
    }
}

/// LHM's generic NCT679x temperature names (its default lists entries 0..=6, which are always these sources).
fn generic_nct_temp(src: u8) -> Option<&'static str> {
    Some(match src {
        PECI0 => "CPU Core",
        CPUTIN => "CPU (CPUTIN)",
        SYSTIN => "System (SYSTIN)",
        AUX0 => "AUXTIN0",
        AUX1 => "AUXTIN1",
        AUX2 => "AUXTIN2",
        AUX3 => "AUXTIN3",
        _ => return None,
    })
}

fn volt_hi(scale: f64) -> f64 {
    (255.0 * scale).min(13.0)
}

#[derive(Default)]
pub struct SuperIo {
    io: Option<(Lpc, IsaLock)>,
    chips: Vec<Chip>,
    regs: Vec<Reg>,
}

/// MSI NCT6687D layout on AMD boards, verified against HWiNFO on X670E (names follow HWiNFO).
const TEMPS: &[(u16, &str)] = &[(0x100, "CPU"), (0x102, "System"), (0x104, "MOS"), (0x106, "Chipset A"), (0x108, "VR"), (0x10A, "Chipset B"), (0x10C, "M.2")];
/// Intel boards (LibreHardwareMonitor names).
const TEMPS_INTEL: &[(u16, &str)] = &[(0x100, "CPU"), (0x102, "System"), (0x104, "MOS"), (0x106, "PCH"), (0x108, "CPU Socket"), (0x10A, "PCIe x1"), (0x10C, "M.2")];
const VOLTS: &[(u16, &str, f64)] = &[(0x120, "+12V", 12.0), (0x122, "+5V", 5.0), (0x128, "Vcore", 1.0), (0x124, "CPU NB/SoC", 1.0), (0x126, "CPU VDDIO", 2.0), (0x130, "+3.3V", 1.0)];
/// Intel boards: VIN2 is Vcore and VIN4 the DIMMs, halved by a divider; on AMD boards they are the SoC and Vcore.
/// Same positions as `VOLTS` (they are the sensor ids) for the rails both have.
const VOLTS_INTEL: &[(u16, &str, f64)] = &[(0x120, "+12V", 12.0), (0x122, "+5V", 5.0), (0x124, "Vcore", 1.0), (0x128, "DIMM", 2.0), (0x12A, "CPU I/O", 1.0), (0x130, "+3.3V", 1.0), (0x12C, "CPU System Agent", 1.0)];
const FANS: &[(u16, &str)] = &[(0x140, "CPU Fan"), (0x142, "Pump Fan"), (0x144, "System Fan 1"), (0x146, "System Fan 2"), (0x148, "System Fan 3"), (0x14A, "System Fan 4"), (0x14C, "System Fan 5"), (0x14E, "System Fan 6")];
/// 800-series boards (NCT6687D-R, same chip id): the system fans count down from 0x15E.
const FANS_800: &[(u16, &str)] = &[
    (0x140, "CPU Fan"), (0x142, "Pump Fan"), (0x144, "Chipset Fan"), (0x146, "EZ-Connect Fan"),
    (0x15E, "System Fan 1"), (0x15C, "System Fan 2"), (0x15A, "System Fan 3"), (0x158, "System Fan 4"), (0x156, "System Fan 5"), (0x154, "System Fan 6"), (0x152, "System Fan 7"),
];

/// MSI boards with the NCT6687D-R register layout: LibreHardwareMonitor and Linux tell them apart by name only.
fn msi_800(board: &BoardId) -> bool {
    let p = board.product.to_ascii_uppercase();
    board.vendor == Vendor::Msi && ["B840", "B850", "B860", "X870", "Z890"].iter().any(|c| p.contains(c))
}

fn msi_cands(board: &BoardId) -> Vec<Cand> {
    let new = msi_800(board);
    let (temps, volts) = if board.intel { (TEMPS_INTEL, VOLTS_INTEL) } else { (TEMPS, VOLTS) };
    let fans = if new { FANS_800 } else { FANS };
    let temps = temps
        .iter()
        .enumerate()
        .map(|(i, &(a, n))| (a, Some(a + 1), Kind::Temp, format!("temp.{i}"), format!("{n} Temperature"), U::Celsius, 20.0, 90.0));
    let volts = volts
        .iter()
        .enumerate()
        // What VIN5 and VIN6 measure on the Z890 / B860 boards is not known.
        .filter(|(_, v)| !(board.intel && new && matches!(v.0, 0x12A | 0x12C)))
        .map(|(i, &(a, n, m))| (a, Some(a + 1), Kind::Volt(m), format!("volt.{i}"), n.to_string(), U::Volt, 0.0, 13.0));
    let fans = fans
        .iter()
        .map(|&(a, n)| (a, Some(a + 1), Kind::Fan, format!("fan.{}", (a - 0x140) / 2), n.to_string(), U::Rpm, 0.0, 3000.0));
    temps.chain(volts).chain(fans).collect()
}

/// (first register, second register, kind, id suffix, name, unit, min expected, max expected)
type Cand = (u16, Option<u16>, Kind, String, String, U, f64, f64);

/// Fan names: the board table's, or "Fan N" for every input when it has none.
fn fan_names(labels: Option<&Labels>, count: usize) -> Vec<(usize, String)> {
    match labels.and_then(|l| l.fans) {
        Some(f) => f.iter().map(|&(i, n)| (usize::from(i), n.to_string())).filter(|&(i, _)| i < count).collect(),
        None => (0..count).map(|i| (i, format!("Fan {}", i + 1))).collect(),
    }
}

fn nct_cands(lpc: &Lpc, c: &Chip, n: &Nct, labels: Option<&Labels>) -> Vec<Cand> {
    let vbat_off = lpc.read(c, N_VBAT_CTRL).is_some_and(|v| v & 1 == 0);
    let temps: Vec<(usize, String)> = match labels {
        Some(l) => l
            .temps
            .iter()
            // The tables number the calibrated CPU temperature as on the NCT6799D; on the NCT6701D that entry is the
            // second CPU's, always 0.
            .map(|&(i, name)| (if n.alg == TAlg::Nct6701 && i == 22 { 21 } else { i }, name))
            .filter_map(|(i, name)| Some((boards::temp_index(i, |s| n.temps.iter().position(|e| e.src == s))?, temp_name(name))))
            .collect(),
        None => n.temps.iter().enumerate().take(7).filter_map(|(i, e)| generic_nct_temp(e.src).map(|name| (i, temp_name(name)))).collect(),
    };
    let volts = labels.map_or(boards::NUVOTON_GENERIC_VOLTS, |l| l.volts);
    let temps = temps.into_iter().filter(|&(i, _)| i < n.temps.len()).map(|(i, name)| {
        (0, None, Kind::NctTemp(i as u8), format!("temp.n{i}"), name, U::Celsius, 20.0, 90.0)
    });
    let volts = volts
        .iter()
        .filter(|v| usize::from(v.idx) < N_VOLTS && !(vbat_off && N_VOLT_BASE + u16::from(v.idx) == N_VBAT))
        .map(|v| {
            let scale = 0.008 * v.mult();
            (N_VOLT_BASE + u16::from(v.idx), None, Kind::VoltB(scale), format!("volt.n{}", v.idx), v.name.to_string(), U::Volt, 0.0, volt_hi(scale))
        });
    let fans = fan_names(labels, n.fans.min(N_FANS.len()))
        .into_iter()
        .map(|(i, name)| (N_FANS[i], Some(N_FANS[i] + 1), Kind::Fan13, format!("fan.{i}"), name, U::Rpm, 0.0, 3000.0));
    temps.chain(volts).chain(fans).collect()
}

fn ite_cands(lpc: &Lpc, c: &Chip, d: &'static Ite, labels: Option<&Labels>) -> Vec<Cand> {
    let r = |a| lpc.read(c, a);
    let alt6 = matches!(d.id, 0x8625 | 0x8665);
    let vendor = r(0x58).is_some_and(|v| matches!(v, 0x90 | 0x7F));
    // Configuration bit 4 must be set (IT8655E/IT8665E don't report it).
    let cfg = r(0x00).is_some_and(|v| v & 0x10 != 0) || matches!(d.id, 0x8655 | 0x8665);
    let Some(tach) = r(0x0C).filter(|_| vendor && cfg) else { return Vec::new() };
    let tach6 = if d.id == 0x8665 { r(0x0B) } else { None };
    let fan_on = |i: usize| match i {
        3 => tach & 0x10 != 0,
        4 => tach & 0x20 != 0,
        5 if d.id == 0x8665 => tach6.is_none_or(|v| v & 0x08 != 0),
        5 => tach & 0x04 != 0,
        _ => true,
    };
    let temp = |i: usize, name: String| (0x29 + i as u16, None, Kind::TempB, format!("temp.{i}"), name, U::Celsius, 20.0, 90.0);
    let volt = |i: usize, name: String, scale: f64| (ITE_VIN[i], None, Kind::VoltB(scale), format!("volt.{i}"), name, U::Volt, 0.0, volt_hi(scale));
    // AVCC3 is not wired on these chips: every dump has the same 0x80 there, which board dividers turn into 3 to 13 V.
    let no_avcc3 = matches!(d.id, 0x8686 | 0x8688 | 0x8689 | 0x8696) && r(ITE_VIN[ITE_AVCC3]) == Some(0x80);
    let mut out: Vec<Cand> = match labels {
        Some(l) => l
            .temps
            .iter()
            .map(|&(i, n)| (usize::from(i), n))
            .filter(|&(i, _)| i < d.temps)
            .map(|(i, n)| temp(i, temp_name(n)))
            .chain(l.volts.iter().filter(|v| usize::from(v.idx) < d.volts && !(no_avcc3 && usize::from(v.idx) == ITE_AVCC3)).map(|v| volt(usize::from(v.idx), v.name.to_string(), d.gain * v.mult())))
            .collect(),
        None => (0..d.temps)
            .map(|i| temp(i, format!("Temperature #{}", i + 1)))
            .chain((0..d.volts).filter(|&i| !(no_avcc3 && i == ITE_AVCC3)).map(|i| {
                let name = match i {
                    7 => "3VSB".to_string(),
                    8 => "VBAT".to_string(),
                    _ => format!("Voltage #{}", i + 1),
                };
                volt(i, name, ite_scale(d, i))
            }))
            .collect(),
    };
    out.extend(fan_names(labels, d.fans).into_iter().filter(|&(i, _)| fan_on(i)).map(|(i, name)| {
        let (lo, hi) = if alt6 && i == 5 { (0x93, 0x94) } else { (ITE_FAN_LO[i], ITE_FAN_HI[i]) };
        (lo, Some(hi), Kind::FanIte, format!("fan.{i}"), name, U::Rpm, 0.0, 3000.0)
    }));
    out
}

fn cands(lpc: &Lpc, c: &Chip, ci: usize, board: &BoardId) -> Vec<Cand> {
    match c.fam {
        Fam::Nct6687 => msi_cands(board),
        Fam::Nct679(n) => nct_cands(lpc, c, n, board_labels(c, ci, board)),
        Fam::Ite(d) => ite_cands(lpc, c, d, board_labels(c, ci, board)),
    }
}

/// Board-specific table for this chip; None: generic names (NCT6687D always uses its built-in layout).
fn board_labels(c: &Chip, ci: usize, board: &BoardId) -> Option<&'static Labels> {
    let family = match c.fam {
        Fam::Nct6687 => return None,
        Fam::Nct679(_) => Family::Nuvoton(Some(ci)),
        Fam::Ite(d) if ite_second(d) => Family::IteSecond,
        Fam::Ite(_) => Family::IteMain,
    };
    boards::find(board.vendor, &board.product, family)
}

/// The chip's whole temperature table, computed only when one of `kinds` needs it.
fn chip_temps<'a>(lpc: &Lpc, c: &Chip, mut kinds: impl Iterator<Item = &'a Kind>) -> Vec<Option<f64>> {
    match c.fam {
        Fam::Nct679(n) if kinds.any(|k| matches!(k, Kind::NctTemp(_))) => nct_temps(n.temps, n.alg, |a| lpc.read(c, a)),
        _ => Vec::new(),
    }
}

fn value(lpc: &Lpc, c: &Chip, a: u16, b: Option<u16>, kind: Kind, temps: &[Option<f64>]) -> Option<f64> {
    match kind {
        Kind::NctTemp(i) => temps.get(usize::from(i)).copied().flatten(),
        _ => lpc.pair(c, a, b).and_then(|(x, y)| decode(kind, x, y)),
    }
}

/// Reads every candidate once and keeps the ones that answer plausibly (disconnected inputs drop out).
fn scan(lpc: &Lpc, chips: &[Chip], board: &BoardId) -> (Vec<SensorDescriptor>, Vec<Reg>) {
    let (mut out, mut regs) = (Vec::new(), Vec::new());
    let name = if board.product.is_empty() { "Motherboard" } else { board.product.as_str() };
    for (ci, c) in chips.iter().enumerate() {
        if !lpc.prepare(c) {
            continue;
        }
        let device = if chips.len() > 1 { format!("{name} ({})", c.name) } else { name.to_string() };
        let cands = cands(lpc, c, ci, board);
        let temps = chip_temps(lpc, c, cands.iter().map(|x| &x.2));
        for (a, b, kind, key, name, unit, lo, hi) in cands {
            let Some(v) = value(lpc, c, a, b, kind, &temps) else { continue };
            if plausible(kind, v) {
                let id = format!("mb.{ci}.{key}");
                out.push(desc(id.clone(), &device, name, Cat, unit, lo, hi));
                regs.push(Reg { id, ci, a, b, kind });
            }
        }
    }
    (out, regs)
}

impl SuperIo {
    pub(super) fn probe_with(&mut self, module: Module, lock: IsaLock, board: &BoardId) -> Result<Vec<SensorDescriptor>> {
        let lpc = Lpc::new(module);
        let (chips, out, regs) = {
            let _g = lock.hold().ok_or_else(|| anyhow::anyhow!("ISA bus busy"))?;
            let chips = lpc.detect(board);
            let (out, regs) = scan(&lpc, &chips, board);
            (chips, out, regs)
        };
        for (ci, c) in chips.iter().enumerate() {
            let labels = match c.fam {
                Fam::Nct6687 => "built-in NCT6687D (MSI) labels",
                _ if board_labels(c, ci, board).is_some() => "board-specific labels",
                _ => "generic names",
            };
            let n = regs.iter().filter(|r| r.ci == ci).count();
            let why = if n == 0 { " (not read: no input answered or I/O space locked)" } else { "" };
            report::add(Section::SuperIo, format!("Super I/O {} at port {:#04X}: {n} sensors{why}, {labels}", c.name, c.port()));
        }
        if chips.is_empty() {
            bail!("no supported Super I/O chip");
        }
        self.io = Some((lpc, lock));
        self.chips = chips;
        self.regs = regs;
        if out.is_empty() {
            bail!("Super I/O found but no sensor responded");
        }
        Ok(out)
    }
}

impl HardwareProvider for SuperIo {
    fn name(&self) -> &'static str {
        NAME
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        report::reset(Section::SuperIo);
        let lock = IsaLock::new(ISA_MUTEX).ok_or_else(|| anyhow::anyhow!("ISA bus mutex unavailable"))?;
        let module = Lib::load()
            .and_then(|l| l.open_module(LPC_MODULE))
            .inspect_err(|e| report::module(Section::SuperIo, "LpcIO", Some(e)))?;
        report::module(Section::SuperIo, "LpcIO", None);
        self.probe_with(module, lock, &BoardId::read())
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let Some((lpc, lock)) = self.io.as_ref() else { return Readings::default() };
        let Some(_g) = lock.hold() else { return Readings::default() };
        let mut out = Readings::default();
        for (ci, c) in self.chips.iter().enumerate() {
            let regs: Vec<&Reg> = self.regs.iter().filter(|r| r.ci == ci && requested.contains(&r.id)).collect();
            if regs.is_empty() || !lpc.prepare(c) {
                continue;
            }
            let temps = chip_temps(lpc, c, regs.iter().map(|r| &r.kind));
            out.extend(regs.into_iter().filter_map(|r| value(lpc, c, r.a, r.b, r.kind, &temps).map(|v| (r.id.clone(), v))));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nct6687_decoding() {
        assert_eq!(decode(Kind::Temp, 43, 0x80), Some(43.5));
        assert_eq!(decode(Kind::Temp, 0xFF, 0), Some(-1.0));
        assert_eq!(decode(Kind::Fan, 0x04, 0x07), Some(1031.0));
        assert!((decode(Kind::Volt(12.0), 0x3F, 0x80).unwrap() - 12.192).abs() < 1e-9);
    }

    #[test]
    fn nct679x_decoding() {
        assert_eq!(decode(Kind::TempB, 43, 0), Some(43.0));
        assert_eq!(decode(Kind::TempB, 0xFF, 0), Some(-1.0));
        let m = boards::NUVOTON_GENERIC_VOLTS[2].mult();
        assert_eq!(boards::NUVOTON_GENERIC_VOLTS[2].name, "+3.3V");
        assert!((decode(Kind::VoltB(0.008 * m), 206, 0).unwrap() - 3.296).abs() < 1e-9);
        assert!((decode(Kind::VoltB(0.008), 150, 0).unwrap() - 1.2).abs() < 1e-9);
        assert_eq!(decode(Kind::Fan13, 0x18, 0x00), Some(1.35e6 / 768.0));
        assert_eq!(decode(Kind::Fan13, 0xFF, 0x1F), Some(0.0));
        assert_eq!(decode(Kind::Fan13, 0x00, 0x05), None);
        assert_eq!(decode(Kind::NctTemp(0), 40, 0), None);
        assert_eq!(decode_6701(45), Some(45.0));
        assert_eq!(decode_6701(0xFF), Some(-1.0));
        for raw in [0x00, 0xA0, 0x7E, 0x7F, 0x80] {
            assert_eq!(decode_6701(raw), None);
        }
    }

    fn regs(map: &[(u16, u8)]) -> impl FnMut(u16) -> Option<u8> + '_ {
        move |a| Some(map.iter().find(|e| e.0 == a).map_or(0, |e| e.1))
    }

    #[test]
    fn nct679x_temperature_routing() {
        let t = nct_temps(
            T_GROUP_D,
            TAlg::Routed,
            regs(&[
                // Channel 0x073 monitors CPUTIN (source register masked to 5 bits), with the half-degree bit.
                (0x100, 0x20 | CPUTIN),
                (0x073, 45),
                (0x074, 0x80),
                // Channel 0x075 monitors SYSTIN.
                (0x200, SYSTIN),
                (0x075, 30),
                // Channel 0x077 also monitors CPUTIN: the first valid reading wins.
                (0x300, CPUTIN),
                (0x077, 99),
                // Fixed-meaning alternates for sources no channel delivered.
                (0x491, 77),
                (0x492, 40),
                (0x401, 55),
                (0x496, 0),
            ]),
        );
        assert_eq!(t.len(), T_GROUP_D.len());
        assert_eq!(t[0], None); // PECI_0: no channel, no alternate.
        assert_eq!(t[1], Some(45.5)); // CPUTIN
        assert_eq!(t[2], Some(30.0)); // SYSTIN
        assert_eq!(t[3], Some(40.0)); // AUXTIN0 via 0x492
        assert_eq!(t[8], None); // TSENSOR alternate reads 0
        assert_eq!(t[13], Some(55.0)); // PCH_CHIP_TEMP via 0x401
    }

    #[test]
    fn nct6701_temperature_routing() {
        let t = nct_temps(
            T_6701D,
            TAlg::Nct6701,
            regs(&[
                (0x491, 50),   // CPUTIN, fixed: read before the source-selected channels
                (0x100, CPUTIN), // PECI_0 channel reports CPUTIN again: ignored
                (0x073, 99),
                (0x490, 0x80), // SYSTIN: "no sensor"
                (0xC29, PCH_CHIP),
                (0x676, 70),
                (0x400, 65), // PCH_CHIP_CPU_MAX alternate
                (0x409, 60), // CPU package (no source)
                (0x4A2, 0xA0),
            ]),
        );
        assert_eq!(t[0], None);
        assert_eq!(t[1], Some(50.0));
        assert_eq!(t[2], None);
        assert_eq!(t[9], Some(65.0));
        assert_eq!(t[10], Some(70.0));
        assert_eq!(t[26], Some(60.0));
        assert_eq!(t[27], None);
    }

    #[test]
    fn generic_names() {
        let names: Vec<_> = T_GROUP_D.iter().take(7).filter_map(|e| generic_nct_temp(e.src)).collect();
        assert_eq!(names, ["CPU Core", "CPU (CPUTIN)", "System (SYSTIN)", "AUXTIN0", "AUXTIN1", "AUXTIN2", "AUXTIN3"]);
        assert_eq!(temp_name("Motherboard"), "Motherboard Temperature");
        assert_eq!(temp_name("Temperature #3"), "Temperature #3");
        assert!((volt_hi(0.008) - 2.04).abs() < 1e-9);
        assert_eq!(volt_hi(0.096), 13.0);
    }

    #[test]
    fn board_specific_chip_models() {
        let asrock = |p: &str| BoardId { vendor: Vendor::Asrock, product: p.into(), intel: false };
        assert_eq!(nct_model(0xD802, &asrock("B650M-HDV/M.2")).unwrap().name, "NCT6796D-S");
        assert_eq!(nct_model(0xD802, &asrock("B650M Pro RS")).unwrap().name, "NCT6799D");
        assert!(nct_model(0xD42A, &asrock("X870E Nova WiFi")).is_none());
        assert_eq!(nct_model(0xD42A, &asrock("B650M Pro RS")).unwrap().name, "NCT6796DR");
        assert!(nct_model(0xD806, &BoardId { vendor: Vendor::Asus, product: String::new(), intel: false }).unwrap().alg == TAlg::Nct6701);
    }

    #[test]
    fn ite_decoding() {
        assert_eq!(decode(Kind::FanIte, 0x00, 0x02), Some(1.35e6 / 1024.0));
        assert_eq!(decode(Kind::FanIte, 0xFF, 0xFF), Some(0.0));
        assert_eq!(decode(Kind::FanIte, 0x3F, 0x00), None);
        let d = ITE.iter().find(|d| d.id == 0x8686).unwrap();
        assert!((ite_scale(d, 0) - 0.012).abs() < 1e-12);
        assert!((ite_scale(d, 7) - 0.024).abs() < 1e-12);
        assert!((decode(Kind::VoltB(ite_scale(d, 8)), 125, 0).unwrap() - 3.0).abs() < 1e-9);
    }

    #[test]
    fn tables_are_consistent() {
        assert!(ITE.iter().all(|d| d.volts <= ITE_VIN.len() && d.temps <= 7 && d.fans <= ITE_FAN_LO.len()));
        assert!(NCT679X.iter().chain([&NCT6796DS]).all(|e| e.fans <= N_FANS.len()));
        let mut ids: Vec<u16> = ITE.iter().map(|d| d.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ITE.len());
        let mut ids: Vec<u16> = NCT679X.iter().map(|n| n.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), NCT679X.len());
        // LHM index layout the board tables rely on.
        assert_eq!([T_GROUP_A.len(), T_GROUP_B.len(), T_GROUP_D.len(), T_6796DS.len(), T_6701D.len(), T_LEGACY.len()], [26, 26, 27, 11, 29, 7]);
        assert_eq!(T_GROUP_D[8].src, TSENSOR);
        assert_eq!(T_GROUP_D[9].src, SMB0);
        assert_eq!(T_GROUP_D[13].src, PCH_CHIP);
        assert_eq!(T_GROUP_D[22].src, PECI0_CAL);
        assert_eq!(T_GROUP_D[24].src, VIRTUAL);
        assert_eq!(T_GROUP_B[8].src, SMB0);
        assert_eq!(T_GROUP_B[23].src, VIRTUAL);
        assert_eq!(T_6701D[21].src, PECI0_CAL);
        assert_eq!(T_6701D[26].reg, 0x409);
        // Source-addressed entries resolve on every NCT679x table that has the source (PECI0_CAL: all but NCT6792DA).
        for n in NCT679X.iter().filter(|n| n.id != 0xC913) {
            assert!(n.temps.iter().any(|e| e.src == PECI0_CAL) && n.temps.iter().any(|e| e.src == SYSTIN), "{}", n.name);
        }
        // Every temperature a board table names exists in the table of the chip it ships with.
        for b in boards::BOARDS.iter().filter(|b| matches!(b.family, Family::Nuvoton(_))) {
            let max = b.labels.temps.iter().filter(|t| t.0 < 128).map(|t| usize::from(t.0)).max().unwrap_or(0);
            assert!(max < T_6701D.len(), "{:?}", b.models);
        }
        assert!(ITE.iter().filter(|d| ite_second(d)).count() == 3);
    }

    /// Hardware dump (admin + PawnIO): cargo test -p hwax-daemon superio_dump -- --ignored --nocapture
    #[test]
    #[ignore]
    fn superio_dump() {
        let mut s = SuperIo::default();
        match s.probe() {
            Ok(d) => d.iter().for_each(|d| println!("{} {} = {:?}", d.id, d.name, s.poll(std::slice::from_ref(&d.id)))),
            Err(e) => println!("probe: {e}"),
        }
        for c in &s.chips {
            println!("chip {} slot {} base {:#X}", c.name, c.slot, c.base);
        }
        if let (Some((l, lock)), Some(c)) = (s.io.as_ref(), s.chips.iter().find(|c| matches!(c.fam, Fam::Nct6687))) {
            let _g = lock.hold();
            let _ = l.prepare(c);
            for row in (0x100u16..0x160).step_by(16) {
                let bytes: Vec<String> = (row..row + 16).map(|a| l.ec(c.base, a).map_or("--".into(), |v| format!("{v:02X}"))).collect();
                println!("{row:04X}: {}", bytes.join(" "));
            }
        }
    }
}
