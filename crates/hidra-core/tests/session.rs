mod common;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rstest::{fixture, rstest};

use common::{StubHidBackend, StubNonHidBackend, TempTestDir, sample_snapshot};
use hidra_core::backend::{HidBackend, TransportError};
use hidra_core::backup::{
    BackupEntry, BackupError, BackupKind, BackupStore, ButtonMappingState, DeviceSnapshot,
    FsBackupStore, RestoreSource, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot, VendorBlobSnapshot,
};
use hidra_core::capabilities::{
    DeviceCapability, DeviceTelemetry, DpiStageConfig, InspectError, InspectionDetails, ProfileMode,
};
use hidra_core::model::{
    DeviceProtocol, DeviceType, HidDevice, HidInterfaceInfo, PhysicalDeviceGroup, ProbeWarning,
    UsbNonHidInfo,
};
use hidra_core::session::{
    ButtonInfo, ConfigChange, ConfigSession, OnboardSaveReport, RollbackOutcome, SessionError,
    list_device_backups_with, list_device_buttons_with, resolve_button_spec,
    restore_device_config_with, run_device_changes_with, save_device_onboard_profile_with,
};
use hidra_core::vendor::{VendorDriver, VendorOnboardSave, VendorRegistry, VendorSessionSnapshot};

const BASELINE_FILENAME: &str = "baseline.json";
const LATEST_FILENAME: &str = "latest.json";

#[fixture]
fn sample_buttons() -> Vec<ButtonInfo> {
    vec![
        ButtonInfo {
            cid: 0x0050,
            name: Some("left-click".to_string()),
            task_id: None,
            remappable: true,
            group: 1,
            group_mask: 1,
            reporting_flags: 0,
            remapped_to: None,
        },
        ButtonInfo {
            cid: 0x0053,
            name: Some("back".to_string()),
            task_id: None,
            remappable: true,
            group: 1,
            group_mask: 1,
            reporting_flags: 0,
            remapped_to: None,
        },
        ButtonInfo {
            cid: 0x0099,
            name: None,
            task_id: None,
            remappable: false,
            group: 0,
            group_mask: 0,
            reporting_flags: 0,
            remapped_to: None,
        },
    ]
}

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

#[rstest]
#[case::lowercase_hex("0x0053", Ok(0x0053))]
#[case::uppercase_hex_short("0X53", Ok(0x0053))]
#[case::decimal("83", Ok(0x0053))]
#[case::exact_slug("back", Ok(0x0053))]
#[case::uppercase_underscore_slug("LEFT_CLICK", Ok(0x0050))]
#[case::padded_space_slug(" left click ", Ok(0x0050))]
#[case::unnamed_button_hex("0x0099", Ok(0x0099))]
#[case::unknown_hex("0x9999", Err(SessionError::ButtonNotFound { spec: "0x9999".to_string() }))]
#[case::unknown_decimal("9999", Err(SessionError::ButtonNotFound { spec: "9999".to_string() }))]
#[case::unknown_slug("missing", Err(SessionError::ButtonNotFound { spec: "missing".to_string() }))]
#[case::empty_spec("", Err(SessionError::ButtonNotFound { spec: String::new() }))]
fn resolve_button_spec_accepts_hex_decimal_normalized_slug_and_rejects_missing(
    sample_buttons: Vec<ButtonInfo>,
    #[case] spec: &str,
    #[case] expected: Result<u16, SessionError>,
) {
    assert_eq!(resolve_button_spec(spec, &sample_buttons), expected);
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

mod session_orchestration {
    use super::*;

    const VENDOR_ID: u16 = 0x1234;
    const PRODUCT_ID: u16 = 0x5678;
    const DEVICE_ID: &str = "1234:5678@usb-1";

    #[derive(Clone)]
    struct RecordingBackupStore {
        events: Arc<Mutex<Vec<String>>>,
        saved: Arc<Mutex<Vec<(PathBuf, DeviceSnapshot)>>>,
        save_error: Option<BackupError>,
    }

    impl RecordingBackupStore {
        fn new(events: Arc<Mutex<Vec<String>>>) -> Self {
            Self {
                events,
                saved: Arc::new(Mutex::new(Vec::new())),
                save_error: None,
            }
        }

        fn with_save_error(events: Arc<Mutex<Vec<String>>>, err: BackupError) -> Self {
            Self {
                events,
                saved: Arc::new(Mutex::new(Vec::new())),
                save_error: Some(err),
            }
        }

        fn seed(&self, path: PathBuf, snapshot: DeviceSnapshot) {
            self.saved.lock().unwrap().push((path, snapshot));
        }
    }

    impl BackupStore for RecordingBackupStore {
        fn save(&self, snapshot: &DeviceSnapshot) -> Result<PathBuf, BackupError> {
            self.events.lock().unwrap().push("backup.save".to_string());
            if let Some(err) = &self.save_error {
                return Err(err.clone());
            }
            let mut saved = self.saved.lock().unwrap();
            let path = PathBuf::from(format!("/backups/snap-{}.json", saved.len() + 1));
            saved.push((path.clone(), snapshot.clone()));
            Ok(path)
        }

        fn load(&self, path: &Path) -> Result<DeviceSnapshot, BackupError> {
            self.saved
                .lock()
                .unwrap()
                .iter()
                .find(|(p, _)| p == path)
                .map(|(_, s)| s.clone())
                .ok_or_else(|| BackupError::Io {
                    path: path.to_path_buf(),
                    message: "not found".to_string(),
                })
        }

        fn latest(&self, device_id: &str) -> Result<BackupEntry, BackupError> {
            self.list(device_id)?
                .into_iter()
                .next()
                .ok_or_else(|| BackupError::NotFound {
                    device_id: device_id.to_string(),
                })
        }

        fn list(&self, device_id: &str) -> Result<Vec<BackupEntry>, BackupError> {
            let saved = self.saved.lock().unwrap();
            let matching: Vec<_> = saved
                .iter()
                .rev()
                .filter(|(_, s)| s.device_id == device_id)
                .collect();
            let count = matching.len();
            Ok(matching
                .into_iter()
                .enumerate()
                .map(|(idx, (p, s))| BackupEntry {
                    kind: if idx == 0 {
                        BackupKind::Latest
                    } else if idx + 1 == count {
                        BackupKind::Baseline
                    } else {
                        BackupKind::Custom
                    },
                    path: p.clone(),
                    device_id: s.device_id.clone(),
                    captured_at: s.captured_at.clone(),
                    schema_version: s.schema_version,
                })
                .collect())
        }
    }

    struct FakeWriteDriver {
        events: Arc<Mutex<Vec<String>>>,
        capabilities: Vec<DeviceCapability>,
        buttons: Vec<ButtonInfo>,
        profile_mode: Option<ProfileMode>,
        apply_error: Option<SessionError>,
        restore_error: Arc<Mutex<Option<SessionError>>>,
        restored_snapshots: Arc<Mutex<Vec<DeviceSnapshot>>>,
        applied_batches: Arc<Mutex<Vec<Vec<ConfigChange>>>>,
        onboard_save_notes: Vec<String>,
        onboard_save_error: Option<SessionError>,
        supports_onboard_save: bool,
    }

    impl FakeWriteDriver {
        fn new(events: Arc<Mutex<Vec<String>>>) -> Self {
            Self {
                events,
                capabilities: vec![
                    DeviceCapability::Dpi {
                        min: Some(100),
                        max: Some(32000),
                        step: Some(50),
                        presets: vec![],
                    },
                    DeviceCapability::PollingRate {
                        supported_hz: vec![125, 250, 500, 1000],
                    },
                    DeviceCapability::OnboardProfiles {
                        slot_count: Some(5),
                    },
                    DeviceCapability::ButtonMapping,
                ],
                buttons: vec![
                    ButtonInfo {
                        cid: 0x0050,
                        name: Some("left-click".to_string()),
                        task_id: None,
                        remappable: false,
                        group: 1,
                        group_mask: 0x01,
                        reporting_flags: 0,
                        remapped_to: None,
                    },
                    ButtonInfo {
                        cid: 0x0053,
                        name: Some("back".to_string()),
                        task_id: None,
                        remappable: true,
                        group: 2,
                        group_mask: 0x03, // groups 1 and 2
                        reporting_flags: 0x10,
                        remapped_to: None,
                    },
                    ButtonInfo {
                        cid: 0x0056,
                        name: Some("forward".to_string()),
                        task_id: None,
                        remappable: true,
                        group: 2,
                        group_mask: 0x02, // group 2 only
                        reporting_flags: 0x20,
                        remapped_to: None,
                    },
                    ButtonInfo {
                        cid: 0x0099,
                        name: Some("dpi-switch".to_string()),
                        task_id: None,
                        remappable: true,
                        group: 3,
                        group_mask: 0x04,
                        reporting_flags: 0,
                        remapped_to: None,
                    },
                    ButtonInfo {
                        cid: 0x00aa,
                        name: Some("ungrouped".to_string()),
                        task_id: None,
                        remappable: true,
                        group: 0,
                        group_mask: 0,
                        reporting_flags: 0,
                        remapped_to: None,
                    },
                ],
                profile_mode: Some(ProfileMode::Host),
                apply_error: None,
                restore_error: Arc::new(Mutex::new(None)),
                restored_snapshots: Arc::new(Mutex::new(Vec::new())),
                applied_batches: Arc::new(Mutex::new(Vec::new())),
                onboard_save_notes: vec![],
                onboard_save_error: None,
                supports_onboard_save: true,
            }
        }
    }

    impl VendorDriver for FakeWriteDriver {
        fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
            group.vendor_id == VENDOR_ID && group.product_id == PRODUCT_ID
        }

        fn probe(
            &self,
            _group: &PhysicalDeviceGroup,
            _backend: &dyn HidBackend,
        ) -> Option<Vec<HidDevice>> {
            Some(vec![HidDevice {
                id: String::new(),
                manufacturer: "Acme".to_string(),
                model: "Pro Mouse".to_string(),
                vendor_id: VENDOR_ID,
                product_id: PRODUCT_ID,
                protocol: DeviceProtocol::Vendor {
                    name: "FakeProto".to_string(),
                    version: Some("1.0".to_string()),
                },
                device_type: Some(DeviceType::Mouse),
                slot: None,
                path: "/dev/hidraw0".to_string(),
                warning: None,
                configurable: false,
            }])
        }

        fn list_buttons(
            &self,
            _device: &HidDevice,
            _group: &PhysicalDeviceGroup,
            _backend: &dyn HidBackend,
        ) -> Result<Vec<ButtonInfo>, SessionError> {
            self.events.lock().unwrap().push("list_buttons".to_string());
            Ok(self.buttons.clone())
        }

        fn capture_snapshot(
            &self,
            device: &HidDevice,
            _group: &PhysicalDeviceGroup,
            _backend: &dyn HidBackend,
        ) -> Result<VendorSessionSnapshot, SessionError> {
            self.events.lock().unwrap().push("capture".to_string());
            Ok(VendorSessionSnapshot {
                details: InspectionDetails {
                    capabilities: self.capabilities.clone(),
                    telemetry: DeviceTelemetry::default(),
                    warnings: vec![],
                },
                snapshot: DeviceSnapshot {
                    schema_version: SNAPSHOT_SCHEMA_VERSION,
                    device_id: device.id.clone(),
                    vendor_id: device.vendor_id,
                    product_id: device.product_id,
                    manufacturer: device.manufacturer.clone(),
                    model: device.model.clone(),
                    captured_at: "2026-12-19T14:00:00.000Z".to_string(),
                    structured: StructuredSnapshot {
                        dpi: Some(800),
                        polling_rate_hz: Some(1000),
                        active_profile_slot: Some(1),
                        profile_mode: self.profile_mode,
                        buttons: vec![ButtonMappingState {
                            cid: 0x0056,
                            reporting_flags: 0x20,
                            remapped_to: None,
                        }],
                        lighting: None,
                    },
                    vendor_blob: None,
                },
                buttons: self.buttons.clone(),
            })
        }

        fn apply_changes(
            &self,
            _device: &HidDevice,
            _group: &PhysicalDeviceGroup,
            changes: &[ConfigChange],
            _backend: &dyn HidBackend,
        ) -> Result<Vec<String>, SessionError> {
            self.events
                .lock()
                .unwrap()
                .push("apply_changes".to_string());
            self.applied_batches.lock().unwrap().push(changes.to_vec());
            if let Some(err) = &self.apply_error {
                return Err(err.clone());
            }
            Ok(vec![])
        }

        fn restore_snapshot(
            &self,
            _device: &HidDevice,
            _group: &PhysicalDeviceGroup,
            snapshot: &DeviceSnapshot,
            _backend: &dyn HidBackend,
        ) -> Result<Vec<String>, SessionError> {
            self.events
                .lock()
                .unwrap()
                .push("restore_snapshot".to_string());
            self.restored_snapshots
                .lock()
                .unwrap()
                .push(snapshot.clone());
            if let Some(err) = self.restore_error.lock().unwrap().as_ref() {
                return Err(err.clone());
            }
            Ok(vec![])
        }

        fn save_onboard_profile(
            &self,
            device: &HidDevice,
            _group: &PhysicalDeviceGroup,
            _slot: Option<u8>,
            _dpi_stages: Option<&DpiStageConfig>,
            _backend: &dyn HidBackend,
        ) -> Result<VendorOnboardSave, SessionError> {
            if !self.supports_onboard_save {
                return Err(SessionError::UnsupportedDevice {
                    id: device.id.clone(),
                });
            }
            self.events
                .lock()
                .unwrap()
                .push("save_onboard_profile".to_string());
            if let Some(err) = &self.onboard_save_error {
                return Err(err.clone());
            }
            Ok(VendorOnboardSave {
                slot: 1,
                notes: self.onboard_save_notes.clone(),
            })
        }
    }

    fn single_vendor_hid_backend() -> StubHidBackend {
        StubHidBackend {
            interfaces: vec![HidInterfaceInfo {
                path: "/dev/hidraw0".to_string(),
                vendor_id: VENDOR_ID,
                product_id: PRODUCT_ID,
                serial_number: None,
                manufacturer: Some("Acme".to_string()),
                product: Some("Pro Mouse".to_string()),
                usage_page: 0xff00,
                usage: 0x0001,
                interface_number: 0,
            }],
            keys: HashMap::from([("/dev/hidraw0".to_string(), "usb-1".to_string())]),
            opens: HashMap::new(),
        }
    }

    fn empty_hid_backend() -> StubHidBackend {
        StubHidBackend {
            interfaces: vec![],
            keys: HashMap::new(),
            opens: HashMap::new(),
        }
    }

    #[test]
    fn validates_all_config_change_variants_and_deduplicates_pending() {
        let hid = single_vendor_hid_backend();
        let non_hid = StubNonHidBackend(Ok(vec![]));
        let events = Arc::new(Mutex::new(Vec::new()));

        // Range-mode DPI, polling rate, profile slot/mode, buttons, and deduplication
        let driver = FakeWriteDriver::new(events.clone());
        let registry = VendorRegistry::new(vec![Box::new(driver)]);
        let store = RecordingBackupStore::new(events.clone());
        let mut session =
            ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &registry, &store).unwrap();

        assert_eq!(session.device().id, DEVICE_ID);
        assert_eq!(session.buttons().len(), 5);
        assert_eq!(session.initial_snapshot().device_id, DEVICE_ID);
        assert!(session.pending_changes().is_empty());

        for bad_dpi in [0, 50, 32050, 125] {
            assert!(matches!(
                session.apply(ConfigChange::SetDpi { dpi: bad_dpi }),
                Err(SessionError::ValidationFailed { .. })
            ));
        }
        for good_dpi in [100, 150, 32000] {
            assert!(
                session
                    .apply(ConfigChange::SetDpi { dpi: good_dpi })
                    .is_ok()
            );
        }

        assert!(matches!(
            session.apply(ConfigChange::SetPollingRate { hz: 2000 }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(
            session
                .apply(ConfigChange::SetPollingRate { hz: 500 })
                .is_ok()
        );

        assert!(matches!(
            session.apply(ConfigChange::SwitchProfileSlot { slot: 0 }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(matches!(
            session.apply(ConfigChange::SwitchProfileSlot { slot: 6 }),
            Err(SessionError::ValidationFailed { .. })
        ));
        for slot in 1..=5 {
            assert!(
                session
                    .apply(ConfigChange::SwitchProfileSlot { slot })
                    .is_ok()
            );
        }

        assert!(matches!(
            session.apply(ConfigChange::SetProfileMode {
                mode: ProfileMode::Unknown(9)
            }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(
            session
                .apply(ConfigChange::SetProfileMode {
                    mode: ProfileMode::Onboard
                })
                .is_ok()
        );
        assert!(
            session
                .apply(ConfigChange::SetProfileMode {
                    mode: ProfileMode::Host
                })
                .is_ok()
        );

        // RemapButton validation
        assert!(matches!(
            session.apply(ConfigChange::RemapButton {
                source_cid: 0x0053,
                target_cid: 0
            }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(matches!(
            session.apply(ConfigChange::RemapButton {
                source_cid: 0xbeef,
                target_cid: 0x0053
            }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(matches!(
            session.apply(ConfigChange::RemapButton {
                source_cid: 0x0050, // non-remappable
                target_cid: 0x0053
            }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(matches!(
            session.apply(ConfigChange::RemapButton {
                source_cid: 0x0053,
                target_cid: 0xbeef
            }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(matches!(
            session.apply(ConfigChange::RemapButton {
                source_cid: 0x0056, // group_mask 0x02 (group 2 only)
                target_cid: 0x0099  // group 3
            }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(
            session
                .apply(ConfigChange::RemapButton {
                    source_cid: 0x0056, // group_mask 0x02
                    target_cid: 0x00aa  // group 0 (ungrouped -> allowed)
                })
                .is_ok()
        );
        assert!(
            session
                .apply(ConfigChange::RemapButton {
                    source_cid: 0x0056,
                    target_cid: 0x0053
                })
                .is_ok()
        );

        // ResetButton validation
        assert!(matches!(
            session.apply(ConfigChange::ResetButton { source_cid: 0xbeef }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(matches!(
            session.apply(ConfigChange::ResetButton { source_cid: 0x0050 }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(
            session
                .apply(ConfigChange::ResetButton { source_cid: 0x0056 })
                .is_ok()
        );

        // Deduplication check: RemapButton(0x0056) was replaced by ResetButton(0x0056)
        assert_eq!(
            session.pending_changes(),
            &[
                ConfigChange::SetDpi { dpi: 32000 },
                ConfigChange::SetPollingRate { hz: 500 },
                ConfigChange::SwitchProfileSlot { slot: 5 },
                ConfigChange::SetProfileMode {
                    mode: ProfileMode::Host
                },
                ConfigChange::ResetButton { source_cid: 0x0056 },
            ]
        );

        // Explicit SetDpi(800) then SetDpi(1600) leaves only [SetDpi(1600)]
        let mut dedup_session =
            ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &registry, &store).unwrap();
        dedup_session
            .apply(ConfigChange::SetDpi { dpi: 800 })
            .unwrap();
        dedup_session
            .apply(ConfigChange::SetDpi { dpi: 1600 })
            .unwrap();
        assert_eq!(
            dedup_session.pending_changes(),
            &[ConfigChange::SetDpi { dpi: 1600 }]
        );

        // Preset-mode DPI and empty supported_hz polling rate
        let mut preset_driver = FakeWriteDriver::new(events.clone());
        preset_driver.capabilities = vec![
            DeviceCapability::Dpi {
                min: Some(400),
                max: Some(1600),
                step: None,
                presets: vec![400, 800, 1600],
            },
            DeviceCapability::PollingRate {
                supported_hz: vec![],
            },
        ];
        let preset_registry = VendorRegistry::new(vec![Box::new(preset_driver)]);
        let mut preset_session =
            ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &preset_registry, &store).unwrap();
        assert!(matches!(
            preset_session.apply(ConfigChange::SetDpi { dpi: 0 }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(matches!(
            preset_session.apply(ConfigChange::SetDpi { dpi: 600 }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(
            preset_session
                .apply(ConfigChange::SetDpi { dpi: 800 })
                .is_ok()
        );
        assert!(matches!(
            preset_session.apply(ConfigChange::SetPollingRate { hz: 1000 }),
            Err(SessionError::ValidationFailed { .. })
        ));

        // Missing capabilities reject cleanly
        let mut empty_cap_driver = FakeWriteDriver::new(events.clone());
        empty_cap_driver.capabilities = vec![];
        let empty_registry = VendorRegistry::new(vec![Box::new(empty_cap_driver)]);
        let mut empty_session =
            ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &empty_registry, &store).unwrap();
        assert!(matches!(
            empty_session.apply(ConfigChange::SetDpi { dpi: 800 }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(matches!(
            empty_session.apply(ConfigChange::SetPollingRate { hz: 1000 }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(matches!(
            empty_session.apply(ConfigChange::SwitchProfileSlot { slot: 1 }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(matches!(
            empty_session.apply(ConfigChange::SetProfileMode {
                mode: ProfileMode::Host
            }),
            Err(SessionError::ValidationFailed { .. })
        ));
        assert!(matches!(
            empty_session.apply(ConfigChange::ResetButton { source_cid: 0x0053 }),
            Err(SessionError::ValidationFailed { .. })
        ));
    }

    #[test]
    fn commit_saves_backup_strictly_before_write_and_aborts_on_backup_failure() {
        let hid = single_vendor_hid_backend();
        let non_hid = StubNonHidBackend(Ok(vec![]));

        // Normal commit event ordering + empty/double commit errors
        let events = Arc::new(Mutex::new(Vec::new()));
        let registry = VendorRegistry::new(vec![Box::new(FakeWriteDriver::new(events.clone()))]);
        let store = RecordingBackupStore::new(events.clone());
        let mut session =
            ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &registry, &store).unwrap();

        assert_eq!(session.commit(), Err(SessionError::NoPendingChanges));

        session.apply(ConfigChange::SetDpi { dpi: 1600 }).unwrap();
        let report = session.commit().unwrap();
        assert_eq!(report.device_id, DEVICE_ID);
        assert_eq!(
            report.applied_changes,
            vec![ConfigChange::SetDpi { dpi: 1600 }]
        );
        assert_eq!(
            *events.lock().unwrap(),
            vec!["capture", "backup.save", "apply_changes"]
        );
        assert_eq!(session.commit(), Err(SessionError::AlreadyCommitted));
        assert_eq!(
            session.apply(ConfigChange::SetDpi { dpi: 800 }),
            Err(SessionError::AlreadyCommitted)
        );

        // Backup failure aborts strictly before apply_changes
        let fail_events = Arc::new(Mutex::new(Vec::new()));
        let fail_registry =
            VendorRegistry::new(vec![Box::new(FakeWriteDriver::new(fail_events.clone()))]);
        let fail_store = RecordingBackupStore::with_save_error(
            fail_events.clone(),
            BackupError::Io {
                path: PathBuf::from("/backups"),
                message: "disk full".to_string(),
            },
        );
        let mut fail_session =
            ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &fail_registry, &fail_store)
                .unwrap();
        fail_session
            .apply(ConfigChange::SetDpi { dpi: 1600 })
            .unwrap();
        assert!(matches!(
            fail_session.commit(),
            Err(SessionError::Backup(BackupError::Io { .. }))
        ));
        assert_eq!(*fail_events.lock().unwrap(), vec!["capture", "backup.save"]);
    }

    #[test]
    fn commit_auto_rolls_back_on_apply_error_and_reports_double_failure() {
        let hid = single_vendor_hid_backend();
        let non_hid = StubNonHidBackend(Ok(vec![]));

        // apply fails, restore succeeds
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut driver = FakeWriteDriver::new(events.clone());
        driver.apply_error = Some(SessionError::Protocol("write rejected".to_string()));
        let registry = VendorRegistry::new(vec![Box::new(driver)]);
        let store = RecordingBackupStore::new(events.clone());
        let mut session =
            ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &registry, &store).unwrap();
        session.apply(ConfigChange::SetDpi { dpi: 1600 }).unwrap();
        match session.commit() {
            Err(SessionError::CommitRolledBack { cause, backup_path }) => {
                assert!(cause.contains("write rejected"));
                assert_eq!(backup_path, PathBuf::from("/backups/snap-1.json"));
            }
            other => panic!("expected CommitRolledBack, got {other:?}"),
        }
        assert_eq!(
            *events.lock().unwrap(),
            vec![
                "capture",
                "backup.save",
                "apply_changes",
                "restore_snapshot"
            ]
        );

        // apply fails, restore also fails
        let double_events = Arc::new(Mutex::new(Vec::new()));
        let mut double_driver = FakeWriteDriver::new(double_events.clone());
        double_driver.apply_error = Some(SessionError::Protocol("write boom".to_string()));
        let double_restore_err = double_driver.restore_error.clone();
        *double_restore_err.lock().unwrap() =
            Some(SessionError::Transport(TransportError::Timeout));
        let double_registry = VendorRegistry::new(vec![Box::new(double_driver)]);
        let double_store = RecordingBackupStore::new(double_events.clone());
        let mut double_session =
            ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &double_registry, &double_store)
                .unwrap();
        double_session
            .apply(ConfigChange::SetDpi { dpi: 1600 })
            .unwrap();
        match double_session.commit() {
            Err(SessionError::CommitRollbackFailed {
                cause,
                rollback_cause,
                backup_path,
            }) => {
                assert!(cause.contains("write boom"));
                assert!(rollback_cause.contains("timeout"));
                assert_eq!(backup_path, PathBuf::from("/backups/snap-1.json"));
            }
            other => panic!("expected CommitRollbackFailed, got {other:?}"),
        }
        assert_eq!(double_session.commit(), Err(SessionError::AlreadyCommitted));
        assert_eq!(
            double_session.apply(ConfigChange::SetDpi { dpi: 800 }),
            Err(SessionError::AlreadyCommitted)
        );
        *double_restore_err.lock().unwrap() = None;
        assert_eq!(
            double_session.rollback(),
            Ok(RollbackOutcome::RestoredSnapshot {
                backup_path: Some(PathBuf::from("/backups/snap-1.json"))
            })
        );
        assert_eq!(
            *double_events.lock().unwrap(),
            vec![
                "capture",
                "backup.save",
                "apply_changes",
                "restore_snapshot",
                "restore_snapshot"
            ]
        );
    }

    #[test]
    fn rollback_discards_pending_before_commit_and_restores_after_commit() {
        let hid = single_vendor_hid_backend();
        let non_hid = StubNonHidBackend(Ok(vec![]));
        let events = Arc::new(Mutex::new(Vec::new()));
        let driver = FakeWriteDriver::new(events.clone());
        let restored = driver.restored_snapshots.clone();
        let registry = VendorRegistry::new(vec![Box::new(driver)]);
        let store = RecordingBackupStore::new(events.clone());

        let mut session =
            ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &registry, &store).unwrap();
        let initial = session.initial_snapshot().clone();
        session.apply(ConfigChange::SetDpi { dpi: 1600 }).unwrap();
        session
            .apply(ConfigChange::SetPollingRate { hz: 500 })
            .unwrap();

        assert_eq!(
            session.rollback(),
            Ok(RollbackOutcome::DiscardedPending { count: 2 })
        );
        assert!(session.pending_changes().is_empty());
        assert!(restored.lock().unwrap().is_empty());

        session.apply(ConfigChange::SetDpi { dpi: 3200 }).unwrap();
        let report = session.commit().unwrap();
        let outcome = session.rollback().unwrap();
        assert_eq!(
            outcome,
            RollbackOutcome::RestoredSnapshot {
                backup_path: Some(report.backup_path)
            }
        );
        assert_eq!(*restored.lock().unwrap(), vec![initial]);
        // Committed flag cleared so a second rollback does not re-restore hardware
        assert_eq!(
            session.rollback(),
            Ok(RollbackOutcome::DiscardedPending { count: 0 })
        );
        assert_eq!(restored.lock().unwrap().len(), 1);
    }

    #[test]
    fn emits_onboard_advisory_notes_only_when_staying_in_onboard_mode() {
        let hid = single_vendor_hid_backend();
        let non_hid = StubNonHidBackend(Ok(vec![]));
        let events = Arc::new(Mutex::new(Vec::new()));
        let store = RecordingBackupStore::new(events.clone());

        let mut onboard_driver = FakeWriteDriver::new(events.clone());
        onboard_driver.profile_mode = Some(ProfileMode::Onboard);
        let onboard_registry = VendorRegistry::new(vec![Box::new(onboard_driver)]);

        let dpi_report = run_device_changes_with(
            DEVICE_ID,
            &[ConfigChange::SetDpi { dpi: 1600 }],
            &hid,
            &non_hid,
            &onboard_registry,
            &store,
        )
        .unwrap();
        assert_eq!(
            dpi_report.notes,
            vec![
                "Device is in Onboard mode; runtime DPI/polling-rate changes are volatile and may reset when switching profiles or power-cycling."
            ]
        );

        let remap_report = run_device_changes_with(
            DEVICE_ID,
            &[ConfigChange::RemapButton {
                source_cid: 0x0056,
                target_cid: 0x0053,
            }],
            &hid,
            &non_hid,
            &onboard_registry,
            &store,
        )
        .unwrap();
        assert_eq!(
            remap_report.notes,
            vec![
                "Device is in Onboard mode; button remapping may be ignored until Host mode is active (run 'hidra profile mode <id> host')."
            ]
        );

        let switching_report = run_device_changes_with(
            DEVICE_ID,
            &[
                ConfigChange::SetProfileMode {
                    mode: ProfileMode::Host,
                },
                ConfigChange::RemapButton {
                    source_cid: 0x0056,
                    target_cid: 0x0053,
                },
            ],
            &hid,
            &non_hid,
            &onboard_registry,
            &store,
        )
        .unwrap();
        assert!(switching_report.notes.is_empty());

        let mut host_driver = FakeWriteDriver::new(events.clone());
        host_driver.profile_mode = Some(ProfileMode::Host);
        let host_registry = VendorRegistry::new(vec![Box::new(host_driver)]);
        let host_report = run_device_changes_with(
            DEVICE_ID,
            &[
                ConfigChange::SetDpi { dpi: 1600 },
                ConfigChange::RemapButton {
                    source_cid: 0x0056,
                    target_cid: 0x0053,
                },
            ],
            &hid,
            &non_hid,
            &host_registry,
            &store,
        )
        .unwrap();
        assert!(host_report.notes.is_empty());
    }

    #[test]
    fn begin_and_restore_reject_non_hid_generic_usb_hid_and_map_fallback_permission_denied() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let store = RecordingBackupStore::new(events.clone());

        // NonHidDevice -> ReadOnlyDevice
        let non_hid = StubNonHidBackend(Ok(vec![UsbNonHidInfo {
            physical_key: "usb-9".to_string(),
            path: "/sys/bus/usb/devices/3-9".to_string(),
            vendor_id: 0x045e,
            product_id: 0x028e,
            bcd_device: None,
            serial_number: None,
            manufacturer: Some("Microsoft".to_string()),
            product: Some("Controller".to_string()),
            protocol: DeviceProtocol::XInput,
        }]));
        let empty_registry = VendorRegistry::new(vec![]);
        let empty_hid = empty_hid_backend();
        assert_eq!(
            ConfigSession::begin_with(
                "045e:028e@usb-9",
                &empty_hid,
                &non_hid,
                &empty_registry,
                &store
            )
            .unwrap_err(),
            SessionError::ReadOnlyDevice {
                id: "045e:028e@usb-9".to_string()
            }
        );
        assert_eq!(
            restore_device_config_with(
                "045e:028e@usb-9",
                RestoreSource::Latest,
                &empty_hid,
                &non_hid,
                &empty_registry,
                &store
            )
            .unwrap_err(),
            SessionError::ReadOnlyDevice {
                id: "045e:028e@usb-9".to_string()
            }
        );

        // Generic UsbHid (no warning) -> UnsupportedDevice
        let generic_hid = single_vendor_hid_backend();
        let empty_non_hid = StubNonHidBackend(Ok(vec![]));
        assert_eq!(
            ConfigSession::begin_with(
                DEVICE_ID,
                &generic_hid,
                &empty_non_hid,
                &empty_registry,
                &store
            )
            .unwrap_err(),
            SessionError::UnsupportedDevice {
                id: DEVICE_ID.to_string()
            }
        );
        assert_eq!(
            restore_device_config_with(
                DEVICE_ID,
                RestoreSource::Latest,
                &generic_hid,
                &empty_non_hid,
                &empty_registry,
                &store
            )
            .unwrap_err(),
            SessionError::UnsupportedDevice {
                id: DEVICE_ID.to_string()
            }
        );

        // Fallback UsbHid with PermissionDenied warning -> Transport(PermissionDenied)
        struct PermDeniedProbeDriver;
        impl VendorDriver for PermDeniedProbeDriver {
            fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
                group.vendor_id == VENDOR_ID && group.product_id == PRODUCT_ID
            }

            fn probe(
                &self,
                _group: &PhysicalDeviceGroup,
                _backend: &dyn HidBackend,
            ) -> Option<Vec<HidDevice>> {
                Some(vec![HidDevice {
                    id: String::new(),
                    manufacturer: "Acme".to_string(),
                    model: "Locked Mouse".to_string(),
                    vendor_id: VENDOR_ID,
                    product_id: PRODUCT_ID,
                    protocol: DeviceProtocol::UsbHid,
                    device_type: None,
                    slot: None,
                    path: "/dev/hidraw0".to_string(),
                    warning: Some(ProbeWarning::PermissionDenied),
                    configurable: false,
                }])
            }
        }

        let denied_registry = VendorRegistry::new(vec![Box::new(PermDeniedProbeDriver)]);
        assert_eq!(
            ConfigSession::begin_with(
                DEVICE_ID,
                &generic_hid,
                &empty_non_hid,
                &denied_registry,
                &store
            )
            .unwrap_err(),
            SessionError::Transport(TransportError::PermissionDenied)
        );
        assert_eq!(
            restore_device_config_with(
                DEVICE_ID,
                RestoreSource::Latest,
                &generic_hid,
                &empty_non_hid,
                &denied_registry,
                &store
            )
            .unwrap_err(),
            SessionError::Transport(TransportError::PermissionDenied)
        );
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
        let offline =
            list_device_backups_with(offline_id, &hid, &non_hid, &registry, &store).unwrap();
        assert_eq!(offline.device_id, offline_id);
        assert_eq!(offline.backups.len(), 1);
        assert_eq!(
            offline.backups[0].path,
            PathBuf::from("/backups/offline.json")
        );

        // Literal "." and ".." are rejected instead of falling back to backup root/parent
        for dot_target in [".", ".."] {
            assert_eq!(
                list_device_backups_with(dot_target, &hid, &non_hid, &registry, &store)
                    .unwrap_err(),
                SessionError::Inspect(InspectError::NotFound {
                    target: dot_target.to_string(),
                })
            );
        }

        // Shared receiver path propagates AmbiguousTarget
        let err = list_device_backups_with("/dev/hidraw0", &hid, &non_hid, &registry, &store)
            .unwrap_err();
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

    #[test]
    fn test_save_device_onboard_profile_saves_backup_before_writing() {
        let hid = single_vendor_hid_backend();
        let non_hid = StubNonHidBackend(Ok(vec![]));
        let events = Arc::new(Mutex::new(Vec::new()));
        let mut driver = FakeWriteDriver::new(events.clone());
        driver.onboard_save_notes = vec!["saved to slot 1".to_string()];
        let registry = VendorRegistry::new(vec![Box::new(driver)]);
        let store = RecordingBackupStore::new(events.clone());

        let report = save_device_onboard_profile_with(
            DEVICE_ID, None, None, &hid, &non_hid, &registry, &store,
        )
        .unwrap();

        assert_eq!(
            report,
            OnboardSaveReport {
                device_id: DEVICE_ID.to_string(),
                slot: 1,
                backup_path: PathBuf::from("/backups/snap-1.json"),
                notes: vec!["saved to slot 1".to_string()],
            }
        );
        assert_eq!(
            *events.lock().unwrap(),
            vec!["capture", "backup.save", "save_onboard_profile"]
        );
    }

    #[test]
    fn test_save_device_onboard_profile_aborts_when_backup_fails() {
        let hid = single_vendor_hid_backend();
        let non_hid = StubNonHidBackend(Ok(vec![]));
        let events = Arc::new(Mutex::new(Vec::new()));
        let driver = FakeWriteDriver::new(events.clone());
        let registry = VendorRegistry::new(vec![Box::new(driver)]);
        let store = RecordingBackupStore::with_save_error(
            events.clone(),
            BackupError::Io {
                path: PathBuf::from("/backups"),
                message: "disk full".to_string(),
            },
        );

        let err = save_device_onboard_profile_with(
            DEVICE_ID, None, None, &hid, &non_hid, &registry, &store,
        )
        .unwrap_err();
        assert!(matches!(err, SessionError::Backup(BackupError::Io { .. })));
        assert_eq!(*events.lock().unwrap(), vec!["capture", "backup.save"]);
    }

    #[test]
    fn test_save_device_onboard_profile_rejects_read_only_and_unsupported_devices() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let store = RecordingBackupStore::new(events.clone());

        // Read-only non-HID device
        let empty_hid = empty_hid_backend();
        let non_hid = StubNonHidBackend(Ok(vec![UsbNonHidInfo {
            physical_key: "1-2".to_string(),
            path: "/sys/bus/usb/devices/1-2".to_string(),
            vendor_id: 0x045e,
            product_id: 0x028e,
            bcd_device: None,
            serial_number: None,
            manufacturer: Some("Microsoft".to_string()),
            product: Some("Xbox 360 Controller".to_string()),
            protocol: DeviceProtocol::XInput,
        }]));
        let registry = VendorRegistry::new(vec![]);
        assert!(matches!(
            save_device_onboard_profile_with(
                "045e:028e@1-2",
                None,
                None,
                &empty_hid,
                &non_hid,
                &registry,
                &store
            ),
            Err(SessionError::ReadOnlyDevice { .. })
        ));
        assert!(events.lock().unwrap().is_empty());

        // Unsupported HID device (driver does not implement save_onboard_profile)
        let hid = single_vendor_hid_backend();
        let no_non_hid = StubNonHidBackend(Ok(vec![]));
        let mut driver = FakeWriteDriver::new(events.clone());
        driver.supports_onboard_save = false;
        let unsupported_registry = VendorRegistry::new(vec![Box::new(driver)]);
        assert_eq!(
            save_device_onboard_profile_with(
                DEVICE_ID,
                None,
                None,
                &hid,
                &no_non_hid,
                &unsupported_registry,
                &store
            )
            .unwrap_err(),
            SessionError::UnsupportedDevice {
                id: DEVICE_ID.to_string()
            }
        );
        assert_eq!(*events.lock().unwrap(), vec!["capture", "backup.save"]);
    }
}
