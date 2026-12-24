//! Probe report for diagnostics: what the providers found and why the rest is not read. Providers record values
//! they already read while probing: nothing here touches the hardware beyond CPUID and the SMBIOS registry copy.
//! No serial numbers, user or machine names, or paths.
use std::sync::{Mutex, MutexGuard};

const MAX_LINES: usize = 64;
const MAX_CHARS: usize = 200;

#[derive(Clone, Copy)]
pub enum Section {
    CpuModule,
    SuperIo,
    Smbus,
    Gpu,
}

type Sections = [Vec<String>; 4];

#[cfg(not(test))]
static SECTIONS: Mutex<Sections> = Mutex::new([Vec::new(), Vec::new(), Vec::new(), Vec::new()]);

/// Per thread in tests, so parallel simulated probes don't share a report.
#[cfg(test)]
fn sections() -> MutexGuard<'static, Sections> {
    thread_local!(static SECTIONS: &'static Mutex<Sections> = Box::leak(Box::default()));
    SECTIONS.with(|s| *s).lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(not(test))]
fn sections() -> MutexGuard<'static, Sections> {
    SECTIONS.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn clear() {
    sections().iter_mut().for_each(Vec::clear);
}

pub fn reset(s: Section) {
    sections()[s as usize].clear();
}

pub fn add(s: Section, line: String) {
    let section = &mut sections()[s as usize];
    if section.len() < MAX_LINES {
        section.push(line);
    }
}

/// Reason of a failed provider probe; only the PawnIO providers have a section for it.
pub fn probe_failed(provider: &str, error: &anyhow::Error) {
    let found = match provider {
        super::pawnio::NAME => Some((Section::CpuModule, "CPU sensors (PawnIO)")),
        super::superio::NAME => Some((Section::SuperIo, "Super I/O")),
        super::dimm::NAME => Some((Section::Smbus, "DIMM temperatures")),
        _ => None,
    };
    if let Some((s, what)) = found {
        add(s, format!("{what}: not read: {error}"));
    }
}

/// Load result of one PawnIO module.
pub fn module(s: Section, name: &str, error: Option<&anyhow::Error>) {
    add(s, error.map_or_else(|| format!("PawnIO module {name}: loaded"), |e| format!("PawnIO module {name}: not loaded: {e}")));
}

/// One Super I/O slot: the chip found, or the raw ids that matched nothing. `nuvoton` / `ite` are registers
/// 0x20:0x21 read after each family's entry sequence (Nuvoton: chip id and revision).
pub fn sio_slot(slot: u64, found: Option<(&str, bool)>, nuvoton: Option<u16>, ite: Option<u16>, known: bool) -> String {
    let port = if slot == 0 { 0x2E } else { 0x4E };
    let prefix = format!("Super I/O slot {slot} (port {port:#04X}):");
    let split = |id: u16| format!("id 0x{:02X} rev 0x{:02X}", id >> 8, id & 0xFF);
    if let Some((name, is_ite)) = found {
        let id = if is_ite { ite.map(|i| format!("id 0x{i:04X}")) } else { nuvoton.map(split) };
        return format!("{prefix} {name}, {}", id.unwrap_or_else(|| "id not read".into()));
    }
    let answered = |id: Option<u16>| id.filter(|&i| i != 0 && i != 0xFFFF);
    let ids: Vec<String> = [
        answered(nuvoton).map(|i| format!("{} (Nuvoton entry)", split(i))),
        answered(ite).map(|i| format!("id 0x{i:04X} (ITE entry)")),
    ]
    .into_iter()
    .flatten()
    .collect();
    if ids.is_empty() {
        let why = if nuvoton.is_none() && ite.is_none() { "not read: port access failed" } else { "no chip answered" };
        return format!("{prefix} {why}");
    }
    let why = if known { "recognised chip, not read: monitoring block disabled or no valid base address" } else { "unknown chip, not read" };
    format!("{prefix} {why}, {}", ids.join(", "))
}

/// Header lines plus every section, bounded in line count and length.
fn compose(cpu: String, board: String, sections: &Sections, pawnio_enabled: bool) -> Vec<String> {
    const PAWNIO: [(Section, &str); 3] =
        [(Section::CpuModule, "CPU sensors (PawnIO)"), (Section::SuperIo, "Super I/O"), (Section::Smbus, "DIMM temperatures")];
    let mut out = vec![cpu, board];
    if pawnio_enabled {
        for (s, what) in PAWNIO {
            match &sections[s as usize] {
                l if l.is_empty() => out.push(format!("{what}: not read: probe did not complete")),
                l => out.extend_from_slice(l),
            }
        }
    } else {
        out.push("PawnIO: disabled in settings; CPU temperatures and power, Super I/O and DIMM temperatures not read".into());
    }
    match &sections[Section::Gpu as usize] {
        l if l.is_empty() => out.push("GPU: not read: no adapter with performance data".into()),
        l => out.extend_from_slice(l),
    }
    out.truncate(MAX_LINES);
    out.iter().map(|l| l.chars().filter(|c| !c.is_control()).take(MAX_CHARS).collect()).collect()
}

/// The report of the last probe.
pub fn lines(pawnio_enabled: bool) -> Vec<String> {
    const KEY: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
    let (vendor, family, model, stepping) = super::pawnio::cpu_signature();
    let cpu = format!("CPU: {vendor}, family 0x{family:02X} model 0x{model:02X} stepping 0x{stepping:X}");
    let smbios = |value| super::reg_sz(KEY, value).unwrap_or_else(|| "unknown".into());
    let board = format!("Board: {} | {}", smbios("BaseBoardManufacturer"), smbios("BaseBoardProduct"));
    compose(cpu, board, &sections(), pawnio_enabled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_chip_line_shows_raw_id_and_port() {
        assert_eq!(
            sio_slot(1, None, Some(0xD9A1), Some(0xFFFF), false),
            "Super I/O slot 1 (port 0x4E): unknown chip, not read, id 0xD9 rev 0xA1 (Nuvoton entry)"
        );
        assert_eq!(
            sio_slot(0, None, Some(0xFFFF), Some(0x8899), false),
            "Super I/O slot 0 (port 0x2E): unknown chip, not read, id 0x8899 (ITE entry)"
        );
    }

    #[test]
    fn known_empty_and_failed_slots() {
        assert_eq!(sio_slot(0, Some(("NCT6687D", false)), Some(0xD592), None, true), "Super I/O slot 0 (port 0x2E): NCT6687D, id 0xD5 rev 0x92");
        assert_eq!(sio_slot(0, Some(("IT8688E", true)), Some(0xFFFF), Some(0x8688), true), "Super I/O slot 0 (port 0x2E): IT8688E, id 0x8688");
        assert!(sio_slot(0, None, Some(0xD806), Some(0xFFFF), true).contains("recognised chip, not read"));
        assert!(sio_slot(1, None, Some(0xFFFF), Some(0), false).ends_with("no chip answered"));
        assert!(sio_slot(1, None, None, None, false).ends_with("port access failed"));
    }

    #[test]
    fn report_formatting_fills_gaps_and_is_bounded() {
        let mut s: Sections = Default::default();
        s[Section::SuperIo as usize] = vec!["PawnIO module LpcIO: loaded".into()];
        let out = compose("CPU: x".into(), "Board: y".into(), &s, true);
        assert_eq!(
            out,
            [
                "CPU: x",
                "Board: y",
                "CPU sensors (PawnIO): not read: probe did not complete",
                "PawnIO module LpcIO: loaded",
                "DIMM temperatures: not read: probe did not complete",
                "GPU: not read: no adapter with performance data",
            ]
        );
        let off = compose("CPU: x".into(), "Board: y".into(), &s, false);
        assert!(off[2].starts_with("PawnIO: disabled") && off.len() == 4);

        s[Section::Gpu as usize] = vec![format!("a\nb{}", "é".repeat(500)); 100];
        let out = compose("CPU: x".into(), "Board: y".into(), &s, true);
        assert_eq!(out.len(), MAX_LINES);
        assert!(out.iter().all(|l| l.chars().count() <= MAX_CHARS && !l.contains('\n')));
    }
}
