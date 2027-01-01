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

#[allow(clippy::too_many_arguments)]
fn upsert_concrete_entry(
    config: &mut DeviceConfigFile,
    dirty: &mut bool,
    device_id: &str,
    vendor_id: u16,
    product_id: u16,
    topology_key: String,
    slot: Option<u8>,
    detected_category: Option<DeviceType>,
    model: &str,
    manufacturer: &str,
) -> Option<DeviceType> {
    let existing = config.devices.get(device_id);
    let category_override = existing.and_then(|e| e.category_override);
    let last_model =
        meaningful_model(model).or_else(|| existing.and_then(|e| e.last_model.clone()));
    let last_manufacturer = meaningful_manufacturer(manufacturer)
        .or_else(|| existing.and_then(|e| e.last_manufacturer.clone()));

    let candidate = DeviceConfigEntry {
        vendor_id,
        product_id,
        topology_key,
        slot,
        detected_category,
        category_override,
        last_model,
        last_manufacturer,
        last_lighting: existing.and_then(|e| e.last_lighting.clone()),
        last_buttons: existing.and_then(|e| e.last_buttons.clone()),
        last_seen_at: existing.map(|e| e.last_seen_at.clone()).unwrap_or_default(),
    };

    let superseded_by_sibling = slot.is_none()
        && config.devices.iter().any(|(other_id, other)| {
            other_id != device_id
                && other.vendor_id == vendor_id
                && other.topology_key == candidate.topology_key
                && other.slot.is_none()
                && (other.last_seen_at.as_str(), other_id.as_str())
                    > (candidate.last_seen_at.as_str(), device_id)
        });

    let changed = existing.is_none_or(|prev| !prev.state_eq(&candidate)) || superseded_by_sibling;
    if changed {
        let mut updated = candidate;
        updated.last_seen_at = format_utc_iso_timestamp(SystemTime::now());
        config.devices.insert(device_id.to_string(), updated);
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
                &entry.device.id,
                entry.device.vendor_id,
                entry.device.product_id,
                topology_key,
                None,
                entry.device.device_type,
                &entry.device.model,
                &entry.device.manufacturer,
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
                &entry.device.id,
                entry.device.vendor_id,
                entry.device.product_id,
                topology_key,
                slot,
                entry.device.device_type,
                &entry.device.model,
                &entry.device.manufacturer,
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
mod tests {
    use std::path::PathBuf;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::device_config::{
        DeviceConfigEntry, DeviceConfigError, DeviceConfigFile, DeviceConfigStore,
    };
    use crate::discovery::{DiscoveredHidEntry, DiscoveredNonHidEntry, DiscoveryWithGroups};
    use crate::model::{DeviceProtocol, DeviceType, HidDevice, PhysicalDeviceGroup, ProbeWarning};

    use super::enrich_discovery;

    struct InMemoryDeviceConfigStore {
        state: Mutex<Result<Option<DeviceConfigFile>, DeviceConfigError>>,
        save_count: AtomicUsize,
    }

    impl InMemoryDeviceConfigStore {
        fn empty() -> Self {
            Self {
                state: Mutex::new(Ok(None)),
                save_count: AtomicUsize::new(0),
            }
        }

        fn with_file(file: DeviceConfigFile) -> Self {
            Self {
                state: Mutex::new(Ok(Some(file))),
                save_count: AtomicUsize::new(0),
            }
        }

        fn failing_load(err: DeviceConfigError) -> Self {
            Self {
                state: Mutex::new(Err(err)),
                save_count: AtomicUsize::new(0),
            }
        }

        fn save_count(&self) -> usize {
            self.save_count.load(Ordering::SeqCst)
        }

        fn snapshot(&self) -> Option<DeviceConfigFile> {
            self.state.lock().unwrap().clone().ok().flatten()
        }
    }

    impl DeviceConfigStore for InMemoryDeviceConfigStore {
        fn load(&self) -> Result<Option<DeviceConfigFile>, DeviceConfigError> {
            self.state.lock().unwrap().clone()
        }

        fn save(&self, config: &DeviceConfigFile) -> Result<PathBuf, DeviceConfigError> {
            self.save_count.fetch_add(1, Ordering::SeqCst);
            *self.state.lock().unwrap() = Ok(Some(config.clone()));
            Ok(PathBuf::from("/memory/devices.json"))
        }
    }

    fn group(physical_key: &str, vid: u16, pid: u16) -> PhysicalDeviceGroup {
        PhysicalDeviceGroup {
            physical_key: physical_key.to_string(),
            vendor_id: vid,
            product_id: pid,
            manufacturer: Some("Logitech".to_string()),
            product: Some("USB Receiver".to_string()),
            interfaces: vec![],
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn hid_entry(
        id: &str,
        physical_key: &str,
        vid: u16,
        pid: u16,
        model: &str,
        device_type: Option<DeviceType>,
        slot: Option<u8>,
        warning: Option<ProbeWarning>,
    ) -> DiscoveredHidEntry {
        DiscoveredHidEntry {
            device: HidDevice {
                id: id.to_string(),
                manufacturer: "Logitech".to_string(),
                model: model.to_string(),
                vendor_id: vid,
                product_id: pid,
                protocol: DeviceProtocol::UsbHid,
                device_type,
                slot,
                path: "/dev/hidraw0".to_string(),
                warning,
                configurable: false,
            },
            group: group(physical_key, vid, pid),
        }
    }

    #[test]
    fn records_concrete_device_and_skips_redundant_save_when_unchanged() {
        let store = InMemoryDeviceConfigStore::empty();
        let make_discovery = || DiscoveryWithGroups {
            hid: vec![hid_entry(
                "046d:c547@3-2.3:1",
                "/sys/devices/usb3/3-2.3",
                0x046d,
                0xc547,
                "PRO X SUPERLIGHT",
                Some(DeviceType::Mouse),
                Some(1),
                None,
            )],
            non_hid: Vec::<DiscoveredNonHidEntry>::new(),
        };

        let mut first = make_discovery();
        enrich_discovery(&mut first, &store);
        assert_eq!(store.save_count(), 1);
        let first_seen = store
            .snapshot()
            .unwrap()
            .devices
            .get("046d:c547@3-2.3:1")
            .unwrap()
            .last_seen_at
            .clone();
        assert!(!first_seen.is_empty());

        let mut second = make_discovery();
        enrich_discovery(&mut second, &store);
        assert_eq!(store.save_count(), 1);
        assert_eq!(
            store
                .snapshot()
                .unwrap()
                .devices
                .get("046d:c547@3-2.3:1")
                .unwrap()
                .last_seen_at,
            first_seen
        );
    }

    #[test]
    fn applies_category_override_without_overwriting_it_on_rediscovery() {
        let mut seeded = DeviceConfigFile::default();
        seeded.devices.insert(
            "046d:c547@3-2.3:1".to_string(),
            DeviceConfigEntry {
                vendor_id: 0x046d,
                product_id: 0xc547,
                topology_key: "3-2.3".to_string(),
                slot: Some(1),
                detected_category: Some(DeviceType::Mouse),
                category_override: Some(DeviceType::Trackball),
                last_model: Some("Old Name".to_string()),
                last_manufacturer: Some("Logitech".to_string()),
                last_lighting: None,
                last_buttons: None,
                last_seen_at: "2026-12-20T00:00:00.000Z".to_string(),
            },
        );
        let store = InMemoryDeviceConfigStore::with_file(seeded);

        let mut discovered = DiscoveryWithGroups {
            hid: vec![hid_entry(
                "046d:c547@3-2.3:1",
                "/sys/devices/usb3/3-2.3",
                0x046d,
                0xc547,
                "PRO X SUPERLIGHT",
                Some(DeviceType::Mouse),
                Some(1),
                None,
            )],
            non_hid: vec![],
        };

        enrich_discovery(&mut discovered, &store);

        assert_eq!(
            discovered.hid[0].device.device_type,
            Some(DeviceType::Trackball)
        );
        let saved = store
            .snapshot()
            .unwrap()
            .devices
            .get("046d:c547@3-2.3:1")
            .unwrap()
            .clone();
        assert_eq!(saved.category_override, Some(DeviceType::Trackball));
        assert_eq!(saved.detected_category, Some(DeviceType::Mouse));
        assert_eq!(saved.last_model.as_deref(), Some("PRO X SUPERLIGHT"));
    }

    #[test]
    fn exact_id_match_restores_category_and_blank_model_for_direct_device() {
        let mut seeded = DeviceConfigFile::default();
        seeded.devices.insert(
            "1234:5678@1-2".to_string(),
            DeviceConfigEntry {
                vendor_id: 0x1234,
                product_id: 0x5678,
                topology_key: "1-2".to_string(),
                slot: None,
                detected_category: None,
                category_override: Some(DeviceType::Keyboard),
                last_model: Some("Custom Split Keyboard".to_string()),
                last_manufacturer: Some("Acme".to_string()),
                last_lighting: None,
                last_buttons: None,
                last_seen_at: "2026-12-20T00:00:00.000Z".to_string(),
            },
        );
        let store = InMemoryDeviceConfigStore::with_file(seeded);

        let mut discovered = DiscoveryWithGroups {
            hid: vec![hid_entry(
                "1234:5678@1-2",
                "/sys/devices/usb1/1-2",
                0x1234,
                0x5678,
                "Unknown Device",
                None,
                None,
                None,
            )],
            non_hid: vec![],
        };

        enrich_discovery(&mut discovered, &store);

        assert_eq!(
            discovered.hid[0].device.device_type,
            Some(DeviceType::Keyboard)
        );
        assert_eq!(discovered.hid[0].device.model, "Custom Split Keyboard");
    }

    #[test]
    fn restored_idle_id_collision_is_disambiguated_by_assign_unique_id() {
        let mut seeded = DeviceConfigFile::default();
        seeded.devices.insert(
            "046d:c547@3-2.3:1".to_string(),
            DeviceConfigEntry {
                vendor_id: 0x046d,
                product_id: 0xc547,
                topology_key: "3-2.3".to_string(),
                slot: Some(1),
                detected_category: Some(DeviceType::Mouse),
                category_override: None,
                last_model: Some("PRO X SUPERLIGHT".to_string()),
                last_manufacturer: Some("Logitech".to_string()),
                last_lighting: None,
                last_buttons: None,
                last_seen_at: "2026-12-20T00:00:00.000Z".to_string(),
            },
        );
        let store = InMemoryDeviceConfigStore::with_file(seeded);

        let mut discovered = DiscoveryWithGroups {
            hid: vec![
                // Existing device already occupying the colliding ID (non-concrete, so Pass A does not overwrite the saved entry's topology)
                hid_entry(
                    "046d:c547@3-2.3:1",
                    "/sys/devices/usb3/3-9.9",
                    0x046d,
                    0xc547,
                    "Other Device",
                    None,
                    None,
                    None,
                ),
                // Idle receiver whose saved slot ID collides with the entry above
                hid_entry(
                    "046d:c547@3-2.3",
                    "/sys/devices/usb3/3-2.3",
                    0x046d,
                    0xc547,
                    "USB Receiver",
                    None,
                    None,
                    Some(ProbeWarning::NoRespondingDevices),
                ),
            ],
            non_hid: vec![],
        };

        enrich_discovery(&mut discovered, &store);

        assert_eq!(discovered.hid.len(), 2);
        assert_eq!(discovered.hid[0].device.id, "046d:c547@3-2.3:1");
        assert_eq!(discovered.hid[1].device.id, "046d:c547@3-2.3:1#2");
        assert_eq!(
            discovered.hid[1].device.device_type,
            Some(DeviceType::Mouse)
        );
    }

    #[test]
    fn corrupt_store_load_error_skips_save_and_leaves_discovery_intact() {
        let store = InMemoryDeviceConfigStore::failing_load(DeviceConfigError::InvalidFormat {
            path: PathBuf::from("/tmp/devices.json"),
            reason: "corrupt json".to_string(),
        });

        let mut discovered = DiscoveryWithGroups {
            hid: vec![hid_entry(
                "046d:c547@3-2.3:1",
                "/sys/devices/usb3/3-2.3",
                0x046d,
                0xc547,
                "PRO X SUPERLIGHT",
                Some(DeviceType::Mouse),
                Some(1),
                None,
            )],
            non_hid: vec![],
        };
        let before = discovered.hid[0].device.clone();

        enrich_discovery(&mut discovered, &store);

        assert_eq!(discovered.hid[0].device, before);
        assert_eq!(store.save_count(), 0);
    }

    #[test]
    fn switching_a_to_b_to_a_on_same_port_bumps_last_seen_and_restores_a_when_idle() {
        let mut seeded = DeviceConfigFile::default();
        seeded.devices.insert(
            "2dc8:3012@1-4.1".to_string(),
            DeviceConfigEntry {
                vendor_id: 0x2dc8,
                product_id: 0x3012,
                topology_key: "1-4.1".to_string(),
                slot: None,
                detected_category: Some(DeviceType::Gamepad),
                category_override: None,
                last_model: Some("Mode A Gamepad".to_string()),
                last_manufacturer: Some("Logitech".to_string()),
                last_lighting: None,
                last_buttons: None,
                last_seen_at: "2020-01-01T00:00:00.000Z".to_string(),
            },
        );
        seeded.devices.insert(
            "2dc8:3106@1-4.1".to_string(),
            DeviceConfigEntry {
                vendor_id: 0x2dc8,
                product_id: 0x3106,
                topology_key: "1-4.1".to_string(),
                slot: None,
                detected_category: Some(DeviceType::Gamepad),
                category_override: None,
                last_model: Some("Mode B XInput".to_string()),
                last_manufacturer: Some("Logitech".to_string()),
                last_lighting: None,
                last_buttons: None,
                last_seen_at: "2020-01-02T00:00:00.000Z".to_string(),
            },
        );
        let store = InMemoryDeviceConfigStore::with_file(seeded);

        // User switches back to Mode A (unchanged state, but B currently has newer last_seen_at)
        let mut back_to_a = DiscoveryWithGroups {
            hid: vec![hid_entry(
                "2dc8:3012@1-4.1",
                "/sys/devices/usb1/1-4.1",
                0x2dc8,
                0x3012,
                "Mode A Gamepad",
                Some(DeviceType::Gamepad),
                None,
                None,
            )],
            non_hid: vec![],
        };
        enrich_discovery(&mut back_to_a, &store);
        assert_eq!(store.save_count(), 1);

        // Repeated scan of Mode A must still be a zero-write no-op
        let mut repeat_a = DiscoveryWithGroups {
            hid: vec![hid_entry(
                "2dc8:3012@1-4.1",
                "/sys/devices/usb1/1-4.1",
                0x2dc8,
                0x3012,
                "Mode A Gamepad",
                Some(DeviceType::Gamepad),
                None,
                None,
            )],
            non_hid: vec![],
        };
        enrich_discovery(&mut repeat_a, &store);
        assert_eq!(store.save_count(), 1);

        // Dongle goes idle -> must restore Mode A (not stale Mode B)
        let mut idle = DiscoveryWithGroups {
            hid: vec![hid_entry(
                "2dc8:3109@1-4.1",
                "/sys/devices/usb1/1-4.1",
                0x2dc8,
                0x3109,
                "Receiver (Idle)",
                Some(DeviceType::Receiver),
                None,
                None,
            )],
            non_hid: vec![],
        };
        enrich_discovery(&mut idle, &store);
        assert_eq!(idle.hid[0].device.device_type, Some(DeviceType::Gamepad));
        assert_eq!(idle.hid[0].device.model, "Mode A Gamepad");
    }

    #[test]
    fn non_slotted_device_timeout_restores_exact_saved_entry() {
        let mut seeded = DeviceConfigFile::default();
        seeded.devices.insert(
            "046d:c092@3-2.9".to_string(),
            DeviceConfigEntry {
                vendor_id: 0x046d,
                product_id: 0xc092,
                topology_key: "3-2.9".to_string(),
                slot: None,
                detected_category: Some(DeviceType::Mouse),
                category_override: None,
                last_model: Some("G203 LIGHTSYNC".to_string()),
                last_manufacturer: Some("Logitech".to_string()),
                last_lighting: None,
                last_buttons: None,
                last_seen_at: "2020-01-01T00:00:00.000Z".to_string(),
            },
        );
        let store = InMemoryDeviceConfigStore::with_file(seeded);

        let mut timed_out = DiscoveryWithGroups {
            hid: vec![hid_entry(
                "046d:c092@3-2.9",
                "/sys/devices/usb3/3-2.9",
                0x046d,
                0xc092,
                "Unknown Device",
                None,
                None,
                Some(ProbeWarning::ProbeTimeout),
            )],
            non_hid: vec![],
        };

        enrich_discovery(&mut timed_out, &store);

        assert_eq!(timed_out.hid[0].device.device_type, Some(DeviceType::Mouse));
        assert_eq!(timed_out.hid[0].device.model, "G203 LIGHTSYNC");
        assert_eq!(
            timed_out.hid[0].device.warning,
            Some(ProbeWarning::ProbeTimeout)
        );
    }
}
