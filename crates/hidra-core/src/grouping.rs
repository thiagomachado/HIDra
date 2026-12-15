use std::collections::HashMap;

use crate::model::{HidInterfaceInfo, LOGITECH_VENDOR_ID, PhysicalDeviceGroup};

fn non_empty_trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn fallback_physical_key(iface: &HidInterfaceInfo) -> String {
    match non_empty_trimmed(iface.serial_number.as_deref()) {
        Some(serial) => format!("{:04x}:{:04x}:{serial}", iface.vendor_id, iface.product_id),
        None => iface.path.clone(),
    }
}

/// Groups raw HID interfaces belonging to the same physical device while preserving discovery order.
pub fn group_interfaces<F>(
    interfaces: Vec<HidInterfaceInfo>,
    physical_key_resolver: F,
) -> Vec<PhysicalDeviceGroup>
where
    F: Fn(&HidInterfaceInfo) -> Option<String>,
{
    let mut groups: Vec<PhysicalDeviceGroup> = Vec::new();
    let mut index_by_key: HashMap<String, usize> = HashMap::new();

    for iface in interfaces {
        let physical_key = physical_key_resolver(&iface)
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| fallback_physical_key(&iface));

        let manufacturer = non_empty_trimmed(iface.manufacturer.as_deref());
        let product = non_empty_trimmed(iface.product.as_deref());

        if let Some(&idx) = index_by_key.get(&physical_key) {
            let group = &mut groups[idx];
            if group.manufacturer.is_none() {
                group.manufacturer = manufacturer;
            }
            if group.product.is_none() {
                group.product = product;
            }
            group.interfaces.push(iface);
        } else {
            let idx = groups.len();
            index_by_key.insert(physical_key.clone(), idx);
            groups.push(PhysicalDeviceGroup {
                physical_key,
                vendor_id: iface.vendor_id,
                product_id: iface.product_id,
                manufacturer,
                product,
                interfaces: vec![iface],
            });
        }
    }

    groups
}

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

/// Resolves the canonical Linux sysfs USB device path for a `/dev/hidrawN` node.
///
/// Canonicalizes `/sys/class/hidraw/hidrawN/device` and walks up past the USB interface
/// directory (e.g. `3-2.3:1.0`) to the parent USB device directory (`3-2.3`) so all
/// interfaces of the same physical USB device share a key while separate ports remain distinct.
#[cfg(target_os = "linux")]
pub fn resolve_linux_usb_parent_path(hidraw_path: &str) -> Option<String> {
    use std::path::Path;

    let name = Path::new(hidraw_path).file_name()?.to_str()?;
    if !name.starts_with("hidraw") {
        return None;
    }

    let sysfs_device = Path::new("/sys/class/hidraw").join(name).join("device");
    let canonical = std::fs::canonicalize(sysfs_device).ok()?;

    // A USB HID device sits directly under a USB interface (`<bus>-<port>:<cfg>.<iface>`),
    // which exposes `bInterfaceNumber`. Checking this avoids walking past non-USB buses such as
    // Bluetooth (`hci0:...`) up to a shared internal USB host controller.
    let usb_iface = canonical.parent()?;
    let iface_name = usb_iface.file_name()?.to_str()?;
    if !iface_name.contains(':') || !usb_iface.join("bInterfaceNumber").exists() {
        return None;
    }

    let usb_device = usb_iface.parent()?;
    if usb_device.join("idVendor").exists() && usb_device.join("idProduct").exists() {
        usb_device.to_str().map(str::to_string)
    } else {
        None
    }
}

/// Returns `None` on non-Linux targets where `/sys/class/hidraw` is unavailable.
#[cfg(not(target_os = "linux"))]
pub fn resolve_linux_usb_parent_path(_hidraw_path: &str) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{known_vendor_name, HidInterfaceInfo};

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
            make_iface("/dev/hidraw2", 0x046d, 0xc547, None, Some("Logitech"), Some("USB Receiver"), 0x0001, 0x0002, 0),
            make_iface("/dev/hidraw3", 0x046d, 0xc547, None, Some("Logitech"), Some("USB Receiver"), 0x0001, 0x0006, 1),
            make_iface("/dev/hidraw4", 0x046d, 0xc547, None, Some("Logitech"), Some("USB Receiver"), 0xff00, 0x0002, 2),
            make_iface("/dev/hidraw5", 0x046d, 0xc547, None, Some("Logitech"), Some("USB Receiver"), 0x0001, 0x0002, 0),
            make_iface("/dev/hidraw6", 0x046d, 0xc547, None, Some("Logitech"), Some("USB Receiver"), 0xff00, 0x0001, 2),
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
    fn selects_long_hidpp_interface_over_short_on_vendor_page_ff00() {
        let ifaces = vec![
            make_iface("/dev/hidraw2", 0x046d, 0xc547, None, None, None, 0x0001, 0x0002, 0),
            make_iface("/dev/hidraw3", 0x046d, 0xc547, None, None, None, 0xff00, 0x0001, 2),
            make_iface("/dev/hidraw4", 0x046d, 0xc547, None, None, None, 0xff00, 0x0002, 2),
        ];
        let selected = select_hidpp_interface(0x046d, &ifaces).expect("expected HID++ interface");
        assert_eq!(selected.path, "/dev/hidraw4");
        assert_eq!(selected.usage, 0x0002);
    }

    #[test]
    fn returns_none_for_non_logitech_vendor_hidpp_selection() {
        let ifaces = vec![
            make_iface("/dev/hidraw1", 0x9886, 0x004f, None, Some("ASTRO Gaming"), Some("ASTRO A30"), 0xff00, 0x0002, 0),
        ];
        assert!(select_hidpp_interface(0x9886, &ifaces).is_none());
    }

    #[test]
    fn resolves_known_vendor_names() {
        assert_eq!(known_vendor_name(0x046d), Some("Logitech"));
        assert_eq!(known_vendor_name(0x9886), Some("ASTRO Gaming"));
        assert_eq!(known_vendor_name(0x1234), None);
    }

    #[test]
    fn fallback_key_groups_by_serial_and_falls_back_to_path() {
        let ifaces = vec![
            make_iface("/dev/hidraw0", 0x046d, 0xc092, Some("SER123"), Some("  "), None, 0x0001, 0x0002, 0),
            make_iface("/dev/hidraw1", 0x046d, 0xc092, Some("SER123"), Some(" Logitech "), Some(" G203 "), 0xff00, 0x0001, 1),
            make_iface("/dev/hidraw2", 0x046d, 0xc092, Some("   "), None, None, 0x0001, 0x0002, 0),
            make_iface("/dev/hidraw3", 0x046d, 0xc092, None, None, None, 0x0001, 0x0002, 0),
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

    #[test]
    fn select_hidpp_interface_falls_back_from_short_to_other_ff00() {
        let short_only = vec![
            make_iface("/dev/hidraw2", 0x046d, 0xc547, None, None, None, 0x0001, 0x0002, 0),
            make_iface("/dev/hidraw3", 0x046d, 0xc547, None, None, None, 0xff00, 0x0001, 2),
            make_iface("/dev/hidraw4", 0x046d, 0xc547, None, None, None, 0xff00, 0x0004, 2),
        ];
        assert_eq!(select_hidpp_interface(0x046d, &short_only).unwrap().path, "/dev/hidraw3");

        let other_only = vec![
            make_iface("/dev/hidraw4", 0x046d, 0xc547, None, None, None, 0xff00, 0x0004, 2),
        ];
        assert_eq!(select_hidpp_interface(0x046d, &other_only).unwrap().path, "/dev/hidraw4");

        let none_ff00 = vec![
            make_iface("/dev/hidraw2", 0x046d, 0xc547, None, None, None, 0x0001, 0x0002, 0),
        ];
        assert!(select_hidpp_interface(0x046d, &none_ff00).is_none());
    }
}
