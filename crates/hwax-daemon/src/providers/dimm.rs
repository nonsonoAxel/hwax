//! DIMM temperatures over the chipset SMBus: AMD FCH (PawnIO SmbusPIIX4) or Intel PCH (PawnIO SmbusI801), picked by
//! CPU vendor. DDR5: the SPD5118 hub's thermal sensor. DDR4: the JEDEC TSE2004av / jc42 TSOD (scanned only when no
//! DDR5 hub answered).
//! Read-only by construction: the only transfers issued are SMBus "read byte data" of hub registers MR0..MR127 at
//! 0x50..=0x57 (register addresses < 0x80 never touch the SPD EEPROM) and "read word data" of TSOD registers 0..=7
//! (capability, config, temperature, IDs) at 0x18..=0x1F. PIIX4: on the port the BIOS left selected;
//! ports, pages and clock are never changed. i801 has no port mux (DIMMs sit on the host bus) and a fixed clock.
//! Every access holds the SMBus mutex shared with other monitoring tools.
use super::desc;
use super::report::{self, Section};
use super::pawnio::{intel_cpu, Lib, Module};
use super::superio::{IsaLock, SMBUS_MUTEX};
use crate::provider::{HardwareProvider, Readings};
use anyhow::{bail, Result};
use hwax_protocol::{SensorCategory::Memory as Cat, SensorDescriptor, SensorId, SensorUnit as U};

static PIIX4_MODULE: &[u8] = include_bytes!("../../pawnio/SmbusPIIX4.bin");
static I801_MODULE: &[u8] = include_bytes!("../../pawnio/SmbusI801.bin");
pub const NAME: &str = "dimm";

const READ: u64 = 1;
const BYTE_DATA: u64 = 2;
const WORD_DATA: u64 = 3;
const HUBS: std::ops::RangeInclusive<u8> = 0x50..=0x57;
const MR_TYPE_MSB: u8 = 0x00;
const MR_TYPE_LSB: u8 = 0x01;
const MR_TS_CONFIG: u8 = 0x1A;
const MR_TS_LOW: u8 = 0x31;
const MR_TS_HIGH: u8 = 0x32;
const TSODS: std::ops::RangeInclusive<u8> = 0x18..=0x1F;
const JC42_CAP: u8 = 0x00;
const JC42_CONFIG: u8 = 0x01;
const JC42_TEMP: u8 = 0x05;
const JC42_MANID: u8 = 0x06;
const JC42_DEVID: u8 = 0x07;
/// TSE2004 (DDR4 TSOD) device id and mask (Linux jc42.c `TSE2004_DEVID`/`TSE2004_DEVID_MASK`).
const TSE2004: (u16, u16) = (0x2200, 0xFF00);
/// `(manid, devid, devid_mask)` as Linux `drivers/hwmon/jc42.c` `jc42_chips[]` (its duplicated ON TSE2004 row once).
const JC42_CHIPS: [(u16, u16, u16); 26] = [
    (0x11D4, 0x0801, 0xFFFF), // ADT7408
    (0x001F, 0x8201, 0xFFFF), // Atmel AT30TS00
    (0x1114, 0x2200, 0xFF00), // Atmel (2nd id) TSE2004
    (0x1C68, 0x2200, 0xFF00), // Giantec TSE2004
    (0x132D, 0x3300, 0xFF00), // Giantec GT34TS02
    (0x00B3, 0x2200, 0xFF00), // IDT TSE2004
    (0x00B3, 0x2900, 0xFF00), // IDT TS3000/TSE2002
    (0x00B3, 0x3000, 0xFF00), // IDT TS3001
    (0x004D, 0x3E00, 0xFFFF), // Maxim MAX6604
    (0x0054, 0x0200, 0xFFFC), // Microchip MCP9804
    (0x0054, 0x0400, 0xFFFC), // Microchip MCP9808
    (0x0054, 0x2000, 0xFFFC), // Microchip MCP98242
    (0x0054, 0x2100, 0xFFFC), // Microchip MCP98243
    (0x0054, 0x2200, 0xFF00), // Microchip TSE2004
    (0x0054, 0x0000, 0xFFFE), // Microchip MCP9843/MCP9805
    (0x1131, 0xA200, 0xFFFC), // NXP SE97
    (0x1B09, 0x0800, 0xFFE0), // ON CAT6095/CAT34TS02
    (0x1B09, 0x0A00, 0xFFF0), // ON CAT34TS02C
    (0x1B09, 0x2200, 0xFF00), // ON TSE2004
    (0x1131, 0xA100, 0xFFFC), // NXP SE98
    (0x1C85, 0x2200, 0xFF00), // Seiko TSE2004
    (0x104A, 0x0101, 0xFFFF), // ST STTS424
    (0x104A, 0x0000, 0xFFFE), // ST STTS424E
    (0x104A, 0x0300, 0xFFFF), // ST STTS2002
    (0x104A, 0x2200, 0xFF00), // ST TSE2004
    (0x104A, 0x0200, 0xFFFF), // ST STTS3000
];

/// SPD5118 temperature: 11-bit two's complement in bits 12..2, 0.25 °C per step.
fn decode(low: u8, high: u8) -> f64 {
    let v = (u16::from_le_bytes([low, high]) >> 2) & 0x7FF;
    let v = if v & 0x400 != 0 { i32::from(v) - 0x800 } else { i32::from(v) };
    f64::from(v) * 0.25
}

/// jc42 temperature register: 13-bit two's complement in bits 12..0, 0.0625 °C per step (flags in 15..13).
fn decode_jc42(reg: u16) -> f64 {
    let v = i32::from(reg & 0x1FFF);
    f64::from(if v & 0x1000 != 0 { v - 0x2000 } else { v }) * 0.0625
}

/// Linux `jc42_detect`: capability upper byte clear, config bits 15:11 and 5 clear, a TSE2004 device must report
/// capability bits 0x0062, and `(manid, devid & mask)` must be a listed chip.
fn jc42_valid(cap: u16, config: u16, manid: u16, devid: u16) -> bool {
    if cap & 0xFF00 != 0 || config & 0xF820 != 0 {
        return false;
    }
    if devid & TSE2004.1 == TSE2004.0 && cap & 0x0062 != 0x0062 {
        return false;
    }
    JC42_CHIPS.iter().any(|&(m, d, mask)| manid == m && devid & mask == d)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Ddr5,
    Ddr4,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Controller {
    Piix4,
    I801,
}

impl Controller {
    fn for_cpu() -> Self {
        if intel_cpu() { Controller::I801 } else { Controller::Piix4 }
    }

    fn module(self) -> &'static [u8] {
        match self {
            Controller::Piix4 => PIIX4_MODULE,
            Controller::I801 => I801_MODULE,
        }
    }
}

/// Both modules share the `ioctl_smbus_xfer` ABI: in [addr, read(1)/write(0), command, protocol], out [byte].
pub(super) struct Smbus(pub(super) Module, pub(super) Controller);

impl Smbus {
    fn open(c: Controller) -> Result<Self> {
        Ok(Smbus(Lib::load()?.open_module(c.module())?, c))
    }

    /// SMBus read word data returns the first wire byte in the low half; jc42 sends the MSB first, so swap
    /// (Linux `i2c_smbus_read_word_swapped`).
    fn read_word_be(&self, addr: u8, reg: u8) -> Option<u16> {
        debug_assert!(TSODS.contains(&addr) && reg <= JC42_DEVID);
        let mut out = [0u64];
        (self.0.exec(b"ioctl_smbus_xfer\0", &[u64::from(addr), READ, u64::from(reg), WORD_DATA], &mut out)? >= 1)
            .then(|| (out[0] as u16).swap_bytes())
    }

    fn read(&self, addr: u8, reg: u8) -> Option<u8> {
        debug_assert!(HUBS.contains(&addr) && reg < 0x80);
        let mut out = [0u64];
        (self.0.exec(b"ioctl_smbus_xfer\0", &[u64::from(addr), READ, u64::from(reg), BYTE_DATA], &mut out)? >= 1)
            .then(|| out[0] as u8)
    }

    /// PIIX4 only: `u64::MAX` is -1, "no change", returns the current port.
    fn port(&self) -> Option<u64> {
        let mut out = [0u64];
        (self.0.exec(b"ioctl_piix4_port_sel\0", &[u64::MAX], &mut out)? == 1).then_some(out[0])
    }

    /// The bus currently reaches the DIMMs. PIIX4: port 0 (another tool may have switched the mux since).
    fn on_dimm_bus(&self) -> bool {
        match self.1 {
            Controller::Piix4 => self.port() == Some(0),
            Controller::I801 => true,
        }
    }

    fn temp(&self, addr: u8, kind: Kind) -> Option<f64> {
        let t = match kind {
            Kind::Ddr5 => decode(self.read(addr, MR_TS_LOW)?, self.read(addr, MR_TS_HIGH)?),
            Kind::Ddr4 => decode_jc42(self.read_word_be(addr, JC42_TEMP)?),
        };
        (-20.0..=120.0).contains(&t).then_some(t)
    }

    /// A jc42-compliant DDR4 TSOD answers at `addr`. An empty address NAKs on the first read.
    fn is_tsod(&self, addr: u8) -> bool {
        let Some(manid) = self.read_word_be(addr, JC42_MANID) else { return false };
        let (Some(devid), Some(cap), Some(config)) =
            (self.read_word_be(addr, JC42_DEVID), self.read_word_be(addr, JC42_CAP), self.read_word_be(addr, JC42_CONFIG))
        else {
            return false;
        };
        jc42_valid(cap, config, manid, devid)
    }
}

#[derive(Default)]
pub struct Dimm {
    io: Option<(Smbus, IsaLock)>,
    hubs: Vec<(SensorId, u8, Kind)>,
}

impl Dimm {
    pub(super) fn probe_with(&mut self, bus: Smbus, lock: IsaLock, dev: &str) -> Result<Vec<SensorDescriptor>> {
        let mut out = Vec::new();
        {
            let _g = lock.hold().ok_or_else(|| anyhow::anyhow!("SMBus busy"))?;
            if !bus.on_dimm_bus() {
                bail!("SMBus not on the DIMM port");
            }
            for addr in HUBS {
                // Short-circuit: an empty slot NAKs once instead of once per register.
                let msb = bus.read(addr, MR_TYPE_MSB);
                let spd5118 = msb == Some(0x51) && bus.read(addr, MR_TYPE_LSB) == Some(0x18);
                let ts_on = spd5118 && bus.read(addr, MR_TS_CONFIG).is_some_and(|c| c & 1 == 0);
                if ts_on && bus.temp(addr, Kind::Ddr5).is_some() {
                    let id = format!("ram.dimm.{}.temp", addr - 0x50);
                    let name = format!("DIMM {} Temperature", addr - 0x50 + 1);
                    out.push(desc(id.clone(), dev, &name, Cat, U::Celsius, 20.0, 95.0));
                    self.hubs.push((id, addr, Kind::Ddr5));
                    report::add(Section::Smbus, format!("SMBus {addr:#04x}: DDR5 SPD5118 hub, temperature read"));
                } else if spd5118 {
                    let why = if ts_on { "no plausible temperature" } else { "temperature sensor disabled or unreadable" };
                    report::add(Section::Smbus, format!("SMBus {addr:#04x}: DDR5 SPD5118 hub, not read: {why}"));
                } else if msb.is_some() {
                    report::add(Section::Smbus, format!("SMBus {addr:#04x}: answered, not a DDR5 SPD5118 hub"));
                }
            }
            if out.is_empty() {
                for addr in TSODS {
                    if !bus.is_tsod(addr) {
                        continue;
                    }
                    if bus.temp(addr, Kind::Ddr4).is_none() {
                        report::add(Section::Smbus, format!("SMBus {addr:#04x}: DDR4 temperature sensor, not read: no plausible temperature"));
                    } else {
                        report::add(Section::Smbus, format!("SMBus {addr:#04x}: DDR4 temperature sensor, temperature read"));
                        let id = format!("ram.dimm.{}.temp", addr - 0x18);
                        let name = format!("DIMM {} Temperature", addr - 0x18 + 1);
                        out.push(desc(id.clone(), dev, &name, Cat, U::Celsius, 20.0, 95.0));
                        self.hubs.push((id, addr, Kind::Ddr4));
                    }
                }
            }
        }
        if out.is_empty() {
            bail!("no DDR5/DDR4 module with a temperature sensor");
        }
        self.io = Some((bus, lock));
        Ok(out)
    }
}

impl HardwareProvider for Dimm {
    fn name(&self) -> &'static str {
        NAME
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        report::reset(Section::Smbus);
        let lock = IsaLock::new(SMBUS_MUTEX).ok_or_else(|| anyhow::anyhow!("SMBus mutex unavailable"))?;
        let controller = Controller::for_cpu();
        let (module, path) = match controller {
            Controller::Piix4 => ("SmbusPIIX4", "PIIX4 (AMD FCH)"),
            Controller::I801 => ("SmbusI801", "I801 (Intel PCH)"),
        };
        report::add(Section::Smbus, format!("SMBus controller: {path}"));
        let bus = Smbus::open(controller).inspect_err(|e| report::module(Section::Smbus, module, Some(e)))?;
        report::module(Section::Smbus, module, None);
        self.probe_with(bus, lock, &super::memory::status_device())
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let mut out = Readings::default();
        let Some((bus, lock)) = &self.io else { return out };
        let want: Vec<_> = self.hubs.iter().filter(|(id, ..)| requested.contains(id)).collect();
        if want.is_empty() {
            return out;
        }
        let Some(_g) = lock.hold() else { return out };
        // Another tool may have switched the SMBus mux since probe: never read DIMM addresses on another port.
        if !bus.on_dimm_bus() {
            return out;
        }
        out.extend(want.into_iter().filter_map(|(id, a, k)| bus.temp(*a, *k).map(|t| (id.clone(), t))));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, decode_jc42, jc42_valid};

    #[test]
    fn spd5118_temperature() {
        assert_eq!(decode(0x80, 0x02), 40.0);
        assert_eq!(decode(0x84, 0x02), 40.25);
        assert_eq!(decode(0xFC, 0x1F), -0.25);
        assert_eq!(decode(0xF0, 0x1F), -1.0);
        assert_eq!(decode(0x00, 0x00), 0.0);
    }

    #[test]
    fn jc42_temperature() {
        assert_eq!(decode_jc42(0x0190), 25.0);
        assert_eq!(decode_jc42(0x0191), 25.0625);
        // Flag bits 15..13 are ignored.
        assert_eq!(decode_jc42(0xE190), 25.0);
        assert_eq!(decode_jc42(0x1FFF), -0.0625);
        assert_eq!(decode_jc42(0x1E70), -25.0);
        assert_eq!(decode_jc42(0x0000), 0.0);
        assert_eq!(decode_jc42(0x0640), 100.0);
    }

    #[test]
    fn jc42_identification() {
        // IDT/Renesas TSE2004 style: cap 0x0067 (Linux requires bits 0x0062 on TSE2004), config 0, manid 0x00B3, devid 0x2221.
        assert!(jc42_valid(0x0067, 0x0000, 0x00B3, 0x2221));
        assert!(!jc42_valid(0x0067, 0x0000, 0x1234, 0x2221));
        assert!(!jc42_valid(0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF));
        assert!(!jc42_valid(0x0167, 0x0000, 0x00B3, 0x2221));
        assert!(!jc42_valid(0x0067, 0x0800, 0x00B3, 0x2221));
        assert!(!jc42_valid(0x0067, 0x0000, 0x00B3, 0x0000));
        // Config bit 5 set; TSE2004 without capability bits 0x0062; IDT id outside its listed families.
        assert!(!jc42_valid(0x0067, 0x0020, 0x00B3, 0x2221));
        assert!(!jc42_valid(0x0005, 0x0000, 0x00B3, 0x2221));
        assert!(!jc42_valid(0x0067, 0x0000, 0x00B3, 0x5100));
        // Seiko and Atmel's second id (TSE2004); Microchip MCP9843 has device id 0.
        assert!(jc42_valid(0x0067, 0x0000, 0x1C85, 0x2201));
        assert!(jc42_valid(0x0067, 0x0000, 0x1114, 0x2201));
        assert!(jc42_valid(0x0001, 0x0000, 0x0054, 0x0001));
    }
}

#[cfg(test)]
mod hw {
    #[test]
    #[ignore = "administrator + PawnIO: prints what each SPD hub address answers"]
    fn dimm_bus_dump() {
        use super::*;
        let lock = IsaLock::new(SMBUS_MUTEX).expect("mutex");
        let bus = match Smbus::open(Controller::for_cpu()) {
            Ok(b) => b,
            Err(e) => return println!("module: {e:#}"),
        };
        let _g = lock.hold().expect("lock");
        if bus.1 == Controller::Piix4 {
            println!("port {:?}", bus.port());
        }
        for a in TSODS {
            let w = |m| bus.read_word_be(a, m);
            println!(
                "{a:#x} cap {:?} cfg {:?} temp {:?} man {:?} dev {:?}",
                w(JC42_CAP),
                w(JC42_CONFIG),
                w(JC42_TEMP),
                w(JC42_MANID),
                w(JC42_DEVID)
            );
        }
        for a in HUBS {
            let r = |m| bus.read(a, m);
            println!(
                "{a:#x} type {:?}/{:?} ts_cfg {:?} ts {:?}/{:?}",
                r(0),
                r(1),
                r(MR_TS_CONFIG),
                r(MR_TS_LOW),
                r(MR_TS_HIGH)
            );
        }
    }
}
