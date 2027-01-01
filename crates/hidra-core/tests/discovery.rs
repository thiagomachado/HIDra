mod common;

use std::collections::HashMap;
use std::path::Path;

use common::{
    StubHidBackend, StubNonHidBackend, TempTestDir, hidpp_device_packets,
    hidpp_device_packets_with_type,
};
use hidra_core::backend::{
    DiscoveryError, HidBackend, HidTransport, NoopNonHidBackend, SysfsUsbBackend, TransportError,
};
use hidra_core::discovery::{discover_devices_with, discover_devices_with_backends};
use hidra_core::model::{
    DeviceProtocol, DeviceType, GENERIC_NON_HID_STATUS, HidDevice, HidInterfaceInfo,
    PhysicalDeviceGroup, ProbeWarning, UsbNonHidInfo,
};
use hidra_core::vendor::{VendorDriver, VendorRegistry};

fn write_xinput_sysfs_device(
    bus: &Path,
    dev_name: &str,
    vid: &str,
    pid: &str,
    bcd_device: Option<&str>,
    manufacturer: Option<&str>,
    product: Option<&str>,
) {
    let dev_dir = bus.join(dev_name);
    let iface_dir = bus.join(format!("{dev_name}:1.0"));
    std::fs::create_dir_all(&dev_dir).unwrap();
    std::fs::create_dir_all(&iface_dir).unwrap();
    std::fs::write(dev_dir.join("idVendor"), format!("{vid}\n")).unwrap();
    std::fs::write(dev_dir.join("idProduct"), format!("{pid}\n")).unwrap();
    if let Some(bcd) = bcd_device {
        std::fs::write(dev_dir.join("bcdDevice"), format!("{bcd}\n")).unwrap();
    }
    if let Some(mfg) = manufacturer {
        std::fs::write(dev_dir.join("manufacturer"), format!("{mfg}\n")).unwrap();
    }
    if let Some(prod) = product {
        std::fs::write(dev_dir.join("product"), format!("{prod}\n")).unwrap();
    }
    std::fs::write(iface_dir.join("bInterfaceClass"), "ff\n").unwrap();
    std::fs::write(iface_dir.join("bInterfaceSubClass"), "5d\n").unwrap();
    std::fs::write(iface_dir.join("bInterfaceProtocol"), "01\n").unwrap();
}

#[test]
fn falls_back_to_usb_hid_with_warning_on_permission_denied() {
    let backend = StubHidBackend {
        interfaces: vec![HidInterfaceInfo {
            path: "/dev/hidraw4".into(),
            vendor_id: 0x046d,
            product_id: 0xc547,
            serial_number: None,
            manufacturer: Some("Logitech".into()),
            product: Some("USB Receiver".into()),
            usage_page: 0xff00,
            usage: 0x0002,
            interface_number: 2,
        }],
        keys: HashMap::from([("/dev/hidraw4".into(), "usb-2.3".into())]),
        opens: HashMap::from([("/dev/hidraw4".into(), Err(TransportError::PermissionDenied))]),
    };

    let result = discover_devices_with_backends(&backend, &NoopNonHidBackend).unwrap();
    assert!(result.non_hid.is_empty());
    let devices = result.hid;
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].manufacturer, "Logitech");
    assert_eq!(devices[0].model, "USB Receiver");
    assert_eq!(devices[0].protocol, DeviceProtocol::UsbHid);
    assert_eq!(devices[0].warning, Some(ProbeWarning::PermissionDenied));
}

#[test]
fn keeps_receiver_usb_fallback_when_all_paired_devices_are_asleep() {
    let backend = StubHidBackend {
        interfaces: vec![HidInterfaceInfo {
            path: "/dev/hidraw4".into(),
            vendor_id: 0x046d,
            product_id: 0xc547,
            serial_number: None,
            manufacturer: Some("Logitech".into()),
            product: Some("USB Receiver".into()),
            usage_page: 0xff00,
            usage: 0x0002,
            interface_number: 2,
        }],
        keys: HashMap::from([("/dev/hidraw4".into(), "usb-2.3".into())]),
        opens: HashMap::from([("/dev/hidraw4".into(), Ok(vec![]))]), // all slots timeout
    };

    let result = discover_devices_with_backends(&backend, &NoopNonHidBackend).unwrap();
    assert!(result.non_hid.is_empty());
    let devices = result.hid;
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].model, "USB Receiver");
    assert_eq!(devices[0].protocol, DeviceProtocol::UsbHid);
    assert_eq!(devices[0].warning, Some(ProbeWarning::NoRespondingDevices));
}

#[test]
fn enriches_direct_hidpp_device_and_receiver_with_multiple_paired_slots() {
    let mut receiver_pkts = hidpp_device_packets(1, 4, 5, "PRO X SUPERLIGHT 2");
    receiver_pkts.extend(hidpp_device_packets_with_type(2, 4, 2, "G915", 0));

    let direct_pkts = hidpp_device_packets(0xff, 4, 2, "G502 HERO");

    let backend = StubHidBackend {
        interfaces: vec![
            HidInterfaceInfo {
                path: "/dev/hidraw1".into(),
                vendor_id: 0x046d,
                product_id: 0xc547,
                serial_number: None,
                manufacturer: None,
                product: Some("USB Receiver".into()),
                usage_page: 0x0001,
                usage: 0x0002,
                interface_number: 0,
            },
            HidInterfaceInfo {
                path: "/dev/hidraw2".into(),
                vendor_id: 0x046d,
                product_id: 0xc547,
                serial_number: None,
                manufacturer: None,
                product: Some("USB Receiver".into()),
                usage_page: 0xff00,
                usage: 0x0002,
                interface_number: 2,
            },
            HidInterfaceInfo {
                path: "/dev/hidraw3".into(),
                vendor_id: 0x046d,
                product_id: 0xc08b,
                serial_number: Some("ABC".into()),
                manufacturer: Some("Logitech".into()),
                product: Some("G502 HERO Gaming Mouse".into()),
                usage_page: 0xff00,
                usage: 0x0001,
                interface_number: 1,
            },
        ],
        keys: HashMap::from([
            ("/dev/hidraw1".into(), "usb-1".into()),
            ("/dev/hidraw2".into(), "usb-1".into()),
            ("/dev/hidraw3".into(), "usb-2".into()),
        ]),
        opens: HashMap::from([
            ("/dev/hidraw2".into(), Ok(receiver_pkts)),
            ("/dev/hidraw3".into(), Ok(direct_pkts)),
        ]),
    };

    let result = discover_devices_with_backends(&backend, &NoopNonHidBackend).unwrap();
    assert!(result.non_hid.is_empty());
    let devices = result.hid;
    assert_eq!(devices.len(), 3);

    assert_eq!(devices[0].manufacturer, "Logitech");
    assert_eq!(devices[0].model, "PRO X SUPERLIGHT 2");
    assert_eq!(
        devices[0].protocol,
        DeviceProtocol::Vendor {
            name: "HID++ 2.0".into(),
            version: Some("HID++ 4.5".into()),
        }
    );
    assert_eq!(devices[0].device_type, Some(DeviceType::Mouse));
    assert_eq!(devices[0].slot, Some(1));
    assert_eq!(devices[0].path, "/dev/hidraw2");
    assert_eq!(devices[0].warning, None);

    assert_eq!(devices[1].model, "G915");
    assert_eq!(devices[1].device_type, Some(DeviceType::Keyboard));
    assert_eq!(devices[1].slot, Some(2));
    assert_eq!(devices[1].path, "/dev/hidraw2");

    assert_eq!(devices[2].model, "G502 HERO");
    assert_eq!(devices[2].slot, Some(0xff));
    assert_eq!(devices[2].path, "/dev/hidraw3");
}

#[test]
fn emits_usb_hid_without_warning_for_non_hidpp_and_unknown_devices() {
    let backend = StubHidBackend {
        interfaces: vec![
            HidInterfaceInfo {
                path: "/dev/hidraw0".into(),
                vendor_id: 0x9886,
                product_id: 0x004f,
                serial_number: None,
                manufacturer: Some("ASTRO Gaming".into()),
                product: Some("ASTRO A30".into()),
                usage_page: 0xff00,
                usage: 0x0002,
                interface_number: 0,
            },
            HidInterfaceInfo {
                path: "/dev/hidraw9".into(),
                vendor_id: 0x1234,
                product_id: 0x5678,
                serial_number: None,
                manufacturer: None,
                product: None,
                usage_page: 0x0001,
                usage: 0x0006,
                interface_number: 0,
            },
        ],
        keys: HashMap::new(),
        opens: HashMap::new(),
    };

    let result = discover_devices_with_backends(&backend, &NoopNonHidBackend).unwrap();
    assert!(result.non_hid.is_empty());
    let devices = result.hid;
    assert_eq!(devices.len(), 2);

    assert_eq!(devices[0].manufacturer, "ASTRO Gaming");
    assert_eq!(devices[0].model, "ASTRO A30");
    assert_eq!(devices[0].protocol, DeviceProtocol::UsbHid);
    assert_eq!(devices[0].device_type, None);
    assert_eq!(devices[0].slot, None);
    assert_eq!(devices[0].path, "/dev/hidraw0");
    assert_eq!(devices[0].warning, None);

    assert_eq!(devices[1].manufacturer, "Unknown");
    assert_eq!(devices[1].model, "Unknown Device");
    assert_eq!(devices[1].protocol, DeviceProtocol::UsbHid);
    assert_eq!(devices[1].warning, None);
}

#[test]
fn maps_timeout_and_io_errors_to_warnings_and_propagates_enumeration_failure() {
    let backend = StubHidBackend {
        interfaces: vec![
            HidInterfaceInfo {
                path: "/dev/hidraw4".into(),
                vendor_id: 0x046d,
                product_id: 0xc092,
                serial_number: None,
                manufacturer: None,
                product: Some("G203".into()),
                usage_page: 0xff00,
                usage: 0x0001,
                interface_number: 1,
            },
            HidInterfaceInfo {
                path: "/dev/hidraw5".into(),
                vendor_id: 0x046d,
                product_id: 0xc093,
                serial_number: None,
                manufacturer: None,
                product: Some("G305".into()),
                usage_page: 0xff00,
                usage: 0x0001,
                interface_number: 1,
            },
        ],
        keys: HashMap::new(),
        opens: HashMap::from([
            ("/dev/hidraw4".into(), Err(TransportError::Timeout)),
            (
                "/dev/hidraw5".into(),
                Err(TransportError::Io("device vanished".into())),
            ),
        ]),
    };

    let result = discover_devices_with_backends(&backend, &NoopNonHidBackend).unwrap();
    assert!(result.non_hid.is_empty());
    let devices = result.hid;
    assert_eq!(devices.len(), 2);
    assert_eq!(devices[0].warning, Some(ProbeWarning::ProbeTimeout));
    assert_eq!(
        devices[1].warning,
        Some(ProbeWarning::ProtocolError("device vanished".into()))
    );

    struct FailingBackend;
    impl HidBackend for FailingBackend {
        fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
            Err(DiscoveryError::EnumerationFailed("udev down".into()))
        }
        fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
            None
        }
        fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
            unreachable!()
        }
    }

    assert_eq!(
        discover_devices_with_backends(&FailingBackend, &NoopNonHidBackend),
        Err(DiscoveryError::EnumerationFailed("udev down".into()))
    );
}

#[test]
fn supports_custom_vendor_driver_and_falls_back_when_probe_returns_none() {
    struct FakeVendorDriver;
    impl VendorDriver for FakeVendorDriver {
        fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
            group.vendor_id == 0xfeed
        }
        fn vendor_name(&self, vendor_id: u16) -> Option<&'static str> {
            if vendor_id == 0xfeed {
                Some("FeedCorp")
            } else {
                None
            }
        }
        fn probe(
            &self,
            group: &PhysicalDeviceGroup,
            _backend: &dyn HidBackend,
        ) -> Option<Vec<HidDevice>> {
            Some(vec![HidDevice {
                id: String::new(),
                manufacturer: "FeedCorp".into(),
                model: "FeedPad Pro".into(),
                vendor_id: group.vendor_id,
                product_id: group.product_id,
                protocol: DeviceProtocol::Vendor {
                    name: "FeedProto".into(),
                    version: Some("FeedProto 1.2".into()),
                },
                device_type: Some(DeviceType::Gamepad),
                slot: Some(1),
                path: group.interfaces[0].path.clone(),
                warning: None,
                configurable: false,
            }])
        }
    }

    struct DecliningDriver;
    impl VendorDriver for DecliningDriver {
        fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
            group.vendor_id == 0xbeef
        }
        fn vendor_name(&self, vendor_id: u16) -> Option<&'static str> {
            if vendor_id == 0xbeef {
                Some("BeefWorks")
            } else {
                None
            }
        }
        fn probe(
            &self,
            _group: &PhysicalDeviceGroup,
            _backend: &dyn HidBackend,
        ) -> Option<Vec<HidDevice>> {
            None
        }
    }

    let mut registry = VendorRegistry::new(vec![Box::new(FakeVendorDriver)]);
    registry.register(Box::new(DecliningDriver));

    let backend = StubHidBackend {
        interfaces: vec![
            HidInterfaceInfo {
                path: "/dev/hidraw10".into(),
                vendor_id: 0xfeed,
                product_id: 0x0001,
                serial_number: None,
                manufacturer: None,
                product: Some("Raw FeedPad".into()),
                usage_page: 0xff00,
                usage: 0x0001,
                interface_number: 0,
            },
            HidInterfaceInfo {
                path: "/dev/hidraw11".into(),
                vendor_id: 0xbeef,
                product_id: 0x0002,
                serial_number: None,
                manufacturer: None,
                product: Some("Beef Mouse".into()),
                usage_page: 0x0001,
                usage: 0x0002,
                interface_number: 0,
            },
        ],
        keys: HashMap::new(),
        opens: HashMap::new(),
    };

    let result = discover_devices_with(&backend, &NoopNonHidBackend, &registry).unwrap();
    assert!(result.non_hid.is_empty());
    let devices = result.hid;
    assert_eq!(devices.len(), 2);

    assert_eq!(devices[0].manufacturer, "FeedCorp");
    assert_eq!(devices[0].model, "FeedPad Pro");
    assert_eq!(
        devices[0].protocol,
        DeviceProtocol::Vendor {
            name: "FeedProto".into(),
            version: Some("FeedProto 1.2".into()),
        }
    );
    assert_eq!(devices[0].device_type, Some(DeviceType::Gamepad));
    assert_eq!(devices[0].slot, Some(1));
    assert_eq!(devices[0].path, "/dev/hidraw10");
    assert_eq!(devices[0].warning, None);

    assert_eq!(devices[1].manufacturer, "BeefWorks");
    assert_eq!(devices[1].model, "Beef Mouse");
    assert_eq!(devices[1].protocol, DeviceProtocol::UsbHid);
    assert_eq!(devices[1].device_type, None);
    assert_eq!(devices[1].slot, None);
    assert_eq!(devices[1].path, "/dev/hidraw11");
    assert_eq!(devices[1].warning, None);
}

#[test]
fn preserves_usb_manufacturer_for_logitech_vid_without_hidpp_interface() {
    let backend = StubHidBackend {
        interfaces: vec![HidInterfaceInfo {
            path: "/dev/hidraw10".into(),
            vendor_id: 0x046d,
            product_id: 0x0ab1,
            serial_number: None,
            manufacturer: Some("Blue Microphones".into()),
            product: Some("Yeti Nano".into()),
            usage_page: 0x0001,
            usage: 0x0000,
            interface_number: 0,
        }],
        keys: HashMap::new(),
        opens: HashMap::new(),
    };

    let result = discover_devices_with_backends(&backend, &NoopNonHidBackend).unwrap();
    assert!(result.non_hid.is_empty());
    let devices = result.hid;
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].manufacturer, "Blue Microphones");
    assert_eq!(devices[0].model, "Yeti Nano");
    assert_eq!(devices[0].protocol, DeviceProtocol::UsbHid);
    assert_eq!(devices[0].device_type, None);
    assert_eq!(devices[0].slot, None);
    assert_eq!(devices[0].path, "/dev/hidraw10");
    assert_eq!(devices[0].warning, None);
}

#[test]
fn discovers_eightbitdo_idle_and_direct_alongside_logitech_and_generic_usb_hid() {
    let mut idle_rx = vec![0u8; 64];
    idle_rx[0..21].copy_from_slice(&[
        0x02, 0x05, 0x00, 0x00, 0x00, 0x08, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x13, 0x30,
    ]);
    let mut direct_rx = idle_rx.clone();
    direct_rx[19..21].copy_from_slice(&0x3012u16.to_le_bytes());

    let backend = StubHidBackend {
        interfaces: vec![
            HidInterfaceInfo {
                path: "/dev/hidraw1".into(),
                vendor_id: 0x2dc8,
                product_id: 0x3109,
                serial_number: None,
                manufacturer: Some("8BitDo".into()),
                product: Some("IDLE".into()),
                usage_page: 0xffa0,
                usage: 0x0001,
                interface_number: 0,
            },
            HidInterfaceInfo {
                path: "/dev/hidraw2".into(),
                vendor_id: 0x2dc8,
                product_id: 0x3012,
                serial_number: None,
                manufacturer: Some("8BitDo".into()),
                product: Some("8BitDo Ultimate wireless Controller for PC".into()),
                usage_page: 0x0001,
                usage: 0x0005,
                interface_number: 0,
            },
            HidInterfaceInfo {
                path: "/dev/hidraw3".into(),
                vendor_id: 0x046d,
                product_id: 0xc08b,
                serial_number: Some("ABC".into()),
                manufacturer: Some("Logitech".into()),
                product: Some("G502 HERO".into()),
                usage_page: 0xff00,
                usage: 0x0001,
                interface_number: 1,
            },
            HidInterfaceInfo {
                path: "/dev/hidraw0".into(),
                vendor_id: 0x9886,
                product_id: 0x004f,
                serial_number: None,
                manufacturer: Some("ASTRO Gaming".into()),
                product: Some("ASTRO A30".into()),
                usage_page: 0xff00,
                usage: 0x0002,
                interface_number: 0,
            },
        ],
        keys: HashMap::new(),
        opens: HashMap::from([
            ("/dev/hidraw1".into(), Ok(vec![Ok(idle_rx)])),
            ("/dev/hidraw2".into(), Ok(vec![Ok(direct_rx)])),
            (
                "/dev/hidraw3".into(),
                Ok(hidpp_device_packets(0xff, 4, 2, "G502 HERO")),
            ),
        ]),
    };

    let result = discover_devices_with_backends(&backend, &NoopNonHidBackend).unwrap();
    assert!(result.non_hid.is_empty());
    let devices = result.hid;
    assert_eq!(devices.len(), 4);
    assert_eq!(devices[0].model, "Ultimate 2.4G Receiver (Idle)");
    assert_eq!(
        devices[0].protocol,
        DeviceProtocol::Vendor {
            name: "8BitDo".into(),
            version: None,
        }
    );
    assert_eq!(devices[1].model, "Ultimate 2.4G");
    assert_eq!(devices[1].device_type, Some(DeviceType::Gamepad));
    assert_eq!(devices[2].model, "G502 HERO");
    assert_eq!(devices[3].protocol, DeviceProtocol::UsbHid);
}

#[test]
fn declines_eightbitdo_device_without_supported_interface_preserving_vendor_name() {
    let backend = StubHidBackend {
        interfaces: vec![
            HidInterfaceInfo {
                path: "/dev/hidraw7".into(),
                vendor_id: 0x2dc8,
                product_id: 0x5200,
                serial_number: None,
                manufacturer: None,
                product: Some("Retro Mechanical Keyboard".into()),
                usage_page: 0x0001,
                usage: 0x0006,
                interface_number: 0,
            },
            HidInterfaceInfo {
                path: "/dev/hidraw8".into(),
                vendor_id: 0x1234,
                product_id: 0x5678,
                serial_number: None,
                manufacturer: None,
                product: Some("Vendor Device".into()),
                usage_page: 0xffa0,
                usage: 0x0001,
                interface_number: 0,
            },
        ],
        keys: HashMap::new(),
        opens: HashMap::new(),
    };

    let result = discover_devices_with_backends(&backend, &NoopNonHidBackend).unwrap();
    assert!(result.non_hid.is_empty());
    let devices = result.hid;
    assert_eq!(devices.len(), 2);
    assert_eq!(devices[0].manufacturer, "8BitDo");
    assert_eq!(devices[0].protocol, DeviceProtocol::UsbHid);
    assert_eq!(devices[0].warning, None);
    assert_eq!(devices[1].manufacturer, "Unknown");
    assert_eq!(devices[1].protocol, DeviceProtocol::UsbHid);
    assert_eq!(devices[1].warning, None);
}

#[test]
fn discovers_hid_and_sysfs_xinput_devices_alongside_generic_xinput() {
    let hid_backend = StubHidBackend {
        interfaces: vec![HidInterfaceInfo {
            path: "/dev/hidraw0".into(),
            vendor_id: 0x046d,
            product_id: 0xc08b,
            serial_number: Some("ABC".into()),
            manufacturer: Some("Logitech".into()),
            product: Some("G502 HERO".into()),
            usage_page: 0xff00,
            usage: 0x0001,
            interface_number: 1,
        }],
        keys: HashMap::from([("/dev/hidraw0".into(), "/sys/devices/pci/1-1".into())]),
        opens: HashMap::from([(
            "/dev/hidraw0".into(),
            Ok(hidpp_device_packets(0xff, 4, 2, "G502 HERO")),
        )]),
    };

    let tmp = TempTestDir::new("sysfs-and-generic-xinput");
    let bus = tmp.path().join("bus");
    write_xinput_sysfs_device(
        &bus,
        "3-2.1",
        "2dc8",
        "3106",
        Some("0200"),
        Some("8BitDo"),
        Some("8BitDo Ultimate wireless Controller"),
    );
    write_xinput_sysfs_device(
        &bus,
        "3-2.2",
        "045e",
        "028e",
        Some("0114"),
        Some("Microsoft"),
        Some("Controller"),
    );

    let sysfs_backend = SysfsUsbBackend::from_root(&bus);
    let result = discover_devices_with_backends(&hid_backend, &sysfs_backend).unwrap();

    assert_eq!(result.hid.len(), 1);
    assert_eq!(result.hid[0].manufacturer, "Logitech");
    assert_eq!(result.hid[0].model, "G502 HERO");

    assert_eq!(result.non_hid.len(), 2);

    assert_eq!(result.non_hid[0].manufacturer, "8BitDo");
    assert_eq!(result.non_hid[0].model, "Ultimate 2.4G");
    assert_eq!(result.non_hid[0].vendor_id, 0x2dc8);
    assert_eq!(result.non_hid[0].product_id, 0x3106);
    assert_eq!(result.non_hid[0].bcd_device.as_deref(), Some("0200"));
    assert_eq!(result.non_hid[0].protocol, DeviceProtocol::XInput);
    assert_eq!(result.non_hid[0].device_type, Some(DeviceType::Gamepad));
    assert_eq!(result.non_hid[0].status, GENERIC_NON_HID_STATUS);

    assert_eq!(result.non_hid[1].manufacturer, "Microsoft");
    assert_eq!(result.non_hid[1].model, "Controller");
    assert_eq!(result.non_hid[1].vendor_id, 0x045e);
    assert_eq!(result.non_hid[1].product_id, 0x028e);
    assert_eq!(result.non_hid[1].bcd_device.as_deref(), Some("0114"));
    assert_eq!(result.non_hid[1].protocol, DeviceProtocol::XInput);
    assert_eq!(result.non_hid[1].device_type, Some(DeviceType::Gamepad));
    assert_eq!(result.non_hid[1].status, GENERIC_NON_HID_STATUS);
}

#[test]
fn deduplicates_hybrid_device_giving_precedence_to_hid_and_collapses_duplicate_xinput_interfaces() {
    let hid_backend = StubHidBackend {
        interfaces: vec![HidInterfaceInfo {
            path: "/dev/hidraw1".into(),
            vendor_id: 0x2dc8,
            product_id: 0x3012,
            serial_number: None,
            manufacturer: Some("8BitDo".into()),
            product: Some("Ultimate 2.4G".into()),
            usage_page: 0x0001,
            usage: 0x0005,
            interface_number: 0,
        }],
        keys: HashMap::from([("/dev/hidraw1".into(), "/sys/devices/pci/3-2.1".into())]),
        opens: HashMap::new(),
    };

    let non_hid_backend = StubNonHidBackend(Ok(vec![
        UsbNonHidInfo {
            physical_key: "/sys/devices/pci/3-2.1".into(),
            path: "/sys/bus/usb/devices/3-2.1".into(),
            vendor_id: 0x2dc8,
            product_id: 0x3106,
            bcd_device: Some("0200".into()),
            serial_number: None,
            manufacturer: Some("8BitDo".into()),
            product: Some("Controller".into()),
            protocol: DeviceProtocol::XInput,
        },
        UsbNonHidInfo {
            physical_key: "/sys/devices/pci/3-2.2".into(),
            path: "/sys/bus/usb/devices/3-2.2".into(),
            vendor_id: 0x045e,
            product_id: 0x028e,
            bcd_device: Some("0114".into()),
            serial_number: Some("PAD1".into()),
            manufacturer: Some("Microsoft".into()),
            product: Some("Controller".into()),
            protocol: DeviceProtocol::XInput,
        },
        UsbNonHidInfo {
            physical_key: "/sys/devices/pci/3-2.2".into(),
            path: "/sys/bus/usb/devices/3-2.2".into(),
            vendor_id: 0x045e,
            product_id: 0x028e,
            bcd_device: Some("0114".into()),
            serial_number: Some("PAD1".into()),
            manufacturer: Some("Microsoft".into()),
            product: Some("Controller".into()),
            protocol: DeviceProtocol::XInput,
        },
    ]));

    let result = discover_devices_with_backends(&hid_backend, &non_hid_backend).unwrap();
    assert_eq!(result.hid.len(), 1);
    assert_eq!(result.hid[0].path, "/dev/hidraw1");

    assert_eq!(result.non_hid.len(), 1);
    assert_eq!(result.non_hid[0].manufacturer, "Microsoft");
    assert_eq!(result.non_hid[0].model, "Controller");
    assert_eq!(result.non_hid[0].path, "/sys/bus/usb/devices/3-2.2");
    assert_eq!(result.non_hid[0].status, GENERIC_NON_HID_STATUS);
}

#[test]
fn falls_back_to_unknown_and_propagates_non_hid_enumeration_error() {
    let hid_backend = StubHidBackend {
        interfaces: Vec::new(),
        keys: HashMap::new(),
        opens: HashMap::new(),
    };
    let unknown_non_hid = StubNonHidBackend(Ok(vec![UsbNonHidInfo {
        physical_key: "/sys/devices/pci/4-1".into(),
        path: "/sys/bus/usb/devices/4-1".into(),
        vendor_id: 0x1234,
        product_id: 0x5678,
        bcd_device: None,
        serial_number: None,
        manufacturer: None,
        product: None,
        protocol: DeviceProtocol::XInput,
    }]));

    let result = discover_devices_with_backends(&hid_backend, &unknown_non_hid).unwrap();
    assert!(result.hid.is_empty());
    assert_eq!(result.non_hid.len(), 1);
    assert_eq!(result.non_hid[0].manufacturer, "Unknown");
    assert_eq!(result.non_hid[0].model, "Unknown Device");
    assert_eq!(result.non_hid[0].vendor_id, 0x1234);
    assert_eq!(result.non_hid[0].product_id, 0x5678);
    assert_eq!(result.non_hid[0].protocol, DeviceProtocol::XInput);
    assert_eq!(result.non_hid[0].device_type, Some(DeviceType::Gamepad));
    assert_eq!(result.non_hid[0].status, "Not configurable via HID");

    let failing_non_hid =
        StubNonHidBackend(Err(DiscoveryError::EnumerationFailed("sysfs error".into())));
    assert_eq!(
        discover_devices_with_backends(&hid_backend, &failing_non_hid),
        Err(DiscoveryError::EnumerationFailed("sysfs error".into()))
    );
}

#[test]
fn discovers_uvc_webcam_as_non_hid_and_deduplicates_against_hid() {
    let hid_backend = StubHidBackend {
        interfaces: vec![HidInterfaceInfo {
            path: "/dev/hidraw0".into(),
            vendor_id: 0x046d,
            product_id: 0x085c,
            serial_number: None,
            manufacturer: Some("Logitech".into()),
            product: Some("C922 Pro Stream Webcam".into()),
            usage_page: 0x0001,
            usage: 0x0000,
            interface_number: 4,
        }],
        keys: HashMap::from([("/dev/hidraw0".into(), "/sys/devices/pci/1-5".into())]),
        opens: HashMap::new(),
    };

    let non_hid_backend = StubNonHidBackend(Ok(vec![
        UsbNonHidInfo {
            physical_key: "/sys/devices/pci/1-2".into(),
            path: "/sys/bus/usb/devices/1-2".into(),
            vendor_id: 0x1bcf,
            product_id: 0x28c4,
            bcd_device: Some("0111".into()),
            serial_number: None,
            manufacturer: Some("HX  210107".into()),
            product: Some("FHD Camera Microphone".into()),
            protocol: DeviceProtocol::UsbVideo,
        },
        UsbNonHidInfo {
            physical_key: "/sys/devices/pci/1-5".into(),
            path: "/sys/bus/usb/devices/1-5".into(),
            vendor_id: 0x046d,
            product_id: 0x085c,
            bcd_device: Some("0016".into()),
            serial_number: None,
            manufacturer: Some("Logitech".into()),
            product: Some("C922 Pro Stream Webcam".into()),
            protocol: DeviceProtocol::UsbVideo,
        },
    ]));

    let result = discover_devices_with_backends(&hid_backend, &non_hid_backend).unwrap();
    assert_eq!(result.hid.len(), 1);
    assert_eq!(result.non_hid.len(), 1);
    assert_eq!(result.non_hid[0].manufacturer, "HX  210107");
    assert_eq!(result.non_hid[0].model, "FHD Camera Microphone");
    assert_eq!(result.non_hid[0].protocol, DeviceProtocol::UsbVideo);
    assert_eq!(result.non_hid[0].device_type, Some(DeviceType::Webcam));
    assert_eq!(result.non_hid[0].status, GENERIC_NON_HID_STATUS);
}
