use std::collections::{HashMap, HashSet};

use rstest::rstest;

use super::*;
use crate::backend::{DiscoveryError, HidBackend, HidTransport, NonHidBackend, TransportError};
use crate::model::{DeviceProtocol, HidInterfaceInfo, UsbNonHidInfo};

struct StubHidBackend {
    interfaces: Vec<HidInterfaceInfo>,
    keys: HashMap<String, String>,
}

impl HidBackend for StubHidBackend {
    fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
        Ok(self.interfaces.clone())
    }

    fn physical_key(&self, iface: &HidInterfaceInfo) -> Option<String> {
        self.keys.get(&iface.path).cloned()
    }

    fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
        Err(TransportError::Io("not found".into()))
    }
}

struct StubNonHidBackend(Result<Vec<UsbNonHidInfo>, DiscoveryError>);

impl NonHidBackend for StubNonHidBackend {
    fn enumerate(&self) -> Result<Vec<UsbNonHidInfo>, DiscoveryError> {
        self.0.clone()
    }
}

#[rstest]
#[case::sysfs_with_slot(
    0x046d,
    0xc547,
    "/sys/devices/pci0000:00/3-2.3",
    Some(1),
    "046d:c547@3-2.3:1"
)]
#[case::sysfs_trailing_slash_with_slot(
    0x046d,
    0xc547,
    "/sys/devices/pci0000:00/3-2.3/",
    Some(2),
    "046d:c547@3-2.3:2"
)]
#[case::hidraw_direct_slot_omitted(0x046d, 0xc08b, "/dev/hidraw3", Some(0xff), "046d:c08b@hidraw3")]
#[case::serial_prefix_stripped(0x046d, 0xc092, "046d:c092:SER123", None, "046d:c092@SER123")]
#[case::empty_physical_key_defaults_to_zero(0x1234, 0x5678, "   ", None, "1234:5678@0")]
fn builds_canonical_device_ids_for_sysfs_hidraw_serial_empty_and_slots(
    #[case] vendor_id: u16,
    #[case] product_id: u16,
    #[case] physical_key: &str,
    #[case] slot: Option<u8>,
    #[case] expected: &str,
) {
    assert_eq!(
        build_device_id(vendor_id, product_id, physical_key, slot),
        expected
    );
}

#[test]
fn disambiguates_duplicate_canonical_ids_across_hid_and_non_hid() {
    let mut seen = HashSet::new();
    assert_eq!(
        assign_unique_id(&mut seen, "1234:5678@tok".into()),
        "1234:5678@tok"
    );
    assert_eq!(
        assign_unique_id(&mut seen, "1234:5678@tok".into()),
        "1234:5678@tok#2"
    );
    assert_eq!(
        assign_unique_id(&mut seen, "1234:5678@tok".into()),
        "1234:5678@tok#3"
    );

    let hid_backend = StubHidBackend {
        interfaces: vec![
            HidInterfaceInfo {
                path: "/dev/hidraw0".into(),
                vendor_id: 0x1234,
                product_id: 0x5678,
                serial_number: None,
                manufacturer: Some("Acme".into()),
                product: Some("Pad A".into()),
                usage_page: 0x0001,
                usage: 0x0005,
                interface_number: 0,
            },
            HidInterfaceInfo {
                path: "/dev/hidraw1".into(),
                vendor_id: 0x1234,
                product_id: 0x5678,
                serial_number: None,
                manufacturer: Some("Acme".into()),
                product: Some("Pad B".into()),
                usage_page: 0x0001,
                usage: 0x0005,
                interface_number: 0,
            },
        ],
        keys: HashMap::from([
            ("/dev/hidraw0".into(), "/sys/devices/a/tok".into()),
            ("/dev/hidraw1".into(), "/sys/devices/b/tok".into()),
        ]),
    };

    let non_hid_backend = StubNonHidBackend(Ok(vec![UsbNonHidInfo {
        physical_key: "/sys/devices/c/tok".into(),
        path: "/sys/bus/usb/devices/c".into(),
        vendor_id: 0x1234,
        product_id: 0x5678,
        bcd_device: None,
        serial_number: None,
        manufacturer: Some("Acme".into()),
        product: Some("Pad C".into()),
        protocol: DeviceProtocol::XInput,
    }]));

    let registry = VendorRegistry::new(vec![]);
    let result = discover_devices_with(&hid_backend, &non_hid_backend, &registry).unwrap();

    assert_eq!(result.hid.len(), 2);
    assert_eq!(result.non_hid.len(), 1);
    assert_eq!(result.hid[0].id, "1234:5678@tok");
    assert_eq!(result.hid[1].id, "1234:5678@tok#2");
    assert_eq!(result.non_hid[0].id, "1234:5678@tok#3");
}
