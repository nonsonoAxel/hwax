//! PawnIO LpcIO module (slot select, BAR learning, port filtering) plus up to two Super I/O chips behind it.
use super::{one, Model, Write};
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    /// NCT679x / NCT6701D: index/data window with a bank register at index 0x4E.
    Nuvoton,
    /// NCT6687D: page/index/data embedded-controller window.
    Nct6687,
    /// ITE environment controller: index/data window.
    Ite,
}

pub struct Chip {
    pub kind: Kind,
    /// Configuration registers 0x20:0x21.
    pub id: u16,
    /// Base address of the monitoring logical device (register 0x60 of LDN 0x0B / 0x04).
    pub base: u16,
    /// Register 0x30 of that logical device.
    pub active: u8,
    /// Global option register 0x28 (bit 4 hides the NCT679x HWM window).
    pub option: u8,
    /// Keys: bank<<8 | index (NCT679x), index (ITE), page<<8 | index (NCT6687D).
    pub regs: HashMap<u16, u8>,
    /// Number of upcoming `ioctl_find_bars` calls that read an invalid chip id (the module then allows nothing).
    pub find_bars_failures: u32,
    /// Number of upcoming base address reads that return a wrong value.
    pub base_glitches: u32,
    /// Reads of the NCT6687D page register that still find another owner.
    pub ec_busy: u32,
    /// Configuration mode. A test can start it `true` (a BIOS that left the chip open).
    pub config: bool,
    keys: Vec<u8>,
    sio_index: u8,
    ldn: u8,
    index: u8,
    bank: u8,
    /// NCT6687D page register; 0xFF = free.
    pub page: u8,
}

impl Chip {
    pub fn new(id: u16, base: u16) -> Self {
        let kind = match id {
            0xD592 => Kind::Nct6687,
            0x8000..=0x8FFF => Kind::Ite,
            _ => Kind::Nuvoton,
        };
        Chip { kind, id, base, active: 1, option: 0, regs: HashMap::new(), base_glitches: 0, find_bars_failures: 0, ec_busy: 0, config: false, keys: Vec::new(), sio_index: 0, ldn: 0, index: 0, bank: 0, page: 0xFF }
    }

    /// NCT679x chip answering the Nuvoton vendor id check.
    pub fn nuvoton(id: u16, base: u16) -> Self {
        Chip::new(id, base).with(&[(0x804F, 0x5C), (0x004F, 0xA3)])
    }

    pub fn with(mut self, regs: &[(u16, u8)]) -> Self {
        self.regs.extend(regs.iter().copied());
        self
    }

    pub fn reg(&self, a: u16) -> u8 {
        self.regs.get(&a).copied().unwrap_or(0)
    }

    fn hwm_ldn(&self) -> u8 {
        if self.kind == Kind::Ite { 0x04 } else { 0x0B }
    }

    /// IT8655E / IT8665E bank their EC registers through bits 6:5 of register 0x06.
    fn ite_banked(&self) -> bool {
        matches!(self.id, 0x8655 | 0x8665)
    }

    fn locked(&self) -> bool {
        self.kind == Kind::Nuvoton && self.option & 0x10 != 0
    }

    fn entry_key(&self, slot: usize) -> &'static [u8] {
        match (self.kind, slot) {
            (Kind::Ite, 0) => &[0x87, 0x01, 0x55, 0x55],
            (Kind::Ite, _) => &[0x87, 0x01, 0x55, 0xAA],
            _ => &[0x87, 0x87],
        }
    }

    fn config_read(&mut self, reg: u8) -> u8 {
        if !self.config {
            return 0xFF;
        }
        let hwm = self.ldn == self.hwm_ldn();
        match reg {
            0x07 => self.ldn,
            0x20 => (self.id >> 8) as u8,
            0x21 => self.id as u8,
            0x28 => self.option,
            0x30 if hwm => self.active,
            0x60 if hwm => (self.base >> 8) as u8,
            0x61 if hwm && self.base_glitches > 0 => {
                self.base_glitches -= 1;
                self.base as u8 ^ 0x40
            }
            0x61 if hwm => self.base as u8,
            _ => 0,
        }
    }

    fn window_read(&mut self, offset: u16) -> u8 {
        if self.locked() {
            return 0xFF;
        }
        match (self.kind, offset) {
            (Kind::Nct6687, 4) if self.ec_busy > 0 => {
                self.ec_busy -= 1;
                0x02
            }
            (Kind::Nct6687, 4) => self.page,
            (Kind::Nct6687, 6) if self.page == 0xFF => 0xFF,
            (Kind::Nct6687, 6) => self.reg(u16::from(self.page) << 8 | u16::from(self.index)),
            (_, 5) => self.index,
            (Kind::Nuvoton, 6) if self.index == 0x4E => self.bank,
            (Kind::Nuvoton, 6) => self.reg(u16::from(self.bank) << 8 | u16::from(self.index)),
            // Another bank is mapped: whatever is there is not the monitoring registers.
            (Kind::Ite, 6) if self.ite_banked() && self.index != 0x06 && self.reg(0x06) & 0x60 != 0 => 0xFF,
            (Kind::Ite, 6) => self.reg(u16::from(self.index)),
            _ => 0xFF,
        }
    }

    fn window_write(&mut self, port: u16, v: u8) -> Write {
        let bad = |what: &str| Write::Forbidden(format!("{what}: port {port:#X} <- {v:#04X}, index {:#04X}", self.index));
        match (self.kind, port & 7) {
            (Kind::Nct6687, 4) => {
                self.page = v;
                Write::Select(port, v)
            }
            (_, 5) => {
                self.index = v;
                Write::Select(port, v)
            }
            (Kind::Nuvoton, 6) if self.index == 0x4E => {
                if !self.locked() {
                    self.bank = v;
                }
                Write::Select(port, v)
            }
            (Kind::Ite, 6) if self.index == 0x06 && self.ite_banked() && v & !0x60 == self.reg(0x06) & !0x60 => {
                self.regs.insert(0x06, v);
                Write::IteBank(v)
            }
            _ => bad("monitoring register write"),
        }
    }
}

#[derive(Default)]
pub struct SimLpc {
    /// Slot 0 at 0x2E, slot 1 at 0x4E.
    pub chips: [Option<Chip>; 2],
    slot: Option<usize>,
    bars: Vec<u16>,
    last_cfg_byte: u8,
    pub log: Vec<Write>,
}

impl SimLpc {
    pub fn new(slot0: Option<Chip>, slot1: Option<Chip>) -> Self {
        SimLpc { chips: [slot0, slot1], ..Default::default() }
    }

    pub fn chip(&mut self, slot: usize) -> &mut Chip {
        self.chips[slot].as_mut().expect("chip")
    }

    /// Nothing left open: no chip in configuration mode (an ITE at 0x4E is never taken out of it, by design) and the
    /// NCT6687D embedded controller released.
    #[track_caller]
    pub fn assert_idle(&self) {
        for (slot, c) in self.chips.iter().enumerate() {
            let Some(c) = c else { continue };
            assert!(!c.config || (slot == 1 && c.kind == Kind::Ite), "slot {slot} chip {:#06X} left in configuration mode", c.id);
            assert_eq!(c.page, 0xFF, "slot {slot}: EC page not released");
        }
    }

    fn port(slot: usize) -> u16 {
        if slot == 0 { 0x2E } else { 0x4E }
    }

    /// LpcIO `is_port_allowed`.
    fn allowed(&self, slot: usize, port: u16) -> bool {
        let cfg = Self::port(slot);
        !(0xCF8..=0xCFF).contains(&port) && (port == cfg || port == cfg + 1 || port == 0x25C || port == 0x25D || self.bars.contains(&(port & 0xFFF8)))
    }

    /// The chip that decodes a monitoring port.
    fn window(&mut self, port: u16) -> Option<&mut Chip> {
        self.chips.iter_mut().flatten().find(|c| port & 0xFFF8 == c.base & 0xFFF8)
    }

    fn outb(&mut self, slot: usize, port: u16, v: u8) {
        let cfg = Self::port(slot);
        let entry = if port == cfg {
            self.last_cfg_byte = v;
            if let Some(c) = &mut self.chips[slot] {
                if !c.config {
                    c.keys.push(v);
                    if c.keys.ends_with(c.entry_key(slot)) {
                        c.config = true;
                        c.keys.clear();
                    }
                } else if v == 0xAA && c.kind != Kind::Ite {
                    c.config = false;
                } else {
                    c.sio_index = v;
                }
            }
            if matches!(v, 0x87 | 0x01 | 0x55 | 0xAA | 0x02) { Write::Key(port, v) } else { Write::Forbidden(format!("port {port:#X} <- {v:#04X}")) }
        } else if port == cfg + 1 {
            if let Some(c) = &mut self.chips[slot] {
                if c.config && c.kind == Kind::Ite && c.sio_index == 0x02 && v & 0x02 != 0 {
                    c.config = false;
                }
            }
            if self.last_cfg_byte == 0x02 && v == 0x02 { Write::Key(port, v) } else { Write::Forbidden(format!("port {port:#X} <- {v:#04X}")) }
        } else {
            match self.window(port) {
                Some(c) => c.window_write(port, v),
                None => Write::Forbidden(format!("port {port:#X} <- {v:#04X}: no monitoring block there")),
            }
        };
        self.log.push(entry);
    }

    fn superio_out(&mut self, slot: usize, reg: u8, v: u8) {
        let mut c = self.chips[slot].as_mut().filter(|c| c.config);
        let entry = match reg {
            0x07 => {
                if let Some(c) = &mut c {
                    c.ldn = v;
                }
                Write::Ldn(v)
            }
            0x28 => match c {
                Some(c) if c.option & 0x10 != 0 && v == c.option & !0x10 => {
                    c.option = v;
                    Write::Unlock
                }
                _ => Write::Forbidden(format!("configuration register 0x28 <- {v:#04X}")),
            },
            _ => Write::Forbidden(format!("configuration register {reg:#04X} <- {v:#04X}")),
        };
        self.log.push(entry);
    }

    /// LpcIO `find_bars`: needs a chip in configuration mode, walks the logical devices and keeps stable bases.
    fn find_bars(&mut self, slot: usize) -> Option<usize> {
        // Like the module: the old list is dropped even when the chip id check then fails.
        self.bars.clear();
        let c = self.chips[slot].as_mut().filter(|c| c.config)?;
        if c.find_bars_failures > 0 {
            c.find_bars_failures -= 1;
            return None;
        }
        if matches!(c.id >> 8, 0x00 | 0xFF) {
            return None;
        }
        if c.base >= 0x100 && c.base != 0xFFFF {
            self.bars.push(c.base & 0xFFF8);
        }
        // The module leaves the last probed logical device selected.
        c.ldn = 0xFE;
        Some(0)
    }
}

impl Model for SimLpc {
    fn call(&mut self, func: &str, input: &[u64], out: &mut [u64]) -> Option<usize> {
        let arg = |i: usize| input.get(i).copied();
        if func == "ioctl_select_slot" {
            self.bars.clear();
            self.slot = None;
            self.slot = Some(usize::try_from(arg(0)?).ok().filter(|&s| s < 2)?);
            return Some(0);
        }
        let slot = self.slot?;
        match func {
            "ioctl_find_bars" => self.find_bars(slot),
            "ioctl_pio_inb" | "ioctl_pio_outb" => {
                let port = arg(0)? as u16;
                if !self.allowed(slot, port) {
                    self.log.push(Write::Forbidden(format!("{func} on port {port:#X}, which the module denies")));
                    return None;
                }
                if func == "ioctl_pio_outb" {
                    self.outb(slot, port, arg(1)? as u8);
                    return Some(0);
                }
                let cfg = Self::port(slot);
                let v = if port == cfg || port == cfg + 1 { 0xFF } else { self.window(port).map_or(0xFF, |c| c.window_read(port & 7)) };
                one(out, v.into())
            }
            "ioctl_superio_inb" => {
                let v = self.chips[slot].as_mut().map_or(0xFF, |c| c.config_read(arg(0).unwrap_or(0) as u8));
                one(out, v.into())
            }
            "ioctl_superio_outb" => {
                self.superio_out(slot, arg(0)? as u8, arg(1)? as u8);
                Some(0)
            }
            _ => {
                self.log.push(Write::Forbidden(format!("unexpected LpcIO ioctl {func}")));
                None
            }
        }
    }
}
