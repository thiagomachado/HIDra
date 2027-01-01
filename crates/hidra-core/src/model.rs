use serde::{Deserialize, Serialize};

/// Raw HID interface metadata discovered from OS enumeration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HidInterfaceInfo {
    pub path: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub serial_number: Option<String>,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub usage_page: u16,
    pub usage: u16,
    pub interface_number: i32,
}

/// Default status message shown for read-only non-HID devices.
pub const GENERIC_NON_HID_STATUS: &str = "Not configurable via HID";

/// Communication protocol supported by a discovered physical device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceProtocol {
    UsbHid,
    XInput,
    UsbVideo,
    Vendor {
        name: String,
        version: Option<String>,
    },
}

/// Logical device type reported by a vendor protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceType {
    Keyboard,
    RemoteControl,
    Numpad,
    Mouse,
    Touchpad,
    Trackball,
    Presenter,
    Receiver,
    Headset,
    Webcam,
    SteeringWheel,
    Joystick,
    Gamepad,
    Dock,
    Speaker,
    Microphone,
    IlluminationLight,
    ProgrammableController,
    CarSimPedals,
    Adapter,
    Unknown(u8),
}

/// Non-fatal warning encountered while probing a device via a vendor protocol.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProbeWarning {
    PermissionDenied,
    NoRespondingDevices,
    ProbeTimeout,
    ProtocolError(String),
}

/// User-facing representation of a logical HID device or wireless receiver slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HidDevice {
    pub id: String,
    pub manufacturer: String,
    pub model: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub protocol: DeviceProtocol,
    pub device_type: Option<DeviceType>,
    pub slot: Option<u8>,
    pub path: String,
    pub warning: Option<ProbeWarning>,
    #[serde(default)]
    pub configurable: bool,
}

/// Multiple OS HID interfaces belonging to the same physical hardware device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhysicalDeviceGroup {
    pub physical_key: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub interfaces: Vec<HidInterfaceInfo>,
}

/// Raw non-HID USB device metadata discovered from OS sysfs enumeration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsbNonHidInfo {
    pub physical_key: String,
    pub path: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub bcd_device: Option<String>,
    pub serial_number: Option<String>,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub protocol: DeviceProtocol,
}

/// User-facing representation of a read-only non-HID device (such as an XInput controller).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NonHidDevice {
    pub id: String,
    pub manufacturer: String,
    pub model: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub bcd_device: Option<String>,
    pub serial_number: Option<String>,
    pub protocol: DeviceProtocol,
    pub device_type: Option<DeviceType>,
    pub path: String,
    pub status: String,
}

/// Combined discovery output separated into HID and read-only non-HID devices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryResult {
    pub hid: Vec<HidDevice>,
    pub non_hid: Vec<NonHidDevice>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hid_device_configurable_defaults_false_for_legacy_json() {
        let json = r#"{
            "id": "046d:c08b@hidraw0",
            "manufacturer": "Logitech",
            "model": "G502",
            "vendor_id": 1133,
            "product_id": 49291,
            "protocol": { "Vendor": { "name": "HID++", "version": "HID++ 4.2" } },
            "device_type": "Mouse",
            "slot": null,
            "path": "/dev/hidraw0",
            "warning": null
        }"#;
        let device: HidDevice = serde_json::from_str(json).expect("deserialize legacy HidDevice");
        assert!(!device.configurable);
    }

    #[test]
    fn test_hid_device_configurable_round_trip() {
        let device = HidDevice {
            id: "046d:c08b@hidraw0".to_owned(),
            manufacturer: "Logitech".to_owned(),
            model: "G502".to_owned(),
            vendor_id: 0x046d,
            product_id: 0xc08b,
            protocol: DeviceProtocol::Vendor {
                name: "HID++".to_owned(),
                version: Some("HID++ 4.2".to_owned()),
            },
            device_type: Some(DeviceType::Mouse),
            slot: None,
            path: "/dev/hidraw0".to_owned(),
            warning: None,
            configurable: true,
        };
        let json = serde_json::to_string(&device).expect("serialize HidDevice");
        let decoded: HidDevice = serde_json::from_str(&json).expect("deserialize HidDevice");
        assert!(decoded.configurable);
        assert_eq!(decoded, device);
    }
}
