//! Motherboard Super I/O (fans, voltages, temperatures) through PawnIO's signed LpcIO module.
//! Supported: Nuvoton NCT6687D (MSI boards), Nuvoton NCT6791D..NCT6799D (fixed-meaning inputs only),
//! ITE IT86xx/IT87xx environment controllers (raw inputs, chip-internal scaling only).
//! Register maps from LibreHardwareMonitor / Linux hwmon. Other chips are detected but expose nothing.
use super::desc;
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
    pub(super) fn hold(&self) -> Option<IsaGuard<'_>> {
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
];

/// (chip id << 8 | revision, name, fan inputs)
const NCT679X: &[(u16, &str, usize)] = &[
    (0xC803, "NCT6791D", 6),
    (0xC911, "NCT6792D", 6),
    (0xC913, "NCT6792DA", 6),
    (0xD121, "NCT6793D", 6),
    (0xD352, "NCT6795D", 6),
    (0xD423, "NCT6796D", 6),
    (0xD42A, "NCT6796DR", 7),
    (0xD451, "NCT6797D", 7),
    (0xD42B, "NCT6798D", 7),
    (0xD802, "NCT6799D", 7),
];

/// Fixed-meaning (source-independent) temperature registers, whole degrees.
const N_TEMPS: &[(u16, &str)] = &[(0x490, "System (SYSTIN)"), (0x491, "CPU (CPUTIN)"), (0x492, "AUXTIN0"), (0x493, "AUXTIN1"), (0x494, "AUXTIN2"), (0x495, "AUXTIN3")];
/// Chip-internal inputs only: 8 mV/LSB, the AVSB/3VCC/3VSB/VBAT inputs sit behind a fixed /2 divider.
const N_VOLTS: &[(u16, &str, f64)] = &[(0x480, "Vcore", 1.0), (0x482, "AVSB", 2.0), (0x483, "+3.3V (3VCC)", 2.0), (0x487, "3VSB", 2.0), (0x488, "VBAT", 2.0)];
/// 13-bit fan pulse counters.
const N_FANS: &[u16] = &[0x4B0, 0x4B2, 0x4B4, 0x4B6, 0x4B8, 0x4BA, 0x4CC];
const N_VBAT: u16 = 0x488;
const N_VBAT_CTRL: u16 = 0x5D;

const ITE_VIN: [u16; 13] = [0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2F, 0x2C, 0x2D, 0x2E];
const ITE_FAN_LO: [u16; 6] = [0x0D, 0x0E, 0x0F, 0x80, 0x82, 0x4C];
const ITE_FAN_HI: [u16; 6] = [0x18, 0x19, 0x1A, 0x81, 0x83, 0x4D];

#[derive(Clone, Copy)]
enum Fam {
    Nct6687,
    Nct679(usize),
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
}

impl Lpc {
    fn new(m: Module) -> Self {
        Lpc { m, cur: Cell::new(None) }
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

    fn detect(&self) -> Vec<Chip> {
        self.cur.set(None);
        (0..2).filter_map(|slot| self.chip_at(slot)).collect()
    }

    fn chip_at(&self, slot: u64) -> Option<Chip> {
        let port = if slot == 0 { 0x2E } else { 0x4E };
        self.call(b"ioctl_select_slot\0", &[slot])?;
        self.enter(port, false)?;
        let nuvoton = self.nuvoton();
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
    fn nuvoton(&self) -> Option<(Fam, &'static str, u64)> {
        let id = self.id()?;
        if id == NCT6687D {
            self.sio_out(0x07, HWM_LDN)?;
            let base = u64::from(self.word(0x60)? & 0xFFF8);
            return (base != 0).then_some((Fam::Nct6687, "NCT6687D", base));
        }
        let &(_, name, fans) = NCT679X.iter().find(|e| e.0 == id)?;
        self.sio_out(0x07, HWM_LDN)?;
        let a = self.stable_base()?;
        self.clear_lock();
        (a >= 0x100 && a & 0xF000 == 0).then_some((Fam::Nct679(fans), name, u64::from(a & 0xFFF8)))
    }

    /// In ITE config mode: identify the chip and read its environment controller base.
    fn ite(&self) -> Option<(&'static Ite, u64)> {
        let id = self.id()?;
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
        self.cur.set(Some(c.slot));
        self.enter(c.port(), ite)?;
        let r = self.call(b"ioctl_find_bars\0", &[]);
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
    /// Signed whole degrees (NCT679x alternate registers, ITE).
    TempB,
    /// Unsigned byte times volts per LSB (scale already includes the internal divider).
    VoltB(f64),
    /// NCT679x 13-bit pulse counter: (high << 5 | low & 0x1F).
    Fan13,
    /// ITE 16-bit tach counter: (high << 8 | low), low register first.
    FanIte,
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
    })
}

fn plausible(kind: Kind, v: f64) -> bool {
    match kind {
        Kind::Temp | Kind::TempB => (1.0..120.0).contains(&v),
        Kind::Volt(_) | Kind::VoltB(_) => v > 0.2 && v < 15.0,
        Kind::Fan | Kind::Fan13 | Kind::FanIte => v > 0.0 && v < 10000.0,
    }
}

/// ITE inputs 7 (3VSB) and 8 (VBAT) are measured through a fixed /2 divider inside the chip.
fn ite_scale(d: &Ite, input: usize) -> f64 {
    d.gain * if matches!(input, 7 | 8) { 2.0 } else { 1.0 }
}

#[derive(Default)]
pub struct SuperIo {
    io: Option<(Lpc, IsaLock)>,
    chips: Vec<Chip>,
    regs: Vec<Reg>,
}

/// MSI NCT6687D layout, verified against HWiNFO (names follow HWiNFO).
const TEMPS: &[(u16, &str)] = &[(0x100, "CPU"), (0x102, "System"), (0x104, "MOS"), (0x106, "Chipset A"), (0x108, "VR"), (0x10A, "Chipset B"), (0x10C, "M.2")];
const VOLTS: &[(u16, &str, f64)] = &[(0x120, "+12V", 12.0), (0x122, "+5V", 5.0), (0x128, "Vcore", 1.0), (0x124, "CPU NB/SoC", 1.0), (0x126, "CPU VDDIO", 2.0), (0x130, "+3.3V", 1.0)];
const FANS: &[(u16, &str)] = &[(0x140, "CPU Fan"), (0x142, "Pump Fan"), (0x144, "System Fan 1"), (0x146, "System Fan 2"), (0x148, "System Fan 3"), (0x14A, "System Fan 4"), (0x14C, "System Fan 5"), (0x14E, "System Fan 6")];

/// (first register, second register, kind, id suffix, name, unit, min expected, max expected)
type Cand = (u16, Option<u16>, Kind, String, String, U, f64, f64);

fn cands(lpc: &Lpc, c: &Chip) -> Vec<Cand> {
    match c.fam {
        Fam::Nct6687 => TEMPS.iter().enumerate().map(|(i, &(a, n))| (a, Some(a + 1), Kind::Temp, format!("temp.{i}"), format!("{n} Temperature"), U::Celsius, 20.0, 90.0))
            .chain(VOLTS.iter().enumerate().map(|(i, &(a, n, m))| (a, Some(a + 1), Kind::Volt(m), format!("volt.{i}"), n.to_string(), U::Volt, 0.0, 13.0)))
            .chain(FANS.iter().enumerate().map(|(i, &(a, n))| (a, Some(a + 1), Kind::Fan, format!("fan.{i}"), n.to_string(), U::Rpm, 0.0, 3000.0)))
            .collect(),
        Fam::Nct679(fans) => {
            let vbat_off = lpc.read(c, N_VBAT_CTRL).is_some_and(|v| v & 1 == 0);
            N_TEMPS.iter().enumerate().map(|(i, &(a, n))| (a, None, Kind::TempB, format!("temp.{i}"), n.to_string(), U::Celsius, 20.0, 90.0))
                .chain(N_VOLTS.iter().enumerate().filter(|&(_, &(a, ..))| !(vbat_off && a == N_VBAT)).map(|(i, &(a, n, m))| (a, None, Kind::VoltB(0.008 * m), format!("volt.{i}"), n.to_string(), U::Volt, 0.0, 4.0)))
                .chain(N_FANS.iter().take(fans).enumerate().map(|(i, &a)| (a, Some(a + 1), Kind::Fan13, format!("fan.{i}"), format!("Fan {}", i + 1), U::Rpm, 0.0, 3000.0)))
                .collect()
        }
        Fam::Ite(d) => {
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
            (0..d.temps).map(|i| (0x29 + i as u16, None, Kind::TempB, format!("temp.{i}"), format!("Temperature #{}", i + 1), U::Celsius, 20.0, 90.0))
                .chain((0..d.volts).map(|i| {
                    let name = match i {
                        7 => "3VSB".to_string(),
                        8 => "VBAT".to_string(),
                        _ => format!("Voltage #{}", i + 1),
                    };
                    (ITE_VIN[i], None, Kind::VoltB(ite_scale(d, i)), format!("volt.{i}"), name, U::Volt, 0.0, 4.0)
                }))
                .chain((0..d.fans).filter(|&i| fan_on(i)).map(|i| {
                    let (lo, hi) = if alt6 && i == 5 { (0x93, 0x94) } else { (ITE_FAN_LO[i], ITE_FAN_HI[i]) };
                    (lo, Some(hi), Kind::FanIte, format!("fan.{i}"), format!("Fan {}", i + 1), U::Rpm, 0.0, 3000.0)
                }))
                .collect()
        }
    }
}

/// Reads every candidate once and keeps the ones that answer plausibly (disconnected inputs drop out).
fn scan(lpc: &Lpc, chips: &[Chip], board: &str) -> (Vec<SensorDescriptor>, Vec<Reg>) {
    let (mut out, mut regs) = (Vec::new(), Vec::new());
    for (ci, c) in chips.iter().enumerate() {
        if !lpc.prepare(c) {
            continue;
        }
        let device = if chips.len() > 1 { format!("{board} ({})", c.name) } else { board.to_string() };
        for (a, b, kind, key, name, unit, lo, hi) in cands(lpc, c) {
            let Some(v) = lpc.pair(c, a, b).and_then(|(x, y)| decode(kind, x, y)) else { continue };
            if plausible(kind, v) {
                let id = format!("mb.{ci}.{key}");
                out.push(desc(id.clone(), &device, name, Cat, unit, lo, hi));
                regs.push(Reg { id, ci, a, b, kind });
            }
        }
    }
    (out, regs)
}

impl HardwareProvider for SuperIo {
    fn name(&self) -> &'static str {
        NAME
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        let lock = IsaLock::new(ISA_MUTEX).ok_or_else(|| anyhow::anyhow!("ISA bus mutex unavailable"))?;
        let lpc = Lpc::new(Lib::load()?.open_module(LPC_MODULE)?);
        let board = super::reg_sz(r"HARDWARE\DESCRIPTION\System\BIOS", "BaseBoardProduct").unwrap_or_else(|| "Motherboard".into());
        let (chips, out, regs) = {
            let _g = lock.hold().ok_or_else(|| anyhow::anyhow!("ISA bus busy"))?;
            let chips = lpc.detect();
            let (out, regs) = scan(&lpc, &chips, &board);
            (chips, out, regs)
        };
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

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let Some((lpc, lock)) = self.io.as_ref() else { return Readings::default() };
        let Some(_g) = lock.hold() else { return Readings::default() };
        let mut out = Readings::default();
        for (ci, c) in self.chips.iter().enumerate() {
            let regs: Vec<&Reg> = self.regs.iter().filter(|r| r.ci == ci && requested.contains(&r.id)).collect();
            if regs.is_empty() || !lpc.prepare(c) {
                continue;
            }
            out.extend(regs.into_iter().filter_map(|r| lpc.pair(c, r.a, r.b).and_then(|(x, y)| decode(r.kind, x, y)).map(|v| (r.id.clone(), v))));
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
        let (_, _, m) = N_VOLTS[2];
        assert!((decode(Kind::VoltB(0.008 * m), 206, 0).unwrap() - 3.296).abs() < 1e-9);
        assert!((decode(Kind::VoltB(0.008), 150, 0).unwrap() - 1.2).abs() < 1e-9);
        assert_eq!(decode(Kind::Fan13, 0x18, 0x00), Some(1.35e6 / 768.0));
        assert_eq!(decode(Kind::Fan13, 0xFF, 0x1F), Some(0.0));
        assert_eq!(decode(Kind::Fan13, 0x00, 0x05), None);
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
        assert!(NCT679X.iter().all(|e| e.2 <= N_FANS.len()));
        let mut ids: Vec<u16> = ITE.iter().map(|d| d.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), ITE.len());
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
