use hidra_core::backend::{HidBackend, HidapiBackend, NonHidBackend, default_non_hid_backend};
use hidra_core::vendor::VendorRegistry;
use hidra_core::{
    ButtonListReport, CapturedDeviceSnapshot, ConfigChange, DeviceConfigFile, DeviceInspection,
    DeviceSnapshot, DiscoveryResult, DpiStageConfig, MemoryBackupStore, MemoryDeviceConfigStore,
    capture_device_snapshot_with, discover_devices_with_config, inspect_device_with,
    list_device_buttons_with, restore_device_snapshot_with, run_device_changes_with,
    save_device_onboard_profile_with,
};

use crate::protocol::{
    ApplyChangesOutcome, IpcError, OnboardSavedOutcome, PROTOCOL_VERSION, RestoreSnapshotOutcome,
};

/// Daemon or local service version metadata returned by [`HidraService::ping`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PongInfo {
    pub daemon_version: String,
    pub protocol_version: u32,
}

/// Discovery result and optional updated device config returned by [`HidraService::discover`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoverOutcome {
    pub result: DiscoveryResult,
    pub updated_config: Option<DeviceConfigFile>,
}

/// Transport-agnostic service interface for all HIDra hardware operations.
///
/// Implemented by [`LocalHidraService`] (direct in-process `hidra-core` calls),
/// [`LocalHidraServiceRef`] (borrowed backends for unit tests), and
/// [`crate::UnixSocketClient`] (UNIX domain socket client to `hidrad`).
pub trait HidraService {
    fn ping(&self) -> Result<PongInfo, IpcError>;

    fn discover(
        &self,
        device_config: Option<DeviceConfigFile>,
    ) -> Result<DiscoverOutcome, IpcError>;

    fn inspect(&self, target: &str) -> Result<DeviceInspection, IpcError>;

    fn list_buttons(&self, target: &str) -> Result<ButtonListReport, IpcError>;

    fn capture_snapshot(
        &self,
        target: &str,
        validate_changes: Option<&[ConfigChange]>,
    ) -> Result<CapturedDeviceSnapshot, IpcError>;

    fn apply_changes(
        &self,
        target: &str,
        changes: &[ConfigChange],
    ) -> Result<ApplyChangesOutcome, IpcError>;

    fn restore_snapshot(
        &self,
        target: &str,
        snapshot: &DeviceSnapshot,
    ) -> Result<RestoreSnapshotOutcome, IpcError>;

    fn save_to_onboard(
        &self,
        target: &str,
        _slot: Option<u8>,
        _dpi_stages: Option<&DpiStageConfig>,
    ) -> Result<OnboardSavedOutcome, IpcError> {
        Err(IpcError::UnsupportedDevice {
            id: target.to_string(),
        })
    }
}

enum LocalBackendSource {
    Platform,
    Custom {
        hid: Box<dyn HidBackend + Send + Sync>,
        non_hid: Box<dyn NonHidBackend + Send + Sync>,
    },
}

/// In-process [`HidraService`] implementation backed directly by `hidra-core`.
///
/// When created with [`LocalHidraService::new`], platform backends are instantiated per
/// operation so this type remains `Send + Sync` and safe for background worker threads.
pub struct LocalHidraService {
    backends: LocalBackendSource,
}

impl Default for LocalHidraService {
    fn default() -> Self {
        Self::new()
    }
}

impl LocalHidraService {
    /// Creates a local service that opens the platform HID and non-HID backends on demand.
    pub fn new() -> Self {
        Self {
            backends: LocalBackendSource::Platform,
        }
    }

    /// Creates a local service backed by caller-supplied `Send + Sync` backends (for tests).
    pub fn with_backends(
        hid_backend: Box<dyn HidBackend + Send + Sync>,
        non_hid_backend: Box<dyn NonHidBackend + Send + Sync>,
    ) -> Self {
        Self {
            backends: LocalBackendSource::Custom {
                hid: hid_backend,
                non_hid: non_hid_backend,
            },
        }
    }

    fn with_resolved_backends<T>(
        &self,
        f: impl FnOnce(&dyn HidBackend, &dyn NonHidBackend) -> Result<T, IpcError>,
    ) -> Result<T, IpcError> {
        match &self.backends {
            LocalBackendSource::Platform => {
                let hid_backend = HidapiBackend::new()?;
                let non_hid_backend = default_non_hid_backend();
                f(&hid_backend, non_hid_backend.as_ref())
            }
            LocalBackendSource::Custom { hid, non_hid } => f(hid.as_ref(), non_hid.as_ref()),
        }
    }
}

impl HidraService for LocalHidraService {
    fn ping(&self) -> Result<PongInfo, IpcError> {
        Ok(local_pong())
    }

    fn discover(
        &self,
        device_config: Option<DeviceConfigFile>,
    ) -> Result<DiscoverOutcome, IpcError> {
        self.with_resolved_backends(|hid, non_hid| execute_discover(device_config, hid, non_hid))
    }

    fn inspect(&self, target: &str) -> Result<DeviceInspection, IpcError> {
        self.with_resolved_backends(|hid, non_hid| execute_inspect(target, hid, non_hid))
    }

    fn list_buttons(&self, target: &str) -> Result<ButtonListReport, IpcError> {
        self.with_resolved_backends(|hid, non_hid| execute_list_buttons(target, hid, non_hid))
    }

    fn capture_snapshot(
        &self,
        target: &str,
        validate_changes: Option<&[ConfigChange]>,
    ) -> Result<CapturedDeviceSnapshot, IpcError> {
        self.with_resolved_backends(|hid, non_hid| {
            execute_capture_snapshot(target, validate_changes, hid, non_hid)
        })
    }

    fn apply_changes(
        &self,
        target: &str,
        changes: &[ConfigChange],
    ) -> Result<ApplyChangesOutcome, IpcError> {
        self.with_resolved_backends(|hid, non_hid| {
            execute_apply_changes(target, changes, hid, non_hid)
        })
    }

    fn restore_snapshot(
        &self,
        target: &str,
        snapshot: &DeviceSnapshot,
    ) -> Result<RestoreSnapshotOutcome, IpcError> {
        self.with_resolved_backends(|hid, non_hid| {
            execute_restore_snapshot(target, snapshot, hid, non_hid)
        })
    }

    fn save_to_onboard(
        &self,
        target: &str,
        slot: Option<u8>,
        dpi_stages: Option<&DpiStageConfig>,
    ) -> Result<OnboardSavedOutcome, IpcError> {
        self.with_resolved_backends(|hid, non_hid| {
            execute_save_to_onboard(target, slot, dpi_stages, hid, non_hid)
        })
    }
}

/// Borrowed in-process [`HidraService`] adapter over `&dyn HidBackend` and `&dyn NonHidBackend`.
///
/// Useful for tests where mock backends are stack-allocated and do not implement `Send + Sync`.
pub struct LocalHidraServiceRef<'a> {
    hid_backend: &'a dyn HidBackend,
    non_hid_backend: &'a dyn NonHidBackend,
}

impl<'a> LocalHidraServiceRef<'a> {
    /// Wraps borrowed HID and non-HID backends in a [`HidraService`] adapter.
    pub fn new(hid_backend: &'a dyn HidBackend, non_hid_backend: &'a dyn NonHidBackend) -> Self {
        Self {
            hid_backend,
            non_hid_backend,
        }
    }
}

impl HidraService for LocalHidraServiceRef<'_> {
    fn ping(&self) -> Result<PongInfo, IpcError> {
        Ok(local_pong())
    }

    fn discover(
        &self,
        device_config: Option<DeviceConfigFile>,
    ) -> Result<DiscoverOutcome, IpcError> {
        execute_discover(device_config, self.hid_backend, self.non_hid_backend)
    }

    fn inspect(&self, target: &str) -> Result<DeviceInspection, IpcError> {
        execute_inspect(target, self.hid_backend, self.non_hid_backend)
    }

    fn list_buttons(&self, target: &str) -> Result<ButtonListReport, IpcError> {
        execute_list_buttons(target, self.hid_backend, self.non_hid_backend)
    }

    fn capture_snapshot(
        &self,
        target: &str,
        validate_changes: Option<&[ConfigChange]>,
    ) -> Result<CapturedDeviceSnapshot, IpcError> {
        execute_capture_snapshot(
            target,
            validate_changes,
            self.hid_backend,
            self.non_hid_backend,
        )
    }

    fn apply_changes(
        &self,
        target: &str,
        changes: &[ConfigChange],
    ) -> Result<ApplyChangesOutcome, IpcError> {
        execute_apply_changes(target, changes, self.hid_backend, self.non_hid_backend)
    }

    fn restore_snapshot(
        &self,
        target: &str,
        snapshot: &DeviceSnapshot,
    ) -> Result<RestoreSnapshotOutcome, IpcError> {
        execute_restore_snapshot(target, snapshot, self.hid_backend, self.non_hid_backend)
    }

    fn save_to_onboard(
        &self,
        target: &str,
        slot: Option<u8>,
        dpi_stages: Option<&DpiStageConfig>,
    ) -> Result<OnboardSavedOutcome, IpcError> {
        execute_save_to_onboard(
            target,
            slot,
            dpi_stages,
            self.hid_backend,
            self.non_hid_backend,
        )
    }
}

fn local_pong() -> PongInfo {
    PongInfo {
        daemon_version: env!("CARGO_PKG_VERSION").to_string(),
        protocol_version: PROTOCOL_VERSION,
    }
}

fn execute_discover(
    device_config: Option<DeviceConfigFile>,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
) -> Result<DiscoverOutcome, IpcError> {
    let registry = VendorRegistry::default();
    let config_store = MemoryDeviceConfigStore::new(device_config);
    let result =
        discover_devices_with_config(hid_backend, non_hid_backend, &registry, &config_store)?;
    Ok(DiscoverOutcome {
        result,
        updated_config: config_store.into_updated(),
    })
}

fn execute_inspect(
    target: &str,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
) -> Result<DeviceInspection, IpcError> {
    let registry = VendorRegistry::default();
    Ok(inspect_device_with(
        target,
        hid_backend,
        non_hid_backend,
        &registry,
    )?)
}

fn execute_list_buttons(
    target: &str,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
) -> Result<ButtonListReport, IpcError> {
    let registry = VendorRegistry::default();
    Ok(list_device_buttons_with(
        target,
        hid_backend,
        non_hid_backend,
        &registry,
    )?)
}

fn execute_capture_snapshot(
    target: &str,
    validate_changes: Option<&[ConfigChange]>,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
) -> Result<CapturedDeviceSnapshot, IpcError> {
    let registry = VendorRegistry::default();
    Ok(capture_device_snapshot_with(
        target,
        validate_changes,
        hid_backend,
        non_hid_backend,
        &registry,
    )?)
}

fn execute_apply_changes(
    target: &str,
    changes: &[ConfigChange],
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
) -> Result<ApplyChangesOutcome, IpcError> {
    let registry = VendorRegistry::default();
    let backup_store = MemoryBackupStore::new();
    let report = run_device_changes_with(
        target,
        changes,
        hid_backend,
        non_hid_backend,
        &registry,
        &backup_store,
    )?;
    Ok(ApplyChangesOutcome {
        device_id: report.device_id,
        applied_changes: report.applied_changes,
        notes: report.notes,
    })
}

fn execute_restore_snapshot(
    target: &str,
    snapshot: &DeviceSnapshot,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
) -> Result<RestoreSnapshotOutcome, IpcError> {
    let registry = VendorRegistry::default();
    let result =
        restore_device_snapshot_with(target, snapshot, hid_backend, non_hid_backend, &registry)?;
    Ok(RestoreSnapshotOutcome {
        device_id: result.device_id,
        notes: result.notes,
    })
}

fn execute_save_to_onboard(
    target: &str,
    slot: Option<u8>,
    dpi_stages: Option<&DpiStageConfig>,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
) -> Result<OnboardSavedOutcome, IpcError> {
    let registry = VendorRegistry::default();
    let backup_store = MemoryBackupStore::new();
    let report = save_device_onboard_profile_with(
        target,
        slot,
        dpi_stages,
        hid_backend,
        non_hid_backend,
        &registry,
        &backup_store,
    )?;
    Ok(OnboardSavedOutcome {
        device_id: report.device_id,
        slot: report.slot,
        notes: report.notes,
    })
}
