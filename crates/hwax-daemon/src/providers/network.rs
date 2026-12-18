use super::{desc, from_wide, GIB};
use crate::provider::{HardwareProvider, Readings};
use anyhow::{ensure, Result};
use hwax_protocol::{SensorCategory::Network as Cat, SensorDescriptor, SensorId, SensorUnit as U};
use std::ptr::null_mut;
use std::time::Instant;
use windows_sys::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfEntry2, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2};
use windows_sys::Win32::NetworkManagement::Ndis::{IfOperStatusUp, NET_LUID_LH};

const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
const FLAG_HARDWARE: u8 = 0x1;
const FLAG_FILTER: u8 = 0x2;

struct Iface {
    luid: NET_LUID_LH,
    last: (Instant, u64, u64),
    start_rx: u64,
    start_tx: u64,
}

fn session_gb(current: u64, start: u64) -> f64 {
    current.saturating_sub(start) as f64 / GIB
}

#[derive(Default)]
pub struct Network {
    ifaces: Vec<Iface>,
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
        for r in rows {
            let flags = r.InterfaceAndOperStatusFlags._bitfield;
            if flags & FLAG_HARDWARE == 0
                || flags & FLAG_FILTER != 0
                || r.OperStatus != IfOperStatusUp
                || r.Type == IF_TYPE_SOFTWARE_LOOPBACK
            {
                continue;
            }
            let i = self.ifaces.len();
            let dev = from_wide(&r.Description);
            let max = |bps: u64| if bps > 0 { bps as f64 / 8.0 / 1024.0 } else { 125_000.0 };
            out.push(desc(format!("net.{i}.rx_kbps"), &dev, "Download", Cat, U::Kbps, 0.0, max(r.ReceiveLinkSpeed)));
            out.push(desc(format!("net.{i}.tx_kbps"), &dev, "Upload", Cat, U::Kbps, 0.0, max(r.TransmitLinkSpeed)));
            out.push(desc(format!("net.{i}.rx_gb"), &dev, "Session Downloaded", Cat, U::Gigabyte, 0.0, 1000.0));
            out.push(desc(format!("net.{i}.tx_gb"), &dev, "Session Uploaded", Cat, U::Gigabyte, 0.0, 1000.0));
            self.ifaces.push(Iface {
                luid: r.InterfaceLuid,
                last: (now, r.InOctets, r.OutOctets),
                start_rx: r.InOctets,
                start_tx: r.OutOctets,
            });
        }
        unsafe { FreeMibTable(table.cast()) };
        Ok(out)
    }

    fn poll(&mut self, requested: &[SensorId]) -> Readings {
        let mut out = Readings::new();
        for (i, ifc) in self.ifaces.iter_mut().enumerate() {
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
            if want_rx_gb {
                out.insert(rx_gb_id, session_gb(row.InOctets, ifc.start_rx));
            }
            if want_tx_gb {
                out.insert(tx_gb_id, session_gb(row.OutOctets, ifc.start_tx));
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
    fn session_gb_saturates_on_reset() {
        let two_gib = (2.0 * GIB) as u64;
        assert!((session_gb(100 + two_gib, 100) - 2.0).abs() < 1e-9);
        assert_eq!(session_gb(50, 100), 0.0);
        assert_eq!(session_gb(100, 100), 0.0);
    }
}
