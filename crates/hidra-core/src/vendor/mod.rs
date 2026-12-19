pub mod eightbitdo;
pub mod logitech;

use crate::backend::HidBackend;
use crate::capabilities::InspectionDetails;
use crate::model::{HidDevice, NonHidDevice, PhysicalDeviceGroup, UsbNonHidInfo};
use crate::session::{ButtonInfo, ConfigChange, DeviceSnapshot, SessionError};

/// Result returned by [`VendorDriver::capture_snapshot`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VendorSessionSnapshot {
    pub details: InspectionDetails,
    pub snapshot: DeviceSnapshot,
    pub buttons: Vec<ButtonInfo>,
}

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

    #[test]
    fn registry_write_hooks_return_unsupported_by_default_and_delegate_to_supporting_driver() {
        use crate::backend::{DiscoveryError, HidTransport, TransportError};
        use crate::capabilities::{DeviceCapability, DeviceTelemetry, ProfileMode};
        use crate::session::{SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot};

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

        struct DefaultWriteDriver;
        impl VendorDriver for DefaultWriteDriver {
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

        struct SupportingWriteDriver;
        impl VendorDriver for SupportingWriteDriver {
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
            fn list_buttons(
                &self,
                _device: &HidDevice,
                _group: &PhysicalDeviceGroup,
                _backend: &dyn HidBackend,
            ) -> Result<Vec<ButtonInfo>, SessionError> {
                Ok(vec![ButtonInfo {
                    cid: 0x0053,
                    name: Some("back".to_string()),
                    task_id: Some(0x003e),
                    remappable: true,
                    group: 1,
                    group_mask: 1,
                    reporting_flags: 0,
                    remapped_to: None,
                }])
            }
            fn capture_snapshot(
                &self,
                device: &HidDevice,
                _group: &PhysicalDeviceGroup,
                _backend: &dyn HidBackend,
            ) -> Result<VendorSessionSnapshot, SessionError> {
                Ok(VendorSessionSnapshot {
                    details: InspectionDetails {
                        capabilities: vec![DeviceCapability::ButtonMapping],
                        telemetry: DeviceTelemetry::default(),
                        warnings: vec![],
                    },
                    snapshot: DeviceSnapshot {
                        schema_version: SNAPSHOT_SCHEMA_VERSION,
                        device_id: device.id.clone(),
                        vendor_id: device.vendor_id,
                        product_id: device.product_id,
                        manufacturer: device.manufacturer.clone(),
                        model: device.model.clone(),
                        captured_at: "2026-12-19T13:40:12.481Z".to_string(),
                        structured: StructuredSnapshot {
                            profile_mode: Some(ProfileMode::Host),
                            ..Default::default()
                        },
                        vendor_blob: None,
                    },
                    buttons: vec![],
                })
            }
            fn apply_changes(
                &self,
                _device: &HidDevice,
                _group: &PhysicalDeviceGroup,
                changes: &[ConfigChange],
                _backend: &dyn HidBackend,
            ) -> Result<Vec<String>, SessionError> {
                Ok(vec![format!("applied {}", changes.len())])
            }
            fn restore_snapshot(
                &self,
                _device: &HidDevice,
                _group: &PhysicalDeviceGroup,
                snapshot: &DeviceSnapshot,
                _backend: &dyn HidBackend,
            ) -> Result<Vec<String>, SessionError> {
                Ok(vec![format!("restored {}", snapshot.device_id)])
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
        let sample_snapshot = DeviceSnapshot {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            device_id: "1111:0001@usb-1".into(),
            vendor_id: 0x1111,
            product_id: 0x0001,
            manufacturer: "Acme".into(),
            model: "Default".into(),
            captured_at: "2026-12-19T13:40:12.481Z".into(),
            structured: StructuredSnapshot::default(),
            vendor_blob: None,
        };
        let changes = [ConfigChange::SetDpi { dpi: 800 }];

        let default_driver = DefaultWriteDriver;
        assert_eq!(
            default_driver.list_buttons(&device_default, &group_default, &DummyBackend),
            Err(SessionError::UnsupportedDevice {
                id: "1111:0001@usb-1".into()
            })
        );
        assert_eq!(
            default_driver.capture_snapshot(&device_default, &group_default, &DummyBackend),
            Err(SessionError::UnsupportedDevice {
                id: "1111:0001@usb-1".into()
            })
        );
        assert_eq!(
            default_driver.apply_changes(&device_default, &group_default, &changes, &DummyBackend),
            Err(SessionError::UnsupportedDevice {
                id: "1111:0001@usb-1".into()
            })
        );
        assert_eq!(
            default_driver.restore_snapshot(
                &device_default,
                &group_default,
                &sample_snapshot,
                &DummyBackend,
            ),
            Err(SessionError::UnsupportedDevice {
                id: "1111:0001@usb-1".into()
            })
        );

        let registry = VendorRegistry::new(vec![
            Box::new(DefaultWriteDriver),
            Box::new(SupportingWriteDriver),
        ]);

        assert_eq!(
            registry.list_buttons(&device_default, &group_default, &DummyBackend),
            Err(SessionError::UnsupportedDevice {
                id: "1111:0001@usb-1".into()
            })
        );
        assert_eq!(
            registry.capture_snapshot(&device_default, &group_default, &DummyBackend),
            Err(SessionError::UnsupportedDevice {
                id: "1111:0001@usb-1".into()
            })
        );
        assert_eq!(
            registry.apply_changes(&device_default, &group_default, &changes, &DummyBackend),
            Err(SessionError::UnsupportedDevice {
                id: "1111:0001@usb-1".into()
            })
        );
        assert_eq!(
            registry.restore_snapshot(
                &device_default,
                &group_default,
                &sample_snapshot,
                &DummyBackend,
            ),
            Err(SessionError::UnsupportedDevice {
                id: "1111:0001@usb-1".into()
            })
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
        let buttons = registry
            .list_buttons(&device_supported, &group_supported, &DummyBackend)
            .expect("expected buttons from supporting driver");
        assert_eq!(buttons.len(), 1);
        assert_eq!(buttons[0].cid, 0x0053);

        let captured = registry
            .capture_snapshot(&device_supported, &group_supported, &DummyBackend)
            .expect("expected snapshot from supporting driver");
        assert_eq!(captured.snapshot.device_id, "2222:0001@usb-1");
        assert_eq!(
            captured.details.capabilities,
            vec![DeviceCapability::ButtonMapping]
        );

        assert_eq!(
            registry.apply_changes(&device_supported, &group_supported, &changes, &DummyBackend),
            Ok(vec!["applied 1".to_string()])
        );
        assert_eq!(
            registry.restore_snapshot(
                &device_supported,
                &group_supported,
                &captured.snapshot,
                &DummyBackend,
            ),
            Ok(vec!["restored 2222:0001@usb-1".to_string()])
        );
    }
}
