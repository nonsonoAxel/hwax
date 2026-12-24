use super::report::{self, Section};
use super::slots::{DeviceKey, Slots};
use super::{desc, MIB};
use crate::provider::{HardwareProvider, Readings};
use anyhow::Result;
use hwax_protocol::{SensorCategory::Gpu as Cat, SensorDescriptor, SensorId, SensorUnit as U};
use nvml_wrapper::enum_wrappers::device::{Clock, TemperatureSensor};
use nvml_wrapper::Nvml;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use tracing::info;

static SLOTS: Mutex<Slots> = Mutex::new(Slots::new());

#[derive(Default)]
pub struct Nvidia {
    nvml: Option<Nvml>,
    /// Sensor number -> NVML index, which shifts when a card disappears.
    gpus: BTreeMap<usize, u32>,
}

impl HardwareProvider for Nvidia {
    fn name(&self) -> &'static str {
        "nvidia"
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        report::reset(Section::Gpu);
        let nvml = match Nvml::init() {
            Ok(n) => n,
            Err(e) => {
                info!(error = %e, "NVML not available, NVIDIA provider skipped");
                report::add(Section::Gpu, format!("GPU: not read: NVML not available ({e})"));
                return Ok(Vec::new());
            }
        };
        let mut out = Vec::new();
        let count = nvml.device_count()?;
        // One key per NVML index, unreadable cards included, so that the first numbering equals the NVML one.
        let keys = (0..count)
            .map(|n| {
                let d = nvml.device_by_index(n).ok();
                let id = d
                    .and_then(|d| d.uuid().ok().or_else(|| d.pci_info().ok().map(|p| p.bus_id)))
                    .unwrap_or_else(|| format!("unreadable {n}"));
                DeviceKey { model: id.clone(), id }
            })
            .collect();
        let numbers = SLOTS.lock().unwrap_or_else(PoisonError::into_inner).assign(keys);
        for (n, i) in (0..count).zip(numbers) {
            let Ok(d) = nvml.device_by_index(n) else { continue };
            self.gpus.insert(i, n);
            let dev = d.name().unwrap_or_else(|_| format!("NVIDIA GPU {i}"));
            report::add(Section::Gpu, format!("GPU {i}: {dev}, NVML"));
            let mut add = |m: &str, n: &str, u: U, min: f64, max: f64| out.push(desc(format!("gpu.{i}.{m}"), &dev, n, Cat, u, min, max));
            if d.temperature(TemperatureSensor::Gpu).is_ok() {
                add("temp.core", "GPU Core Temperature", U::Celsius, 20.0, 95.0);
            }
            if d.utilization_rates().is_ok() {
                add("load.core", "GPU Core Load", U::Percent, 0.0, 100.0);
                add("load.memory", "GPU Memory Controller Load", U::Percent, 0.0, 100.0);
            }
            if let Ok(m) = d.memory_info() {
                let total = m.total as f64 / MIB;
                add("vram.used_mb", "VRAM Used", U::Megabyte, 0.0, total);
                add("vram.total_mb", "VRAM Total", U::Megabyte, 0.0, total);
            }
            if d.clock_info(Clock::Graphics).is_ok() {
                add("clock.core", "GPU Core Clock", U::Mhz, 0.0, 3500.0);
            }
            if d.clock_info(Clock::Memory).is_ok() {
                add("clock.memory", "GPU Memory Clock", U::Mhz, 0.0, 32000.0);
            }
            if d.power_usage().is_ok() {
                let max = d.enforced_power_limit().map(|mw| mw as f64 / 1000.0).unwrap_or(600.0);
                add("power", "GPU Power", U::Watt, 0.0, max);
            }
            for f in 0..d.num_fans().unwrap_or(0) {
                if d.fan_speed(f).is_ok() {
                    add(&format!("fan.{f}.percent"), &format!("GPU Fan #{f}"), U::Percent, 0.0, 100.0);
                }
                if d.fan_speed_rpm(f).is_ok() {
                    add(&format!("fan.{f}.rpm"), &format!("GPU Fan #{f} Speed"), U::Rpm, 0.0, 4000.0);
                }
            }
        }
        self.nvml = Some(nvml);
        Ok(out)
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let mut out = Readings::new();
        let Some(nvml) = &self.nvml else { return out };
        let mut by_gpu: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
        for id in requested {
            if let Some((i, m)) = id.strip_prefix("gpu.").and_then(|r| r.split_once('.')) {
                if let Ok(i) = i.parse::<usize>() {
                    by_gpu.entry(i).or_default().push(m);
                }
            }
        }
        for (i, metrics) in by_gpu {
            let Some(Ok(d)) = self.gpus.get(&i).map(|&n| nvml.device_by_index(n)) else { continue };
            let (mut util, mut mem) = (None, None);
            for m in metrics {
                let v = match m {
                    "temp.core" => d.temperature(TemperatureSensor::Gpu).ok().map(f64::from),
                    "load.core" | "load.memory" => util
                        .get_or_insert_with(|| d.utilization_rates().ok())
                        .as_ref()
                        .map(|u| f64::from(if m == "load.core" { u.gpu } else { u.memory })),
                    "vram.used_mb" | "vram.total_mb" => mem
                        .get_or_insert_with(|| d.memory_info().ok())
                        .as_ref()
                        .map(|x| (if m == "vram.used_mb" { x.used } else { x.total }) as f64 / MIB),
                    "clock.core" => d.clock_info(Clock::Graphics).ok().map(f64::from),
                    "clock.memory" => d.clock_info(Clock::Memory).ok().map(f64::from),
                    "power" => d.power_usage().ok().map(|mw| mw as f64 / 1000.0),
                    _ => match m.strip_prefix("fan.").and_then(|r| r.split_once('.')) {
                        Some((f, "percent")) => f.parse().ok().and_then(|f| d.fan_speed(f).ok()).map(f64::from),
                        Some((f, "rpm")) => f.parse().ok().and_then(|f| d.fan_speed_rpm(f).ok()).map(f64::from),
                        _ => None,
                    },
                };
                if let Some(v) = v {
                    out.insert(format!("gpu.{i}.{m}"), v);
                }
            }
        }
        out
    }
}
