//! DDR5 module temperatures from the SPD5118 hub's thermal sensor, over the AMD FCH SMBus (PawnIO SmbusPIIX4).
//! Read-only by construction: the only transfer issued is SMBus "read byte data" of hub registers MR0..MR127 at
//! 0x50..=0x57 (register addresses < 0x80 never touch the SPD EEPROM), on the port the BIOS left selected; ports,
//! pages and clock are never changed. Every access holds the SMBus mutex shared with other monitoring tools.
use super::desc;
use super::pawnio::{Lib, Module};
use super::superio::{IsaLock, SMBUS_MUTEX};
use crate::provider::{HardwareProvider, Readings};
use anyhow::{bail, Result};
use hwax_protocol::{SensorCategory::Memory as Cat, SensorDescriptor, SensorId, SensorUnit as U};

static PIIX4_MODULE: &[u8] = include_bytes!("../../pawnio/SmbusPIIX4.bin");
pub const NAME: &str = "dimm";

const READ: u64 = 1;
const BYTE_DATA: u64 = 2;
const HUBS: std::ops::RangeInclusive<u8> = 0x50..=0x57;
const MR_TYPE_MSB: u8 = 0x00;
const MR_TYPE_LSB: u8 = 0x01;
const MR_TS_CONFIG: u8 = 0x1A;
const MR_TS_LOW: u8 = 0x31;
const MR_TS_HIGH: u8 = 0x32;

/// SPD5118 temperature: 11-bit two's complement in bits 12..2, 0.25 °C per step.
fn decode(low: u8, high: u8) -> f64 {
    let v = (u16::from_le_bytes([low, high]) >> 2) & 0x7FF;
    let v = if v & 0x400 != 0 { i32::from(v) - 0x800 } else { i32::from(v) };
    f64::from(v) * 0.25
}

struct Smbus(Module);

impl Smbus {
    fn read(&self, addr: u8, reg: u8) -> Option<u8> {
        debug_assert!(HUBS.contains(&addr) && reg < 0x80);
        let mut out = [0u64];
        (self.0.exec(b"ioctl_smbus_xfer\0", &[u64::from(addr), READ, u64::from(reg), BYTE_DATA], &mut out)? >= 1)
            .then(|| out[0] as u8)
    }

    fn port(&self) -> Option<u64> {
        let mut out = [0u64];
        (self.0.exec(b"ioctl_piix4_port_sel\0", &[u64::MAX], &mut out)? == 1).then_some(out[0])
    }

    fn temp(&self, addr: u8) -> Option<f64> {
        Some(decode(self.read(addr, MR_TS_LOW)?, self.read(addr, MR_TS_HIGH)?)).filter(|t| (-20.0..=120.0).contains(t))
    }
}

#[derive(Default)]
pub struct Dimm {
    io: Option<(Smbus, IsaLock)>,
    hubs: Vec<(SensorId, u8)>,
}

impl HardwareProvider for Dimm {
    fn name(&self) -> &'static str {
        NAME
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        let lock = IsaLock::new(SMBUS_MUTEX).ok_or_else(|| anyhow::anyhow!("SMBus mutex unavailable"))?;
        let bus = Smbus(Lib::load()?.open_module(PIIX4_MODULE)?);
        let dev = super::memory::status_device();
        let mut out = Vec::new();
        {
            let _g = lock.hold().ok_or_else(|| anyhow::anyhow!("SMBus busy"))?;
            // `u64::MAX` is -1: "no change", returns the current port. DIMMs sit on port 0.
            if bus.port() != Some(0) {
                bail!("SMBus not on the DIMM port");
            }
            for addr in HUBS {
                let spd5118 = bus.read(addr, MR_TYPE_MSB) == Some(0x51) && bus.read(addr, MR_TYPE_LSB) == Some(0x18);
                let ts_on = bus.read(addr, MR_TS_CONFIG).is_some_and(|c| c & 1 == 0);
                if spd5118 && ts_on && bus.temp(addr).is_some() {
                    let id = format!("ram.dimm.{}.temp", addr - 0x50);
                    let name = format!("DIMM {} Temperature", addr - 0x50 + 1);
                    out.push(desc(id.clone(), &dev, &name, Cat, U::Celsius, 20.0, 95.0));
                    self.hubs.push((id, addr));
                }
            }
        }
        if out.is_empty() {
            bail!("no DDR5 module with a temperature sensor");
        }
        self.io = Some((bus, lock));
        Ok(out)
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let mut out = Readings::default();
        let Some((bus, lock)) = &self.io else { return out };
        let want: Vec<_> = self.hubs.iter().filter(|(id, _)| requested.contains(id)).collect();
        if want.is_empty() {
            return out;
        }
        let Some(_g) = lock.hold() else { return out };
        // Another tool may have switched the SMBus mux since probe: never read 0x50..=0x57 on another port.
        if bus.port() != Some(0) {
            return out;
        }
        out.extend(want.into_iter().filter_map(|(id, a)| bus.temp(*a).map(|t| (id.clone(), t))));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::decode;

    #[test]
    fn spd5118_temperature() {
        assert_eq!(decode(0x80, 0x02), 40.0);
        assert_eq!(decode(0x84, 0x02), 40.25);
        assert_eq!(decode(0xFC, 0x1F), -0.25);
        assert_eq!(decode(0xF0, 0x1F), -1.0);
        assert_eq!(decode(0x00, 0x00), 0.0);
    }
}

#[cfg(test)]
mod hw {
    #[test]
    #[ignore = "administrator + PawnIO: prints what each SPD hub address answers"]
    fn dimm_bus_dump() {
        use super::*;
        let lock = IsaLock::new(SMBUS_MUTEX).expect("mutex");
        let bus = match Lib::load().and_then(|l| l.open_module(PIIX4_MODULE)) {
            Ok(m) => Smbus(m),
            Err(e) => return println!("module: {e:#}"),
        };
        let _g = lock.hold().expect("lock");
        println!("port {:?}", bus.port());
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
