use std::borrow::Cow;
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::backend::TransportError;
use crate::capabilities::{InspectError, ProfileMode};

/// Schema version written into every [`DeviceSnapshot`] JSON backup.
pub const SNAPSHOT_SCHEMA_VERSION: u32 = 1;

static TMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Typed configuration mutation queued on a `ConfigSession`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConfigChange {
    SetDpi { dpi: u16 },
    SetPollingRate { hz: u16 },
    SwitchProfileSlot { slot: u8 },
    SetProfileMode { mode: ProfileMode },
    RemapButton { source_cid: u16, target_cid: u16 },
    ResetButton { source_cid: u16 },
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

/// Metadata for a backup file returned by [`BackupStore::list`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupEntry {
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommitReport {
    pub device_id: String,
    pub backup_path: PathBuf,
    pub applied_changes: Vec<ConfigChange>,
    pub notes: Vec<String>,
}

/// Outcome of rolling back a configuration session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum RollbackOutcome {
    DiscardedPending { count: usize },
    RestoredSnapshot { backup_path: Option<PathBuf> },
}

/// Summary produced after restoring a device configuration from a backup file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RestoreReport {
    pub device_id: String,
    pub restored_from: PathBuf,
    pub safety_backup_path: PathBuf,
    pub notes: Vec<String>,
}

/// JSON-serializable report for button listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ButtonListReport {
    pub device_id: String,
    pub buttons: Vec<ButtonInfo>,
}

/// JSON-serializable report for backup listing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BackupListReport {
    pub device_id: String,
    pub backups: Vec<BackupEntry>,
}

/// Resolve a user-supplied button specifier (hex CID, decimal CID, or normalized name slug)
/// against the buttons reported by a device.
pub fn resolve_button_spec(spec: &str, buttons: &[ButtonInfo]) -> Result<u16, SessionError> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(SessionError::ButtonNotFound {
            spec: spec.to_string(),
        });
    }

    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        if !hex.is_empty()
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(cid) = u16::from_str_radix(hex, 16)
            && buttons.iter().any(|b| b.cid == cid)
        {
            return Ok(cid);
        }
        return Err(SessionError::ButtonNotFound {
            spec: spec.to_string(),
        });
    }

    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(cid) = trimmed.parse::<u16>()
            && buttons.iter().any(|b| b.cid == cid)
        {
            return Ok(cid);
        }
        return Err(SessionError::ButtonNotFound {
            spec: spec.to_string(),
        });
    }

    let normalized: String = trimmed
        .chars()
        .map(|c| match c {
            '_' | ' ' => '-',
            _ => c.to_ascii_lowercase(),
        })
        .collect();

    buttons
        .iter()
        .find(|b| b.name.as_deref() == Some(normalized.as_str()))
        .map(|b| b.cid)
        .ok_or_else(|| SessionError::ButtonNotFound {
            spec: spec.to_string(),
        })
}

/// Persistence abstraction for storing and loading [`DeviceSnapshot`] backups.
pub trait BackupStore: Send + Sync {
    fn save(&self, snapshot: &DeviceSnapshot) -> Result<PathBuf, BackupError>;
    fn load(&self, path: &Path) -> Result<DeviceSnapshot, BackupError>;
    fn latest(&self, device_id: &str) -> Result<BackupEntry, BackupError>;
    fn list(&self, device_id: &str) -> Result<Vec<BackupEntry>, BackupError>;
}

/// Filesystem-backed [`BackupStore`] using atomic writes and per-device subdirectories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsBackupStore {
    root: PathBuf,
}

impl FsBackupStore {
    /// Create a backup store rooted at `root`.
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// Return the root directory configured for this store.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve the default backup root directory from `$XDG_STATE_HOME` or `$HOME`.
    pub fn default_root() -> Result<PathBuf, BackupError> {
        resolve_backup_root(
            std::env::var_os("XDG_STATE_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        )
    }

    /// Open a [`FsBackupStore`] at [`FsBackupStore::default_root`].
    pub fn open_default() -> Result<Self, BackupError> {
        Ok(Self::new(Self::default_root()?))
    }
}

impl BackupStore for FsBackupStore {
    fn save(&self, snapshot: &DeviceSnapshot) -> Result<PathBuf, BackupError> {
        let device_dir = self.root.join(sanitize_device_id(&snapshot.device_id));
        std::fs::create_dir_all(&device_dir).map_err(|err| BackupError::Io {
            path: device_dir.clone(),
            message: err.to_string(),
        })?;

        let (stem, iso) = format_utc_timestamp_pair(SystemTime::now());
        let to_write: Cow<'_, DeviceSnapshot> = if snapshot.captured_at.is_empty() {
            let mut cloned = snapshot.clone();
            cloned.captured_at = iso;
            Cow::Owned(cloned)
        } else {
            Cow::Borrowed(snapshot)
        };

        let payload =
            serde_json::to_vec_pretty(to_write.as_ref()).map_err(|err| BackupError::Io {
                path: device_dir.clone(),
                message: err.to_string(),
            })?;

        let seq = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = device_dir.join(format!(".tmp-{}-{seq}", std::process::id()));

        let write_result = (|| -> std::io::Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)?;
            file.write_all(&payload)?;
            file.sync_all()?;
            Ok(())
        })();

        if let Err(err) = write_result {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(BackupError::Io {
                path: tmp_path,
                message: err.to_string(),
            });
        }

        let publish_result = publish_unique_backup(&tmp_path, &device_dir, &stem);
        let _ = std::fs::remove_file(&tmp_path);
        publish_result
    }

    fn load(&self, path: &Path) -> Result<DeviceSnapshot, BackupError> {
        let bytes = std::fs::read(path).map_err(|err| BackupError::Io {
            path: path.to_path_buf(),
            message: err.to_string(),
        })?;

        let snapshot: DeviceSnapshot =
            serde_json::from_slice(&bytes).map_err(|err| BackupError::InvalidFormat {
                path: path.to_path_buf(),
                reason: err.to_string(),
            })?;

        if snapshot.schema_version != SNAPSHOT_SCHEMA_VERSION {
            return Err(BackupError::InvalidFormat {
                path: path.to_path_buf(),
                reason: format!(
                    "unsupported backup schema version {}; expected {}",
                    snapshot.schema_version, SNAPSHOT_SCHEMA_VERSION
                ),
            });
        }

        Ok(snapshot)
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
        let device_dir = self.root.join(sanitize_device_id(device_id));
        let read_dir = match std::fs::read_dir(&device_dir) {
            Ok(rd) => rd,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => {
                return Err(BackupError::Io {
                    path: device_dir,
                    message: err.to_string(),
                });
            }
        };

        let mut entries = Vec::new();
        for dir_entry in read_dir {
            let dir_entry = dir_entry.map_err(|err| BackupError::Io {
                path: device_dir.clone(),
                message: err.to_string(),
            })?;
            let path = dir_entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('.'))
            {
                continue;
            }

            match self.load(&path) {
                Ok(snapshot) => entries.push(BackupEntry {
                    path,
                    device_id: snapshot.device_id,
                    captured_at: snapshot.captured_at,
                    schema_version: snapshot.schema_version,
                }),
                Err(BackupError::InvalidFormat { .. }) => continue,
                Err(err) => return Err(err),
            }
        }

        entries.sort_by_key(|entry| std::cmp::Reverse(backup_sort_key(&entry.path)));
        Ok(entries)
    }
}

fn publish_unique_backup(
    tmp_path: &Path,
    device_dir: &Path,
    stem: &str,
) -> Result<PathBuf, BackupError> {
    for suffix in 0u32..10_000 {
        let file_name = if suffix == 0 {
            format!("{stem}.json")
        } else {
            format!("{stem}-{suffix:02}.json")
        };
        let candidate = device_dir.join(file_name);
        match std::fs::hard_link(tmp_path, &candidate) {
            Ok(()) => return Ok(candidate),
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(BackupError::Io {
                    path: candidate,
                    message: err.to_string(),
                });
            }
        }
    }
    Err(BackupError::Io {
        path: device_dir.to_path_buf(),
        message: format!("exhausted unique backup filenames for timestamp {stem}"),
    })
}

fn backup_sort_key(path: &Path) -> (String, u32) {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    if let Some((prefix, suffix)) = stem.rsplit_once('-')
        && prefix.ends_with('Z')
        && !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_digit())
        && let Ok(seq) = suffix.parse::<u32>()
    {
        return (prefix.to_string(), seq);
    }
    (stem.to_string(), 0)
}

pub(crate) fn format_utc_timestamp_pair(now: SystemTime) -> (String, String) {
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
    let stem = format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}{ms:03}Z");
    let iso = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z");
    (stem, iso)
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

fn sanitize_device_id(id: &str) -> String {
    let sanitized: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if sanitized.is_empty() {
        "device".to_string()
    } else {
        sanitized
    }
}

fn resolve_backup_root(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Result<PathBuf, BackupError> {
    if let Some(xdg) = xdg.filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(xdg).join("hidra").join("backups"));
    }
    if let Some(home) = home.filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(home)
            .join(".local")
            .join("state")
            .join("hidra")
            .join("backups"));
    }
    Err(BackupError::UnavailableRoot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn temp_test_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "hidra_session_test_{name}_{}_{}",
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_snapshot(device_id: &str, captured_at: &str) -> DeviceSnapshot {
        DeviceSnapshot {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            device_id: device_id.to_string(),
            vendor_id: 0x046d,
            product_id: 0xc547,
            manufacturer: "Logitech".to_string(),
            model: "PRO X SUPERLIGHT 2".to_string(),
            captured_at: captured_at.to_string(),
            structured: StructuredSnapshot {
                dpi: Some(1600),
                polling_rate_hz: Some(1000),
                active_profile_slot: Some(1),
                profile_mode: Some(ProfileMode::Onboard),
                buttons: vec![ButtonMappingState {
                    cid: 0x0053,
                    reporting_flags: 0x20,
                    remapped_to: None,
                }],
            },
            vendor_blob: None,
        }
    }

    #[test]
    fn device_snapshot_round_trips_structured_and_vendor_blob_json() {
        let mut with_blob = sample_snapshot("046d:c547@3-2.3:1", "2026-12-19T13:40:12.481Z");
        with_blob.vendor_blob = Some(VendorBlobSnapshot {
            format: "8bitdo-ultimate-2.4g-v1".to_string(),
            crc16_modbus: Some(0x4B37),
            data_hex: "deadbeef".to_string(),
        });

        let json_str = serde_json::to_string_pretty(&with_blob).unwrap();
        let decoded: DeviceSnapshot = serde_json::from_str(&json_str).unwrap();
        assert_eq!(decoded, with_blob);

        let without_blob = sample_snapshot("046d:c547@3-2.3:1", "2026-12-19T13:40:12.481Z");
        let value = serde_json::to_value(&without_blob).unwrap();
        assert!(value["vendor_blob"].is_null());
        let decoded_without: DeviceSnapshot = serde_json::from_value(value).unwrap();
        assert_eq!(decoded_without, without_blob);
    }

    #[test]
    fn resolve_button_spec_accepts_hex_decimal_normalized_slug_and_rejects_missing() {
        let buttons = vec![
            ButtonInfo {
                cid: 0x0050,
                name: Some("left-click".to_string()),
                task_id: None,
                remappable: true,
                group: 1,
                group_mask: 1,
                reporting_flags: 0,
                remapped_to: None,
            },
            ButtonInfo {
                cid: 0x0053,
                name: Some("back".to_string()),
                task_id: None,
                remappable: true,
                group: 1,
                group_mask: 1,
                reporting_flags: 0,
                remapped_to: None,
            },
            ButtonInfo {
                cid: 0x0099,
                name: None,
                task_id: None,
                remappable: false,
                group: 0,
                group_mask: 0,
                reporting_flags: 0,
                remapped_to: None,
            },
        ];

        assert_eq!(resolve_button_spec("0x0053", &buttons), Ok(0x0053));
        assert_eq!(resolve_button_spec("0X53", &buttons), Ok(0x0053));
        assert_eq!(resolve_button_spec("83", &buttons), Ok(0x0053));
        assert_eq!(resolve_button_spec("back", &buttons), Ok(0x0053));
        assert_eq!(resolve_button_spec("LEFT_CLICK", &buttons), Ok(0x0050));
        assert_eq!(resolve_button_spec(" left click ", &buttons), Ok(0x0050));
        assert_eq!(resolve_button_spec("0x0099", &buttons), Ok(0x0099));

        assert_eq!(
            resolve_button_spec("0x9999", &buttons),
            Err(SessionError::ButtonNotFound {
                spec: "0x9999".to_string()
            })
        );
        assert_eq!(
            resolve_button_spec("9999", &buttons),
            Err(SessionError::ButtonNotFound {
                spec: "9999".to_string()
            })
        );
        assert_eq!(
            resolve_button_spec("missing", &buttons),
            Err(SessionError::ButtonNotFound {
                spec: "missing".to_string()
            })
        );
        assert_eq!(
            resolve_button_spec("", &buttons),
            Err(SessionError::ButtonNotFound {
                spec: String::new()
            })
        );
    }

    #[test]
    fn fs_backup_store_sanitizes_ids_handles_collisions_and_lists_newest_first() {
        assert_eq!(sanitize_device_id("046d:c547@3-2.3:1"), "046d_c547_3-2.3_1");

        let root = temp_test_dir("collisions");
        let store = FsBackupStore::new(root.clone());
        let device_id = "046d:c547@3-2.3:1";

        assert_eq!(store.list(device_id), Ok(vec![]));
        assert_eq!(
            store.latest(device_id),
            Err(BackupError::NotFound {
                device_id: device_id.to_string()
            })
        );

        let mut s1 = sample_snapshot(device_id, "");
        s1.structured.dpi = Some(800);
        let mut s2 = sample_snapshot(device_id, "");
        s2.structured.dpi = Some(1600);
        let mut s3 = sample_snapshot(device_id, "");
        s3.structured.dpi = Some(3200);

        let p1 = store.save(&s1).unwrap();
        let p2 = store.save(&s2).unwrap();
        let p3 = store.save(&s3).unwrap();

        assert_ne!(p1, p2);
        assert_ne!(p2, p3);
        assert_ne!(p1, p3);

        let device_dir = root.join("046d_c547_3-2.3_1");
        let entries: Vec<_> = std::fs::read_dir(&device_dir)
            .unwrap()
            .map(|r| r.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries.len(), 3);
        assert!(entries.iter().all(|name| name.ends_with(".json")));
        assert!(!entries.iter().any(|name| name.starts_with(".tmp-")));

        let listed = store.list(device_id).unwrap();
        assert_eq!(listed.len(), 3);
        assert_eq!(listed[0].path, p3);
        assert_eq!(listed[1].path, p2);
        assert_eq!(listed[2].path, p1);
        assert_eq!(store.latest(device_id).unwrap(), listed[0]);

        let loaded = store.load(&p2).unwrap();
        assert_eq!(loaded.structured.dpi, Some(1600));
        assert!(!loaded.captured_at.is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fs_backup_store_rejects_corrupted_json_and_wrong_schema_version() {
        let root = temp_test_dir("invalid");
        let store = FsBackupStore::new(root.clone());
        let device_id = "046d:c547@3-2.3:1";

        let valid = sample_snapshot(device_id, "2026-12-19T13:40:12.481Z");
        let valid_path = store.save(&valid).unwrap();

        let device_dir = valid_path.parent().unwrap();
        let bad_json_path = device_dir.join("20261219T134013000Z.json");
        std::fs::write(&bad_json_path, "{not json").unwrap();

        let mut bad_schema = sample_snapshot(device_id, "2026-12-19T13:40:14.000Z");
        bad_schema.schema_version = 2;
        let bad_schema_path = device_dir.join("20261219T134014000Z.json");
        std::fs::write(
            &bad_schema_path,
            serde_json::to_string_pretty(&bad_schema).unwrap(),
        )
        .unwrap();

        assert!(matches!(
            store.load(&bad_json_path),
            Err(BackupError::InvalidFormat { .. })
        ));
        assert!(matches!(
            store.load(&bad_schema_path),
            Err(BackupError::InvalidFormat { .. })
        ));

        let listed = store.list(device_id).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].path, valid_path);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fs_backup_store_default_root_prefers_xdg_then_home_then_errors() {
        assert_eq!(
            resolve_backup_root(Some(OsStr::new("/xdg")), Some(OsStr::new("/home/u"))),
            Ok(PathBuf::from("/xdg/hidra/backups"))
        );
        assert_eq!(
            resolve_backup_root(Some(OsStr::new("")), Some(OsStr::new("/home/u"))),
            Ok(PathBuf::from("/home/u/.local/state/hidra/backups"))
        );
        assert_eq!(
            resolve_backup_root(None, Some(OsStr::new("/home/u"))),
            Ok(PathBuf::from("/home/u/.local/state/hidra/backups"))
        );
        assert_eq!(
            resolve_backup_root(None, None),
            Err(BackupError::UnavailableRoot)
        );
    }

    #[test]
    fn formats_utc_timestamp_pair_for_epoch_and_known_date() {
        assert_eq!(
            format_utc_timestamp_pair(UNIX_EPOCH),
            (
                "19700101T000000000Z".to_string(),
                "1970-01-01T00:00:00.000Z".to_string()
            )
        );
        assert_eq!(
            format_utc_timestamp_pair(UNIX_EPOCH + Duration::from_millis(1_797_687_612_481)),
            (
                "20261219T134012481Z".to_string(),
                "2026-12-19T13:40:12.481Z".to_string()
            )
        );
    }

    #[test]
    fn fs_backup_store_orders_same_millisecond_collision_suffixes_newest_first() {
        let root = temp_test_dir("same_ms");
        let store = FsBackupStore::new(root.clone());
        let device_id = "046d:c547@3-2.3:1";
        let device_dir = root.join(sanitize_device_id(device_id));
        std::fs::create_dir_all(&device_dir).unwrap();

        let snap = sample_snapshot(device_id, "2026-12-19T13:40:12.481Z");
        let payload = serde_json::to_string_pretty(&snap).unwrap();
        let base = device_dir.join("20261219T134012481Z.json");
        let s1 = device_dir.join("20261219T134012481Z-01.json");
        let s2 = device_dir.join("20261219T134012481Z-02.json");
        std::fs::write(&base, &payload).unwrap();
        std::fs::write(&s1, &payload).unwrap();
        std::fs::write(&s2, &payload).unwrap();

        let listed = store.list(device_id).unwrap();
        assert_eq!(listed.len(), 3);
        assert_eq!(listed[0].path, s2);
        assert_eq!(listed[1].path, s1);
        assert_eq!(listed[2].path, base);

        let _ = std::fs::remove_dir_all(&root);
    }
}
