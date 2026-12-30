use crate::backend::{HidBackend, HidapiBackend, NonHidBackend, default_non_hid_backend};
use crate::backup::{BackupStore, DeviceSnapshot, FsBackupStore, MemoryBackupStore, RestoreSource};
use crate::capabilities::{DpiStageConfig, InspectError};
use crate::discovery::discover_devices_with_groups;
use crate::inspect::{ResolvedTarget, resolve_target};
use crate::vendor::VendorRegistry;

use super::transaction::{ConfigSession, resolve_writable_hid_entry};
use super::types::{
    BackupListReport, ButtonListReport, CommitReport, ConfigChange, OnboardSaveReport,
    RestoreReport, SessionError,
};

/// Begins a session, queues `changes`, and commits them using the supplied backends, registry,
/// and backup store.
pub fn run_device_changes_with(
    target: &str,
    changes: &[ConfigChange],
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
    backup_store: &dyn BackupStore,
) -> Result<CommitReport, SessionError> {
    let mut session =
        ConfigSession::begin_with(target, hid_backend, non_hid_backend, registry, backup_store)?;
    for change in changes {
        session.apply(change.clone())?;
    }
    session.commit()
}

/// Begins a session, queues `changes`, and commits them using platform backends and the default
/// vendor registry and backup store.
pub fn run_device_changes(
    target: &str,
    changes: &[ConfigChange],
) -> Result<CommitReport, SessionError> {
    let hid_backend = HidapiBackend::new().map_err(InspectError::from)?;
    let non_hid_backend = default_non_hid_backend();
    let registry = VendorRegistry::default();
    let backup_store = FsBackupStore::open_default()?;
    run_device_changes_with(
        target,
        changes,
        &hid_backend,
        non_hid_backend.as_ref(),
        &registry,
        &backup_store,
    )
}

/// Lists buttons for `target` using the supplied backends and vendor registry.
pub fn list_device_buttons_with(
    target: &str,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
) -> Result<ButtonListReport, SessionError> {
    let entry = resolve_writable_hid_entry(target, hid_backend, non_hid_backend, registry)?;
    let buttons = registry.list_buttons(&entry.device, &entry.group, hid_backend)?;
    Ok(ButtonListReport {
        device_id: entry.device.id,
        buttons,
    })
}

/// Lists buttons for `target` using platform backends and the default vendor registry.
pub fn list_device_buttons(target: &str) -> Result<ButtonListReport, SessionError> {
    let hid_backend = HidapiBackend::new().map_err(InspectError::from)?;
    let non_hid_backend = default_non_hid_backend();
    let registry = VendorRegistry::default();
    list_device_buttons_with(target, &hid_backend, non_hid_backend.as_ref(), &registry)
}

/// Lists backups for `target` using the supplied backends, registry, and backup store.
/// Falls back to treating `target` as a canonical device ID when the device is offline.
pub fn list_device_backups_with(
    target: &str,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
    backup_store: &dyn BackupStore,
) -> Result<BackupListReport, SessionError> {
    let target = target.trim();
    if target.is_empty() {
        return Err(InspectError::NotFound {
            target: String::new(),
        }
        .into());
    }

    let discovered = discover_devices_with_groups(hid_backend, non_hid_backend, registry)
        .map_err(InspectError::from)?;
    let device_id = match resolve_target(target, discovered) {
        Ok(ResolvedTarget::Hid(entry)) => entry.device.id,
        Ok(ResolvedTarget::NonHid(dev)) => dev.id,
        Err(InspectError::NotFound { .. }) => {
            if matches!(target, "." | "..") {
                return Err(SessionError::Inspect(InspectError::NotFound {
                    target: target.to_string(),
                }));
            }
            target.to_string()
        }
        Err(err) => return Err(err.into()),
    };

    let backups = backup_store.list(&device_id)?;
    Ok(BackupListReport { device_id, backups })
}

/// Lists backups for `target` using platform backends, the default vendor registry, and the
/// default [`FsBackupStore`].
pub fn list_device_backups(target: &str) -> Result<BackupListReport, SessionError> {
    let hid_backend = HidapiBackend::new().map_err(InspectError::from)?;
    let non_hid_backend = default_non_hid_backend();
    let registry = VendorRegistry::default();
    let backup_store = FsBackupStore::open_default()?;
    list_device_backups_with(
        target,
        &hid_backend,
        non_hid_backend.as_ref(),
        &registry,
        &backup_store,
    )
}

/// Restores `target` from `source` (`Latest`, `Baseline`, or an explicit file `Path`) after
/// saving a safety backup of the current device state into the `latest` slot (never overwriting
/// `baseline`).
pub fn restore_device_config_with(
    target: &str,
    source: RestoreSource<'_>,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
    backup_store: &dyn BackupStore,
) -> Result<RestoreReport, SessionError> {
    let entry = resolve_writable_hid_entry(target, hid_backend, non_hid_backend, registry)?;
    let (restored_from, snapshot) = match source {
        RestoreSource::Path(path) => (path.to_path_buf(), backup_store.load(path)?),
        RestoreSource::Baseline => {
            let baseline = backup_store.baseline(&entry.device.id)?;
            let loaded = backup_store.load(&baseline.path)?;
            (baseline.path, loaded)
        }
        RestoreSource::Latest => {
            let latest = backup_store.latest(&entry.device.id)?;
            let loaded = backup_store.load(&latest.path)?;
            (latest.path, loaded)
        }
    };

    if snapshot.vendor_id != entry.device.vendor_id
        || snapshot.product_id != entry.device.product_id
    {
        return Err(SessionError::BackupDeviceMismatch {
            backup_vid: snapshot.vendor_id,
            backup_pid: snapshot.product_id,
            device_vid: entry.device.vendor_id,
            device_pid: entry.device.product_id,
        });
    }

    let current = registry.capture_snapshot(&entry.device, &entry.group, hid_backend)?;
    let safety_backup_path = backup_store.save(&current.snapshot)?;
    let notes = registry.restore_snapshot(&entry.device, &entry.group, &snapshot, hid_backend)?;
    Ok(RestoreReport {
        device_id: entry.device.id,
        restored_from,
        safety_backup_path,
        notes,
    })
}

/// Restores `target` from `source` (`Latest`, `Baseline`, or an explicit file `Path`) using
/// platform backends, the default vendor registry, and the default [`FsBackupStore`].
pub fn restore_device_config(
    target: &str,
    source: RestoreSource<'_>,
) -> Result<RestoreReport, SessionError> {
    let hid_backend = HidapiBackend::new().map_err(InspectError::from)?;
    let non_hid_backend = default_non_hid_backend();
    let registry = VendorRegistry::default();
    let backup_store = FsBackupStore::open_default()?;
    restore_device_config_with(
        target,
        source,
        &hid_backend,
        non_hid_backend.as_ref(),
        &registry,
        &backup_store,
    )
}

/// Device snapshot captured alongside its canonical resolved device ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedDeviceSnapshot {
    pub device_id: String,
    pub snapshot: DeviceSnapshot,
}

/// Result of restoring an in-memory [`DeviceSnapshot`] directly to hardware.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreSnapshotResult {
    pub device_id: String,
    pub notes: Vec<String>,
}

/// Captures the current configuration snapshot for `target` without persisting to disk.
///
/// When `validate_changes` is `Some(changes)`, every change is validated against the device's
/// capabilities and button descriptors using an uncommitted [`ConfigSession`] before returning
/// the snapshot.
pub fn capture_device_snapshot_with(
    target: &str,
    validate_changes: Option<&[ConfigChange]>,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
) -> Result<CapturedDeviceSnapshot, SessionError> {
    if let Some(changes) = validate_changes {
        let backup_store = MemoryBackupStore::new();
        let mut session = ConfigSession::begin_with(
            target,
            hid_backend,
            non_hid_backend,
            registry,
            &backup_store,
        )?;
        for change in changes {
            session.apply(change.clone())?;
        }
        return Ok(CapturedDeviceSnapshot {
            device_id: session.device().id.clone(),
            snapshot: session.initial_snapshot().clone(),
        });
    }

    let entry = resolve_writable_hid_entry(target, hid_backend, non_hid_backend, registry)?;
    let captured = registry.capture_snapshot(&entry.device, &entry.group, hid_backend)?;
    Ok(CapturedDeviceSnapshot {
        device_id: entry.device.id,
        snapshot: captured.snapshot,
    })
}

/// Restores an in-memory `snapshot` directly to `target` without touching any filesystem backup
/// store, verifying vendor and product IDs before writing to hardware.
pub fn restore_device_snapshot_with(
    target: &str,
    snapshot: &DeviceSnapshot,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
) -> Result<RestoreSnapshotResult, SessionError> {
    let entry = resolve_writable_hid_entry(target, hid_backend, non_hid_backend, registry)?;
    if snapshot.vendor_id != entry.device.vendor_id
        || snapshot.product_id != entry.device.product_id
    {
        return Err(SessionError::BackupDeviceMismatch {
            backup_vid: snapshot.vendor_id,
            backup_pid: snapshot.product_id,
            device_vid: entry.device.vendor_id,
            device_pid: entry.device.product_id,
        });
    }

    let notes = registry.restore_snapshot(&entry.device, &entry.group, snapshot, hid_backend)?;
    Ok(RestoreSnapshotResult {
        device_id: entry.device.id,
        notes,
    })
}

/// Captures and persists a backup snapshot of `target` before saving its active runtime profile
/// to onboard memory using the supplied backends, registry, and backup store.
/// When `slot` is `None`, the device's currently active onboard profile slot is used.
/// When `dpi_stages` is `Some`, the DPI stage configuration is written alongside the profile.
pub fn save_device_onboard_profile_with(
    target: &str,
    slot: Option<u8>,
    dpi_stages: Option<&DpiStageConfig>,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
    backup_store: &dyn BackupStore,
) -> Result<OnboardSaveReport, SessionError> {
    let entry = resolve_writable_hid_entry(target, hid_backend, non_hid_backend, registry)?;
    let captured = registry.capture_snapshot(&entry.device, &entry.group, hid_backend)?;
    let backup_path = backup_store.save(&captured.snapshot)?;
    let saved = registry.save_onboard_profile(
        &entry.device,
        &entry.group,
        slot,
        dpi_stages,
        hid_backend,
    )?;
    Ok(OnboardSaveReport {
        device_id: entry.device.id,
        slot: saved.slot,
        backup_path,
        notes: saved.notes,
    })
}

/// Opens an independent read-only event stream for unsolicited notifications from `target`.
pub fn open_device_event_stream_with(
    target: &str,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
) -> Result<crate::vendor::EventSubscription, SessionError> {
    let entry = resolve_writable_hid_entry(target, hid_backend, non_hid_backend, registry)?;
    let stream = registry.open_event_stream(&entry.device, &entry.group, hid_backend)?;
    Ok(crate::vendor::EventSubscription {
        device_id: entry.device.id,
        stream,
    })
}
