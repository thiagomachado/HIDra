mod common;

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use common::{StubHidBackend, StubNonHidBackend, sample_snapshot};
use hidra_core::backend::HidBackend;
use hidra_core::backup::{
    BackupEntry, BackupError, BackupKind, BackupStore, DeviceSnapshot, MemoryBackupStore,
    SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot,
};
use hidra_core::capabilities::{
    BatteryChargeState, BatteryLevel, BatteryStatus, DeviceCapability, DeviceInspection,
    DeviceTelemetry, DpiTelemetry, FirmwareComponent, FirmwareEntityType, FirmwareInfo,
    InspectedDevice, InspectionDetails, ProfileMode, ProfileSummary,
};
use hidra_core::device_config::{
    DEVICE_CONFIG_SCHEMA_VERSION, DeviceConfigEntry, DeviceConfigFile, DeviceConfigStore,
    MemoryDeviceConfigStore,
};
use hidra_core::model::{
    DeviceProtocol, DeviceType, DiscoveryResult, HidDevice, HidInterfaceInfo, NonHidDevice,
    PhysicalDeviceGroup, ProbeWarning, UsbNonHidInfo,
};
use hidra_core::session::{
    BackupListReport, ButtonInfo, ButtonListReport, CapturedDeviceSnapshot, CommitReport,
    ConfigChange, RestoreReport, RestoreSnapshotResult, RollbackOutcome, SessionError,
    capture_device_snapshot_with, restore_device_snapshot_with,
};
use hidra_core::vendor::{VendorDriver, VendorRegistry, VendorSessionSnapshot};

const LOGITECH_VID: u16 = 0x046d;
const LOGITECH_PID: u16 = 0xc547;
const LOGITECH_DEVICE_ID: &str = "046d:c547@usb-1";

struct MockLogitechMouseDriver {
    restore_calls: Arc<Mutex<Vec<DeviceSnapshot>>>,
}

impl MockLogitechMouseDriver {
    fn new(restore_calls: Arc<Mutex<Vec<DeviceSnapshot>>>) -> Self {
        Self { restore_calls }
    }
}

impl VendorDriver for MockLogitechMouseDriver {
    fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
        group.vendor_id == LOGITECH_VID && group.product_id == LOGITECH_PID
    }

    fn probe(
        &self,
        _group: &PhysicalDeviceGroup,
        _backend: &dyn HidBackend,
    ) -> Option<Vec<HidDevice>> {
        Some(vec![HidDevice {
            id: String::new(),
            manufacturer: "Logitech".to_string(),
            model: "PRO X SUPERLIGHT".to_string(),
            vendor_id: LOGITECH_VID,
            product_id: LOGITECH_PID,
            protocol: DeviceProtocol::Vendor {
                name: "HID++".to_string(),
                version: Some("4.5".to_string()),
            },
            device_type: Some(DeviceType::Mouse),
            slot: None,
            path: "/dev/hidraw0".to_string(),
            warning: None,
            configurable: false,
        }])
    }

    fn capture_snapshot(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _backend: &dyn HidBackend,
    ) -> Result<VendorSessionSnapshot, SessionError> {
        let details = InspectionDetails {
            capabilities: vec![DeviceCapability::Dpi {
                min: Some(100),
                max: Some(3200),
                step: Some(50),
                presets: vec![],
            }],
            telemetry: DeviceTelemetry {
                dpi: Some(DpiTelemetry {
                    current: 800,
                    default: Some(800),
                    stages: None,
                }),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        };
        let snapshot = DeviceSnapshot {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            device_id: device.id.clone(),
            vendor_id: device.vendor_id,
            product_id: device.product_id,
            manufacturer: device.manufacturer.clone(),
            model: device.model.clone(),
            captured_at: "2026-12-21T12:00:00.000Z".to_string(),
            structured: StructuredSnapshot {
                dpi: Some(800),
                polling_rate_hz: Some(1000),
                active_profile_slot: Some(0),
                profile_mode: Some(ProfileMode::Onboard),
                buttons: vec![],
                lighting: None,
            },
            vendor_blob: None,
        };
        Ok(VendorSessionSnapshot {
            details,
            snapshot,
            buttons: vec![],
        })
    }

    fn restore_snapshot(
        &self,
        _device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        snapshot: &DeviceSnapshot,
        _backend: &dyn HidBackend,
    ) -> Result<Vec<String>, SessionError> {
        self.restore_calls.lock().unwrap().push(snapshot.clone());
        Ok(vec!["Restored mock Logitech mouse".to_string()])
    }
}

fn mock_logitech_harness() -> (
    StubHidBackend,
    StubNonHidBackend,
    VendorRegistry,
    Arc<Mutex<Vec<DeviceSnapshot>>>,
) {
    let iface = HidInterfaceInfo {
        path: "/dev/hidraw0".to_string(),
        vendor_id: LOGITECH_VID,
        product_id: LOGITECH_PID,
        serial_number: Some("ABC123".to_string()),
        manufacturer: Some("Logitech".to_string()),
        product: Some("PRO X SUPERLIGHT".to_string()),
        usage_page: 0xff00,
        usage: 0x0001,
        interface_number: 2,
    };
    let mut keys = HashMap::new();
    keys.insert("/dev/hidraw0".to_string(), "usb-1".to_string());

    let hid_backend = StubHidBackend {
        interfaces: vec![iface],
        keys,
        opens: HashMap::new(),
    };
    let non_hid_backend = StubNonHidBackend(Ok(vec![]));
    let restore_calls = Arc::new(Mutex::new(Vec::new()));
    let registry = VendorRegistry::new(vec![Box::new(MockLogitechMouseDriver::new(Arc::clone(
        &restore_calls,
    )))]);

    (hid_backend, non_hid_backend, registry, restore_calls)
}

#[test]
fn test_discovery_and_inspection_json_round_trip() {
    let hid_device = HidDevice {
        id: LOGITECH_DEVICE_ID.to_string(),
        manufacturer: "Logitech".to_string(),
        model: "PRO X SUPERLIGHT".to_string(),
        vendor_id: LOGITECH_VID,
        product_id: LOGITECH_PID,
        protocol: DeviceProtocol::Vendor {
            name: "HID++".to_string(),
            version: Some("4.5".to_string()),
        },
        device_type: Some(DeviceType::Mouse),
        slot: Some(1),
        path: "/dev/hidraw0".to_string(),
        warning: Some(ProbeWarning::ProtocolError("minor".to_string())),
        configurable: false,
    };
    let non_hid_device = NonHidDevice {
        id: "045e:028e@usb-2".to_string(),
        manufacturer: "Microsoft".to_string(),
        model: "Xbox 360 Controller".to_string(),
        vendor_id: 0x045e,
        product_id: 0x028e,
        bcd_device: Some("0114".to_string()),
        serial_number: Some("123456".to_string()),
        protocol: DeviceProtocol::XInput,
        device_type: Some(DeviceType::Gamepad),
        path: "/sys/bus/usb/devices/1-2".to_string(),
        status: "Not configurable via HID".to_string(),
    };

    let discovery = DiscoveryResult {
        hid: vec![hid_device.clone()],
        non_hid: vec![non_hid_device],
    };
    let discovery_json = serde_json::to_string(&discovery).unwrap();
    let discovery_decoded: DiscoveryResult = serde_json::from_str(&discovery_json).unwrap();
    assert_eq!(discovery_decoded, discovery);

    let inspection = DeviceInspection {
        device: InspectedDevice::Hid(hid_device),
        capabilities: vec![
            DeviceCapability::Battery,
            DeviceCapability::Firmware,
            DeviceCapability::Dpi {
                min: Some(100),
                max: Some(32000),
                step: Some(50),
                presets: vec![400, 800, 1600],
            },
            DeviceCapability::PollingRate {
                supported_hz: vec![125, 250, 500, 1000],
            },
            DeviceCapability::OnboardProfiles {
                slot_count: Some(5),
            },
            DeviceCapability::ButtonMapping,
        ],
        telemetry: DeviceTelemetry {
            battery: Some(BatteryStatus {
                percentage: Some(85),
                level: Some(BatteryLevel::Good),
                charging_state: BatteryChargeState::Discharging,
            }),
            firmware: Some(FirmwareInfo {
                components: vec![FirmwareComponent {
                    entity_type: FirmwareEntityType::Main,
                    prefix: Some("MPM".to_string()),
                    version: "25.1.18".to_string(),
                }],
            }),
            dpi: Some(DpiTelemetry {
                current: 1600,
                default: Some(800),
                stages: None,
            }),
            polling_rate_hz: Some(1000),
            profile: Some(ProfileSummary {
                active_slot: Some(0),
                name: Some("Default".to_string()),
                mode: Some(ProfileMode::Onboard),
            }),
            lighting: None,
        },
        warnings: vec![ProbeWarning::ProbeTimeout],
    };
    let inspection_json = serde_json::to_string(&inspection).unwrap();
    let inspection_decoded: DeviceInspection = serde_json::from_str(&inspection_json).unwrap();
    assert_eq!(inspection_decoded, inspection);

    let commit_report = CommitReport {
        device_id: LOGITECH_DEVICE_ID.to_string(),
        backup_path: PathBuf::from("/tmp/latest.json"),
        applied_changes: vec![ConfigChange::SetDpi { dpi: 1600 }],
        notes: vec!["Applied DPI".to_string()],
    };
    let commit_decoded: CommitReport =
        serde_json::from_str(&serde_json::to_string(&commit_report).unwrap()).unwrap();
    assert_eq!(commit_decoded, commit_report);

    let rollback = RollbackOutcome::RestoredSnapshot {
        backup_path: Some(PathBuf::from("/tmp/latest.json")),
    };
    let rollback_decoded: RollbackOutcome =
        serde_json::from_str(&serde_json::to_string(&rollback).unwrap()).unwrap();
    assert_eq!(rollback_decoded, rollback);

    let restore_report = RestoreReport {
        device_id: LOGITECH_DEVICE_ID.to_string(),
        restored_from: PathBuf::from("/tmp/baseline.json"),
        safety_backup_path: PathBuf::from("/tmp/latest.json"),
        notes: vec!["Restored".to_string()],
    };
    let restore_decoded: RestoreReport =
        serde_json::from_str(&serde_json::to_string(&restore_report).unwrap()).unwrap();
    assert_eq!(restore_decoded, restore_report);

    let button_list = ButtonListReport {
        device_id: LOGITECH_DEVICE_ID.to_string(),
        buttons: vec![ButtonInfo {
            cid: 0x0053,
            name: Some("back".to_string()),
            task_id: Some(0x003c),
            remappable: true,
            group: 1,
            group_mask: 0x01,
            reporting_flags: 0x10,
            remapped_to: None,
        }],
    };
    let button_list_decoded: ButtonListReport =
        serde_json::from_str(&serde_json::to_string(&button_list).unwrap()).unwrap();
    assert_eq!(button_list_decoded, button_list);

    let backup_list = BackupListReport {
        device_id: LOGITECH_DEVICE_ID.to_string(),
        backups: vec![BackupEntry {
            kind: BackupKind::Latest,
            path: PathBuf::from("/tmp/latest.json"),
            device_id: LOGITECH_DEVICE_ID.to_string(),
            captured_at: "2026-12-21T12:00:00.000Z".to_string(),
            schema_version: SNAPSHOT_SCHEMA_VERSION,
        }],
    };
    let backup_list_decoded: BackupListReport =
        serde_json::from_str(&serde_json::to_string(&backup_list).unwrap()).unwrap();
    assert_eq!(backup_list_decoded, backup_list);

    // Also verify raw discovery structs round-trip cleanly.
    let group = PhysicalDeviceGroup {
        physical_key: "usb-1".to_string(),
        vendor_id: LOGITECH_VID,
        product_id: LOGITECH_PID,
        manufacturer: Some("Logitech".to_string()),
        product: Some("PRO X SUPERLIGHT".to_string()),
        interfaces: vec![HidInterfaceInfo {
            path: "/dev/hidraw0".to_string(),
            vendor_id: LOGITECH_VID,
            product_id: LOGITECH_PID,
            serial_number: None,
            manufacturer: Some("Logitech".to_string()),
            product: Some("PRO X SUPERLIGHT".to_string()),
            usage_page: 0xff00,
            usage: 0x0001,
            interface_number: 2,
        }],
    };
    let group_decoded: PhysicalDeviceGroup =
        serde_json::from_str(&serde_json::to_string(&group).unwrap()).unwrap();
    assert_eq!(group_decoded, group);

    let usb_non_hid = UsbNonHidInfo {
        physical_key: "usb-2".to_string(),
        path: "/sys/bus/usb/devices/1-2".to_string(),
        vendor_id: 0x045e,
        product_id: 0x028e,
        bcd_device: Some("0114".to_string()),
        serial_number: None,
        manufacturer: Some("Microsoft".to_string()),
        product: Some("Xbox 360 Controller".to_string()),
        protocol: DeviceProtocol::XInput,
    };
    let usb_non_hid_decoded: UsbNonHidInfo =
        serde_json::from_str(&serde_json::to_string(&usb_non_hid).unwrap()).unwrap();
    assert_eq!(usb_non_hid_decoded, usb_non_hid);
}

#[test]
fn test_memory_device_config_store_tracks_dirty_writes() {
    let mut devices = BTreeMap::new();
    devices.insert(
        LOGITECH_DEVICE_ID.to_string(),
        DeviceConfigEntry {
            vendor_id: LOGITECH_VID,
            product_id: LOGITECH_PID,
            topology_key: "usb-1".to_string(),
            slot: None,
            detected_category: Some(DeviceType::Mouse),
            category_override: None,
            last_model: Some("PRO X SUPERLIGHT".to_string()),
            last_manufacturer: Some("Logitech".to_string()),
            last_lighting: None,
            last_buttons: None,
            last_seen_at: "2026-12-21T12:00:00.000Z".to_string(),
        },
    );
    let initial = DeviceConfigFile {
        schema_version: DEVICE_CONFIG_SCHEMA_VERSION,
        devices,
    };

    let read_only_store = MemoryDeviceConfigStore::new(Some(initial.clone()));
    assert_eq!(read_only_store.load().unwrap(), Some(initial.clone()));
    assert_eq!(read_only_store.into_updated(), None);

    let writable_store = MemoryDeviceConfigStore::new(None);
    assert_eq!(writable_store.load().unwrap(), None);
    let saved_path = writable_store.save(&initial).unwrap();
    assert!(!saved_path.as_os_str().is_empty());
    assert_eq!(writable_store.load().unwrap(), Some(initial.clone()));
    assert_eq!(writable_store.into_updated(), Some(initial));
}

#[test]
fn test_memory_backup_store_save_load_latest_and_list() {
    let store = MemoryBackupStore::new();
    let device_id = LOGITECH_DEVICE_ID;

    assert!(matches!(
        store.latest(device_id),
        Err(BackupError::NotFound { .. })
    ));
    assert!(store.list(device_id).unwrap().is_empty());

    let snap = sample_snapshot(device_id, "2026-12-21T12:00:00.000Z");
    let path = store.save(&snap).unwrap();
    assert_eq!(store.load(&path).unwrap(), snap);

    let latest = store.latest(device_id).unwrap();
    assert_eq!(latest.path, path);
    assert_eq!(latest.device_id, device_id);
    assert_eq!(latest.kind, BackupKind::Latest);

    let listed = store.list(device_id).unwrap();
    assert_eq!(listed, vec![latest]);
}

#[test]
fn test_capture_snapshot_rejects_invalid_changes_before_returning_snapshot() {
    let (hid_backend, non_hid_backend, registry, _restore_calls) = mock_logitech_harness();

    let err = capture_device_snapshot_with(
        LOGITECH_DEVICE_ID,
        Some(&[ConfigChange::SetDpi { dpi: 9999 }]),
        &hid_backend,
        &non_hid_backend,
        &registry,
    )
    .unwrap_err();

    assert!(matches!(err, SessionError::ValidationFailed { .. }));
}

#[test]
fn test_capture_snapshot_succeeds_for_valid_changes() {
    let (hid_backend, non_hid_backend, registry, _restore_calls) = mock_logitech_harness();

    let captured: CapturedDeviceSnapshot = capture_device_snapshot_with(
        LOGITECH_DEVICE_ID,
        Some(&[ConfigChange::SetDpi { dpi: 1600 }]),
        &hid_backend,
        &non_hid_backend,
        &registry,
    )
    .unwrap();

    assert_eq!(captured.device_id, LOGITECH_DEVICE_ID);
    assert_eq!(captured.snapshot.device_id, LOGITECH_DEVICE_ID);
    assert_eq!(captured.snapshot.vendor_id, LOGITECH_VID);
    assert_eq!(captured.snapshot.product_id, LOGITECH_PID);
    assert_eq!(captured.snapshot.structured.dpi, Some(800));
}

#[test]
fn test_restore_device_snapshot_rejects_vid_pid_mismatch() {
    let (hid_backend, non_hid_backend, registry, restore_calls) = mock_logitech_harness();

    let mut wrong_snapshot = sample_snapshot(LOGITECH_DEVICE_ID, "2026-12-21T12:00:00.000Z");
    wrong_snapshot.vendor_id = 0x2dc8;
    wrong_snapshot.product_id = 0x310a;

    let err = restore_device_snapshot_with(
        LOGITECH_DEVICE_ID,
        &wrong_snapshot,
        &hid_backend,
        &non_hid_backend,
        &registry,
    )
    .unwrap_err();

    assert_eq!(
        err,
        SessionError::BackupDeviceMismatch {
            backup_vid: 0x2dc8,
            backup_pid: 0x310a,
            device_vid: LOGITECH_VID,
            device_pid: LOGITECH_PID,
        }
    );
    assert!(restore_calls.lock().unwrap().is_empty());
}

#[test]
fn test_restore_device_snapshot_succeeds_for_matching_vid_pid() {
    let (hid_backend, non_hid_backend, registry, restore_calls) = mock_logitech_harness();
    let snapshot = sample_snapshot(LOGITECH_DEVICE_ID, "2026-12-21T12:00:00.000Z");

    let result: RestoreSnapshotResult = restore_device_snapshot_with(
        LOGITECH_DEVICE_ID,
        &snapshot,
        &hid_backend,
        &non_hid_backend,
        &registry,
    )
    .unwrap();

    assert_eq!(result.device_id, LOGITECH_DEVICE_ID);
    assert_eq!(
        result.notes,
        vec!["Restored mock Logitech mouse".to_string()]
    );
    assert_eq!(restore_calls.lock().unwrap().as_slice(), &[snapshot]);
}
