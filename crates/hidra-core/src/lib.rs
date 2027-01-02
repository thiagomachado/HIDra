pub mod backend;
pub mod backup;
pub mod capabilities;
pub mod device_config;
pub mod discovery;
pub mod fs_util;
pub mod grouping;
pub mod inspect;
pub mod model;
pub mod session;
#[cfg(test)]
pub(crate) mod test_support;
pub mod vendor;

pub use backup::{
    BackupEntry, BackupError, BackupKind, BackupStore, ButtonMappingState, DeviceSnapshot,
    FsBackupStore, MemoryBackupStore, RestoreSource, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot,
    VendorBlobSnapshot,
};
pub use capabilities::{
    DeviceCapability, DeviceEvent, DeviceInspection, DeviceTelemetry, DpiStageConfig, InspectError,
};
pub use device_config::{
    DEVICE_CONFIG_SCHEMA_VERSION, DeviceConfigEntry, DeviceConfigError, DeviceConfigFile,
    DeviceConfigStore, FsDeviceConfigStore, MemoryDeviceConfigStore, is_concrete_category,
};
pub use discovery::{discover_devices, discover_devices_with_config};
pub use inspect::{inspect_device, inspect_device_with, inspect_device_with_backends};
pub use model::DiscoveryResult;
pub use session::{
    BackupListReport, ButtonInfo, ButtonListReport, CapturedDeviceSnapshot, CommitReport,
    ConfigChange, ConfigSession, OnboardSaveReport, RestoreReport, RestoreSnapshotResult,
    RollbackOutcome, SessionError, capture_device_snapshot_with, list_device_backups,
    list_device_backups_with, list_device_buttons, list_device_buttons_with,
    open_device_event_stream_with, resolve_button_spec, restore_device_config,
    restore_device_config_with, restore_device_snapshot_with, run_device_changes,
    run_device_changes_with, save_device_onboard_profile_with,
};
pub use vendor::{DeviceEventStream, EventSubscription};
