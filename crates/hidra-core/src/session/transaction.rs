use std::ops::Deref;
use std::path::PathBuf;

use crate::backend::{
    HidBackend, HidapiBackend, NonHidBackend, TransportError, default_non_hid_backend,
};
use crate::backup::{BackupStore, DeviceSnapshot, FsBackupStore};
use crate::capabilities::{DeviceCapability, InspectError, InspectionDetails};
use crate::discovery::{DiscoveredHidEntry, discover_devices_with_groups};
use crate::inspect::{ResolvedTarget, resolve_target};
use crate::model::{DeviceProtocol, HidDevice, ProbeWarning};
use crate::vendor::VendorRegistry;

use super::types::{ButtonInfo, CommitReport, ConfigChange, RollbackOutcome, SessionError};
use super::validation::{append_onboard_notes, same_change_key, validate_change};

enum RefOrOwned<'a, T: ?Sized> {
    Borrowed(&'a T),
    Owned(Box<T>),
}

impl<T: ?Sized> Deref for RefOrOwned<'_, T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Borrowed(r) => r,
            Self::Owned(b) => b.as_ref(),
        }
    }
}

/// Stateless transactional orchestrator for validating, backing up, applying, and rolling back
/// device configuration changes without holding HID handles open between calls.
pub struct ConfigSession<'a> {
    entry: DiscoveredHidEntry,
    details: InspectionDetails,
    initial_snapshot: DeviceSnapshot,
    buttons: Vec<ButtonInfo>,
    pending: Vec<ConfigChange>,
    committed: bool,
    last_backup_path: Option<PathBuf>,
    hid_backend: RefOrOwned<'a, dyn HidBackend + 'a>,
    registry: RefOrOwned<'a, VendorRegistry>,
    backup_store: RefOrOwned<'a, dyn BackupStore + 'a>,
}

impl std::fmt::Debug for ConfigSession<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigSession")
            .field("device_id", &self.entry.device.id)
            .field("pending", &self.pending)
            .field("committed", &self.committed)
            .field("last_backup_path", &self.last_backup_path)
            .finish_non_exhaustive()
    }
}

impl ConfigSession<'static> {
    /// Opens a configuration session for `target` using platform backends, the default vendor
    /// driver registry, and the default [`FsBackupStore`].
    pub fn begin(target: &str) -> Result<ConfigSession<'static>, SessionError> {
        let hid_backend = HidapiBackend::new().map_err(InspectError::from)?;
        let non_hid_backend = default_non_hid_backend();
        let registry = VendorRegistry::default();
        let backup_store = FsBackupStore::open_default()?;
        Self::begin_inner(
            target,
            RefOrOwned::Owned(Box::new(hid_backend)),
            non_hid_backend.as_ref(),
            RefOrOwned::Owned(Box::new(registry)),
            RefOrOwned::Owned(Box::new(backup_store)),
        )
    }
}

impl<'a> ConfigSession<'a> {
    /// Opens a configuration session for `target` using the supplied backends, registry, and
    /// backup store.
    pub fn begin_with(
        target: &str,
        hid_backend: &'a dyn HidBackend,
        non_hid_backend: &dyn NonHidBackend,
        registry: &'a VendorRegistry,
        backup_store: &'a dyn BackupStore,
    ) -> Result<Self, SessionError> {
        Self::begin_inner(
            target,
            RefOrOwned::Borrowed(hid_backend),
            non_hid_backend,
            RefOrOwned::Borrowed(registry),
            RefOrOwned::Borrowed(backup_store),
        )
    }

    fn begin_inner(
        target: &str,
        hid_backend: RefOrOwned<'a, dyn HidBackend + 'a>,
        non_hid_backend: &dyn NonHidBackend,
        registry: RefOrOwned<'a, VendorRegistry>,
        backup_store: RefOrOwned<'a, dyn BackupStore + 'a>,
    ) -> Result<Self, SessionError> {
        let entry = resolve_writable_hid_entry(target, &*hid_backend, non_hid_backend, &registry)?;
        let captured = registry.capture_snapshot(&entry.device, &entry.group, &*hid_backend)?;
        Ok(Self {
            entry,
            details: captured.details,
            initial_snapshot: captured.snapshot,
            buttons: captured.buttons,
            pending: Vec::new(),
            committed: false,
            last_backup_path: None,
            hid_backend,
            registry,
            backup_store,
        })
    }

    /// Returns the resolved logical HID device for this session.
    pub fn device(&self) -> &HidDevice {
        &self.entry.device
    }

    /// Returns the capabilities captured when this session began.
    pub fn capabilities(&self) -> &[DeviceCapability] {
        &self.details.capabilities
    }

    /// Returns the button descriptors captured when this session began.
    pub fn buttons(&self) -> &[ButtonInfo] {
        &self.buttons
    }

    /// Returns the initial device snapshot captured when this session began.
    pub fn initial_snapshot(&self) -> &DeviceSnapshot {
        &self.initial_snapshot
    }

    /// Returns the validated pending configuration changes queued for commit.
    pub fn pending_changes(&self) -> &[ConfigChange] {
        &self.pending
    }

    /// Validates `change` against captured capabilities/buttons and queues it, replacing any
    /// earlier pending change with the same logical key.
    pub fn apply(&mut self, change: ConfigChange) -> Result<(), SessionError> {
        if self.committed {
            return Err(SessionError::AlreadyCommitted);
        }
        validate_change(
            &change,
            &self.details.capabilities,
            &self.buttons,
            self.details.telemetry.lighting.as_ref(),
        )?;
        if let Some(existing) = self
            .pending
            .iter_mut()
            .find(|c| same_change_key(c, &change))
        {
            *existing = change;
        } else {
            self.pending.push(change);
        }
        Ok(())
    }

    /// Persists the initial snapshot to the backup store strictly before writing pending changes
    /// to hardware, automatically rolling back on write errors.
    ///
    /// On [`SessionError::CommitRolledBack`], the initial snapshot was restored cleanly and the
    /// session remains uncommitted (safe to discard or retry). On
    /// [`SessionError::CommitRollbackFailed`], hardware may be partially modified: the session is
    /// marked committed with its backup path recorded so `apply()` and `commit()` return
    /// [`SessionError::AlreadyCommitted`] and [`ConfigSession::rollback`] retries restoring the
    /// initial snapshot.
    pub fn commit(&mut self) -> Result<CommitReport, SessionError> {
        if self.committed {
            return Err(SessionError::AlreadyCommitted);
        }
        if self.pending.is_empty() {
            return Err(SessionError::NoPendingChanges);
        }

        let backup_path = self.backup_store.save(&self.initial_snapshot)?;
        match self.registry.apply_changes(
            &self.entry.device,
            &self.entry.group,
            &self.pending,
            &*self.hid_backend,
        ) {
            Ok(mut notes) => {
                let applied_changes = std::mem::take(&mut self.pending);
                self.committed = true;
                self.last_backup_path = Some(backup_path.clone());
                append_onboard_notes(
                    &mut notes,
                    self.initial_snapshot.structured.profile_mode,
                    &applied_changes,
                );
                Ok(CommitReport {
                    device_id: self.entry.device.id.clone(),
                    backup_path,
                    applied_changes,
                    notes,
                })
            }
            Err(err) => {
                let rollback_res = self.registry.restore_snapshot(
                    &self.entry.device,
                    &self.entry.group,
                    &self.initial_snapshot,
                    &*self.hid_backend,
                );
                match rollback_res {
                    Ok(_) => Err(SessionError::CommitRolledBack {
                        cause: err.to_string(),
                        backup_path,
                    }),
                    Err(rb_err) => {
                        self.committed = true;
                        self.last_backup_path = Some(backup_path.clone());
                        Err(SessionError::CommitRollbackFailed {
                            cause: err.to_string(),
                            rollback_cause: rb_err.to_string(),
                            backup_path,
                        })
                    }
                }
            }
        }
    }

    /// Discards pending changes before commit, or restores the initial snapshot after commit.
    pub fn rollback(&mut self) -> Result<RollbackOutcome, SessionError> {
        if !self.committed {
            let count = self.pending.len();
            self.pending.clear();
            return Ok(RollbackOutcome::DiscardedPending { count });
        }

        self.registry.restore_snapshot(
            &self.entry.device,
            &self.entry.group,
            &self.initial_snapshot,
            &*self.hid_backend,
        )?;
        self.committed = false;
        Ok(RollbackOutcome::RestoredSnapshot {
            backup_path: self.last_backup_path.clone(),
        })
    }
}

pub(super) fn resolve_writable_hid_entry(
    target: &str,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
) -> Result<DiscoveredHidEntry, SessionError> {
    let target = target.trim();
    if target.is_empty() {
        return Err(InspectError::NotFound {
            target: String::new(),
        }
        .into());
    }

    let discovered = discover_devices_with_groups(hid_backend, non_hid_backend, registry)
        .map_err(InspectError::from)?;
    match resolve_target(target, discovered)? {
        ResolvedTarget::NonHid(dev) => Err(SessionError::ReadOnlyDevice { id: dev.id }),
        ResolvedTarget::Hid(entry) => {
            if !matches!(entry.device.protocol, DeviceProtocol::Vendor { .. }) {
                if entry.device.warning == Some(ProbeWarning::PermissionDenied) {
                    return Err(SessionError::Transport(TransportError::PermissionDenied));
                }
                return Err(SessionError::UnsupportedDevice {
                    id: entry.device.id,
                });
            }
            Ok(entry)
        }
    }
}
