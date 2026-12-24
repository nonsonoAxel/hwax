//! Whole providers against simulated machines.
use super::lpc::{Chip, SimLpc};
use super::msr::SimMsr;
use super::smbus::{hub, tsod, Dev, SimSmbus};
use super::{assert_safe, clock, Model, Shared, Write};
use crate::provider::HardwareProvider;
use crate::providers::dimm::{Controller, Dimm, Smbus};
use crate::providers::pawnio::{CpuEnv, Module, PawnCpu, Vendor};
use crate::providers::report;
use crate::providers::superio::{BoardId, IsaLock, SuperIo};
use anyhow::Result;
use hwax_protocol::{SensorDescriptor, SensorId, SensorUnit as U};
use std::collections::HashMap;

type Found = Vec<SensorDescriptor>;

const ASUS: &str = "ASUSTeK COMPUTER INC.";
const ASROCK: &str = "ASRock";
const GIGABYTE: &str = "Gigabyte Technology Co., Ltd.";
const MSI: &str = "Micro-Star International Co., Ltd.";

pub(super) fn probe_sio(machine: SimLpc, vendor: &str, board: &str) -> (SuperIo, Shared<SimLpc>, Result<Found>) {
    probe_board(machine, &BoardId::new(vendor, board))
}

pub(super) fn probe_board(machine: SimLpc, board: &BoardId) -> (SuperIo, Shared<SimLpc>, Result<Found>) {
    let sim = Shared::new(machine);
    let mut sio = SuperIo::default();
    let found = sio.probe_with(Module::sim(sim.clone()), IsaLock::sim(), board);
    (sio, sim, found)
}

pub(super) fn read_all(p: &mut dyn HardwareProvider, found: &Found) -> HashMap<SensorId, f64> {
    let ids: Vec<SensorId> = found.iter().map(|d| d.id.clone()).collect();
    p.poll(&ids)
}

fn names(found: &Found) -> Vec<&str> {
    found.iter().map(|d| d.name.as_str()).collect()
}

/// Value of the sensor called `name`; panics when the sensor or its reading is missing.
#[track_caller]
fn value(found: &Found, readings: &HashMap<SensorId, f64>, name: &str) -> f64 {
    let d = found.iter().find(|d| d.name == name).unwrap_or_else(|| panic!("no sensor {name:?} in {:?}", names(found)));
    *readings.get(&d.id).unwrap_or_else(|| panic!("{name:?} not read"))
}

#[track_caller]
fn near(got: f64, want: f64, tolerance: f64) {
    assert!((got - want).abs() <= tolerance, "read {got}, expected {want}");
}

#[track_caller]
fn safe(sim: &Shared<SimLpc>) {
    let s = sim.0.borrow();
    assert_safe(&s.log);
    s.assert_idle();
}

fn report_text() -> String {
    report::lines(true).join("\n")
}

/// ITE tach registers (low, high) for a fan turning at `rpm`.
fn ite_fan(lo: u16, hi: u16, rpm: f64) -> [(u16, u8); 2] {
    let n = (1.35e6 / (2.0 * rpm)).round() as u16;
    [(lo, n as u8), (hi, (n >> 8) as u8)]
}

/// NCT679x 13-bit counter of fan `i`.
fn nct_fan(i: u16, rpm: f64) -> [(u16, u8); 2] {
    let n = (1.35e6 / rpm).round() as u16;
    // The seventh counter is not contiguous.
    let reg = if i == 6 { 0x4CC } else { 0x4B0 + 2 * i };
    [(reg, (n >> 5) as u8), (reg + 1, (n & 0x1F) as u8)]
}

// ---------------------------------------------------------------- Super I/O

fn msi_6687() -> Chip {
    Chip::new(0xD592, 0x0A20).with(&[
        (0x100, 48), (0x101, 0x80), // CPU 48.5
        (0x102, 36), (0x104, 41),
        (0x120, 62), (0x121, 0x80), // +12V: (62 * 16 + 8) mV * 12 = 12.0
        (0x128, 78), (0x129, 0x20), // Vcore 1.250
        (0x140, 0x04), (0x141, 0x07), // CPU fan 1031
        (0x142, 0x0A), (0x143, 0x00), // pump 2560
    ])
}

#[test]
fn msi_nct6687d_am5() {
    let (mut sio, sim, found) = probe_sio(SimLpc::new(Some(msi_6687()), None), MSI, "MAG X670E TOMAHAWK WIFI (MS-7E12)");
    let found = found.unwrap();
    let r = read_all(&mut sio, &found);
    assert_eq!(value(&found, &r, "CPU Temperature"), 48.5);
    assert_eq!(value(&found, &r, "System Temperature"), 36.0);
    near(value(&found, &r, "+12V"), 12.0, 0.01);
    near(value(&found, &r, "Vcore"), 1.25, 0.001);
    assert_eq!(value(&found, &r, "CPU Fan"), 1031.0);
    assert_eq!(value(&found, &r, "Pump Fan"), 2560.0);
    assert!(!names(&found).contains(&"System Fan 1"), "stopped / empty header");
    assert!(report_text().contains("Super I/O slot 1 (port 0x4E): no chip answered"), "{}", report_text());
    safe(&sim);

    // Another tool holds the EC for a while: wait for it. One that never lets go: no readings, nothing written.
    sim.0.borrow_mut().chip(0).ec_busy = 3;
    assert_eq!(value(&found, &read_all(&mut sio, &found), "CPU Temperature"), 48.5);
    sim.0.borrow_mut().chip(0).ec_busy = u32::MAX;
    let writes = sim.0.borrow().log.len();
    assert!(read_all(&mut sio, &found).is_empty());
    assert!(!sim.0.borrow().log[writes..].iter().any(|w| matches!(w, Write::Select(..))), "wrote into a busy EC");
    sim.0.borrow_mut().chip(0).ec_busy = 0;
    safe(&sim);
}

fn asus_6798() -> Chip {
    let mut c = Chip::nuvoton(0xD42B, 0x0290)
        .with(&[
            (0x100, 16), (0x073, 52), (0x074, 0x80), // channel 0x073 monitors PECI_0: "CPU Core" 52.5
            (0x05D, 0x01),
            (0x480, 80),  // Vcore * 2 = 1.28
            (0x484, 125), // +12V * 12 = 12.0
            (0x488, 188), // VBAT * 2 = 3.008
        ])
        .with(&nct_fan(1, 900.0))
        .with(&nct_fan(6, 2700.0));
    c.option = 0x10; // HWM I/O space locked, as ASUS firmware leaves it
    c
}

#[test]
fn asus_nct6798d_with_io_space_lock() {
    let (mut sio, sim, found) = probe_sio(SimLpc::new(Some(asus_6798()), None), ASUS, "ROG STRIX B550-F GAMING (WI-FI)");
    let found = found.unwrap();
    assert!(sim.0.borrow().log.contains(&Write::Unlock));
    let check = |r: &HashMap<SensorId, f64>| {
        assert_eq!(value(&found, r, "CPU Core Temperature"), 52.5);
        near(value(&found, r, "Vcore"), 1.28, 0.001);
        near(value(&found, r, "+12V"), 12.0, 0.001);
        near(value(&found, r, "CMOS Battery"), 3.008, 0.001);
        near(value(&found, r, "Fan 2"), 900.0, 1.0);
        near(value(&found, r, "Fan 7"), 2700.0, 1.0);
    };
    check(&read_all(&mut sio, &found));
    // The BIOS (or another tool) locks the window again: the next poll notices and reopens it.
    sim.0.borrow_mut().chip(0).option |= 0x10;
    sim.0.borrow_mut().log.clear();
    check(&read_all(&mut sio, &found));
    assert!(sim.0.borrow().log.contains(&Write::Unlock));
    safe(&sim);
}

fn asus_8665() -> Chip {
    Chip::new(0x8665, 0x0290)
        .with(&[
            (0x58, 0x90), (0x06, 0x60), // bank bits left set by the BIOS / a resume
            (0x0C, 0x30), (0x0B, 0x08), // fans 4, 5 and 6 enabled
            (0x29, 44), (0x2A, 31),
            (0x20, 110), // Vcore 1.199
            (0x22, 183), // +12V * 6 = 11.97
        ])
        .with(&ite_fan(0x0D, 0x18, 1000.0))
        .with(&ite_fan(0x93, 0x94, 1500.0))
}

#[test]
fn asus_it8665e_with_banked_registers() {
    let (mut sio, sim, found) = probe_sio(SimLpc::new(Some(asus_8665()), None), ASUS, "PRIME X370-PRO");
    let found = found.unwrap();
    let check = |r: &HashMap<SensorId, f64>| {
        assert_eq!(value(&found, r, "CPU Temperature"), 44.0);
        assert_eq!(value(&found, r, "Motherboard Temperature"), 31.0);
        near(value(&found, r, "Vcore"), 1.199, 0.001);
        near(value(&found, r, "+12V"), 11.97, 0.01);
        near(value(&found, r, "CPU Fan"), 1000.0, 2.0);
        near(value(&found, r, "Water Pump"), 1500.0, 3.0);
    };
    check(&read_all(&mut sio, &found));
    assert_eq!(sim.0.borrow_mut().chip(0).reg(0x06), 0x00);
    sim.0.borrow_mut().chip(0).regs.insert(0x06, 0x40);
    check(&read_all(&mut sio, &found));
    safe(&sim);
}

#[test]
fn asrock_nct6796d_generic_names() {
    let chip = Chip::nuvoton(0xD423, 0x0290)
        .with(&[(0x100, 16), (0x073, 40), (0x200, 2), (0x075, 33), (0x300, 1), (0x077, 29), (0x480, 140), (0x483, 206)])
        .with(&nct_fan(0, 1200.0));
    let (mut sio, sim, found) = probe_sio(SimLpc::new(Some(chip), None), ASROCK, "B450M Pro4");
    let found = found.unwrap();
    let r = read_all(&mut sio, &found);
    assert_eq!(value(&found, &r, "CPU Core Temperature"), 40.0);
    assert_eq!(value(&found, &r, "CPU (CPUTIN) Temperature"), 33.0);
    assert_eq!(value(&found, &r, "System (SYSTIN) Temperature"), 29.0);
    near(value(&found, &r, "Vcore"), 1.12, 0.001);
    near(value(&found, &r, "+3.3V"), 3.296, 0.001);
    near(value(&found, &r, "Fan 1"), 1200.0, 1.0);
    assert!(report_text().contains("generic names"));
    safe(&sim);
}

/// IT8688E at 0x2E plus IT8792E at 0x4E.
fn gigabyte_dual() -> SimLpc {
    let main = Chip::new(0x8688, 0x0A40)
        .with(&[(0x58, 0x90), (0x00, 0x10), (0x0C, 0x30), (0x29, 35), (0x2B, 47), (0x22, 167)]) // +12V * 6 = 12.02
        .with(&ite_fan(0x0D, 0x18, 1100.0));
    let second = Chip::new(0x8733, 0x0A60)
        .with(&[(0x58, 0x90), (0x00, 0x10), (0x29, 39), (0x27, 150)]) // +3V Standby: 150 * 0.011 * 2 = 3.3
        .with(&ite_fan(0x0D, 0x18, 1800.0));
    SimLpc::new(Some(main), Some(second))
}

/// On the IT8688E family the AVCC3 register is stuck at 0x80: with a board divider it would show 3 to 13 V.
#[test]
fn ite_unwired_avcc3_is_not_a_voltage() {
    let has_avcc3 = |id: u16, raw: u8| {
        let chip = Chip::new(id, 0x0A40).with(&[(0x58, 0x90), (0x00, 0x10), (0x0C, 0x30), (0x29, 35), (0x2F, raw)]);
        let found = probe_sio(SimLpc::new(Some(chip), None), GIGABYTE, "AX370-Gaming K7").2.unwrap();
        names(&found).iter().any(|n| matches!(*n, "AVCC3" | "Voltage #10"))
    };
    assert!(!has_avcc3(0x8686, 0x80));
    assert!(has_avcc3(0x8686, 0x24), "a register that moves is still read");
}

#[test]
fn gigabyte_dual_ite() {
    let (mut sio, sim, found) = probe_sio(gigabyte_dual(), GIGABYTE, "X570 AORUS MASTER");
    let found = found.unwrap();
    assert!(found.iter().any(|d| d.device == "X570 AORUS MASTER (IT8688E)"));
    assert!(found.iter().any(|d| d.device == "X570 AORUS MASTER (IT8792E)"));
    let check = |sio: &mut SuperIo, found: &Found| {
        let r = read_all(sio, found);
        assert_eq!(value(found, &r, "System #1 Temperature"), 35.0);
        assert_eq!(value(found, &r, "CPU Temperature"), 47.0);
        near(value(found, &r, "+12V"), 12.02, 0.01);
        near(value(found, &r, "CPU Fan"), 1100.0, 2.0);
        assert_eq!(value(found, &r, "PCIe x8 Temperature"), 39.0);
        near(value(found, &r, "+3V Standby"), 3.3, 0.001);
        near(value(found, &r, "System Fan #5 / Pump"), 1800.0, 4.0);
    };
    check(&mut sio, &found);
    // Several polls: every slot switch clears the module's BARs.
    check(&mut sio, &found);
    safe(&sim);
    assert!(sim.0.borrow_mut().chip(1).config, "the second chip is never taken out of configuration mode");

    // F5: the second chip is still in configuration mode and must not be entered again.
    let mut again = SuperIo::default();
    let refound = again.probe_with(Module::sim(sim.clone()), IsaLock::sim(), &BoardId::new(GIGABYTE, "X570 AORUS MASTER")).unwrap();
    assert_eq!(refound.len(), found.len());
    check(&mut again, &refound);
    safe(&sim);
}

#[test]
fn nct6701d_hwm_device() {
    let chip = |active| {
        let mut c = Chip::nuvoton(0xD806, 0x0290).with(&[(0x4F4, 45), (0x4F5, 0), (0x480, 90)]).with(&nct_fan(1, 800.0));
        c.active = active;
        SimLpc::new(Some(c), None)
    };
    let (_, sim, found) = probe_sio(chip(0), ASUS, "ROG STRIX X870E-E GAMING WIFI");
    assert!(found.unwrap_err().to_string().contains("no supported Super I/O chip"));
    assert!(report_text().contains("recognised chip, not read"), "{}", report_text());
    safe(&sim);
    assert_eq!(sim.0.borrow_mut().chip(0).active, 0, "left disabled");

    let (mut sio, sim, found) = probe_sio(chip(1), ASUS, "ROG STRIX X870E-E GAMING WIFI");
    let found = found.unwrap();
    let r = read_all(&mut sio, &found);
    assert_eq!(value(&found, &r, "CPU Temperature"), 45.0);
    near(value(&found, &r, "Vcore"), 0.72, 0.001);
    near(value(&found, &r, "CPU Fan"), 800.0, 1.0);
    safe(&sim);
}

#[test]
fn unknown_and_absent_chips() {
    let (_, sim, found) = probe_sio(SimLpc::new(Some(Chip::new(0xD9A1, 0x0290)), None), ASUS, "Future board");
    assert!(found.is_err());
    assert!(report_text().contains("unknown chip, not read, id 0xD9 rev 0xA1 (Nuvoton entry)"), "{}", report_text());
    safe(&sim);

    let (_, sim, found) = probe_sio(SimLpc::new(None, None), ASUS, "No Super I/O");
    assert!(found.is_err());
    safe(&sim);
    assert!(!sim.0.borrow().log.iter().any(|w| matches!(w, Write::Ldn(_))), "nothing selected on an empty slot");
}

#[test]
fn glitching_base_register_is_not_used() {
    let mut chip = asus_6798();
    chip.base_glitches = 1;
    let (_, sim, found) = probe_sio(SimLpc::new(Some(chip), None), ASUS, "ROG STRIX B550-F GAMING (WI-FI)");
    assert!(found.is_err(), "two different base reads: the chip is skipped");
    safe(&sim);
    assert!(!sim.0.borrow().log.iter().any(|w| matches!(w, Write::Select(..) | Write::Unlock)));
    // Once the BIOS is done the next probe reads it.
    let found = SuperIo::default().probe_with(Module::sim(sim.clone()), IsaLock::sim(), &BoardId::new(ASUS, "x"));
    assert!(!found.unwrap().is_empty());
    safe(&sim);
}

/// The invariant only means something if the simulator really rejects other writes.
#[test]
fn simulator_rejects_unwanted_writes() {
    let sim = Shared::new(SimLpc::new(Some(asus_8665()), Some(msi_6687())));
    let call = |f: &str, i: &[u64]| sim.0.borrow_mut().call(f, i, &mut [0]);
    let forbidden = || sim.0.borrow_mut().log.split_off(0).iter().filter(|w| matches!(w, Write::Forbidden(_))).count();
    assert_eq!(call("ioctl_pio_inb", &[0x2E]), None, "no slot selected");
    call("ioctl_select_slot", &[0]).unwrap();
    assert_eq!(call("ioctl_pio_inb", &[0x295]), None, "no BAR learnt yet");
    assert_eq!(call("ioctl_find_bars", &[]), None, "not in configuration mode");
    for k in [0x87, 0x01, 0x55, 0x55] {
        call("ioctl_pio_outb", &[0x2E, k]).unwrap();
    }
    call("ioctl_find_bars", &[]).unwrap();
    assert_eq!(forbidden(), 1);
    // Fan control enable (configuration register and EC register), a data write, an enable bit, an SMBus-style poke.
    call("ioctl_superio_outb", &[0x30, 1]).unwrap();
    call("ioctl_superio_outb", &[0x28, 0x08]).unwrap();
    for (port, v) in [(0x295, 0x13), (0x296, 0x80), (0x295, 0x06), (0x296, 0x61)] {
        call("ioctl_pio_outb", &[port, v]).unwrap();
    }
    assert_eq!(forbidden(), 4);
    call("ioctl_select_slot", &[1]).unwrap();
    assert_eq!(call("ioctl_pio_inb", &[0x295]), None, "selecting a slot clears the BARs");
    assert_eq!(call("ioctl_pio_outb", &[0xCF8, 0]), None);
    assert_eq!(forbidden(), 2);
}

// ---------------------------------------------------------------- CPU

const CPU_UNIT_AMD: u64 = 0xA_1003; // ESU 16
const CPU_UNIT_INTEL: u64 = 0xA_0E03; // ESU 14

fn amd_j() -> f64 {
    0.5f64.powi(16)
}

fn intel_j() -> f64 {
    0.5f64.powi(14)
}

/// `smt` logical processors per core, numbered core by core.
fn cores(n: u32, smt: u32) -> Vec<Vec<u32>> {
    (0..n).map(|c| (0..smt).map(|t| c * smt + t).collect()).collect()
}

fn env(vendor: Vendor, name: &str, model: u32, cores: Vec<Vec<u32>>) -> CpuEnv {
    let leaf_1a = vec![0; cores.len()];
    CpuEnv { vendor, name: name.into(), model, hybrid: false, cores, leaf_1a }
}

fn amd_env(name: &str, family: u32, model: u32, n: u32) -> CpuEnv {
    env(Vendor::Amd { family, model }, name, model, cores(n, 2))
}

/// THM_TCON_CUR_TMP for `celsius`, optionally in the -49..206 range (bit 19).
fn tctl_reg(celsius: f64, ranged: bool) -> u32 {
    let t = if ranged { celsius + 49.0 } else { celsius };
    ((t * 8.0) as u32) << 21 | if ranged { 0x8_0000 } else { 0 }
}

fn ccd_reg(celsius: f64) -> u32 {
    0x800 | ((celsius + 49.0) * 8.0) as u32
}

/// Every core at `3000 + 100 * core` MHz effective; SMT siblings add up to their mean.
fn amd_cpu(env: &CpuEnv, package_w: Option<f64>) -> SimMsr {
    let mut m = SimMsr::new(true);
    m.set(0xC001_0299, CPU_UNIT_AMD);
    m.set(0xC001_029A, 0);
    m.set(0xC001_029B, 0);
    for (n, cpus) in env.cores.iter().enumerate() {
        for &cpu in cpus {
            m.aperf(cpu, 0xC000_00E8, 3000.0 + 100.0 * n as f64);
            if let Some(w) = package_w {
                m.energy(Some(cpu), 0xC001_029A, w / env.cores.len() as f64, amd_j(), 5);
            }
        }
    }
    if let Some(w) = package_w {
        m.energy(None, 0xC001_029B, w, amd_j(), 1000);
    }
    m
}

fn probe_cpu(machine: SimMsr, env: &CpuEnv) -> (PawnCpu, Shared<SimMsr>, Found) {
    let sim = Shared::new(machine);
    let mut cpu = PawnCpu::default();
    let found = cpu.probe_with(Module::sim(sim.clone()), env).unwrap();
    (cpu, sim, found)
}

/// Two polls one simulated second apart (counters need a previous sample); returns the second.
fn poll_cpu(cpu: &mut PawnCpu, sim: &Shared<SimMsr>, found: &Found) -> HashMap<SensorId, f64> {
    read_all(cpu, found);
    clock::advance(1.0);
    let r = read_all(cpu, found);
    assert_safe(&sim.0.borrow().log);
    r
}

#[test]
fn zen1_tctl_offset_and_stuck_energy_counter() {
    let env = amd_env("AMD Ryzen 7 1700X Eight-Core Processor", 0x17, 0x01, 8);
    let mut m = amd_cpu(&env, None);
    m.smn.insert(0x59800, tctl_reg(65.0, false));
    let (mut cpu, sim, found) = probe_cpu(m, &env);
    let r = poll_cpu(&mut cpu, &sim, &found);
    assert_eq!(value(&found, &r, "CPU Temperature (Tctl/Tdie)"), 45.0);
    assert_eq!(value(&found, &r, "CPU Thermal Throttling"), 0.0);
    near(value(&found, &r, "Core #3 Effective Clock"), 3300.0, 1.0);
    assert!(!found.iter().any(|d| d.unit == U::Watt), "a counter stuck at 0 is not 0 W: {:?}", names(&found));
    assert!(!names(&found).iter().any(|n| n.contains("CCD")));
}

#[test]
fn zen3_dual_ccd() {
    let env = amd_env("AMD Ryzen 9 5900X 12-Core Processor", 0x19, 0x21, 12);
    let mut m = amd_cpu(&env, Some(120.0));
    m.smn.extend([(0x59800, tctl_reg(72.0, true)), (0x59954, ccd_reg(66.0)), (0x59958, ccd_reg(58.5))]);
    let (mut cpu, sim, found) = probe_cpu(m, &env);
    let r = poll_cpu(&mut cpu, &sim, &found);
    assert_eq!(value(&found, &r, "CPU Temperature (Tctl/Tdie)"), 72.0);
    assert_eq!(value(&found, &r, "CPU CCD1 Temperature"), 66.0);
    assert_eq!(value(&found, &r, "CPU CCD2 Temperature"), 58.5);
    near(value(&found, &r, "CPU Package Power"), 120.0, 0.1);
    near(value(&found, &r, "Core #11 Power"), 10.0, 0.1);
    near(value(&found, &r, "Core #11 Effective Clock"), 4100.0, 1.0);
}

#[test]
fn zen5_ccd_base_and_throttling() {
    let env = amd_env("AMD Ryzen 7 9700X 8-Core Processor", 0x1A, 0x44, 8);
    let mut m = amd_cpu(&env, Some(88.0));
    // The Zen 2/3 address must be ignored on this family.
    m.smn.extend([(0x59800, tctl_reg(95.0, true)), (0x59954, ccd_reg(20.0)), (0x59B08, ccd_reg(91.0))]);
    let (mut cpu, sim, found) = probe_cpu(m, &env);
    let r = poll_cpu(&mut cpu, &sim, &found);
    assert_eq!(value(&found, &r, "CPU CCD1 Temperature"), 91.0);
    assert!(!names(&found).contains(&"CPU CCD2 Temperature"));
    assert_eq!(value(&found, &r, "CPU Thermal Throttling"), 1.0);
    near(value(&found, &r, "CPU Package Power"), 88.0, 0.1);
}

/// Package at `tj_max - 40`, core n at `tj_max - 30 - n`; every RAPL domain active.
fn intel_cpu(env: &CpuEnv, tj_max: u64, aperf: bool) -> SimMsr {
    let mut m = SimMsr::new(false);
    m.set(0x1A2, tj_max << 16);
    m.set(0x1B1, 1 << 31 | 40 << 16);
    m.set(0x606, CPU_UNIT_INTEL);
    m.energy(None, 0x611, 65.0, intel_j(), 123);
    m.energy(None, 0x639, 50.0, intel_j(), 123);
    m.energy(None, 0x641, 5.0, intel_j(), 123);
    m.energy(None, 0x619, 4.0, intel_j(), 123);
    for (n, cpus) in env.cores.iter().enumerate() {
        for &cpu in cpus {
            m.set_on(cpu, 0x198, 37 << 8);
            m.set_on(cpu, 0x19C, 1 << 31 | (30 + n as u64) << 16);
            if aperf {
                m.aperf(cpu, 0xE8, 4000.0 + 100.0 * n as f64);
            }
        }
    }
    m
}

#[test]
fn intel_six_cores_without_aperf() {
    let env = env(Vendor::Intel, "Intel(R) Core(TM) i5-8400 CPU @ 2.80GHz", 0x9E, cores(6, 1));
    let (mut cpu, sim, found) = probe_cpu(intel_cpu(&env, 100, false), &env);
    let r = poll_cpu(&mut cpu, &sim, &found);
    assert_eq!(value(&found, &r, "CPU Package Temperature"), 60.0);
    assert_eq!(value(&found, &r, "CPU Power Throttling"), 0.0);
    near(value(&found, &r, "CPU Package Power"), 65.0, 0.1);
    near(value(&found, &r, "CPU Cores Power"), 50.0, 0.1);
    near(value(&found, &r, "CPU Graphics Power"), 5.0, 0.1);
    near(value(&found, &r, "CPU Memory Power"), 4.0, 0.1);
    assert_eq!(value(&found, &r, "Core #5 Clock"), 3700.0);
    assert_eq!(value(&found, &r, "Core #5 Temperature"), 65.0);
}

fn hybrid_env(name: &str, model: u32, p: u32, e: u32, smt: u32) -> CpuEnv {
    let mut topology = cores(p, smt);
    topology.extend((0..e).map(|i| vec![p * smt + i]));
    let mut env = env(Vendor::Intel, name, model, topology);
    env.hybrid = true;
    env.leaf_1a = (0..p + e).map(|n| if n < p { 0x4000_0001 } else { 0x2000_0001 }).collect();
    env
}

#[test]
fn intel_14th_gen_hybrid() {
    let env = hybrid_env("Intel(R) Core(TM) i7-14700K", 0xB7, 2, 4, 2);
    let (mut cpu, sim, found) = probe_cpu(intel_cpu(&env, 100, true), &env);
    let r = poll_cpu(&mut cpu, &sim, &found);
    near(value(&found, &r, "P-Core #0 Effective Clock"), 4000.0, 1.0);
    near(value(&found, &r, "E-Core #5 Effective Clock"), 4500.0, 1.0);
    assert_eq!(value(&found, &r, "P-Core #1 Temperature"), 69.0);
    assert_eq!(value(&found, &r, "E-Core #2 Temperature"), 68.0);
}

#[test]
fn intel_core_ultra() {
    let env = hybrid_env("Intel(R) Core(TM) Ultra 7 265K", 0xC6, 8, 12, 1);
    let mut m = intel_cpu(&env, 105, true);
    // Thermal and power limit flags.
    m.set(0x1B1, 1 << 31 | 1 << 10 | 1);
    // A core without a valid readout gets no temperature sensor.
    m.set_on(19, 0x19C, 20 << 16);
    let (mut cpu, sim, found) = probe_cpu(m, &env);
    let r = poll_cpu(&mut cpu, &sim, &found);
    assert_eq!(value(&found, &r, "CPU Package Temperature"), 105.0);
    assert_eq!(value(&found, &r, "CPU Thermal Throttling"), 1.0);
    assert_eq!(value(&found, &r, "CPU Power Throttling"), 1.0);
    assert_eq!(value(&found, &r, "P-Core #7 Temperature"), 68.0);
    assert!(names(&found).contains(&"E-Core #19 Effective Clock"));
    assert!(!names(&found).contains(&"E-Core #19 Temperature"));
}

#[test]
fn intel_invalid_tj_max() {
    let env = env(Vendor::Intel, "Intel CPU", 0x9E, cores(2, 2));
    for bad in [0, 0xFF] {
        let (mut cpu, sim, found) = probe_cpu(intel_cpu(&env, bad, true), &env);
        let r = poll_cpu(&mut cpu, &sim, &found);
        assert_eq!(value(&found, &r, "CPU Package Temperature"), 60.0, "TjMax {bad} falls back to 100");
    }
}

#[test]
fn rapl_counter_wraps() {
    let env = env(Vendor::Intel, "Intel CPU", 0x9E, cores(2, 1));
    let mut m = intel_cpu(&env, 100, true);
    // Wraps well inside the simulated second (65 W is about a million units).
    m.energy(None, 0x611, 65.0, intel_j(), u32::MAX - 1000);
    let (mut cpu, sim, found) = probe_cpu(m, &env);
    let r = poll_cpu(&mut cpu, &sim, &found);
    near(value(&found, &r, "CPU Package Power"), 65.0, 0.1);
}

#[test]
fn server_dram_uses_the_fixed_energy_unit() {
    let env = env(Vendor::Intel, "Intel(R) Xeon(R) W-2295", 0x55, cores(2, 1));
    let mut m = intel_cpu(&env, 100, true);
    m.energy(None, 0x619, 4.0, 15.3e-6, 123);
    let (mut cpu, sim, found) = probe_cpu(m, &env);
    let r = poll_cpu(&mut cpu, &sim, &found);
    near(value(&found, &r, "CPU Memory Power"), 4.0, 0.1);
}

// ---------------------------------------------------------------- DIMM

fn probe_dimm(machine: SimSmbus, controller: Controller) -> (Dimm, Shared<SimSmbus>, Result<Found>) {
    let sim = Shared::new(machine);
    let mut dimm = Dimm::default();
    let found = dimm.probe_with(Smbus(Module::sim(sim.clone()), controller), IsaLock::sim(), "32 GB");
    (dimm, sim, found)
}

#[test]
fn ddr5_on_piix4_and_port_switch() {
    let machine = SimSmbus::new(true, [(0x51, hub(41.25)), (0x53, hub(38.0))]);
    let (mut dimm, sim, found) = probe_dimm(machine, Controller::Piix4);
    let found = found.unwrap();
    assert_eq!(names(&found), ["DIMM 2 Temperature", "DIMM 4 Temperature"]);
    let r = read_all(&mut dimm, &found);
    assert_eq!(value(&found, &r, "DIMM 2 Temperature"), 41.25);
    assert_eq!(value(&found, &r, "DIMM 4 Temperature"), 38.0);
    // A hub was found: DDR4 addresses are never touched.
    assert!(sim.0.borrow().reads.iter().all(|&(_, a, _)| a >= 0x50));
    // Another tool moves the mux between probe and poll: nothing is read there.
    sim.0.borrow_mut().port = 2;
    let before = sim.0.borrow().reads.len();
    assert!(read_all(&mut dimm, &found).is_empty());
    assert_eq!(sim.0.borrow().reads.len(), before);
    sim.0.borrow_mut().port = 0;
    assert_eq!(read_all(&mut dimm, &found).len(), 2);
    assert_safe(&sim.0.borrow().log);

    // Probing while the mux is elsewhere reads nothing at all.
    let mut machine = SimSmbus::new(true, [(0x51, hub(40.0))]);
    machine.port = 1;
    let (_, sim, found) = probe_dimm(machine, Controller::Piix4);
    assert!(found.is_err());
    assert!(sim.0.borrow().reads.is_empty());
    assert_safe(&sim.0.borrow().log);
}

#[test]
fn ddr5_on_i801() {
    let machine = SimSmbus::new(false, [(0x50, hub(45.5)), (0x52, hub(-2.5))]);
    let (mut dimm, sim, found) = probe_dimm(machine, Controller::I801);
    let found = found.unwrap();
    let r = read_all(&mut dimm, &found);
    assert_eq!(value(&found, &r, "DIMM 1 Temperature"), 45.5);
    assert_eq!(value(&found, &r, "DIMM 3 Temperature"), -2.5);
    assert_safe(&sim.0.borrow().log);
}

#[test]
fn ddr4_jc42_sensors() {
    // DDR4 SPD EEPROMs answer at 0x50 / 0x52 but are not SPD5118 hubs.
    let machine = SimSmbus::new(true, [(0x50, Dev::Byte(0x23)), (0x52, Dev::Byte(0x23)), (0x18, tsod(36.25)), (0x1A, tsod(34.0))]);
    let (mut dimm, sim, found) = probe_dimm(machine, Controller::Piix4);
    let found = found.unwrap();
    assert_eq!(names(&found), ["DIMM 1 Temperature", "DIMM 3 Temperature"]);
    let r = read_all(&mut dimm, &found);
    assert_eq!(value(&found, &r, "DIMM 1 Temperature"), 36.25);
    assert_eq!(value(&found, &r, "DIMM 3 Temperature"), 34.0);
    assert!(report::lines(true).iter().any(|l| l.contains("0x50: answered, not a DDR5 SPD5118 hub")));

    assert_safe(&sim.0.borrow().log);
}

#[test]
fn empty_smbus() {
    let (_, sim, found) = probe_dimm(SimSmbus::new(true, []), Controller::Piix4);
    assert!(found.is_err());
    // One NAK per empty address.
    assert_eq!(sim.0.borrow().reads.len(), 16);
    assert_safe(&sim.0.borrow().log);
}

#[test]
fn failed_bar_discovery_is_retried() {
    let (mut sio, sim, found) = probe_sio(gigabyte_dual(), GIGABYTE, "X570 AORUS MASTER");
    let found = found.unwrap();
    let of = |chip: &str| found.iter().filter(|d| d.device.contains(chip)).map(|d| d.id.clone()).collect::<Vec<_>>();
    let (main, second) = (of("IT8688E"), of("IT8792E"));
    assert!(!sio.poll(&main).is_empty()); // the module now allows the first chip's ports
    sim.0.borrow_mut().chip(1).find_bars_failures = 1;
    assert!(sio.poll(&second).is_empty());
    // Selecting that slot dropped the first chip's ports too.
    assert!(!sio.poll(&main).is_empty());
    sim.0.borrow_mut().chip(1).find_bars_failures = 1;
    assert!(sio.poll(&second).is_empty());
    // Only the second chip stays subscribed: the next poll must learn its ports again.
    assert_eq!(sio.poll(&second).len(), second.len());
    // The denied accesses of the failed poll are expected; nothing may have been written elsewhere.
    sim.0.borrow_mut().log.retain(|w| !matches!(w, Write::Forbidden(m) if m.contains("which the module denies")));
    safe(&sim);
}
