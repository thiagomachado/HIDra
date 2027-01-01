mod common;

use std::collections::HashMap;

use common::{OpenResponses, StubHidBackend};
use hidra_core::backend::TransportError;
use hidra_core::capabilities::{
    DeviceCapability, FirmwareComponent, FirmwareEntityType, FirmwareInfo,
};
use hidra_core::model::{
    DeviceProtocol, DeviceType, HidDevice, HidInterfaceInfo, PhysicalDeviceGroup, ProbeWarning,
    UsbNonHidInfo,
};
use hidra_core::vendor::VendorDriver;
use hidra_core::vendor::eightbitdo::pids::{
    EightBitDoModelInfo, PID_IDLE, lookup_pid, lookup_xinput_pid, omits_tx_length_byte,
    uses_payload_crc,
};
use hidra_core::vendor::eightbitdo::{
    EIGHTBITDO_VENDOR_ID, EightBitDoDriver, select_eightbitdo_interface,
};
use rstest::rstest;

fn single_path_backend(path: &str, response: OpenResponses) -> StubHidBackend {
    StubHidBackend {
        interfaces: vec![],
        keys: HashMap::new(),
        opens: HashMap::from([(path.to_string(), response)]),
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
        0x02, 0x05, 0x00, 0x00, 0x00, 0x08, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00,
    ]);
    rx[19..21].copy_from_slice(&pid.to_le_bytes());
    rx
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

#[rstest]
#[case::pid_idle(PID_IDLE, Some(("Receiver (Idle)", DeviceType::Receiver)))]
#[case::usb_wireless_adapter_2(0x3105, Some(("USB Wireless Adapter 2", DeviceType::Receiver)))]
#[case::n64_retro_receiver(0x9028, Some(("N64 Retro Receiver", DeviceType::Receiver)))]
#[case::pro_3_charging_dock(0x600d, Some(("Pro 3 Charging Dock", DeviceType::Dock)))]
#[case::ultimate_2_4g_3012(0x3012, Some(("Ultimate 2.4G", DeviceType::Gamepad)))]
#[case::ultimate_2_4g_3013(0x3013, Some(("Ultimate 2.4G", DeviceType::Gamepad)))]
#[case::ultimate_2_4g_6008(0x6008, Some(("Ultimate 2.4G", DeviceType::Gamepad)))]
#[case::pro_2_wired(0x3010, Some(("Pro 2 Wired", DeviceType::Gamepad)))]
#[case::ultimate_wired_pc(0x3011, Some(("Ultimate Wired (PC)", DeviceType::Gamepad)))]
#[case::ultimate_bluetooth(0x6007, Some(("Ultimate Bluetooth", DeviceType::Gamepad)))]
#[case::pro_3(0x6009, Some(("Pro 3", DeviceType::Gamepad)))]
#[case::arcade_controller_leverless(
    0x600b,
    Some(("Arcade Controller (Leverless)", DeviceType::Gamepad))
)]
#[case::arcade_stick(0x901a, Some(("Arcade Stick", DeviceType::Joystick)))]
#[case::arcade_controller(0x20aa, Some(("Arcade Controller", DeviceType::Joystick)))]
#[case::dual_super_buttons(
    0x203e,
    Some(("Dual Super Buttons", DeviceType::ProgrammableController))
)]
#[case::retro_mechanical_keyboard(0x5200, Some(("Retro Mechanical Keyboard", DeviceType::Keyboard)))]
#[case::ultimate_mechanical_keyboard(
    0xa002,
    Some(("Ultimate Mechanical Keyboard", DeviceType::Keyboard))
)]
#[case::retro_18_numpad(0x5203, Some(("Retro 18 Mechanical Numpad", DeviceType::Numpad)))]
#[case::retro_r8_mouse(0x5205, Some(("Retro R8 Mouse", DeviceType::Mouse)))]
#[case::aslg_mouse(0x205d, Some(("ASLG Mouse", DeviceType::Mouse)))]
#[case::sn30_mouse(0x2076, Some(("SN30 Mouse", DeviceType::Mouse)))]
#[case::unknown_zero(0x0000, None)]
#[case::unknown_9999(0x9999, None)]
fn lookup_pid_resolves_known_and_unknown_pids(
    #[case] pid: u16,
    #[case] expected: Option<(&'static str, DeviceType)>,
) {
    let expected = expected.map(|(name, device_type)| EightBitDoModelInfo { name, device_type });
    assert_eq!(
        lookup_pid(pid),
        expected,
        "unexpected lookup result for PID 0x{pid:04x}"
    );
}

#[test]
fn all_known_pids_are_present_in_catalog() {
    let all_known_pids: [u16; 84] = [
        PID_IDLE, 0x3107, 0x3100, 0x3104, 0x3105, 0x3106, 0x310b, 0x3016, 0x9028, 0x902a, 0x902b,
        0x20a8, 0x600d, 0x3012, 0x3013, 0x6008, 0x3011, 0x6007, 0x6012, 0x6013, 0x600f, 0x6011,
        0x301a, 0x310a, 0x301c, 0x209e, 0x209c, 0x208c, 0x208f, 0x2066, 0x207d, 0x2088, 0x2089,
        0x6003, 0x6006, 0x3010, 0x6009, 0x600a, 0x6002, 0x207c, 0x207a, 0x2100, 0x2101, 0x5112,
        0x5111, 0x301e, 0x200b, 0x3026, 0x3027, 0x901a, 0x20aa, 0x20a7, 0x600b, 0x600c, 0x2062,
        0x2085, 0x3004, 0x3019, 0x3021, 0x5750, 0x2084, 0x206e, 0x2039, 0x2056, 0x203e, 0x5200,
        0x5201, 0x5209, 0x520a, 0x2028, 0x202e, 0x203a, 0x2049, 0x205a, 0xa002, 0xa000, 0x5203,
        0x5204, 0x5205, 0x5206, 0x205d, 0x2060, 0x2076, 0x2075,
    ];
    for pid in all_known_pids {
        assert!(
            lookup_pid(pid).is_some(),
            "expected catalog entry for PID 0x{pid:04x}"
        );
    }
}

#[rstest]
#[case::pro_2_crc_with_len(0x6006, true, false)]
#[case::pro_2_wired_crc_with_len(0x3010, true, false)]
#[case::ultimate_wired_crc_with_len(0x3011, true, false)]
#[case::ultimate_bt_crc_with_len(0x6007, true, false)]
#[case::pid_idle_crc_with_len(PID_IDLE, true, false)]
#[case::pro_3_crc_no_len(0x6009, true, true)]
#[case::ultimate_2_crc_no_len(0x6012, true, true)]
#[case::ultimate_2_bt_crc_no_len(0x600f, true, true)]
#[case::arcade_leverless_crc_no_len(0x600b, true, true)]
#[case::arcade_2_leverless_crc_no_len(0x2062, true, true)]
#[case::retro_keyboard_xbox_no_crc_no_len(0x2028, false, true)]
#[case::ultimate_2_4g_3012_no_crc_with_len(0x3012, false, false)]
#[case::ultimate_2_4g_3013_no_crc_with_len(0x3013, false, false)]
fn classifies_crc_and_length_byte_framing_flags(
    #[case] pid: u16,
    #[case] expected_crc: bool,
    #[case] expected_omits_len: bool,
) {
    assert_eq!(
        uses_payload_crc(pid),
        expected_crc,
        "unexpected CRC classification for 0x{pid:04x}"
    );
    assert_eq!(
        omits_tx_length_byte(pid),
        expected_omits_len,
        "unexpected TX length byte classification for 0x{pid:04x}"
    );
}

#[rstest]
#[case::ultimate_2_4g(0x3106, Some(("Ultimate 2.4G", DeviceType::Gamepad)))]
#[case::xinput_wireless_receiver(0x310b, Some(("XInput Wireless Receiver", DeviceType::Receiver)))]
#[case::unknown_pid(0x9999, None)]
fn lookup_xinput_pid_resolves_known_and_unknown_pids(
    #[case] pid: u16,
    #[case] expected: Option<(&'static str, DeviceType)>,
) {
    let expected = expected.map(|(name, device_type)| EightBitDoModelInfo { name, device_type });
    assert_eq!(lookup_xinput_pid(pid), expected);
}

#[rstest]
#[case::prefers_ffa0_0001_over_other_ffa0_and_gamepad(
    EIGHTBITDO_VENDOR_ID,
    vec![
        make_iface("/dev/hidraw0", EIGHTBITDO_VENDOR_ID, 0x3109, 0x0001, 0x0005),
        make_iface("/dev/hidraw1", EIGHTBITDO_VENDOR_ID, 0x3109, 0xffa0, 0x0002),
        make_iface("/dev/hidraw2", EIGHTBITDO_VENDOR_ID, 0x3109, 0xffa0, 0x0001),
    ],
    Some("/dev/hidraw2")
)]
#[case::prefers_other_ffa0_over_gamepad(
    EIGHTBITDO_VENDOR_ID,
    vec![
        make_iface("/dev/hidraw0", EIGHTBITDO_VENDOR_ID, 0x3109, 0x0001, 0x0005),
        make_iface("/dev/hidraw1", EIGHTBITDO_VENDOR_ID, 0x3109, 0xffa0, 0x0002),
    ],
    Some("/dev/hidraw1")
)]
#[case::falls_back_to_gamepad_interface(
    EIGHTBITDO_VENDOR_ID,
    vec![make_iface("/dev/hidraw1", EIGHTBITDO_VENDOR_ID, 0x3012, 0x0001, 0x0005)],
    Some("/dev/hidraw1")
)]
#[case::rejects_keyboard_only_interface(
    EIGHTBITDO_VENDOR_ID,
    vec![make_iface("/dev/hidraw1", EIGHTBITDO_VENDOR_ID, 0x5200, 0x0001, 0x0006)],
    None
)]
#[case::rejects_non_eightbitdo_vendor(
    0x046d,
    vec![
        make_iface("/dev/hidraw0", EIGHTBITDO_VENDOR_ID, 0x3109, 0x0001, 0x0005),
        make_iface("/dev/hidraw1", EIGHTBITDO_VENDOR_ID, 0x3109, 0xffa0, 0x0002),
        make_iface("/dev/hidraw2", EIGHTBITDO_VENDOR_ID, 0x3109, 0xffa0, 0x0001),
    ],
    None
)]
fn select_eightbitdo_interface_ranks_and_filters_interfaces(
    #[case] vendor_id: u16,
    #[case] interfaces: Vec<HidInterfaceInfo>,
    #[case] expected_path: Option<&str>,
) {
    let selected = select_eightbitdo_interface(vendor_id, &interfaces);
    assert_eq!(selected.map(|iface| iface.path.as_str()), expected_path);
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
            &single_path_backend("/dev/hidraw1", Ok(vec![Ok(pid_rx(0x3013))])),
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
            &single_path_backend("/dev/hidraw1", Ok(vec![Ok(pid_rx(0x9999))])),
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
            &single_path_backend("/dev/hidraw1", Ok(vec![Ok(pid_rx(0x3012))])),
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
        .probe(&group, &single_path_backend("/dev/hidraw1", Ok(vec![])))
        .unwrap();
    assert_eq!(no_resp[0].protocol, DeviceProtocol::UsbHid);
    assert_eq!(no_resp[0].warning, Some(ProbeWarning::NoRespondingDevices));

    let perm = driver
        .probe(
            &group,
            &single_path_backend("/dev/hidraw1", Err(TransportError::PermissionDenied)),
        )
        .unwrap();
    assert_eq!(perm[0].protocol, DeviceProtocol::UsbHid);
    assert_eq!(perm[0].warning, Some(ProbeWarning::PermissionDenied));

    let io_err = driver
        .probe(
            &group,
            &single_path_backend("/dev/hidraw1", Err(TransportError::Io("vanished".into()))),
        )
        .unwrap();
    assert_eq!(
        io_err[0].warning,
        Some(ProbeWarning::ProtocolError("vanished".into()))
    );

    let timeout_err = driver
        .probe(
            &group,
            &single_path_backend("/dev/hidraw1", Err(TransportError::Timeout)),
        )
        .unwrap();
    assert_eq!(timeout_err[0].warning, Some(ProbeWarning::ProbeTimeout));
}

#[test]
fn propagates_firmware_version_supports_flag_and_missing_usb_product_fallbacks() {
    let driver = EightBitDoDriver;

    let mut start_cfg_ack = vec![0u8; 64];
    start_cfg_ack[0..6].copy_from_slice(&[0x02, 0x04, 0x04, 0x00, 0x13, 0x00]);
    let mut boot_ver = vec![0u8; 64];
    boot_ver[0..10].copy_from_slice(&[0x02, 0x04, 0x04, 0x00, 0x14, 0x00, 0x02, 0x00, 0x00, 0x00]);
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
            &single_path_backend(
                "/dev/hidraw1",
                Ok(vec![
                    Ok(pid_rx(0x9999)),
                    Ok(start_cfg_ack.clone()),
                    Ok(boot_ver),
                ]),
            ),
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
            &single_path_backend(
                "/dev/hidraw2",
                Ok(vec![Ok(pid_rx(0x0000)), Ok(start_cfg_ack.clone())]),
            ),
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
            &single_path_backend(
                "/dev/hidraw3",
                Ok(vec![Ok(pid_rx(0x9999)), Ok(start_cfg_ack)]),
            ),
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
            .probe(
                &keyboard_group,
                &single_path_backend("/dev/hidraw4", Ok(vec![]))
            )
            .is_none()
    );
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
        configurable: false,
    };

    let details = driver
        .inspect(
            &device,
            &group,
            &single_path_backend("/dev/hidraw1", Err(TransportError::PermissionDenied)),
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
            &single_path_backend("/dev/hidraw1", Ok(vec![Ok(start_cfg_ack), Ok(slot_rx)])),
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
