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

struct HidEntrySpec<'a> {
    id: &'a str,
    physical_key: &'a str,
    vid: u16,
    pid: u16,
    model: &'a str,
    device_type: Option<DeviceType>,
    slot: Option<u8>,
    warning: Option<ProbeWarning>,
}

fn hid_entry(spec: HidEntrySpec<'_>) -> DiscoveredHidEntry {
    DiscoveredHidEntry {
        device: HidDevice {
            id: spec.id.to_string(),
            manufacturer: "Logitech".to_string(),
            model: spec.model.to_string(),
            vendor_id: spec.vid,
            product_id: spec.pid,
            protocol: DeviceProtocol::UsbHid,
            device_type: spec.device_type,
            slot: spec.slot,
            path: "/dev/hidraw0".to_string(),
            warning: spec.warning,
            configurable: false,
        },
        group: group(spec.physical_key, spec.vid, spec.pid),
    }
}

#[test]
fn records_concrete_device_and_skips_redundant_save_when_unchanged() {
    let store = InMemoryDeviceConfigStore::empty();
    let make_discovery = || DiscoveryWithGroups {
        hid: vec![hid_entry(HidEntrySpec {
            id: "046d:c547@3-2.3:1",
            physical_key: "/sys/devices/usb3/3-2.3",
            vid: 0x046d,
            pid: 0xc547,
            model: "PRO X SUPERLIGHT",
            device_type: Some(DeviceType::Mouse),
            slot: Some(1),
            warning: None,
        })],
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
        hid: vec![hid_entry(HidEntrySpec {
            id: "046d:c547@3-2.3:1",
            physical_key: "/sys/devices/usb3/3-2.3",
            vid: 0x046d,
            pid: 0xc547,
            model: "PRO X SUPERLIGHT",
            device_type: Some(DeviceType::Mouse),
            slot: Some(1),
            warning: None,
        })],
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
        hid: vec![hid_entry(HidEntrySpec {
            id: "1234:5678@1-2",
            physical_key: "/sys/devices/usb1/1-2",
            vid: 0x1234,
            pid: 0x5678,
            model: "Unknown Device",
            device_type: None,
            slot: None,
            warning: None,
        })],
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
            hid_entry(HidEntrySpec {
                id: "046d:c547@3-2.3:1",
                physical_key: "/sys/devices/usb3/3-9.9",
                vid: 0x046d,
                pid: 0xc547,
                model: "Other Device",
                device_type: None,
                slot: None,
                warning: None,
            }),
            // Idle receiver whose saved slot ID collides with the entry above
            hid_entry(HidEntrySpec {
                id: "046d:c547@3-2.3",
                physical_key: "/sys/devices/usb3/3-2.3",
                vid: 0x046d,
                pid: 0xc547,
                model: "USB Receiver",
                device_type: None,
                slot: None,
                warning: Some(ProbeWarning::NoRespondingDevices),
            }),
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
        hid: vec![hid_entry(HidEntrySpec {
            id: "046d:c547@3-2.3:1",
            physical_key: "/sys/devices/usb3/3-2.3",
            vid: 0x046d,
            pid: 0xc547,
            model: "PRO X SUPERLIGHT",
            device_type: Some(DeviceType::Mouse),
            slot: Some(1),
            warning: None,
        })],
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
        hid: vec![hid_entry(HidEntrySpec {
            id: "2dc8:3012@1-4.1",
            physical_key: "/sys/devices/usb1/1-4.1",
            vid: 0x2dc8,
            pid: 0x3012,
            model: "Mode A Gamepad",
            device_type: Some(DeviceType::Gamepad),
            slot: None,
            warning: None,
        })],
        non_hid: vec![],
    };
    enrich_discovery(&mut back_to_a, &store);
    assert_eq!(store.save_count(), 1);

    // Repeated scan of Mode A must still be a zero-write no-op
    let mut repeat_a = DiscoveryWithGroups {
        hid: vec![hid_entry(HidEntrySpec {
            id: "2dc8:3012@1-4.1",
            physical_key: "/sys/devices/usb1/1-4.1",
            vid: 0x2dc8,
            pid: 0x3012,
            model: "Mode A Gamepad",
            device_type: Some(DeviceType::Gamepad),
            slot: None,
            warning: None,
        })],
        non_hid: vec![],
    };
    enrich_discovery(&mut repeat_a, &store);
    assert_eq!(store.save_count(), 1);

    // Dongle goes idle -> must restore Mode A (not stale Mode B)
    let mut idle = DiscoveryWithGroups {
        hid: vec![hid_entry(HidEntrySpec {
            id: "2dc8:3109@1-4.1",
            physical_key: "/sys/devices/usb1/1-4.1",
            vid: 0x2dc8,
            pid: 0x3109,
            model: "Receiver (Idle)",
            device_type: Some(DeviceType::Receiver),
            slot: None,
            warning: None,
        })],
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
        hid: vec![hid_entry(HidEntrySpec {
            id: "046d:c092@3-2.9",
            physical_key: "/sys/devices/usb3/3-2.9",
            vid: 0x046d,
            pid: 0xc092,
            model: "Unknown Device",
            device_type: None,
            slot: None,
            warning: Some(ProbeWarning::ProbeTimeout),
        })],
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
