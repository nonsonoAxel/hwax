//! Motherboard Super I/O (fans, voltages, temperatures) through PawnIO's signed LpcIO module.
//! Supported: Nuvoton NCT6687D (MSI boards). Other chips are detected but expose nothing.
use super::desc;
use super::pawnio::{Lib, Module};
use crate::provider::{HardwareProvider, Readings};
use anyhow::{bail, Result};
use hwax_protocol::{SensorCategory::Motherboard as Cat, SensorDescriptor, SensorId, SensorUnit as U};
use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Authorization::{ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

static LPC_MODULE: &[u8] = include_bytes!("../../pawnio/LpcIO.bin");
pub const NAME: &str = "superio";

const NCT6687D: u16 = 0xD592;
const HWM_LDN: u64 = 0x0B;
const EC_PAGE: u64 = 4;
const EC_INDEX: u64 = 5;
const EC_DATA: u64 = 6;
const EC_PAGE_FREE: u64 = 0xFF;

/// Mutex shared by HWiNFO, LibreHardwareMonitor, etc. to serialise Super I/O access.
struct IsaLock(HANDLE);

impl IsaLock {
    fn new() -> Option<Self> {
        let mut sd = std::ptr::null_mut();
        // Everyone may open it: other monitoring tools must keep working when we create it first.
        let sddl = super::wide("D:(A;;GA;;;WD)");
        let ok = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) };
        let sa = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
        let name = super::wide(r"Global\Access_ISABUS.HTP.Method");
        let h = unsafe { CreateMutexW(if ok != 0 { &sa } else { std::ptr::null() }, 0, name.as_ptr()) };
        if ok != 0 {
            unsafe { LocalFree(sd) };
        }
        (!h.is_null()).then_some(IsaLock(h))
    }
    fn hold(&self) -> Option<IsaGuard<'_>> {
        matches!(unsafe { WaitForSingleObject(self.0, 100) }, WAIT_OBJECT_0 | WAIT_ABANDONED).then_some(IsaGuard(self))
    }
}

impl Drop for IsaLock {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

struct IsaGuard<'a>(&'a IsaLock);

impl Drop for IsaGuard<'_> {
    fn drop(&mut self) {
        unsafe { ReleaseMutex(self.0 .0) };
    }
}

struct Lpc(Module);

impl Lpc {
    fn call(&self, f: &[u8], input: &[u64]) -> Option<()> {
        self.0.exec(f, input, &mut []).map(|_| ())
    }
    fn get(&self, f: &[u8], arg: u64) -> Option<u8> {
        let mut o = [0u64];
        (self.0.exec(f, &[arg], &mut o)? == 1).then_some(o[0] as u8)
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

    /// Nuvoton config mode on slot 0 (0x2E) / 1 (0x4E): returns (chip id, HWM base) and leaves config mode.
    fn find(&self) -> Option<(u16, u64)> {
        for (slot, port) in [(0u64, 0x2Eu64), (1, 0x4E)] {
            self.call(b"ioctl_select_slot\0", &[slot])?;
            self.outb(port, 0x87)?;
            self.outb(port, 0x87)?;
            let id = u16::from(self.sio_in(0x20)?) << 8 | u16::from(self.sio_in(0x21)?);
            let found = (id == NCT6687D).then(|| {
                self.sio_out(0x07, HWM_LDN)?;
                let base = u64::from(self.sio_in(0x60)?) << 8 | u64::from(self.sio_in(0x61)?);
                self.call(b"ioctl_find_bars\0", &[])?;
                Some(base & 0xFFF8)
            });
            let _ = self.outb(port, 0xAA);
            if let Some(Some(base)) = found.filter(|b| b.is_some_and(|b| b != 0)) {
                return Some((id, base));
            }
        }
        None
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
}

struct Reg {
    id: SensorId,
    addr: u16,
    kind: Kind,
}

fn decode(kind: Kind, hi: u8, lo: u8) -> f64 {
    match kind {
        Kind::Temp => f64::from(hi as i8) + if lo & 0x80 != 0 { 0.5 } else { 0.0 },
        Kind::Volt(mult) => (f64::from(hi) * 16.0 + f64::from(lo >> 4)) * 0.001 * mult,
        Kind::Fan => f64::from(u16::from(hi) << 8 | u16::from(lo)),
    }
}

#[derive(Default)]
pub struct SuperIo {
    io: Option<(Lpc, IsaLock, u64)>,
    regs: Vec<Reg>,
}

impl SuperIo {
    fn read_pair(&self, addr: u16) -> Option<(u8, u8)> {
        let (lpc, _, base) = self.io.as_ref()?;
        Some((lpc.ec(*base, addr)?, lpc.ec(*base, addr + 1)?))
    }
}

/// MSI NCT6687D layout, verified against HWiNFO (names follow HWiNFO).
const TEMPS: &[(u16, &str)] = &[(0x100, "CPU"), (0x102, "System"), (0x104, "MOS"), (0x106, "Chipset A"), (0x108, "VR"), (0x10A, "Chipset B"), (0x10C, "M.2")];
const VOLTS: &[(u16, &str, f64)] = &[(0x120, "+12V", 12.0), (0x122, "+5V", 5.0), (0x128, "Vcore", 1.0), (0x124, "CPU NB/SoC", 1.0), (0x126, "CPU VDDIO", 2.0), (0x130, "+3.3V", 1.0)];
const FANS: &[(u16, &str)] = &[(0x140, "CPU Fan"), (0x142, "Pump Fan"), (0x144, "System Fan 1"), (0x146, "System Fan 2"), (0x148, "System Fan 3"), (0x14A, "System Fan 4"), (0x14C, "System Fan 5"), (0x14E, "System Fan 6")];

impl HardwareProvider for SuperIo {
    fn name(&self) -> &'static str {
        NAME
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        let lock = IsaLock::new().ok_or_else(|| anyhow::anyhow!("ISA bus mutex unavailable"))?;
        let lpc = Lpc(Lib::load()?.open_module(LPC_MODULE)?);
        let found = {
            let _g = lock.hold().ok_or_else(|| anyhow::anyhow!("ISA bus busy"))?;
            lpc.find()
        };
        let Some((_, base)) = found else { bail!("no supported Super I/O chip") };
        let device = super::reg_sz(r"HARDWARE\DESCRIPTION\System\BIOS", "BaseBoardProduct").unwrap_or_else(|| "Motherboard".into());
        self.io = Some((lpc, lock, base));
        type Cand = (u16, Kind, String, String, U, f64, f64);
        let cands = TEMPS.iter().enumerate().map(|(i, &(a, n))| (a, Kind::Temp, format!("mb.0.temp.{i}"), format!("{n} Temperature"), U::Celsius, 20.0, 90.0))
            .chain(VOLTS.iter().enumerate().map(|(i, &(a, n, m))| (a, Kind::Volt(m), format!("mb.0.volt.{i}"), n.to_string(), U::Volt, 0.0, 13.0)))
            .chain(FANS.iter().enumerate().map(|(i, &(a, n))| (a, Kind::Fan, format!("mb.0.fan.{i}"), n.to_string(), U::Rpm, 0.0, 3000.0)));
        let mut out = Vec::new();
        let mut regs = Vec::new();
        {
            let _g = self.io.as_ref().and_then(|(_, l, _)| l.hold());
            for (addr, kind, id, name, unit, lo, hi) in cands.collect::<Vec<Cand>>() {
                let Some((h, l)) = self.read_pair(addr) else { continue };
                let v = decode(kind, h, l);
                let plausible = match kind {
                    Kind::Temp => (1.0..120.0).contains(&v),
                    Kind::Volt(_) => v > 0.2 && v < 15.0,
                    Kind::Fan => v > 0.0 && v < 10000.0,
                };
                if plausible {
                    out.push(desc(id.clone(), &device, name, Cat, unit, lo, hi));
                    regs.push(Reg { id, addr, kind });
                }
            }
        }
        self.regs = regs;
        if out.is_empty() {
            bail!("Super I/O found but no sensor responded");
        }
        Ok(out)
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let Some(_g) = self.io.as_ref().and_then(|(_, l, _)| l.hold()) else { return Readings::default() };
        let regs: Vec<_> = self.regs.iter().filter(|r| requested.contains(&r.id)).map(|r| (r.id.clone(), r.addr, r.kind)).collect();
        regs.into_iter().filter_map(|(id, a, k)| self.read_pair(a).map(|(h, l)| (id, decode(k, h, l)))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nct6687_decoding() {
        assert_eq!(decode(Kind::Temp, 43, 0x80), 43.5);
        assert_eq!(decode(Kind::Temp, 0xFF, 0), -1.0);
        assert_eq!(decode(Kind::Fan, 0x04, 0x07), 1031.0);
        assert!((decode(Kind::Volt(12.0), 0x3F, 0x80) - 12.192).abs() < 1e-9);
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
        if s.io.is_some() {
            let _g = s.io.as_ref().and_then(|(_, l, _)| l.hold());
            for row in (0x100u16..0x160).step_by(16) {
                let bytes: Vec<String> = (row..row + 16).map(|a| s.io.as_ref().and_then(|(l, _, b)| l.ec(*b, a)).map_or("--".into(), |v| format!("{v:02X}"))).collect();
                println!("{row:04X}: {}", bytes.join(" "));
            }
        }
    }
}
