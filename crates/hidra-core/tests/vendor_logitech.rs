mod common;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use hidra_core::backend::{DiscoveryError, HidBackend, HidTransport, TransportError};
use hidra_core::backup::{DeviceSnapshot, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot};
use hidra_core::capabilities::{DeviceCapability, DeviceTelemetry, ProfileMode};
use hidra_core::model::{
    DeviceProtocol, DeviceType, HidDevice, HidInterfaceInfo, PhysicalDeviceGroup, ProbeWarning,
};
use hidra_core::session::{ConfigChange, SessionError};
use hidra_core::vendor::VendorDriver;
use hidra_core::vendor::logitech::hidpp::{is_known_receiver_pid, probe_hidpp_devices};
use hidra_core::vendor::logitech::{LOGITECH_VENDOR_ID, LogitechDriver, select_hidpp_interface};
use rstest::rstest;

use common::{MockTransport, StubHidBackend, StubTransport, hidpp_reply, hidpp2_error};

const SW_ID: u8 = 0x0A;
const MAX_SKIPPED_PACKETS: usize = 32;

struct IfaceSpec<'a> {
    path: &'a str,
    vid: u16,
    pid: u16,
    serial: Option<&'a str>,
    mfg: Option<&'a str>,
    prod: Option<&'a str>,
    usage_page: u16,
    usage: u16,
    interface_number: i32,
}

fn make_iface(spec: IfaceSpec<'_>) -> HidInterfaceInfo {
    HidInterfaceInfo {
        path: spec.path.to_string(),
        vendor_id: spec.vid,
        product_id: spec.pid,
        serial_number: spec.serial.map(str::to_string),
        manufacturer: spec.mfg.map(str::to_string),
        product: spec.prod.map(str::to_string),
        usage_page: spec.usage_page,
        usage: spec.usage,
        interface_number: spec.interface_number,
    }
}

struct RecordingBackend {
    opened_paths: RefCell<Vec<String>>,
    result: Result<VecDeque<Result<Vec<u8>, TransportError>>, TransportError>,
}

impl RecordingBackend {
    fn ok(responses: Vec<Result<Vec<u8>, TransportError>>) -> Self {
        Self {
            opened_paths: RefCell::new(Vec::new()),
            result: Ok(responses.into()),
        }
    }

    fn err(err: TransportError) -> Self {
        Self {
            opened_paths: RefCell::new(Vec::new()),
            result: Err(err),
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
        match &self.result {
            Ok(responses) => Ok(Box::new(StubTransport(responses.clone()))),
            Err(err) => Err(err.clone()),
        }
    }
}

#[rstest]
#[case::prefers_long_over_short(
    0x046d,
    vec![
        make_iface(IfaceSpec { path: "/dev/hidraw2", vid: 0x046d, pid: 0xc547, serial: None, mfg: None, prod: None, usage_page: 0x0001, usage: 0x0002, interface_number: 0 }),
        make_iface(IfaceSpec { path: "/dev/hidraw3", vid: 0x046d, pid: 0xc547, serial: None, mfg: None, prod: None, usage_page: 0xff00, usage: 0x0001, interface_number: 2 }),
        make_iface(IfaceSpec { path: "/dev/hidraw4", vid: 0x046d, pid: 0xc547, serial: None, mfg: None, prod: None, usage_page: 0xff00, usage: 0x0002, interface_number: 2 }),
    ],
    Some(("/dev/hidraw4", 0x0002))
)]
#[case::rejects_non_logitech_vendor(
    0x9886,
    vec![
        make_iface(IfaceSpec {
            path: "/dev/hidraw1",
            vid: 0x9886,
            pid: 0x004f,
            serial: None,
            mfg: Some("ASTRO Gaming"),
            prod: Some("ASTRO A30"),
            usage_page: 0xff00,
            usage: 0x0002,
            interface_number: 0,
        }),
    ],
    None
)]
#[case::falls_back_to_short_over_other_ff00(
    0x046d,
    vec![
        make_iface(IfaceSpec { path: "/dev/hidraw2", vid: 0x046d, pid: 0xc547, serial: None, mfg: None, prod: None, usage_page: 0x0001, usage: 0x0002, interface_number: 0 }),
        make_iface(IfaceSpec { path: "/dev/hidraw3", vid: 0x046d, pid: 0xc547, serial: None, mfg: None, prod: None, usage_page: 0xff00, usage: 0x0001, interface_number: 2 }),
        make_iface(IfaceSpec { path: "/dev/hidraw4", vid: 0x046d, pid: 0xc547, serial: None, mfg: None, prod: None, usage_page: 0xff00, usage: 0x0004, interface_number: 2 }),
    ],
    Some(("/dev/hidraw3", 0x0001))
)]
#[case::falls_back_to_other_ff00_when_only_option(
    0x046d,
    vec![
        make_iface(IfaceSpec { path: "/dev/hidraw4", vid: 0x046d, pid: 0xc547, serial: None, mfg: None, prod: None, usage_page: 0xff00, usage: 0x0004, interface_number: 2 }),
    ],
    Some(("/dev/hidraw4", 0x0004))
)]
#[case::returns_none_without_ff00_interface(
    0x046d,
    vec![
        make_iface(IfaceSpec { path: "/dev/hidraw2", vid: 0x046d, pid: 0xc547, serial: None, mfg: None, prod: None, usage_page: 0x0001, usage: 0x0002, interface_number: 0 }),
    ],
    None
)]
fn select_hidpp_interface_ranks_vendor_page_ff00_interfaces(
    #[case] vendor_id: u16,
    #[case] ifaces: Vec<HidInterfaceInfo>,
    #[case] expected: Option<(&str, u16)>,
) {
    let selected = select_hidpp_interface(vendor_id, &ifaces);
    assert_eq!(
        selected.map(|iface| (iface.path.as_str(), iface.usage)),
        expected
    );
}

#[rstest]
#[case::logitech_vid(LOGITECH_VENDOR_ID, Some("Logitech"))]
#[case::astro_vid(0x9886, None)]
#[case::unknown_vid(0x1234, None)]
fn resolves_logitech_vendor_name_only_for_logitech_vid(
    #[case] vendor_id: u16,
    #[case] expected: Option<&str>,
) {
    let driver = LogitechDriver;
    assert_eq!(driver.vendor_name(vendor_id), expected);
}

#[rstest]
#[case::unifying_c52b(0xc52b, true)]
#[case::nano_c52e(0xc52e, true)]
#[case::nano_c52f(0xc52f, true)]
#[case::nano_c531(0xc531, true)]
#[case::unifying_c532(0xc532, true)]
#[case::nano_c534(0xc534, true)]
#[case::nano_c537(0xc537, true)]
#[case::lightspeed_c539(0xc539, true)]
#[case::lightspeed_c53a(0xc53a, true)]
#[case::lightspeed_c53d(0xc53d, true)]
#[case::lightspeed_c53f(0xc53f, true)]
#[case::lightspeed_c541(0xc541, true)]
#[case::lightspeed_c545(0xc545, true)]
#[case::lightspeed_c547(0xc547, true)]
#[case::bolt_c548(0xc548, true)]
#[case::direct_mouse_c092(0xc092, false)]
#[case::zero_pid(0x0000, false)]
fn recognizes_known_receiver_pids_and_rejects_non_receivers(
    #[case] pid: u16,
    #[case] expected: bool,
) {
    assert_eq!(
        is_known_receiver_pid(pid),
        expected,
        "unexpected receiver classification for 0x{pid:04x}"
    );
}

#[test]
fn inspect_maps_open_permission_denied_to_warning_without_failing() {
    let driver = LogitechDriver;
    let group = PhysicalDeviceGroup {
        physical_key: "usb-1".into(),
        vendor_id: LOGITECH_VENDOR_ID,
        product_id: 0xc547,
        manufacturer: Some("Logitech".into()),
        product: Some("PRO X SUPERLIGHT 2".into()),
        interfaces: vec![make_iface(IfaceSpec {
            path: "/dev/hidraw2",
            vid: LOGITECH_VENDOR_ID,
            pid: 0xc547,
            serial: None,
            mfg: None,
            prod: None,
            usage_page: 0xff00,
            usage: 0x0002,
            interface_number: 2,
        })],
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
        device_type: Some(DeviceType::Mouse),
        slot: Some(1),
        path: "/dev/hidraw2".into(),
        warning: None,
        configurable: false,
    };
    let backend = StubHidBackend {
        interfaces: Vec::new(),
        keys: HashMap::new(),
        opens: HashMap::from([(
            "/dev/hidraw2".to_string(),
            Err(TransportError::PermissionDenied),
        )]),
    };

    let details = driver
        .inspect(&device, &group, &backend)
        .expect("expected Some(InspectionDetails) even on open failure");
    assert!(details.capabilities.is_empty());
    assert_eq!(details.telemetry, DeviceTelemetry::default());
    assert_eq!(details.warnings, vec![ProbeWarning::PermissionDenied]);
}

#[test]
fn inspect_opens_device_path_and_forwards_slot_or_direct_index() {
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
        device_type: Some(DeviceType::Mouse),
        slot: None,
        path: "/dev/hidraw7".into(),
        warning: None,
        configurable: false,
    };

    let backend = RecordingBackend::ok(vec![
        Ok(hidpp_reply(0xFF, 0x00, 0x00, SW_ID, &[0x01])),
        Ok(hidpp_reply(0xFF, 0x01, 0x00, SW_ID, &[1])),
        Ok(hidpp_reply(0xFF, 0x01, 0x01, SW_ID, &[0x81, 0x00])),
        Ok(hidpp_reply(0xFF, 0x01, 0x00, SW_ID, &[0x00, 0x00, 0x00, 5])),
        Ok(hidpp_reply(0xFF, 0x01, 0x02, SW_ID, &[1])),
        Ok(hidpp_reply(0xFF, 0x01, 0x04, SW_ID, &[0x00, 0x02])),
    ]);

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
    let slotted_backend = RecordingBackend::ok(vec![
        Ok(hidpp_reply(0x03, 0x00, 0x00, SW_ID, &[0x01])),
        Ok(hidpp_reply(0x03, 0x01, 0x00, SW_ID, &[1])),
        Ok(hidpp_reply(0x03, 0x01, 0x01, SW_ID, &[0x1B, 0x04])),
    ]);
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

#[test]
fn write_hooks_open_device_path_once_forward_slot_and_propagate_open_errors() {
    let driver = LogitechDriver;
    let group = PhysicalDeviceGroup {
        physical_key: "usb-1".into(),
        vendor_id: LOGITECH_VENDOR_ID,
        product_id: 0xc547,
        manufacturer: Some("Logitech".into()),
        product: Some("PRO X SUPERLIGHT 2".into()),
        interfaces: vec![],
    };
    let direct_device = HidDevice {
        id: "046d:c547@usb-1".into(),
        manufacturer: "Logitech".into(),
        model: "PRO X SUPERLIGHT 2".into(),
        vendor_id: LOGITECH_VENDOR_ID,
        product_id: 0xc547,
        protocol: DeviceProtocol::Vendor {
            name: "HID++ 2.0".into(),
            version: Some("HID++ 4.5".into()),
        },
        device_type: Some(DeviceType::Mouse),
        slot: None,
        path: "/dev/hidraw9".into(),
        warning: None,
        configurable: false,
    };
    let snapshot = DeviceSnapshot {
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        device_id: direct_device.id.clone(),
        vendor_id: direct_device.vendor_id,
        product_id: direct_device.product_id,
        manufacturer: direct_device.manufacturer.clone(),
        model: direct_device.model.clone(),
        captured_at: "2026-12-19T13:40:12.481Z".into(),
        structured: StructuredSnapshot {
            dpi: Some(800),
            ..Default::default()
        },
        vendor_blob: None,
    };

    let list_backend = RecordingBackend::ok(vec![
        Ok(hidpp_reply(0xFF, 0x00, 0x00, SW_ID, &[0x00])), // 0x1B04 absent
        Ok(hidpp_reply(0xFF, 0x00, 0x00, SW_ID, &[0x00])), // 0x8100 absent
    ]);
    assert_eq!(
        driver.list_buttons(&direct_device, &group, &list_backend),
        Ok(vec![])
    );
    assert_eq!(*list_backend.opened_paths.borrow(), vec!["/dev/hidraw9"]);

    let slotted_device = HidDevice {
        slot: Some(2),
        path: "/dev/hidraw10".into(),
        ..direct_device.clone()
    };
    let capture_backend = RecordingBackend::ok(vec![
        Ok(hidpp_reply(0x02, 0x00, 0x00, SW_ID, &[0x00])),
        Ok(hidpp_reply(0x02, 0x00, 0x00, SW_ID, &[0x00])),
        Ok(hidpp_reply(0x02, 0x00, 0x00, SW_ID, &[0x00])),
        Ok(hidpp_reply(0x02, 0x00, 0x00, SW_ID, &[0x00])),
        Ok(hidpp_reply(0x02, 0x00, 0x00, SW_ID, &[0x00])),
        Ok(hidpp_reply(0x02, 0x00, 0x00, SW_ID, &[0x00])),
        Ok(hidpp_reply(0x02, 0x00, 0x00, SW_ID, &[0x00])),
        Ok(hidpp_reply(0x02, 0x00, 0x00, SW_ID, &[0x00])),
    ]);
    let captured = driver
        .capture_snapshot(&slotted_device, &group, &capture_backend)
        .expect("expected capture_snapshot to succeed");
    assert_eq!(captured.snapshot.device_id, slotted_device.id);
    assert_eq!(
        *capture_backend.opened_paths.borrow(),
        vec!["/dev/hidraw10"]
    );

    let apply_backend = RecordingBackend::ok(vec![
        Ok(hidpp_reply(0x02, 0x00, 0x00, SW_ID, &[0x04])),
        Ok(hidpp_reply(0x02, 0x04, 0x03, SW_ID, &[])),
    ]);
    assert_eq!(
        driver.apply_changes(
            &slotted_device,
            &group,
            &[ConfigChange::SetDpi { dpi: 800 }],
            &apply_backend,
        ),
        Ok(vec![])
    );
    assert_eq!(*apply_backend.opened_paths.borrow(), vec!["/dev/hidraw10"]);

    let restore_backend = RecordingBackend::ok(vec![
        Ok(hidpp_reply(0xFF, 0x00, 0x00, SW_ID, &[0x04])),
        Ok(hidpp_reply(0xFF, 0x04, 0x03, SW_ID, &[])),
    ]);
    assert_eq!(
        driver.restore_snapshot(&direct_device, &group, &snapshot, &restore_backend),
        Ok(vec![])
    );
    assert_eq!(*restore_backend.opened_paths.borrow(), vec!["/dev/hidraw9"]);

    let err_backend = RecordingBackend::err(TransportError::PermissionDenied);
    assert_eq!(
        driver.list_buttons(&direct_device, &group, &err_backend),
        Err(SessionError::Transport(TransportError::PermissionDenied))
    );
    assert_eq!(
        driver.capture_snapshot(&direct_device, &group, &err_backend),
        Err(SessionError::Transport(TransportError::PermissionDenied))
    );
    assert_eq!(
        driver.apply_changes(
            &direct_device,
            &group,
            &[ConfigChange::SetDpi { dpi: 800 }],
            &err_backend,
        ),
        Err(SessionError::Transport(TransportError::PermissionDenied))
    );
    assert_eq!(
        driver.restore_snapshot(&direct_device, &group, &snapshot, &err_backend),
        Err(SessionError::Transport(TransportError::PermissionDenied))
    );
}

#[test]
fn probes_direct_device_and_reassembles_multichunk_nul_padded_name() {
    // Full name: "PRO X SUPERLIGHT 2" (18 bytes -> 2 chunks of 16 + 2)
    let mut transport = MockTransport::new(vec![
        Ok(hidpp_reply(0xff, 0x00, 0x01, SW_ID, &[0x04, 0x05, 0x55])),
        Ok(hidpp_reply(0xff, 0x00, 0x00, SW_ID, &[0x03])),
        Ok(hidpp_reply(0xff, 0x03, 0x00, SW_ID, &[18])),
        Ok(hidpp_reply(0xff, 0x03, 0x01, SW_ID, b"PRO X SUPERLIGHT")),
        Ok(hidpp_reply(0xff, 0x03, 0x01, SW_ID, b" 2")),
        Ok(hidpp_reply(0xff, 0x03, 0x02, SW_ID, &[0x03])),
    ]);

    let devices = probe_hidpp_devices(&mut transport, false).unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].slot, 0xff);
    assert_eq!(devices[0].protocol_major, 4);
    assert_eq!(devices[0].protocol_minor, 5);
    assert_eq!(devices[0].name, "PRO X SUPERLIGHT 2");
    assert_eq!(devices[0].device_type, Some(DeviceType::Mouse));
}

#[test]
fn skips_unrelated_async_packets_while_waiting_for_matching_reply() {
    let async_notif = hidpp_reply(0x01, 0x07, 0x00, 0x00, &[]);

    let mut transport = MockTransport::new(vec![
        Ok(async_notif),
        Ok(hidpp_reply(0xff, 0x00, 0x01, SW_ID, &[0x04, 0x02, 0x55])),
        Ok(hidpp_reply(0xff, 0x00, 0x00, SW_ID, &[0x05])),
        Ok(hidpp_reply(0xff, 0x05, 0x00, SW_ID, &[4])),
        Ok(hidpp_reply(0xff, 0x05, 0x01, SW_ID, b"G915")),
        Ok(hidpp_reply(0xff, 0x05, 0x02, SW_ID, &[0x00])),
    ]);

    let devices = probe_hidpp_devices(&mut transport, false).unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].name, "G915");
    assert_eq!(devices[0].device_type, Some(DeviceType::Keyboard));
}

#[test]
fn receiver_skips_error_slots_and_returns_active_slots() {
    // Slot 1: HID++ 1.0 error 0x8F (asleep/disconnected)
    let mut slot1_err = vec![0u8; 7];
    slot1_err[0..5].copy_from_slice(&[0x10, 0x01, 0x8f, 0x00, 0x08]);

    // Slot 2: active keyboard "G PRO X TKL"; slots 3..=6 time out
    let mut transport = MockTransport::new(vec![
        Ok(slot1_err),
        Ok(hidpp_reply(0x02, 0x00, 0x01, SW_ID, &[0x04, 0x05, 0x55])),
        Ok(hidpp_reply(0x02, 0x00, 0x00, SW_ID, &[0x02])),
        Ok(hidpp_reply(0x02, 0x02, 0x00, SW_ID, &[11])),
        Ok(hidpp_reply(0x02, 0x02, 0x01, SW_ID, b"G PRO X TKL")),
        Ok(hidpp_reply(0x02, 0x02, 0x02, SW_ID, &[0x00])),
    ]);

    let devices = probe_hidpp_devices(&mut transport, true).unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].slot, 2);
    assert_eq!(devices[0].name, "G PRO X TKL");
}

#[test]
fn skips_hidpp1_devices_and_missing_device_name_feature() {
    let mut transport = MockTransport::new(vec![Ok(hidpp_reply(
        0xff,
        0x00,
        0x01,
        SW_ID,
        &[0x01, 0x00, 0x55],
    ))]);
    assert!(
        probe_hidpp_devices(&mut transport, false)
            .unwrap()
            .is_empty()
    );

    let mut transport = MockTransport::new(vec![
        Ok(hidpp_reply(0xff, 0x00, 0x01, SW_ID, &[0x04, 0x05, 0x55])),
        Ok(hidpp_reply(0xff, 0x00, 0x00, SW_ID, &[0x00])),
    ]);
    assert!(
        probe_hidpp_devices(&mut transport, false)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn propagates_transport_errors_and_handles_hidpp2_error_frame() {
    let mut transport = MockTransport::new(vec![Err(TransportError::PermissionDenied)]);
    assert_eq!(
        probe_hidpp_devices(&mut transport, false),
        Err(TransportError::PermissionDenied)
    );

    let mut transport = MockTransport::new(vec![Ok(hidpp2_error(0xff, 0x00, 0x01, 0x02))]);
    assert!(
        probe_hidpp_devices(&mut transport, false)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn stops_skipping_after_max_skipped_packets_and_trims_embedded_trailing_nuls() {
    let notif = hidpp_reply(0x01, 0x07, 0x00, 0x00, &[]);
    let resp_ver = hidpp_reply(0xff, 0x00, 0x01, SW_ID, &[0x04, 0x05, 0x55]);
    let mut packets: Vec<Result<Vec<u8>, TransportError>> =
        std::iter::repeat_n(Ok(notif), MAX_SKIPPED_PACKETS).collect();
    packets.push(Ok(resp_ver));
    let mut transport = MockTransport::new(packets);
    assert!(
        probe_hidpp_devices(&mut transport, false)
            .unwrap()
            .is_empty()
    );

    // Also verify trailing NULs within reported name_len are stripped and Unknown(99) maps.
    let mut transport = MockTransport::new(vec![
        Ok(hidpp_reply(0xff, 0x00, 0x01, SW_ID, &[0x04, 0x05, 0x55])),
        Ok(hidpp_reply(0xff, 0x00, 0x00, SW_ID, &[0x01])),
        Ok(hidpp_reply(0xff, 0x01, 0x00, SW_ID, &[6])),
        Ok(hidpp_reply(0xff, 0x01, 0x01, SW_ID, b"MX\0\0\0\0")),
        Ok(hidpp_reply(0xff, 0x01, 0x02, SW_ID, &[99])),
    ]);
    let devices = probe_hidpp_devices(&mut transport, false).unwrap();
    assert_eq!(devices[0].name, "MX");
    assert_eq!(devices[0].device_type, Some(DeviceType::Unknown(99)));
}
