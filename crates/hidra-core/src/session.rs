use std::borrow::Cow;
use std::ffi::OsStr;
use std::io::Write;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::backend::{
    HidBackend, HidapiBackend, NonHidBackend, TransportError, default_non_hid_backend,
};
use crate::capabilities::{DeviceCapability, InspectError, InspectionDetails, ProfileMode};
use crate::discovery::{DiscoveredHidEntry, discover_devices_with_groups};
use crate::inspect::{ResolvedTarget, resolve_target};
use crate::model::{DeviceProtocol, HidDevice, ProbeWarning};
use crate::vendor::VendorRegistry;

/// Schema version written into every [`DeviceSnapshot`] JSON backup.
pub const SNAPSHOT_SCHEMA_VERSION: u32 = 1;

const ONBOARD_RUNTIME_NOTE: &str = "Device is in Onboard mode; runtime DPI/polling-rate changes are volatile and may reset when switching profiles or power-cycling.";
const ONBOARD_BUTTON_NOTE: &str = "Device is in Onboard mode; button remapping may be ignored until Host mode is active (run 'hidra profile mode <id> host').";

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

/// Slot category for a stored configuration backup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BackupKind {
    Latest,
    Baseline,
    Custom,
}

/// Source selector passed to [`restore_device_config_with`] and [`restore_device_config`].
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

const BASELINE_FILENAME: &str = "baseline.json";
const LATEST_FILENAME: &str = "latest.json";

/// Filesystem-backed [`BackupStore`] keeping at most two compact JSON snapshots per device:
/// an immutable `baseline.json` (first write) and an atomically replaced `latest.json`.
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

fn snapshots_state_eq(a: &DeviceSnapshot, b: &DeviceSnapshot) -> bool {
    a.vendor_id == b.vendor_id
        && a.product_id == b.product_id
        && a.structured == b.structured
        && a.vendor_blob == b.vendor_blob
}

fn write_temp_file(device_dir: &Path, payload: &[u8]) -> Result<PathBuf, BackupError> {
    let seq = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = device_dir.join(format!(".tmp-{}-{seq}", std::process::id()));

    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(payload)?;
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

    Ok(tmp_path)
}

impl BackupStore for FsBackupStore {
    fn save(&self, snapshot: &DeviceSnapshot) -> Result<PathBuf, BackupError> {
        let device_dir = self.root.join(sanitize_device_id(&snapshot.device_id));
        std::fs::create_dir_all(&device_dir).map_err(|err| BackupError::Io {
            path: device_dir.clone(),
            message: err.to_string(),
        })?;

        let baseline_path = device_dir.join(BASELINE_FILENAME);
        let latest_path = device_dir.join(LATEST_FILENAME);

        let to_write: Cow<'_, DeviceSnapshot> = if snapshot.captured_at.is_empty() {
            let mut cloned = snapshot.clone();
            cloned.captured_at = format_utc_iso_timestamp(SystemTime::now());
            Cow::Owned(cloned)
        } else {
            Cow::Borrowed(snapshot)
        };

        // Skip redundant writes when both slots exist and the device state is unchanged.
        if baseline_path.is_file()
            && latest_path.is_file()
            && let Ok(existing) = self.load(&latest_path)
            && snapshots_state_eq(&existing, to_write.as_ref())
        {
            return Ok(latest_path);
        }

        let payload = serde_json::to_vec(to_write.as_ref()).map_err(|err| BackupError::Io {
            path: device_dir.clone(),
            message: err.to_string(),
        })?;

        // Write baseline on an independent inode so in-place corruption cannot affect both slots.
        if !baseline_path.exists() {
            let baseline_tmp = write_temp_file(&device_dir, &payload)?;
            let link_res = std::fs::hard_link(&baseline_tmp, &baseline_path);
            let _ = std::fs::remove_file(&baseline_tmp);
            if let Err(err) = link_res
                && err.kind() != std::io::ErrorKind::AlreadyExists
            {
                return Err(BackupError::Io {
                    path: baseline_path,
                    message: err.to_string(),
                });
            }
        }

        let latest_tmp = write_temp_file(&device_dir, &payload)?;
        if let Err(err) = std::fs::rename(&latest_tmp, &latest_path) {
            let _ = std::fs::remove_file(&latest_tmp);
            return Err(BackupError::Io {
                path: latest_path,
                message: err.to_string(),
            });
        }

        Ok(latest_path)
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
        let entries = self.list(device_id)?;
        entries
            .iter()
            .find(|entry| entry.kind == BackupKind::Latest)
            .cloned()
            .or_else(|| entries.into_iter().next())
            .ok_or_else(|| BackupError::NotFound {
                device_id: device_id.to_string(),
            })
    }

    fn list(&self, device_id: &str) -> Result<Vec<BackupEntry>, BackupError> {
        let device_dir = self.root.join(sanitize_device_id(device_id));
        if !device_dir.exists() {
            return Ok(Vec::new());
        }

        let slots = [
            (BackupKind::Latest, device_dir.join(LATEST_FILENAME)),
            (BackupKind::Baseline, device_dir.join(BASELINE_FILENAME)),
        ];

        let mut entries = Vec::new();
        for (kind, path) in slots {
            if !path.exists() || path.is_dir() {
                continue;
            }
            match self.load(&path) {
                Ok(snapshot) => entries.push(BackupEntry {
                    kind,
                    path,
                    device_id: snapshot.device_id,
                    captured_at: snapshot.captured_at,
                    schema_version: snapshot.schema_version,
                }),
                Err(BackupError::InvalidFormat { .. }) => continue,
                Err(err) => return Err(err),
            }
        }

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
    if sanitized.is_empty() || matches!(sanitized.as_str(), "." | "..") {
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
        validate_change(&change, &self.details.capabilities, &self.buttons)?;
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

fn resolve_writable_hid_entry(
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

fn validate_change(
    change: &ConfigChange,
    capabilities: &[DeviceCapability],
    buttons: &[ButtonInfo],
) -> Result<(), SessionError> {
    match change {
        ConfigChange::SetDpi { dpi } => {
            let Some(DeviceCapability::Dpi {
                min,
                max,
                step,
                presets,
            }) = capabilities
                .iter()
                .find(|cap| matches!(cap, DeviceCapability::Dpi { .. }))
            else {
                return Err(SessionError::ValidationFailed {
                    reason: "device does not support DPI configuration".to_string(),
                });
            };
            if *dpi == 0 {
                return Err(SessionError::ValidationFailed {
                    reason: "DPI value must be greater than 0".to_string(),
                });
            }
            if !presets.is_empty() {
                if !presets.contains(dpi) {
                    return Err(SessionError::ValidationFailed {
                        reason: format!("DPI {dpi} is not one of supported presets: {presets:?}"),
                    });
                }
                return Ok(());
            }
            if let Some(min_dpi) = min
                && dpi < min_dpi
            {
                return Err(SessionError::ValidationFailed {
                    reason: format!("DPI {dpi} is below minimum {min_dpi}"),
                });
            }
            if let Some(max_dpi) = max
                && dpi > max_dpi
            {
                return Err(SessionError::ValidationFailed {
                    reason: format!("DPI {dpi} exceeds maximum {max_dpi}"),
                });
            }
            if let Some(step_dpi) = step
                && *step_dpi > 0
            {
                let base = min.unwrap_or(0);
                if !(dpi - base).is_multiple_of(*step_dpi) {
                    return Err(SessionError::ValidationFailed {
                        reason: format!(
                            "DPI {dpi} is not aligned to step {step_dpi} from base {base}"
                        ),
                    });
                }
            }
            Ok(())
        }
        ConfigChange::SetPollingRate { hz } => {
            let Some(DeviceCapability::PollingRate { supported_hz }) = capabilities
                .iter()
                .find(|cap| matches!(cap, DeviceCapability::PollingRate { .. }))
            else {
                return Err(SessionError::ValidationFailed {
                    reason: "device does not support polling rate configuration".to_string(),
                });
            };
            if supported_hz.is_empty() || !supported_hz.contains(hz) {
                return Err(SessionError::ValidationFailed {
                    reason: format!(
                        "polling rate {hz} Hz is not supported (available: {supported_hz:?})"
                    ),
                });
            }
            Ok(())
        }
        ConfigChange::SwitchProfileSlot { slot } => {
            let Some(DeviceCapability::OnboardProfiles { slot_count }) = capabilities
                .iter()
                .find(|cap| matches!(cap, DeviceCapability::OnboardProfiles { .. }))
            else {
                return Err(SessionError::ValidationFailed {
                    reason: "device does not support onboard profile slots".to_string(),
                });
            };
            if *slot == 0 {
                return Err(SessionError::ValidationFailed {
                    reason: "profile slot must be at least 1".to_string(),
                });
            }
            if let Some(count) = slot_count
                && slot > count
            {
                return Err(SessionError::ValidationFailed {
                    reason: format!("profile slot {slot} exceeds available slot count {count}"),
                });
            }
            Ok(())
        }
        ConfigChange::SetProfileMode { mode } => {
            if !capabilities
                .iter()
                .any(|cap| matches!(cap, DeviceCapability::OnboardProfiles { .. }))
            {
                return Err(SessionError::ValidationFailed {
                    reason: "device does not support onboard profile mode switching".to_string(),
                });
            }
            match mode {
                ProfileMode::Onboard | ProfileMode::Host => Ok(()),
                ProfileMode::Unknown(raw) => Err(SessionError::ValidationFailed {
                    reason: format!("unsupported profile mode: Unknown({raw})"),
                }),
            }
        }
        ConfigChange::RemapButton {
            source_cid,
            target_cid,
        } => {
            ensure_button_mapping_capability(capabilities)?;
            if *target_cid == 0 {
                return Err(SessionError::ValidationFailed {
                    reason: "target button CID cannot be 0".to_string(),
                });
            }
            let source = find_remappable_source(*source_cid, buttons)?;
            let Some(target) = buttons.iter().find(|b| b.cid == *target_cid) else {
                return Err(SessionError::ValidationFailed {
                    reason: format!("target button 0x{target_cid:04x} was not found on device"),
                });
            };
            if source.group_mask != 0 && target.group != 0 {
                let allowed =
                    target.group <= 8 && (source.group_mask & (1u8 << (target.group - 1))) != 0;
                if !allowed {
                    return Err(SessionError::ValidationFailed {
                        reason: format!(
                            "button 0x{source_cid:04x} (group_mask=0x{:02x}) cannot be remapped to target 0x{target_cid:04x} (group={})",
                            source.group_mask, target.group
                        ),
                    });
                }
            }
            Ok(())
        }
        ConfigChange::ResetButton { source_cid } => {
            ensure_button_mapping_capability(capabilities)?;
            find_remappable_source(*source_cid, buttons)?;
            Ok(())
        }
    }
}

fn ensure_button_mapping_capability(capabilities: &[DeviceCapability]) -> Result<(), SessionError> {
    if capabilities
        .iter()
        .any(|cap| matches!(cap, DeviceCapability::ButtonMapping))
    {
        Ok(())
    } else {
        Err(SessionError::ValidationFailed {
            reason: "device does not support button mapping".to_string(),
        })
    }
}

fn find_remappable_source(
    source_cid: u16,
    buttons: &[ButtonInfo],
) -> Result<&ButtonInfo, SessionError> {
    let Some(source) = buttons.iter().find(|b| b.cid == source_cid) else {
        return Err(SessionError::ValidationFailed {
            reason: format!("source button 0x{source_cid:04x} was not found on device"),
        });
    };
    if !source.remappable {
        return Err(SessionError::ValidationFailed {
            reason: format!("button 0x{source_cid:04x} is not remappable"),
        });
    }
    Ok(source)
}

fn same_change_key(a: &ConfigChange, b: &ConfigChange) -> bool {
    match (a, b) {
        (ConfigChange::SetDpi { .. }, ConfigChange::SetDpi { .. })
        | (ConfigChange::SetPollingRate { .. }, ConfigChange::SetPollingRate { .. })
        | (ConfigChange::SwitchProfileSlot { .. }, ConfigChange::SwitchProfileSlot { .. })
        | (ConfigChange::SetProfileMode { .. }, ConfigChange::SetProfileMode { .. }) => true,
        (
            ConfigChange::RemapButton { source_cid: a, .. }
            | ConfigChange::ResetButton { source_cid: a },
            ConfigChange::RemapButton { source_cid: b, .. }
            | ConfigChange::ResetButton { source_cid: b },
        ) => a == b,
        _ => false,
    }
}

fn append_onboard_notes(
    notes: &mut Vec<String>,
    initial_mode: Option<ProfileMode>,
    changes: &[ConfigChange],
) {
    if initial_mode != Some(ProfileMode::Onboard) {
        return;
    }
    let switching_to_host = changes.iter().any(|c| {
        matches!(
            c,
            ConfigChange::SetProfileMode {
                mode: ProfileMode::Host
            }
        )
    });
    if switching_to_host {
        return;
    }
    if changes.iter().any(|c| {
        matches!(
            c,
            ConfigChange::SetDpi { .. } | ConfigChange::SetPollingRate { .. }
        )
    }) {
        notes.push(ONBOARD_RUNTIME_NOTE.to_string());
    }
    if changes.iter().any(|c| {
        matches!(
            c,
            ConfigChange::RemapButton { .. } | ConfigChange::ResetButton { .. }
        )
    }) {
        notes.push(ONBOARD_BUTTON_NOTE.to_string());
    }
}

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

#[cfg(test)]
mod tests;
