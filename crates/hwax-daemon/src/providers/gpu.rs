//! Vendor-agnostic GPU sensors via the WDDM kernel thunks (D3DKMT*, gdi32): the same source as Task Manager.
//! ~0 MB vs ~21 MB private for NVML, which maps the whole NVIDIA user-mode driver and never releases it.
//! NVIDIA board power, thermal sensors, and throttling come from NVAPI (nvapi.rs),
//! AMD metrics from ADLX (adlx.rs), and Intel metrics from IGCL (igcl.rs), matched by PCI bus.
use super::adlx::AdlxGpu;
use super::igcl::IgclGpu;
use super::nvapi::NvGpu;
use super::report::{self, Section};
use super::slots::{DeviceKey, Slots};
use super::{desc, from_wide, port, MIB};
use crate::provider::{HardwareProvider, Readings};
use anyhow::Result;
use hwax_protocol::{DeviceInfo, SensorCategory::Gpu as Cat, SensorDescriptor, SensorId, SensorUnit as U};
use std::mem::{size_of, zeroed};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;
use windows_sys::Wdk::Graphics::Direct3D::*;
use windows_sys::Win32::Foundation::LUID;

const RENDER: u32 = 1 << 0;
const SOFTWARE: u32 = 1 << 2;
const INDIRECT_DISPLAY: u32 = 1 << 6;
const NO_PCI_BUS: u32 = u32::MAX;
const VENDOR_AMD: u32 = 0x1002;

static SLOTS: Mutex<Slots> = Mutex::new(Slots::new());

struct Gpu {
    index: usize,
    h: u32,
    luid: LUID,
    nodes: u32,
    core_node: Option<u32>,
    vram_segs: Vec<u32>,
    last_busy: Option<(Instant, Vec<i64>)>,
    fan_from_kmt: bool,
    temp_from_kmt: bool,
    nv: Option<NvGpu>,
    amd: Option<AdlxGpu>,
    intel: Option<IgclGpu>,
}

#[derive(Default)]
pub struct GpuKmt {
    gpus: Vec<Gpu>,
    ports: Vec<DeviceInfo>,
}

fn close(h: u32) {
    let c = D3DKMT_CLOSEADAPTER { hAdapter: h };
    unsafe { D3DKMTCloseAdapter(&c) };
}

impl Drop for GpuKmt {
    fn drop(&mut self) {
        self.gpus.iter().for_each(|g| close(g.h));
    }
}

fn query<T>(h: u32, ty: KMTQUERYADAPTERINFOTYPE, v: &mut T) -> bool {
    let mut q = D3DKMT_QUERYADAPTERINFO {
        hAdapter: h,
        Type: ty,
        pPrivateDriverData: (v as *mut T).cast(),
        PrivateDriverDataSize: size_of::<T>() as u32,
    };
    unsafe { D3DKMTQueryAdapterInfo(&mut q) == 0 }
}

fn device_ids(h: u32) -> Option<D3DKMT_DEVICE_IDS> {
    let mut q: D3DKMT_QUERY_DEVICE_IDS = unsafe { zeroed() };
    query(h, KMTQAITYPE_PHYSICALADAPTERDEVICEIDS, &mut q).then_some(q.DeviceIds)
}

/// `id` is a node or segment id depending on `ty`.
fn stats(luid: LUID, ty: D3DKMT_QUERYSTATISTICS_TYPE, id: u32) -> Option<D3DKMT_QUERYSTATISTICS_RESULT> {
    let mut s: D3DKMT_QUERYSTATISTICS = unsafe { zeroed() };
    s.Type = ty;
    s.AdapterLuid = luid;
    match ty {
        D3DKMT_QUERYSTATISTICS_NODE => s.Anonymous.QueryNode.NodeId = id,
        _ => s.Anonymous.QuerySegment.SegmentId = id,
    }
    (unsafe { D3DKMTQueryStatistics(&s) } == 0).then_some(s.QueryResult)
}

fn perf(h: u32) -> Option<D3DKMT_ADAPTER_PERFDATA> {
    let mut p: D3DKMT_ADAPTER_PERFDATA = unsafe { zeroed() };
    query(h, KMTQAITYPE_ADAPTERPERFDATA, &mut p).then_some(p)
}

fn node_perf(h: u32, node: u32) -> Option<D3DKMT_NODE_PERFDATA> {
    let mut p: D3DKMT_NODE_PERFDATA = unsafe { zeroed() };
    p.NodeOrdinal = node;
    query(h, KMTQAITYPE_NODEPERFDATA, &mut p).then_some(p)
}

/// Core temperature from the kernel reading (tenths of °C) or else from the vendor API. 0 means no reading: some drivers
/// report a maximum but leave the temperature empty.
fn core_temp(kmt: Option<u32>, vendor: impl FnOnce() -> Option<f64>) -> Option<f64> {
    kmt.filter(|&t| t > 0).map(|t| t as f64 / 10.0).or_else(vendor)
}

/// Running time per node; `None` when no node answers (adapter gone or reset).
fn busy_times(g: &Gpu) -> Option<Vec<i64>> {
    let times: Vec<Option<i64>> = (0..g.nodes)
        .map(|n| {
            stats(g.luid, D3DKMT_QUERYSTATISTICS_NODE, n)
                .map(|r| unsafe { r.NodeInformation.GlobalInformation.RunningTime })
        })
        .collect();
    times.iter().any(Option::is_some).then(|| times.into_iter().map(Option::unwrap_or_default).collect())
}

/// (used, total) MB; `None` when no segment answers (adapter gone or reset).
fn vram(g: &Gpu) -> Option<(f64, f64)> {
    g.vram_segs
        .iter()
        .filter_map(|&s| stats(g.luid, D3DKMT_QUERYSTATISTICS_SEGMENT, s))
        .map(|r| {
            let si = unsafe { r.SegmentInformation };
            (si.BytesResident as f64 / MIB, si.CommitLimit as f64 / MIB)
        })
        .reduce(|(used, total), (u, t)| (used + u, total + t))
}

impl HardwareProvider for GpuKmt {
    fn name(&self) -> &'static str {
        "gpu"
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        report::reset(Section::Gpu);
        let mut e = D3DKMT_ENUMADAPTERS2 { NumAdapters: 0, pAdapters: std::ptr::null_mut() };
        if unsafe { D3DKMTEnumAdapters2(&mut e) } != 0 || e.NumAdapters == 0 {
            return Ok(Vec::new());
        }
        let mut list: Vec<D3DKMT_ADAPTERINFO> = vec![unsafe { zeroed() }; e.NumAdapters as usize];
        e.pAdapters = list.as_mut_ptr();
        if unsafe { D3DKMTEnumAdapters2(&mut e) } != 0 {
            return Ok(Vec::new());
        }
        list.truncate((e.NumAdapters as usize).min(list.len()));
        let mut out = Vec::new();
        let mut seen_bus = Vec::new();
        let mut nv_gpus = NvGpu::probe();
        // Probed on the first AMD adapter only: every ADLXInitialize/Terminate cycle leaks memory, handles and
        // threads inside amdadlx64.dll, which can be installed with no AMD GPU enabled.
        let mut amd_gpus: Option<Vec<AdlxGpu>> = None;
        let mut intel_gpus = IgclGpu::probe();
        let mut found = Vec::new();
        let mut keys = Vec::new();
        for a in list {
            let mut ty = 0u32;
            let mut addr: D3DKMT_ADAPTERADDRESS = unsafe { zeroed() };
            let physical = query(a.hAdapter, KMTQAITYPE_ADAPTERTYPE, &mut ty)
                && ty & RENDER != 0
                && ty & (SOFTWARE | INDIRECT_DISPLAY) == 0
                && query(a.hAdapter, KMTQAITYPE_ADAPTERADDRESS, &mut addr)
                && addr.BusNumber != NO_PCI_BUS;
            let bus = (addr.BusNumber, addr.DeviceNumber, addr.FunctionNumber);
            let Some(pd) = perf(a.hAdapter).filter(|_| physical && !seen_bus.contains(&bus)) else {
                close(a.hAdapter);
                continue;
            };
            seen_bus.push(bus);
            // Not the LUID: it changes when the driver restarts.
            let ids = device_ids(a.hAdapter);
            let model = ids.map_or_else(String::new, |d| {
                format!("{:x}:{:x}:{:x}:{:x}:{:x}", d.VendorID, d.DeviceID, d.SubVendorID, d.SubSystemID, d.RevisionID)
            });
            keys.push(DeviceKey { id: format!("{bus:?} {model}"), model });
            found.push((a, addr, pd, ids.map(|d| d.VendorID)));
        }
        let numbers = SLOTS.lock().unwrap_or_else(PoisonError::into_inner).assign(keys);
        for ((a, addr, pd, vendor), i) in found.into_iter().zip(numbers) {
            let mut reg: D3DKMT_ADAPTERREGISTRYINFO = unsafe { zeroed() };
            query(a.hAdapter, KMTQAITYPE_ADAPTERREGISTRYINFO, &mut reg);
            let mut caps: D3DKMT_ADAPTER_PERFDATACAPS = unsafe { zeroed() };
            query(a.hAdapter, KMTQAITYPE_ADAPTERPERFDATA_CAPS, &mut caps);
            let info = stats(a.AdapterLuid, D3DKMT_QUERYSTATISTICS_ADAPTER, 0)
                .map(|r| unsafe { r.AdapterInformation })
                .map_or((0, 0), |ai| (ai.NodeCount, ai.NbSegments));
            let mut g = Gpu {
                index: i,
                h: a.hAdapter,
                luid: a.AdapterLuid,
                nodes: info.0,
                core_node: None,
                vram_segs: Vec::new(),
                last_busy: None,
                fan_from_kmt: caps.MaxFanRPM > 0,
                temp_from_kmt: pd.Temperature > 0 || caps.TemperatureMax > 0,
                nv: None,
                amd: None,
                intel: None,
            };
            g.nv = nv_gpus.iter().position(|b| b.bus == addr.BusNumber).map(|k| nv_gpus.swap_remove(k));
            if vendor.is_none_or(|v| v == VENDOR_AMD) {
                let amd_gpus = amd_gpus.get_or_insert_with(AdlxGpu::probe);
                g.amd = amd_gpus.iter().position(|b| b.bus == addr.BusNumber).map(|k| amd_gpus.swap_remove(k));
            }
            g.intel = intel_gpus.iter().position(|b| b.bus == addr.BusNumber).map(|k| intel_gpus.swap_remove(k));
            g.vram_segs = (0..info.1)
                .filter(|&s| {
                    stats(g.luid, D3DKMT_QUERYSTATISTICS_SEGMENT, s)
                        .is_some_and(|r| unsafe { r.SegmentInformation.Aperture } == 0)
                })
                .collect();
            let core =
                (0..g.nodes).filter_map(|n| node_perf(g.h, n).map(|p| (n, p.MaxFrequency))).max_by_key(|&(_, f)| f);
            g.core_node = core.filter(|&(_, f)| f > 0).map(|(n, _)| n);

            let dev = [from_wide(&reg.AdapterString), from_wide(&reg.ChipType)]
                .into_iter()
                .find(|s| !s.is_empty())
                .unwrap_or_else(|| format!("GPU {i}"));
            let apis = [(g.nv.is_some(), "NVAPI"), (g.amd.is_some(), "ADLX"), (g.intel.is_some(), "IGCL")];
            let api = apis.iter().find(|a| a.0).map_or("D3DKMT only (no NVAPI/ADLX/IGCL data for this adapter)", |a| a.1);
            report::add(Section::Gpu, format!("GPU {i}: {dev}, {api}"));
            if let Some(port) = port::gpu(addr.BusNumber, addr.DeviceNumber, addr.FunctionNumber) {
                self.ports.push(DeviceInfo { id: format!("gpu.{i}"), port });
            }
            let mut add = |m: &str, n: &str, u: U, min: f64, max: f64| {
                out.push(desc(format!("gpu.{i}.{m}"), &dev, n, Cat, u, min, max))
            };
            if g.temp_from_kmt || g.amd.as_ref().is_some_and(AdlxGpu::has_temp) {
                let max = if caps.TemperatureMax > 0 { caps.TemperatureMax as f64 / 10.0 } else { 95.0 };
                add("temp.core", "GPU Core Temperature", U::Celsius, 20.0, max);
            } else if g.intel.as_ref().is_some_and(IgclGpu::has_gpu_temp) {
                add("temp.core", "GPU Core Temperature", U::Celsius, 20.0, 105.0);
            }
            if g.nv.as_ref().is_some_and(NvGpu::has_hotspot) || g.amd.as_ref().is_some_and(AdlxGpu::has_hotspot) {
                add("temp.hotspot", "GPU Hot Spot Temperature", U::Celsius, 20.0, 110.0);
            }
            if g.nv.as_ref().is_some_and(NvGpu::has_memory_temp)
                || g.intel.as_ref().is_some_and(IgclGpu::has_vram_temp)
                || g.amd.as_ref().is_some_and(AdlxGpu::has_mem_temp)
            {
                add("temp.memory", "GPU Memory Junction Temperature", U::Celsius, 20.0, 110.0);
            }
            if g.nodes > 0 {
                add("load.core", "GPU Core Load", U::Percent, 0.0, 100.0);
            }
            if !g.vram_segs.is_empty() {
                let total = vram(&g).map_or(0.0, |v| v.1);
                add("vram.used_mb", "VRAM Used", U::Megabyte, 0.0, total);
                add("vram.total_mb", "VRAM Total", U::Megabyte, 0.0, total);
            }
            if let Some((_, max)) = core.filter(|&(_, f)| f > 0) {
                add("clock.core", "GPU Core Clock", U::Mhz, 0.0, max as f64 / 1e6);
            } else if g.intel.as_ref().is_some_and(IgclGpu::has_gpu_clock) {
                add("clock.core", "GPU Core Clock", U::Mhz, 0.0, 3000.0);
            }
            if pd.MemoryFrequency > 0 || pd.MaxMemoryFrequency > 0 {
                let max = pd.MaxMemoryFrequency.max(pd.MemoryFrequency) as f64 / 1e6;
                add("clock.memory", "GPU Memory Clock", U::Mhz, 0.0, max);
            }
            let power_max = g
                .nv
                .as_ref()
                .and_then(NvGpu::power_limit_w)
                .or_else(|| (g.amd.as_ref().is_some_and(AdlxGpu::has_power) || g.intel.as_ref().is_some_and(IgclGpu::has_power)).then_some(600.0));
            if let Some(max_w) = power_max {
                add("power", "GPU Power", U::Watt, 0.0, max_w);
            }
            if pd.Power > 0 {
                add("power.percent", "GPU Power (% TDP)", U::Percent, 0.0, 100.0);
            }
            if g.fan_from_kmt {
                add("fan.0.rpm", "GPU Fan Speed", U::Rpm, 0.0, caps.MaxFanRPM as f64);
            } else if g.amd.as_ref().is_some_and(AdlxGpu::has_fan_rpm) || g.intel.as_ref().is_some_and(IgclGpu::has_fan_rpm) {
                add("fan.0.rpm", "GPU Fan Speed", U::Rpm, 0.0, 4000.0);
            }
            if g.amd.as_ref().is_some_and(AdlxGpu::has_fan_pct) || g.intel.as_ref().is_some_and(IgclGpu::has_fan_pct) {
                add("fan.0.percent", "GPU Fan #0", U::Percent, 0.0, 100.0);
            }
            if g.nv.as_ref().is_some_and(NvGpu::has_throttle) || g.intel.as_ref().is_some_and(IgclGpu::has_throttle) {
                add("throttle.thermal", "GPU Thermal Throttling", U::Count, 0.0, 1.0);
                add("throttle.power", "GPU Power Throttling", U::Count, 0.0, 1.0);
            }
            self.gpus.push(g);
        }
        Ok(out)
    }

    fn devices(&self) -> Vec<DeviceInfo> {
        self.ports.clone()
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let mut out = Readings::new();
        for g in &mut self.gpus {
            let prefix = format!("gpu.{}.", g.index);
            let metrics: Vec<&str> = requested.iter().filter_map(|id| id.strip_prefix(&prefix)).collect();
            if metrics.is_empty() {
                g.last_busy = None;
                continue;
            }
            let pd = metrics
                .iter()
                .any(|m| matches!(*m, "temp.core" | "clock.memory" | "power.percent") || (*m == "fan.0.rpm" && g.fan_from_kmt))
                .then(|| perf(g.h))
                .flatten();
            if !metrics.contains(&"load.core") {
                g.last_busy = None;
            }
            let kmt_temp = pd.filter(|_| g.temp_from_kmt).map(|p| p.Temperature);
            let kmt_has_temp = core_temp(kmt_temp, || None).is_some();
            let mut mem = None;
            let mut nv_thermals = None;
            let mut nv_throttle = None;
            let mut amd_metrics = None;
            let mut intel_metrics = None;
            let need_amd = g.amd.is_some()
                && metrics.iter().any(|m| {
                    matches!(*m, "power" | "temp.hotspot" | "temp.memory" | "fan.0.percent")
                        || (*m == "fan.0.rpm" && !g.fan_from_kmt)
                        || (*m == "temp.core" && !kmt_has_temp)
                });
            let need_intel = g.intel.is_some()
                && metrics.iter().any(|m| {
                    matches!(*m, "power" | "temp.memory" | "fan.0.percent" | "throttle.thermal" | "throttle.power")
                        || (*m == "fan.0.rpm" && !g.fan_from_kmt)
                        || (*m == "temp.core" && !kmt_has_temp)
                        || (*m == "clock.core" && g.core_node.is_none())
                });
            for m in metrics {
                let v = match m {
                    "temp.core" => core_temp(kmt_temp, || {
                        amd_metrics
                            .get_or_insert_with(|| need_amd.then(|| g.amd.as_mut().and_then(AdlxGpu::read_metrics)).flatten())
                            .and_then(|a| a.temp_c)
                            .or_else(|| {
                                intel_metrics
                                    .get_or_insert_with(|| {
                                        need_intel.then(|| g.intel.as_mut().and_then(IgclGpu::read_metrics)).flatten()
                                    })
                                    .and_then(|x| x.gpu_temp)
                            })
                    }),
                    "fan.0.percent" => amd_metrics
                        .get_or_insert_with(|| need_amd.then(|| g.amd.as_mut().and_then(AdlxGpu::read_metrics)).flatten())
                        .and_then(|a| a.fan_pct)
                        .or_else(|| {
                            intel_metrics
                                .get_or_insert_with(|| need_intel.then(|| g.intel.as_mut().and_then(IgclGpu::read_metrics)).flatten())
                                .and_then(|x| x.fan_pct)
                        }),
                    "temp.hotspot" => nv_thermals
                        .get_or_insert_with(|| g.nv.as_mut().and_then(NvGpu::read_thermals))
                        .and_then(|t| t.hotspot)
                        .or_else(|| {
                            amd_metrics
                                .get_or_insert_with(|| need_amd.then(|| g.amd.as_mut().and_then(AdlxGpu::read_metrics)).flatten())
                                .and_then(|a| a.hotspot_c)
                        }),
                    "temp.memory" => nv_thermals
                        .get_or_insert_with(|| g.nv.as_mut().and_then(NvGpu::read_thermals))
                        .and_then(|t| t.memory)
                        .or_else(|| {
                            intel_metrics
                                .get_or_insert_with(|| need_intel.then(|| g.intel.as_mut().and_then(IgclGpu::read_metrics)).flatten())
                                .and_then(|x| x.vram_temp)
                        })
                        .or_else(|| {
                            amd_metrics
                                .get_or_insert_with(|| need_amd.then(|| g.amd.as_mut().and_then(AdlxGpu::read_metrics)).flatten())
                                .and_then(|a| a.mem_temp_c)
                        }),
                    "clock.memory" => pd.map(|p| p.MemoryFrequency as f64 / 1e6),
                    "power.percent" => pd.map(|p| p.Power as f64 / 10.0),
                    "fan.0.rpm" if g.fan_from_kmt => pd.map(|p| p.FanRPM as f64),
                    "fan.0.rpm" => amd_metrics
                        .get_or_insert_with(|| need_amd.then(|| g.amd.as_mut().and_then(AdlxGpu::read_metrics)).flatten())
                        .and_then(|a| a.fan_rpm)
                        .or_else(|| {
                            intel_metrics
                                .get_or_insert_with(|| need_intel.then(|| g.intel.as_mut().and_then(IgclGpu::read_metrics)).flatten())
                                .and_then(|x| x.fan_rpm)
                        }),
                    "power" => g
                        .nv
                        .as_mut()
                        .and_then(NvGpu::read_power)
                        .or_else(|| {
                            amd_metrics
                                .get_or_insert_with(|| need_amd.then(|| g.amd.as_mut().and_then(AdlxGpu::read_metrics)).flatten())
                                .and_then(|a| a.power_w)
                        })
                        .or_else(|| {
                            intel_metrics
                                .get_or_insert_with(|| need_intel.then(|| g.intel.as_mut().and_then(IgclGpu::read_metrics)).flatten())
                                .and_then(|x| x.power_w)
                        }),
                    "throttle.thermal" | "throttle.power" => {
                        let flags = (*nv_throttle.get_or_insert_with(|| g.nv.as_mut().and_then(NvGpu::read_throttle))).or_else(
                            || {
                                intel_metrics
                                    .get_or_insert_with(|| need_intel.then(|| g.intel.as_mut().and_then(IgclGpu::read_metrics)).flatten())
                                    .map(|x| (x.throttle_thermal, x.throttle_power))
                            },
                        );
                        flags.map(|(th, pw)| if if m == "throttle.thermal" { th } else { pw } { 1.0 } else { 0.0 })
                    }
                    "clock.core" if g.core_node.is_some() => {
                        g.core_node.and_then(|n| node_perf(g.h, n)).map(|p| p.Frequency as f64 / 1e6)
                    }
                    "clock.core" => intel_metrics
                        .get_or_insert_with(|| need_intel.then(|| g.intel.as_mut().and_then(IgclGpu::read_metrics)).flatten())
                        .and_then(|x| x.gpu_clock_mhz),
                    "vram.used_mb" | "vram.total_mb" => {
                        let v = *mem.get_or_insert_with(|| vram(g));
                        v.map(|(used, total)| if m == "vram.used_mb" { used } else { total })
                    }
                    "load.core" => {
                        // Task Manager semantics: busiest engine over the elapsed wall time (100 ns units).
                        let now = busy_times(g).map(|b| (Instant::now(), b));
                        let load = now.as_ref().zip(g.last_busy.as_ref()).and_then(|((t1, b1), (t0, b0))| {
                            let wall = t1.duration_since(*t0).as_nanos() as f64 / 100.0;
                            (wall > 0.0).then(|| {
                                b1.iter()
                                    .zip(b0)
                                    .map(|(b, a)| (b - a).max(0) as f64 / wall * 100.0)
                                    .fold(0.0, f64::max)
                                    .min(100.0)
                            })
                        });
                        g.last_busy = now;
                        load
                    }
                    _ => None,
                };
                if let Some(v) = v {
                    out.insert(format!("{prefix}{m}"), v);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};

    fn handles() -> u32 {
        let mut n = 0;
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n) };
        n
    }

    #[test]
    #[ignore = "counts process handles: run alone, on a PC with the AMD driver installed"]
    fn reprobe_does_not_grow_handles() {
        let probe = || GpuKmt::default().probe().map(|d| d.len());
        for _ in 0..3 {
            let _ = probe();
        }
        let before = handles();
        for _ in 0..30 {
            let _ = probe();
        }
        let after = handles();
        println!("handles {before} -> {after}");
        assert!(after < before + 20, "handles {before} -> {after}");
    }

    #[test]
    fn zero_temperature_falls_back_to_the_vendor_reading() {
        assert_eq!(core_temp(Some(0), || Some(48.0)), Some(48.0));
        assert_eq!(core_temp(Some(0), || None), None);
        assert_eq!(core_temp(Some(615), || Some(48.0)), Some(61.5));
        assert_eq!(core_temp(None, || Some(48.0)), Some(48.0));
    }

    /// An adapter that stopped answering (driver update, TDR, disabled): no reading, not a zero.
    #[test]
    fn dead_adapter_reports_no_vram_or_load() {
        let g = Gpu {
            index: 0,
            h: 0,
            luid: LUID { LowPart: u32::MAX, HighPart: -1 },
            nodes: 2,
            core_node: None,
            vram_segs: vec![0],
            last_busy: None,
            fan_from_kmt: false,
            temp_from_kmt: false,
            nv: None,
            amd: None,
            intel: None,
        };
        let mut p = GpuKmt { gpus: vec![g], ports: Vec::new() };
        let ids: Vec<SensorId> = ["load.core", "vram.used_mb", "vram.total_mb"].map(|m| format!("gpu.0.{m}")).into();
        p.poll(&ids);
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(p.poll(&ids), Readings::new());
    }
}
