use hwax_protocol::{DeviceInfo, SensorDescriptor, SensorId};
use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use tracing::{error, info, warn};

pub type Readings = HashMap<SensorId, f64>;

pub trait HardwareProvider {
    fn name(&self) -> &'static str;
    /// Called once at startup. Empty result or error => provider is dropped.
    fn probe(&mut self) -> anyhow::Result<Vec<SensorDescriptor>>;
    /// Ports of the devices found by the last probe, where known.
    fn devices(&self) -> Vec<DeviceInfo> {
        Vec::new()
    }
    /// Must read only the requested ids.
    fn poll(&mut self, requested: &[SensorId]) -> Readings;
}

pub struct Registry {
    providers: Vec<Box<dyn HardwareProvider>>,
    owner: HashMap<SensorId, usize>,
    descriptors: Vec<SensorDescriptor>,
}

impl Registry {
    pub fn probe_all(candidates: Vec<Box<dyn HardwareProvider>>) -> Self {
        let mut r = Registry { providers: Vec::new(), owner: HashMap::new(), descriptors: Vec::new() };
        for p in candidates {
            r.add(p);
        }
        r
    }

    /// Probes and registers one provider; false if it was skipped.
    pub fn add(&mut self, mut p: Box<dyn HardwareProvider>) -> bool {
        let name = p.name();
        match catch_unwind(AssertUnwindSafe(|| p.probe())) {
            Ok(Ok(found)) if !found.is_empty() => {
                let idx = self.providers.len();
                let mut n = 0;
                for d in found {
                    if self.owner.contains_key(&d.id) {
                        warn!(provider = name, id = %d.id, "duplicate sensor id ignored");
                        continue;
                    }
                    self.owner.insert(d.id.clone(), idx);
                    self.descriptors.push(d);
                    n += 1;
                }
                info!(provider = name, sensors = n, "provider ready");
                self.providers.push(p);
                true
            }
            Ok(Ok(_)) => {
                info!(provider = name, "no supported hardware, provider skipped");
                false
            }
            Ok(Err(e)) => {
                warn!(provider = name, error = %e, "probe failed, provider skipped");
                crate::providers::report::probe_failed(name, &e);
                false
            }
            Err(_) => {
                error!(provider = name, "probe panicked, provider skipped");
                false
            }
        }
    }

    pub fn has(&self, name: &str) -> bool {
        self.providers.iter().any(|p| p.name() == name)
    }

    /// Drops a provider (releasing its OS handles) and its sensors.
    pub fn remove(&mut self, name: &str) -> bool {
        let Some(idx) = self.providers.iter().position(|p| p.name() == name) else { return false };
        drop(self.providers.remove(idx));
        self.descriptors.retain(|d| self.owner.get(&d.id) != Some(&idx));
        self.owner.retain(|_, i| *i != idx);
        for i in self.owner.values_mut() {
            if *i > idx {
                *i -= 1;
            }
        }
        true
    }

    pub fn descriptors(&self) -> &[SensorDescriptor] {
        &self.descriptors
    }

    pub fn devices(&self) -> Vec<DeviceInfo> {
        self.providers.iter().flat_map(|p| p.devices()).collect()
    }

    pub fn poll(&mut self, requested: &HashSet<SensorId>) -> Readings {
        let mut per: HashMap<usize, Vec<SensorId>> = HashMap::new();
        for id in requested {
            if let Some(&i) = self.owner.get(id) {
                per.entry(i).or_default().push(id.clone());
            }
        }
        let mut out = Readings::new();
        for (i, ids) in per {
            let p = &mut self.providers[i];
            match catch_unwind(AssertUnwindSafe(|| p.poll(&ids))) {
                Ok(vals) => out.extend(vals.into_iter().filter(|(k, v)| v.is_finite() && self.owner.get(k) == Some(&i))),
                Err(_) => error!(provider = p.name(), "poll panicked"),
            }
        }
        out
    }
}
