use serde::Serialize;

/// USB Vendor ID for Logitech devices.
pub const LOGITECH_VENDOR_ID: u16 = 0x046d;

/// USB Vendor ID for ASTRO Gaming devices.
pub const ASTRO_VENDOR_ID: u16 = 0x9886;

/// Raw HID interface metadata discovered from OS enumeration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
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

/// Communication protocol supported by a discovered physical device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum DeviceProtocol {
    Hidpp20 { major: u8, minor: u8 },
    UsbHid,
}

/// HID++ 2.0 device type reported by feature `0x0005` (`DeviceTypeAndName`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum HidppDeviceType {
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

/// Non-fatal warning encountered while probing a device for HID++ 2.0 details.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum HidppWarning {
    PermissionDenied,
    NoRespondingDevices,
    ProbeTimeout,
    ProtocolError(String),
}

/// User-facing representation of a logical HID device or wireless receiver slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HidDevice {
    pub manufacturer: String,
    pub model: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub protocol: DeviceProtocol,
    pub device_type: Option<HidppDeviceType>,
    pub hidpp_slot: Option<u8>,
    pub path: String,
    pub warning: Option<HidppWarning>,
}

/// Multiple OS HID interfaces belonging to the same physical hardware device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PhysicalDeviceGroup {
    pub physical_key: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub interfaces: Vec<HidInterfaceInfo>,
}

/// Returns a canonical human-readable vendor name for known USB Vendor IDs.
pub fn known_vendor_name(vid: u16) -> Option<&'static str> {
    match vid {
        LOGITECH_VENDOR_ID => Some("Logitech"),
        ASTRO_VENDOR_ID => Some("ASTRO Gaming"),
        _ => None,
    }
}
