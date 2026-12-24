//! PawnIO IntelMSR / AMDFamily17 modules: MSRs per logical processor, AMD SMN, running counters.
use super::{clock, one, Model, Write};
use std::cell::Cell;
use std::collections::HashMap;
use std::time::Instant;

thread_local!(static CPU: Cell<u32> = const { Cell::new(0) });

/// The simulated thread affinity: MSR reads inside `f` come from logical processor `cpu`.
pub fn on_cpu<T>(cpu: u32, f: impl FnOnce() -> T) -> T {
    let prev = CPU.replace(cpu);
    let r = f();
    CPU.set(prev);
    r
}

/// Allow lists of the modules (IntelMSR.p / AMDFamily17.p `is_allowed_msr_read`), reduced to what could be read here.
const INTEL_ALLOWED: &[u64] = &[0xE7, 0xE8, 0x198, 0x19C, 0x1A2, 0x1B1, 0x606, 0x611, 0x619, 0x639, 0x641];
const AMD_ALLOWED: &[u64] = &[0xC000_00E7, 0xC000_00E8, 0xC001_0299, 0xC001_029A, 0xC001_029B];

#[derive(Clone, Copy)]
struct Counter {
    start: u64,
    per_second: f64,
    /// Energy status MSRs count in 32 bits and wrap.
    bits32: bool,
}

pub struct SimMsr {
    amd: bool,
    t0: Instant,
    /// `(logical processor or any, msr)`.
    values: HashMap<(Option<u32>, u64), u64>,
    counters: HashMap<(Option<u32>, u64), Counter>,
    pub smn: HashMap<u64, u32>,
    pub log: Vec<Write>,
}

impl SimMsr {
    pub fn new(amd: bool) -> Self {
        SimMsr { amd, t0: clock::now(), values: HashMap::new(), counters: HashMap::new(), smn: HashMap::new(), log: Vec::new() }
    }

    pub fn set(&mut self, msr: u64, v: u64) {
        self.values.insert((None, msr), v);
    }

    pub fn set_on(&mut self, cpu: u32, msr: u64, v: u64) {
        self.values.insert((Some(cpu), msr), v);
    }

    /// Energy counter (32 bit) drawing `watts`, in units of `unit_j`, starting at `start`.
    pub fn energy(&mut self, cpu: Option<u32>, msr: u64, watts: f64, unit_j: f64, start: u32) {
        self.counters.insert((cpu, msr), Counter { start: start.into(), per_second: watts / unit_j, bits32: true });
    }

    /// APERF of one logical processor running at an effective `mhz`.
    pub fn aperf(&mut self, cpu: u32, msr: u64, mhz: f64) {
        self.counters.insert((Some(cpu), msr), Counter { start: 1_000_000, per_second: mhz * 1e6, bits32: false });
    }

    fn msr(&self, msr: u64) -> Option<u64> {
        let allowed = if self.amd { AMD_ALLOWED } else { INTEL_ALLOWED };
        if !allowed.contains(&msr) {
            return None;
        }
        let keys = [(Some(CPU.get()), msr), (None, msr)];
        if let Some(c) = keys.iter().find_map(|k| self.counters.get(k)) {
            let elapsed = clock::now().duration_since(self.t0).as_secs_f64();
            let v = c.start.wrapping_add((c.per_second * elapsed).round() as u64);
            return Some(if c.bits32 { v & 0xFFFF_FFFF } else { v });
        }
        // Anything else faults (#GP): the module call fails.
        keys.iter().find_map(|k| self.values.get(k)).copied()
    }
}

impl Model for SimMsr {
    fn call(&mut self, func: &str, input: &[u64], out: &mut [u64]) -> Option<usize> {
        match (func, input) {
            ("ioctl_read_msr", &[m]) => one(out, self.msr(m)?),
            // Unimplemented SMN addresses read as 0.
            ("ioctl_read_smn", &[a]) if self.amd => one(out, self.smn.get(&a).copied().unwrap_or(0).into()),
            _ => {
                self.log.push(Write::Forbidden(format!("CPU module call {func} {input:X?}")));
                None
            }
        }
    }
}
