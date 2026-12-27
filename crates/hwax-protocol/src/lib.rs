use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const PROTOCOL_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_PORT: u16 = 17321;
pub const WS_PATH: &str = "/ws";
/// Query the HWAX desktop UI appends to WS_PATH; other clients count as "external".
pub const UI_CLIENT_QUERY: &str = "client=ui";
/// Added to the UI query by UIs that understand `diagnostics`; older UIs would report an unknown op as an error.
pub const DIAGNOSTICS_QUERY: &str = "diagnostics=1";
/// WebSocket close code sent to external clients while external access is disabled.
pub const CLOSE_ACCESS_DISABLED: u16 = 4003;
pub const MIN_INTERVAL_MS: u64 = 250;
pub const MAX_INTERVAL_MS: u64 = 10_000;
pub const DEFAULT_INTERVAL_MS: u64 = 1_000;

/// Format `<category>.<device_index>.<metric>`, e.g. `gpu.0.temp.core`.
pub type SensorId = String;

pub fn clamp_interval(ms: u64) -> u64 {
    ms.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SensorCategory {
    Cpu,
    Gpu,
    Memory,
    Storage,
    Network,
    Motherboard,
    Battery,
}

/// `Kbps` / `Mbps` are kilobytes/s and megabytes/s (binary, 1024-based).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SensorUnit {
    Percent,
    Celsius,
    Mhz,
    Watt,
    Volt,
    Rpm,
    Megabyte,
    Gigabyte,
    Kbps,
    Mbps,
    Hour,
    Count,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SensorDescriptor {
    pub id: SensorId,
    pub device: String,
    pub name: String,
    pub category: SensorCategory,
    pub unit: SensorUnit,
    pub min_expected: f64,
    pub max_expected: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PortBus {
    Pcie,
    Sata,
    Usb,
}

/// What the PCIe port is wired to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PortRoot {
    Cpu,
    Chipset,
}

/// Negotiated PCIe link, and the best the device supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PcieLink {
    pub generation: u8,
    pub width: u8,
    pub max_generation: u8,
    pub max_width: u8,
}

/// Where a device is plugged in. Omitted fields are unknown.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DevicePort {
    pub bus: PortBus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<PcieLink>,
    /// SATA link speed in Gb/s.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gbps: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<PortRoot>,
}

/// E.g. `PCIe 3.0 x4 (max 5.0 x4) · chipset`; the maximum only when the link is below it.
impl std::fmt::Display for DevicePort {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self.bus {
            PortBus::Pcie => "PCIe",
            PortBus::Sata => "SATA",
            PortBus::Usb => "USB",
        })?;
        if let Some(l) = self.link {
            write!(f, " {}.0 x{}", l.generation, l.width)?;
            if l.generation < l.max_generation || l.width < l.max_width {
                write!(f, " (max {}.0 x{})", l.max_generation, l.max_width)?;
            }
        }
        if let Some(g) = self.gbps {
            write!(f, " {g} Gb/s")?;
        }
        match self.root {
            Some(PortRoot::Cpu) => f.write_str(" · CPU"),
            Some(PortRoot::Chipset) => f.write_str(" · chipset"),
            None => Ok(()),
        }
    }
}

/// A device's port; `id` is the start of its sensor ids, e.g. `storage.0`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub port: DevicePort,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum KernelStatus {
    Active { driver: String },
    FallbackUserMode { reason: String, hidden_sensors: Vec<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    InvalidRequest,
    UnknownSensor,
    Internal,
    AccessDisabled,
    Forbidden,
}

/// Daemon-wide settings, persisted by the daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DaemonSettings {
    /// Serve clients other than the HWAX UI (Stream Deck plugin, scripts).
    pub external_access: bool,
    /// Use the PawnIO kernel driver; false unloads it.
    pub pawnio_enabled: bool,
}

impl Default for DaemonSettings {
    fn default() -> Self {
        DaemonSettings { external_access: true, pawnio_enabled: true }
    }
}

fn default_interval() -> u64 {
    DEFAULT_INTERVAL_MS
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum ClientMessage {
    #[serde(rename = "sensors.list")]
    SensorsList,
    /// UI only: re-probe hardware sensors.
    #[serde(rename = "sensors.refresh")]
    SensorsRefresh,
    #[serde(rename = "subscribe")]
    Subscribe {
        #[serde(default = "default_interval")]
        interval_ms: u64,
        sensors: Vec<SensorId>,
    },
    #[serde(rename = "settings.get")]
    SettingsGet,
    /// UI only. Omitted fields keep their value.
    #[serde(rename = "settings.set")]
    SettingsSet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        external_access: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pawnio_enabled: Option<bool>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op")]
pub enum ServerMessage {
    #[serde(rename = "status")]
    Status { version: String, kernel_status: KernelStatus },
    #[serde(rename = "sensors.list.result")]
    SensorsListResult {
        sensors: Vec<SensorDescriptor>,
        /// Only devices whose port is known.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        devices: Vec<DeviceInfo>,
    },
    #[serde(rename = "tick")]
    Tick { ts_ms: u64, values: BTreeMap<SensorId, f64> },
    #[serde(rename = "error")]
    Error { code: ErrorCode, message: String },
    /// Reply to settings.get / settings.set, and broadcast to UI clients on change.
    #[serde(rename = "settings")]
    Settings(DaemonSettings),
    /// Hardware probe report (what was found and why the rest is not read), sent to the UI on connect and after
    /// every re-probe.
    #[serde(rename = "diagnostics")]
    Diagnostics { lines: Vec<String> },
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn to_value(m: &ServerMessage) -> Value {
        serde_json::to_value(m).unwrap()
    }

    #[test]
    fn status_fallback_matches_spec() {
        let m = ServerMessage::Status {
            version: "0.1.0".into(),
            kernel_status: KernelStatus::FallbackUserMode {
                reason: "PawnIO driver not installed".into(),
                hidden_sensors: vec!["CPU Temperature".into(), "CPU Package Power".into()],
            },
        };
        assert_eq!(
            to_value(&m),
            json!({"op":"status","version":"0.1.0","kernel_status":{"mode":"fallback_user_mode","reason":"PawnIO driver not installed","hidden_sensors":["CPU Temperature","CPU Package Power"]}})
        );
    }

    #[test]
    fn settings_messages() {
        let m = ServerMessage::Settings(DaemonSettings { external_access: false, pawnio_enabled: true });
        assert_eq!(to_value(&m), json!({"op":"settings","external_access":false,"pawnio_enabled":true}));
        let c: ClientMessage = serde_json::from_str(r#"{"op":"settings.set","pawnio_enabled":false}"#).unwrap();
        assert_eq!(c, ClientMessage::SettingsSet { external_access: None, pawnio_enabled: Some(false) });
        assert_eq!(
            serde_json::from_str::<ClientMessage>(r#"{"op":"settings.get"}"#).unwrap(),
            ClientMessage::SettingsGet
        );
        assert_eq!(serde_json::from_str::<DaemonSettings>("{}").unwrap(), DaemonSettings::default());
        assert_eq!(serde_json::to_value(ErrorCode::AccessDisabled).unwrap(), json!("ACCESS_DISABLED"));
    }

    #[test]
    fn status_active() {
        let k = KernelStatus::Active { driver: "pawnio".into() };
        assert_eq!(serde_json::to_value(&k).unwrap(), json!({"mode":"active","driver":"pawnio"}));
    }

    #[test]
    fn sensors_list_roundtrip() {
        let c: ClientMessage = serde_json::from_str(r#"{ "op": "sensors.list" }"#).unwrap();
        assert_eq!(c, ClientMessage::SensorsList);
        let m = ServerMessage::SensorsListResult {
            sensors: vec![SensorDescriptor {
                id: "gpu.0.temp.core".into(),
                device: "NVIDIA GeForce RTX 4080".into(),
                name: "GPU Core Temperature".into(),
                category: SensorCategory::Gpu,
                unit: SensorUnit::Celsius,
                min_expected: 20.0,
                max_expected: 95.0,
            }],
            devices: Vec::new(),
        };
        let v = to_value(&m);
        assert_eq!(
            v,
            json!({"op":"sensors.list.result","sensors":[{"id":"gpu.0.temp.core","device":"NVIDIA GeForce RTX 4080","name":"GPU Core Temperature","category":"Gpu","unit":"Celsius","min_expected":20.0,"max_expected":95.0}]})
        );
        assert_eq!(serde_json::from_value::<ServerMessage>(v).unwrap(), m);
    }

    #[test]
    fn device_ports() {
        let link = PcieLink { generation: 5, width: 4, max_generation: 5, max_width: 4 };
        let port = DevicePort { bus: PortBus::Pcie, link: Some(link), gbps: None, root: Some(PortRoot::Cpu) };
        let m = ServerMessage::SensorsListResult {
            sensors: vec![],
            devices: vec![DeviceInfo { id: "storage.0".into(), port }],
        };
        let v = to_value(&m);
        assert_eq!(
            v,
            json!({"op":"sensors.list.result","sensors":[],"devices":[{"id":"storage.0","port":{"bus":"Pcie","link":{"generation":5,"width":4,"max_generation":5,"max_width":4},"root":"Cpu"}}]})
        );
        assert_eq!(serde_json::from_value::<ServerMessage>(v).unwrap(), m);

        assert_eq!(port.to_string(), "PCIe 5.0 x4 · CPU");
        let slow = DevicePort { link: Some(PcieLink { generation: 3, ..link }), root: Some(PortRoot::Chipset), ..port };
        assert_eq!(slow.to_string(), "PCIe 3.0 x4 (max 5.0 x4) · chipset");
        let sata = DevicePort { bus: PortBus::Sata, link: None, gbps: Some(6.0), root: None };
        assert_eq!(sata.to_string(), "SATA 6 Gb/s");
        assert_eq!(DevicePort { gbps: Some(1.5), ..sata }.to_string(), "SATA 1.5 Gb/s");
        assert_eq!(DevicePort { bus: PortBus::Usb, gbps: None, ..sata }.to_string(), "USB");
    }

    #[test]
    fn subscribe_parses_and_defaults_interval() {
        let c: ClientMessage = serde_json::from_str(
            r#"{"op":"subscribe","interval_ms":500,"sensors":["gpu.0.temp.core","cpu.0.load.total"]}"#,
        )
        .unwrap();
        assert_eq!(
            c,
            ClientMessage::Subscribe {
                interval_ms: 500,
                sensors: vec!["gpu.0.temp.core".into(), "cpu.0.load.total".into()]
            }
        );
        let c: ClientMessage = serde_json::from_str(r#"{"op":"subscribe","sensors":[]}"#).unwrap();
        assert_eq!(c, ClientMessage::Subscribe { interval_ms: DEFAULT_INTERVAL_MS, sensors: vec![] });
    }

    #[test]
    fn diagnostics_roundtrip() {
        let m = ServerMessage::Diagnostics { lines: vec!["CPU: GenuineIntel".into()] };
        let v = to_value(&m);
        assert_eq!(v, json!({"op":"diagnostics","lines":["CPU: GenuineIntel"]}));
        assert_eq!(serde_json::from_value::<ServerMessage>(v).unwrap(), m);
    }

    #[test]
    fn tick_and_error_match_spec() {
        let mut values = BTreeMap::new();
        values.insert("cpu.0.load.total".to_string(), 14.2);
        values.insert("gpu.0.vram.used_mb".to_string(), 4210.5);
        let t = ServerMessage::Tick { ts_ms: 1797337020123, values };
        assert_eq!(
            to_value(&t),
            json!({"op":"tick","ts_ms":1797337020123u64,"values":{"cpu.0.load.total":14.2,"gpu.0.vram.used_mb":4210.5}})
        );
        let e = ServerMessage::Error { code: ErrorCode::InvalidRequest, message: "Unknown operation".into() };
        assert_eq!(to_value(&e), json!({"op":"error","code":"INVALID_REQUEST","message":"Unknown operation"}));
    }

    #[test]
    fn rejects_unknown_op_and_units() {
        assert!(serde_json::from_str::<ClientMessage>(r#"{"op":"reboot"}"#).is_err());
        assert!(serde_json::from_str::<ClientMessage>(r#"{"sensors":[]}"#).is_err());
        assert_eq!(serde_json::to_value(SensorUnit::Kbps).unwrap(), json!("Kbps"));
        assert_eq!(serde_json::to_value(SensorCategory::Memory).unwrap(), json!("Memory"));
        assert_eq!(clamp_interval(10), MIN_INTERVAL_MS);
        assert_eq!(clamp_interval(60_000), MAX_INTERVAL_MS);
    }

    #[test]
    fn battery_and_refresh_roundtrip() {
        let cat = SensorCategory::Battery;
        let v = serde_json::to_value(cat).unwrap();
        assert_eq!(v, json!("Battery"));
        assert_eq!(serde_json::from_value::<SensorCategory>(v).unwrap(), cat);

        let msg = ClientMessage::SensorsRefresh;
        let v = serde_json::to_value(&msg).unwrap();
        assert_eq!(v, json!({"op":"sensors.refresh"}));
        assert_eq!(serde_json::from_value::<ClientMessage>(v).unwrap(), msg);
    }
}
