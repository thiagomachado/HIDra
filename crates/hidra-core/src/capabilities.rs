use serde::{Deserialize, Serialize};

use crate::backend::DiscoveryError;
use crate::model::{HidDevice, NonHidDevice, ProbeWarning};

/// Declarative capability supported by a physical device, including hardware limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum BatteryLevel {
    Critical,
    Low,
    Good,
    Full,
}

/// Read-only battery telemetry snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BatteryStatus {
    pub percentage: Option<u8>,
    pub level: Option<BatteryLevel>,
    pub charging_state: BatteryChargeState,
}

/// Firmware entity category reported by a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FirmwareComponent {
    pub entity_type: FirmwareEntityType,
    pub prefix: Option<String>,
    pub version: String,
}

/// Firmware inventory reported by a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FirmwareInfo {
    pub components: Vec<FirmwareComponent>,
}

/// Active and default sensor DPI telemetry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProfileSummary {
    pub active_slot: Option<u8>,
    pub name: Option<String>,
    pub mode: Option<ProfileMode>,
}

/// Aggregated read-only telemetry collected during device inspection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum InspectedDevice {
    Hid(HidDevice),
    NonHid(NonHidDevice),
}

/// Complete inspection report for a single HID or non-HID device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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
    use crate::model::{DeviceProtocol, DeviceType};
    use serde_json::json;

    #[test]
    fn serializes_device_inspection_with_expected_json_shape() {
        let inspection = DeviceInspection {
            device: InspectedDevice::Hid(HidDevice {
                id: "046d:c547@3-2.3:1".into(),
                manufacturer: "Logitech".into(),
                model: "PRO X SUPERLIGHT 2".into(),
                vendor_id: 0x046d,
                product_id: 0xc547,
                protocol: DeviceProtocol::Vendor {
                    name: "HID++ 2.0".into(),
                    version: Some("HID++ 4.5".into()),
                },
                device_type: Some(DeviceType::Mouse),
                slot: Some(1),
                path: "/dev/hidraw2".into(),
                warning: None,
            }),
            capabilities: vec![
                DeviceCapability::Battery,
                DeviceCapability::Firmware,
                DeviceCapability::Dpi {
                    min: Some(100),
                    max: Some(32000),
                    step: Some(50),
                    presets: vec![],
                },
                DeviceCapability::PollingRate {
                    supported_hz: vec![125, 250, 500, 1000],
                },
                DeviceCapability::OnboardProfiles {
                    slot_count: Some(5),
                },
                DeviceCapability::ButtonMapping,
            ],
            telemetry: DeviceTelemetry {
                battery: Some(BatteryStatus {
                    percentage: Some(84),
                    level: Some(BatteryLevel::Good),
                    charging_state: BatteryChargeState::Discharging,
                }),
                firmware: Some(FirmwareInfo {
                    components: vec![FirmwareComponent {
                        entity_type: FirmwareEntityType::Main,
                        prefix: Some("MPM".into()),
                        version: "32.01.B0015".into(),
                    }],
                }),
                dpi: Some(DpiTelemetry {
                    current: 1600,
                    default: Some(800),
                }),
                polling_rate_hz: Some(1000),
                profile: Some(ProfileSummary {
                    active_slot: Some(1),
                    name: None,
                    mode: Some(ProfileMode::Onboard),
                }),
            },
            warnings: vec![],
        };

        let value = serde_json::to_value(&inspection).unwrap();
        assert_eq!(value["device"]["Hid"]["id"], "046d:c547@3-2.3:1");
        assert_eq!(value["device"]["Hid"]["model"], "PRO X SUPERLIGHT 2");
        assert_eq!(
            value["capabilities"][2],
            json!({
                "Dpi": {
                    "min": 100,
                    "max": 32000,
                    "step": 50,
                    "presets": []
                }
            })
        );
        assert_eq!(
            value["capabilities"][3],
            json!({
                "PollingRate": {
                    "supported_hz": [125, 250, 500, 1000]
                }
            })
        );
        assert_eq!(
            value["capabilities"][4],
            json!({
                "OnboardProfiles": {
                    "slot_count": 5
                }
            })
        );
        assert_eq!(
            value["telemetry"]["battery"],
            json!({
                "percentage": 84,
                "level": "Good",
                "charging_state": "Discharging"
            })
        );
        assert_eq!(
            value["telemetry"]["profile"],
            json!({
                "active_slot": 1,
                "name": null,
                "mode": "Onboard"
            })
        );
    }

    #[test]
    fn formats_inspect_error_messages_in_english() {
        let not_found = InspectError::NotFound {
            target: "046d:c547@missing".into(),
        };
        assert_eq!(not_found.to_string(), "device not found: 046d:c547@missing");

        let ambiguous = InspectError::AmbiguousTarget {
            target: "/dev/hidraw2".into(),
            candidates: vec!["046d:c547@3-2.3:1".into(), "046d:c547@3-2.3:2".into()],
        };
        assert_eq!(
            ambiguous.to_string(),
            "ambiguous device target '/dev/hidraw2'; matching device IDs: 046d:c547@3-2.3:1, 046d:c547@3-2.3:2"
        );

        let discovery: InspectError = DiscoveryError::EnumerationFailed("udev down".into()).into();
        assert_eq!(
            discovery.to_string(),
            DiscoveryError::EnumerationFailed("udev down".into()).to_string()
        );
    }
}
