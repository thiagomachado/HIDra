use hidra_core::grouping::group_interfaces;
use hidra_core::model::HidInterfaceInfo;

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

#[test]
fn groups_multiple_interfaces_of_same_receiver_and_keeps_two_identical_receivers_separate() {
    let ifaces = vec![
        make_iface(IfaceSpec {
            path: "/dev/hidraw2",
            vid: 0x046d,
            pid: 0xc547,
            serial: None,
            mfg: Some("Logitech"),
            prod: Some("USB Receiver"),
            usage_page: 0x0001,
            usage: 0x0002,
            interface_number: 0,
        }),
        make_iface(IfaceSpec {
            path: "/dev/hidraw3",
            vid: 0x046d,
            pid: 0xc547,
            serial: None,
            mfg: Some("Logitech"),
            prod: Some("USB Receiver"),
            usage_page: 0x0001,
            usage: 0x0006,
            interface_number: 1,
        }),
        make_iface(IfaceSpec {
            path: "/dev/hidraw4",
            vid: 0x046d,
            pid: 0xc547,
            serial: None,
            mfg: Some("Logitech"),
            prod: Some("USB Receiver"),
            usage_page: 0xff00,
            usage: 0x0002,
            interface_number: 2,
        }),
        make_iface(IfaceSpec {
            path: "/dev/hidraw5",
            vid: 0x046d,
            pid: 0xc547,
            serial: None,
            mfg: Some("Logitech"),
            prod: Some("USB Receiver"),
            usage_page: 0x0001,
            usage: 0x0002,
            interface_number: 0,
        }),
        make_iface(IfaceSpec {
            path: "/dev/hidraw6",
            vid: 0x046d,
            pid: 0xc547,
            serial: None,
            mfg: Some("Logitech"),
            prod: Some("USB Receiver"),
            usage_page: 0xff00,
            usage: 0x0001,
            interface_number: 2,
        }),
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
        make_iface(IfaceSpec {
            path: "/dev/hidraw0",
            vid: 0x046d,
            pid: 0xc092,
            serial: Some("SER123"),
            mfg: Some("  "),
            prod: None,
            usage_page: 0x0001,
            usage: 0x0002,
            interface_number: 0,
        }),
        make_iface(IfaceSpec {
            path: "/dev/hidraw1",
            vid: 0x046d,
            pid: 0xc092,
            serial: Some("SER123"),
            mfg: Some(" Logitech "),
            prod: Some(" G203 "),
            usage_page: 0xff00,
            usage: 0x0001,
            interface_number: 1,
        }),
        make_iface(IfaceSpec {
            path: "/dev/hidraw2",
            vid: 0x046d,
            pid: 0xc092,
            serial: Some("   "),
            mfg: None,
            prod: None,
            usage_page: 0x0001,
            usage: 0x0002,
            interface_number: 0,
        }),
        make_iface(IfaceSpec {
            path: "/dev/hidraw3",
            vid: 0x046d,
            pid: 0xc092,
            serial: None,
            mfg: None,
            prod: None,
            usage_page: 0x0001,
            usage: 0x0002,
            interface_number: 0,
        }),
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
