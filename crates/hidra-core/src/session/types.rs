use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::backend::TransportError;
use crate::backup::{BackupEntry, BackupError};
use crate::capabilities::{InspectError, LightingEffect, ProfileMode, RgbColor};

/// Typed configuration mutation queued on a `ConfigSession`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConfigChange {
    SetDpi {
        dpi: u16,
    },
    SetPollingRate {
        hz: u16,
    },
    SwitchProfileSlot {
        slot: u8,
    },
    SetProfileMode {
        mode: ProfileMode,
    },
    RemapButton {
        source_cid: u16,
        target_cid: u16,
    },
    ResetButton {
        source_cid: u16,
    },
    SetLighting {
        zone_index: Option<u8>,
        enabled: bool,
        effect: LightingEffect,
        primary_color: Option<RgbColor>,
        secondary_color: Option<RgbColor>,
        brightness: Option<u8>,
        speed: Option<u8>,
    },
    SetLightingSleepOnIdle {
        enabled: bool,
    },
}

/// Read-only descriptor of a device control/button reported by a vendor driver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonInfo {
    /// Vendor control identifier (for HID++ `0x1B04`, the Control ID).
    pub cid: u16,
    /// Optional human-friendly canonical slug (lowercase kebab-case, e.g. `"back"`).
    pub name: Option<String>,
    /// Optional task/action identifier reported by the hardware.
    pub task_id: Option<u16>,
    /// `true` if the firmware allows remapping this control to another control.
    pub remappable: bool,
    /// Control group (`0` means ungrouped / vendor-neutral).
    pub group: u8,
    /// Bitmask of target groups this control may be remapped to (`0` means unrestricted).
    pub group_mask: u8,
    /// Raw vendor reporting flags captured from the device (preserved on restore).
    pub reporting_flags: u8,
    /// Currently mapped target control ID, if remapped (`None` means default action).
    pub remapped_to: Option<u16>,
}

/// Errors returned by configuration sessions, button resolution, and restore operations.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SessionError {
    #[error("device is read-only and cannot be configured: {id}")]
    ReadOnlyDevice { id: String },
    #[error("device does not support configuration writes: {id}")]
    UnsupportedDevice { id: String },
    #[error("button not found: {spec}")]
    ButtonNotFound { spec: String },
    #[error("validation failed: {reason}")]
    ValidationFailed { reason: String },
    #[error("no pending configuration changes to commit")]
    NoPendingChanges,
    #[error("configuration session has already been committed")]
    AlreadyCommitted,
    #[error(
        "backup mismatch: backup targets {backup_vid:04x}:{backup_pid:04x}, device is {device_vid:04x}:{device_pid:04x}"
    )]
    BackupDeviceMismatch {
        backup_vid: u16,
        backup_pid: u16,
        device_vid: u16,
        device_pid: u16,
    },
    #[error(
        "commit failed ({cause}); device state was rolled back (backup: {})",
        backup_path.display()
    )]
    CommitRolledBack { cause: String, backup_path: PathBuf },
    #[error(
        "commit failed ({cause}) and automatic rollback also failed ({rollback_cause}); backup preserved at {}",
        backup_path.display()
    )]
    CommitRollbackFailed {
        cause: String,
        rollback_cause: String,
        backup_path: PathBuf,
    },
    #[error(transparent)]
    Inspect(#[from] InspectError),
    #[error(transparent)]
    Backup(#[from] BackupError),
    #[error(transparent)]
    Transport(#[from] TransportError),
    #[error("device protocol error: {0}")]
    Protocol(String),
}

/// Summary produced after committing pending changes to a device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitReport {
    pub device_id: String,
    pub backup_path: PathBuf,
    pub applied_changes: Vec<ConfigChange>,
    pub notes: Vec<String>,
}

/// Outcome of rolling back a configuration session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RollbackOutcome {
    DiscardedPending { count: usize },
    RestoredSnapshot { backup_path: Option<PathBuf> },
}

/// Summary produced after restoring a device configuration from a backup file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreReport {
    pub device_id: String,
    pub restored_from: PathBuf,
    pub safety_backup_path: PathBuf,
    pub notes: Vec<String>,
}

/// Summary produced after saving the active runtime profile to device onboard memory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardSaveReport {
    pub device_id: String,
    pub slot: u8,
    pub backup_path: PathBuf,
    pub notes: Vec<String>,
}

/// JSON-serializable report for button listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonListReport {
    pub device_id: String,
    pub buttons: Vec<ButtonInfo>,
}

/// JSON-serializable report for backup listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupListReport {
    pub device_id: String,
    pub backups: Vec<BackupEntry>,
}
