//! Real Super I/O dumps in `testdata/superio/*.txt`, replayed through the provider:
//!
//! ```text
//! # source: <url>
//! slot: 0
//! chip: 0xD428
//! base: 0x0290
//! board_vendor: ASUSTeK COMPUTER INC.
//! board: ROG STRIX X670E-E GAMING WIFI
//! cpu: amd                       (or intel; optional)
//! [regs]
//! 0x0000: 00 11 22 -- ...        (16 bytes per line; `--` = unknown)
//! [expect]
//! Temperature CPU = 41.0         (<kind> <LibreHardwareMonitor name> = value; kind: Temperature | Voltage | Fan)
//! ```
//!
//! Every expected temperature and spinning fan must be read, under any name; a voltage only when HWAX has one with
//! that name. Names LibreHardwareMonitor makes up for unlabelled inputs ("Voltage #7") are ignored, except fans.
//! Values that moved between the register dump and the sensor list are commented out in the dumps, with the reason.
use super::lpc::{Chip, Kind, SimLpc};
use super::tests::{probe_board, read_all};
use crate::providers::superio::BoardId;
use hwax_protocol::SensorUnit as U;

#[derive(Debug, PartialEq)]
struct Expect {
    unit: U,
    name: String,
    value: f64,
}

struct Fixture {
    slot: usize,
    chip: u16,
    base: u16,
    vendor: String,
    board: String,
    intel: bool,
    regs: Vec<(u16, u8)>,
    expect: Vec<Expect>,
}

fn hex(s: &str) -> Result<u16, String> {
    u16::from_str_radix(s.trim().trim_start_matches("0x"), 16).map_err(|e| format!("bad hex {s:?}: {e}"))
}

fn parse(text: &str) -> Result<Fixture, String> {
    let mut f = Fixture { slot: 0, chip: 0, base: 0, vendor: String::new(), board: String::new(), intel: false, regs: Vec::new(), expect: Vec::new() };
    let mut section = "";
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        if line.starts_with('[') {
            section = line;
            continue;
        }
        match section {
            "" => {
                let (key, v) = line.split_once(':').ok_or_else(|| format!("bad header line {line:?}"))?;
                let v = v.trim();
                match key.trim() {
                    "slot" => f.slot = v.parse().map_err(|e| format!("slot: {e}"))?,
                    "chip" => f.chip = hex(v)?,
                    "base" => f.base = hex(v)?,
                    "board_vendor" => f.vendor = v.into(),
                    "board" => f.board = v.into(),
                    "cpu" => f.intel = v == "intel",
                    k => return Err(format!("unknown header {k:?}")),
                }
            }
            "[regs]" => {
                let (addr, bytes) = line.split_once(':').ok_or_else(|| format!("bad register line {line:?}"))?;
                let addr = hex(addr)?;
                // Text after the 16 bytes is a comment.
                for (i, b) in bytes.split_whitespace().take(16).enumerate() {
                    if b != "--" {
                        f.regs.push((addr + i as u16, hex(b)? as u8));
                    }
                }
            }
            "[expect]" => {
                let (what, value) = line.rsplit_once('=').ok_or_else(|| format!("bad expectation {line:?}"))?;
                let (kind, name) = what.trim().split_once(' ').ok_or_else(|| format!("bad expectation {line:?}"))?;
                let unit = match kind {
                    "Temperature" => U::Celsius,
                    "Voltage" => U::Volt,
                    "Fan" => U::Rpm,
                    _ => return Err(format!("unknown kind {kind:?}")),
                };
                let value = value.split_whitespace().next().and_then(|v| v.parse().ok()).ok_or_else(|| format!("bad value {line:?}"))?;
                f.expect.push(Expect { unit, name: name.trim().into(), value });
            }
            s => return Err(format!("unknown section {s:?}")),
        }
    }
    if f.slot > 1 || f.chip == 0 || f.base == 0 {
        return Err("slot (0/1), chip and base are required".into());
    }
    Ok(f)
}

fn close(unit: U, got: f64, want: f64) -> bool {
    let tolerance = match unit {
        U::Celsius => 1.5,
        U::Volt => want.abs() * 0.02,
        _ => want.abs() * 0.05,
    };
    (got - want).abs() <= tolerance + 1e-9
}

/// Whether HWAX must show this value even when it uses another name for it.
fn required(e: &Expect) -> bool {
    match e.unit {
        U::Celsius => (1.0..120.0).contains(&e.value) && !e.name.starts_with("Temperature #"),
        U::Rpm => e.value > 0.0,
        _ => false,
    }
}

/// Replays one dump; `Err` lists every expectation HWAX does not reproduce.
fn check(text: &str) -> Result<(), String> {
    let f = parse(text)?;
    let mut chip = Chip::new(f.chip, f.base);
    if chip.kind == Kind::Nuvoton {
        // The vendor id is a property of the chip: dumps of single banks may not carry it.
        chip = Chip::nuvoton(f.chip, f.base);
    }
    let chip = chip.with(&f.regs);
    let mut chips = [None, None];
    chips[f.slot] = Some(chip);
    let [a, b] = chips;
    let board = BoardId::new(&f.vendor, &f.board);
    let board = if f.intel { board.with_intel_cpu() } else { board };
    let (mut sio, sim, found) = probe_board(SimLpc::new(a, b), &board);
    let found = found.map_err(|e| format!("probe failed: {e}"))?;
    let readings = read_all(&mut sio, &found);
    super::assert_safe(&sim.0.borrow().log);
    sim.0.borrow().assert_idle();

    let mut used = vec![false; found.len()];
    let mut missing = Vec::new();
    let mut by_value = Vec::new();
    // Names first, so a value match can't take the reading that belongs to a named expectation.
    for e in &f.expect {
        let named = found.iter().position(|d| {
            d.unit == e.unit && (d.name.eq_ignore_ascii_case(&e.name) || d.name.eq_ignore_ascii_case(&format!("{} Temperature", e.name)))
        });
        match named {
            Some(i) => {
                used[i] = true;
                match readings.get(&found[i].id) {
                    Some(&v) if close(e.unit, v, e.value) => {}
                    None if e.value == 0.0 => {}
                    v => missing.push(format!("{:?} {} = {} but HWAX reads {v:?}", e.unit, e.name, e.value)),
                }
            }
            None if required(e) => by_value.push(e),
            None => {}
        }
    }
    for e in by_value {
        let hit = (0..found.len()).find(|&i| !used[i] && found[i].unit == e.unit && readings.get(&found[i].id).is_some_and(|&v| close(e.unit, v, e.value)));
        match hit {
            Some(i) => used[i] = true,
            None => missing.push(format!("{:?} {} = {}: no reading with that name or value", e.unit, e.name, e.value)),
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    let all: Vec<String> = found.iter().map(|d| format!("  {} = {:?}", d.name, readings.get(&d.id))).collect();
    Err(format!("{}\nHWAX readings:\n{}", missing.join("\n"), all.join("\n")))
}

#[test]
fn superio_dumps() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/superio");
    let Ok(entries) = std::fs::read_dir(&dir) else { return println!("no dumps in {}", dir.display()) };
    let mut failures = Vec::new();
    for path in entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "txt")) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|t| check(&t)) {
            Ok(()) => println!("{name}: ok"),
            Err(e) => failures.push(format!("== {name}\n{e}")),
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

#[test]
fn dump_format() {
    const DUMP: &str = "# source: synthetic
slot: 0
chip: 0xD42B
base: 0x0290
board_vendor: ASUSTeK COMPUTER INC.
board: ROG STRIX B550-F GAMING (WI-FI)
[regs]
0x0070: -- -- -- 34 80 -- -- -- -- -- -- -- -- -- -- --
0x0100: 10 -- -- -- -- -- -- -- -- -- -- -- -- -- -- --
0x0480: 50 -- -- -- 7D -- -- -- -- -- -- -- -- -- -- --
0x04B0: 2E 1C -- -- -- -- -- -- -- -- -- -- -- -- -- --
[expect]
Temperature CPU Core = 52.0
Voltage Vcore = 1.29
Voltage A name HWAX does not use = 12.0
Fan Some Fan = 900
";
    check(DUMP).unwrap();
    let wrong = DUMP.replace("Vcore = 1.29", "Vcore = 1.40");
    assert!(check(&wrong).unwrap_err().contains("Vcore = 1.4 but HWAX reads"));
    let missing = format!("{DUMP}Fan Ghost = 2500\n");
    assert!(check(&missing).unwrap_err().contains("Ghost = 2500: no reading"));
    assert!(parse("chip: nope").is_err());
}
