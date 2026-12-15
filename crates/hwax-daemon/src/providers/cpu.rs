use super::pdh::{Counter, Query};
use super::{desc, reg_sz};
use crate::provider::{HardwareProvider, Readings};
use anyhow::{ensure, Result};
use hwax_protocol::{SensorCategory::Cpu as Cat, SensorDescriptor, SensorId, SensorUnit};
use std::collections::HashMap;
use tracing::warn;

const TOTAL: &str = "cpu.0.load.total";
const BASE: &str = "cpu.0.clock.base";
const EFFECTIVE: &str = "cpu.0.clock.effective";

struct LoadQuery {
    q: Query,
    util: Counter,
    cores: HashMap<String, usize>,
}

struct ClockQuery {
    q: Query,
    freq: Counter,
    perf: Counter,
}

#[derive(Default)]
pub struct Cpu {
    load: Option<LoadQuery>,
    clock: Option<ClockQuery>,
}

fn core_id(i: usize) -> SensorId {
    format!("cpu.0.load.core.{i}")
}

pub fn cpu_name() -> Option<String> {
    reg_sz(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString")
}

fn load_query() -> Result<LoadQuery> {
    let q = Query::open()?;
    let util = q.add(r"\Processor Information(*)\% Processor Utility")?;
    q.collect();
    let names = util.instances();
    ensure!(names.iter().any(|n| n == "_Total"), "no _Total processor instance");
    // Instances are "<group>,<index>"; logical index = position in (group, index) order.
    let mut keys: Vec<(u32, u32, String)> = names
        .into_iter()
        .filter_map(|n| {
            let (g, c) = n.split_once(',')?;
            Some((g.parse().ok()?, c.parse().ok()?, n))
        })
        .collect();
    keys.sort();
    let cores = keys.into_iter().enumerate().map(|(i, (_, _, n))| (n, i)).collect();
    Ok(LoadQuery { q, util, cores })
}

fn clock_query() -> Result<ClockQuery> {
    let q = Query::open()?;
    let freq = q.add(r"\Processor Information(_Total)\Processor Frequency")?;
    let perf = q.add(r"\Processor Information(_Total)\% Processor Performance")?;
    q.collect();
    Ok(ClockQuery { q, freq, perf })
}

impl HardwareProvider for Cpu {
    fn name(&self) -> &'static str {
        "cpu"
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        let device = cpu_name().unwrap_or_else(|| "CPU".into());
        let mut out = Vec::new();
        match load_query() {
            Ok(l) => {
                out.push(desc(TOTAL.into(), &device, "CPU Total Load", Cat, SensorUnit::Percent, 0.0, 100.0));
                for i in 0..l.cores.len() {
                    out.push(desc(core_id(i), &device, format!("CPU Thread #{i} Load"), Cat, SensorUnit::Percent, 0.0, 100.0));
                }
                self.load = Some(l);
            }
            Err(e) => warn!(error = %e, "CPU load counters unavailable"),
        }
        match clock_query() {
            Ok(c) => {
                out.push(desc(BASE.into(), &device, "CPU Base Clock", Cat, SensorUnit::Mhz, 0.0, 6000.0));
                out.push(desc(EFFECTIVE.into(), &device, "CPU Effective Clock", Cat, SensorUnit::Mhz, 0.0, 6000.0));
                self.clock = Some(c);
            }
            Err(e) => warn!(error = %e, "CPU clock counters unavailable"),
        }
        Ok(out)
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let mut out = Readings::new();
        let wants = |p: &str| requested.iter().any(|id| id.starts_with(p));
        if let Some(l) = self.load.as_ref().filter(|l| wants("cpu.0.load.") && l.q.collect()) {
            for (name, v) in l.util.array() {
                let Some(v) = v else { continue };
                let id = match (name.as_str(), l.cores.get(&name)) {
                    ("_Total", _) => TOTAL.to_string(),
                    (_, Some(&i)) => core_id(i),
                    _ => continue,
                };
                if requested.contains(&id) {
                    out.insert(id, v.clamp(0.0, 100.0));
                }
            }
        }
        if let Some(c) = self.clock.as_ref().filter(|c| wants("cpu.0.clock.") && c.q.collect()) {
            if let Some(base) = c.freq.value() {
                out.insert(BASE.into(), base);
                if let Some(perf) = c.perf.value() {
                    out.insert(EFFECTIVE.into(), base * perf / 100.0);
                }
            }
        }
        out
    }
}
