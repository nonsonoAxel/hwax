//! Per-board Super I/O labels and voltage dividers, transcribed from LibreHardwareMonitor
//! (`Hardware/Motherboard/SuperIOHardware.cs` and `Identification.cs`, MPL-2.0).
//! Indices are LHM's: Nuvoton voltage `i` = register 0x480 + i, temperature `i` = entry `i` of the chip's
//! source table, fan `i` = 13-bit counter `i`; ITE voltage `i` = VIN `i`, temperature `i` = register 0x29 + i.
//! Voltage = raw * (1 + ri / rf). LHM's placeholder voltages ("Voltage #N"), hidden inputs, inputs it flags as
//! wrong, and its bulk "every other temperature" lists are left out.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Vendor {
    Asus,
    Asrock,
    Gigabyte,
    Msi,
    Other,
}

/// SMBIOS BaseBoardManufacturer to vendor, as LHM's `Identification.GetManufacturer`.
pub fn vendor(manufacturer: &str) -> Vendor {
    let m = manufacturer.trim().to_ascii_lowercase();
    if m.starts_with("asustek") || m.starts_with("asus ") {
        Vendor::Asus
    } else if m == "asrock" {
        Vendor::Asrock
    } else if m.starts_with("gigabyte") {
        Vendor::Gigabyte
    } else if m.starts_with("micro-star international") || m == "msi" {
        Vendor::Msi
    } else {
        Vendor::Other
    }
}

/// Which chips of a board a table applies to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Family {
    /// Nuvoton NCT679x / NCT6701D (`index`: position among the detected chips, `None` = any).
    Nuvoton(Option<usize>),
    /// ITE environment controllers other than IT8792E / IT87952E (LHM `GetIteConfigurationsB`).
    IteMain,
    /// Secondary ITE IT8792E / IT87952E (LHM `GetIteConfigurationsC`).
    IteSecond,
}

pub struct Volt {
    pub idx: u8,
    pub name: &'static str,
    pub ri: f64,
    pub rf: f64,
}

impl Volt {
    pub fn mult(&self) -> f64 {
        1.0 + self.ri / self.rf
    }
}

/// Nuvoton temperature entry addressed by source instead of table position (the position differs between
/// NCT679x generations): `SRC + source id`, resolved against the detected chip's table.
const SRC: u8 = 128;

/// Table position of a board-table temperature entry (`None`: source absent on this chip).
pub fn temp_index(i: u8, position_of_source: impl Fn(u8) -> Option<usize>) -> Option<usize> {
    if i >= SRC {
        position_of_source(i - SRC)
    } else {
        Some(usize::from(i))
    }
}

pub struct Labels {
    pub volts: &'static [Volt],
    pub temps: &'static [(u8, &'static str)],
    /// `None`: every fan input of the chip with a generic name.
    pub fans: Option<&'static [(u8, &'static str)]>,
}

pub struct Board {
    pub vendor: Vendor,
    /// SMBIOS BaseBoardProduct, case-insensitive; a trailing `*` matches a prefix.
    pub models: &'static [&'static str],
    pub family: Family,
    pub labels: Labels,
}

const fn v(idx: u8, name: &'static str) -> Volt {
    Volt { idx, name, ri: 0.0, rf: 1.0 }
}

const fn vd(idx: u8, name: &'static str, ri: f64, rf: f64) -> Volt {
    Volt { idx, name, ri, rf }
}

pub fn matches(models: &[&str], product: &str) -> bool {
    let p = product.trim();
    models.iter().any(|m| match m.strip_suffix('*') {
        Some(prefix) => p.len() >= prefix.len() && p.is_char_boundary(prefix.len()) && p[..prefix.len()].eq_ignore_ascii_case(prefix),
        None => p.eq_ignore_ascii_case(m),
    })
}

pub fn find(vendor: Vendor, product: &str, family: Family) -> Option<&'static Labels> {
    BOARDS
        .iter()
        .find(|b| {
            b.vendor == vendor
                && matches(b.models, product)
                && match (b.family, family) {
                    (Family::Nuvoton(want), Family::Nuvoton(Some(i))) => want.is_none_or(|w| w == i),
                    (a, b) => a == b,
                }
        })
        .map(|b| &b.labels)
}

/// LHM's generic Nuvoton voltage set (`GetNuvotonConfigurationD` default).
pub static NUVOTON_GENERIC_VOLTS: &[Volt] = &[
    v(0, "Vcore"),
    vd(2, "AVCC", 34.0, 34.0),
    vd(3, "+3.3V", 34.0, 34.0),
    vd(7, "+3V Standby", 34.0, 34.0),
    vd(8, "CMOS Battery", 34.0, 34.0),
    v(9, "CPU Termination"),
];

// ASUS, NCT6701D / NCT6798D / NCT6799D.
const ASUS_6701_V_A: &[Volt] = &[
    v(0, "Vcore"),
    vd(1, "+5V", 4.02, 1.0),
    vd(2, "AVSB", 34.0, 34.0),
    vd(3, "+3.3V", 34.0, 34.0),
    vd(4, "+12V", 10.98, 1.0),
    vd(7, "+3V Standby", 34.0, 34.0),
    vd(8, "CMOS Battery", 34.0, 34.0),
    vd(10, "CPU VDDIO Memory", 34.0, 34.0),
    vd(11, "VMisc", 34.0, 34.0),
    vd(12, "1.8V Standby", 7.66, 10.0),
];
const ASUS_6701_V_B: &[Volt] = &[
    v(0, "Vcore"),
    vd(1, "+5V", 4.02, 1.0),
    vd(2, "AVSB", 34.0, 34.0),
    vd(3, "+3.3V", 34.0, 34.0),
    vd(4, "+12V", 10.98, 1.0),
    vd(7, "+3V Standby", 34.0, 34.0),
    vd(8, "CMOS Battery", 34.0, 34.0),
    vd(9, "VTT", 34.0, 34.0),
    vd(10, "CPU VDDIO Memory", 34.0, 34.0),
    vd(11, "VMisc", 34.0, 34.0),
    vd(12, "1.8V Standby", 7.66, 10.0),
];
const ASUS_X870_V: &[Volt] = &[
    v(0, "Vcore"),
    vd(1, "+5V", 4.0, 1.0),
    vd(2, "AVSB", 34.0, 34.0),
    vd(3, "+3.3V", 34.0, 34.0),
    vd(4, "+12V", 11.0, 1.0),
    vd(7, "+3V Standby", 34.0, 34.0),
    vd(8, "CMOS Battery", 34.0, 34.0),
    vd(10, "CPU VDDIO Memory", 1.0, 1.0),
];
const ASUS_X670E_V: &[Volt] = &[
    vd(1, "+5V", 4.0, 1.0),
    vd(2, "AVCC", 34.0, 34.0),
    vd(3, "+3.3V", 34.0, 34.0),
    vd(4, "+12V", 11.0, 1.0),
    vd(7, "+3V Standby", 34.0, 34.0),
    vd(8, "CMOS Battery", 34.0, 34.0),
];
const ASUS_FANS_7: &[(u8, &str)] = &[
    (0, "Chassis Fan #1"),
    (1, "CPU Fan"),
    (2, "Chassis Fan #2"),
    (3, "Chassis Fan #3"),
    (4, "Chassis Fan #4"),
    (5, "Chassis Fan #5"),
    (6, "AIO Pump"),
];
const ASUS_FANS_WATER: &[(u8, &str)] = &[
    (0, "Chassis Fan #1"),
    (1, "CPU Fan"),
    (2, "Chassis Fan #2"),
    (3, "Chassis Fan #3"),
    (4, "Chassis Fan #4"),
    (5, "Water Pump"),
    (6, "AIO Pump"),
];

// ASRock, NCT6796D-S.
const ASROCK_DS_T: &[(u8, &str)] = &[
    (0, "CPU Socket"),
    (1, "Motherboard"),
    (2, "Auxiliary #0"),
    (3, "Auxiliary #1"),
    (6, "Auxiliary #4"),
    (8, "CPU Core"),
    (9, "CPU (PECI)"),
    (10, "Virtual"),
];

// Gigabyte, ITE.
const GB_B650_V: &[Volt] = &[
    v(0, "Vcore"),
    vd(1, "+3.3V", 29.4, 45.3),
    vd(2, "+12V", 10.0, 2.0),
    vd(3, "+5V", 15.0, 10.0),
    v(4, "Vcore SoC"),
    v(5, "Vcore Misc"),
    vd(6, "Dual DDR5 5V", 1.5, 1.0),
    vd(7, "+3V Standby", 10.0, 10.0),
    vd(8, "CMOS Battery", 10.0, 10.0),
    vd(9, "AVCC3", 10.0, 10.0),
];
const GB_B650_T: &[(u8, &str)] =
    &[(0, "System"), (1, "PCH"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "VSoC MOS")];
const GB_Z790_V: &[Volt] = &[
    v(0, "Vcore"),
    vd(1, "+3.3V", 6.49, 10.0),
    vd(2, "+12V", 5.0, 1.0),
    vd(3, "+5V", 1.5, 1.0),
    v(4, "iGPU"),
    v(5, "CPU Input Auxiliary"),
    vd(6, "Dual DDR5 5V", 1.5, 1.0),
    vd(7, "+3V Standby", 1.0, 1.0),
    vd(8, "CMOS Battery", 1.0, 1.0),
];
const GB_Z790_T: &[(u8, &str)] =
    &[(0, "System #1"), (1, "Chipset"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "System #2")];
const GB_AM5_V: &[Volt] = &[
    v(0, "Vcore"),
    vd(1, "+3.3V", 6.49, 10.0),
    vd(2, "+12V", 5.0, 1.0),
    vd(3, "+5V", 1.5, 1.0),
    v(4, "Vcore SoC"),
    v(5, "Vcore Misc"),
    v(6, "CPU VDDIO Memory"),
    vd(7, "+3V Standby", 10.0, 10.0),
    vd(8, "CMOS Battery", 10.0, 10.0),
];
const GB_FANS_5: &[(u8, &str)] =
    &[(0, "CPU Fan"), (1, "System Fan #1"), (2, "System Fan #2"), (3, "System Fan #3"), (4, "CPU Optional Fan")];
const GB_SECOND_T: &[(u8, &str)] = &[(0, "PCIe x4"), (1, "External #2"), (2, "System #2")];
const GB_SECOND_F: &[(u8, &str)] = &[(0, "System Fan #5 / Pump"), (1, "System Fan #6 / Pump"), (2, "System Fan #4")];

// 2016-2021 boards: only the models LHM identifies (`Identification.GetModel`), transcribed from its
// `GetNuvotonConfigurationD` / `GetIteConfigurationsB` / `GetIteConfigurationsC` cases. Every other board of the era
// keeps the generic names.
// ASUS NCT6793D (Z170-A, Maximus X Apex / Hero): LHM's Intel 100/300-series layout.
const ASUS_6793_V: &[Volt] = &[
    vd(0, "Vcore", 2.0, 2.0),
    vd(1, "+5V", 4.0, 1.0),
    vd(2, "AVSB", 34.0, 34.0),
    vd(3, "+3.3V", 34.0, 34.0),
    vd(4, "+12V", 11.0, 1.0),
    vd(6, "CPU Graphics", 2.0, 2.0),
    vd(7, "+3V Standby", 34.0, 34.0),
    vd(8, "CMOS Battery", 34.0, 34.0),
    v(9, "CPU Termination"),
    vd(10, "DIMM", 1.0, 1.0),
    v(11, "CPU System Agent"),
    v(12, "PCH Core"),
    v(13, "Phase Locked Loop"),
    v(14, "CPU VCCIO/IMC"),
];
// ASUS NCT6798D AMD boards with LHM's full chip-source list: its first seven entries (the rest are LHM's bulk list).
const ASUS_AMD_BULK_T: &[(u8, &str)] =
    &[(0, "PECI 0"), (1, "CPU"), (2, "Motherboard"), (3, "AUX 0"), (4, "AUX 1"), (5, "AUX 2"), (6, "AUX 3")];
// ROG STRIX X570-I / B550-I GAMING.
const ASUS_ITX_V: &[Volt] = &[
    vd(0, "Vcore", 10.0, 10.0),
    vd(1, "+5V", 4.0, 1.0),
    vd(2, "AVCC", 10.0, 10.0),
    vd(3, "+3.3V", 34.0, 34.0),
    vd(4, "+12V", 11.0, 1.0),
    vd(7, "+3V Standby", 34.0, 34.0),
    vd(8, "CMOS Battery", 34.0, 34.0),
    v(9, "CPU Termination"),
];
const ASUS_ITX_F: &[(u8, &str)] = &[(0, "Chassis Fan"), (1, "CPU Fan"), (4, "AIO Pump")];
// ASUS IT8665E (PRIME X370-PRO, TUF X470-PLUS GAMING, ROG STRIX B450-F GAMING, ROG STRIX X470-I GAMING).
const ASUS_8665_V: &[Volt] = &[
    v(0, "Vcore"),
    v(1, "Southbridge 2.5V"),
    vd(2, "+12V", 5.0, 1.0),
    vd(3, "+5V", 1.5, 1.0),
    vd(7, "+3.3V", 10.0, 10.0),
    vd(8, "CMOS Battery", 10.0, 10.0),
];
// Gigabyte IT8686E AM4 boards (B450 / B550 families).
const GB_AM4_V: &[Volt] = &[
    v(0, "Vcore"),
    vd(1, "+3.3V", 6.5, 10.0),
    vd(2, "+12V", 5.0, 1.0),
    vd(3, "+5V", 1.5, 1.0),
    v(4, "Vcore SoC"),
    v(5, "VDDP"),
    v(6, "DIMM"),
    vd(7, "+3V Standby", 10.0, 10.0),
    vd(8, "CMOS Battery", 10.0, 10.0),
];
const GB_B450_T: &[(u8, &str)] = &[(0, "System"), (1, "Chipset"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "VSoC MOS")];
const GB_B450M_T: &[(u8, &str)] = &[(0, "System"), (1, "Chipset"), (2, "CPU"), (4, "VRM MOS"), (5, "VSoC MOS")];
const GB_FANS_4: &[(u8, &str)] = &[(0, "CPU Fan"), (1, "System Fan #1"), (2, "System Fan #2"), (3, "System Fan #3")];
const GB_FANS_3: &[(u8, &str)] = &[(0, "CPU Fan"), (1, "System Fan #1"), (2, "System Fan #2")];
const GB_FANS_2: &[(u8, &str)] = &[(0, "CPU Fan"), (1, "System Fan")];
const GB_X570_F: &[(u8, &str)] =
    &[(0, "CPU Fan"), (1, "System Fan #1"), (2, "System Fan #2"), (3, "PCH Fan"), (4, "CPU Optional Fan")];
// Gigabyte IT8688E X570 boards; `+3V Standby` / `CMOS Battery` dividers differ per board.
const fn gb_x570_v(sb_ri: f64, sb_rf: f64) -> [Volt; 9] {
    [
        v(0, "Vcore"),
        vd(1, "+3.3V", 29.4, 45.3),
        vd(2, "+12V", 10.0, 2.0),
        vd(3, "+5V", 15.0, 10.0),
        v(4, "Vcore SoC"),
        v(5, "VDDP"),
        v(6, "DIMM A/B"),
        vd(7, "+3V Standby", sb_ri, sb_rf),
        vd(8, "CMOS Battery", sb_ri, sb_rf),
    ]
}
const GB_X570_MASTER_V: [Volt; 9] = gb_x570_v(1.0, 10.0);
const GB_X570_PRO_V: [Volt; 9] = gb_x570_v(10.0, 10.0);
const GB_Z390_T: &[(u8, &str)] = &[(0, "System #1"), (1, "PCH"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "System #2")];

const fn nb(vendor: Vendor, models: &'static [&'static str], labels: Labels) -> Board {
    Board { vendor, models, family: Family::Nuvoton(None), labels }
}

const fn ite(vendor: Vendor, models: &'static [&'static str], family: Family, labels: Labels) -> Board {
    Board { vendor, models, family, labels }
}

pub static BOARDS: &[Board] = &[
    // ---------------------------------------------------------------- ASUS (Nuvoton)
    nb(Vendor::Asus, &["TUF GAMING A620M-PLUS"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.02, 1.0),
            vd(2, "AVSB", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 10.98, 1.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
        ],
        temps: &[
            (22, "CPU"),
            (2, "Motherboard"),
            (1, "Temperature #1"),
            (3, "Temperature #3"),
            (5, "Temperature #5"),
            (6, "Temperature #6"),
            (7, "Temperature #7"),
            (8, "Temperature #8"),
        ],
        fans: Some(&[(0, "Chassis Fan #1"), (1, "CPU Fan"), (2, "Chassis Fan #2"), (3, "Fan 4"), (4, "Fan 5"), (5, "Fan 6"), (6, "Fan 7")]),
    }),
    nb(Vendor::Asus, &["PRIME B650-PLUS"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVSB", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            v(9, "CPU Termination"),
            vd(10, "CPU VDDIO Memory", 1.0, 1.0),
        ],
        temps: &[(22, "CPU"), (2, "Motherboard"), (3, "CPU Package")],
        fans: Some(&[(1, "CPU Fan"), (4, "CPU Optional Fan"), (0, "Chassis Fan #1"), (2, "Chassis Fan #2"), (3, "Chassis Fan #3"), (5, "AIO Pump")]),
    }),
    nb(Vendor::Asus, &["ROG CROSSHAIR X670E GENE", "ROG CROSSHAIR X670E HERO"], Labels {
        volts: ASUS_X670E_V,
        temps: &[
            (0, "CPU Core"),
            (1, "Temperature #1"),
            (2, "Motherboard"),
            (3, "Temperature #3"),
            (4, "Temperature #4"),
            (5, "Temperature #5"),
            (6, "Temperature #6"),
            (8, "Temperature #7"),
            (22, "CPU"),
            (24, "Thermistor Sensor"),
        ],
        fans: None,
    }),
    nb(Vendor::Asus, &["ROG STRIX X670E-A GAMING WIFI", "ROG STRIX X670E-E GAMING WIFI", "ROG STRIX X670E-F GAMING WIFI"], Labels {
        volts: ASUS_X670E_V,
        temps: &[
            (0, "CPU Core"),
            (1, "VRM"),
            (2, "Motherboard"),
            (3, "Temperature #3"),
            (4, "Temperature #4"),
            (5, "Temperature #5"),
            (6, "Temperature #6"),
            (24, "Thermistor Sensor"),
        ],
        fans: None,
    }),
    nb(Vendor::Asus, &["PROART X670E-CREATOR WIFI"], Labels {
        volts: ASUS_X670E_V,
        temps: &[(22, "CPU"), (2, "Motherboard"), (24, "Thermistor Sensor"), (1, "Temperature #1")],
        fans: None,
    }),
    nb(Vendor::Asus, &["ROG STRIX X870E-E GAMING WIFI", "ROG STRIX X870E-E GAMING WIFI7 R2"], Labels {
        volts: ASUS_X870_V,
        temps: &[(2, "Motherboard"), (22, "CPU")],
        fans: Some(ASUS_FANS_7),
    }),
    nb(Vendor::Asus, &["PRIME X870-P"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVSB", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(9, "CPU Termination", 34.0, 34.0),
            vd(10, "CPU VDDIO Memory", 1.0, 1.0),
        ],
        temps: &[(2, "Motherboard"), (7, "VRM"), (22, "CPU")],
        fans: Some(&[
            (0, "Chassis Fan #1"),
            (1, "CPU Fan"),
            (2, "Chassis Fan #2"),
            (3, "Chassis Fan #3"),
            (4, "CPU Optional Fan"),
            (5, "Chassis Fan #4"),
            (6, "AIO Pump"),
        ]),
    }),
    nb(Vendor::Asus, &["ROG STRIX X870-I GAMING WIFI"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.02, 1.0),
            vd(2, "AVSB", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 10.98, 1.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(9, "VTT", 34.0, 34.0),
            vd(10, "CPU VDDIO Memory", 34.0, 34.0),
            vd(11, "VMisc", 34.0, 34.0),
            vd(12, "1.8V Standby", 7.66, 10.0),
        ],
        temps: &[(22, "CPU"), (2, "Motherboard")],
        fans: Some(&[(0, "Chassis Fan"), (1, "CPU Fan"), (5, "Chipset / Disk Fan"), (6, "AIO Pump")]),
    }),
    nb(Vendor::Asus, &["ROG CROSSHAIR X870E APEX"], Labels {
        volts: &[
            vd(0, "Vcore", 15.0, 136.0),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVSB", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            vd(5, "VMisc", 9.0, 82.0),
            vd(6, "CPU SoC", 9.0, 82.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(9, "VTT", 34.0, 34.0),
            vd(10, "Chipset 0 VDD", 1.0, 1.0),
            vd(11, "Chipset 1 VDD", 1.0, 1.0),
            v(12, "Chipset Standby"),
            vd(13, "CPU VDDIO Memory", 9.0, 82.0),
            vd(14, "1.8V PLL", 17.0, 36.0),
        ],
        // 21 (BIOS 1804+) and 22 (older BIOS) are never valid together.
        temps: &[(26, "CPU Package"), (1, "CPU Socket"), (2, "Motherboard"), (28, "DIMM Thermistor"), (21, "CPU"), (22, "CPU")],
        fans: Some(&[(0, "Chassis Fan #1"), (1, "CPU Fan"), (2, "Chassis Fan #2"), (3, "Extra Flow Fan"), (5, "Water Pump"), (6, "AIO Pump")]),
    }),
    nb(Vendor::Asus, &["ROG CROSSHAIR X870E HERO"], Labels {
        volts: ASUS_X870_V,
        temps: &[(0, "CPU Package"), (2, "Motherboard"), (22, "CPU")],
        fans: Some(ASUS_FANS_WATER),
    }),
    nb(Vendor::Asus, &["PROART X870E-CREATOR WIFI"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            v(9, "CPU Termination"),
        ],
        temps: &[(2, "Motherboard"), (22, "CPU")],
        fans: None,
    }),
    nb(Vendor::Asus, &["ROG STRIX B850-A GAMING WIFI", "TUF GAMING B850-BTF WIFI W"], Labels {
        volts: ASUS_6701_V_A,
        temps: &[(2, "Motherboard"), (26, "CPU Package"), (21, "CPU"), (1, "VRM"), (24, "T Sensor")],
        fans: Some(&[
            (0, "CPU Fan"),
            (1, "CPU Optional Fan"),
            (2, "Chassis Fan #1"),
            (3, "Chassis Fan #2"),
            (4, "Chassis Fan #3"),
            (5, "Chassis Fan #4"),
            (6, "AIO Pump"),
        ]),
    }),
    nb(Vendor::Asus, &["TUF GAMING X870-PRO WIFI7 W NEO"], Labels {
        volts: ASUS_6701_V_A,
        temps: &[(2, "Motherboard"), (26, "CPU Package"), (21, "CPU"), (27, "Temperature #14"), (24, "T Sensor")],
        fans: Some(&[
            (0, "Chassis Fan #1"),
            (1, "CPU Fan"),
            (2, "Chassis Fan #2"),
            (3, "Chassis Fan #3"),
            (4, "Chassis Fan #4"),
            (5, "Water Pump+"),
            (6, "AIO Pump"),
        ]),
    }),
    nb(Vendor::Asus, &["ROG STRIX B850-E GAMING WIFI"], Labels {
        volts: ASUS_6701_V_B,
        temps: &[(21, "CPU"), (2, "Motherboard")],
        fans: Some(ASUS_FANS_7),
    }),
    nb(Vendor::Asus, &["ROG STRIX B850-I GAMING WIFI"], Labels {
        volts: ASUS_6701_V_B,
        temps: &[(22, "CPU"), (2, "Motherboard"), (6, "T Sensor")],
        fans: Some(&[(0, "Chassis Fan"), (1, "CPU Fan"), (5, "Extra Flow Fan"), (6, "AIO Pump")]),
    }),
    nb(Vendor::Asus, &["TUF GAMING B850M-PLUS II"], Labels {
        volts: ASUS_6701_V_B,
        temps: &[(22, "CPU"), (2, "Motherboard"), (6, "T Sensor")],
        fans: Some(&[(0, "Chassis Fan #1"), (1, "CPU Fan"), (2, "Chassis Fan #2"), (3, "Chassis Fan #3"), (4, "CPU Optional Fan"), (5, "AIO Pump")]),
    }),
    nb(Vendor::Asus, &["PROART B760-CREATOR D4"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVSB", 34.0, 34.0),
            vd(3, "3VCC", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            v(5, "IVR Atom L2 Cluster #1"),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(9, "CPU Termination", 1.0, 1.0),
            vd(11, "IVR Atom L2 Cluster #0", 1.0, 1.0),
            v(12, "PCH"),
        ],
        temps: &[(0, "CPU Package"), (1, "CPU"), (2, "Motherboard"), (8, "Thermistor Sensor"), (13, "PCH"), (22, "PECI 0 Calibrated")],
        fans: Some(&[
            (0, "Chassis Fan #1"),
            (1, "CPU Fan"),
            (2, "Chassis Fan #2"),
            (3, "Chassis Fan #3"),
            (4, "Chassis Fan #4"),
            (5, "CPU Optional Fan"),
            (6, "AIO Pump"),
        ]),
    }),
    nb(Vendor::Asus, &["ROG MAXIMUS Z790 HERO"], Labels {
        volts: &[],
        temps: &[(0, "CPU Package"), (1, "CPU"), (2, "Motherboard"), (13, "Chipset")],
        fans: None,
    }),
    nb(Vendor::Asus, &["ROG MAXIMUS Z790 DARK HERO"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVSB", 34.0, 34.0),
            vd(3, "3VCC", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            v(5, "IVR Atom L2 Cluster #1"),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(9, "CPU Termination", 1.0, 1.0),
            vd(11, "IVR Atom L2 Cluster #0", 1.0, 1.0),
            v(12, "PCH"),
            vd(13, "CPU System Agent", 1.0, 1.0),
            vd(14, "CPU Input Auxiliary", 1.0, 1.0),
        ],
        temps: &[(0, "CPU Package"), (2, "Motherboard"), (12, "Chipset"), (13, "PCH"), (22, "CPU")],
        fans: Some(ASUS_FANS_WATER),
    }),
    nb(Vendor::Asus, &["ROG STRIX B760-I GAMING WIFI"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVSB", 34.0, 34.0),
            vd(3, "3VCC", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(9, "CPU Termination", 1.0, 1.0),
            vd(10, "IMC VDD", 1.0, 1.0),
        ],
        temps: &[(0, "CPU Package"), (1, "CPU"), (2, "Motherboard"), (3, "VRM"), (8, "Thermistor Sensor"), (13, "PCH"), (22, "CPU Calibrated")],
        fans: Some(&[(0, "Chassis Fan"), (1, "CPU Fan"), (5, "AIO Pump")]),
    }),
    nb(Vendor::Asus, &["ROG STRIX Z790-E GAMING WIFI II"], Labels {
        volts: &[],
        temps: &[(0, "CPU Package"), (2, "Motherboard"), (12, "Chipset"), (13, "PCH"), (22, "CPU")],
        fans: Some(ASUS_FANS_7),
    }),
    nb(Vendor::Asus, &["TUF GAMING B760M-PLUS WIFI D4"], Labels {
        volts: &[
            vd(0, "Vcore", 15.0, 136.0),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVSB", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(9, "VTT", 1.0, 1.0),
            vd(10, "DRAM", 1.0, 1.0),
        ],
        temps: &[(0, "CPU Package"), (1, "Temperature #2"), (2, "Motherboard"), (3, "Temperature #4"), (23, "CPU")],
        fans: Some(&[(0, "Chassis Fan #1"), (1, "CPU Fan"), (2, "CPU Optional Fan"), (3, "Chassis Fan #2"), (4, "Chassis Fan #3"), (5, "AIO Pump")]),
    }),
    // ---------------------------------------------------------------- ASRock (Nuvoton)
    nb(Vendor::Asrock, &["Z790 Pro RS WiFi"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 20.0, 10.0),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 110.0, 10.0),
            vd(5, "CPU Input Auxiliary", 1.0, 1.0),
            v(6, "Integrated Memory Controller"),
            vd(7, "+3.3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(9, "CPU Termination", 1.0, 1.0),
            vd(10, "CPU 1.05V", 1.0, 1.0),
            vd(11, "Chipset 0.82V", 1.0, 1.0),
            v(12, "Chipset 1.0V"),
            vd(13, "CPU System Agent", 1.0, 1.0),
            vd(14, "+5V Standby", 2.35, 1.0),
        ],
        temps: &[(0, "CPU Core"), (2, "Motherboard")],
        fans: Some(&[
            (1, "CPU Fan #1"),
            (2, "CPU Fan #2"),
            (3, "Chassis Fan #1"),
            (4, "Chassis Fan #2"),
            (0, "Chassis Fan #3"),
            (5, "Chassis Fan #4"),
            (6, "Chassis Fan #5"),
        ]),
    }),
    Board {
        vendor: Vendor::Asrock,
        models: &["Z790 Nova WiFi"],
        family: Family::Nuvoton(Some(0)),
        labels: Labels {
            volts: &[
                v(0, "Vcore"),
                vd(1, "+5V", 20.0, 10.0),
                vd(3, "+3.3V", 34.0, 34.0),
                vd(4, "+12V", 110.0, 10.0),
                vd(5, "CPU Input Auxiliary", 1.0, 1.0),
                vd(13, "CPU System Agent", 1.0, 1.0),
                vd(14, "+5V Standby", 235.0, 100.0),
            ],
            temps: &[(0, "CPU Core"), (2, "Motherboard"), (3, "External #1"), (4, "External #2"), (5, "External #3")],
            fans: Some(&[
                (0, "Chassis Fan #3"),
                (1, "CPU Fan #1"),
                (2, "CPU Fan #2"),
                (3, "Chassis Fan #1"),
                (4, "Chassis Fan #2"),
                (5, "Chassis Fan #4"),
                (6, "Chassis Fan #5"),
            ]),
        },
    },
    Board {
        vendor: Vendor::Asrock,
        models: &["Z790 Nova WiFi"],
        family: Family::Nuvoton(Some(1)),
        labels: Labels {
            volts: &[v(0, "1.05V CPU"), v(1, "CPU I/O"), v(4, "0.82V Chipset"), vd(12, "1.05V Chipset", 5.0, 100.0)],
            temps: &[],
            fans: Some(&[(0, "VRM Fan"), (1, "MOS Fan")]),
        },
    },
    nb(Vendor::Asrock, &["B650M-CWX"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+12V", 56.0, 10.0),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+5V", 20.0, 10.0),
            v(5, "+1.05V Always-on"),
            vd(7, "+3.3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(9, "CPU Termination", 1.0, 1.0),
            vd(10, "Vcore SoC", 1.0, 1.0),
            vd(11, "Vcore Misc", 1.0, 1.0),
            vd(13, "+1.8V", 1.0, 1.0),
            v(14, "DIMM"),
        ],
        temps: &[(9, "CPU Core"), (2, "Motherboard")],
        fans: Some(&[(1, "CPU Fan #1"), (0, "CPU Fan #2"), (3, "Chassis Fan #1"), (4, "Chassis Fan #2"), (6, "Chassis Fan #3")]),
    }),
    nb(Vendor::Asrock, &["B850M Steel Legend WiFi"], Labels {
        volts: &[
            vd(0, "Vcore", 10.0, 10.0),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            v(9, "CPU Termination"),
        ],
        temps: &[(0, "CPU Core"), (1, "CPU"), (2, "Motherboard"), (9, "PCH TS10"), (24, "Thermistor Sensor")],
        fans: Some(&[(1, "CPU Fan #1"), (0, "CPU Fan #2 / Pump"), (3, "Chassis Fan #1"), (4, "Chassis Fan #2"), (6, "Chassis Fan #3")]),
    }),
    nb(Vendor::Asrock, &["X870E Taichi Lite"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+12V", 56.0, 10.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+5V", 20.0, 10.0),
            v(5, "+1.05V Always-on"),
            vd(7, "+3.3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(10, "Vcore SoC", 1.0, 1.0),
            vd(11, "Vcore Misc", 1.0, 1.0),
            vd(13, "+1.8V", 1.0, 1.0),
        ],
        temps: &[(2, "Motherboard"), (5, "Thermistor Sensor #1"), (6, "Thermistor Sensor #2"), (8, "Thermistor Sensor #3")],
        fans: Some(&[(1, "CPU Fan #1"), (2, "CPU Fan #2"), (3, "AIO Pump"), (0, "Chassis Fan #1"), (4, "Chassis Fan #2")]),
    }),
    nb(Vendor::Asrock, &["B650M-HDV/M.2*"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+12V", 56.0, 10.0),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+5V", 20.0, 10.0),
            v(5, "+1.05V Standby"),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(9, "CPU Termination", 1.0, 1.0),
            vd(10, "CPU NB/SoC", 1.0, 1.0),
            vd(11, "CPU Misc", 34.0, 34.0),
            vd(13, "+1.8V", 10.0, 10.0),
            v(14, "CPU VDDIO"),
        ],
        temps: ASROCK_DS_T,
        fans: Some(&[
            (0, "Chassis Fan #1"),
            (1, "CPU Fan #1"),
            (2, "CPU Fan #2"),
            (3, "AIO Pump"),
            (4, "Chassis Fan #2"),
            (5, "Fan 6"),
            (6, "Chassis Fan #3"),
        ]),
    }),
    nb(Vendor::Asrock, &["X870E Nova WiFi"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+12V", 56.0, 10.0),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+5V", 20.0, 10.0),
            v(5, "+1.05V Standby"),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(9, "CPU Termination", 1.0, 1.0),
            vd(10, "CPU NB/SoC", 1.0, 1.0),
            vd(13, "+1.8V", 10.0, 10.0),
        ],
        temps: ASROCK_DS_T,
        fans: Some(&[
            (0, "Chassis Fan #1"),
            (1, "CPU Fan #1"),
            (2, "CPU Fan #2"),
            (3, "AIO Pump"),
            (4, "Water Pump"),
            (5, "Chassis Fan #2"),
            (6, "Chassis Fan #3"),
        ]),
    }),
    // ---------------------------------------------------------------- MSI (Nuvoton NCT679x; newer MSI boards use the NCT6687D)
    nb(Vendor::Msi, &["B450-A PRO (MS-7B86)"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            v(9, "CPU Termination"),
            v(10, "CPU System Agent"),
            v(12, "CPU NB/SoC"),
            vd(13, "DIMM", 1.0, 1.0),
        ],
        temps: &[(1, "CPU"), (2, "System"), (3, "VRM MOS"), (5, "PCH"), (8, "SMBus 0")],
        fans: Some(&[(0, "Pump Fan"), (1, "CPU Fan"), (2, "System Fan #1"), (3, "System Fan #2"), (4, "System Fan #3"), (5, "System Fan #4")]),
    }),
    nb(Vendor::Msi, &["MPG X570 GAMING PLUS (MS-7C37)"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            v(9, "CPU Termination"),
            v(12, "CPU NB/SoC"),
            vd(13, "DIMM", 1.0, 1.0),
        ],
        temps: &[(2, "System"), (3, "MOS"), (5, "Chipset"), (9, "CPU")],
        fans: Some(&[
            (0, "Pump Fan"),
            (1, "CPU Fan"),
            (2, "System Fan #1"),
            (3, "System Fan #2"),
            (4, "System Fan #3"),
            (5, "System Fan #4"),
            (6, "Chipset Fan"),
        ]),
    }),
    // ---------------------------------------------------------------- Gigabyte (ITE)
    ite(
        Vendor::Gigabyte,
        &[
            "B650 AORUS ELITE",
            "B650 AORUS ELITE AX",
            "B650 AORUS ELITE V2",
            "B650 AORUS ELITE AX V2",
            "B650 AORUS ELITE AX ICE",
            "B650 GAMING X AX",
            "B650E AORUS ELITE AX ICE",
            "B650M AORUS PRO",
            "B650M AORUS PRO AX",
            "B650M AORUS ELITE",
            "B650M AORUS ELITE AX",
        ],
        Family::IteMain,
        Labels {
            volts: GB_B650_V,
            temps: GB_B650_T,
            fans: Some(&[
                (0, "CPU Fan"),
                (1, "System Fan #1"),
                (2, "System Fan #2"),
                (3, "System Fan #3"),
                (4, "System Fan #4 / Pump"),
                (5, "CPU Optional Fan"),
            ]),
        },
    ),
    ite(Vendor::Gigabyte, &["B650 EAGLE AX"], Family::IteMain, Labels {
        volts: GB_B650_V,
        temps: GB_B650_T,
        fans: Some(&[(0, "CPU Fan"), (1, "System Fan #1"), (2, "System Fan #2"), (3, "System Fan #3"), (4, "CPU Optional Fan")]),
    }),
    // LHM's B650I_AX entry matches the SMBIOS product "A620I AX".
    ite(Vendor::Gigabyte, &["A620I AX"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+3.3V", 29.4, 45.3),
            vd(2, "+12V", 10.0, 2.0),
            vd(3, "+5V", 15.0, 10.0),
            v(4, "Vcore SoC"),
            v(5, "Vcore Misc"),
        ],
        temps: &[(0, "System"), (1, "PCH"), (2, "CPU"), (4, "VRM MOS"), (5, "VSoC MOS")],
        fans: Some(&[(0, "CPU Fan"), (1, "System Fan #1"), (2, "System Fan #2")]),
    }),
    ite(Vendor::Gigabyte, &["Z790 UD", "Z790 UD AC"], Family::IteMain, Labels {
        volts: GB_Z790_V,
        temps: GB_Z790_T,
        fans: Some(&[(0, "CPU Fan"), (1, "System Fan #1"), (2, "System Fan #2"), (3, "System Fan #3 / Pump"), (4, "CPU Optional Fan")]),
    }),
    ite(Vendor::Gigabyte, &["Z790 GAMING X", "Z790 GAMING X AX"], Family::IteMain, Labels {
        volts: GB_Z790_V,
        temps: GB_Z790_T,
        fans: Some(&[
            (0, "CPU Fan"),
            (1, "System Fan #1"),
            (2, "System Fan #2"),
            (3, "System Fan #3"),
            (4, "System Fan #4 / Pump"),
            (5, "CPU Optional Fan"),
        ]),
    }),
    ite(Vendor::Gigabyte, &["Z790 AORUS PRO X WIFI7", "Z690 AORUS PRO", "Z690 AORUS ULTRA", "Z690 AORUS MASTER"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+3.3V", 6.49, 10.0),
            vd(2, "+12V", 5.0, 1.0),
            vd(3, "+5V", 1.5, 1.0),
            v(4, "iGPU VAXG"),
            v(5, "CPU Input Auxiliary"),
            vd(6, "Dual DDR5 5V", 1.5, 1.0),
            vd(7, "+3V Standby", 1.0, 1.0),
            vd(8, "CMOS Battery", 1.0, 1.0),
        ],
        temps: &[(0, "System #1"), (1, "PCH"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "External #1")],
        fans: Some(&[(0, "CPU Fan"), (1, "System Fan #1"), (2, "System Fan #2"), (3, "System Fan #3 / Pump"), (4, "CPU Optional Fan")]),
    }),
    ite(Vendor::Gigabyte, &["X870 AORUS ELITE WIFI7", "X870 AORUS ELITE WIFI7 ICE"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+3.3V", 6.49, 10.0),
            vd(2, "+12V", 5.0, 1.0),
            vd(3, "+5V", 1.5, 1.0),
            v(4, "CPU NB/SoC"),
            v(5, "CPU Misc"),
            v(6, "CPU VDDIO"),
            v(7, "DRAM VDD"),
            v(8, "DRAM VDDQ"),
        ],
        temps: &[(0, "System #1"), (1, "PCH"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "EC")],
        fans: Some(GB_FANS_5),
    }),
    ite(
        Vendor::Gigabyte,
        &["X670E AORUS XTREME", "X870E AORUS PRO", "X870E AORUS PRO ICE", "X870E AORUS XTREME AI TOP"],
        Family::IteMain,
        Labels {
            volts: GB_AM5_V,
            temps: &[(0, "System #1"), (1, "PCH"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "External #1")],
            fans: Some(GB_FANS_5),
        },
    ),
    ite(Vendor::Gigabyte, &["X670 AORUS ELITE AX"], Family::IteMain, Labels {
        volts: GB_AM5_V,
        temps: &[(0, "System #1"), (1, "PCH"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS")],
        fans: Some(GB_FANS_5),
    }),
    // Second chip (IT87952E).
    ite(Vendor::Gigabyte, &["Z790 AORUS PRO X WIFI7", "Z690 AORUS PRO", "Z690 AORUS MASTER"], Family::IteSecond, Labels {
        volts: &[
            v(0, "Vcore"),
            v(1, "DIMM I/O"),
            v(2, "Chipset +0.82V"),
            v(4, "CPU System Agent"),
            v(5, "Chipset +1.8V"),
            vd(7, "+3V Standby", 10.0, 10.0),
            vd(8, "CMOS Battery", 10.0, 10.0),
        ],
        temps: GB_SECOND_T,
        fans: Some(GB_SECOND_F),
    }),
    ite(Vendor::Gigabyte, &["X870E AORUS PRO", "X870E AORUS PRO ICE", "X870E AORUS XTREME AI TOP"], Family::IteSecond, Labels {
        volts: &[
            v(0, "VIN0"),
            v(2, "PM_VCC18"),
            v(3, "VIN3"),
            v(4, "CPU VDD18"),
            v(5, "PM_VDD1V"),
            v(6, "VIN6"),
            vd(7, "+3V Standby", 1.0, 1.0),
            vd(8, "CMOS Battery", 1.0, 1.0),
        ],
        temps: GB_SECOND_T,
        fans: Some(GB_SECOND_F),
    }),
    ite(Vendor::Gigabyte, &["X870 AORUS ELITE WIFI7", "X870 AORUS ELITE WIFI7 ICE"], Family::IteSecond, Labels {
        volts: &[vd(7, "+3V Standby", 10.0, 10.0), vd(8, "CMOS Battery", 10.0, 10.0)],
        temps: GB_SECOND_T,
        fans: Some(GB_SECOND_F),
    }),
    // ---------------------------------------------------------------- 2016-2021 (LHM-identified models only)
    // ASUS, Nuvoton NCT6791D / NCT6793D / NCT6798D.
    nb(Vendor::Asus, &["ROG MAXIMUS X APEX"], Labels {
        volts: ASUS_6793_V,
        temps: &[(0, "CPU (PECI)"), (1, "T2"), (2, "T1"), (3, "CPU"), (4, "PCH"), (5, "Temperature #4"), (6, "Temperature #5")],
        fans: Some(&[(0, "Chassis Fan #1"), (1, "CPU Fan"), (2, "Chassis Fan #2"), (3, "Chassis Fan #3"), (4, "AIO Pump")]),
    }),
    nb(Vendor::Asus, &["Z170-A"], Labels {
        volts: ASUS_6793_V,
        temps: &[(0, "CPU (PECI)"), (1, "CPU"), (2, "Motherboard"), (3, "CPU"), (4, "PCH"), (5, "Temperature #4"), (6, "Temperature #5")],
        fans: Some(&[
            (0, "Chassis Fan 1"),
            (1, "CPU Fan"),
            (2, "Chassis Fan 2"),
            (3, "Chassis Fan 3"),
            (4, "Chassis Fan 4"),
            (5, "CPU Fan Optional"),
        ]),
    }),
    nb(Vendor::Asus, &["ROG MAXIMUS X HERO (WI-FI AC)"], Labels {
        volts: ASUS_6793_V,
        temps: &[(0, "CPU (PECI)"), (1, "T2"), (2, "Motherboard"), (4, "Temperature #3"), (5, "Temperature #4"), (6, "Temperature #5")],
        fans: Some(&[(0, "Chassis Fan 1"), (1, "CPU Fan"), (2, "Chassis Fan 2"), (3, "Chassis Fan 3"), (4, "AIO Pump"), (5, "HAMP")]),
    }),
    nb(Vendor::Asus, &["B150M-C", "B150M-C D3"], Labels {
        volts: &[
            vd(0, "Vcore", 2.0, 2.0),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVSB", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            v(9, "PCH"),
        ],
        temps: &[(0, "CPU (PECI)"), (1, "CPU"), (2, "Motherboard")],
        fans: Some(&[(0, "Chassis Fan #1"), (1, "CPU Fan"), (2, "Chassis Fan #2")]),
    }),
    nb(Vendor::Asus, &["TUF GAMING X570-PLUS (WI-FI)"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVSB", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            v(9, "CPU Termination"),
        ],
        temps: &[(22, "CPU"), (2, "Motherboard"), (10, "Chipset")],
        fans: Some(&[
            (0, "Chassis Fan #1"),
            (1, "CPU Fan"),
            (2, "Chassis Fan #2"),
            (3, "Chassis Fan #3"),
            (4, "Chipset Fan"),
            (5, "AIO Pump"),
            (6, "CPU Optional Fan"),
        ]),
    }),
    nb(Vendor::Asus, &["TUF GAMING B550M-PLUS (WI-FI)"], Labels {
        volts: NUVOTON_GENERIC_VOLTS,
        temps: &[(0, "PECI 0"), (1, "CPU"), (2, "System"), (3, "AUX 0"), (4, "AUX 1"), (5, "AUX 2"), (6, "AUX 3")],
        fans: None,
    }),
    nb(
        Vendor::Asus,
        &["ROG CROSSHAIR VIII HERO", "ROG CROSSHAIR VIII HERO (WI-FI)", "ROG CROSSHAIR VIII DARK HERO", "ROG CROSSHAIR VIII FORMULA"],
        Labels {
            volts: &[
                v(0, "Vcore"),
                vd(2, "AVCC", 34.0, 34.0),
                vd(3, "+3.3V", 34.0, 34.0),
                v(6, "CPU SoC"),
                vd(7, "+3V Standby", 34.0, 34.0),
                vd(8, "CMOS Battery", 34.0, 34.0),
                v(9, "CPU Termination"),
                v(13, "DIMM"),
            ],
            temps: ASUS_AMD_BULK_T,
            fans: Some(&[
                (0, "Chassis Fan 1"),
                (1, "CPU Fan"),
                (2, "Chassis Fan 2"),
                (3, "Chassis Fan 3"),
                (4, "High Amp Fan"),
                (5, "Waterpump"),
                (6, "AIO Pump"),
            ]),
        },
    ),
    nb(Vendor::Asus, &["ROG MAXIMUS XI FORMULA", "ROG MAXIMUS XI HERO", "ROG MAXIMUS XI HERO (WI-FI)"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVSB", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            v(5, "VIN8"),
            v(6, "CPU Graphics"),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(9, "CPU Termination", 1.0, 1.0),
            v(10, "DIMM"),
            vd(11, "CPU VCCIO", 1.0, 1.0),
            v(12, "PCH Core"),
            v(13, "Phase Locked Loop"),
            v(14, "CPU System Agent"),
        ],
        temps: &[(0, "Motherboard"), (1, "CPU"), (2, "Motherboard"), (6, "CPU (Weighted)"), (7, "CPU (PECI)"), (8, "CPU")],
        fans: Some(&[
            (0, "Chassis Fan 1"),
            (1, "CPU Fan"),
            (2, "Chassis Fan 2"),
            (3, "Chassis Fan 3"),
            (4, "High Amp Fan"),
            (5, "Water Pump+"),
            (6, "AIO Pump"),
        ]),
    }),
    nb(Vendor::Asus, &["ROG MAXIMUS XII FORMULA"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVSB", 34.0, 34.0),
            vd(3, "3VCC", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            v(5, "IVR Atom L2 Cluster #1"),
            vd(7, "3VSB", 34.0, 34.0),
            vd(8, "VBat", 34.0, 34.0),
            vd(9, "VTT", 1.0, 1.0),
            vd(11, "IVR Atom L2 Cluster #0", 1.0, 1.0),
            v(12, "PCH"),
        ],
        temps: &[
            (0, "Temperature #1"),
            (1, "CPU"),
            (2, "Motherboard"),
            (4, "Temperature #4"),
            (5, "Temperature #5"),
            (6, "Temperature #6"),
            (7, "Temperature #7"),
            (12, "PCH"),
            (21, "Temperature #9"),
        ],
        fans: Some(&[
            (0, "Chassis Fan 1"),
            (1, "CPU Fan"),
            (2, "Chassis Fan 2"),
            (3, "Chassis Fan 3"),
            (4, "Chassis Fan 4"),
            (5, "Waterpump"),
            (6, "AIO Pump"),
        ]),
    }),
    nb(Vendor::Asus, &["ROG STRIX B550-I GAMING"], Labels {
        volts: ASUS_ITX_V,
        temps: &[
            (1, "CPU"),
            (2, "Motherboard"),
            (11, "PCH Chip CPU Max"),
            (12, "PCH Chip"),
            (13, "PCH CPU"),
            (14, "PCH MCH"),
            (15, "Agent 0 DIMM 0"),
            (17, "Agent 1 DIMM 0"),
            (19, "Device 0"),
            (20, "Device 1"),
            (21, "PECI 0 Calibrated"),
            (22, "PECI 1 Calibrated"),
            (23, "Virtual"),
        ],
        fans: Some(ASUS_ITX_F),
    }),
    nb(Vendor::Asus, &["ROG STRIX X570-I GAMING"], Labels {
        volts: ASUS_ITX_V,
        temps: &[
            (1, "CPU"),
            (2, "Motherboard"),
            (3, "Temperature #3"),
            (4, "Temperature #4"),
            (5, "Temperature #5"),
            (6, "Temperature #6"),
            (7, "Temperature #7"),
            (21, "Temperature #21"),
        ],
        fans: Some(ASUS_ITX_F),
    }),
    nb(Vendor::Asus, &["ROG ZENITH II EXTREME"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 6.0, 1.0),
            vd(11, "DIMM C/D", 10.0, 10.0),
            v(13, "DIMM A/B"),
            v(14, "Phase Locked Loop"),
        ],
        temps: &[
            (1, "CPU"),
            (2, "Motherboard"),
            (3, "Temperature #3"),
            (4, "Temperature #4"),
            (5, "Temperature #5"),
            (6, "Temperature #6"),
            (7, "Temperature #7"),
            (21, "Temperature #21"),
        ],
        fans: Some(&[(0, "Chassis Fan"), (1, "CPU Fan"), (2, "CPU Optional Fan"), (4, "AIO Pump")]),
    }),
    nb(Vendor::Asus, &["ROG STRIX B550-F GAMING (WI-FI)"], Labels {
        volts: &[
            vd(0, "Vcore", 2.0, 2.0),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            v(9, "CPU Termination"),
        ],
        temps: &[(0, "CPU Core")],
        fans: None,
    }),
    // ASUS, ITE IT8665E.
    ite(Vendor::Asus, &["PRIME X370-PRO"], Family::IteMain, Labels {
        volts: ASUS_8665_V,
        temps: &[(0, "CPU"), (1, "Motherboard"), (2, "VRM"), (3, "Temperature #4"), (4, "Temperature #5"), (5, "Temperature #6")],
        fans: Some(&[
            (0, "CPU Fan"),
            (1, "Chassis Fan #1"),
            (2, "Chassis Fan #2"),
            (3, "AIO Pump"),
            (4, "CPU Optional Fan"),
            (5, "Water Pump"),
        ]),
    }),
    ite(Vendor::Asus, &["TUF X470-PLUS GAMING", "ROG STRIX B450-F GAMING"], Family::IteMain, Labels {
        volts: ASUS_8665_V,
        temps: &[(0, "CPU"), (1, "Motherboard"), (2, "PCH"), (3, "Temperature #4"), (4, "Temperature #5"), (5, "Temperature #6")],
        fans: Some(&[(0, "CPU Fan"), (1, "Fan #2"), (2, "Fan #3"), (3, "Fan #4"), (4, "Fan #5"), (5, "Fan #6")]),
    }),
    ite(Vendor::Asus, &["ROG ZENITH EXTREME"], Family::IteMain, Labels {
        volts: &[
            vd(0, "Vcore", 10.0, 10.0),
            vd(1, "DIMM A/B", 10.0, 10.0),
            vd(2, "+12V", 5.0, 1.0),
            vd(3, "+5V", 1.5, 1.0),
            vd(4, "Southbridge 1.05V", 10.0, 10.0),
            vd(5, "DIMM C/D", 10.0, 10.0),
            vd(6, "Phase Locked Loop", 10.0, 10.0),
            vd(7, "+3.3V", 10.0, 10.0),
            vd(8, "CMOS Battery", 10.0, 10.0),
        ],
        temps: &[(0, "CPU"), (1, "Motherboard"), (2, "CPU Socket"), (3, "Temperature #4"), (4, "Temperature #5"), (5, "VRM")],
        fans: Some(&[(0, "CPU Fan"), (1, "Chassis Fan #1"), (2, "Chassis Fan #2"), (3, "High Amp Fan"), (4, "Fan 5"), (5, "Fan 6")]),
    }),
    ite(Vendor::Asus, &["ROG STRIX X470-I GAMING"], Family::IteMain, Labels {
        volts: ASUS_8665_V,
        temps: &[(0, "CPU"), (1, "Motherboard"), (2, "Thermistor Sensor"), (3, "PCIe x16"), (4, "VRM"), (5, "Temperature #6")],
        fans: Some(&[(0, "CPU Fan"), (1, "Chassis Fan #1"), (2, "Chassis Fan #2")]),
    }),
    ite(Vendor::Asus, &["TUF GAMING B450-PLUS II"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            v(1, "Vccp2"),
            vd(2, "+12V", 5.0, 1.0),
            vd(3, "+5V", 1.5, 1.0),
            vd(7, "3VSB", 10.0, 10.0),
            vd(8, "VBat", 10.0, 10.0),
        ],
        temps: &[
            (0, "CPU"),
            (1, "Motherboard"),
            (2, "Temperature #3"),
            (3, "Temperature #4"),
            (4, "Temperature #5"),
            (5, "Temperature #6"),
        ],
        fans: Some(&[(0, "CPU Fan"), (1, "Chassis Fan #1"), (2, "Chassis Fan #2"), (3, "Chassis Fan #3"), (5, "AIO Pump")]),
    }),
    // ASRock, Nuvoton NCT6796D / NCT6796D-R. LHM's A320M / B350 / B450 / X399 boards use the NCT6779D (unsupported).
    nb(Vendor::Asrock, &["B550M Pro4"], Labels {
        volts: &[
            vd(0, "Vcore", 10.0, 10.0),
            vd(1, "+5V", 2.0, 1.0),
            vd(2, "AVCC", 10.0, 10.0),
            vd(3, "+3.3V", 10.0, 10.0),
            vd(4, "+12V", 56.0, 10.0),
            v(5, "SoC"),
            v(6, "DIMM"),
            vd(7, "+3V Standby", 10.0, 10.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            vd(11, "VPPM", 3.0, 1.0),
            vd(14, "+1.8V", 1.0, 1.0),
        ],
        temps: &[(2, "Motherboard"), (8, "CPU")],
        fans: Some(&[(0, "Chassis #3"), (1, "CPU1"), (2, "CPU Pump"), (3, "Chassis #1"), (4, "Chassis #2"), (6, "Chassis #4")]),
    }),
    nb(Vendor::Asrock, &["X570 Taichi"], Labels {
        volts: &[
            vd(0, "Vcore", 10.0, 10.0),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(7, "+3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            v(9, "CPU Termination"),
        ],
        temps: &[(2, "Motherboard"), (8, "CPU"), (9, "Southbridge")],
        fans: Some(&[
            (0, "Chassis #3"),
            (1, "CPU #1"),
            (2, "CPU #2"),
            (3, "Chassis #1"),
            (4, "Chassis #2"),
            (5, "Southbridge Fan"),
            (6, "Chassis #4"),
        ]),
    }),
    nb(Vendor::Asrock, &["X570 Phantom Gaming 4"], Labels {
        volts: &[
            vd(0, "Vcore", 1.0, 1.0),
            vd(1, "+5V", 2.0, 1.0),
            vd(2, "AVCC", 1.0, 1.0),
            vd(3, "+3.3V", 1.0, 1.0),
            vd(4, "+12V", 56.0, 10.0),
            v(5, "CPU SoC"),
            v(6, "DIMM"),
            vd(7, "+3V Standby", 1.0, 1.0),
            vd(8, "CMOS Battery", 1.0, 1.0),
            v(9, "DIMM Termination"),
            vd(11, "VPPM", 3.0, 1.0),
            v(12, "PREM CPU SoC"),
            v(13, "DIMM Write"),
            vd(14, "+1.8V", 1.0, 1.0),
        ],
        temps: &[(8, "CPU"), (9, "Chipset"), (2, "Motherboard")],
        fans: Some(&[
            (0, "Chassis Fan #3"),
            (1, "CPU Fan #1"),
            (2, "CPU Fan #2"),
            (3, "Chassis Fan #1"),
            (4, "Chassis Fan #2"),
            (5, "Chipset Fan"),
        ]),
    }),
    // MSI, Nuvoton NCT6795D / NCT6797D.
    nb(Vendor::Msi, &["B360M PRO-VDH (MS-7B24)"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            v(6, "CPU I/O"),
            vd(7, "+3V Standby", 34.0, 34.0),
            v(9, "CPU Termination"),
            v(10, "CPU System Agent"),
            v(12, "Northbridge/SoC"),
            vd(13, "DIMM", 1.0, 1.0),
        ],
        temps: &[(0, "CPU"), (1, "Auxiliary"), (2, "Motherboard"), (5, "Temperature #1")],
        fans: Some(&[(1, "CPU Fan"), (2, "System Fan #1"), (3, "System Fan #2")]),
    }),
    nb(Vendor::Msi, &["Z270 PC MATE", "Z270 PC MATE (MS-7A72)"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 11.0, 1.0),
            v(6, "CPU I/O"),
            vd(7, "+3V Standby", 34.0, 34.0),
            v(9, "CPU Termination"),
            v(10, "CPU System Agent"),
            v(12, "PCH"),
            vd(13, "DIMM", 1.0, 1.0),
        ],
        temps: &[(0, "CPU"), (1, "Auxiliary"), (2, "Motherboard")],
        fans: Some(&[(0, "Pump Fan"), (1, "CPU Fan"), (2, "System Fan #1"), (3, "System Fan #2"), (4, "System Fan #3"), (5, "System Fan #4")]),
    }),
    // LHM also names temperatures 24 / 25; those sources (32, 33) cannot be reported by the 5-bit source register.
    nb(Vendor::Msi, &["MEG X570 UNIFY", "MEG X570 UNIFY (MS-7C35)", "MEG X570 ACE", "MEG X570 ACE (MS-7C35)"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 12.0, 3.0),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(4, "+12V", 220.0, 20.0),
            vd(7, "+3.3V Standby", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            v(9, "CPU 1.8V"),
            v(10, "CPU VDDP"),
            v(12, "CPU NB/SoC"),
            vd(13, "DIMM", 1.0, 1.0),
            vd(14, "+5V Standby", 768.0, 330.0),
        ],
        temps: &[(1, "CPU Socket"), (2, "System"), (3, "VRM MOS"), (5, "Chipset"), (23, "CPU")],
        fans: Some(&[
            (0, "Pump Fan"),
            (1, "CPU Fan"),
            (2, "System Fan #1"),
            (3, "System Fan #2"),
            (4, "System Fan #3"),
            (5, "System Fan #4"),
            (6, "Chipset Fan"),
        ]),
    }),
    nb(Vendor::Msi, &["MPG Z390 GAMING EDGE AC (MS-7B17)"], Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+5V", 4.0, 1.0),
            vd(2, "AVCC", 34.0, 34.0),
            vd(3, "+3.3V", 34.0, 34.0),
            vd(8, "CMOS Battery", 34.0, 34.0),
            v(9, "CPU Termination"),
        ],
        temps: &[(2, "System"), (1, "MOS"), (0, "CPU Core"), (3, "M.2"), (4, "PCI-E"), (5, "CPU Socket")],
        fans: Some(&[
            (0, "Pump Fan"),
            (1, "CPU Fan"),
            (5, "System Fan #1"),
            (2, "System Fan #2"),
            (4, "System Fan #3"),
            (3, "System Fan #4"),
            (6, "System Fan #5"),
        ]),
    }),
    // Gigabyte, ITE IT8628E / IT8686E / IT8688E / IT8689E (main chip).
    ite(Vendor::Gigabyte, &["Z170N-WIFI-CF"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+3.3V", 6.5, 10.0),
            vd(2, "+12V", 5.0, 1.0),
            vd(3, "+5V", 1.5, 1.0),
            v(5, "iGPU VAXG"),
            v(6, "DIMM A/B"),
            vd(7, "+3V Standby", 10.0, 10.0),
            vd(8, "CMOS Battery", 10.0, 10.0),
            vd(9, "AVCC3", 54.0, 10.0),
        ],
        temps: GB_Z390_T,
        fans: Some(GB_FANS_2),
    }),
    ite(Vendor::Gigabyte, &["AX370-Gaming K7", "AX370-Gaming 5", "AB350-Gaming 3-CF"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+3.3V", 0.65, 1.0),
            vd(2, "+12V", 5.0, 1.0),
            vd(3, "+5V", 1.5, 1.0),
            v(4, "VSOC"),
            v(5, "VDDP"),
            v(6, "DIMM"),
            vd(7, "+3V Standby", 10.0, 10.0),
            vd(8, "CMOS Battery", 10.0, 10.0),
            vd(9, "AVCC3", 7.53, 1.0),
        ],
        temps: &[(0, "System"), (1, "Chipset"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS")],
        fans: None,
    }),
    ite(Vendor::Gigabyte, &["X399 AORUS Gaming 7"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+3.3V", 6.5, 10.0),
            vd(2, "+12V", 5.0, 1.0),
            vd(3, "+5V", 1.5, 1.0),
            v(4, "DIMM C/D"),
            v(5, "Vcore SoC"),
            v(6, "DIMM A/B"),
            vd(7, "+3V Standby", 10.0, 10.0),
            vd(8, "CMOS Battery", 10.0, 10.0),
            vd(9, "AVCC3", 54.0, 10.0),
        ],
        temps: &[(0, "System #1"), (1, "Chipset"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM")],
        fans: None,
    }),
    ite(Vendor::Gigabyte, &["B450 AORUS PRO", "B450 AORUS PRO WIFI"], Family::IteMain, Labels {
        volts: GB_AM4_V,
        temps: GB_B450_T,
        fans: Some(GB_FANS_5),
    }),
    ite(
        Vendor::Gigabyte,
        &["B450 GAMING X", "B450 AORUS ELITE", "B450 AORUS ELITE V2", "B450M AORUS ELITE", "B450M AORUS ELITE-CF"],
        Family::IteMain,
        Labels { volts: GB_AM4_V, temps: GB_B450_T, fans: Some(GB_FANS_4) },
    ),
    ite(
        Vendor::Gigabyte,
        &["B450M GAMING", "B450M GAMING-CF", "B450M AORUS M", "B450M AORUS M-CF"],
        Family::IteMain,
        Labels { volts: GB_AM4_V, temps: GB_B450M_T, fans: Some(GB_FANS_3) },
    ),
    ite(
        Vendor::Gigabyte,
        &[
            "B450M I AORUS PRO WIFI", "B450M I AORUS PRO WIFI-CF", "B450M DS3H", "B450M DS3H WIFI", "B450M DS3H-CF",
            "B450M DS3H WIFI-CF", "B450M DS3H V2", "B450M DS3H V2-CF", "B450M S2H", "B450M S2H V2", "B450M S2H-CF",
            "B450M S2H V2-CF", "B450M H", "B450M H-CF", "B450M K", "B450M K-CF",
        ],
        Family::IteMain,
        Labels { volts: GB_AM4_V, temps: GB_B450M_T, fans: Some(GB_FANS_2) },
    ),
    ite(Vendor::Gigabyte, &["X470 AORUS GAMING 7 WIFI-CF"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+3.3V", 6.5, 10.0),
            vd(2, "+12V", 5.0, 1.0),
            vd(3, "+5V", 1.5, 1.0),
            v(4, "Vcore SoC"),
            v(5, "VDDP"),
            v(6, "DIMM A/B"),
            vd(7, "+3V Standby", 10.0, 10.0),
            vd(8, "CMOS Battery", 10.0, 10.0),
            vd(9, "AVCC3", 54.0, 10.0),
        ],
        temps: &[(0, "System #1"), (1, "Chipset"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM"), (5, "Sensor #1"), (6, "Sensor #2")],
        fans: None,
    }),
    ite(
        Vendor::Gigabyte,
        &["B560M AORUS ELITE", "B560M AORUS PRO", "B560M AORUS PRO AX", "B560I AORUS PRO AX"],
        Family::IteMain,
        Labels {
            volts: &[
                v(0, "Vcore"),
                vd(1, "+3.3V", 29.4, 45.3),
                vd(2, "+12V", 10.0, 2.0),
                vd(3, "+5V", 15.0, 10.0),
                v(4, "iGPU VAGX"),
                v(5, "CPU System Agent"),
                v(6, "DIMM"),
                vd(7, "+3V Standby", 10.0, 10.0),
                vd(8, "CMOS Battery", 10.0, 10.0),
                vd(9, "AVCC3", 59.9, 9.8),
            ],
            temps: GB_Z390_T,
            fans: Some(GB_FANS_5),
        },
    ),
    ite(Vendor::Gigabyte, &["A320M-S2H-CF"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+3.3V", 29.4, 45.3),
            vd(2, "+12V", 10.0, 2.0),
            vd(3, "+5V", 15.0, 10.0),
            v(4, "CPU Vcore SoC"),
            v(5, "CPU VDDP"),
            v(6, "DRAM"),
            vd(7, "+3V Standby", 1.0, 1.0),
            vd(8, "CMOS Battery", 1.0, 1.0),
            vd(9, "AVCC3", 1.0, 1.0),
        ],
        temps: GB_B450_T,
        fans: Some(GB_FANS_2),
    }),
    ite(Vendor::Gigabyte, &["B360M H"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+3.3V", 29.4, 45.3),
            vd(2, "+12V", 10.0, 2.0),
            vd(3, "+5V", 15.0, 10.0),
            v(5, "VCCSA"),
            v(6, "DIMM A/B"),
            vd(7, "+3V Standby", 1.0, 1.0),
            vd(8, "CMOS Battery", 1.0, 1.0),
        ],
        temps: &[(0, "System"), (1, "PCH"), (2, "CPU"), (4, "VRM MOS")],
        fans: Some(GB_FANS_2),
    }),
    ite(Vendor::Gigabyte, &["B360 AORUS GAMING 3 WIFI-CF"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+3.3V", 29.4, 45.3),
            vd(2, "+12V", 10.0, 2.0),
            vd(3, "+5V", 15.0, 10.0),
            v(4, "CPU Vcore"),
            v(5, "CPU System Agent"),
            v(6, "DIMM A/B"),
            vd(7, "+3V Standby", 1.0, 1.0),
            vd(8, "CMOS Battery", 1.0, 1.0),
        ],
        temps: &[(0, "System #1"), (1, "Sensor #1"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "PCH")],
        fans: Some(GB_X570_F),
    }),
    ite(Vendor::Gigabyte, &["X570 AORUS MASTER", "X570 AORUS ULTRA"], Family::IteMain, Labels {
        volts: &GB_X570_MASTER_V,
        temps: &[(0, "System #1"), (1, "Sensor #1"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "PCH")],
        fans: Some(GB_X570_F),
    }),
    ite(Vendor::Gigabyte, &["X570 AORUS PRO"], Family::IteMain, Labels {
        volts: &GB_X570_PRO_V,
        temps: &[(0, "System #1"), (1, "External #1"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "PCH")],
        fans: Some(GB_X570_F),
    }),
    ite(Vendor::Gigabyte, &["X570 GAMING X"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+3.3V", 29.4, 45.3),
            vd(2, "+12V", 10.0, 2.0),
            vd(3, "+5V", 15.0, 10.0),
            v(4, "Vcore SoC"),
            v(5, "VDDP"),
            v(6, "DIMM A/B"),
        ],
        temps: &[(0, "System #1"), (1, "System #2"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "PCH")],
        fans: Some(GB_X570_F),
    }),
    ite(Vendor::Gigabyte, &["Z390 M GAMING-CF", "Z390 AORUS ULTRA", "Z390 UD"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+3.3V", 6.49, 10.0),
            vd(2, "+12V", 5.0, 1.0),
            vd(3, "+5V", 1.5, 1.0),
            v(4, "CPU VCCGT"),
            v(5, "CPU System Agent"),
            v(6, "VDDQ"),
            v(7, "DDRVTT"),
            v(8, "PCHCore"),
            v(9, "CPU VCCIO"),
            v(10, "DDRVPP"),
        ],
        temps: GB_Z390_T,
        fans: Some(GB_FANS_4),
    }),
    // LHM's +3V Standby / CMOS Battery / AVCC3 on inputs 8-10 add a fixed offset (`vf`), not representable here.
    ite(Vendor::Gigabyte, &["Z390 AORUS PRO-CF"], Family::IteMain, Labels {
        volts: &[
            v(0, "Vcore"),
            vd(1, "+3.3V", 6.49, 10.0),
            vd(2, "+12V", 5.0, 1.0),
            vd(3, "+5V", 1.5, 1.0),
            v(4, "CPU VCCGT"),
            v(5, "CPU System Agent"),
            v(6, "DDR"),
        ],
        temps: &[(0, "System #1"), (1, "PCH"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "Sensor #1/System #2")],
        fans: Some(GB_FANS_5),
    }),
    ite(
        Vendor::Gigabyte,
        &[
            "B550 AORUS MASTER", "B550 AORUS PRO", "B550 AORUS PRO V2", "B550 AORUS PRO AC", "B550 AORUS PRO AX", "B550 VISION D",
            "B550 VISION D-P",
        ],
        Family::IteMain,
        Labels {
            volts: GB_AM4_V,
            temps: &[(0, "System #1"), (1, "External #1"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "Chipset")],
            fans: Some(GB_FANS_5),
        },
    ),
    ite(
        Vendor::Gigabyte,
        &[
            "B550 AORUS ELITE", "B550 AORUS ELITE V2", "B550 AORUS ELITE AX", "B550 AORUS ELITE AX V2", "B550 AORUS ELITE AX V3",
            "B550 GAMING X", "B550 GAMING X V2", "B550 UD AC", "B550 UD AC-Y1", "B550M AORUS PRO", "B550M AORUS PRO-P",
            "B550M AORUS PRO AX",
        ],
        Family::IteMain,
        Labels {
            volts: GB_AM4_V,
            temps: &[(0, "System #1"), (1, "System #2"), (2, "CPU"), (3, "PCIe x16"), (4, "VRM MOS"), (5, "Chipset")],
            fans: Some(GB_FANS_5),
        },
    ),
    ite(
        Vendor::Gigabyte,
        &["B550I AORUS PRO AX", "B550M AORUS ELITE", "B550M GAMING", "B550M DS3H", "B550M DS3H AC", "B550M S2H", "B550M H"],
        Family::IteMain,
        Labels {
            volts: GB_AM4_V,
            temps: &[(0, "System"), (1, "VSoC MOS"), (2, "CPU"), (4, "VRM MOS"), (5, "Chipset")],
            fans: Some(GB_FANS_3),
        },
    ),
    // Gigabyte, second chip (IT8792E / IT879xE).
    ite(
        Vendor::Gigabyte,
        &[
            "X570 AORUS MASTER", "X570 AORUS PRO", "X570 AORUS ULTRA", "B550 AORUS MASTER", "B550 AORUS PRO", "B550 AORUS PRO V2",
            "B550 AORUS PRO AC", "B550 AORUS PRO AX", "B550 VISION D", "B550 VISION D-P",
        ],
        Family::IteSecond,
        Labels {
            volts: &[
                v(0, "VIN0"),
                v(1, "DDRVTT AB"),
                v(2, "Chipset Core"),
                v(4, "CPU VDD18"),
                v(5, "PM_CLDO12"),
                vd(7, "+3V Standby", 1.0, 1.0),
                vd(8, "CMOS Battery", 1.0, 1.0),
            ],
            temps: &[(0, "PCIe x8"), (1, "External #2"), (2, "System #2")],
            fans: Some(GB_SECOND_F),
        },
    ),
    ite(Vendor::Gigabyte, &["X470 AORUS GAMING 7 WIFI-CF"], Family::IteSecond, Labels {
        volts: &[
            v(0, "VIN0"),
            v(1, "DDR VTT"),
            v(2, "Chipset Core"),
            v(3, "VIN3"),
            v(4, "CPU VDD18"),
            vd(5, "Chipset Core +2.5V", 0.5, 1.0),
            vd(6, "+3V Standby", 1.0, 10.0),
            vd(7, "CMOS Battery", 0.7, 1.0),
        ],
        temps: &[(0, "PCIe x8"), (2, "System #2")],
        fans: None,
    }),
    ite(Vendor::Gigabyte, &["Z390 AORUS PRO-CF"], Family::IteSecond, Labels {
        volts: &[
            v(0, "VCore"),
            v(1, "DDRVTT AB"),
            v(2, "Chipset Core"),
            v(4, "VCCIO"),
            v(6, "DDR VPP"),
            vd(7, "+3V Standby", 1.0, 1.0),
            vd(8, "CMOS Battery", 1.0, 1.0),
        ],
        temps: &[(0, "PCIe x8"), (1, "External #2"), (2, "System #2")],
        fans: Some(GB_SECOND_F),
    }),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vendor_mapping() {
        assert_eq!(vendor("ASUSTeK COMPUTER INC."), Vendor::Asus);
        assert_eq!(vendor("ASRock"), Vendor::Asrock);
        assert_eq!(vendor("Gigabyte Technology Co., Ltd."), Vendor::Gigabyte);
        assert_eq!(vendor("Micro-Star International Co., Ltd."), Vendor::Msi);
        assert_eq!(vendor("Dell Inc."), Vendor::Other);
    }

    #[test]
    fn board_lookup() {
        let l = find(Vendor::Asus, "ROG STRIX X870E-E GAMING WIFI", Family::Nuvoton(Some(0))).unwrap();
        assert_eq!(l.temps, &[(2, "Motherboard"), (22, "CPU")]);
        assert!(find(Vendor::Asus, "rog strix x870e-e gaming wifi", Family::Nuvoton(Some(0))).is_some());
        // Wrong vendor, unknown board, wrong chip family.
        assert!(find(Vendor::Msi, "ROG STRIX X870E-E GAMING WIFI", Family::Nuvoton(Some(0))).is_none());
        assert!(find(Vendor::Asus, "ROG STRIX X870E-E GAMING WIFI 2", Family::Nuvoton(Some(0))).is_none());
        assert!(find(Vendor::Asus, "ROG STRIX X870E-E GAMING WIFI", Family::IteMain).is_none());
        // Prefix model.
        assert!(find(Vendor::Asrock, "B650M-HDV/M.2 R2.0", Family::Nuvoton(Some(0))).is_some());
        // Per-chip-index tables.
        let a = find(Vendor::Asrock, "Z790 Nova WiFi", Family::Nuvoton(Some(0))).unwrap();
        let b = find(Vendor::Asrock, "Z790 Nova WiFi", Family::Nuvoton(Some(1))).unwrap();
        assert_eq!(a.volts[0].name, "Vcore");
        assert_eq!(b.volts[0].name, "1.05V CPU");
        // Main and second ITE chips of the same board.
        let main = find(Vendor::Gigabyte, "X870E AORUS PRO", Family::IteMain).unwrap();
        let second = find(Vendor::Gigabyte, "X870E AORUS PRO", Family::IteSecond).unwrap();
        assert_eq!(main.temps[2], (2, "CPU"));
        assert_eq!(second.temps[0], (0, "PCIe x4"));
    }

    #[test]
    fn era_boards() {
        // Only the exact models LHM identifies get a table; the rest of the era stays generic.
        let a = find(Vendor::Asus, "ROG MAXIMUS XI HERO (WI-FI)", Family::Nuvoton(Some(0))).unwrap();
        assert_eq!(a.volts[4].name, "+12V");
        assert!((a.volts[4].mult() - 12.0).abs() < 1e-12);
        let z = find(Vendor::Asus, "Z170-A", Family::Nuvoton(Some(0))).unwrap();
        assert!((z.volts[0].mult() - 2.0).abs() < 1e-12);
        assert!(find(Vendor::Asus, "ROG STRIX Z390-E GAMING", Family::Nuvoton(Some(0))).is_none());
        assert!(find(Vendor::Asus, "TUF GAMING B550-PLUS", Family::Nuvoton(Some(0))).is_none());
        assert!(find(Vendor::Asus, "ROG STRIX B450-F GAMING", Family::IteMain).is_some());
        assert!(find(Vendor::Asus, "ROG STRIX B450-F GAMING", Family::Nuvoton(Some(0))).is_none());
        let g = find(Vendor::Gigabyte, "X570 AORUS MASTER", Family::IteMain).unwrap();
        assert!((g.volts[2].mult() - 6.0).abs() < 1e-12);
        assert!((g.volts[1].mult() - 1.649).abs() < 1e-3);
        assert!((g.volts[7].mult() - 1.1).abs() < 1e-12);
        let p = find(Vendor::Gigabyte, "X570 AORUS PRO", Family::IteMain).unwrap();
        assert!((p.volts[7].mult() - 2.0).abs() < 1e-12);
        assert_eq!(find(Vendor::Gigabyte, "X570 AORUS PRO", Family::IteSecond).unwrap().temps[0], (0, "PCIe x8"));
        assert!(find(Vendor::Gigabyte, "B450M DS3H", Family::IteMain).is_some());
        assert!(find(Vendor::Gigabyte, "Z370 AORUS GAMING 7", Family::IteMain).is_none());
        assert!(find(Vendor::Gigabyte, "X570 AORUS ELITE", Family::IteMain).is_none());
        assert!(find(Vendor::Msi, "B450 TOMAHAWK", Family::Nuvoton(Some(0))).is_none());
        // Source-addressed temperatures: position differs per chip table.
        assert_eq!(temp_index(SRC + 28, |s| [16, 2, 1, 28].iter().position(|&x| x == s)), Some(3));
        assert_eq!(temp_index(SRC + 28, |s| [16, 2, 1].iter().position(|&x| x == s)), None);
        assert_eq!(temp_index(5, |_| None), Some(5));
    }

    #[test]
    fn asrock_and_msi_era_boards() {
        let nct = |vendor, product| find(vendor, product, Family::Nuvoton(Some(0)));
        let a = nct(Vendor::Asrock, "X570 Taichi").unwrap();
        assert_eq!(a.temps, &[(2, "Motherboard"), (8, "CPU"), (9, "Southbridge")]);
        assert_eq!(a.fans.unwrap()[5], (5, "Southbridge Fan"));
        let p = nct(Vendor::Asrock, "B550M Pro4").unwrap();
        assert!((p.volts[4].mult() - 6.6).abs() < 1e-12);
        assert_eq!(nct(Vendor::Asrock, "X570 Phantom Gaming 4").unwrap().volts[9].name, "DIMM Termination");
        let m = nct(Vendor::Msi, "MEG X570 ACE (MS-7C35)").unwrap();
        assert_eq!(m.volts[4].name, "+12V");
        assert!((m.volts[4].mult() - 12.0).abs() < 1e-12);
        assert_eq!(nct(Vendor::Msi, "MPG Z390 GAMING EDGE AC (MS-7B17)").unwrap().fans.unwrap()[2], (5, "System Fan #1"));
        assert_eq!(nct(Vendor::Msi, "Z270 PC MATE").unwrap().volts[9].name, "PCH");
        assert_eq!(nct(Vendor::Msi, "B360M PRO-VDH (MS-7B24)").unwrap().temps.len(), 4);
        // Unsupported chip, no LHM configuration, or unknown: generic.
        assert!(nct(Vendor::Asrock, "B450 Pro4").is_none());
        assert!(nct(Vendor::Asrock, "B550M Pro4 R2.0").is_none());
        assert!(nct(Vendor::Asrock, "X570 Pro4").is_none());
        assert!(nct(Vendor::Msi, "B350 GAMING PLUS (MS-7A34)").is_none());
        assert!(nct(Vendor::Msi, "MPG B550 GAMING PLUS (MS-7C56)").is_none());
        assert!(nct(Vendor::Asrock, "MEG X570 ACE (MS-7C35)").is_none());
    }

    #[test]
    fn dividers() {
        let l = find(Vendor::Gigabyte, "B650 AORUS ELITE AX", Family::IteMain).unwrap();
        let v12 = l.volts.iter().find(|v| v.name == "+12V").unwrap();
        assert!((v12.mult() - 6.0).abs() < 1e-12);
        let l = find(Vendor::Asus, "PRIME B650-PLUS", Family::Nuvoton(Some(0))).unwrap();
        let v12 = l.volts.iter().find(|v| v.name == "+12V").unwrap();
        // NCT 8 mV/LSB: 0x7D (125) * 0.008 * 12 = 12.0 V.
        assert!((125.0 * 0.008 * v12.mult() - 12.0).abs() < 1e-9);
    }

    #[test]
    fn tables_are_well_formed() {
        for b in BOARDS {
            let l = &b.labels;
            let (nv, nt) = match b.family {
                Family::Nuvoton(_) => (16, 29),
                Family::IteMain | Family::IteSecond => (13, 7),
            };
            assert!(l.volts.iter().all(|v| usize::from(v.idx) < nv && v.rf > 0.0), "{:?}", b.models);
            assert!(l.temps.iter().all(|t| usize::from(t.0) < nt || (matches!(b.family, Family::Nuvoton(_)) && t.0 >= SRC && t.0 - SRC < 40)), "{:?}", b.models);
            assert!(l.fans.unwrap_or(&[]).iter().all(|f| f.0 < 7), "{:?}", b.models);
            let mut idx: Vec<u8> = l.volts.iter().map(|v| v.idx).collect();
            idx.sort_unstable();
            idx.dedup();
            assert_eq!(idx.len(), l.volts.len(), "duplicate voltage index in {:?}", b.models);
        }
    }
}
