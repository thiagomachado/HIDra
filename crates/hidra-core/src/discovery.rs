mod enrichment;

use std::collections::HashSet;

use crate::backend::{
    DiscoveryError, HidBackend, HidapiBackend, NonHidBackend, default_non_hid_backend,
};
use crate::device_config::{DeviceConfigStore, FsDeviceConfigStore};
use crate::grouping::group_interfaces;
use crate::model::{
    DeviceProtocol, DeviceType, DiscoveryResult, GENERIC_NON_HID_STATUS, HidDevice, NonHidDevice,
    PhysicalDeviceGroup, UsbNonHidInfo,
};
use crate::vendor::VendorRegistry;

fn non_empty_trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn fallback_device(group: &PhysicalDeviceGroup, registry: &VendorRegistry) -> HidDevice {
    let manufacturer = group
        .manufacturer
        .clone()
        .or_else(|| registry.vendor_name(group.vendor_id).map(str::to_string))
        .unwrap_or_else(|| "Unknown".to_string());
    let model = group
        .product
        .clone()
        .unwrap_or_else(|| "Unknown Device".to_string());
    let path = group
        .interfaces
        .first()
        .map(|iface| iface.path.clone())
        .unwrap_or_default();

    HidDevice {
        id: String::new(),
        manufacturer,
        model,
        vendor_id: group.vendor_id,
        product_id: group.product_id,
        protocol: DeviceProtocol::UsbHid,
        device_type: None,
        slot: None,
        path,
        warning: None,
        configurable: false,
    }
}

fn fallback_non_hid_device(info: &UsbNonHidInfo, registry: &VendorRegistry) -> NonHidDevice {
    let manufacturer = non_empty_trimmed(info.manufacturer.as_deref())
        .or_else(|| registry.vendor_name(info.vendor_id).map(str::to_string))
        .unwrap_or_else(|| "Unknown".to_string());
    let model =
        non_empty_trimmed(info.product.as_deref()).unwrap_or_else(|| "Unknown Device".to_string());
    let device_type = match info.protocol {
        DeviceProtocol::XInput => Some(DeviceType::Gamepad),
        DeviceProtocol::UsbVideo => Some(DeviceType::Webcam),
        _ => None,
    };

    NonHidDevice {
        id: String::new(),
        manufacturer,
        model,
        vendor_id: info.vendor_id,
        product_id: info.product_id,
        bcd_device: info.bcd_device.clone(),
        serial_number: info.serial_number.clone(),
        protocol: info.protocol.clone(),
        device_type,
        path: info.path.clone(),
        status: GENERIC_NON_HID_STATUS.to_string(),
    }
}

#[derive(Clone)]
pub(crate) struct DiscoveredHidEntry {
    pub device: HidDevice,
    pub group: PhysicalDeviceGroup,
}

pub(crate) struct DiscoveredNonHidEntry {
    pub device: NonHidDevice,
    pub physical_key: String,
}

pub(crate) struct DiscoveryWithGroups {
    pub hid: Vec<DiscoveredHidEntry>,
    pub non_hid: Vec<DiscoveredNonHidEntry>,
}

pub(crate) fn extract_topology_token(vendor_id: u16, product_id: u16, physical_key: &str) -> &str {
    let trimmed = physical_key.trim();
    if trimmed.contains('/') {
        return trimmed
            .split('/')
            .rev()
            .map(str::trim)
            .find(|segment| !segment.is_empty())
            .unwrap_or("0");
    }

    let prefix = format!("{vendor_id:04x}:{product_id:04x}:");
    if let Some(serial) = trimmed.strip_prefix(&prefix) {
        let serial = serial.trim();
        return if serial.is_empty() { "0" } else { serial };
    }

    if trimmed.is_empty() { "0" } else { trimmed }
}

pub(crate) fn build_device_id(
    vendor_id: u16,
    product_id: u16,
    physical_key: &str,
    slot: Option<u8>,
) -> String {
    let topo = extract_topology_token(vendor_id, product_id, physical_key);
    let mut id = format!("{vendor_id:04x}:{product_id:04x}@{topo}");
    if let Some(slot) = slot
        && slot != 0xFF
    {
        use std::fmt::Write;
        let _ = write!(id, ":{slot}");
    }
    id
}

pub(crate) fn assign_unique_id(seen: &mut HashSet<String>, base_id: String) -> String {
    if seen.insert(base_id.clone()) {
        return base_id;
    }

    let mut suffix = 2usize;
    loop {
        let candidate = format!("{base_id}#{suffix}");
        if seen.insert(candidate.clone()) {
            return candidate;
        }
        suffix += 1;
    }
}

/// Discovers physical HID devices (retaining their [`PhysicalDeviceGroup`]) and read-only non-HID
/// devices, assigning unique deterministic IDs across both lists.
pub(crate) fn discover_devices_with_groups(
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
) -> Result<DiscoveryWithGroups, DiscoveryError> {
    let interfaces = hid_backend.enumerate()?;
    let groups = group_interfaces(interfaces, |iface| hid_backend.physical_key(iface));
    let mut hid_physical_keys = HashSet::with_capacity(groups.len());
    let mut seen_ids = HashSet::new();
    let mut hid = Vec::with_capacity(groups.len());

    for group in groups {
        hid_physical_keys.insert(group.physical_key.clone());
        let resolved = registry
            .probe(&group, hid_backend)
            .unwrap_or_else(|| vec![fallback_device(&group, registry)]);

        for mut device in resolved {
            let base_id = build_device_id(
                device.vendor_id,
                device.product_id,
                &group.physical_key,
                device.slot,
            );
            device.id = assign_unique_id(&mut seen_ids, base_id);
            device.configurable = registry.supports_configuration(&device, &group);
            hid.push(DiscoveredHidEntry {
                device,
                group: group.clone(),
            });
        }
    }

    let mut seen_non_hid_keys = HashSet::new();
    let mut non_hid = Vec::new();
    for info in non_hid_backend.enumerate()? {
        if hid_physical_keys.contains(&info.physical_key)
            || !seen_non_hid_keys.insert(info.physical_key.clone())
        {
            continue;
        }
        let mut device = registry
            .resolve_non_hid(&info)
            .unwrap_or_else(|| fallback_non_hid_device(&info, registry));
        let base_id = build_device_id(
            device.vendor_id,
            device.product_id,
            &info.physical_key,
            None,
        );
        device.id = assign_unique_id(&mut seen_ids, base_id);
        non_hid.push(DiscoveredNonHidEntry {
            device,
            physical_key: info.physical_key,
        });
    }

    Ok(DiscoveryWithGroups { hid, non_hid })
}

/// Discovers physical HID and read-only non-HID devices using the supplied backends and `registry`.
pub fn discover_devices_with(
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
) -> Result<DiscoveryResult, DiscoveryError> {
    let discovered = discover_devices_with_groups(hid_backend, non_hid_backend, registry)?;
    Ok(DiscoveryResult {
        hid: discovered
            .hid
            .into_iter()
            .map(|entry| entry.device)
            .collect(),
        non_hid: discovered
            .non_hid
            .into_iter()
            .map(|entry| entry.device)
            .collect(),
    })
}

/// Discovers physical HID and read-only non-HID devices using the supplied backends, `registry`,
/// and `config_store` to persist recognized categories and restore idle devices.
pub fn discover_devices_with_config(
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
    config_store: &dyn DeviceConfigStore,
) -> Result<DiscoveryResult, DiscoveryError> {
    let mut discovered = discover_devices_with_groups(hid_backend, non_hid_backend, registry)?;
    enrichment::enrich_discovery(&mut discovered, config_store);
    Ok(DiscoveryResult {
        hid: discovered
            .hid
            .into_iter()
            .map(|entry| entry.device)
            .collect(),
        non_hid: discovered
            .non_hid
            .into_iter()
            .map(|entry| entry.device)
            .collect(),
    })
}

/// Discovers physical HID and read-only non-HID devices using the supplied backends and the
/// default vendor driver registry.
pub fn discover_devices_with_backends(
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
) -> Result<DiscoveryResult, DiscoveryError> {
    discover_devices_with(hid_backend, non_hid_backend, &VendorRegistry::default())
}

/// Discovers connected HID and read-only non-HID devices via the platform backends, the
/// default vendor driver registry, and the default persistent device config store (best-effort).
pub fn discover_devices() -> Result<DiscoveryResult, DiscoveryError> {
    let hid_backend = HidapiBackend::new()?;
    let non_hid_backend = default_non_hid_backend();
    let registry = VendorRegistry::default();
    match FsDeviceConfigStore::open_default() {
        Ok(store) => {
            discover_devices_with_config(&hid_backend, non_hid_backend.as_ref(), &registry, &store)
        }
        Err(_) => discover_devices_with(&hid_backend, non_hid_backend.as_ref(), &registry),
    }
}

#[cfg(test)]
mod tests;
