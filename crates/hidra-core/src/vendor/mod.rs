pub mod eightbitdo;
pub mod logitech;

use crate::backend::HidBackend;
use crate::capabilities::InspectionDetails;
use crate::model::{HidDevice, NonHidDevice, PhysicalDeviceGroup, UsbNonHidInfo};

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
}

impl Default for VendorRegistry {
    fn default() -> Self {
        Self::new(vec![
            Box::new(logitech::LogitechDriver),
            Box::new(eightbitdo::EightBitDoDriver),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DeviceProtocol, DeviceType, GENERIC_NON_HID_STATUS};

    #[test]
    fn registry_resolve_non_hid_delegates_to_first_matching_driver() {
        let registry = VendorRegistry::default();
        let info = UsbNonHidInfo {
            physical_key: "1-2".into(),
            path: "/sys/bus/usb/devices/1-2".into(),
            vendor_id: eightbitdo::EIGHTBITDO_VENDOR_ID,
            product_id: 0x3106,
            bcd_device: None,
            serial_number: None,
            manufacturer: Some("Microsoft".into()),
            product: Some("Controller".into()),
            protocol: DeviceProtocol::XInput,
        };
        let resolved = registry
            .resolve_non_hid(&info)
            .expect("expected 8BitDo driver in default registry to resolve");
        assert_eq!(resolved.manufacturer, "8BitDo");
        assert_eq!(resolved.model, "Ultimate 2.4G");
        assert_eq!(resolved.device_type, Some(DeviceType::Gamepad));
        assert_eq!(resolved.status, GENERIC_NON_HID_STATUS);

        let microsoft_info = UsbNonHidInfo {
            vendor_id: 0x045e,
            product_id: 0x028e,
            ..info
        };
        assert!(registry.resolve_non_hid(&microsoft_info).is_none());
    }

    #[test]
    fn registry_inspect_delegates_to_first_supporting_driver_returning_some() {
        use crate::backend::DiscoveryError;
        use crate::backend::HidTransport;
        use crate::backend::TransportError;
        use crate::capabilities::{DeviceCapability, DeviceTelemetry, InspectionDetails};

        struct DummyBackend;
        impl HidBackend for DummyBackend {
            fn enumerate(&self) -> Result<Vec<crate::model::HidInterfaceInfo>, DiscoveryError> {
                unreachable!()
            }
            fn physical_key(&self, _iface: &crate::model::HidInterfaceInfo) -> Option<String> {
                None
            }
            fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
                unreachable!()
            }
        }

        struct DefaultInspectDriver;
        impl VendorDriver for DefaultInspectDriver {
            fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
                group.vendor_id == 0x1111
            }
            fn probe(
                &self,
                _group: &PhysicalDeviceGroup,
                _backend: &dyn HidBackend,
            ) -> Option<Vec<HidDevice>> {
                None
            }
        }

        struct DecliningInspectDriver;
        impl VendorDriver for DecliningInspectDriver {
            fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
                group.vendor_id == 0x2222
            }
            fn probe(
                &self,
                _group: &PhysicalDeviceGroup,
                _backend: &dyn HidBackend,
            ) -> Option<Vec<HidDevice>> {
                None
            }
            fn inspect(
                &self,
                _device: &HidDevice,
                _group: &PhysicalDeviceGroup,
                _backend: &dyn HidBackend,
            ) -> Option<InspectionDetails> {
                None
            }
        }

        struct SupportingInspectDriver;
        impl VendorDriver for SupportingInspectDriver {
            fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
                group.vendor_id == 0x2222
            }
            fn probe(
                &self,
                _group: &PhysicalDeviceGroup,
                _backend: &dyn HidBackend,
            ) -> Option<Vec<HidDevice>> {
                None
            }
            fn inspect(
                &self,
                _device: &HidDevice,
                _group: &PhysicalDeviceGroup,
                _backend: &dyn HidBackend,
            ) -> Option<InspectionDetails> {
                Some(InspectionDetails {
                    capabilities: vec![DeviceCapability::Battery],
                    telemetry: DeviceTelemetry::default(),
                    warnings: vec![],
                })
            }
        }

        let group_default = PhysicalDeviceGroup {
            physical_key: "usb-1".into(),
            vendor_id: 0x1111,
            product_id: 0x0001,
            manufacturer: None,
            product: None,
            interfaces: vec![],
        };
        let device_default = HidDevice {
            id: "1111:0001@usb-1".into(),
            manufacturer: "Acme".into(),
            model: "Default".into(),
            vendor_id: 0x1111,
            product_id: 0x0001,
            protocol: DeviceProtocol::UsbHid,
            device_type: None,
            slot: None,
            path: "/dev/hidraw0".into(),
            warning: None,
        };

        assert!(
            DefaultInspectDriver
                .inspect(&device_default, &group_default, &DummyBackend)
                .is_none()
        );

        let registry = VendorRegistry::new(vec![
            Box::new(DefaultInspectDriver),
            Box::new(DecliningInspectDriver),
            Box::new(SupportingInspectDriver),
        ]);

        assert!(
            registry
                .inspect(&device_default, &group_default, &DummyBackend)
                .is_none()
        );

        let group_supported = PhysicalDeviceGroup {
            vendor_id: 0x2222,
            ..group_default
        };
        let device_supported = HidDevice {
            id: "2222:0001@usb-1".into(),
            vendor_id: 0x2222,
            ..device_default
        };
        let details = registry
            .inspect(&device_supported, &group_supported, &DummyBackend)
            .expect("expected supporting driver to return InspectionDetails");
        assert_eq!(details.capabilities, vec![DeviceCapability::Battery]);
    }
}
