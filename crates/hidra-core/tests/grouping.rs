use hidra_core::grouping::group_interfaces;
use hidra_core::model::HidInterfaceInfo;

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
fn groups_multiple_interfaces_of_same_receiver_and_keeps_two_identical_receivers_separate() {
    let ifaces = vec![
        make_iface(
            "/dev/hidraw2",
            0x046d,
            0xc547,
            None,
            Some("Logitech"),
            Some("USB Receiver"),
            0x0001,
            0x0002,
            0,
        ),
        make_iface(
            "/dev/hidraw3",
            0x046d,
            0xc547,
            None,
            Some("Logitech"),
            Some("USB Receiver"),
            0x0001,
            0x0006,
            1,
        ),
        make_iface(
            "/dev/hidraw4",
            0x046d,
            0xc547,
            None,
            Some("Logitech"),
            Some("USB Receiver"),
            0xff00,
            0x0002,
            2,
        ),
        make_iface(
            "/dev/hidraw5",
            0x046d,
            0xc547,
            None,
            Some("Logitech"),
            Some("USB Receiver"),
            0x0001,
            0x0002,
            0,
        ),
        make_iface(
            "/dev/hidraw6",
            0x046d,
            0xc547,
            None,
            Some("Logitech"),
            Some("USB Receiver"),
            0xff00,
            0x0001,
            2,
        ),
    ];

    let groups = group_interfaces(ifaces, |iface| match iface.path.as_str() {
        "/dev/hidraw2" | "/dev/hidraw3" | "/dev/hidraw4" => Some("usb-port-2.3".to_string()),
        "/dev/hidraw5" | "/dev/hidraw6" => Some("usb-port-2.4".to_string()),
        _ => None,
    });

    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].interfaces.len(), 3);
    assert_eq!(groups[1].interfaces.len(), 2);
}

#[test]
fn fallback_key_groups_by_serial_and_falls_back_to_path() {
    let ifaces = vec![
        make_iface(
            "/dev/hidraw0",
            0x046d,
            0xc092,
            Some("SER123"),
            Some("  "),
            None,
            0x0001,
            0x0002,
            0,
        ),
        make_iface(
            "/dev/hidraw1",
            0x046d,
            0xc092,
            Some("SER123"),
            Some(" Logitech "),
            Some(" G203 "),
            0xff00,
            0x0001,
            1,
        ),
        make_iface(
            "/dev/hidraw2",
            0x046d,
            0xc092,
            Some("   "),
            None,
            None,
            0x0001,
            0x0002,
            0,
        ),
        make_iface(
            "/dev/hidraw3",
            0x046d,
            0xc092,
            None,
            None,
            None,
            0x0001,
            0x0002,
            0,
        ),
    ];

    let groups = group_interfaces(ifaces, |_| None);
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].physical_key, "046d:c092:SER123");
    assert_eq!(groups[0].manufacturer.as_deref(), Some("Logitech"));
    assert_eq!(groups[0].product.as_deref(), Some("G203"));
    assert_eq!(groups[0].interfaces.len(), 2);
    assert_eq!(groups[1].physical_key, "/dev/hidraw2");
    assert_eq!(groups[2].physical_key, "/dev/hidraw3");
}
