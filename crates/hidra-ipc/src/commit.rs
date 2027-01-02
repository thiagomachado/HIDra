use hidra_core::backup::{BackupError, BackupStore};
use hidra_core::session::{CommitReport, ConfigChange};

use crate::protocol::IpcError;
use crate::service::HidraService;

/// Error returned by [`commit_device_changes`].
#[derive(Debug, thiserror::Error)]
pub enum CommitError {
    #[error(transparent)]
    Ipc(#[from] IpcError),
    #[error(transparent)]
    Backup(#[from] BackupError),
}

/// Captures a validated snapshot, persists a backup, and applies `changes` via `service`.
pub fn commit_device_changes(
    service: &dyn HidraService,
    backup_store: &dyn BackupStore,
    target: &str,
    changes: &[ConfigChange],
) -> Result<CommitReport, CommitError> {
    let captured = service.capture_snapshot(target, Some(changes))?;
    let backup_path = backup_store.save(&captured.snapshot)?;
    let outcome = service.apply_changes(&captured.device_id, changes)?;
    Ok(CommitReport {
        device_id: outcome.device_id,
        applied_changes: outcome.applied_changes,
        backup_path,
        notes: outcome.notes,
    })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use hidra_core::backup::{
        BackupEntry, BackupError, BackupStore, DeviceSnapshot, MemoryBackupStore,
        SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot,
    };
    use hidra_core::session::{CapturedDeviceSnapshot, ConfigChange};

    use super::*;
    use crate::protocol::ApplyChangesOutcome;
    use crate::test_support::FakeHidraService;

    type CaptureCalls = Arc<Mutex<Vec<(String, Option<Vec<ConfigChange>>)>>>;
    type ApplyCalls = Arc<Mutex<Vec<(String, Vec<ConfigChange>)>>>;

    fn sample_snapshot(device_id: &str) -> DeviceSnapshot {
        DeviceSnapshot {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            device_id: device_id.to_owned(),
            vendor_id: 0x046d,
            product_id: 0xc547,
            manufacturer: "Logitech".to_owned(),
            model: "Test Mouse".to_owned(),
            captured_at: "2026-12-28T17:00:00.000Z".to_owned(),
            structured: StructuredSnapshot::default(),
            vendor_blob: None,
        }
    }

    fn make_mock_commit_service(
        capture_result: Result<CapturedDeviceSnapshot, IpcError>,
        apply_result: Result<ApplyChangesOutcome, IpcError>,
    ) -> (FakeHidraService, CaptureCalls, ApplyCalls) {
        let captured_targets = Arc::new(Mutex::new(Vec::new()));
        let applied_calls = Arc::new(Mutex::new(Vec::new()));
        let capture_log = Arc::clone(&captured_targets);
        let apply_log = Arc::clone(&applied_calls);

        let service = FakeHidraService::default()
            .with_capture_snapshot(move |target, validate_changes| {
                capture_log
                    .lock()
                    .unwrap()
                    .push((target.to_owned(), validate_changes.map(|c| c.to_vec())));
                capture_result.clone()
            })
            .with_apply_changes(move |target, changes| {
                apply_log
                    .lock()
                    .unwrap()
                    .push((target.to_owned(), changes.to_vec()));
                apply_result.clone()
            });

        (service, captured_targets, applied_calls)
    }

    struct FailingBackupStore;

    impl BackupStore for FailingBackupStore {
        fn save(&self, _snapshot: &DeviceSnapshot) -> Result<PathBuf, BackupError> {
            Err(BackupError::Io {
                path: PathBuf::from("/tmp/backup.json"),
                message: "disk full".to_owned(),
            })
        }
        fn load(&self, path: &Path) -> Result<DeviceSnapshot, BackupError> {
            Err(BackupError::Io {
                path: path.to_path_buf(),
                message: "FailingBackupStore: unconfigured call to load".to_owned(),
            })
        }
        fn list(&self, _device_id: &str) -> Result<Vec<BackupEntry>, BackupError> {
            Err(BackupError::Io {
                path: PathBuf::from("/tmp/backup.json"),
                message: "FailingBackupStore: unconfigured call to list".to_owned(),
            })
        }
        fn baseline(&self, _device_id: &str) -> Result<BackupEntry, BackupError> {
            Err(BackupError::Io {
                path: PathBuf::from("/tmp/backup.json"),
                message: "FailingBackupStore: unconfigured call to baseline".to_owned(),
            })
        }
        fn latest(&self, _device_id: &str) -> Result<BackupEntry, BackupError> {
            Err(BackupError::Io {
                path: PathBuf::from("/tmp/backup.json"),
                message: "FailingBackupStore: unconfigured call to latest".to_owned(),
            })
        }
    }

    #[test]
    fn test_commit_device_changes_captures_saves_backup_and_applies() {
        let changes = vec![ConfigChange::SetDpi { dpi: 1600 }];
        let (service, captured_targets, applied_calls) = make_mock_commit_service(
            Ok(CapturedDeviceSnapshot {
                device_id: "canon:mouse-1".to_owned(),
                snapshot: sample_snapshot("canon:mouse-1"),
            }),
            Ok(ApplyChangesOutcome {
                device_id: "canon:mouse-1".to_owned(),
                applied_changes: changes.clone(),
                notes: vec!["onboard volatile note".to_owned()],
            }),
        );
        let store = MemoryBackupStore::new();

        let report = commit_device_changes(&service, &store, "mouse-alias", &changes)
            .expect("commit should succeed");

        assert_eq!(
            *captured_targets.lock().unwrap(),
            vec![("mouse-alias".to_owned(), Some(changes.clone()))]
        );
        assert_eq!(
            *applied_calls.lock().unwrap(),
            vec![("canon:mouse-1".to_owned(), changes.clone())]
        );
        let backups = store.list("canon:mouse-1").expect("list backups");
        assert_eq!(backups.len(), 1);
        assert_eq!(report.device_id, "canon:mouse-1");
        assert_eq!(report.applied_changes, changes);
        assert_eq!(report.backup_path, backups[0].path);
        assert_eq!(report.notes, vec!["onboard volatile note"]);
    }

    #[test]
    fn test_commit_device_changes_stops_if_capture_fails() {
        let changes = vec![ConfigChange::SetPollingRate { hz: 500 }];
        let (service, _captured_targets, applied_calls) = make_mock_commit_service(
            Err(IpcError::NotFound {
                target: "missing".to_owned(),
            }),
            Ok(ApplyChangesOutcome {
                device_id: "unused".to_owned(),
                applied_changes: vec![],
                notes: vec![],
            }),
        );
        let store = MemoryBackupStore::new();

        let err = commit_device_changes(&service, &store, "missing", &changes)
            .expect_err("commit should fail on capture");

        assert!(matches!(err, CommitError::Ipc(IpcError::NotFound { .. })));
        assert!(store.list("unused").unwrap().is_empty());
        assert!(applied_calls.lock().unwrap().is_empty());
    }

    #[test]
    fn test_commit_device_changes_stops_if_backup_save_fails() {
        let changes = vec![ConfigChange::SetDpi { dpi: 800 }];
        let (service, _captured_targets, applied_calls) = make_mock_commit_service(
            Ok(CapturedDeviceSnapshot {
                device_id: "canon:mouse-1".to_owned(),
                snapshot: sample_snapshot("canon:mouse-1"),
            }),
            Ok(ApplyChangesOutcome {
                device_id: "canon:mouse-1".to_owned(),
                applied_changes: changes.clone(),
                notes: vec![],
            }),
        );
        let store = FailingBackupStore;

        let err = commit_device_changes(&service, &store, "canon:mouse-1", &changes)
            .expect_err("commit should fail on backup save");

        assert!(matches!(err, CommitError::Backup(_)));
        assert!(applied_calls.lock().unwrap().is_empty());
    }

    #[test]
    fn test_commit_device_changes_propagates_apply_error() {
        let changes = vec![ConfigChange::SetDpi { dpi: 3200 }];
        let (service, _captured_targets, _applied_calls) = make_mock_commit_service(
            Ok(CapturedDeviceSnapshot {
                device_id: "canon:mouse-1".to_owned(),
                snapshot: sample_snapshot("canon:mouse-1"),
            }),
            Err(IpcError::Protocol("device busy".to_owned())),
        );
        let store = MemoryBackupStore::new();

        let err = commit_device_changes(&service, &store, "canon:mouse-1", &changes)
            .expect_err("commit should propagate apply error");

        assert!(matches!(err, CommitError::Ipc(IpcError::Protocol(_))));
        assert_eq!(store.list("canon:mouse-1").unwrap().len(), 1);
    }
}
