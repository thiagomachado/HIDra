use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rstest::rstest;

use super::*;

static TEMP_SYSFS_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempSysfsRoot(PathBuf);

impl TempSysfsRoot {
    fn new(label: &str) -> Self {
        let seq = TEMP_SYSFS_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hidra-grouping-test-{}-{seq}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempSysfsRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[rstest]
#[case::direct_usb_hid(
    "usb-direct",
    "3-2.3",
    "3-2.3:1.2",
    "0003:046D:C547.0001",
    ("046d", "c52b", "02"),
    true
)]
#[case::nested_dj_child(
    "usb-dj-child",
    "3-2.3",
    "3-2.3:1.2",
    "0003:046D:C52B.0001/0003:046D:4082.0002",
    ("046d", "c52b", "02"),
    true
)]
#[case::bluetooth_hid_under_usb_adapter(
    "bluetooth",
    "3-1",
    "3-1:1.0",
    "bluetooth/hci0/hci0:1/0005:046D:B023.0003",
    ("8087", "0029", "00"),
    false
)]
fn resolves_usb_parent_from_sysfs_device_path(
    #[case] label: &str,
    #[case] usb_dev_name: &str,
    #[case] usb_iface_name: &str,
    #[case] hid_rel_path: &str,
    #[case] usb_ids: (&str, &str, &str),
    #[case] resolves_to_usb_parent: bool,
) {
    let (vendor_id, product_id, iface_number) = usb_ids;
    let root = TempSysfsRoot::new(label);
    let usb_dev = root.0.join(usb_dev_name);
    let usb_iface = usb_dev.join(usb_iface_name);
    let hid_path = usb_iface.join(hid_rel_path);

    std::fs::create_dir_all(&hid_path).unwrap();
    std::fs::write(usb_dev.join("idVendor"), format!("{vendor_id}\n")).unwrap();
    std::fs::write(usb_dev.join("idProduct"), format!("{product_id}\n")).unwrap();
    std::fs::write(
        usb_iface.join("bInterfaceNumber"),
        format!("{iface_number}\n"),
    )
    .unwrap();

    let expected = resolves_to_usb_parent.then(|| usb_dev.to_str().unwrap().to_string());
    assert_eq!(resolve_usb_parent_from_device_path(&hid_path), expected);
}
