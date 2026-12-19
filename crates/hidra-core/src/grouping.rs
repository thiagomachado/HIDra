use std::collections::HashMap;

use crate::model::{HidInterfaceInfo, PhysicalDeviceGroup};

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

/// Resolves the canonical USB device parent path from a canonical sysfs HID device path.
///
/// Walks upward through at most two USB HID bus ancestors (`0003:...`, covering both direct
/// USB HID nodes and nested `hid-logitech-dj` receiver children) to locate the USB interface
/// directory (`<bus>-<port>:<cfg>.<iface>` containing `bInterfaceNumber`), then verifies and
/// returns its parent USB device directory (containing `idVendor` and `idProduct`).
#[cfg(any(target_os = "linux", test))]
fn resolve_usb_parent_from_device_path(device_path: &std::path::Path) -> Option<String> {
    let mut current = device_path;
    for _ in 0..2 {
        let name = current.file_name()?.to_str()?;
        if !name.starts_with("0003:") {
            return None;
        }

        let parent = current.parent()?;
        let parent_name = parent.file_name()?.to_str()?;
        if parent_name.contains(':') && parent.join("bInterfaceNumber").exists() {
            let usb_device = parent.parent()?;
            if usb_device.join("idVendor").exists() && usb_device.join("idProduct").exists() {
                return usb_device.to_str().map(str::to_string);
            }
            return None;
        }

        current = parent;
    }

    None
}

/// Resolves the canonical Linux sysfs USB device path for a `/dev/hidrawN` node.
///
/// Canonicalizes `/sys/class/hidraw/hidrawN/device` and walks up past up to two USB HID
/// device nodes and the USB interface directory (e.g. `3-2.3:1.0`) to the parent USB device
/// directory (`3-2.3`) so all interfaces and `hid-logitech-dj` child nodes of the same
/// physical USB device share a key while separate ports remain distinct.
#[cfg(target_os = "linux")]
pub fn resolve_linux_usb_parent_path(hidraw_path: &str) -> Option<String> {
    use std::path::Path;

    let name = Path::new(hidraw_path).file_name()?.to_str()?;
    if !name.starts_with("hidraw") {
        return None;
    }

    let sysfs_device = Path::new("/sys/class/hidraw").join(name).join("device");
    let canonical = std::fs::canonicalize(sysfs_device).ok()?;
    resolve_usb_parent_from_device_path(&canonical)
}

/// Returns `None` on non-Linux targets where `/sys/class/hidraw` is unavailable.
#[cfg(not(target_os = "linux"))]
pub fn resolve_linux_usb_parent_path(_hidraw_path: &str) -> Option<String> {
    None
}

#[cfg(test)]
mod tests;
