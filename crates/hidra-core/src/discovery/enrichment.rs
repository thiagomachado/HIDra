use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use crate::backup::format_utc_iso_timestamp;
use crate::device_config::{
    DeviceConfigEntry, DeviceConfigFile, DeviceConfigStore, is_concrete_category,
};
use crate::discovery::{
    DiscoveredHidEntry, DiscoveryWithGroups, assign_unique_id, extract_topology_token,
};
use crate::model::{DeviceProtocol, DeviceType, HidDevice, ProbeWarning};

fn meaningful_model(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "Unknown Device" {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn meaningful_manufacturer(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "Unknown" {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn is_idle_receiver_fallback(device: &HidDevice) -> bool {
    device.slot.is_none()
        && device.device_type.is_none()
        && matches!(
            device.warning,
            Some(ProbeWarning::NoRespondingDevices | ProbeWarning::ProbeTimeout)
        )
}

struct ConcreteDeviceRecord<'a> {
    device_id: &'a str,
    vendor_id: u16,
    product_id: u16,
    topology_key: String,
    slot: Option<u8>,
    detected_category: Option<DeviceType>,
    model: &'a str,
    manufacturer: &'a str,
}

fn upsert_concrete_entry(
    config: &mut DeviceConfigFile,
    dirty: &mut bool,
    record: ConcreteDeviceRecord<'_>,
) -> Option<DeviceType> {
    let existing = config.devices.get(record.device_id);
    let category_override = existing.and_then(|e| e.category_override);
    let last_model =
        meaningful_model(record.model).or_else(|| existing.and_then(|e| e.last_model.clone()));
    let last_manufacturer = meaningful_manufacturer(record.manufacturer)
        .or_else(|| existing.and_then(|e| e.last_manufacturer.clone()));

    let candidate = DeviceConfigEntry {
        vendor_id: record.vendor_id,
        product_id: record.product_id,
        topology_key: record.topology_key,
        slot: record.slot,
        detected_category: record.detected_category,
        category_override,
        last_model,
        last_manufacturer,
        last_lighting: existing.and_then(|e| e.last_lighting.clone()),
        last_buttons: existing.and_then(|e| e.last_buttons.clone()),
        last_seen_at: existing.map(|e| e.last_seen_at.clone()).unwrap_or_default(),
    };

    let superseded_by_sibling = record.slot.is_none()
        && config.devices.iter().any(|(other_id, other)| {
            other_id != record.device_id
                && other.vendor_id == record.vendor_id
                && other.topology_key == candidate.topology_key
                && other.slot.is_none()
                && (other.last_seen_at.as_str(), other_id.as_str())
                    > (candidate.last_seen_at.as_str(), record.device_id)
        });

    let changed = existing.is_none_or(|prev| !prev.state_eq(&candidate)) || superseded_by_sibling;
    if changed {
        let mut updated = candidate;
        updated.last_seen_at = format_utc_iso_timestamp(SystemTime::now());
        config.devices.insert(record.device_id.to_string(), updated);
        *dirty = true;
    }

    category_override
}

fn apply_exact_fallback(
    config: &DeviceConfigFile,
    device_id: &str,
    device_type: &mut Option<DeviceType>,
    model: &mut String,
) {
    let Some(entry) = config.devices.get(device_id) else {
        return;
    };
    if let Some(cat) = entry.effective_category() {
        *device_type = Some(cat);
        if meaningful_model(model).is_none()
            && let Some(saved_model) = &entry.last_model
        {
            *model = saved_model.clone();
        }
    }
}

fn restore_hid_from_entry(
    saved_id: &str,
    entry: &DeviceConfigEntry,
    template: &DiscoveredHidEntry,
    protocol: DeviceProtocol,
    warning: Option<ProbeWarning>,
    seen_ids: &mut HashSet<String>,
) -> DiscoveredHidEntry {
    let id = assign_unique_id(seen_ids, saved_id.to_string());
    let manufacturer = entry
        .last_manufacturer
        .clone()
        .unwrap_or_else(|| template.device.manufacturer.clone());
    let model = entry
        .last_model
        .clone()
        .unwrap_or_else(|| template.device.model.clone());

    DiscoveredHidEntry {
        device: HidDevice {
            id,
            manufacturer,
            model,
            vendor_id: template.device.vendor_id,
            product_id: template.device.product_id,
            protocol,
            device_type: entry.effective_category(),
            slot: entry.slot,
            path: template.device.path.clone(),
            warning,
            configurable: false,
        },
        group: template.group.clone(),
    }
}

pub(crate) fn enrich_discovery(
    discovered: &mut DiscoveryWithGroups,
    store: &dyn DeviceConfigStore,
) {
    let mut config = match store.load() {
        Ok(Some(cfg)) => cfg,
        Ok(None) => DeviceConfigFile::default(),
        Err(_) => return,
    };

    let mut seen_ids: HashSet<String> = discovered
        .hid
        .iter()
        .map(|e| e.device.id.clone())
        .chain(discovered.non_hid.iter().map(|e| e.device.id.clone()))
        .collect();
    let mut dirty = false;

    // Pass A: record concrete devices, apply manual overrides, and restore direct non-receiver fallbacks.
    for entry in &mut discovered.non_hid {
        let topology_key = extract_topology_token(
            entry.device.vendor_id,
            entry.device.product_id,
            &entry.physical_key,
        )
        .to_string();

        if is_concrete_category(entry.device.device_type) {
            if let Some(override_cat) = upsert_concrete_entry(
                &mut config,
                &mut dirty,
                ConcreteDeviceRecord {
                    device_id: &entry.device.id,
                    vendor_id: entry.device.vendor_id,
                    product_id: entry.device.product_id,
                    topology_key,
                    slot: None,
                    detected_category: entry.device.device_type,
                    model: &entry.device.model,
                    manufacturer: &entry.device.manufacturer,
                },
            ) {
                entry.device.device_type = Some(override_cat);
            }
        } else {
            apply_exact_fallback(
                &config,
                &entry.device.id,
                &mut entry.device.device_type,
                &mut entry.device.model,
            );
        }
    }

    for entry in &mut discovered.hid {
        let topology_key = extract_topology_token(
            entry.device.vendor_id,
            entry.device.product_id,
            &entry.group.physical_key,
        )
        .to_string();

        if is_concrete_category(entry.device.device_type) {
            let slot = entry.device.slot.filter(|&s| s != 0xFF);
            if let Some(override_cat) = upsert_concrete_entry(
                &mut config,
                &mut dirty,
                ConcreteDeviceRecord {
                    device_id: &entry.device.id,
                    vendor_id: entry.device.vendor_id,
                    product_id: entry.device.product_id,
                    topology_key,
                    slot,
                    detected_category: entry.device.device_type,
                    model: &entry.device.model,
                    manufacturer: &entry.device.manufacturer,
                },
            ) {
                entry.device.device_type = Some(override_cat);
            }
        } else if !is_idle_receiver_fallback(&entry.device)
            && entry.device.device_type != Some(DeviceType::Receiver)
        {
            apply_exact_fallback(
                &config,
                &entry.device.id,
                &mut entry.device.device_type,
                &mut entry.device.model,
            );
        }
    }

    // Pass B: restore idle receivers and sleeping multi-slot siblings, preserving group order.
    let mut group_order: Vec<String> = Vec::new();
    let mut grouped: HashMap<String, Vec<DiscoveredHidEntry>> = HashMap::new();
    for entry in std::mem::take(&mut discovered.hid) {
        let key = entry.group.physical_key.clone();
        if !grouped.contains_key(&key) {
            group_order.push(key.clone());
        }
        grouped.entry(key).or_default().push(entry);
    }

    let mut enriched_hid = Vec::new();
    for key in group_order {
        let mut entries = grouped.remove(&key).unwrap_or_default();
        if entries.is_empty() {
            continue;
        }

        let group_vid = entries[0].group.vendor_id;
        let group_pid = entries[0].group.product_id;
        let topology_key =
            extract_topology_token(group_vid, group_pid, &entries[0].group.physical_key)
                .to_string();

        // Case 1: Idle receiver fallback (e.g. Logitech receiver with no responding devices).
        if entries.len() == 1 && is_idle_receiver_fallback(&entries[0].device) {
            let mut matches: Vec<(&String, &DeviceConfigEntry)> = config
                .devices
                .iter()
                .filter(|(_, cfg)| {
                    cfg.vendor_id == group_vid
                        && cfg.product_id == group_pid
                        && cfg.topology_key == topology_key
                        && cfg.slot.is_some()
                        && cfg.effective_category().is_some()
                })
                .collect();
            matches
                .sort_by(|(id_a, a), (id_b, b)| a.slot.cmp(&b.slot).then_with(|| id_a.cmp(id_b)));

            if !matches.is_empty() {
                let fallback = entries.remove(0);
                seen_ids.remove(&fallback.device.id);
                for (saved_id, cfg) in matches {
                    enriched_hid.push(restore_hid_from_entry(
                        saved_id,
                        cfg,
                        &fallback,
                        fallback.device.protocol.clone(),
                        fallback.device.warning.clone(),
                        &mut seen_ids,
                    ));
                }
                continue;
            }

            // Non-slotted device that timed out or didn't respond: fall back to exact device ID.
            let dev = &mut entries[0].device;
            apply_exact_fallback(&config, &dev.id, &mut dev.device_type, &mut dev.model);
        }

        // Case 2: Partially awake multi-slot receiver (e.g. Logitech Unifying/Bolt).
        let active_slots: HashSet<u8> = entries
            .iter()
            .filter_map(|e| e.device.slot.filter(|&s| s != 0xFF))
            .collect();
        if !active_slots.is_empty() {
            let mut sleeping: Vec<(&String, &DeviceConfigEntry)> = config
                .devices
                .iter()
                .filter(|(_, cfg)| {
                    cfg.vendor_id == group_vid
                        && cfg.product_id == group_pid
                        && cfg.topology_key == topology_key
                        && cfg
                            .slot
                            .is_some_and(|s| s != 0xFF && !active_slots.contains(&s))
                        && cfg.effective_category().is_some()
                })
                .collect();
            sleeping
                .sort_by(|(id_a, a), (id_b, b)| a.slot.cmp(&b.slot).then_with(|| id_a.cmp(id_b)));

            let template = entries[0].clone();
            enriched_hid.extend(entries);
            for (saved_id, cfg) in sleeping {
                enriched_hid.push(restore_hid_from_entry(
                    saved_id,
                    cfg,
                    &template,
                    DeviceProtocol::UsbHid,
                    Some(ProbeWarning::NoRespondingDevices),
                    &mut seen_ids,
                ));
            }
            continue;
        }

        // Case 3: PID-changing idle receiver (e.g. 8BitDo PID_IDLE).
        if entries.len() == 1
            && entries[0].device.device_type == Some(DeviceType::Receiver)
            && entries[0].device.slot.is_none()
        {
            let entry = &mut entries[0];
            if let Some(exact) = config.devices.get(&entry.device.id)
                && let Some(cat) = exact.effective_category()
            {
                entry.device.device_type = Some(cat);
                if let Some(saved_model) = &exact.last_model {
                    entry.device.model = saved_model.clone();
                }
            } else if let Some((_, best)) = config
                .devices
                .iter()
                .filter(|(_, cfg)| {
                    cfg.vendor_id == entry.device.vendor_id
                        && cfg.topology_key == topology_key
                        && cfg.slot.is_none()
                        && cfg.effective_category().is_some()
                })
                .max_by(|(id_a, a), (id_b, b)| {
                    a.last_seen_at
                        .cmp(&b.last_seen_at)
                        .then_with(|| id_a.cmp(id_b))
                })
            {
                entry.device.device_type = best.effective_category();
                if let Some(saved_model) = &best.last_model {
                    entry.device.model = saved_model.clone();
                }
            }
        }

        enriched_hid.extend(entries);
    }

    discovered.hid = enriched_hid;

    if dirty {
        let _ = store.save(&config);
    }
}

#[cfg(test)]
mod tests;
