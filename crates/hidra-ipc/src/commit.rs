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
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    use hidra_core::DeviceConfigFile;
    use hidra_core::backup::{
        BackupEntry, BackupError, BackupStore, DeviceSnapshot, MemoryBackupStore,
        SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot,
    };
    use hidra_core::capabilities::DeviceInspection;
    use hidra_core::session::{ButtonListReport, CapturedDeviceSnapshot, ConfigChange};

    use super::*;
    use crate::protocol::{ApplyChangesOutcome, RestoreSnapshotOutcome};
    use crate::service::{DiscoverOutcome, PongInfo};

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

    struct MockCommitService {
        capture_result: Result<CapturedDeviceSnapshot, IpcError>,
        apply_result: Result<ApplyChangesOutcome, IpcError>,
        captured_targets: RefCell<Vec<(String, Option<Vec<ConfigChange>>)>>,
        applied_calls: RefCell<Vec<(String, Vec<ConfigChange>)>>,
    }

    impl HidraService for MockCommitService {
        fn ping(&self) -> Result<PongInfo, IpcError> {
            unimplemented!()
        }
        fn discover(&self, _cfg: Option<DeviceConfigFile>) -> Result<DiscoverOutcome, IpcError> {
            unimplemented!()
        }
        fn inspect(&self, _target: &str) -> Result<DeviceInspection, IpcError> {
            unimplemented!()
        }
        fn list_buttons(&self, _target: &str) -> Result<ButtonListReport, IpcError> {
            unimplemented!()
        }
        fn capture_snapshot(
            &self,
            target: &str,
            validate_changes: Option<&[ConfigChange]>,
        ) -> Result<CapturedDeviceSnapshot, IpcError> {
            self.captured_targets
                .borrow_mut()
                .push((target.to_owned(), validate_changes.map(|c| c.to_vec())));
            self.capture_result.clone()
        }
        fn apply_changes(
            &self,
            target: &str,
            changes: &[ConfigChange],
        ) -> Result<ApplyChangesOutcome, IpcError> {
            self.applied_calls
                .borrow_mut()
                .push((target.to_owned(), changes.to_vec()));
            self.apply_result.clone()
        }
        fn restore_snapshot(
            &self,
            _target: &str,
            _snapshot: &DeviceSnapshot,
        ) -> Result<RestoreSnapshotOutcome, IpcError> {
            unimplemented!()
        }
    }

    struct FailingBackupStore;

    impl BackupStore for FailingBackupStore {
        fn save(&self, _snapshot: &DeviceSnapshot) -> Result<PathBuf, BackupError> {
            Err(BackupError::Io {
                path: PathBuf::from("/tmp/backup.json"),
                message: "disk full".to_owned(),
            })
        }
        fn load(&self, _path: &Path) -> Result<DeviceSnapshot, BackupError> {
            unimplemented!()
        }
        fn list(&self, _device_id: &str) -> Result<Vec<BackupEntry>, BackupError> {
            unimplemented!()
        }
        fn baseline(&self, _device_id: &str) -> Result<BackupEntry, BackupError> {
            unimplemented!()
        }
        fn latest(&self, _device_id: &str) -> Result<BackupEntry, BackupError> {
            unimplemented!()
        }
    }

    #[test]
    fn test_commit_device_changes_captures_saves_backup_and_applies() {
        let changes = vec![ConfigChange::SetDpi { dpi: 1600 }];
        let service = MockCommitService {
            capture_result: Ok(CapturedDeviceSnapshot {
                device_id: "canon:mouse-1".to_owned(),
                snapshot: sample_snapshot("canon:mouse-1"),
            }),
            apply_result: Ok(ApplyChangesOutcome {
                device_id: "canon:mouse-1".to_owned(),
                applied_changes: changes.clone(),
                notes: vec!["onboard volatile note".to_owned()],
            }),
            captured_targets: RefCell::new(vec![]),
            applied_calls: RefCell::new(vec![]),
        };
        let store = MemoryBackupStore::new();

        let report = commit_device_changes(&service, &store, "mouse-alias", &changes)
            .expect("commit should succeed");

        assert_eq!(
            *service.captured_targets.borrow(),
            vec![("mouse-alias".to_owned(), Some(changes.clone()))]
        );
        assert_eq!(
            *service.applied_calls.borrow(),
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
        let service = MockCommitService {
            capture_result: Err(IpcError::NotFound {
                target: "missing".to_owned(),
            }),
            apply_result: Ok(ApplyChangesOutcome {
                device_id: "unused".to_owned(),
                applied_changes: vec![],
                notes: vec![],
            }),
            captured_targets: RefCell::new(vec![]),
            applied_calls: RefCell::new(vec![]),
        };
        let store = MemoryBackupStore::new();

        let err = commit_device_changes(&service, &store, "missing", &changes)
            .expect_err("commit should fail on capture");

        assert!(matches!(err, CommitError::Ipc(IpcError::NotFound { .. })));
        assert!(store.list("unused").unwrap().is_empty());
        assert!(service.applied_calls.borrow().is_empty());
    }

    #[test]
    fn test_commit_device_changes_stops_if_backup_save_fails() {
        let changes = vec![ConfigChange::SetDpi { dpi: 800 }];
        let service = MockCommitService {
            capture_result: Ok(CapturedDeviceSnapshot {
                device_id: "canon:mouse-1".to_owned(),
                snapshot: sample_snapshot("canon:mouse-1"),
            }),
            apply_result: Ok(ApplyChangesOutcome {
                device_id: "canon:mouse-1".to_owned(),
                applied_changes: changes.clone(),
                notes: vec![],
            }),
            captured_targets: RefCell::new(vec![]),
            applied_calls: RefCell::new(vec![]),
        };
        let store = FailingBackupStore;

        let err = commit_device_changes(&service, &store, "canon:mouse-1", &changes)
            .expect_err("commit should fail on backup save");

        assert!(matches!(err, CommitError::Backup(_)));
        assert!(service.applied_calls.borrow().is_empty());
    }

    #[test]
    fn test_commit_device_changes_propagates_apply_error() {
        let changes = vec![ConfigChange::SetDpi { dpi: 3200 }];
        let service = MockCommitService {
            capture_result: Ok(CapturedDeviceSnapshot {
                device_id: "canon:mouse-1".to_owned(),
                snapshot: sample_snapshot("canon:mouse-1"),
            }),
            apply_result: Err(IpcError::Protocol("device busy".to_owned())),
            captured_targets: RefCell::new(vec![]),
            applied_calls: RefCell::new(vec![]),
        };
        let store = MemoryBackupStore::new();

        let err = commit_device_changes(&service, &store, "canon:mouse-1", &changes)
            .expect_err("commit should propagate apply error");

        assert!(matches!(err, CommitError::Ipc(IpcError::Protocol(_))));
        assert_eq!(store.list("canon:mouse-1").unwrap().len(), 1);
    }
}
