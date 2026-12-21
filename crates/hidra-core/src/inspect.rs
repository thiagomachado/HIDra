use crate::backend::{HidBackend, HidapiBackend, NonHidBackend, default_non_hid_backend};
use crate::capabilities::{
    DeviceCapability, DeviceInspection, DeviceTelemetry, FirmwareComponent, FirmwareEntityType,
    FirmwareInfo, InspectError, InspectedDevice,
};
use crate::discovery::{DiscoveredHidEntry, DiscoveryWithGroups, discover_devices_with_groups};
use crate::model::{DeviceProtocol, NonHidDevice};
use crate::vendor::VendorRegistry;

pub(crate) enum ResolvedTarget {
    Hid(DiscoveredHidEntry),
    NonHid(NonHidDevice),
}

pub(crate) fn resolve_target(
    target: &str,
    mut discovered: DiscoveryWithGroups,
) -> Result<ResolvedTarget, InspectError> {
    if let Some(pos) = discovered.hid.iter().position(|e| e.device.id == target) {
        return Ok(ResolvedTarget::Hid(discovered.hid.swap_remove(pos)));
    }
    if let Some(pos) = discovered
        .non_hid
        .iter()
        .position(|entry| entry.device.id == target)
    {
        return Ok(ResolvedTarget::NonHid(
            discovered.non_hid.swap_remove(pos).device,
        ));
    }

    if let Some((path_part, slot_str)) = target.rsplit_once(':')
        && let Ok(slot_num) = slot_str.parse::<u8>()
    {
        let matching_indices: Vec<usize> = discovered
            .hid
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| {
                (entry.device.path == path_part && entry.device.slot == Some(slot_num))
                    .then_some(idx)
            })
            .collect();
        match matching_indices.len() {
            0 => {}
            1 => {
                return Ok(ResolvedTarget::Hid(
                    discovered.hid.swap_remove(matching_indices[0]),
                ));
            }
            _ => {
                let candidates = matching_indices
                    .into_iter()
                    .map(|idx| discovered.hid[idx].device.id.clone())
                    .collect();
                return Err(InspectError::AmbiguousTarget {
                    target: target.to_string(),
                    candidates,
                });
            }
        }
    }

    enum MatchIndex {
        Hid(usize),
        NonHid(usize),
    }

    let mut matches = Vec::new();
    for (idx, entry) in discovered.hid.iter().enumerate() {
        if entry.device.path == target {
            matches.push(MatchIndex::Hid(idx));
        }
    }
    for (idx, entry) in discovered.non_hid.iter().enumerate() {
        if entry.device.path == target {
            matches.push(MatchIndex::NonHid(idx));
        }
    }

    match matches.len() {
        0 => Err(InspectError::NotFound {
            target: target.to_string(),
        }),
        1 => match matches.pop().expect("single match") {
            MatchIndex::Hid(idx) => Ok(ResolvedTarget::Hid(discovered.hid.swap_remove(idx))),
            MatchIndex::NonHid(idx) => Ok(ResolvedTarget::NonHid(
                discovered.non_hid.swap_remove(idx).device,
            )),
        },
        _ => {
            let candidates = matches
                .into_iter()
                .map(|m| match m {
                    MatchIndex::Hid(idx) => discovered.hid[idx].device.id.clone(),
                    MatchIndex::NonHid(idx) => discovered.non_hid[idx].device.id.clone(),
                })
                .collect();
            Err(InspectError::AmbiguousTarget {
                target: target.to_string(),
                candidates,
            })
        }
    }
}

fn inspect_hid_entry(
    entry: DiscoveredHidEntry,
    hid_backend: &dyn HidBackend,
    registry: &VendorRegistry,
) -> DeviceInspection {
    let details = if matches!(entry.device.protocol, DeviceProtocol::Vendor { .. }) {
        registry.inspect(&entry.device, &entry.group, hid_backend)
    } else {
        None
    };

    let (capabilities, telemetry, warnings) = match details {
        Some(details) => (details.capabilities, details.telemetry, details.warnings),
        None => (
            Vec::new(),
            DeviceTelemetry::default(),
            entry.device.warning.clone().into_iter().collect(),
        ),
    };

    DeviceInspection {
        device: InspectedDevice::Hid(entry.device),
        capabilities,
        telemetry,
        warnings,
    }
}

fn format_bcd_device_version(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() == 4 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(format!("{}.{}", &trimmed[..2], &trimmed[2..]))
    } else {
        Some(trimmed.to_string())
    }
}

fn inspect_non_hid_device(device: NonHidDevice) -> DeviceInspection {
    let version = device
        .bcd_device
        .as_deref()
        .and_then(format_bcd_device_version);

    let (capabilities, telemetry) = match version {
        Some(version) => (
            vec![DeviceCapability::Firmware],
            DeviceTelemetry {
                firmware: Some(FirmwareInfo {
                    components: vec![FirmwareComponent {
                        entity_type: FirmwareEntityType::Hardware,
                        prefix: Some("USB".to_string()),
                        version,
                    }],
                }),
                ..Default::default()
            },
        ),
        None => (Vec::new(), DeviceTelemetry::default()),
    };

    DeviceInspection {
        device: InspectedDevice::NonHid(device),
        capabilities,
        telemetry,
        warnings: Vec::new(),
    }
}

/// Inspects a single device identified by canonical `id`, `path:slot`, or `path`
/// using the supplied backends and vendor driver registry.
pub fn inspect_device_with(
    target: &str,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
) -> Result<DeviceInspection, InspectError> {
    let target = target.trim();
    if target.is_empty() {
        return Err(InspectError::NotFound {
            target: String::new(),
        });
    }

    let discovered = discover_devices_with_groups(hid_backend, non_hid_backend, registry)?;
    match resolve_target(target, discovered)? {
        ResolvedTarget::Hid(entry) => Ok(inspect_hid_entry(entry, hid_backend, registry)),
        ResolvedTarget::NonHid(device) => Ok(inspect_non_hid_device(device)),
    }
}

/// Inspects a single device identified by canonical `id`, `path:slot`, or `path`
/// using the supplied backends and the default vendor driver registry.
pub fn inspect_device_with_backends(
    target: &str,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
) -> Result<DeviceInspection, InspectError> {
    inspect_device_with(
        target,
        hid_backend,
        non_hid_backend,
        &VendorRegistry::default(),
    )
}

/// Inspects a single device identified by canonical `id`, `path:slot`, or `path`
/// via the platform backends and the default vendor driver registry.
pub fn inspect_device(target: &str) -> Result<DeviceInspection, InspectError> {
    let hid_backend = HidapiBackend::new()?;
    let non_hid_backend = default_non_hid_backend();
    inspect_device_with_backends(target, &hid_backend, non_hid_backend.as_ref())
}
