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
