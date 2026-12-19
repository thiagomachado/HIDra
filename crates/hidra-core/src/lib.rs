pub mod backend;
pub mod backup;
pub mod capabilities;
pub mod discovery;
pub mod grouping;
pub mod inspect;
pub mod model;
pub mod session;
#[cfg(test)]
pub(crate) mod test_support;
pub mod vendor;

pub use backup::{
    BackupEntry, BackupError, BackupKind, BackupStore, ButtonMappingState, DeviceSnapshot,
    FsBackupStore, RestoreSource, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot, VendorBlobSnapshot,
};
pub use capabilities::{DeviceCapability, DeviceInspection, DeviceTelemetry, InspectError};
pub use discovery::discover_devices;
pub use inspect::{inspect_device, inspect_device_with, inspect_device_with_backends};
pub use model::DiscoveryResult;
pub use session::{
    BackupListReport, ButtonInfo, ButtonListReport, CommitReport, ConfigChange, ConfigSession,
    RestoreReport, RollbackOutcome, SessionError, list_device_backups, list_device_backups_with,
    list_device_buttons, list_device_buttons_with, resolve_button_spec, restore_device_config,
    restore_device_config_with, run_device_changes, run_device_changes_with,
};
