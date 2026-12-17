pub mod hidpp;
pub mod inspect;

use crate::backend::{HidBackend, TransportError};
use crate::capabilities::InspectionDetails;
use crate::model::{
    DeviceProtocol, HidDevice, HidInterfaceInfo, PhysicalDeviceGroup, ProbeWarning,
};
use crate::vendor::VendorDriver;

/// USB Vendor ID for Logitech devices.
pub const LOGITECH_VENDOR_ID: u16 = 0x046d;

/// Selects the best HID++ vendor interface (`usage_page == 0xFF00`) for Logitech devices.
///
/// Prefers `usage == 0x0002` (long reports) over `usage == 0x0001` (short reports),
/// falling back to any other interface on usage page `0xFF00`.
pub fn select_hidpp_interface(
    vendor_id: u16,
    interfaces: &[HidInterfaceInfo],
) -> Option<&HidInterfaceInfo> {
    if vendor_id != LOGITECH_VENDOR_ID {
        return None;
    }

    let mut best: Option<(&HidInterfaceInfo, u8)> = None;
    for iface in interfaces.iter().filter(|i| i.usage_page == 0xFF00) {
        let rank = match iface.usage {
            0x0002 => 0,
            0x0001 => 1,
            _ => 2,
        };
        if best.is_none_or(|(_, best_rank)| rank < best_rank) {
            best = Some((iface, rank));
            if rank == 0 {
                break;
            }
        }
    }

    best.map(|(iface, _)| iface)
}

pub(crate) fn warning_from_transport_error(err: TransportError) -> ProbeWarning {
    match err {
        TransportError::PermissionDenied => ProbeWarning::PermissionDenied,
        TransportError::Timeout => ProbeWarning::ProbeTimeout,
        TransportError::Io(msg) => ProbeWarning::ProtocolError(msg),
    }
}

fn fallback_device(
    group: &PhysicalDeviceGroup,
    manufacturer: String,
    model: String,
    path: String,
    warning: ProbeWarning,
) -> HidDevice {
    HidDevice {
        id: String::new(),
        manufacturer,
        model,
        vendor_id: group.vendor_id,
        product_id: group.product_id,
        protocol: DeviceProtocol::UsbHid,
        device_type: None,
        slot: None,
        path,
        warning: Some(warning),
    }
}

/// Vendor driver for Logitech HID++ 2.0 devices and wireless receivers.
pub struct LogitechDriver;

impl VendorDriver for LogitechDriver {
    fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
        select_hidpp_interface(group.vendor_id, &group.interfaces).is_some()
    }

    fn vendor_name(&self, vendor_id: u16) -> Option<&'static str> {
        if vendor_id == LOGITECH_VENDOR_ID {
            Some("Logitech")
        } else {
            None
        }
    }

    fn probe(
        &self,
        group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Option<Vec<HidDevice>> {
        let hidpp_iface = select_hidpp_interface(group.vendor_id, &group.interfaces)?;

        let manufacturer = group
            .manufacturer
            .clone()
            .or_else(|| self.vendor_name(group.vendor_id).map(str::to_string))
            .unwrap_or_else(|| "Unknown".to_string());
        let model = group
            .product
            .clone()
            .unwrap_or_else(|| "Unknown Device".to_string());

        let hidpp_path = hidpp_iface.path.clone();
        let is_receiver = hidpp::is_known_receiver_pid(group.product_id);
        let probe_result = backend
            .open(&hidpp_path)
            .and_then(|mut transport| hidpp::probe_hidpp_devices(transport.as_mut(), is_receiver));

        match probe_result {
            Ok(hidpp_devices) if !hidpp_devices.is_empty() => {
                let resolved = hidpp_devices
                    .into_iter()
                    .map(|info| {
                        let resolved_model = if info.name.trim().is_empty() {
                            model.clone()
                        } else {
                            info.name
                        };
                        HidDevice {
                            id: String::new(),
                            manufacturer: manufacturer.clone(),
                            model: resolved_model,
                            vendor_id: group.vendor_id,
                            product_id: group.product_id,
                            protocol: DeviceProtocol::Vendor {
                                name: "HID++ 2.0".to_string(),
                                version: Some(format!(
                                    "HID++ {}.{}",
                                    info.protocol_major, info.protocol_minor
                                )),
                            },
                            device_type: info.device_type,
                            slot: Some(info.slot),
                            path: hidpp_path.clone(),
                            warning: None,
                        }
                    })
                    .collect();
                Some(resolved)
            }
            Ok(_) => Some(vec![fallback_device(
                group,
                manufacturer,
                model,
                hidpp_path,
                ProbeWarning::NoRespondingDevices,
            )]),
            Err(err) => Some(vec![fallback_device(
                group,
                manufacturer,
                model,
                hidpp_path,
                warning_from_transport_error(err),
            )]),
        }
    }

    fn inspect(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Option<InspectionDetails> {
        let device_index = device.slot.unwrap_or(hidpp::DIRECT_DEVICE_INDEX);
        match backend.open(&device.path) {
            Ok(mut transport) => Some(inspect::inspect_hidpp_device(
                transport.as_mut(),
                device_index,
            )),
            Err(err) => Some(InspectionDetails {
                warnings: vec![warning_from_transport_error(err)],
                ..Default::default()
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn make_iface(
        path: &str,
        vid: u16,
        pid: u16,
        serial: Option<&str>,
        mfg: Option<&str>,
        prod: Option<&str>,
        usage_page: u16,
        usage: u16,
        interface_number: i32,
    ) -> HidInterfaceInfo {
        HidInterfaceInfo {
            path: path.to_string(),
            vendor_id: vid,
            product_id: pid,
            serial_number: serial.map(str::to_string),
            manufacturer: mfg.map(str::to_string),
            product: prod.map(str::to_string),
            usage_page,
            usage,
            interface_number,
        }
    }

    #[test]
    fn selects_long_hidpp_interface_over_short_on_vendor_page_ff00() {
        let ifaces = vec![
            make_iface(
                "/dev/hidraw2",
                0x046d,
                0xc547,
                None,
                None,
                None,
                0x0001,
                0x0002,
                0,
            ),
            make_iface(
                "/dev/hidraw3",
                0x046d,
                0xc547,
                None,
                None,
                None,
                0xff00,
                0x0001,
                2,
            ),
            make_iface(
                "/dev/hidraw4",
                0x046d,
                0xc547,
                None,
                None,
                None,
                0xff00,
                0x0002,
                2,
            ),
        ];
        let selected = select_hidpp_interface(0x046d, &ifaces).expect("expected HID++ interface");
        assert_eq!(selected.path, "/dev/hidraw4");
        assert_eq!(selected.usage, 0x0002);
    }

    #[test]
    fn returns_none_for_non_logitech_vendor_hidpp_selection() {
        let ifaces = vec![make_iface(
            "/dev/hidraw1",
            0x9886,
            0x004f,
            None,
            Some("ASTRO Gaming"),
            Some("ASTRO A30"),
            0xff00,
            0x0002,
            0,
        )];
        assert!(select_hidpp_interface(0x9886, &ifaces).is_none());
    }

    #[test]
    fn select_hidpp_interface_falls_back_from_short_to_other_ff00() {
        let short_only = vec![
            make_iface(
                "/dev/hidraw2",
                0x046d,
                0xc547,
                None,
                None,
                None,
                0x0001,
                0x0002,
                0,
            ),
            make_iface(
                "/dev/hidraw3",
                0x046d,
                0xc547,
                None,
                None,
                None,
                0xff00,
                0x0001,
                2,
            ),
            make_iface(
                "/dev/hidraw4",
                0x046d,
                0xc547,
                None,
                None,
                None,
                0xff00,
                0x0004,
                2,
            ),
        ];
        assert_eq!(
            select_hidpp_interface(0x046d, &short_only).unwrap().path,
            "/dev/hidraw3"
        );

        let other_only = vec![make_iface(
            "/dev/hidraw4",
            0x046d,
            0xc547,
            None,
            None,
            None,
            0xff00,
            0x0004,
            2,
        )];
        assert_eq!(
            select_hidpp_interface(0x046d, &other_only).unwrap().path,
            "/dev/hidraw4"
        );

        let none_ff00 = vec![make_iface(
            "/dev/hidraw2",
            0x046d,
            0xc547,
            None,
            None,
            None,
            0x0001,
            0x0002,
            0,
        )];
        assert!(select_hidpp_interface(0x046d, &none_ff00).is_none());
    }

    #[test]
    fn resolves_logitech_vendor_name_only_for_logitech_vid() {
        let driver = LogitechDriver;
        assert_eq!(driver.vendor_name(LOGITECH_VENDOR_ID), Some("Logitech"));
        assert_eq!(driver.vendor_name(0x9886), None);
        assert_eq!(driver.vendor_name(0x1234), None);
    }

    #[test]
    fn inspect_maps_open_permission_denied_to_warning_without_failing() {
        use crate::backend::{DiscoveryError, HidTransport};

        struct OpenErrorBackend(TransportError);
        impl HidBackend for OpenErrorBackend {
            fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
                unreachable!()
            }
            fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
                None
            }
            fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
                Err(self.0.clone())
            }
        }

        let driver = LogitechDriver;
        let group = PhysicalDeviceGroup {
            physical_key: "usb-1".into(),
            vendor_id: LOGITECH_VENDOR_ID,
            product_id: 0xc547,
            manufacturer: Some("Logitech".into()),
            product: Some("PRO X SUPERLIGHT 2".into()),
            interfaces: vec![make_iface(
                "/dev/hidraw2",
                LOGITECH_VENDOR_ID,
                0xc547,
                None,
                None,
                None,
                0xff00,
                0x0002,
                2,
            )],
        };
        let device = HidDevice {
            id: "046d:c547@usb-1:1".into(),
            manufacturer: "Logitech".into(),
            model: "PRO X SUPERLIGHT 2".into(),
            vendor_id: LOGITECH_VENDOR_ID,
            product_id: 0xc547,
            protocol: DeviceProtocol::Vendor {
                name: "HID++ 2.0".into(),
                version: Some("HID++ 4.5".into()),
            },
            device_type: Some(crate::model::DeviceType::Mouse),
            slot: Some(1),
            path: "/dev/hidraw2".into(),
            warning: None,
        };

        let details = driver
            .inspect(
                &device,
                &group,
                &OpenErrorBackend(TransportError::PermissionDenied),
            )
            .expect("expected Some(InspectionDetails) even on open failure");
        assert!(details.capabilities.is_empty());
        assert_eq!(
            details.telemetry,
            crate::capabilities::DeviceTelemetry::default()
        );
        assert_eq!(details.warnings, vec![ProbeWarning::PermissionDenied]);
    }

    #[test]
    fn inspect_opens_device_path_and_forwards_slot_or_direct_index() {
        use crate::backend::{DiscoveryError, HidTransport};
        use crate::capabilities::{DeviceCapability, ProfileMode};
        use std::cell::RefCell;
        use std::collections::VecDeque;

        struct RecordingBackend {
            opened_paths: RefCell<Vec<String>>,
            responses: VecDeque<Result<Vec<u8>, TransportError>>,
        }

        struct QueueTransport {
            written: Vec<Vec<u8>>,
            responses: VecDeque<Result<Vec<u8>, TransportError>>,
        }

        impl HidTransport for QueueTransport {
            fn write(&mut self, data: &[u8]) -> Result<usize, TransportError> {
                self.written.push(data.to_vec());
                Ok(data.len())
            }
            fn read_timeout(
                &mut self,
                buf: &mut [u8],
                _timeout_ms: i32,
            ) -> Result<usize, TransportError> {
                match self.responses.pop_front() {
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

        impl HidBackend for RecordingBackend {
            fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
                unreachable!()
            }
            fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
                None
            }
            fn open(&self, path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
                self.opened_paths.borrow_mut().push(path.to_string());
                Ok(Box::new(QueueTransport {
                    written: Vec::new(),
                    responses: self.responses.clone(),
                }))
            }
        }

        let reply = |dev: u8, feat: u8, func: u8, payload: &[u8]| {
            let mut pkt = vec![0u8; hidpp::LONG_REPORT_LEN];
            pkt[0] = 0x11;
            pkt[1] = dev;
            pkt[2] = feat;
            pkt[3] = ((func & 0x0F) << 4) | 0x0A;
            pkt[4..4 + payload.len()].copy_from_slice(payload);
            Ok(pkt)
        };

        let driver = LogitechDriver;
        let group = PhysicalDeviceGroup {
            physical_key: "usb-1".into(),
            vendor_id: LOGITECH_VENDOR_ID,
            product_id: 0xc092,
            manufacturer: Some("Logitech".into()),
            product: Some("G PRO".into()),
            interfaces: vec![],
        };
        let direct_device = HidDevice {
            id: "046d:c092@usb-1".into(),
            manufacturer: "Logitech".into(),
            model: "G PRO".into(),
            vendor_id: LOGITECH_VENDOR_ID,
            product_id: 0xc092,
            protocol: DeviceProtocol::Vendor {
                name: "HID++ 2.0".into(),
                version: Some("HID++ 4.5".into()),
            },
            device_type: Some(crate::model::DeviceType::Mouse),
            slot: None,
            path: "/dev/hidraw7".into(),
            warning: None,
        };

        let backend = RecordingBackend {
            opened_paths: RefCell::new(Vec::new()),
            responses: VecDeque::from(vec![
                reply(0xFF, 0x00, 0x00, &[0x01]),
                reply(0xFF, 0x01, 0x00, &[1]),
                reply(0xFF, 0x01, 0x01, &[0x81, 0x00]),
                reply(0xFF, 0x01, 0x00, &[0x00, 0x00, 0x00, 5]),
                reply(0xFF, 0x01, 0x02, &[1]),
                reply(0xFF, 0x01, 0x04, &[0x00, 0x02]),
            ]),
        };

        let details = driver
            .inspect(&direct_device, &group, &backend)
            .expect("expected Some(InspectionDetails)");
        assert_eq!(
            *backend.opened_paths.borrow(),
            vec!["/dev/hidraw7".to_string()]
        );
        assert_eq!(
            details.capabilities,
            vec![DeviceCapability::OnboardProfiles {
                slot_count: Some(5)
            }]
        );
        let profile = details.telemetry.profile.expect("expected profile");
        assert_eq!(profile.active_slot, Some(2));
        assert_eq!(profile.mode, Some(ProfileMode::Onboard));

        let slotted_device = HidDevice {
            slot: Some(3),
            path: "/dev/hidraw8".into(),
            ..direct_device
        };
        let slotted_backend = RecordingBackend {
            opened_paths: RefCell::new(Vec::new()),
            responses: VecDeque::from(vec![
                reply(0x03, 0x00, 0x00, &[0x01]),
                reply(0x03, 0x01, 0x00, &[1]),
                reply(0x03, 0x01, 0x01, &[0x1B, 0x04]),
            ]),
        };
        let slotted_details = driver
            .inspect(&slotted_device, &group, &slotted_backend)
            .expect("expected Some(InspectionDetails)");
        assert_eq!(
            *slotted_backend.opened_paths.borrow(),
            vec!["/dev/hidraw8".to_string()]
        );
        assert_eq!(
            slotted_details.capabilities,
            vec![DeviceCapability::ButtonMapping]
        );
    }
}
