pub mod pids;
pub mod protocol;

use crate::backend::{HidBackend, TransportError};
use crate::capabilities::InspectionDetails;
use crate::model::{
    DeviceProtocol, DeviceType, GENERIC_NON_HID_STATUS, HidDevice, HidInterfaceInfo, NonHidDevice,
    PhysicalDeviceGroup, ProbeWarning, UsbNonHidInfo,
};
use crate::vendor::VendorDriver;
use pids::{PID_IDLE, lookup_pid, lookup_xinput_pid};
use protocol::{inspect_eightbitdo_device, probe_eightbitdo_device, seed_inspection_details};

/// USB Vendor ID for 8BitDo devices.
pub const EIGHTBITDO_VENDOR_ID: u16 = 0x2dc8;

/// Selects the best 8BitDo HID interface for vendor protocol probing.
///
/// Prioritizes dedicated vendor interfaces on usage page `0xFFA0` (`0x0001` first,
/// then any other `0xFFA0` usage), falling back to Generic Desktop Game Pad (`0x0001/0x0005`).
pub fn select_eightbitdo_interface(
    vendor_id: u16,
    interfaces: &[HidInterfaceInfo],
) -> Option<&HidInterfaceInfo> {
    if vendor_id != EIGHTBITDO_VENDOR_ID {
        return None;
    }

    let mut best: Option<(&HidInterfaceInfo, u8)> = None;
    for iface in interfaces {
        let rank = match (iface.usage_page, iface.usage) {
            (0xFFA0, 0x0001) => 0,
            (0xFFA0, _) => 1,
            (0x0001, 0x0005) => 2,
            _ => continue,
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
    path: String,
    warning: ProbeWarning,
) -> HidDevice {
    let model = group
        .product
        .clone()
        .unwrap_or_else(|| "Unknown Device".to_string());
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

/// Vendor driver for 8BitDo controllers and wireless receivers.
pub struct EightBitDoDriver;

impl VendorDriver for EightBitDoDriver {
    fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
        select_eightbitdo_interface(group.vendor_id, &group.interfaces).is_some()
    }

    fn vendor_name(&self, vendor_id: u16) -> Option<&'static str> {
        if vendor_id == EIGHTBITDO_VENDOR_ID {
            Some("8BitDo")
        } else {
            None
        }
    }

    fn probe(
        &self,
        group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Option<Vec<HidDevice>> {
        let iface = select_eightbitdo_interface(group.vendor_id, &group.interfaces)?;
        let manufacturer = group
            .manufacturer
            .clone()
            .or_else(|| self.vendor_name(group.vendor_id).map(str::to_string))
            .unwrap_or_else(|| "Unknown".to_string());
        let path = iface.path.clone();

        let probe_result = backend.open(&path).and_then(|mut transport| {
            probe_eightbitdo_device(transport.as_mut(), group.product_id)
        });

        match probe_result {
            Ok(Some(info)) => {
                let (model, device_type) = if group.product_id == PID_IDLE {
                    let model = match info.resolved_pid.and_then(lookup_pid) {
                        Some(entry) => format!("{} Receiver (Idle)", entry.name),
                        None => group
                            .product
                            .clone()
                            .unwrap_or_else(|| "Receiver (Idle)".to_string()),
                    };
                    (model, DeviceType::Receiver)
                } else {
                    match info
                        .resolved_pid
                        .and_then(lookup_pid)
                        .or_else(|| lookup_pid(group.product_id))
                    {
                        Some(entry) => (entry.name.to_string(), entry.device_type),
                        None => (
                            group
                                .product
                                .clone()
                                .unwrap_or_else(|| "Unknown Device".to_string()),
                            DeviceType::Gamepad,
                        ),
                    }
                };

                Some(vec![HidDevice {
                    id: String::new(),
                    manufacturer,
                    model,
                    vendor_id: group.vendor_id,
                    product_id: group.product_id,
                    protocol: DeviceProtocol::Vendor {
                        name: "8BitDo".to_string(),
                        version: info.firmware_version,
                    },
                    device_type: Some(device_type),
                    slot: None,
                    path,
                    warning: None,
                }])
            }
            Ok(None) => Some(vec![fallback_device(
                group,
                manufacturer,
                path,
                ProbeWarning::NoRespondingDevices,
            )]),
            Err(err) => Some(vec![fallback_device(
                group,
                manufacturer,
                path,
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
        let seed_firmware = match &device.protocol {
            DeviceProtocol::Vendor { version, .. } => version.as_deref(),
            _ => None,
        };
        match backend.open(&device.path) {
            Ok(mut transport) => Some(inspect_eightbitdo_device(
                transport.as_mut(),
                device.product_id,
                seed_firmware,
            )),
            Err(err) => {
                let mut details = seed_inspection_details(seed_firmware);
                details.warnings.push(warning_from_transport_error(err));
                Some(details)
            }
        }
    }

    fn resolve_non_hid(&self, info: &UsbNonHidInfo) -> Option<NonHidDevice> {
        if info.vendor_id != EIGHTBITDO_VENDOR_ID || info.protocol != DeviceProtocol::XInput {
            return None;
        }

        let (model, device_type) =
            match lookup_xinput_pid(info.product_id).or_else(|| lookup_pid(info.product_id)) {
                Some(entry) => (entry.name.to_string(), entry.device_type),
                None => (
                    info.product
                        .clone()
                        .unwrap_or_else(|| "Unknown Device".to_string()),
                    DeviceType::Gamepad,
                ),
            };

        Some(NonHidDevice {
            id: String::new(),
            manufacturer: "8BitDo".to_string(),
            model,
            vendor_id: info.vendor_id,
            product_id: info.product_id,
            bcd_device: info.bcd_device.clone(),
            serial_number: info.serial_number.clone(),
            protocol: info.protocol.clone(),
            device_type: Some(device_type),
            path: info.path.clone(),
            status: GENERIC_NON_HID_STATUS.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{DiscoveryError, HidTransport, TransportError};
    use crate::model::{
        DeviceProtocol, DeviceType, HidInterfaceInfo, PhysicalDeviceGroup, ProbeWarning,
        UsbNonHidInfo,
    };
    use crate::vendor::VendorDriver;
    use std::collections::VecDeque;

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

    struct StubSingleBackend(Result<Vec<Result<Vec<u8>, TransportError>>, TransportError>);

    impl HidBackend for StubSingleBackend {
        fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
            unreachable!()
        }
        fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
            None
        }
        fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
            match &self.0 {
                Ok(pkts) => Ok(Box::new(StubTransport(pkts.clone().into()))),
                Err(e) => Err(e.clone()),
            }
        }
    }

    fn make_iface(path: &str, vid: u16, pid: u16, usage_page: u16, usage: u16) -> HidInterfaceInfo {
        HidInterfaceInfo {
            path: path.into(),
            vendor_id: vid,
            product_id: pid,
            serial_number: None,
            manufacturer: None,
            product: None,
            usage_page,
            usage,
            interface_number: 0,
        }
    }

    fn pid_rx(pid: u16) -> Vec<u8> {
        let mut rx = vec![0u8; 64];
        rx[0..19].copy_from_slice(&[
            0x02, 0x05, 0x00, 0x00, 0x00, 0x08, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00,
        ]);
        rx[19..21].copy_from_slice(&pid.to_le_bytes());
        rx
    }

    #[test]
    fn selects_ffa0_before_gamepad_and_rejects_other_vendors_or_non_matching_usages() {
        let both = vec![
            make_iface("/dev/hidraw0", EIGHTBITDO_VENDOR_ID, 0x3109, 0x0001, 0x0005),
            make_iface("/dev/hidraw1", EIGHTBITDO_VENDOR_ID, 0x3109, 0xffa0, 0x0002),
            make_iface("/dev/hidraw2", EIGHTBITDO_VENDOR_ID, 0x3109, 0xffa0, 0x0001),
        ];
        assert_eq!(
            select_eightbitdo_interface(EIGHTBITDO_VENDOR_ID, &both)
                .unwrap()
                .path,
            "/dev/hidraw2"
        );

        let ffa0_other = vec![
            make_iface("/dev/hidraw0", EIGHTBITDO_VENDOR_ID, 0x3109, 0x0001, 0x0005),
            make_iface("/dev/hidraw1", EIGHTBITDO_VENDOR_ID, 0x3109, 0xffa0, 0x0002),
        ];
        assert_eq!(
            select_eightbitdo_interface(EIGHTBITDO_VENDOR_ID, &ffa0_other)
                .unwrap()
                .path,
            "/dev/hidraw1"
        );

        let gamepad_only = vec![make_iface(
            "/dev/hidraw1",
            EIGHTBITDO_VENDOR_ID,
            0x3012,
            0x0001,
            0x0005,
        )];
        assert_eq!(
            select_eightbitdo_interface(EIGHTBITDO_VENDOR_ID, &gamepad_only)
                .unwrap()
                .path,
            "/dev/hidraw1"
        );

        let keyboard_only = vec![make_iface(
            "/dev/hidraw1",
            EIGHTBITDO_VENDOR_ID,
            0x5200,
            0x0001,
            0x0006,
        )];
        assert!(select_eightbitdo_interface(EIGHTBITDO_VENDOR_ID, &keyboard_only).is_none());
        assert!(select_eightbitdo_interface(0x046d, &both).is_none());
    }

    #[test]
    fn resolves_vendor_name_only_for_eightbitdo_vid() {
        let driver = EightBitDoDriver;
        assert_eq!(driver.vendor_name(EIGHTBITDO_VENDOR_ID), Some("8BitDo"));
        assert_eq!(driver.vendor_name(0x046d), None);
    }

    #[test]
    fn resolves_idle_dongle_and_direct_controller_models_with_fallbacks() {
        let driver = EightBitDoDriver;
        let idle_group = PhysicalDeviceGroup {
            physical_key: "usb-1".into(),
            vendor_id: EIGHTBITDO_VENDOR_ID,
            product_id: 0x3109,
            manufacturer: None,
            product: Some("IDLE".into()),
            interfaces: vec![make_iface(
                "/dev/hidraw1",
                EIGHTBITDO_VENDOR_ID,
                0x3109,
                0xffa0,
                0x0001,
            )],
        };
        let devices = driver
            .probe(
                &idle_group,
                &StubSingleBackend(Ok(vec![Ok(pid_rx(0x3013))])),
            )
            .unwrap();
        assert_eq!(devices[0].manufacturer, "8BitDo");
        assert_eq!(devices[0].model, "Ultimate 2.4G Receiver (Idle)");
        assert_eq!(devices[0].device_type, Some(DeviceType::Receiver));
        assert_eq!(
            devices[0].protocol,
            DeviceProtocol::Vendor {
                name: "8BitDo".into(),
                version: None,
            }
        );
        assert_eq!(devices[0].warning, None);

        // Unmapped PID on PID_IDLE falls back to USB product / "Receiver (Idle)"
        let devices_unmapped = driver
            .probe(
                &idle_group,
                &StubSingleBackend(Ok(vec![Ok(pid_rx(0x9999))])),
            )
            .unwrap();
        assert_eq!(devices_unmapped[0].model, "IDLE");
        assert_eq!(devices_unmapped[0].device_type, Some(DeviceType::Receiver));

        let direct_group = PhysicalDeviceGroup {
            physical_key: "usb-1".into(),
            vendor_id: EIGHTBITDO_VENDOR_ID,
            product_id: 0x3012,
            manufacturer: Some("8BitDo".into()),
            product: Some("8BitDo Ultimate wireless Controller for PC".into()),
            interfaces: vec![make_iface(
                "/dev/hidraw1",
                EIGHTBITDO_VENDOR_ID,
                0x3012,
                0x0001,
                0x0005,
            )],
        };
        let direct = driver
            .probe(
                &direct_group,
                &StubSingleBackend(Ok(vec![Ok(pid_rx(0x3012))])),
            )
            .unwrap();
        assert_eq!(direct[0].model, "Ultimate 2.4G");
        assert_eq!(direct[0].device_type, Some(DeviceType::Gamepad));
    }

    #[test]
    fn falls_back_to_usb_hid_with_warning_on_no_response_and_transport_errors() {
        let driver = EightBitDoDriver;
        let group = PhysicalDeviceGroup {
            physical_key: "usb-1".into(),
            vendor_id: EIGHTBITDO_VENDOR_ID,
            product_id: 0x3109,
            manufacturer: Some("8BitDo".into()),
            product: Some("IDLE".into()),
            interfaces: vec![make_iface(
                "/dev/hidraw1",
                EIGHTBITDO_VENDOR_ID,
                0x3109,
                0xffa0,
                0x0001,
            )],
        };

        let no_resp = driver
            .probe(&group, &StubSingleBackend(Ok(vec![])))
            .unwrap();
        assert_eq!(no_resp[0].protocol, DeviceProtocol::UsbHid);
        assert_eq!(no_resp[0].warning, Some(ProbeWarning::NoRespondingDevices));

        let perm = driver
            .probe(
                &group,
                &StubSingleBackend(Err(TransportError::PermissionDenied)),
            )
            .unwrap();
        assert_eq!(perm[0].protocol, DeviceProtocol::UsbHid);
        assert_eq!(perm[0].warning, Some(ProbeWarning::PermissionDenied));

        let io_err = driver
            .probe(
                &group,
                &StubSingleBackend(Err(TransportError::Io("vanished".into()))),
            )
            .unwrap();
        assert_eq!(
            io_err[0].warning,
            Some(ProbeWarning::ProtocolError("vanished".into()))
        );

        let timeout_err = driver
            .probe(&group, &StubSingleBackend(Err(TransportError::Timeout)))
            .unwrap();
        assert_eq!(timeout_err[0].warning, Some(ProbeWarning::ProbeTimeout));
    }

    #[test]
    fn propagates_firmware_version_supports_flag_and_missing_usb_product_fallbacks() {
        let driver = EightBitDoDriver;

        let mut start_cfg_ack = vec![0u8; 64];
        start_cfg_ack[0..6].copy_from_slice(&[0x02, 0x04, 0x04, 0x00, 0x13, 0x00]);
        let mut boot_ver = vec![0u8; 64];
        boot_ver[0..10]
            .copy_from_slice(&[0x02, 0x04, 0x04, 0x00, 0x14, 0x00, 0x02, 0x00, 0x00, 0x00]);
        boot_ver[18..20].copy_from_slice(&105u16.to_le_bytes());

        // Non-idle unmapped resolved_pid falls back to lookup_pid(group.product_id), with FW version
        let known_usb_group = PhysicalDeviceGroup {
            physical_key: "usb-1".into(),
            vendor_id: EIGHTBITDO_VENDOR_ID,
            product_id: 0x3012,
            manufacturer: None,
            product: None,
            interfaces: vec![make_iface(
                "/dev/hidraw1",
                EIGHTBITDO_VENDOR_ID,
                0x3012,
                0x0001,
                0x0005,
            )],
        };
        assert!(driver.supports(&known_usb_group));
        let resolved = driver
            .probe(
                &known_usb_group,
                &StubSingleBackend(Ok(vec![
                    Ok(pid_rx(0x9999)),
                    Ok(start_cfg_ack.clone()),
                    Ok(boot_ver),
                ])),
            )
            .unwrap();
        assert_eq!(resolved[0].model, "Ultimate 2.4G");
        assert_eq!(resolved[0].device_type, Some(DeviceType::Gamepad));
        assert_eq!(
            resolved[0].protocol,
            DeviceProtocol::Vendor {
                name: "8BitDo".into(),
                version: Some("8BitDo FW 1.05".into()),
            }
        );

        // Idle group with no product string and only StartConfig ACK falls back to "Receiver (Idle)"
        let bare_idle = PhysicalDeviceGroup {
            physical_key: "usb-2".into(),
            vendor_id: EIGHTBITDO_VENDOR_ID,
            product_id: PID_IDLE,
            manufacturer: None,
            product: None,
            interfaces: vec![make_iface(
                "/dev/hidraw2",
                EIGHTBITDO_VENDOR_ID,
                PID_IDLE,
                0xffa0,
                0x0001,
            )],
        };
        let idle_fallback = driver
            .probe(
                &bare_idle,
                &StubSingleBackend(Ok(vec![Ok(pid_rx(0x0000)), Ok(start_cfg_ack.clone())])),
            )
            .unwrap();
        assert_eq!(idle_fallback[0].model, "Receiver (Idle)");
        assert_eq!(idle_fallback[0].device_type, Some(DeviceType::Receiver));

        // Non-idle unmapped device with no USB product string falls back to "Unknown Device"
        let bare_unknown = PhysicalDeviceGroup {
            physical_key: "usb-3".into(),
            vendor_id: EIGHTBITDO_VENDOR_ID,
            product_id: 0x9998,
            manufacturer: None,
            product: None,
            interfaces: vec![make_iface(
                "/dev/hidraw3",
                EIGHTBITDO_VENDOR_ID,
                0x9998,
                0xffa0,
                0x0001,
            )],
        };
        let unknown_fallback = driver
            .probe(
                &bare_unknown,
                &StubSingleBackend(Ok(vec![Ok(pid_rx(0x9999)), Ok(start_cfg_ack)])),
            )
            .unwrap();
        assert_eq!(unknown_fallback[0].model, "Unknown Device");
        assert_eq!(unknown_fallback[0].device_type, Some(DeviceType::Gamepad));

        // Unsupported interface returns supports=false and probe=None
        let keyboard_group = PhysicalDeviceGroup {
            physical_key: "usb-4".into(),
            vendor_id: EIGHTBITDO_VENDOR_ID,
            product_id: 0x5200,
            manufacturer: None,
            product: Some("Retro Keyboard".into()),
            interfaces: vec![make_iface(
                "/dev/hidraw4",
                EIGHTBITDO_VENDOR_ID,
                0x5200,
                0x0001,
                0x0006,
            )],
        };
        assert!(!driver.supports(&keyboard_group));
        assert!(
            driver
                .probe(&keyboard_group, &StubSingleBackend(Ok(vec![])))
                .is_none()
        );
    }

    fn make_non_hid_info(
        vid: u16,
        pid: u16,
        manufacturer: Option<&str>,
        product: Option<&str>,
    ) -> UsbNonHidInfo {
        UsbNonHidInfo {
            physical_key: "1-2".into(),
            path: "/sys/bus/usb/devices/1-2".into(),
            vendor_id: vid,
            product_id: pid,
            bcd_device: Some("0114".into()),
            serial_number: Some("ABC123".into()),
            manufacturer: manufacturer.map(str::to_string),
            product: product.map(str::to_string),
            protocol: DeviceProtocol::XInput,
        }
    }

    #[test]
    fn resolves_eightbitdo_xinput_devices_with_uniform_status_and_fallbacks() {
        let driver = EightBitDoDriver;

        let spoofed_ultimate = driver
            .resolve_non_hid(&make_non_hid_info(
                EIGHTBITDO_VENDOR_ID,
                0x3106,
                Some("Microsoft"),
                Some("Controller"),
            ))
            .expect("expected 8BitDo XInput device to resolve");
        assert_eq!(spoofed_ultimate.manufacturer, "8BitDo");
        assert_eq!(spoofed_ultimate.model, "Ultimate 2.4G");
        assert_eq!(spoofed_ultimate.vendor_id, EIGHTBITDO_VENDOR_ID);
        assert_eq!(spoofed_ultimate.product_id, 0x3106);
        assert_eq!(spoofed_ultimate.bcd_device, Some("0114".into()));
        assert_eq!(spoofed_ultimate.serial_number, Some("ABC123".into()));
        assert_eq!(spoofed_ultimate.protocol, DeviceProtocol::XInput);
        assert_eq!(spoofed_ultimate.device_type, Some(DeviceType::Gamepad));
        assert_eq!(spoofed_ultimate.path, "/sys/bus/usb/devices/1-2");
        assert_eq!(spoofed_ultimate.status, "Not configurable via HID");

        let receiver = driver
            .resolve_non_hid(&make_non_hid_info(EIGHTBITDO_VENDOR_ID, 0x310b, None, None))
            .expect("expected 8BitDo XInput receiver to resolve");
        assert_eq!(receiver.manufacturer, "8BitDo");
        assert_eq!(receiver.model, "XInput Wireless Receiver");
        assert_eq!(receiver.device_type, Some(DeviceType::Receiver));
        assert_eq!(receiver.status, "Not configurable via HID");

        let fallback_hid_pid = driver
            .resolve_non_hid(&make_non_hid_info(EIGHTBITDO_VENDOR_ID, 0x3012, None, None))
            .expect("expected fallback to lookup_pid");
        assert_eq!(fallback_hid_pid.model, "Ultimate 2.4G");
        assert_eq!(fallback_hid_pid.device_type, Some(DeviceType::Gamepad));
        assert_eq!(fallback_hid_pid.status, "Not configurable via HID");

        let fallback_product = driver
            .resolve_non_hid(&make_non_hid_info(
                EIGHTBITDO_VENDOR_ID,
                0x9999,
                None,
                Some("8BitDo Custom XInput"),
            ))
            .expect("expected fallback to USB product name");
        assert_eq!(fallback_product.model, "8BitDo Custom XInput");
        assert_eq!(fallback_product.device_type, Some(DeviceType::Gamepad));
        assert_eq!(fallback_product.status, "Not configurable via HID");

        let fallback_unknown = driver
            .resolve_non_hid(&make_non_hid_info(EIGHTBITDO_VENDOR_ID, 0x9999, None, None))
            .expect("expected fallback to Unknown Device");
        assert_eq!(fallback_unknown.model, "Unknown Device");
        assert_eq!(fallback_unknown.device_type, Some(DeviceType::Gamepad));
        assert_eq!(fallback_unknown.status, "Not configurable via HID");

        assert!(
            driver
                .resolve_non_hid(&make_non_hid_info(
                    0x045e,
                    0x028e,
                    Some("Microsoft"),
                    Some("Xbox 360 Controller"),
                ))
                .is_none()
        );

        let mut uvc_same_vid =
            make_non_hid_info(EIGHTBITDO_VENDOR_ID, 0x3106, Some("8BitDo"), Some("Webcam"));
        uvc_same_vid.protocol = DeviceProtocol::UsbVideo;
        assert!(driver.resolve_non_hid(&uvc_same_vid).is_none());
    }

    #[test]
    fn inspect_seeds_firmware_from_protocol_and_reports_open_permission_denied() {
        use crate::capabilities::{
            DeviceCapability, FirmwareComponent, FirmwareEntityType, FirmwareInfo,
        };

        let driver = EightBitDoDriver;
        let group = PhysicalDeviceGroup {
            physical_key: "usb-1".into(),
            vendor_id: EIGHTBITDO_VENDOR_ID,
            product_id: 0x3012,
            manufacturer: Some("8BitDo".into()),
            product: Some("Ultimate 2.4G".into()),
            interfaces: vec![make_iface(
                "/dev/hidraw1",
                EIGHTBITDO_VENDOR_ID,
                0x3012,
                0xffa0,
                0x0001,
            )],
        };
        let device = HidDevice {
            id: "2dc8:3012@usb-1".into(),
            manufacturer: "8BitDo".into(),
            model: "Ultimate 2.4G".into(),
            vendor_id: EIGHTBITDO_VENDOR_ID,
            product_id: 0x3012,
            protocol: DeviceProtocol::Vendor {
                name: "8BitDo".into(),
                version: Some("8BitDo FW 1.05".into()),
            },
            device_type: Some(DeviceType::Gamepad),
            slot: None,
            path: "/dev/hidraw1".into(),
            warning: None,
        };

        let details = driver
            .inspect(
                &device,
                &group,
                &StubSingleBackend(Err(TransportError::PermissionDenied)),
            )
            .expect("expected EightBitDoDriver::inspect to return Some");

        assert_eq!(details.capabilities, vec![DeviceCapability::Firmware]);
        assert_eq!(
            details.telemetry.firmware,
            Some(FirmwareInfo {
                components: vec![FirmwareComponent {
                    entity_type: FirmwareEntityType::Main,
                    prefix: None,
                    version: "8BitDo FW 1.05".into(),
                }],
            })
        );
        assert_eq!(details.warnings, vec![ProbeWarning::PermissionDenied]);

        // When open succeeds, seeded firmware is preserved and channel 0x04 slot is queried
        let mut start_cfg_ack = vec![0u8; 64];
        start_cfg_ack[0..6].copy_from_slice(&[0x02, 0x04, 0x04, 0x00, 0x13, 0x00]);
        let mut slot_rx = vec![0u8; 64];
        slot_rx[0..8].copy_from_slice(&[0x02, 0x04, 0x04, 0x00, 0x02, 0x00, 0x14, 0x00]);
        slot_rx[18..20].copy_from_slice(&3u16.to_le_bytes());

        let live_details = driver
            .inspect(
                &device,
                &group,
                &StubSingleBackend(Ok(vec![Ok(start_cfg_ack), Ok(slot_rx)])),
            )
            .expect("expected EightBitDoDriver::inspect to return Some");
        assert_eq!(
            live_details.capabilities,
            vec![
                DeviceCapability::Firmware,
                DeviceCapability::OnboardProfiles {
                    slot_count: Some(3)
                },
            ]
        );
        assert_eq!(
            live_details
                .telemetry
                .profile
                .as_ref()
                .and_then(|p| p.active_slot),
            Some(3)
        );
        assert!(live_details.warnings.is_empty());
    }
}
