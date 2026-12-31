mod fs;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::capabilities::{LightingTelemetry, ProfileMode};

pub use fs::FsBackupStore;
pub(crate) use fs::resolve_state_dir;

/// Schema version written into every [`DeviceSnapshot`] JSON backup.
pub const SNAPSHOT_SCHEMA_VERSION: u32 = 1;

/// Persisted mapping state for a single button inside a [`StructuredSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonMappingState {
    pub cid: u16,
    pub reporting_flags: u8,
    /// Target CID (`0` or `None` means default action / unremapped).
    pub remapped_to: Option<u16>,
}

/// Structured, vendor-agnostic configuration state captured before writes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredSnapshot {
    pub dpi: Option<u16>,
    pub polling_rate_hz: Option<u16>,
    pub active_profile_slot: Option<u8>,
    pub profile_mode: Option<ProfileMode>,
    pub buttons: Vec<ButtonMappingState>,
    #[serde(default)]
    pub lighting: Option<LightingTelemetry>,
}

/// Opaque vendor-specific binary profile blob (reserved for Phase 3B).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VendorBlobSnapshot {
    pub format: String,
    pub crc16_modbus: Option<u16>,
    /// Lowercase hexadecimal encoding of the raw onboard blob.
    pub data_hex: String,
}

/// Complete backup snapshot stored on disk before any hardware write.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceSnapshot {
    pub schema_version: u32,
    pub device_id: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub manufacturer: String,
    pub model: String,
    /// UTC timestamp formatted as `YYYY-MM-DDTHH:MM:SS.mmmZ`.
    pub captured_at: String,
    pub structured: StructuredSnapshot,
    pub vendor_blob: Option<VendorBlobSnapshot>,
}

/// Slot category for a stored configuration backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackupKind {
    Latest,
    Baseline,
    Custom,
}

/// Source selector passed to [`crate::session::restore_device_config_with`] and
/// [`crate::session::restore_device_config`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreSource<'a> {
    Latest,
    Baseline,
    Path(&'a Path),
}

/// Metadata for a backup file returned by [`BackupStore::list`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupEntry {
    pub kind: BackupKind,
    pub path: PathBuf,
    pub device_id: String,
    pub captured_at: String,
    pub schema_version: u32,
}

/// Errors returned while reading, writing, or locating configuration backups.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackupError {
    #[error("unable to determine backup directory: neither XDG_STATE_HOME nor HOME is set")]
    UnavailableRoot,
    #[error("backup not found for device '{device_id}'")]
    NotFound { device_id: String },
    #[error("invalid backup file '{}': {reason}", path.display())]
    InvalidFormat { path: PathBuf, reason: String },
    #[error("backup I/O error at '{}': {message}", path.display())]
    Io { path: PathBuf, message: String },
}

/// Persistence abstraction for storing and loading [`DeviceSnapshot`] backups.
pub trait BackupStore: Send + Sync {
    fn save(&self, snapshot: &DeviceSnapshot) -> Result<PathBuf, BackupError>;
    fn load(&self, path: &Path) -> Result<DeviceSnapshot, BackupError>;
    fn latest(&self, device_id: &str) -> Result<BackupEntry, BackupError>;
    fn baseline(&self, device_id: &str) -> Result<BackupEntry, BackupError> {
        self.list(device_id)?
            .into_iter()
            .find(|entry| entry.kind == BackupKind::Baseline)
            .ok_or_else(|| BackupError::NotFound {
                device_id: device_id.to_string(),
            })
    }
    fn list(&self, device_id: &str) -> Result<Vec<BackupEntry>, BackupError>;
}

/// In-memory [`BackupStore`] for stateless daemon validation and tests.
#[derive(Debug, Default)]
pub struct MemoryBackupStore {
    snapshots: Mutex<HashMap<PathBuf, DeviceSnapshot>>,
}

impl MemoryBackupStore {
    /// Creates an empty in-memory backup store.
    pub fn new() -> Self {
        Self::default()
    }
}

impl BackupStore for MemoryBackupStore {
    fn save(&self, snapshot: &DeviceSnapshot) -> Result<PathBuf, BackupError> {
        let path = PathBuf::from(format!("/memory/{}/latest.json", snapshot.device_id));
        let mut guard = self
            .snapshots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.insert(path.clone(), snapshot.clone());
        Ok(path)
    }

    fn load(&self, path: &Path) -> Result<DeviceSnapshot, BackupError> {
        let guard = self
            .snapshots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.get(path).cloned().ok_or_else(|| BackupError::Io {
            path: path.to_path_buf(),
            message: "snapshot not found in memory store".to_string(),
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
        let guard = self
            .snapshots
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut entries: Vec<BackupEntry> = guard
            .iter()
            .filter(|(_, snapshot)| snapshot.device_id == device_id)
            .map(|(path, snapshot)| BackupEntry {
                kind: BackupKind::Latest,
                path: path.clone(),
                device_id: snapshot.device_id.clone(),
                captured_at: snapshot.captured_at.clone(),
                schema_version: snapshot.schema_version,
            })
            .collect();
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(entries)
    }
}

pub(crate) fn format_utc_iso_timestamp(now: SystemTime) -> String {
    let duration = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let total_ms = duration.as_millis();
    let ms = (total_ms % 1000) as u32;
    let total_secs = (total_ms / 1000) as u64;
    let days = (total_secs / 86_400) as i64;
    let secs_of_day = total_secs % 86_400;
    let hour = (secs_of_day / 3600) as u32;
    let minute = ((secs_of_day % 3600) / 60) as u32;
    let second = (secs_of_day % 60) as u32;

    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z")
}

/// Convert days since `1970-01-01` to proleptic Gregorian `(year, month, day)`.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year, m as u32, d as u32)
}

#[cfg(test)]
mod tests;
