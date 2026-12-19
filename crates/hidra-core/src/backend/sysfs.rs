#[cfg(any(target_os = "linux", test))]
use std::fs;
#[cfg(any(target_os = "linux", test))]
use std::io::ErrorKind;
#[cfg(any(target_os = "linux", test))]
use std::path::Path;
use std::path::PathBuf;

use crate::backend::{DiscoveryError, NonHidBackend};
#[cfg(any(target_os = "linux", test))]
use crate::model::DeviceProtocol;
use crate::model::UsbNonHidInfo;

const DEFAULT_SYSFS_USB_DEVICES: &str = "/sys/bus/usb/devices";

#[cfg(any(target_os = "linux", test))]
const XINPUT_INTERFACE_CLASS: u8 = 0xFF;
#[cfg(any(target_os = "linux", test))]
const XINPUT_INTERFACE_SUBCLASS: u8 = 0x5D;
#[cfg(any(target_os = "linux", test))]
const XINPUT_INTERFACE_PROTOCOL: u8 = 0x01;
#[cfg(any(target_os = "linux", test))]
const USB_VIDEO_INTERFACE_CLASS: u8 = 0x0E;
#[cfg(any(target_os = "linux", test))]
const USB_VIDEO_CONTROL_SUBCLASS: u8 = 0x01;

/// No-op non-HID backend used on non-Linux platforms and tests that do not exercise sysfs.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopNonHidBackend;

impl NonHidBackend for NoopNonHidBackend {
    fn enumerate(&self) -> Result<Vec<UsbNonHidInfo>, DiscoveryError> {
        Ok(Vec::new())
    }
}

/// Read-only USB enumeration backend that inspects Linux sysfs without opening USB endpoints
/// or detaching kernel drivers.
#[derive(Debug, Clone)]
pub struct SysfsUsbBackend {
    #[cfg_attr(all(not(target_os = "linux"), not(test)), allow(dead_code))]
    root: PathBuf,
}

impl SysfsUsbBackend {
    /// Creates a backend pointing at `/sys/bus/usb/devices`.
    pub fn new() -> Self {
        Self::from_root(DEFAULT_SYSFS_USB_DEVICES)
    }

    /// Creates a backend pointing at a custom sysfs USB devices directory (for test fixtures).
    pub fn from_root(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl Default for SysfsUsbBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl NonHidBackend for SysfsUsbBackend {
    fn enumerate(&self) -> Result<Vec<UsbNonHidInfo>, DiscoveryError> {
        #[cfg(any(target_os = "linux", test))]
        {
            scan_sysfs_usb_root(&self.root)
        }
        #[cfg(all(not(target_os = "linux"), not(test)))]
        {
            Ok(Vec::new())
        }
    }
}

#[cfg(any(target_os = "linux", test))]
fn read_trimmed_non_empty(path: &Path) -> Option<String> {
    let raw = fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(any(target_os = "linux", test))]
fn strip_hex_prefix(s: &str) -> Option<&str> {
    let hex = s
        .strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .unwrap_or(s);
    if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(hex)
}

#[cfg(any(target_os = "linux", test))]
fn read_hex_u8(path: &Path) -> Option<u8> {
    let s = read_trimmed_non_empty(path)?;
    let hex = strip_hex_prefix(&s)?;
    u8::from_str_radix(hex, 16).ok()
}

#[cfg(any(target_os = "linux", test))]
fn read_hex_u16(path: &Path) -> Option<u16> {
    let s = read_trimmed_non_empty(path)?;
    let hex = strip_hex_prefix(&s)?;
    u16::from_str_radix(hex, 16).ok()
}

#[cfg(any(target_os = "linux", test))]
fn has_usb_ids(dir: &Path) -> bool {
    dir.join("idVendor").exists() && dir.join("idProduct").exists()
}

#[cfg(any(target_os = "linux", test))]
fn resolve_usb_device_dir(root: &Path, entry_path: &Path, dev_name: &str) -> Option<PathBuf> {
    if let Ok(canonical_iface) = fs::canonicalize(entry_path)
        && let Some(parent) = canonical_iface.parent()
        && has_usb_ids(parent)
    {
        return Some(parent.to_path_buf());
    }

    let fallback_dev = root.join(dev_name);
    if has_usb_ids(&fallback_dev) {
        return fs::canonicalize(&fallback_dev).ok();
    }

    None
}

#[cfg(any(target_os = "linux", test))]
fn classify_non_hid_interface(iface_dir: &Path) -> Option<DeviceProtocol> {
    let class = read_hex_u8(&iface_dir.join("bInterfaceClass"))?;
    let subclass = read_hex_u8(&iface_dir.join("bInterfaceSubClass"))?;
    let protocol = read_hex_u8(&iface_dir.join("bInterfaceProtocol"))?;

    match (class, subclass, protocol) {
        (XINPUT_INTERFACE_CLASS, XINPUT_INTERFACE_SUBCLASS, XINPUT_INTERFACE_PROTOCOL) => {
            Some(DeviceProtocol::XInput)
        }
        (USB_VIDEO_INTERFACE_CLASS, USB_VIDEO_CONTROL_SUBCLASS, _) => {
            Some(DeviceProtocol::UsbVideo)
        }
        _ => None,
    }
}

#[cfg(any(target_os = "linux", test))]
fn scan_sysfs_usb_root(root: &Path) -> Result<Vec<UsbNonHidInfo>, DiscoveryError> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(err)
            if matches!(
                err.kind(),
                ErrorKind::NotFound | ErrorKind::PermissionDenied
            ) =>
        {
            return Ok(Vec::new());
        }
        Err(err) => return Err(DiscoveryError::EnumerationFailed(err.to_string())),
    };

    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str().map(str::to_string))
        .collect();
    names.sort();

    let mut devices = Vec::new();
    for name in names {
        let Some((dev_name, _)) = name.split_once(':') else {
            continue;
        };
        if dev_name.is_empty() {
            continue;
        }

        let entry_path = root.join(&name);
        let Some(protocol) = classify_non_hid_interface(&entry_path) else {
            continue;
        };

        let Some(usb_dev_canonical) = resolve_usb_device_dir(root, &entry_path, dev_name) else {
            continue;
        };

        let Some(vendor_id) = read_hex_u16(&usb_dev_canonical.join("idVendor")) else {
            continue;
        };
        let Some(product_id) = read_hex_u16(&usb_dev_canonical.join("idProduct")) else {
            continue;
        };

        let physical_key = usb_dev_canonical.to_string_lossy().into_owned();
        let bus_dev = root.join(dev_name);
        let path = if bus_dev.exists() {
            bus_dev.to_string_lossy().into_owned()
        } else {
            physical_key.clone()
        };

        devices.push(UsbNonHidInfo {
            physical_key,
            path,
            vendor_id,
            product_id,
            bcd_device: read_trimmed_non_empty(&usb_dev_canonical.join("bcdDevice")),
            serial_number: read_trimmed_non_empty(&usb_dev_canonical.join("serial")),
            manufacturer: read_trimmed_non_empty(&usb_dev_canonical.join("manufacturer")),
            product: read_trimmed_non_empty(&usb_dev_canonical.join("product")),
            protocol,
        });
    }

    Ok(devices)
}

/// Returns the default platform non-HID backend (`SysfsUsbBackend` on Linux, `NoopNonHidBackend` elsewhere).
pub fn default_non_hid_backend() -> Box<dyn NonHidBackend> {
    #[cfg(target_os = "linux")]
    {
        Box::new(SysfsUsbBackend::new())
    }
    #[cfg(not(target_os = "linux"))]
    {
        Box::new(NoopNonHidBackend)
    }
}
