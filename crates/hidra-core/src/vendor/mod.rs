pub mod eightbitdo;
pub mod logitech;

use crate::backend::HidBackend;
use crate::backup::DeviceSnapshot;
use crate::capabilities::{DeviceEvent, DpiStageConfig, InspectionDetails};
use crate::model::{HidDevice, NonHidDevice, PhysicalDeviceGroup, UsbNonHidInfo};
use crate::session::{ButtonInfo, ConfigChange, SessionError};

/// Result returned by [`VendorDriver::capture_snapshot`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorSessionSnapshot {
    pub details: InspectionDetails,
    pub snapshot: DeviceSnapshot,
    pub buttons: Vec<ButtonInfo>,
}

/// Read-only event listener bound to an independently opened device transport.
pub trait DeviceEventStream {
    /// Waits up to `timeout_ms` for the next device event.
    /// Returns `Ok(None)` on timeout or when an unrelated HID report was ignored.
    fn next_event(&mut self, timeout_ms: i32) -> Result<Option<DeviceEvent>, SessionError>;
}

/// Active event subscription returned by [`crate::session::open_device_event_stream_with`].
pub struct EventSubscription {
    pub device_id: String,
    pub stream: Box<dyn DeviceEventStream>,
}

/// Result returned by [`VendorDriver::save_onboard_profile`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorOnboardSave {
    pub slot: u8,
    pub notes: Vec<String>,
}

/// Vendor-specific protocol driver that can enrich a physical HID device group.
pub trait VendorDriver: Send + Sync {
    /// Returns `true` if this driver can handle the given physical device group.
    fn supports(&self, group: &PhysicalDeviceGroup) -> bool;

    /// Returns `true` if this driver supports writing configuration changes to `device`.
    fn supports_configuration(&self, _device: &HidDevice) -> bool {
        false
    }

    /// Returns a canonical vendor name for a known USB Vendor ID, if recognized by this driver.
    fn vendor_name(&self, _vendor_id: u16) -> Option<&'static str> {
        None
    }

    /// Probes the device group via `backend` and returns resolved logical devices.
    ///
    /// Returning `None` declines handling and allows fallback to generic USB/HID.
    fn probe(
        &self,
        group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Option<Vec<HidDevice>>;

    /// Resolves a read-only non-HID device (such as an XInput controller) into vendor-enriched metadata.
    ///
    /// Returning `None` declines handling and allows fallback to generic USB metadata.
    fn resolve_non_hid(&self, _info: &UsbNonHidInfo) -> Option<NonHidDevice> {
        None
    }

    /// Inspects capabilities and read-only telemetry for a previously probed device.
    ///
    /// Returning `None` indicates this driver does not provide inspection details.
    fn inspect(
        &self,
        _device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _backend: &dyn HidBackend,
    ) -> Option<InspectionDetails> {
        None
    }

    /// Lists controls/buttons exposed by `device` for inspection and remapping.
    fn list_buttons(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _backend: &dyn HidBackend,
    ) -> Result<Vec<ButtonInfo>, SessionError> {
        Err(SessionError::UnsupportedDevice {
            id: device.id.clone(),
        })
    }

    /// Captures inspection details, current configuration snapshot, and button metadata.
    fn capture_snapshot(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _backend: &dyn HidBackend,
    ) -> Result<VendorSessionSnapshot, SessionError> {
        Err(SessionError::UnsupportedDevice {
            id: device.id.clone(),
        })
    }

    /// Applies validated configuration changes to `device` and returns optional advisory notes.
    fn apply_changes(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _changes: &[ConfigChange],
        _backend: &dyn HidBackend,
    ) -> Result<Vec<String>, SessionError> {
        Err(SessionError::UnsupportedDevice {
            id: device.id.clone(),
        })
    }

    /// Restores `device` configuration from `snapshot` and returns optional advisory notes.
    fn restore_snapshot(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _snapshot: &DeviceSnapshot,
        _backend: &dyn HidBackend,
    ) -> Result<Vec<String>, SessionError> {
        Err(SessionError::UnsupportedDevice {
            id: device.id.clone(),
        })
    }

    /// Saves the active runtime configuration of `device` into its onboard memory.
    /// When `slot` is `None`, the device's currently active onboard profile slot is used.
    /// When `dpi_stages` is `Some`, the DPI stage configuration is written alongside the profile.
    fn save_onboard_profile(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _slot: Option<u8>,
        _dpi_stages: Option<&DpiStageConfig>,
        _backend: &dyn HidBackend,
    ) -> Result<VendorOnboardSave, SessionError> {
        Err(SessionError::UnsupportedDevice {
            id: device.id.clone(),
        })
    }

    /// Opens an independent read-only event stream for unsolicited device notifications.
    fn open_event_stream(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _backend: &dyn HidBackend,
    ) -> Result<Box<dyn DeviceEventStream>, SessionError> {
        Err(SessionError::UnsupportedDevice {
            id: device.id.clone(),
        })
    }
}

/// Registry of vendor-specific HID protocol drivers.
pub struct VendorRegistry {
    drivers: Vec<Box<dyn VendorDriver>>,
}

impl VendorRegistry {
    /// Creates a registry containing the supplied vendor drivers in priority order.
    pub fn new(drivers: Vec<Box<dyn VendorDriver>>) -> Self {
        Self { drivers }
    }

    /// Appends a vendor driver to the registry.
    pub fn register(&mut self, driver: Box<dyn VendorDriver>) {
        self.drivers.push(driver);
    }

    /// Returns `true` if any supporting driver reports that `device` is configurable.
    pub fn supports_configuration(
        &self,
        device: &HidDevice,
        group: &PhysicalDeviceGroup,
    ) -> bool {
        self.drivers
            .iter()
            .any(|driver| driver.supports(group) && driver.supports_configuration(device))
    }

    /// Resolves a canonical vendor name from registered drivers for the given USB Vendor ID.
    pub fn vendor_name(&self, vendor_id: u16) -> Option<&'static str> {
        self.drivers
            .iter()
            .find_map(|driver| driver.vendor_name(vendor_id))
    }

    /// Probes `group` with the first supporting driver that produces resolved devices.
    pub fn probe(
        &self,
        group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Option<Vec<HidDevice>> {
        for driver in &self.drivers {
            if driver.supports(group)
                && let Some(devices) = driver.probe(group, backend)
            {
                return Some(devices);
            }
        }
        None
    }

    /// Resolves a non-HID USB device using the first registered driver that claims it.
    pub fn resolve_non_hid(&self, info: &UsbNonHidInfo) -> Option<NonHidDevice> {
        self.drivers
            .iter()
            .find_map(|driver| driver.resolve_non_hid(info))
    }

    /// Inspects `device` using the first supporting driver that returns inspection details.
    pub fn inspect(
        &self,
        device: &HidDevice,
        group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Option<InspectionDetails> {
        for driver in &self.drivers {
            if driver.supports(group)
                && let Some(details) = driver.inspect(device, group, backend)
            {
                return Some(details);
            }
        }
        None
    }

    /// Lists buttons for `device` using the first supporting driver that handles it.
    pub fn list_buttons(
        &self,
        device: &HidDevice,
        group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Result<Vec<ButtonInfo>, SessionError> {
        for driver in &self.drivers {
            if driver.supports(group) {
                match driver.list_buttons(device, group, backend) {
                    Err(SessionError::UnsupportedDevice { .. }) => continue,
                    other => return other,
                }
            }
        }
        Err(SessionError::UnsupportedDevice {
            id: device.id.clone(),
        })
    }

    /// Captures a session snapshot for `device` using the first supporting driver that handles it.
    pub fn capture_snapshot(
        &self,
        device: &HidDevice,
        group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Result<VendorSessionSnapshot, SessionError> {
        for driver in &self.drivers {
            if driver.supports(group) {
                match driver.capture_snapshot(device, group, backend) {
                    Err(SessionError::UnsupportedDevice { .. }) => continue,
                    other => return other,
                }
            }
        }
        Err(SessionError::UnsupportedDevice {
            id: device.id.clone(),
        })
    }

    /// Applies configuration changes to `device` using the first supporting driver that handles it.
    pub fn apply_changes(
        &self,
        device: &HidDevice,
        group: &PhysicalDeviceGroup,
        changes: &[ConfigChange],
        backend: &dyn HidBackend,
    ) -> Result<Vec<String>, SessionError> {
        for driver in &self.drivers {
            if driver.supports(group) {
                match driver.apply_changes(device, group, changes, backend) {
                    Err(SessionError::UnsupportedDevice { .. }) => continue,
                    other => return other,
                }
            }
        }
        Err(SessionError::UnsupportedDevice {
            id: device.id.clone(),
        })
    }

    /// Restores a snapshot for `device` using the first supporting driver that handles it.
    pub fn restore_snapshot(
        &self,
        device: &HidDevice,
        group: &PhysicalDeviceGroup,
        snapshot: &DeviceSnapshot,
        backend: &dyn HidBackend,
    ) -> Result<Vec<String>, SessionError> {
        for driver in &self.drivers {
            if driver.supports(group) {
                match driver.restore_snapshot(device, group, snapshot, backend) {
                    Err(SessionError::UnsupportedDevice { .. }) => continue,
                    other => return other,
                }
            }
        }
        Err(SessionError::UnsupportedDevice {
            id: device.id.clone(),
        })
    }

    /// Saves the active runtime configuration of `device` to onboard memory using the first
    /// supporting driver that handles it.
    pub fn save_onboard_profile(
        &self,
        device: &HidDevice,
        group: &PhysicalDeviceGroup,
        slot: Option<u8>,
        dpi_stages: Option<&DpiStageConfig>,
        backend: &dyn HidBackend,
    ) -> Result<VendorOnboardSave, SessionError> {
        for driver in &self.drivers {
            if driver.supports(group) {
                match driver.save_onboard_profile(device, group, slot, dpi_stages, backend) {
                    Err(SessionError::UnsupportedDevice { .. }) => continue,
                    other => return other,
                }
            }
        }
        Err(SessionError::UnsupportedDevice {
            id: device.id.clone(),
        })
    }

    /// Opens an independent read-only event stream using the first supporting driver.
    pub fn open_event_stream(
        &self,
        device: &HidDevice,
        group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Result<Box<dyn DeviceEventStream>, SessionError> {
        for driver in &self.drivers {
            if driver.supports(group) {
                match driver.open_event_stream(device, group, backend) {
                    Err(SessionError::UnsupportedDevice { .. }) => continue,
                    other => return other,
                }
            }
        }
        Err(SessionError::UnsupportedDevice {
            id: device.id.clone(),
        })
    }
}

impl Default for VendorRegistry {
    fn default() -> Self {
        Self::new(vec![
            Box::new(logitech::LogitechDriver),
            Box::new(eightbitdo::EightBitDoDriver),
        ])
    }
}
