use hidra_core::backend::{DiscoveryError, HidBackend, HidTransport, TransportError};
use hidra_core::backup::{DeviceSnapshot, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot};
use hidra_core::capabilities::{DeviceCapability, DeviceTelemetry, InspectionDetails, ProfileMode};
use hidra_core::model::{
    DeviceProtocol, DeviceType, GENERIC_NON_HID_STATUS, HidDevice, HidInterfaceInfo,
    PhysicalDeviceGroup, UsbNonHidInfo,
};
use hidra_core::session::{ButtonInfo, ConfigChange, SessionError};
use hidra_core::vendor::eightbitdo::EIGHTBITDO_VENDOR_ID;
use hidra_core::vendor::{VendorDriver, VendorRegistry, VendorSessionSnapshot};

struct DummyBackend;

impl HidBackend for DummyBackend {
    fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
        unreachable!()
    }

    fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
        None
    }

    fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
        unreachable!()
    }
}

#[test]
fn registry_resolve_non_hid_delegates_to_first_matching_driver() {
    let registry = VendorRegistry::default();
    let info = UsbNonHidInfo {
        physical_key: "1-2".into(),
        path: "/sys/bus/usb/devices/1-2".into(),
        vendor_id: EIGHTBITDO_VENDOR_ID,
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
        configurable: false,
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
        configurable: false,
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
