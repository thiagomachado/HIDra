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

/// Active and default sensor DPI telemetry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DpiTelemetry {
    pub current: u16,
    pub default: Option<u16>,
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
