use crate::backend::{DiscoveryError, HidBackend, HidapiBackend};
use crate::grouping::group_interfaces;
use crate::model::{DeviceProtocol, HidDevice, PhysicalDeviceGroup};
use crate::vendor::VendorRegistry;

fn fallback_device(group: &PhysicalDeviceGroup, registry: &VendorRegistry) -> HidDevice {
    let manufacturer = group
        .manufacturer
        .clone()
        .or_else(|| registry.vendor_name(group.vendor_id).map(str::to_string))
        .unwrap_or_else(|| "Unknown".to_string());
    let model = group
        .product
        .clone()
        .unwrap_or_else(|| "Unknown Device".to_string());
    let path = group
        .interfaces
        .first()
        .map(|iface| iface.path.clone())
        .unwrap_or_default();

    HidDevice {
        manufacturer,
        model,
        vendor_id: group.vendor_id,
        product_id: group.product_id,
        protocol: DeviceProtocol::UsbHid,
        device_type: None,
        slot: None,
        path,
        warning: None,
    }
}

/// Discovers physical HID devices using `backend` and enriches them via `registry`.
pub fn discover_devices_with(
    backend: &dyn HidBackend,
    registry: &VendorRegistry,
) -> Result<Vec<HidDevice>, DiscoveryError> {
    let interfaces = backend.enumerate()?;
    let groups = group_interfaces(interfaces, |iface| backend.physical_key(iface));
    let mut devices = Vec::with_capacity(groups.len());

    for group in groups {
        if let Some(resolved) = registry.probe(&group, backend) {
            devices.extend(resolved);
        } else {
            devices.push(fallback_device(&group, registry));
        }
    }

    Ok(devices)
}

/// Discovers physical HID devices using `backend` and the default vendor driver registry.
pub fn discover_devices_with_backend(
    backend: &dyn HidBackend,
) -> Result<Vec<HidDevice>, DiscoveryError> {
    discover_devices_with(backend, &VendorRegistry::default())
}

/// Discovers connected HID devices via `hidapi` and the default vendor driver registry.
pub fn discover_devices() -> Result<Vec<HidDevice>, DiscoveryError> {
    let backend = HidapiBackend::new()?;
    discover_devices_with_backend(&backend)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{DiscoveryError, HidBackend, HidTransport, TransportError};
    use crate::model::{DeviceProtocol, DeviceType, HidInterfaceInfo, ProbeWarning};
    use crate::vendor::VendorDriver;
    use std::collections::{HashMap, VecDeque};

    struct StubTransport(VecDeque<Result<Vec<u8>, TransportError>>);

    impl HidTransport for StubTransport {
        fn write(&mut self, data: &[u8]) -> Result<usize, TransportError> {
            Ok(data.len())
        }
        fn read_timeout(
            &mut self,
            buf: &mut [u8],
            _timeout_ms: i32,
        ) -> Result<usize, TransportError> {
            match self.0.pop_front() {
                Some(Ok(pkt)) => {
                    let n = pkt.len().min(buf.len());
                    buf[..n].copy_from_slice(&pkt[..n]);
                    Ok(n)
                }
                Some(Err(e)) => Err(e),
                None => Err(TransportError::Timeout),
            }
        }
    }

    type OpenResponses = Result<Vec<Result<Vec<u8>, TransportError>>, TransportError>;

    struct StubBackend {
        interfaces: Vec<HidInterfaceInfo>,
        keys: HashMap<String, String>,
        opens: HashMap<String, OpenResponses>,
    }

    impl HidBackend for StubBackend {
        fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
            Ok(self.interfaces.clone())
        }
        fn physical_key(&self, iface: &HidInterfaceInfo) -> Option<String> {
            self.keys.get(&iface.path).cloned()
        }
        fn open(&self, path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
            match self.opens.get(path) {
                Some(Ok(pkts)) => Ok(Box::new(StubTransport(pkts.clone().into()))),
                Some(Err(TransportError::PermissionDenied)) => {
                    Err(TransportError::PermissionDenied)
                }
                Some(Err(TransportError::Timeout)) => Err(TransportError::Timeout),
                Some(Err(TransportError::Io(m))) => Err(TransportError::Io(m.clone())),
                None => Err(TransportError::Io("not found".into())),
            }
        }
    }

    fn hidpp_device_packets(
        slot: u8,
        major: u8,
        minor: u8,
        name: &str,
        dev_type: u8,
    ) -> Vec<Result<Vec<u8>, TransportError>> {
        let mut ver = vec![0u8; 20];
        ver[0..7].copy_from_slice(&[0x11, slot, 0x00, 0x1a, major, minor, 0x55]);

        let mut feat = vec![0u8; 20];
        feat[0..5].copy_from_slice(&[0x11, slot, 0x00, 0x0a, 0x03]);

        let mut len = vec![0u8; 20];
        len[0..5].copy_from_slice(&[0x11, slot, 0x03, 0x0a, name.len() as u8]);

        let mut packets = vec![Ok(ver), Ok(feat), Ok(len)];
        for chunk in name.as_bytes().chunks(16) {
            let mut pkt = vec![0u8; 20];
            pkt[0..4].copy_from_slice(&[0x11, slot, 0x03, 0x1a]);
            pkt[4..4 + chunk.len()].copy_from_slice(chunk);
            packets.push(Ok(pkt));
        }

        let mut typ = vec![0u8; 20];
        typ[0..5].copy_from_slice(&[0x11, slot, 0x03, 0x2a, dev_type]);
        packets.push(Ok(typ));
        packets
    }

    #[test]
    fn falls_back_to_usb_hid_with_warning_on_permission_denied() {
        let backend = StubBackend {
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

        let devices = discover_devices_with_backend(&backend).unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].manufacturer, "Logitech");
        assert_eq!(devices[0].model, "USB Receiver");
        assert_eq!(devices[0].protocol, DeviceProtocol::UsbHid);
        assert_eq!(devices[0].warning, Some(ProbeWarning::PermissionDenied));
    }

    #[test]
    fn keeps_receiver_usb_fallback_when_all_paired_devices_are_asleep() {
        let backend = StubBackend {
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

        let devices = discover_devices_with_backend(&backend).unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].model, "USB Receiver");
        assert_eq!(devices[0].protocol, DeviceProtocol::UsbHid);
        assert_eq!(devices[0].warning, Some(ProbeWarning::NoRespondingDevices));
    }

    #[test]
    fn enriches_direct_hidpp_device_and_receiver_with_multiple_paired_slots() {
        let mut receiver_pkts = hidpp_device_packets(1, 4, 5, "PRO X SUPERLIGHT 2", 3);
        receiver_pkts.extend(hidpp_device_packets(2, 4, 2, "G915", 0));

        let direct_pkts = hidpp_device_packets(0xff, 4, 2, "G502 HERO", 3);

        let backend = StubBackend {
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

        let devices = discover_devices_with_backend(&backend).unwrap();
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
        let backend = StubBackend {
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

        let devices = discover_devices_with_backend(&backend).unwrap();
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
        let backend = StubBackend {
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

        let devices = discover_devices_with_backend(&backend).unwrap();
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
            discover_devices_with_backend(&FailingBackend),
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

        let backend = StubBackend {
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

        let devices = discover_devices_with(&backend, &registry).unwrap();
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
        let backend = StubBackend {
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

        let devices = discover_devices_with_backend(&backend).unwrap();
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
            0x02, 0x05, 0x00, 0x00, 0x00, 0x08, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x13, 0x30,
        ]);
        let mut direct_rx = idle_rx.clone();
        direct_rx[19..21].copy_from_slice(&0x3012u16.to_le_bytes());

        let backend = StubBackend {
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
                    Ok(hidpp_device_packets(0xff, 4, 2, "G502 HERO", 3)),
                ),
            ]),
        };

        let devices = discover_devices_with_backend(&backend).unwrap();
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
        let backend = StubBackend {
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

        let devices = discover_devices_with_backend(&backend).unwrap();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].manufacturer, "8BitDo");
        assert_eq!(devices[0].protocol, DeviceProtocol::UsbHid);
        assert_eq!(devices[0].warning, None);
        assert_eq!(devices[1].manufacturer, "Unknown");
        assert_eq!(devices[1].protocol, DeviceProtocol::UsbHid);
        assert_eq!(devices[1].warning, None);
    }
}
