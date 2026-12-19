use crate::backend::{HidBackend, HidapiBackend, NonHidBackend, default_non_hid_backend};
use crate::capabilities::{
    DeviceCapability, DeviceInspection, DeviceTelemetry, FirmwareComponent, FirmwareEntityType,
    FirmwareInfo, InspectError, InspectedDevice,
};
use crate::discovery::{DiscoveredHidEntry, DiscoveryWithGroups, discover_devices_with_groups};
use crate::model::{DeviceProtocol, NonHidDevice};
use crate::vendor::VendorRegistry;

pub(crate) enum ResolvedTarget {
    Hid(DiscoveredHidEntry),
    NonHid(NonHidDevice),
}

pub(crate) fn resolve_target(
    target: &str,
    mut discovered: DiscoveryWithGroups,
) -> Result<ResolvedTarget, InspectError> {
    if let Some(pos) = discovered.hid.iter().position(|e| e.device.id == target) {
        return Ok(ResolvedTarget::Hid(discovered.hid.swap_remove(pos)));
    }
    if let Some(pos) = discovered.non_hid.iter().position(|d| d.id == target) {
        return Ok(ResolvedTarget::NonHid(discovered.non_hid.swap_remove(pos)));
    }

    if let Some((path_part, slot_str)) = target.rsplit_once(':')
        && let Ok(slot_num) = slot_str.parse::<u8>()
    {
        let matching_indices: Vec<usize> = discovered
            .hid
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| {
                (entry.device.path == path_part && entry.device.slot == Some(slot_num))
                    .then_some(idx)
            })
            .collect();
        match matching_indices.len() {
            0 => {}
            1 => {
                return Ok(ResolvedTarget::Hid(
                    discovered.hid.swap_remove(matching_indices[0]),
                ));
            }
            _ => {
                let candidates = matching_indices
                    .into_iter()
                    .map(|idx| discovered.hid[idx].device.id.clone())
                    .collect();
                return Err(InspectError::AmbiguousTarget {
                    target: target.to_string(),
                    candidates,
                });
            }
        }
    }

    enum MatchIndex {
        Hid(usize),
        NonHid(usize),
    }

    let mut matches = Vec::new();
    for (idx, entry) in discovered.hid.iter().enumerate() {
        if entry.device.path == target {
            matches.push(MatchIndex::Hid(idx));
        }
    }
    for (idx, dev) in discovered.non_hid.iter().enumerate() {
        if dev.path == target {
            matches.push(MatchIndex::NonHid(idx));
        }
    }

    match matches.len() {
        0 => Err(InspectError::NotFound {
            target: target.to_string(),
        }),
        1 => match matches.pop().expect("single match") {
            MatchIndex::Hid(idx) => Ok(ResolvedTarget::Hid(discovered.hid.swap_remove(idx))),
            MatchIndex::NonHid(idx) => {
                Ok(ResolvedTarget::NonHid(discovered.non_hid.swap_remove(idx)))
            }
        },
        _ => {
            let candidates = matches
                .into_iter()
                .map(|m| match m {
                    MatchIndex::Hid(idx) => discovered.hid[idx].device.id.clone(),
                    MatchIndex::NonHid(idx) => discovered.non_hid[idx].id.clone(),
                })
                .collect();
            Err(InspectError::AmbiguousTarget {
                target: target.to_string(),
                candidates,
            })
        }
    }
}

fn inspect_hid_entry(
    entry: DiscoveredHidEntry,
    hid_backend: &dyn HidBackend,
    registry: &VendorRegistry,
) -> DeviceInspection {
    let details = if matches!(entry.device.protocol, DeviceProtocol::Vendor { .. }) {
        registry.inspect(&entry.device, &entry.group, hid_backend)
    } else {
        None
    };

    let (capabilities, telemetry, warnings) = match details {
        Some(details) => (details.capabilities, details.telemetry, details.warnings),
        None => (
            Vec::new(),
            DeviceTelemetry::default(),
            entry.device.warning.clone().into_iter().collect(),
        ),
    };

    DeviceInspection {
        device: InspectedDevice::Hid(entry.device),
        capabilities,
        telemetry,
        warnings,
    }
}

fn format_bcd_device_version(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() == 4 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("{}.{}", &trimmed[..2], &trimmed[2..]))
    } else {
        Some(trimmed.to_string())
    }
}

fn inspect_non_hid_device(device: NonHidDevice) -> DeviceInspection {
    let version = device
        .bcd_device
        .as_deref()
        .and_then(format_bcd_device_version);

    let (capabilities, telemetry) = match version {
        Some(version) => (
            vec![DeviceCapability::Firmware],
            DeviceTelemetry {
                firmware: Some(FirmwareInfo {
                    components: vec![FirmwareComponent {
                        entity_type: FirmwareEntityType::Hardware,
                        prefix: Some("USB".to_string()),
                        version,
                    }],
                }),
                ..Default::default()
            },
        ),
        None => (Vec::new(), DeviceTelemetry::default()),
    };

    DeviceInspection {
        device: InspectedDevice::NonHid(device),
        capabilities,
        telemetry,
        warnings: Vec::new(),
    }
}

/// Inspects a single device identified by canonical `id`, `path:slot`, or `path`
/// using the supplied backends and vendor driver registry.
pub fn inspect_device_with(
    target: &str,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
) -> Result<DeviceInspection, InspectError> {
    let target = target.trim();
    if target.is_empty() {
        return Err(InspectError::NotFound {
            target: String::new(),
        });
    }

    let discovered = discover_devices_with_groups(hid_backend, non_hid_backend, registry)?;
    match resolve_target(target, discovered)? {
        ResolvedTarget::Hid(entry) => Ok(inspect_hid_entry(entry, hid_backend, registry)),
        ResolvedTarget::NonHid(device) => Ok(inspect_non_hid_device(device)),
    }
}

/// Inspects a single device identified by canonical `id`, `path:slot`, or `path`
/// using the supplied backends and the default vendor driver registry.
pub fn inspect_device_with_backends(
    target: &str,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
) -> Result<DeviceInspection, InspectError> {
    inspect_device_with(
        target,
        hid_backend,
        non_hid_backend,
        &VendorRegistry::default(),
    )
}

/// Inspects a single device identified by canonical `id`, `path:slot`, or `path`
/// via the platform backends and the default vendor driver registry.
pub fn inspect_device(target: &str) -> Result<DeviceInspection, InspectError> {
    let hid_backend = HidapiBackend::new()?;
    let non_hid_backend = default_non_hid_backend();
    inspect_device_with_backends(target, &hid_backend, non_hid_backend.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{DiscoveryError, HidTransport, TransportError};
    use crate::capabilities::{BatteryChargeState, BatteryLevel};
    use crate::model::{HidInterfaceInfo, ProbeWarning, UsbNonHidInfo};
    use std::collections::HashMap;

    const REPORT_LONG: u8 = 0x11;
    const SW_ID: u8 = 0x0A;

    fn hidpp_reply(
        device_index: u8,
        feature_index: u8,
        function_id: u8,
        payload: &[u8],
    ) -> Vec<u8> {
        let mut pkt = vec![0u8; 20];
        pkt[0] = REPORT_LONG;
        pkt[1] = device_index;
        pkt[2] = feature_index;
        pkt[3] = ((function_id & 0x0F) << 4) | SW_ID;
        let len = payload.len().min(16);
        pkt[4..4 + len].copy_from_slice(&payload[..len]);
        pkt
    }

    struct SlotDeviceMock {
        name: &'static str,
        device_type: u8,
        battery_pct: u8,
        dpi_current: u16,
    }

    struct ReceiverMockTransport {
        slots: HashMap<u8, SlotDeviceMock>,
        next_reply: Option<Result<Vec<u8>, TransportError>>,
    }

    impl ReceiverMockTransport {
        fn new(slots: HashMap<u8, SlotDeviceMock>) -> Self {
            Self {
                slots,
                next_reply: None,
            }
        }
    }

    impl HidTransport for ReceiverMockTransport {
        fn write(&mut self, data: &[u8]) -> Result<usize, TransportError> {
            let dev = data[1];
            let feat = data[2];
            let func = (data[3] >> 4) & 0x0F;

            let Some(slot) = self.slots.get(&dev) else {
                self.next_reply = Some(Err(TransportError::Timeout));
                return Ok(data.len());
            };

            let reply = match (feat, func) {
                // IRoot::getFeature(feature_id)
                (0x00, 0x00) => {
                    let feature_id = u16::from_be_bytes([data[4], data[5]]);
                    let idx = match feature_id {
                        0x0001 => 0x01, // IFeatureSet
                        0x0005 => 0x02, // DeviceName
                        0x1004 => 0x03, // UnifiedBattery
                        0x2201 => 0x04, // AdjustableDPI
                        _ => 0x00,
                    };
                    Ok(hidpp_reply(dev, 0x00, 0x00, &[idx]))
                }
                // IRoot::ping -> HID++ 4.5
                (0x00, 0x01) => Ok(hidpp_reply(dev, 0x00, 0x01, &[4, 5, data[6]])),
                // IFeatureSet::getCount -> 4 features matching indices 1..=4
                (0x01, 0x00) => Ok(hidpp_reply(dev, 0x01, 0x00, &[4])),
                // IFeatureSet::getFeatureID
                (0x01, 0x01) => match data[4] {
                    1 => Ok(hidpp_reply(dev, 0x01, 0x01, &[0x00, 0x01])),
                    2 => Ok(hidpp_reply(dev, 0x01, 0x01, &[0x00, 0x05])),
                    3 => Ok(hidpp_reply(dev, 0x01, 0x01, &[0x10, 0x04])),
                    4 => Ok(hidpp_reply(dev, 0x01, 0x01, &[0x22, 0x01])),
                    _ => Err(TransportError::Timeout),
                },
                // DeviceName::getCount
                (0x02, 0x00) => Ok(hidpp_reply(dev, 0x02, 0x00, &[slot.name.len() as u8])),
                // DeviceName::getName
                (0x02, 0x01) => {
                    let offset = data[4] as usize;
                    let bytes = slot.name.as_bytes();
                    let chunk = if offset < bytes.len() {
                        &bytes[offset..bytes.len().min(offset + 16)]
                    } else {
                        &[]
                    };
                    Ok(hidpp_reply(dev, 0x02, 0x01, chunk))
                }
                // DeviceName::getDeviceType
                (0x02, 0x02) => Ok(hidpp_reply(dev, 0x02, 0x02, &[slot.device_type])),
                // UnifiedBattery::getCapabilities
                (0x03, 0x00) => Ok(hidpp_reply(dev, 0x03, 0x00, &[0x00, 0x02])),
                // UnifiedBattery::getStatus
                (0x03, 0x01) => Ok(hidpp_reply(
                    dev,
                    0x03,
                    0x01,
                    &[slot.battery_pct, 0x04, 0x00],
                )),
                // AdjustableDPI::getSensorDpiList
                (0x04, 0x01) => Ok(hidpp_reply(
                    dev,
                    0x04,
                    0x01,
                    &[0x00, 0x01, 0x90, 0x03, 0x20],
                )),
                // AdjustableDPI::getSensorDpi
                (0x04, 0x02) => {
                    let dpi = slot.dpi_current.to_be_bytes();
                    Ok(hidpp_reply(
                        dev,
                        0x04,
                        0x02,
                        &[0x00, dpi[0], dpi[1], 0x03, 0x20],
                    ))
                }
                _ => Err(TransportError::Timeout),
            };
            self.next_reply = Some(reply);
            Ok(data.len())
        }

        fn read_timeout(
            &mut self,
            buf: &mut [u8],
            _timeout_ms: i32,
        ) -> Result<usize, TransportError> {
            match self.next_reply.take() {
                Some(Ok(pkt)) => {
                    let n = pkt.len().min(buf.len());
                    buf[..n].copy_from_slice(&pkt[..n]);
                    Ok(n)
                }
                Some(Err(err)) => Err(err),
                None => Err(TransportError::Timeout),
            }
        }
    }

    enum MockOpen {
        Receiver(Vec<(u8, SlotDeviceMock)>),
        Error(TransportError),
    }

    struct StubHidBackend {
        interfaces: Vec<HidInterfaceInfo>,
        keys: HashMap<String, String>,
        opens: HashMap<String, MockOpen>,
    }

    impl HidBackend for StubHidBackend {
        fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
            Ok(self.interfaces.clone())
        }

        fn physical_key(&self, iface: &HidInterfaceInfo) -> Option<String> {
            self.keys.get(&iface.path).cloned()
        }

        fn open(&self, path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
            match self.opens.get(path) {
                Some(MockOpen::Receiver(slots)) => {
                    let map = slots
                        .iter()
                        .map(|(idx, s)| {
                            (
                                *idx,
                                SlotDeviceMock {
                                    name: s.name,
                                    device_type: s.device_type,
                                    battery_pct: s.battery_pct,
                                    dpi_current: s.dpi_current,
                                },
                            )
                        })
                        .collect();
                    Ok(Box::new(ReceiverMockTransport::new(map)))
                }
                Some(MockOpen::Error(err)) => Err(err.clone()),
                None => Err(TransportError::Io("unexpected open".into())),
            }
        }
    }

    struct StubNonHidBackend(Vec<UsbNonHidInfo>);

    impl NonHidBackend for StubNonHidBackend {
        fn enumerate(&self) -> Result<Vec<UsbNonHidInfo>, DiscoveryError> {
            Ok(self.0.clone())
        }
    }

    fn receiver_backend() -> (StubHidBackend, StubNonHidBackend) {
        let interfaces = vec![HidInterfaceInfo {
            path: "/dev/hidraw2".into(),
            vendor_id: 0x046d,
            product_id: 0xc547,
            serial_number: None,
            manufacturer: Some("Logitech".into()),
            product: Some("USB Receiver".into()),
            usage_page: 0xff00,
            usage: 0x0002,
            interface_number: 2,
        }];
        let keys = HashMap::from([(
            "/dev/hidraw2".into(),
            "/sys/devices/pci0000:00/0000:00:14.0/usb3/3-2/3-2.3".into(),
        )]);
        let opens = HashMap::from([(
            "/dev/hidraw2".into(),
            MockOpen::Receiver(vec![
                (
                    1,
                    SlotDeviceMock {
                        name: "PRO X SUPERLIGHT 2",
                        device_type: 3, // Mouse
                        battery_pct: 84,
                        dpi_current: 1600,
                    },
                ),
                (
                    2,
                    SlotDeviceMock {
                        name: "G915 X",
                        device_type: 0, // Keyboard
                        battery_pct: 62,
                        dpi_current: 400,
                    },
                ),
            ]),
        )]);
        (
            StubHidBackend {
                interfaces,
                keys,
                opens,
            },
            StubNonHidBackend(vec![]),
        )
    }

    #[test]
    fn resolves_by_canonical_id_and_path_slot_on_multi_slot_receiver() {
        let (hid_backend, non_hid_backend) = receiver_backend();

        let by_id =
            inspect_device_with_backends("046d:c547@3-2.3:1", &hid_backend, &non_hid_backend)
                .expect("expected canonical id to resolve slot 1");
        match &by_id.device {
            InspectedDevice::Hid(dev) => {
                assert_eq!(dev.id, "046d:c547@3-2.3:1");
                assert_eq!(dev.model, "PRO X SUPERLIGHT 2");
                assert_eq!(dev.slot, Some(1));
            }
            InspectedDevice::NonHid(_) => panic!("expected HID device"),
        }
        assert_eq!(
            by_id.capabilities,
            vec![
                DeviceCapability::Battery,
                DeviceCapability::Dpi {
                    min: Some(400),
                    max: Some(800),
                    step: None,
                    presets: vec![400, 800],
                },
            ]
        );
        assert_eq!(
            by_id.telemetry.battery.as_ref().and_then(|b| b.percentage),
            Some(84)
        );
        assert_eq!(
            by_id.telemetry.battery.as_ref().and_then(|b| b.level),
            Some(BatteryLevel::Good)
        );
        assert_eq!(
            by_id.telemetry.battery.as_ref().map(|b| b.charging_state),
            Some(BatteryChargeState::Discharging)
        );
        assert_eq!(by_id.telemetry.dpi.as_ref().map(|d| d.current), Some(1600));

        let by_path_slot =
            inspect_device_with_backends("/dev/hidraw2:2", &hid_backend, &non_hid_backend)
                .expect("expected path:slot to resolve slot 2");
        match &by_path_slot.device {
            InspectedDevice::Hid(dev) => {
                assert_eq!(dev.id, "046d:c547@3-2.3:2");
                assert_eq!(dev.model, "G915 X");
                assert_eq!(dev.slot, Some(2));
            }
            InspectedDevice::NonHid(_) => panic!("expected HID device"),
        }
        assert_eq!(
            by_path_slot
                .telemetry
                .battery
                .as_ref()
                .and_then(|b| b.percentage),
            Some(62)
        );
    }

    #[test]
    fn returns_ambiguous_target_when_multiple_devices_share_path_and_not_found_on_missing_or_empty()
    {
        let (hid_backend, non_hid_backend) = receiver_backend();

        let err = inspect_device_with_backends("/dev/hidraw2", &hid_backend, &non_hid_backend)
            .expect_err("expected AmbiguousTarget for shared receiver path");
        assert_eq!(
            err,
            InspectError::AmbiguousTarget {
                target: "/dev/hidraw2".into(),
                candidates: vec!["046d:c547@3-2.3:1".into(), "046d:c547@3-2.3:2".into()],
            }
        );

        assert_eq!(
            inspect_device_with_backends("", &hid_backend, &non_hid_backend),
            Err(InspectError::NotFound {
                target: String::new(),
            })
        );
        assert_eq!(
            inspect_device_with_backends("   ", &hid_backend, &non_hid_backend),
            Err(InspectError::NotFound {
                target: String::new(),
            })
        );
        assert_eq!(
            inspect_device_with_backends("missing", &hid_backend, &non_hid_backend),
            Err(InspectError::NotFound {
                target: "missing".into(),
            })
        );
    }

    #[test]
    fn inspects_generic_usb_hid_and_non_hid_devices_including_colons_in_sysfs_path() {
        let hid_backend = StubHidBackend {
            interfaces: vec![
                HidInterfaceInfo {
                    path: "/dev/hidraw1".into(),
                    vendor_id: 0x9886,
                    product_id: 0x004f,
                    serial_number: None,
                    manufacturer: Some("ASTRO Gaming".into()),
                    product: Some("ASTRO A30".into()),
                    usage_page: 0x0001,
                    usage: 0x0006,
                    interface_number: 3,
                },
                HidInterfaceInfo {
                    path: "/dev/hidraw3".into(),
                    vendor_id: 0x046d,
                    product_id: 0xc547,
                    serial_number: None,
                    manufacturer: Some("Logitech".into()),
                    product: Some("USB Receiver".into()),
                    usage_page: 0xff00,
                    usage: 0x0002,
                    interface_number: 2,
                },
            ],
            keys: HashMap::from([
                ("/dev/hidraw1".into(), "/sys/devices/usb3/3-1".into()),
                ("/dev/hidraw3".into(), "/sys/devices/usb3/3-4".into()),
            ]),
            opens: HashMap::from([(
                "/dev/hidraw3".into(),
                MockOpen::Error(TransportError::PermissionDenied),
            )]),
        };

        let non_hid_backend = StubNonHidBackend(vec![
            UsbNonHidInfo {
                physical_key: "/sys/bus/usb/devices/pci0000:00/3-2.1".into(),
                path: "/sys/bus/usb/devices/pci0000:00/3-2.1".into(),
                vendor_id: 0x2dc8,
                product_id: 0x3106,
                bcd_device: Some("0200".into()),
                serial_number: None,
                manufacturer: Some("Microsoft".into()),
                product: Some("Controller".into()),
                protocol: DeviceProtocol::XInput,
            },
            UsbNonHidInfo {
                physical_key: "/sys/bus/usb/devices/3-2.2".into(),
                path: "/sys/bus/usb/devices/3-2.2".into(),
                vendor_id: 0x046d,
                product_id: 0x085e,
                bcd_device: None,
                serial_number: None,
                manufacturer: Some("Logitech".into()),
                product: Some("BRIO".into()),
                protocol: DeviceProtocol::UsbVideo,
            },
            UsbNonHidInfo {
                physical_key: "/sys/bus/usb/devices/3-2.3".into(),
                path: "/sys/bus/usb/devices/3-2.3".into(),
                vendor_id: 0x045e,
                product_id: 0x028e,
                bcd_device: Some("1.2".into()),
                serial_number: None,
                manufacturer: Some("Microsoft".into()),
                product: Some("Xbox 360 Controller".into()),
                protocol: DeviceProtocol::XInput,
            },
        ]);

        // Generic USB/HID device
        let generic = inspect_device_with_backends("9886:004f@3-1", &hid_backend, &non_hid_backend)
            .expect("expected generic USB/HID device to resolve");
        assert!(generic.capabilities.is_empty());
        assert_eq!(generic.telemetry, DeviceTelemetry::default());
        assert!(generic.warnings.is_empty());

        // Fallback USB/HID device that hit PermissionDenied during initial probe
        let perm_denied =
            inspect_device_with_backends("/dev/hidraw3", &hid_backend, &non_hid_backend)
                .expect("expected fallback HID device to resolve");
        assert!(perm_denied.capabilities.is_empty());
        assert_eq!(perm_denied.telemetry, DeviceTelemetry::default());
        assert_eq!(perm_denied.warnings, vec![ProbeWarning::PermissionDenied]);

        // NonHidDevice with 4-hex bcd_device and colon in sysfs path (resolved by ID and by path)
        let by_id = inspect_device_with_backends("2dc8:3106@3-2.1", &hid_backend, &non_hid_backend)
            .expect("expected NonHidDevice to resolve by ID");
        let by_path = inspect_device_with_backends(
            "/sys/bus/usb/devices/pci0000:00/3-2.1",
            &hid_backend,
            &non_hid_backend,
        )
        .expect("expected NonHidDevice with colon in sysfs path to resolve by path");
        assert_eq!(by_id, by_path);
        assert_eq!(by_id.capabilities, vec![DeviceCapability::Firmware]);
        assert_eq!(
            by_id.telemetry.firmware,
            Some(FirmwareInfo {
                components: vec![FirmwareComponent {
                    entity_type: FirmwareEntityType::Hardware,
                    prefix: Some("USB".into()),
                    version: "02.00".into(),
                }],
            })
        );
        assert!(by_id.warnings.is_empty());

        // NonHidDevice with bcd_device: None
        let no_bcd =
            inspect_device_with_backends("046d:085e@3-2.2", &hid_backend, &non_hid_backend)
                .expect("expected NonHidDevice without bcd_device to resolve");
        assert!(no_bcd.capabilities.is_empty());
        assert_eq!(no_bcd.telemetry.firmware, None);

        // NonHidDevice with non-4-hex bcd_device: Some("1.2")
        let raw_bcd =
            inspect_device_with_backends("045e:028e@3-2.3", &hid_backend, &non_hid_backend)
                .expect("expected NonHidDevice with non-4-hex bcd_device to resolve");
        assert_eq!(raw_bcd.capabilities, vec![DeviceCapability::Firmware]);
        assert_eq!(
            raw_bcd.telemetry.firmware,
            Some(FirmwareInfo {
                components: vec![FirmwareComponent {
                    entity_type: FirmwareEntityType::Hardware,
                    prefix: Some("USB".into()),
                    version: "1.2".into(),
                }],
            })
        );
    }

    #[test]
    fn handles_declining_vendor_driver_whitespace_bcd_and_discovery_errors() {
        use crate::model::{HidDevice, PhysicalDeviceGroup};
        use crate::vendor::VendorDriver;

        struct DecliningVendorDriver;
        impl VendorDriver for DecliningVendorDriver {
            fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
                group.vendor_id == 0x1234
            }

            fn probe(
                &self,
                _group: &PhysicalDeviceGroup,
                _backend: &dyn HidBackend,
            ) -> Option<Vec<HidDevice>> {
                Some(vec![HidDevice {
                    id: String::new(),
                    manufacturer: "Acme".into(),
                    model: "Custom".into(),
                    vendor_id: 0x1234,
                    product_id: 0x5678,
                    protocol: DeviceProtocol::Vendor {
                        name: "CustomProto".into(),
                        version: Some("1.0".into()),
                    },
                    device_type: None,
                    slot: None,
                    path: "/dev/hidraw9".into(),
                    warning: Some(ProbeWarning::ProbeTimeout),
                }])
            }
        }

        let hid_backend = StubHidBackend {
            interfaces: vec![HidInterfaceInfo {
                path: "/dev/hidraw9".into(),
                vendor_id: 0x1234,
                product_id: 0x5678,
                serial_number: None,
                manufacturer: Some("Acme".into()),
                product: Some("Custom".into()),
                usage_page: 0xff00,
                usage: 0x0001,
                interface_number: 0,
            }],
            keys: HashMap::from([("/dev/hidraw9".into(), "usb-9".into())]),
            opens: HashMap::new(),
        };
        let non_hid_backend = StubNonHidBackend(vec![UsbNonHidInfo {
            physical_key: "usb-10".into(),
            path: "/sys/bus/usb/devices/3-10".into(),
            vendor_id: 0x045e,
            product_id: 0x028e,
            bcd_device: Some("   ".into()),
            serial_number: None,
            manufacturer: None,
            product: None,
            protocol: DeviceProtocol::XInput,
        }]);
        let registry = VendorRegistry::new(vec![Box::new(DecliningVendorDriver)]);

        let declined = inspect_device_with(
            " 1234:5678@usb-9 ",
            &hid_backend,
            &non_hid_backend,
            &registry,
        )
        .expect("expected declining vendor driver to still return DeviceInspection");
        assert!(declined.capabilities.is_empty());
        assert_eq!(declined.telemetry, DeviceTelemetry::default());
        assert_eq!(declined.warnings, vec![ProbeWarning::ProbeTimeout]);

        let blank_bcd = inspect_device_with(
            "/sys/bus/usb/devices/3-10",
            &hid_backend,
            &non_hid_backend,
            &registry,
        )
        .expect("expected NonHidDevice with whitespace bcd_device to resolve");
        assert!(blank_bcd.capabilities.is_empty());
        assert_eq!(blank_bcd.telemetry.firmware, None);

        struct FailingHidBackend;
        impl HidBackend for FailingHidBackend {
            fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
                Err(DiscoveryError::EnumerationFailed("hidapi error".into()))
            }

            fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
                None
            }

            fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
                unreachable!()
            }
        }

        let err = inspect_device_with_backends("any", &FailingHidBackend, &non_hid_backend)
            .expect_err("expected discovery error to propagate");
        assert_eq!(
            err,
            InspectError::Discovery(DiscoveryError::EnumerationFailed("hidapi error".into()))
        );
    }
}
