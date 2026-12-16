pub mod eightbitdo;
pub mod logitech;

use crate::backend::HidBackend;
use crate::model::{HidDevice, PhysicalDeviceGroup};

/// Vendor-specific protocol driver that can enrich a physical HID device group.
pub trait VendorDriver: Send + Sync {
    /// Returns `true` if this driver can handle the given physical device group.
    fn supports(&self, group: &PhysicalDeviceGroup) -> bool;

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
}

impl Default for VendorRegistry {
    fn default() -> Self {
        Self::new(vec![
            Box::new(logitech::LogitechDriver),
            Box::new(eightbitdo::EightBitDoDriver),
        ])
    }
}
