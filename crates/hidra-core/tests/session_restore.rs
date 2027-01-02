mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use common::{
    FakeWriteDriver, RecordingBackupStore, SESSION_DEVICE_ID as DEVICE_ID,
    SESSION_PRODUCT_ID as PRODUCT_ID, SESSION_VENDOR_ID as VENDOR_ID, StubNonHidBackend,
    TempTestDir, sample_snapshot, single_vendor_hid_backend,
};
use hidra_core::backend::HidBackend;
use hidra_core::backup::{
    BackupError, BackupKind, BackupStore, DeviceSnapshot, FsBackupStore, RestoreSource,
    VendorBlobSnapshot,
};
use hidra_core::capabilities::InspectError;
use hidra_core::model::{DeviceProtocol, DeviceType, HidDevice, PhysicalDeviceGroup};
use hidra_core::session::{
    SessionError, list_device_backups_with, list_device_buttons_with, restore_device_config_with,
};
use hidra_core::vendor::{VendorDriver, VendorRegistry};

const BASELINE_FILENAME: &str = "baseline.json";
const LATEST_FILENAME: &str = "latest.json";

#[test]
fn device_snapshot_round_trips_structured_and_vendor_blob_json() {
    let mut with_blob = sample_snapshot("046d:c547@3-2.3:1", "2026-12-19T13:40:12.481Z");
    with_blob.vendor_blob = Some(VendorBlobSnapshot {
        format: "8bitdo-ultimate-2.4g-v1".to_string(),
        crc16_modbus: Some(0x4B37),
        data_hex: "deadbeef".to_string(),
    });

    let json_str = serde_json::to_string_pretty(&with_blob).unwrap();
    let decoded: DeviceSnapshot = serde_json::from_str(&json_str).unwrap();
    assert_eq!(decoded, with_blob);

    let without_blob = sample_snapshot("046d:c547@3-2.3:1", "2026-12-19T13:40:12.481Z");
    let value = serde_json::to_value(&without_blob).unwrap();
    assert!(value["vendor_blob"].is_null());
    let decoded_without: DeviceSnapshot = serde_json::from_value(value).unwrap();
    assert_eq!(decoded_without, without_blob);
}

#[test]
fn fs_backup_store_keeps_only_baseline_and_latest_compact_json_and_skips_identical_writes() {
    let dir = TempTestDir::new("bounded_slots");
    let store = FsBackupStore::new(dir.path().to_path_buf());
    let device_id = "046d:c547@3-2.3:1";

    assert_eq!(store.list(device_id), Ok(vec![]));
    assert_eq!(
        store.latest(device_id),
        Err(BackupError::NotFound {
            device_id: device_id.to_string()
        })
    );
    assert_eq!(
        store.baseline(device_id),
        Err(BackupError::NotFound {
            device_id: device_id.to_string()
        })
    );

    let mut first = sample_snapshot(device_id, "2026-12-19T13:00:00.000Z");
    first.structured.dpi = Some(800);
    let first_path = store.save(&first).unwrap();

    let device_dir = dir.path().join("046d_c547_3-2.3_1");
    let baseline_path = device_dir.join(BASELINE_FILENAME);
    let latest_path = device_dir.join(LATEST_FILENAME);
    assert_eq!(first_path, latest_path);
    assert!(baseline_path.is_file());
    assert!(latest_path.is_file());

    // Saving identical state (even with a newer timestamp) skips rewriting latest.json
    let mut duplicate = sample_snapshot(device_id, "2026-12-19T13:01:00.000Z");
    duplicate.structured.dpi = Some(800);
    assert_eq!(store.save(&duplicate).unwrap(), latest_path);
    assert_eq!(
        store.load(&latest_path).unwrap().captured_at,
        "2026-12-19T13:00:00.000Z"
    );

    // Saving 9 more distinct states keeps strictly 2 files: immutable baseline + updated latest
    for step in 1u16..=9 {
        let mut snap = sample_snapshot(device_id, "");
        snap.structured.dpi = Some(800 + step * 100);
        assert_eq!(store.save(&snap).unwrap(), latest_path);
    }

    let mut entries: Vec<_> = std::fs::read_dir(&device_dir)
        .unwrap()
        .map(|r| r.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    entries.sort();
    assert_eq!(entries, vec!["baseline.json", "latest.json"]);

    // Stored JSON is compact (no pretty newlines)
    let raw_latest = std::fs::read_to_string(&latest_path).unwrap();
    assert!(!raw_latest.contains('\n'));

    let listed = store.list(device_id).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].kind, BackupKind::Latest);
    assert_eq!(listed[0].path, latest_path);
    assert_eq!(listed[1].kind, BackupKind::Baseline);
    assert_eq!(listed[1].path, baseline_path);

    assert_eq!(store.latest(device_id).unwrap(), listed[0]);
    assert_eq!(store.baseline(device_id).unwrap(), listed[1]);
    assert_eq!(
        store.load(&baseline_path).unwrap().structured.dpi,
        Some(800)
    );
    assert_eq!(store.load(&latest_path).unwrap().structured.dpi, Some(1700));
}

#[test]
fn fs_backup_store_normalizes_dot_device_ids_and_skips_slot_directories() {
    let dir = TempTestDir::new("dot_and_dir");
    let store = FsBackupStore::new(dir.path().to_path_buf());

    let snap = sample_snapshot("..", "2026-12-19T13:40:12.481Z");
    let saved_path = store.save(&snap).unwrap();
    let expected_dir = dir.path().join("device");
    assert_eq!(saved_path.parent(), Some(expected_dir.as_path()));
    assert!(saved_path.starts_with(dir.path()));

    let baseline_path = expected_dir.join(BASELINE_FILENAME);
    std::fs::remove_file(&baseline_path).unwrap();
    std::fs::create_dir_all(&baseline_path).unwrap();

    let listed = store.list("..").unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].kind, BackupKind::Latest);
    assert_eq!(listed[0].path, saved_path);
}

#[test]
fn fs_backup_store_rejects_corrupted_json_and_wrong_schema_version() {
    let dir = TempTestDir::new("invalid");
    let store = FsBackupStore::new(dir.path().to_path_buf());
    let device_id = "046d:c547@3-2.3:1";

    let valid = sample_snapshot(device_id, "2026-12-19T13:40:12.481Z");
    let latest_path = store.save(&valid).unwrap();
    let device_dir = latest_path.parent().unwrap();
    let baseline_path = device_dir.join(BASELINE_FILENAME);

    std::fs::write(&baseline_path, "{not json").unwrap();
    assert!(matches!(
        store.load(&baseline_path),
        Err(BackupError::InvalidFormat { .. })
    ));
    let listed = store.list(device_id).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].kind, BackupKind::Latest);
    assert_eq!(listed[0].path, latest_path);

    let mut bad_schema = sample_snapshot(device_id, "2026-12-19T13:40:14.000Z");
    bad_schema.schema_version = 2;
    std::fs::write(&latest_path, serde_json::to_vec(&bad_schema).unwrap()).unwrap();
    assert!(matches!(
        store.load(&latest_path),
        Err(BackupError::InvalidFormat { .. })
    ));
    assert!(store.list(device_id).unwrap().is_empty());
}

#[test]
fn fs_backup_store_falls_back_to_baseline_when_latest_is_missing() {
    let dir = TempTestDir::new("baseline_fallback");
    let store = FsBackupStore::new(dir.path().to_path_buf());
    let device_id = "046d:c547@3-2.3:1";

    let snap = sample_snapshot(device_id, "2026-12-19T13:00:00.000Z");
    let latest_path = store.save(&snap).unwrap();
    let baseline_path = latest_path.parent().unwrap().join(BASELINE_FILENAME);
    std::fs::remove_file(&latest_path).unwrap();

    let fallback = store.latest(device_id).unwrap();
    assert_eq!(fallback.kind, BackupKind::Baseline);
    assert_eq!(fallback.path, baseline_path);
}

#[test]
fn list_device_backups_falls_back_offline_and_propagates_ambiguous_target() {
    struct MultiSlotDriver;
    impl VendorDriver for MultiSlotDriver {
        fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
            group.vendor_id == VENDOR_ID && group.product_id == PRODUCT_ID
        }

        fn probe(
            &self,
            _group: &PhysicalDeviceGroup,
            _backend: &dyn HidBackend,
        ) -> Option<Vec<HidDevice>> {
            Some(vec![
                HidDevice {
                    id: String::new(),
                    manufacturer: "Acme".to_string(),
                    model: "Mouse 1".to_string(),
                    vendor_id: VENDOR_ID,
                    product_id: PRODUCT_ID,
                    protocol: DeviceProtocol::Vendor {
                        name: "Fake".to_string(),
                        version: None,
                    },
                    device_type: Some(DeviceType::Mouse),
                    slot: Some(1),
                    path: "/dev/hidraw0".to_string(),
                    warning: None,
                    configurable: false,
                },
                HidDevice {
                    id: String::new(),
                    manufacturer: "Acme".to_string(),
                    model: "Mouse 2".to_string(),
                    vendor_id: VENDOR_ID,
                    product_id: PRODUCT_ID,
                    protocol: DeviceProtocol::Vendor {
                        name: "Fake".to_string(),
                        version: None,
                    },
                    device_type: Some(DeviceType::Mouse),
                    slot: Some(2),
                    path: "/dev/hidraw0".to_string(),
                    warning: None,
                    configurable: false,
                },
            ])
        }
    }

    let hid = single_vendor_hid_backend();
    let non_hid = StubNonHidBackend(Ok(vec![]));
    let registry = VendorRegistry::new(vec![Box::new(MultiSlotDriver)]);
    let events = Arc::new(Mutex::new(Vec::new()));
    let store = RecordingBackupStore::new(events);

    let slot1_id = "1234:5678@usb-1:1";
    let offline_id = "046d:c547@offline:1";
    store.seed(
        PathBuf::from("/backups/slot1.json"),
        sample_snapshot(slot1_id, "2026-12-19T13:00:00.000Z"),
    );
    store.seed(
        PathBuf::from("/backups/offline.json"),
        sample_snapshot(offline_id, "2026-12-19T13:05:00.000Z"),
    );

    // Plugged-in device resolved by path:slot uses canonical ID
    let by_slot =
        list_device_backups_with("/dev/hidraw0:1", &hid, &non_hid, &registry, &store).unwrap();
    assert_eq!(by_slot.device_id, slot1_id);
    assert_eq!(by_slot.backups.len(), 1);
    assert_eq!(
        by_slot.backups[0].path,
        PathBuf::from("/backups/slot1.json")
    );

    // Unplugged device falls back to raw target ID
    let offline = list_device_backups_with(offline_id, &hid, &non_hid, &registry, &store).unwrap();
    assert_eq!(offline.device_id, offline_id);
    assert_eq!(offline.backups.len(), 1);
    assert_eq!(
        offline.backups[0].path,
        PathBuf::from("/backups/offline.json")
    );

    // Literal "." and ".." are rejected instead of falling back to backup root/parent
    for dot_target in [".", ".."] {
        assert_eq!(
            list_device_backups_with(dot_target, &hid, &non_hid, &registry, &store).unwrap_err(),
            SessionError::Inspect(InspectError::NotFound {
                target: dot_target.to_string(),
            })
        );
    }

    // Shared receiver path propagates AmbiguousTarget
    let err =
        list_device_backups_with("/dev/hidraw0", &hid, &non_hid, &registry, &store).unwrap_err();
    assert_eq!(
        err,
        SessionError::Inspect(InspectError::AmbiguousTarget {
            target: "/dev/hidraw0".to_string(),
            candidates: vec![
                "1234:5678@usb-1:1".to_string(),
                "1234:5678@usb-1:2".to_string()
            ],
        })
    );
}

#[test]
fn restore_device_config_saves_safety_backup_and_rejects_vid_pid_mismatch() {
    let hid = single_vendor_hid_backend();
    let non_hid = StubNonHidBackend(Ok(vec![]));
    let events = Arc::new(Mutex::new(Vec::new()));
    let driver = FakeWriteDriver::new(events.clone());
    let restored = driver.restored_snapshots.clone();
    let registry = VendorRegistry::new(vec![Box::new(driver)]);
    let store = RecordingBackupStore::new(events.clone());

    let buttons = list_device_buttons_with(DEVICE_ID, &hid, &non_hid, &registry).unwrap();
    assert_eq!(buttons.device_id, DEVICE_ID);
    assert_eq!(buttons.buttons.len(), 5);
    events.lock().unwrap().clear();

    let mut old_snap = sample_snapshot(DEVICE_ID, "2026-12-19T12:00:00.000Z");
    old_snap.vendor_id = VENDOR_ID;
    old_snap.product_id = PRODUCT_ID;
    let old_path = PathBuf::from("/backups/old.json");
    store.seed(old_path.clone(), old_snap.clone());

    let mut latest_snap = old_snap.clone();
    latest_snap.captured_at = "2026-12-19T13:00:00.000Z".to_string();
    latest_snap.structured.dpi = Some(3200);
    let latest_path = PathBuf::from("/backups/latest.json");
    store.seed(latest_path.clone(), latest_snap.clone());

    // Restore latest saves safety backup strictly before restore_snapshot
    let latest_report = restore_device_config_with(
        DEVICE_ID,
        RestoreSource::Latest,
        &hid,
        &non_hid,
        &registry,
        &store,
    )
    .unwrap();
    assert_eq!(latest_report.device_id, DEVICE_ID);
    assert_eq!(latest_report.restored_from, latest_path);
    assert_eq!(
        latest_report.safety_backup_path,
        PathBuf::from("/backups/snap-3.json")
    );
    assert_eq!(
        *events.lock().unwrap(),
        vec!["capture", "backup.save", "restore_snapshot"]
    );
    assert_eq!(*restored.lock().unwrap(), vec![latest_snap]);

    // Restore baseline selects the Baseline entry
    events.lock().unwrap().clear();
    let baseline_report = restore_device_config_with(
        DEVICE_ID,
        RestoreSource::Baseline,
        &hid,
        &non_hid,
        &registry,
        &store,
    )
    .unwrap();
    assert_eq!(baseline_report.restored_from, old_path);
    assert_eq!(
        baseline_report.safety_backup_path,
        PathBuf::from("/backups/snap-4.json")
    );
    assert_eq!(
        *events.lock().unwrap(),
        vec!["capture", "backup.save", "restore_snapshot"]
    );

    // Restore explicit older path
    events.lock().unwrap().clear();
    let explicit_report = restore_device_config_with(
        DEVICE_ID,
        RestoreSource::Path(&old_path),
        &hid,
        &non_hid,
        &registry,
        &store,
    )
    .unwrap();
    assert_eq!(explicit_report.restored_from, old_path);
    assert_eq!(
        explicit_report.safety_backup_path,
        PathBuf::from("/backups/snap-5.json")
    );
    assert_eq!(
        *events.lock().unwrap(),
        vec!["capture", "backup.save", "restore_snapshot"]
    );

    // Mismatched VID/PID aborts with zero writes
    events.lock().unwrap().clear();
    restored.lock().unwrap().clear();
    let wrong_path = PathBuf::from("/backups/wrong.json");
    let wrong_snap = sample_snapshot("046d:c547@other", "2026-12-19T13:30:00.000Z");
    store.seed(wrong_path.clone(), wrong_snap);
    assert_eq!(
        restore_device_config_with(
            DEVICE_ID,
            RestoreSource::Path(&wrong_path),
            &hid,
            &non_hid,
            &registry,
            &store
        )
        .unwrap_err(),
        SessionError::BackupDeviceMismatch {
            backup_vid: 0x046d,
            backup_pid: 0xc547,
            device_vid: VENDOR_ID,
            device_pid: PRODUCT_ID,
        }
    );
    assert!(events.lock().unwrap().is_empty());
    assert!(restored.lock().unwrap().is_empty());
}

#[test]
fn restore_device_config_aborts_on_safety_backup_failure() {
    let hid = single_vendor_hid_backend();
    let non_hid = StubNonHidBackend(Ok(vec![]));
    let events = Arc::new(Mutex::new(Vec::new()));
    let driver = FakeWriteDriver::new(events.clone());
    let restored = driver.restored_snapshots.clone();
    let registry = VendorRegistry::new(vec![Box::new(driver)]);
    let store = RecordingBackupStore::with_save_error(
        events.clone(),
        BackupError::Io {
            path: PathBuf::from("/backups"),
            message: "disk full".to_string(),
        },
    );

    let mut snap = sample_snapshot(DEVICE_ID, "2026-12-19T13:00:00.000Z");
    snap.vendor_id = VENDOR_ID;
    snap.product_id = PRODUCT_ID;
    store.seed(PathBuf::from("/backups/valid.json"), snap);

    assert!(matches!(
        restore_device_config_with(
            DEVICE_ID,
            RestoreSource::Latest,
            &hid,
            &non_hid,
            &registry,
            &store
        ),
        Err(SessionError::Backup(BackupError::Io { .. }))
    ));
    assert_eq!(*events.lock().unwrap(), vec!["capture", "backup.save"]);
    assert!(restored.lock().unwrap().is_empty());
}

#[test]
fn restore_device_config_with_fs_store_swaps_latest_and_preserves_baseline() {
    let dir = TempTestDir::new("restore_swap");
    let store = FsBackupStore::new(dir.path().to_path_buf());
    let hid = single_vendor_hid_backend();
    let non_hid = StubNonHidBackend(Ok(vec![]));
    let events = Arc::new(Mutex::new(Vec::new()));
    let driver = FakeWriteDriver::new(events);
    let restored = driver.restored_snapshots.clone();
    let registry = VendorRegistry::new(vec![Box::new(driver)]);

    let mut base_snap = sample_snapshot(DEVICE_ID, "2026-12-19T12:00:00.000Z");
    base_snap.vendor_id = VENDOR_ID;
    base_snap.product_id = PRODUCT_ID;
    base_snap.structured.dpi = Some(400);
    store.save(&base_snap).unwrap();

    let mut latest_snap = base_snap.clone();
    latest_snap.captured_at = "2026-12-19T13:00:00.000Z".to_string();
    latest_snap.structured.dpi = Some(3200);
    store.save(&latest_snap).unwrap();

    // FakeWriteDriver captures dpi=800; restoring Latest saves 800 to latest.json and keeps baseline=400
    let report = restore_device_config_with(
        DEVICE_ID,
        RestoreSource::Latest,
        &hid,
        &non_hid,
        &registry,
        &store,
    )
    .unwrap();
    assert_eq!(restored.lock().unwrap()[0].structured.dpi, Some(3200));
    assert_eq!(
        store
            .load(&report.safety_backup_path)
            .unwrap()
            .structured
            .dpi,
        Some(800)
    );
    assert_eq!(
        store
            .load(&store.baseline(DEVICE_ID).unwrap().path)
            .unwrap()
            .structured
            .dpi,
        Some(400)
    );

    // Restoring Baseline replays dpi=400
    restore_device_config_with(
        DEVICE_ID,
        RestoreSource::Baseline,
        &hid,
        &non_hid,
        &registry,
        &store,
    )
    .unwrap();
    assert_eq!(restored.lock().unwrap()[1].structured.dpi, Some(400));
}
