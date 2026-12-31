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

/// Lighting animation or static mode supported by a device zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LightingEffect {
    Off,
    Static,
    Breathing,
    Wave,
    Spectrum,
    Reactive,
}

/// 24-bit sRGB color value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl RgbColor {
    /// Parses a 6-digit hexadecimal color string with an optional leading `#`.
    pub fn from_hex(s: &str) -> Option<Self> {
        let hex = s.strip_prefix('#').unwrap_or(s);
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        Some(Self { r, g, b })
    }

    /// Formats this color as uppercase `#RRGGBB`.
    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }
}

/// Static capabilities of a single addressable lighting zone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LightingZoneInfo {
    pub index: u8,
    pub name: String,
    pub supported_effects: Vec<LightingEffect>,
    pub supports_per_zone_color: bool,
}

/// Active configuration state for a single addressable lighting zone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LightingZoneState {
    pub index: u8,
    pub enabled: bool,
    pub effect: LightingEffect,
    pub primary_color: Option<RgbColor>,
    pub secondary_color: Option<RgbColor>,
    pub brightness: Option<u8>,
    pub speed: Option<u8>,
}

/// Aggregated lighting capabilities and current state reported by a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LightingTelemetry {
    pub enabled: bool,
    pub zones: Vec<LightingZoneInfo>,
    pub states: Vec<LightingZoneState>,
    pub sleep_on_idle_supported: bool,
    pub sleep_on_idle_enabled: Option<bool>,
    pub onboard_supported: bool,
}

/// Aggregated read-only telemetry collected during device inspection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceTelemetry {
    pub battery: Option<BatteryStatus>,
    pub firmware: Option<FirmwareInfo>,
    pub dpi: Option<DpiTelemetry>,
    pub polling_rate_hz: Option<u16>,
    pub profile: Option<ProfileSummary>,
    #[serde(default)]
    pub lighting: Option<LightingTelemetry>,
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

    #[test]
    fn test_rgb_color_hex_parsing_and_formatting() {
        let color = RgbColor::from_hex("#10B981");
        assert_eq!(
            color,
            Some(RgbColor {
                r: 0x10,
                g: 0xB9,
                b: 0x81,
            })
        );
        assert_eq!(
            RgbColor::from_hex("10b981"),
            Some(RgbColor {
                r: 0x10,
                g: 0xB9,
                b: 0x81,
            })
        );
        assert_eq!(color.unwrap().to_hex(), "#10B981");

        assert_eq!(RgbColor::from_hex(""), None);
        assert_eq!(RgbColor::from_hex("#"), None);
        assert_eq!(RgbColor::from_hex("#12345"), None);
        assert_eq!(RgbColor::from_hex("#1234567"), None);
        assert_eq!(RgbColor::from_hex("123"), None);
        assert_eq!(RgbColor::from_hex("#GGGGGG"), None);
        assert_eq!(RgbColor::from_hex("#10B98Z"), None);
    }

    #[test]
    fn test_device_telemetry_lighting_legacy_json_and_round_trip() {
        let legacy_json =
            r#"{"battery":null,"firmware":null,"dpi":null,"polling_rate_hz":1000,"profile":null}"#;
        let legacy: DeviceTelemetry =
            serde_json::from_str(legacy_json).expect("deserialize legacy DeviceTelemetry");
        assert_eq!(legacy.polling_rate_hz, Some(1000));
        assert_eq!(legacy.lighting, None);

        let lighting = LightingTelemetry {
            enabled: true,
            zones: vec![LightingZoneInfo {
                index: 0,
                name: "logo".to_string(),
                supported_effects: vec![
                    LightingEffect::Off,
                    LightingEffect::Static,
                    LightingEffect::Breathing,
                ],
                supports_per_zone_color: true,
            }],
            states: vec![LightingZoneState {
                index: 0,
                enabled: true,
                effect: LightingEffect::Static,
                primary_color: Some(RgbColor {
                    r: 0x10,
                    g: 0xB9,
                    b: 0x81,
                }),
                secondary_color: None,
                brightness: Some(80),
                speed: Some(50),
            }],
            sleep_on_idle_supported: true,
            sleep_on_idle_enabled: Some(false),
            onboard_supported: true,
        };
        let telemetry = DeviceTelemetry {
            lighting: Some(lighting.clone()),
            ..DeviceTelemetry::default()
        };
        let json = serde_json::to_string(&telemetry).expect("serialize DeviceTelemetry");
        let decoded: DeviceTelemetry =
            serde_json::from_str(&json).expect("deserialize DeviceTelemetry");
        assert_eq!(decoded, telemetry);
        assert_eq!(decoded.lighting, Some(lighting));
    }
}
