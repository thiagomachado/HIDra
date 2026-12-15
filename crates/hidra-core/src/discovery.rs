use std::ffi::CString;

use crate::grouping::{group_interfaces, resolve_linux_usb_parent_path, select_hidpp_interface};
use crate::hidpp::{is_known_receiver_pid, probe_hidpp_devices};
use crate::model::{
    known_vendor_name, DeviceProtocol, HidDevice, HidInterfaceInfo, HidppWarning,
    PhysicalDeviceGroup,
};
use crate::transport::{HidapiTransport, HidppTransport, TransportError};

/// Errors returned while enumerating HID devices from the operating system.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DiscoveryError {
    #[error("HID enumeration failed: {0}")]
    EnumerationFailed(String),
}

/// Platform abstraction for HID interface enumeration, grouping key resolution, and transport opening.
pub trait HidBackend {
    fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError>;
    fn physical_key(&self, iface: &HidInterfaceInfo) -> Option<String>;
    fn open(&self, path: &str) -> Result<Box<dyn HidppTransport>, TransportError>;
}

/// Default [`HidBackend`] implementation backed by `hidapi`.
pub struct HidapiBackend {
    api: hidapi::HidApi,
}

impl HidapiBackend {
    /// Initializes a `hidapi` context and enumerates currently attached HID interfaces.
    pub fn new() -> Result<Self, DiscoveryError> {
        let api = hidapi::HidApi::new()
            .map_err(|err| DiscoveryError::EnumerationFailed(err.to_string()))?;
        Ok(Self { api })
    }
}

impl HidBackend for HidapiBackend {
    fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
        Ok(self
            .api
            .device_list()
            .map(|info| HidInterfaceInfo {
                path: info.path().to_string_lossy().into_owned(),
                vendor_id: info.vendor_id(),
                product_id: info.product_id(),
                serial_number: info.serial_number().map(str::to_string),
                manufacturer: info.manufacturer_string().map(str::to_string),
                product: info.product_string().map(str::to_string),
                usage_page: info.usage_page(),
                usage: info.usage(),
                interface_number: info.interface_number(),
            })
            .collect())
    }

    fn physical_key(&self, iface: &HidInterfaceInfo) -> Option<String> {
        resolve_linux_usb_parent_path(&iface.path)
    }

    fn open(&self, path: &str) -> Result<Box<dyn HidppTransport>, TransportError> {
        let c_path = CString::new(path)
            .map_err(|err| TransportError::Io(format!("invalid device path: {err}")))?;
        let device = self.api.open_path(&c_path).map_err(TransportError::from)?;
        Ok(Box::new(HidapiTransport::new(device)))
    }
}

fn fallback_device(
    group: &PhysicalDeviceGroup,
    manufacturer: String,
    model: String,
    path: String,
    warning: Option<HidppWarning>,
) -> HidDevice {
    HidDevice {
        manufacturer,
        model,
        vendor_id: group.vendor_id,
        product_id: group.product_id,
        protocol: DeviceProtocol::UsbHid,
        device_type: None,
        hidpp_slot: None,
        path,
        warning,
    }
}

fn warning_from_transport_error(err: TransportError) -> HidppWarning {
    match err {
        TransportError::PermissionDenied => HidppWarning::PermissionDenied,
        TransportError::Timeout => HidppWarning::ProbeTimeout,
        TransportError::Io(msg) => HidppWarning::ProtocolError(msg),
    }
}

/// Discovers physical HID devices using `backend` and enriches Logitech HID++ 2.0 endpoints.
pub fn discover_devices_with_backend(
    backend: &dyn HidBackend,
) -> Result<Vec<HidDevice>, DiscoveryError> {
    let interfaces = backend.enumerate()?;
    let groups = group_interfaces(interfaces, |iface| backend.physical_key(iface));
    let mut devices = Vec::with_capacity(groups.len());

    for group in groups {
        let manufacturer = group
            .manufacturer
            .clone()
            .or_else(|| known_vendor_name(group.vendor_id).map(str::to_string))
            .unwrap_or_else(|| "Unknown".to_string());
        let model = group
            .product
            .clone()
            .unwrap_or_else(|| "Unknown Device".to_string());

        let Some(hidpp_iface) = select_hidpp_interface(group.vendor_id, &group.interfaces) else {
            let path = group
                .interfaces
                .first()
                .map(|iface| iface.path.clone())
                .unwrap_or_default();
            devices.push(fallback_device(&group, manufacturer, model, path, None));
            continue;
        };

        let hidpp_path = hidpp_iface.path.clone();
        let is_receiver = is_known_receiver_pid(group.product_id);
        let probe_result = backend
            .open(&hidpp_path)
            .and_then(|mut transport| probe_hidpp_devices(transport.as_mut(), is_receiver));

        match probe_result {
            Ok(hidpp_devices) if !hidpp_devices.is_empty() => {
                for info in hidpp_devices {
                    let resolved_model = if info.name.trim().is_empty() {
                        model.clone()
                    } else {
                        info.name
                    };
                    devices.push(HidDevice {
                        manufacturer: manufacturer.clone(),
                        model: resolved_model,
                        vendor_id: group.vendor_id,
                        product_id: group.product_id,
                        protocol: DeviceProtocol::Hidpp20 {
                            major: info.protocol_major,
                            minor: info.protocol_minor,
                        },
                        device_type: info.device_type,
                        hidpp_slot: Some(info.slot),
                        path: hidpp_path.clone(),
                        warning: None,
                    });
                }
            }
            Ok(_) => {
                devices.push(fallback_device(
                    &group,
                    manufacturer,
                    model,
                    hidpp_path,
                    Some(HidppWarning::NoRespondingDevices),
                ));
            }
            Err(err) => {
                devices.push(fallback_device(
                    &group,
                    manufacturer,
                    model,
                    hidpp_path,
                    Some(warning_from_transport_error(err)),
                ));
            }
        }
    }

    Ok(devices)
}

/// Discovers connected HID devices via `hidapi` and enriches Logitech HID++ 2.0 endpoints.
pub fn discover_devices() -> Result<Vec<HidDevice>, DiscoveryError> {
    let backend = HidapiBackend::new()?;
    discover_devices_with_backend(&backend)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DeviceProtocol, HidInterfaceInfo, HidppDeviceType, HidppWarning};
    use crate::transport::{HidppTransport, TransportError};
    use std::collections::{HashMap, VecDeque};

    struct StubTransport(VecDeque<Result<Vec<u8>, TransportError>>);

    impl HidppTransport for StubTransport {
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
        fn open(&self, path: &str) -> Result<Box<dyn HidppTransport>, TransportError> {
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
        assert_eq!(devices[0].warning, Some(HidppWarning::PermissionDenied));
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
        assert_eq!(devices[0].warning, Some(HidppWarning::NoRespondingDevices));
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
            DeviceProtocol::Hidpp20 { major: 4, minor: 5 }
        );
        assert_eq!(devices[0].device_type, Some(HidppDeviceType::Mouse));
        assert_eq!(devices[0].hidpp_slot, Some(1));
        assert_eq!(devices[0].path, "/dev/hidraw2");
        assert_eq!(devices[0].warning, None);

        assert_eq!(devices[1].model, "G915");
        assert_eq!(devices[1].device_type, Some(HidppDeviceType::Keyboard));
        assert_eq!(devices[1].hidpp_slot, Some(2));
        assert_eq!(devices[1].path, "/dev/hidraw2");

        assert_eq!(devices[2].model, "G502 HERO");
        assert_eq!(devices[2].hidpp_slot, Some(0xff));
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
                    manufacturer: None,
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
        assert_eq!(devices[0].hidpp_slot, None);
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
        assert_eq!(devices[0].warning, Some(HidppWarning::ProbeTimeout));
        assert_eq!(
            devices[1].warning,
            Some(HidppWarning::ProtocolError("device vanished".into()))
        );

        struct FailingBackend;
        impl HidBackend for FailingBackend {
            fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
                Err(DiscoveryError::EnumerationFailed("udev down".into()))
            }
            fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
                None
            }
            fn open(&self, _path: &str) -> Result<Box<dyn HidppTransport>, TransportError> {
                unreachable!()
            }
        }

        assert_eq!(
            discover_devices_with_backend(&FailingBackend),
            Err(DiscoveryError::EnumerationFailed("udev down".into()))
        );
    }
}
