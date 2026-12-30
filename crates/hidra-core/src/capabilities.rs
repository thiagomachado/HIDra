use serde::{Deserialize, Serialize};

use crate::backend::DiscoveryError;
use crate::model::{HidDevice, NonHidDevice, ProbeWarning};

/// Declarative capability supported by a physical device, including hardware limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceCapability {
    Battery,
    Firmware,
    Dpi {
        min: Option<u16>,
        max: Option<u16>,
        step: Option<u16>,
        presets: Vec<u16>,
    },
    PollingRate {
        supported_hz: Vec<u16>,
    },
    OnboardProfiles {
        slot_count: Option<u8>,
    },
    ButtonMapping,
    Lighting,
    StickConfig,
    TriggerConfig,
    RumbleConfig,
    GyroConfig,
    Macros,
}

/// Charging state reported by a device battery sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BatteryChargeState {
    Discharging,
    Charging,
    SlowCharging,
    Full,
    AlmostFull,
    Error,
    Unknown(u8),
}

/// Coarse battery level tier reported alongside or instead of percentage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BatteryLevel {
    Critical,
    Low,
    Good,
    Full,
}

/// Read-only battery telemetry snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatteryStatus {
    pub percentage: Option<u8>,
    pub level: Option<BatteryLevel>,
    pub charging_state: BatteryChargeState,
}

/// Firmware entity category reported by a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FirmwareEntityType {
    Main,
    Bootloader,
    Hardware,
    Touchpad,
    OpticalSensor,
    SoftDevice,
    RfCompanion,
    Other(u8),
}

/// Version metadata for a single firmware or hardware component.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareComponent {
    pub entity_type: FirmwareEntityType,
    pub prefix: Option<String>,
    pub version: String,
}

/// Firmware inventory reported by a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FirmwareInfo {
    pub components: Vec<FirmwareComponent>,
}

/// Multi-slot onboard DPI stage configuration and control capabilities.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DpiStageConfig {
    pub slots: Vec<Option<u16>>,
    pub default_index: u8,
    pub switched_index: Option<u8>,
    pub has_cycle_control: bool,
    pub has_shift_control: bool,
}

/// Unsolicited event emitted by a connected device in real time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceEvent {
    /// Active onboard DPI stage index (0-based) changed on the device.
    DpiStageChanged { slot_index: u8 },
}

/// Active and default sensor DPI telemetry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DpiTelemetry {
    pub current: u16,
    pub default: Option<u16>,
    #[serde(default)]
    pub stages: Option<DpiStageConfig>,
}

/// Active profile storage mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileMode {
    Onboard,
    Host,
    Unknown(u8),
}

/// Active profile/slot summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileSummary {
    pub active_slot: Option<u8>,
    pub name: Option<String>,
    pub mode: Option<ProfileMode>,
}

/// Aggregated read-only telemetry collected during device inspection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceTelemetry {
    pub battery: Option<BatteryStatus>,
    pub firmware: Option<FirmwareInfo>,
    pub dpi: Option<DpiTelemetry>,
    pub polling_rate_hz: Option<u16>,
    pub profile: Option<ProfileSummary>,
}

/// Vendor-supplied capability and telemetry details returned by [`crate::vendor::VendorDriver::inspect`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InspectionDetails {
    pub capabilities: Vec<DeviceCapability>,
    pub telemetry: DeviceTelemetry,
    pub warnings: Vec<ProbeWarning>,
}

/// Target device metadata included in a [`DeviceInspection`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InspectedDevice {
    Hid(HidDevice),
    NonHid(NonHidDevice),
}

/// Complete inspection report for a single HID or non-HID device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInspection {
    pub device: InspectedDevice,
    pub capabilities: Vec<DeviceCapability>,
    pub telemetry: DeviceTelemetry,
    pub warnings: Vec<ProbeWarning>,
}

/// Errors returned when resolving or inspecting a target device.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InspectError {
    #[error("device not found: {target}")]
    NotFound { target: String },
    #[error("ambiguous device target '{target}'; matching device IDs: {}", candidates.join(", "))]
    AmbiguousTarget {
        target: String,
        candidates: Vec<String>,
    },
    #[error(transparent)]
    Discovery(#[from] DiscoveryError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dpi_telemetry_deserializes_legacy_json_without_stages() {
        let json = r#"{"current":1600,"default":800}"#;
        let telemetry: DpiTelemetry = serde_json::from_str(json).expect("deserialize legacy json");
        assert_eq!(telemetry.current, 1600);
        assert_eq!(telemetry.default, Some(800));
        assert_eq!(telemetry.stages, None);
    }

    #[test]
    fn test_dpi_stage_config_round_trip_with_some_and_none_switched_index() {
        let config_some = DpiStageConfig {
            slots: vec![Some(400), Some(800), None, Some(1600), Some(3200)],
            default_index: 1,
            switched_index: Some(0),
            has_cycle_control: true,
            has_shift_control: true,
        };
        let telemetry_some = DpiTelemetry {
            current: 400,
            default: Some(800),
            stages: Some(config_some.clone()),
        };
        let json_some = serde_json::to_string(&telemetry_some).expect("serialize some");
        let decoded_some: DpiTelemetry =
            serde_json::from_str(&json_some).expect("deserialize some");
        assert_eq!(decoded_some, telemetry_some);
        assert_eq!(decoded_some.stages, Some(config_some));

        let config_none = DpiStageConfig {
            slots: vec![Some(400), Some(800), None, Some(1600), Some(3200)],
            default_index: 1,
            switched_index: None,
            has_cycle_control: false,
            has_shift_control: false,
        };
        let telemetry_none = DpiTelemetry {
            current: 800,
            default: Some(800),
            stages: Some(config_none.clone()),
        };
        let json_none = serde_json::to_string(&telemetry_none).expect("serialize none");
        let decoded_none: DpiTelemetry =
            serde_json::from_str(&json_none).expect("deserialize none");
        assert_eq!(decoded_none, telemetry_none);
        assert_eq!(decoded_none.stages, Some(config_none));
    }
}
