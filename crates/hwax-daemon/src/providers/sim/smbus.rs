//! PawnIO SmbusPIIX4 / SmbusI801 modules and the devices on the DIMM bus.
use super::{one, Model, Write};
use std::collections::HashMap;

pub enum Dev {
    /// DDR5 SPD hub: registers MR0..MR127.
    Spd5118(Box<[u8; 128]>),
    /// DDR4 TSE2004av / jc42 temperature sensor: 16-bit registers 0..=7.
    Jc42([u16; 8]),
    /// Anything that answers a byte read with this value (e.g. a DDR4 SPD EEPROM).
    Byte(u8),
}

pub fn hub(celsius: f64) -> Dev {
    let mut r = Box::new([0u8; 128]);
    r[0x00] = 0x51;
    r[0x01] = 0x18;
    let raw = (((celsius * 4.0) as i32 as u16) & 0x7FF) << 2;
    [r[0x31], r[0x32]] = raw.to_le_bytes();
    Dev::Spd5118(r)
}

/// IDT TSE2004 style sensor.
pub fn tsod(celsius: f64) -> Dev {
    let temp = ((celsius * 16.0) as i32 as u16) & 0x1FFF;
    Dev::Jc42([0x0067, 0, 0, 0, 0, temp, 0x00B3, 0x2221])
}

pub struct SimSmbus {
    piix4: bool,
    /// PIIX4 port mux; the DIMMs are on port 0.
    pub port: u64,
    pub devices: HashMap<u8, Dev>,
    /// `(port, address, register)` of every transfer attempted.
    pub reads: Vec<(u64, u8, u8)>,
    pub log: Vec<Write>,
}

impl SimSmbus {
    pub fn new(piix4: bool, devices: impl IntoIterator<Item = (u8, Dev)>) -> Self {
        SimSmbus { piix4, port: 0, devices: devices.into_iter().collect(), reads: Vec::new(), log: Vec::new() }
    }

    fn xfer(&mut self, addr: u64, rw: u64, reg: u64, protocol: u64, out: &mut [u64]) -> Option<usize> {
        let bad = |what: &str| Write::Forbidden(format!("SMBus {what}: address {addr:#04X} register {reg:#04X} port {}", self.port));
        if rw != 1 {
            self.log.push(bad("write"));
            return None;
        }
        // Only hub registers below 0x80 (never the SPD EEPROM behind them) and TSOD registers 0..=7.
        if !((0x50..=0x57).contains(&addr) && reg < 0x80 || (0x18..=0x1F).contains(&addr) && reg <= 7) {
            self.log.push(bad("read outside the sensor registers"));
        }
        if self.port != 0 {
            self.log.push(bad("DIMM address read on another port"));
        }
        let (addr, reg) = (addr as u8, reg as u8);
        self.reads.push((self.port, addr, reg));
        // Empty addresses NAK.
        let dev = self.devices.get(&addr).filter(|_| self.port == 0)?;
        let v: u64 = match (dev, protocol) {
            (Dev::Spd5118(r), 2) => (*r.get(usize::from(reg))?).into(),
            (Dev::Byte(b), 2) => (*b).into(),
            // The sensor sends the high byte first; read word data puts the first byte in the low half.
            (Dev::Jc42(r), 3) => r.get(usize::from(reg))?.swap_bytes().into(),
            _ => return None,
        };
        one(out, v)
    }
}

impl Model for SimSmbus {
    fn call(&mut self, func: &str, input: &[u64], out: &mut [u64]) -> Option<usize> {
        match (func, input) {
            ("ioctl_smbus_xfer", &[addr, rw, reg, protocol]) => self.xfer(addr, rw, reg, protocol, out),
            ("ioctl_piix4_port_sel", &[u64::MAX]) if self.piix4 => one(out, self.port),
            // The i801 module has no port select.
            ("ioctl_piix4_port_sel", &[u64::MAX]) => None,
            _ => {
                self.log.push(Write::Forbidden(format!("SMBus module call {func} {input:X?}")));
                None
            }
        }
    }
}
