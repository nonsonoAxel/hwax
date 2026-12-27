use super::slots::{DeviceKey, Slots};
use super::{desc, from_wide, port, GIB};
use crate::provider::{HardwareProvider, Readings};
use anyhow::{ensure, Result};
use hwax_protocol::{DeviceInfo, SensorCategory::Network as Cat, SensorDescriptor, SensorId, SensorUnit as U};
use std::collections::HashMap;
use std::ptr::null_mut;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Instant;
use windows_sys::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfEntry2, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2};
use windows_sys::Win32::NetworkManagement::Ndis::{IfOperStatusUp, NET_LUID_LH};

const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
const FLAG_HARDWARE: u8 = 0x1;
const FLAG_FILTER: u8 = 0x2;

static SLOTS: Mutex<Slots> = Mutex::new(Slots::new());

/// Session totals by sensor number: "session" is the life of the daemon, the providers live until the next refresh.
static SESSIONS: LazyLock<Mutex<HashMap<usize, Session>>> = LazyLock::new(Mutex::default);

struct Session {
    adapter: u128,
    rx: Counter,
    tx: Counter,
}

struct Counter {
    last: u64,
    total: u64,
}

impl Counter {
    fn starting_at(current: u64) -> Self {
        Counter { last: current, total: 0 }
    }

    /// Session GiB at this reading. A counter below the last one was reset: all of it is new traffic.
    fn advance(&mut self, current: u64) -> f64 {
        self.total += current.checked_sub(self.last).unwrap_or(current);
        self.last = current;
        self.total as f64 / GIB
    }
}

/// Session (received, sent) GiB of the adapter numbered `index`, from its current counters.
fn advance(sessions: &mut HashMap<usize, Session>, index: usize, adapter: u128, rx: u64, tx: u64) -> (f64, f64) {
    let s = sessions.entry(index).or_insert_with(|| Session { adapter, rx: Counter::starting_at(rx), tx: Counter::starting_at(tx) });
    if s.adapter != adapter {
        // Re-created under the same number: its counters started over.
        (s.adapter, s.rx.last, s.tx.last) = (adapter, 0, 0);
    }
    (s.rx.advance(rx), s.tx.advance(tx))
}

fn session_gb(index: usize, adapter: u128, row: &MIB_IF_ROW2) -> (f64, f64) {
    advance(&mut SESSIONS.lock().unwrap_or_else(PoisonError::into_inner), index, adapter, row.InOctets, row.OutOctets)
}

fn adapter_guid(row: &MIB_IF_ROW2) -> u128 {
    let g = row.InterfaceGuid;
    u128::from(g.data1) << 96 | u128::from(g.data2) << 80 | u128::from(g.data3) << 64 | u128::from(u64::from_be_bytes(g.data4))
}

struct Iface {
    index: usize,
    adapter: u128,
    luid: NET_LUID_LH,
    last: (Instant, u64, u64),
}

/// A virtual adapter re-created by its software (VPN) has a new GUID and often a new made-up MAC (locally administered,
/// or none): only its description stays. A real MAC tells two adapters of the same model apart.
fn model_key(description: &str, mac: &[u8]) -> String {
    match mac.first() {
        Some(first) if first & 0x02 == 0 && mac.iter().any(|&b| b != 0) => format!("{description} {mac:02x?}"),
        _ => description.to_string(),
    }
}

#[derive(Default)]
pub struct Network {
    ifaces: Vec<Iface>,
    ports: Vec<DeviceInfo>,
}

impl HardwareProvider for Network {
    fn name(&self) -> &'static str {
        "network"
    }

    fn probe(&mut self) -> Result<Vec<SensorDescriptor>> {
        let mut table: *mut MIB_IF_TABLE2 = null_mut();
        let rc = unsafe { GetIfTable2(&mut table) };
        ensure!(rc == 0 && !table.is_null(), "GetIfTable2 failed: {rc}");
        let rows = unsafe { std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize) };
        let now = Instant::now();
        let mut out = Vec::new();
        let found: Vec<&MIB_IF_ROW2> = rows
            .iter()
            .filter(|r| {
                let flags = r.InterfaceAndOperStatusFlags._bitfield;
                flags & FLAG_HARDWARE != 0
                    && flags & FLAG_FILTER == 0
                    && r.OperStatus == IfOperStatusUp
                    && r.Type != IF_TYPE_SOFTWARE_LOOPBACK
            })
            .collect();
        let keys = found
            .iter()
            .map(|r| {
                let mac = &r.PermanentPhysicalAddress[..(r.PhysicalAddressLength as usize).min(r.PermanentPhysicalAddress.len())];
                DeviceKey {
                    id: format!("{:032x}", adapter_guid(r)),
                    model: model_key(&from_wide(&r.Description), mac),
                }
            })
            .collect();
        let numbers = SLOTS.lock().unwrap_or_else(PoisonError::into_inner).assign(keys);
        for (r, i) in found.into_iter().zip(numbers) {
            let dev = from_wide(&r.Description);
            let max = |bps: u64| if bps > 0 { bps as f64 / 8.0 / 1024.0 } else { 125_000.0 };
            out.push(desc(format!("net.{i}.rx_kbps"), &dev, "Download", Cat, U::Kbps, 0.0, max(r.ReceiveLinkSpeed)));
            out.push(desc(format!("net.{i}.tx_kbps"), &dev, "Upload", Cat, U::Kbps, 0.0, max(r.TransmitLinkSpeed)));
            out.push(desc(format!("net.{i}.rx_gb"), &dev, "Session Downloaded", Cat, U::Gigabyte, 0.0, 1000.0));
            out.push(desc(format!("net.{i}.tx_gb"), &dev, "Session Uploaded", Cat, U::Gigabyte, 0.0, 1000.0));
            let adapter = adapter_guid(r);
            session_gb(i, adapter, r);
            if let Some(port) = port::network(adapter) {
                self.ports.push(DeviceInfo { id: format!("net.{i}"), port });
            }
            self.ifaces.push(Iface { index: i, adapter, luid: r.InterfaceLuid, last: (now, r.InOctets, r.OutOctets) });
        }
        unsafe { FreeMibTable(table.cast()) };
        Ok(out)
    }

    fn devices(&self) -> Vec<DeviceInfo> {
        self.ports.clone()
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let mut out = Readings::new();
        for ifc in &mut self.ifaces {
            let i = ifc.index;
            let (rx_id, tx_id) = (format!("net.{i}.rx_kbps"), format!("net.{i}.tx_kbps"));
            let (rx_gb_id, tx_gb_id) = (format!("net.{i}.rx_gb"), format!("net.{i}.tx_gb"));
            let (want_rx, want_tx) = (requested.contains(&rx_id), requested.contains(&tx_id));
            let (want_rx_gb, want_tx_gb) = (requested.contains(&rx_gb_id), requested.contains(&tx_gb_id));
            if !want_rx && !want_tx && !want_rx_gb && !want_tx_gb {
                continue;
            }
            let mut row: MIB_IF_ROW2 = unsafe { std::mem::zeroed() };
            row.InterfaceLuid = ifc.luid;
            if unsafe { GetIfEntry2(&mut row) } != 0 {
                continue;
            }
            let (rx_gb, tx_gb) = session_gb(i, ifc.adapter, &row);
            if want_rx_gb {
                out.insert(rx_gb_id, rx_gb);
            }
            if want_tx_gb {
                out.insert(tx_gb_id, tx_gb);
            }
            let now = Instant::now();
            let (t, rx0, tx0) = ifc.last;
            let dt = now.duration_since(t).as_secs_f64();
            ifc.last = (now, row.InOctets, row.OutOctets);
            if dt <= 0.0 {
                continue;
            }
            if want_rx {
                out.insert(rx_id, row.InOctets.saturating_sub(rx0) as f64 / 1024.0 / dt);
            }
            if want_tx {
                out.insert(tx_id, row.OutOctets.saturating_sub(tx0) as f64 / 1024.0 / dt);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_key_ignores_made_up_macs() {
        assert_ne!(model_key("NIC", &[0x00, 1, 2, 3, 4, 5]), model_key("NIC", &[0x00, 1, 2, 3, 4, 6]));
        assert_eq!(model_key("VPN", &[0x02, 1, 2, 3, 4, 5]), model_key("VPN", &[0x02, 9, 9, 9, 9, 9]));
        assert_eq!(model_key("VPN", &[]), model_key("VPN", &[0; 6]));
    }

    #[test]
    fn session_totals_survive_refreshes_and_counter_resets() {
        let gib = GIB as u64;
        let mut s = HashMap::new();
        assert_eq!(advance(&mut s, 0, 7, 5 * gib, gib), (0.0, 0.0));
        assert_eq!(advance(&mut s, 0, 7, 7 * gib, 2 * gib), (2.0, 1.0));
        // Counter reset (below the start): the total stays and goes on counting.
        assert_eq!(advance(&mut s, 0, 7, 0, 2 * gib), (2.0, 1.0));
        assert_eq!(advance(&mut s, 0, 7, gib, 3 * gib), (3.0, 2.0));
        // Re-created adapter: fresh counters, even if already past the old ones.
        assert_eq!(advance(&mut s, 0, 8, 2 * gib, 4 * gib), (5.0, 6.0));
        // Another adapter has its own totals.
        assert_eq!(advance(&mut s, 1, 9, 9 * gib, 9 * gib), (0.0, 0.0));
    }
}
