mod common;

use std::collections::HashMap;

use common::{
    OpenResponses, StubHidBackend, StubNonHidBackend, TempTestDir, hidpp_device_packets,
    hidpp_device_packets_with_type,
};
use hidra_core::backend::TransportError;
use hidra_core::device_config::{
    DeviceConfigEntry, DeviceConfigFile, DeviceConfigStore, FsDeviceConfigStore,
};
use hidra_core::discovery::discover_devices_with_config;
use hidra_core::model::{
    DeviceProtocol, DeviceType, HidInterfaceInfo, ProbeWarning, UsbNonHidInfo,
};
use hidra_core::vendor::VendorRegistry;
use hidra_core::vendor::eightbitdo::EIGHTBITDO_VENDOR_ID;
use hidra_core::vendor::eightbitdo::pids::PID_IDLE;
use hidra_core::vendor::logitech::LOGITECH_VENDOR_ID;

fn logitech_receiver_backend(
    physical_key: &str,
    path: &str,
    response: OpenResponses,
) -> StubHidBackend {
    StubHidBackend {
        interfaces: vec![HidInterfaceInfo {
            path: path.to_string(),
            vendor_id: LOGITECH_VENDOR_ID,
            product_id: 0xc547,
            serial_number: None,
            manufacturer: Some("Logitech".to_string()),
            product: Some("USB Receiver".to_string()),
            usage_page: 0xFF00,
            usage: 0x0002,
            interface_number: 2,
        }],
        keys: HashMap::from([(path.to_string(), physical_key.to_string())]),
        opens: HashMap::from([(path.to_string(), response)]),
    }
}

fn eightbitdo_hid_backend(
    physical_key: &str,
    path: &str,
    pid: u16,
    product: &str,
    response: OpenResponses,
) -> StubHidBackend {
    StubHidBackend {
        interfaces: vec![HidInterfaceInfo {
            path: path.to_string(),
            vendor_id: EIGHTBITDO_VENDOR_ID,
            product_id: pid,
            serial_number: None,
            manufacturer: Some("8BitDo".to_string()),
            product: Some(product.to_string()),
            usage_page: 0xFFA0,
            usage: 0x0001,
            interface_number: 0,
        }],
        keys: HashMap::from([(path.to_string(), physical_key.to_string())]),
        opens: HashMap::from([(path.to_string(), response)]),
    }
}

fn eightbitdo_pid_rx(pid: u16) -> Vec<u8> {
    let mut rx = vec![0u8; 64];
    rx[0..19].copy_from_slice(&[
        0x02, 0x05, 0x00, 0x00, 0x00, 0x08, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00,
    ]);
    rx[19..21].copy_from_slice(&pid.to_le_bytes());
    rx
}

fn noop_non_hid() -> StubNonHidBackend {
    StubNonHidBackend(Ok(vec![]))
}

#[test]
fn logitech_single_slot_active_then_idle_then_active_restores_category_and_model() {
    let tmp = TempTestDir::new("logitech-single-slot");
    let store = FsDeviceConfigStore::new(tmp.path().join("devices.json"));
    let registry = VendorRegistry::default();
    let phys = "/sys/devices/pci0000:00/usb3/3-2.3";

    // 1. Active mouse on slot 1
    let mut active_packets = hidpp_device_packets(1, 4, 5, "PRO X SUPERLIGHT");
    // Remaining slots 2..=6 timeout
    active_packets.extend((0..5).map(|_| Err(TransportError::Timeout)));
    let active_backend = logitech_receiver_backend(phys, "/dev/hidraw0", Ok(active_packets));

    let active_res =
        discover_devices_with_config(&active_backend, &noop_non_hid(), &registry, &store).unwrap();
    assert_eq!(active_res.hid.len(), 1);
    assert_eq!(active_res.hid[0].id, "046d:c547@3-2.3:1");
    assert_eq!(active_res.hid[0].device_type, Some(DeviceType::Mouse));
    assert_eq!(active_res.hid[0].model, "PRO X SUPERLIGHT");
    assert_eq!(active_res.hid[0].warning, None);

    // 2. Idle receiver (all 6 slots timeout -> NoRespondingDevices)
    let idle_packets = (0..6).map(|_| Err(TransportError::Timeout)).collect();
    let idle_backend = logitech_receiver_backend(phys, "/dev/hidraw0", Ok(idle_packets));

    let idle_res =
        discover_devices_with_config(&idle_backend, &noop_non_hid(), &registry, &store).unwrap();
    assert_eq!(idle_res.hid.len(), 1);
    assert_eq!(idle_res.hid[0].id, "046d:c547@3-2.3:1");
    assert_eq!(idle_res.hid[0].device_type, Some(DeviceType::Mouse));
    assert_eq!(idle_res.hid[0].model, "PRO X SUPERLIGHT");
    assert_eq!(idle_res.hid[0].slot, Some(1));
    assert_eq!(
        idle_res.hid[0].warning,
        Some(ProbeWarning::NoRespondingDevices)
    );

    // 3. Active again -> live device without idle warning
    let mut wake_packets = hidpp_device_packets(1, 4, 5, "PRO X SUPERLIGHT");
    wake_packets.extend((0..5).map(|_| Err(TransportError::Timeout)));
    let wake_backend = logitech_receiver_backend(phys, "/dev/hidraw0", Ok(wake_packets));

    let wake_res =
        discover_devices_with_config(&wake_backend, &noop_non_hid(), &registry, &store).unwrap();
    assert_eq!(wake_res.hid.len(), 1);
    assert_eq!(wake_res.hid[0].id, "046d:c547@3-2.3:1");
    assert_eq!(wake_res.hid[0].device_type, Some(DeviceType::Mouse));
    assert_eq!(wake_res.hid[0].warning, None);
}

#[test]
fn logitech_multi_slot_partial_wake_and_full_sleep() {
    let tmp = TempTestDir::new("logitech-multi-slot");
    let store = FsDeviceConfigStore::new(tmp.path().join("devices.json"));
    let registry = VendorRegistry::default();
    let phys = "/sys/devices/pci0000:00/usb3/3-2.4";

    // 1. Both slot 1 (Mouse, type 3) and slot 2 (Keyboard, type 0) active
    let mut both_packets = hidpp_device_packets_with_type(1, 4, 5, "MX Master 3S", 3);
    both_packets.extend(hidpp_device_packets_with_type(2, 4, 5, "MX Mechanical", 0));
    both_packets.extend((0..4).map(|_| Err(TransportError::Timeout)));
    let both_backend = logitech_receiver_backend(phys, "/dev/hidraw1", Ok(both_packets));

    let both_res =
        discover_devices_with_config(&both_backend, &noop_non_hid(), &registry, &store).unwrap();
    assert_eq!(both_res.hid.len(), 2);

    // 2. Partial wake: only slot 1 responds; slot 2 is sleeping
    let mut partial_packets = hidpp_device_packets_with_type(1, 4, 5, "MX Master 3S", 3);
    partial_packets.extend((0..5).map(|_| Err(TransportError::Timeout)));
    let partial_backend = logitech_receiver_backend(phys, "/dev/hidraw1", Ok(partial_packets));

    let partial_res =
        discover_devices_with_config(&partial_backend, &noop_non_hid(), &registry, &store).unwrap();
    assert_eq!(partial_res.hid.len(), 2);
    assert_eq!(partial_res.hid[0].id, "046d:c547@3-2.4:1");
    assert_eq!(partial_res.hid[0].warning, None);
    assert_eq!(partial_res.hid[1].id, "046d:c547@3-2.4:2");
    assert_eq!(partial_res.hid[1].device_type, Some(DeviceType::Keyboard));
    assert_eq!(partial_res.hid[1].model, "MX Mechanical");
    assert_eq!(
        partial_res.hid[1].warning,
        Some(ProbeWarning::NoRespondingDevices)
    );

    // 3. Full sleep: both slots restored in slot order
    let sleep_packets = (0..6).map(|_| Err(TransportError::Timeout)).collect();
    let sleep_backend = logitech_receiver_backend(phys, "/dev/hidraw1", Ok(sleep_packets));

    let sleep_res =
        discover_devices_with_config(&sleep_backend, &noop_non_hid(), &registry, &store).unwrap();
    assert_eq!(sleep_res.hid.len(), 2);
    assert_eq!(sleep_res.hid[0].slot, Some(1));
    assert_eq!(sleep_res.hid[0].device_type, Some(DeviceType::Mouse));
    assert_eq!(sleep_res.hid[0].model, "MX Master 3S");
    assert_eq!(sleep_res.hid[1].slot, Some(2));
    assert_eq!(sleep_res.hid[1].device_type, Some(DeviceType::Keyboard));
    assert_eq!(sleep_res.hid[1].model, "MX Mechanical");
}

#[test]
fn logitech_permission_denied_is_not_restored_as_idle() {
    let tmp = TempTestDir::new("logitech-perm-denied");
    let store = FsDeviceConfigStore::new(tmp.path().join("devices.json"));
    let registry = VendorRegistry::default();
    let phys = "/sys/devices/pci0000:00/usb3/3-2.5";

    let mut active_packets = hidpp_device_packets(1, 4, 5, "G Pro Wireless");
    active_packets.extend((0..5).map(|_| Err(TransportError::Timeout)));
    let active_backend = logitech_receiver_backend(phys, "/dev/hidraw2", Ok(active_packets));
    discover_devices_with_config(&active_backend, &noop_non_hid(), &registry, &store).unwrap();

    let denied_backend =
        logitech_receiver_backend(phys, "/dev/hidraw2", Err(TransportError::PermissionDenied));
    let res =
        discover_devices_with_config(&denied_backend, &noop_non_hid(), &registry, &store).unwrap();
    assert_eq!(res.hid.len(), 1);
    assert_eq!(res.hid[0].device_type, None);
    assert_eq!(res.hid[0].slot, None);
    assert_eq!(res.hid[0].warning, Some(ProbeWarning::PermissionDenied));
}

#[test]
fn eightbitdo_hid_active_then_pid_idle_restores_gamepad_and_model() {
    let tmp = TempTestDir::new("eightbitdo-hid");
    let store = FsDeviceConfigStore::new(tmp.path().join("devices.json"));
    let registry = VendorRegistry::default();
    let phys = "/sys/devices/pci0000:00/usb1/1-4.1";

    // 1. Active 8BitDo Ultimate 2.4G over HID (PID 0x3012)
    let active_backend = eightbitdo_hid_backend(
        phys,
        "/dev/hidraw3",
        0x3012,
        "8BitDo Ultimate 2.4G",
        Ok(vec![Ok(eightbitdo_pid_rx(0x3012))]),
    );
    let active_res =
        discover_devices_with_config(&active_backend, &noop_non_hid(), &registry, &store).unwrap();
    assert_eq!(active_res.hid.len(), 1);
    assert_eq!(active_res.hid[0].device_type, Some(DeviceType::Gamepad));
    assert_eq!(active_res.hid[0].model, "Ultimate 2.4G");

    // 2. Receiver enumerates as PID_IDLE (0x3109)
    let idle_backend = eightbitdo_hid_backend(
        phys,
        "/dev/hidraw3",
        PID_IDLE,
        "8BitDo Receiver",
        Ok(vec![Ok(eightbitdo_pid_rx(PID_IDLE))]),
    );

    let idle_res =
        discover_devices_with_config(&idle_backend, &noop_non_hid(), &registry, &store).unwrap();
    assert_eq!(idle_res.hid.len(), 1);
    assert_eq!(idle_res.hid[0].id, "2dc8:3109@1-4.1");
    assert_eq!(idle_res.hid[0].product_id, PID_IDLE);
    assert_eq!(idle_res.hid[0].device_type, Some(DeviceType::Gamepad));
    assert_eq!(idle_res.hid[0].model, "Ultimate 2.4G");
}

#[test]
fn eightbitdo_xinput_non_hid_active_then_pid_idle_restores_and_prefers_latest_seen() {
    let tmp = TempTestDir::new("eightbitdo-xinput");
    let store = FsDeviceConfigStore::new(tmp.path().join("devices.json"));
    let registry = VendorRegistry::default();
    let phys = "/sys/devices/pci0000:00/usb1/1-4.2";

    // Seed an older HID entry on the same port and a newer XInput entry (simulating mode switch)
    let mut seeded = DeviceConfigFile::default();
    seeded.devices.insert(
        "2dc8:3012@1-4.2".to_string(),
        DeviceConfigEntry {
            vendor_id: EIGHTBITDO_VENDOR_ID,
            product_id: 0x3012,
            topology_key: "1-4.2".to_string(),
            slot: None,
            detected_category: Some(DeviceType::Gamepad),
            category_override: None,
            last_model: Some("Older HID Model".to_string()),
            last_manufacturer: Some("8BitDo".to_string()),
            last_lighting: None,
            last_buttons: None,
            last_seen_at: "2020-01-01T10:00:00.000Z".to_string(),
        },
    );
    store.save(&seeded).unwrap();

    // Now discover an active XInput non-HID controller on the same USB port (gets newer timestamp)
    let empty_hid = StubHidBackend {
        interfaces: vec![],
        keys: HashMap::new(),
        opens: HashMap::new(),
    };
    let xinput_non_hid = StubNonHidBackend(Ok(vec![UsbNonHidInfo {
        physical_key: phys.to_string(),
        path: phys.to_string(),
        vendor_id: EIGHTBITDO_VENDOR_ID,
        product_id: 0x3106,
        bcd_device: Some("0100".to_string()),
        serial_number: None,
        manufacturer: Some("8BitDo".to_string()),
        product: Some("8BitDo Ultimate 2.4G".to_string()),
        protocol: DeviceProtocol::XInput,
    }]));

    let active_res =
        discover_devices_with_config(&empty_hid, &xinput_non_hid, &registry, &store).unwrap();
    assert_eq!(active_res.non_hid.len(), 1);
    assert_eq!(active_res.non_hid[0].device_type, Some(DeviceType::Gamepad));
    assert_eq!(active_res.non_hid[0].model, "Ultimate 2.4G");

    // Receiver goes idle as HID PID_IDLE -> should restore the newer XInput entry ("Ultimate 2.4G")
    let idle_backend = eightbitdo_hid_backend(
        phys,
        "/dev/hidraw4",
        PID_IDLE,
        "8BitDo Receiver",
        Ok(vec![Ok(eightbitdo_pid_rx(PID_IDLE))]),
    );
    let idle_res =
        discover_devices_with_config(&idle_backend, &noop_non_hid(), &registry, &store).unwrap();
    assert_eq!(idle_res.hid.len(), 1);
    assert_eq!(idle_res.hid[0].device_type, Some(DeviceType::Gamepad));
    assert_eq!(idle_res.hid[0].model, "Ultimate 2.4G");
}

#[test]
fn corrupt_and_future_schema_devices_json_are_ignored_and_not_overwritten() {
    let registry = VendorRegistry::default();
    let phys = "/sys/devices/pci0000:00/usb3/3-2.6";

    for (label, raw) in [
        ("corrupt", "{broken json"),
        ("future", r#"{"schema_version":99,"devices":{}}"#),
    ] {
        let tmp = TempTestDir::new(label);
        let config_path = tmp.path().join("devices.json");
        std::fs::write(&config_path, raw).unwrap();
        let store = FsDeviceConfigStore::new(config_path.clone());

        let mut packets = hidpp_device_packets(1, 4, 5, "PRO X SUPERLIGHT");
        packets.extend((0..5).map(|_| Err(TransportError::Timeout)));
        let backend = logitech_receiver_backend(phys, "/dev/hidraw5", Ok(packets));

        let res = discover_devices_with_config(&backend, &noop_non_hid(), &registry, &store)
            .expect("discovery must succeed even with invalid config file");
        assert_eq!(res.hid.len(), 1);
        assert_eq!(res.hid[0].model, "PRO X SUPERLIGHT");

        let after_bytes = std::fs::read_to_string(&config_path).unwrap();
        assert_eq!(
            after_bytes, raw,
            "invalid or future config file must never be overwritten"
        );
    }
}

#[test]
fn unchanged_rediscovery_does_not_rewrite_devices_json() {
    let tmp = TempTestDir::new("no-redundant-write");
    let config_path = tmp.path().join("devices.json");
    let store = FsDeviceConfigStore::new(config_path.clone());
    let registry = VendorRegistry::default();
    let phys = "/sys/devices/pci0000:00/usb3/3-2.7";

    let make_backend = || {
        let mut packets = hidpp_device_packets(1, 4, 5, "PRO X SUPERLIGHT");
        packets.extend((0..5).map(|_| Err(TransportError::Timeout)));
        logitech_receiver_backend(phys, "/dev/hidraw6", Ok(packets))
    };

    discover_devices_with_config(&make_backend(), &noop_non_hid(), &registry, &store).unwrap();
    let first_bytes = std::fs::read(&config_path).unwrap();

    // Wait a few ms so a new timestamp would differ if rewritten
    std::thread::sleep(std::time::Duration::from_millis(5));

    discover_devices_with_config(&make_backend(), &noop_non_hid(), &registry, &store).unwrap();
    let second_bytes = std::fs::read(&config_path).unwrap();

    assert_eq!(first_bytes, second_bytes);
}
