mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use common::{
    FakeWriteDriver, RecordingBackupStore, SESSION_DEVICE_ID as DEVICE_ID,
    SESSION_PRODUCT_ID as PRODUCT_ID, SESSION_VENDOR_ID as VENDOR_ID, StubNonHidBackend,
    empty_hid_backend, single_vendor_hid_backend,
};
use hidra_core::backend::{HidBackend, TransportError};
use hidra_core::backup::{BackupError, RestoreSource};
use hidra_core::capabilities::{DeviceCapability, ProfileMode};
use hidra_core::model::{
    DeviceProtocol, HidDevice, PhysicalDeviceGroup, ProbeWarning, UsbNonHidInfo,
};
use hidra_core::session::{
    ConfigChange, ConfigSession, OnboardSaveReport, RollbackOutcome, SessionError,
    restore_device_config_with, run_device_changes_with, save_device_onboard_profile_with,
};
use hidra_core::vendor::{VendorDriver, VendorRegistry};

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
        ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &fail_registry, &fail_store).unwrap();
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
    *double_restore_err.lock().unwrap() = Some(SessionError::Transport(TransportError::Timeout));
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
fn test_save_device_onboard_profile_saves_backup_before_writing() {
    let hid = single_vendor_hid_backend();
    let non_hid = StubNonHidBackend(Ok(vec![]));
    let events = Arc::new(Mutex::new(Vec::new()));
    let mut driver = FakeWriteDriver::new(events.clone());
    driver.onboard_save_notes = vec!["saved to slot 1".to_string()];
    let registry = VendorRegistry::new(vec![Box::new(driver)]);
    let store = RecordingBackupStore::new(events.clone());

    let report =
        save_device_onboard_profile_with(DEVICE_ID, None, None, &hid, &non_hid, &registry, &store)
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

    let err =
        save_device_onboard_profile_with(DEVICE_ID, None, None, &hid, &non_hid, &registry, &store)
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
