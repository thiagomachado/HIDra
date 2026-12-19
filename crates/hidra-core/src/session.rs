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
    fn fs_backup_store_keeps_only_baseline_and_latest_compact_json_and_skips_identical_writes() {
        assert_eq!(sanitize_device_id("046d:c547@3-2.3:1"), "046d_c547_3-2.3_1");

        let root = temp_test_dir("bounded_slots");
        let store = FsBackupStore::new(root.clone());
        let device_id = "046d:c547@3-2.3:1";

        assert_eq!(store.list(device_id), Ok(vec![]));
        assert_eq!(
            store.latest(device_id),
            Err(BackupError::NotFound {
                device_id: device_id.to_string()
            })
        );
        assert_eq!(
            store.baseline(device_id),
            Err(BackupError::NotFound {
                device_id: device_id.to_string()
            })
        );

        let mut first = sample_snapshot(device_id, "2026-12-19T13:00:00.000Z");
        first.structured.dpi = Some(800);
        let first_path = store.save(&first).unwrap();

        let device_dir = root.join("046d_c547_3-2.3_1");
        let baseline_path = device_dir.join(BASELINE_FILENAME);
        let latest_path = device_dir.join(LATEST_FILENAME);
        assert_eq!(first_path, latest_path);
        assert!(baseline_path.is_file());
        assert!(latest_path.is_file());

        // Saving identical state (even with a newer timestamp) skips rewriting latest.json
        let mut duplicate = sample_snapshot(device_id, "2026-12-19T13:01:00.000Z");
        duplicate.structured.dpi = Some(800);
        assert_eq!(store.save(&duplicate).unwrap(), latest_path);
        assert_eq!(
            store.load(&latest_path).unwrap().captured_at,
            "2026-12-19T13:00:00.000Z"
        );

        // Saving 9 more distinct states keeps strictly 2 files: immutable baseline + updated latest
        for step in 1u16..=9 {
            let mut snap = sample_snapshot(device_id, "");
            snap.structured.dpi = Some(800 + step * 100);
            assert_eq!(store.save(&snap).unwrap(), latest_path);
        }

        let mut entries: Vec<_> = std::fs::read_dir(&device_dir)
            .unwrap()
            .map(|r| r.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        entries.sort();
        assert_eq!(entries, vec!["baseline.json", "latest.json"]);

        // Stored JSON is compact (no pretty newlines)
        let raw_latest = std::fs::read_to_string(&latest_path).unwrap();
        assert!(!raw_latest.contains('\n'));

        let listed = store.list(device_id).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].kind, BackupKind::Latest);
        assert_eq!(listed[0].path, latest_path);
        assert_eq!(listed[1].kind, BackupKind::Baseline);
        assert_eq!(listed[1].path, baseline_path);

        assert_eq!(store.latest(device_id).unwrap(), listed[0]);
        assert_eq!(store.baseline(device_id).unwrap(), listed[1]);
        assert_eq!(
            store.load(&baseline_path).unwrap().structured.dpi,
            Some(800)
        );
        assert_eq!(store.load(&latest_path).unwrap().structured.dpi, Some(1700));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fs_backup_store_normalizes_dot_device_ids_and_skips_slot_directories() {
        assert_eq!(sanitize_device_id("."), "device");
        assert_eq!(sanitize_device_id(".."), "device");

        let root = temp_test_dir("dot_and_dir");
        let store = FsBackupStore::new(root.clone());

        let snap = sample_snapshot("..", "2026-12-19T13:40:12.481Z");
        let saved_path = store.save(&snap).unwrap();
        let expected_dir = root.join("device");
        assert_eq!(saved_path.parent(), Some(expected_dir.as_path()));
        assert!(saved_path.starts_with(&root));

        let baseline_path = expected_dir.join(BASELINE_FILENAME);
        std::fs::remove_file(&baseline_path).unwrap();
        std::fs::create_dir_all(&baseline_path).unwrap();

        let listed = store.list("..").unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].kind, BackupKind::Latest);
        assert_eq!(listed[0].path, saved_path);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fs_backup_store_rejects_corrupted_json_and_wrong_schema_version() {
        let root = temp_test_dir("invalid");
        let store = FsBackupStore::new(root.clone());
        let device_id = "046d:c547@3-2.3:1";

        let valid = sample_snapshot(device_id, "2026-12-19T13:40:12.481Z");
        let latest_path = store.save(&valid).unwrap();
        let device_dir = latest_path.parent().unwrap();
        let baseline_path = device_dir.join(BASELINE_FILENAME);

        std::fs::write(&baseline_path, "{not json").unwrap();
        assert!(matches!(
            store.load(&baseline_path),
            Err(BackupError::InvalidFormat { .. })
        ));
        let listed = store.list(device_id).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].kind, BackupKind::Latest);
        assert_eq!(listed[0].path, latest_path);

        let mut bad_schema = sample_snapshot(device_id, "2026-12-19T13:40:14.000Z");
        bad_schema.schema_version = 2;
        std::fs::write(&latest_path, serde_json::to_vec(&bad_schema).unwrap()).unwrap();
        assert!(matches!(
            store.load(&latest_path),
            Err(BackupError::InvalidFormat { .. })
        ));
        assert!(store.list(device_id).unwrap().is_empty());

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
    fn formats_utc_iso_timestamp_for_epoch_and_known_date() {
        assert_eq!(
            format_utc_iso_timestamp(UNIX_EPOCH),
            "1970-01-01T00:00:00.000Z"
        );
        assert_eq!(
            format_utc_iso_timestamp(UNIX_EPOCH + Duration::from_millis(1_797_687_612_481)),
            "2026-12-19T13:40:12.481Z"
        );
    }

    #[test]
    fn fs_backup_store_falls_back_to_baseline_when_latest_is_missing() {
        let root = temp_test_dir("baseline_fallback");
        let store = FsBackupStore::new(root.clone());
        let device_id = "046d:c547@3-2.3:1";

        let snap = sample_snapshot(device_id, "2026-12-19T13:00:00.000Z");
        let latest_path = store.save(&snap).unwrap();
        let baseline_path = latest_path.parent().unwrap().join(BASELINE_FILENAME);
        std::fs::remove_file(&latest_path).unwrap();

        let fallback = store.latest(device_id).unwrap();
        assert_eq!(fallback.kind, BackupKind::Baseline);
        assert_eq!(fallback.path, baseline_path);

        let _ = std::fs::remove_dir_all(&root);
    }

    mod session_orchestration {
        use super::*;
        use crate::backend::{DiscoveryError, HidBackend, HidTransport, NonHidBackend};
        use crate::capabilities::{DeviceCapability, DeviceTelemetry, InspectionDetails};
        use crate::model::{
            DeviceProtocol, DeviceType, HidDevice, HidInterfaceInfo, PhysicalDeviceGroup,
            ProbeWarning, UsbNonHidInfo,
        };
        use crate::vendor::{VendorDriver, VendorRegistry, VendorSessionSnapshot};
        use std::sync::{Arc, Mutex};

        const VENDOR_ID: u16 = 0x1234;
        const PRODUCT_ID: u16 = 0x5678;
        const DEVICE_ID: &str = "1234:5678@usb-1";

        #[derive(Clone)]
        struct RecordingBackupStore {
            events: Arc<Mutex<Vec<String>>>,
            saved: Arc<Mutex<Vec<(PathBuf, DeviceSnapshot)>>>,
            save_error: Option<BackupError>,
        }

        impl RecordingBackupStore {
            fn new(events: Arc<Mutex<Vec<String>>>) -> Self {
                Self {
                    events,
                    saved: Arc::new(Mutex::new(Vec::new())),
                    save_error: None,
                }
            }

            fn with_save_error(events: Arc<Mutex<Vec<String>>>, err: BackupError) -> Self {
                Self {
                    events,
                    saved: Arc::new(Mutex::new(Vec::new())),
                    save_error: Some(err),
                }
            }

            fn seed(&self, path: PathBuf, snapshot: DeviceSnapshot) {
                self.saved.lock().unwrap().push((path, snapshot));
            }
        }

        impl BackupStore for RecordingBackupStore {
            fn save(&self, snapshot: &DeviceSnapshot) -> Result<PathBuf, BackupError> {
                self.events.lock().unwrap().push("backup.save".to_string());
                if let Some(err) = &self.save_error {
                    return Err(err.clone());
                }
                let mut saved = self.saved.lock().unwrap();
                let path = PathBuf::from(format!("/backups/snap-{}.json", saved.len() + 1));
                saved.push((path.clone(), snapshot.clone()));
                Ok(path)
            }

            fn load(&self, path: &Path) -> Result<DeviceSnapshot, BackupError> {
                self.saved
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|(p, _)| p == path)
                    .map(|(_, s)| s.clone())
                    .ok_or_else(|| BackupError::Io {
                        path: path.to_path_buf(),
                        message: "not found".to_string(),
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
                let saved = self.saved.lock().unwrap();
                let matching: Vec<_> = saved
                    .iter()
                    .rev()
                    .filter(|(_, s)| s.device_id == device_id)
                    .collect();
                let count = matching.len();
                Ok(matching
                    .into_iter()
                    .enumerate()
                    .map(|(idx, (p, s))| BackupEntry {
                        kind: if idx == 0 {
                            BackupKind::Latest
                        } else if idx + 1 == count {
                            BackupKind::Baseline
                        } else {
                            BackupKind::Custom
                        },
                        path: p.clone(),
                        device_id: s.device_id.clone(),
                        captured_at: s.captured_at.clone(),
                        schema_version: s.schema_version,
                    })
                    .collect())
            }
        }

        struct FakeWriteDriver {
            events: Arc<Mutex<Vec<String>>>,
            capabilities: Vec<DeviceCapability>,
            buttons: Vec<ButtonInfo>,
            profile_mode: Option<ProfileMode>,
            apply_error: Option<SessionError>,
            restore_error: Arc<Mutex<Option<SessionError>>>,
            restored_snapshots: Arc<Mutex<Vec<DeviceSnapshot>>>,
            applied_batches: Arc<Mutex<Vec<Vec<ConfigChange>>>>,
        }

        impl FakeWriteDriver {
            fn new(events: Arc<Mutex<Vec<String>>>) -> Self {
                Self {
                    events,
                    capabilities: vec![
                        DeviceCapability::Dpi {
                            min: Some(100),
                            max: Some(32000),
                            step: Some(50),
                            presets: vec![],
                        },
                        DeviceCapability::PollingRate {
                            supported_hz: vec![125, 250, 500, 1000],
                        },
                        DeviceCapability::OnboardProfiles {
                            slot_count: Some(5),
                        },
                        DeviceCapability::ButtonMapping,
                    ],
                    buttons: vec![
                        ButtonInfo {
                            cid: 0x0050,
                            name: Some("left-click".to_string()),
                            task_id: None,
                            remappable: false,
                            group: 1,
                            group_mask: 0x01,
                            reporting_flags: 0,
                            remapped_to: None,
                        },
                        ButtonInfo {
                            cid: 0x0053,
                            name: Some("back".to_string()),
                            task_id: None,
                            remappable: true,
                            group: 2,
                            group_mask: 0x03, // groups 1 and 2
                            reporting_flags: 0x10,
                            remapped_to: None,
                        },
                        ButtonInfo {
                            cid: 0x0056,
                            name: Some("forward".to_string()),
                            task_id: None,
                            remappable: true,
                            group: 2,
                            group_mask: 0x02, // group 2 only
                            reporting_flags: 0x20,
                            remapped_to: None,
                        },
                        ButtonInfo {
                            cid: 0x0099,
                            name: Some("dpi-switch".to_string()),
                            task_id: None,
                            remappable: true,
                            group: 3,
                            group_mask: 0x04,
                            reporting_flags: 0,
                            remapped_to: None,
                        },
                        ButtonInfo {
                            cid: 0x00aa,
                            name: Some("ungrouped".to_string()),
                            task_id: None,
                            remappable: true,
                            group: 0,
                            group_mask: 0,
                            reporting_flags: 0,
                            remapped_to: None,
                        },
                    ],
                    profile_mode: Some(ProfileMode::Host),
                    apply_error: None,
                    restore_error: Arc::new(Mutex::new(None)),
                    restored_snapshots: Arc::new(Mutex::new(Vec::new())),
                    applied_batches: Arc::new(Mutex::new(Vec::new())),
                }
            }
        }

        impl VendorDriver for FakeWriteDriver {
            fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
                group.vendor_id == VENDOR_ID && group.product_id == PRODUCT_ID
            }

            fn probe(
                &self,
                _group: &PhysicalDeviceGroup,
                _backend: &dyn HidBackend,
            ) -> Option<Vec<HidDevice>> {
                Some(vec![HidDevice {
                    id: String::new(),
                    manufacturer: "Acme".to_string(),
                    model: "Pro Mouse".to_string(),
                    vendor_id: VENDOR_ID,
                    product_id: PRODUCT_ID,
                    protocol: DeviceProtocol::Vendor {
                        name: "FakeProto".to_string(),
                        version: Some("1.0".to_string()),
                    },
                    device_type: Some(DeviceType::Mouse),
                    slot: None,
                    path: "/dev/hidraw0".to_string(),
                    warning: None,
                }])
            }

            fn list_buttons(
                &self,
                _device: &HidDevice,
                _group: &PhysicalDeviceGroup,
                _backend: &dyn HidBackend,
            ) -> Result<Vec<ButtonInfo>, SessionError> {
                self.events.lock().unwrap().push("list_buttons".to_string());
                Ok(self.buttons.clone())
            }

            fn capture_snapshot(
                &self,
                device: &HidDevice,
                _group: &PhysicalDeviceGroup,
                _backend: &dyn HidBackend,
            ) -> Result<VendorSessionSnapshot, SessionError> {
                self.events.lock().unwrap().push("capture".to_string());
                Ok(VendorSessionSnapshot {
                    details: InspectionDetails {
                        capabilities: self.capabilities.clone(),
                        telemetry: DeviceTelemetry::default(),
                        warnings: vec![],
                    },
                    snapshot: DeviceSnapshot {
                        schema_version: SNAPSHOT_SCHEMA_VERSION,
                        device_id: device.id.clone(),
                        vendor_id: device.vendor_id,
                        product_id: device.product_id,
                        manufacturer: device.manufacturer.clone(),
                        model: device.model.clone(),
                        captured_at: "2026-12-19T14:00:00.000Z".to_string(),
                        structured: StructuredSnapshot {
                            dpi: Some(800),
                            polling_rate_hz: Some(1000),
                            active_profile_slot: Some(1),
                            profile_mode: self.profile_mode,
                            buttons: vec![ButtonMappingState {
                                cid: 0x0056,
                                reporting_flags: 0x20,
                                remapped_to: None,
                            }],
                        },
                        vendor_blob: None,
                    },
                    buttons: self.buttons.clone(),
                })
            }

            fn apply_changes(
                &self,
                _device: &HidDevice,
                _group: &PhysicalDeviceGroup,
                changes: &[ConfigChange],
                _backend: &dyn HidBackend,
            ) -> Result<Vec<String>, SessionError> {
                self.events
                    .lock()
                    .unwrap()
                    .push("apply_changes".to_string());
                self.applied_batches.lock().unwrap().push(changes.to_vec());
                if let Some(err) = &self.apply_error {
                    return Err(err.clone());
                }
                Ok(vec![])
            }

            fn restore_snapshot(
                &self,
                _device: &HidDevice,
                _group: &PhysicalDeviceGroup,
                snapshot: &DeviceSnapshot,
                _backend: &dyn HidBackend,
            ) -> Result<Vec<String>, SessionError> {
                self.events
                    .lock()
                    .unwrap()
                    .push("restore_snapshot".to_string());
                self.restored_snapshots
                    .lock()
                    .unwrap()
                    .push(snapshot.clone());
                if let Some(err) = self.restore_error.lock().unwrap().as_ref() {
                    return Err(err.clone());
                }
                Ok(vec![])
            }
        }

        struct StubHidBackend {
            interfaces: Vec<HidInterfaceInfo>,
            keys: Vec<(String, String)>,
            open_error: Option<TransportError>,
        }

        impl StubHidBackend {
            fn single_vendor_device() -> Self {
                Self {
                    interfaces: vec![HidInterfaceInfo {
                        path: "/dev/hidraw0".to_string(),
                        vendor_id: VENDOR_ID,
                        product_id: PRODUCT_ID,
                        serial_number: None,
                        manufacturer: Some("Acme".to_string()),
                        product: Some("Pro Mouse".to_string()),
                        usage_page: 0xff00,
                        usage: 0x0001,
                        interface_number: 0,
                    }],
                    keys: vec![("/dev/hidraw0".to_string(), "usb-1".to_string())],
                    open_error: None,
                }
            }

            fn empty() -> Self {
                Self {
                    interfaces: vec![],
                    keys: vec![],
                    open_error: None,
                }
            }
        }

        impl HidBackend for StubHidBackend {
            fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
                Ok(self.interfaces.clone())
            }

            fn physical_key(&self, iface: &HidInterfaceInfo) -> Option<String> {
                self.keys
                    .iter()
                    .find(|(path, _)| path == &iface.path)
                    .map(|(_, key)| key.clone())
            }

            fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
                if let Some(err) = &self.open_error {
                    return Err(err.clone());
                }
                Err(TransportError::Io("unexpected open".to_string()))
            }
        }

        struct StubNonHidBackend(Vec<UsbNonHidInfo>);

        impl NonHidBackend for StubNonHidBackend {
            fn enumerate(&self) -> Result<Vec<UsbNonHidInfo>, DiscoveryError> {
                Ok(self.0.clone())
            }
        }

        #[test]
        fn validates_all_config_change_variants_and_deduplicates_pending() {
            let hid = StubHidBackend::single_vendor_device();
            let non_hid = StubNonHidBackend(vec![]);
            let events = Arc::new(Mutex::new(Vec::new()));

            // Range-mode DPI, polling rate, profile slot/mode, buttons, and deduplication
            let driver = FakeWriteDriver::new(events.clone());
            let registry = VendorRegistry::new(vec![Box::new(driver)]);
            let store = RecordingBackupStore::new(events.clone());
            let mut session =
                ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &registry, &store).unwrap();

            assert_eq!(session.device().id, DEVICE_ID);
            assert_eq!(session.buttons().len(), 5);
            assert_eq!(session.initial_snapshot().device_id, DEVICE_ID);
            assert!(session.pending_changes().is_empty());

            for bad_dpi in [0, 50, 32050, 125] {
                assert!(matches!(
                    session.apply(ConfigChange::SetDpi { dpi: bad_dpi }),
                    Err(SessionError::ValidationFailed { .. })
                ));
            }
            for good_dpi in [100, 150, 32000] {
                assert!(
                    session
                        .apply(ConfigChange::SetDpi { dpi: good_dpi })
                        .is_ok()
                );
            }

            assert!(matches!(
                session.apply(ConfigChange::SetPollingRate { hz: 2000 }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(
                session
                    .apply(ConfigChange::SetPollingRate { hz: 500 })
                    .is_ok()
            );

            assert!(matches!(
                session.apply(ConfigChange::SwitchProfileSlot { slot: 0 }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(matches!(
                session.apply(ConfigChange::SwitchProfileSlot { slot: 6 }),
                Err(SessionError::ValidationFailed { .. })
            ));
            for slot in 1..=5 {
                assert!(
                    session
                        .apply(ConfigChange::SwitchProfileSlot { slot })
                        .is_ok()
                );
            }

            assert!(matches!(
                session.apply(ConfigChange::SetProfileMode {
                    mode: ProfileMode::Unknown(9)
                }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(
                session
                    .apply(ConfigChange::SetProfileMode {
                        mode: ProfileMode::Onboard
                    })
                    .is_ok()
            );
            assert!(
                session
                    .apply(ConfigChange::SetProfileMode {
                        mode: ProfileMode::Host
                    })
                    .is_ok()
            );

            // RemapButton validation
            assert!(matches!(
                session.apply(ConfigChange::RemapButton {
                    source_cid: 0x0053,
                    target_cid: 0
                }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(matches!(
                session.apply(ConfigChange::RemapButton {
                    source_cid: 0xbeef,
                    target_cid: 0x0053
                }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(matches!(
                session.apply(ConfigChange::RemapButton {
                    source_cid: 0x0050, // non-remappable
                    target_cid: 0x0053
                }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(matches!(
                session.apply(ConfigChange::RemapButton {
                    source_cid: 0x0053,
                    target_cid: 0xbeef
                }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(matches!(
                session.apply(ConfigChange::RemapButton {
                    source_cid: 0x0056, // group_mask 0x02 (group 2 only)
                    target_cid: 0x0099  // group 3
                }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(
                session
                    .apply(ConfigChange::RemapButton {
                        source_cid: 0x0056, // group_mask 0x02
                        target_cid: 0x00aa  // group 0 (ungrouped -> allowed)
                    })
                    .is_ok()
            );
            assert!(
                session
                    .apply(ConfigChange::RemapButton {
                        source_cid: 0x0056,
                        target_cid: 0x0053
                    })
                    .is_ok()
            );

            // ResetButton validation
            assert!(matches!(
                session.apply(ConfigChange::ResetButton { source_cid: 0xbeef }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(matches!(
                session.apply(ConfigChange::ResetButton { source_cid: 0x0050 }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(
                session
                    .apply(ConfigChange::ResetButton { source_cid: 0x0056 })
                    .is_ok()
            );

            // Deduplication check: RemapButton(0x0056) was replaced by ResetButton(0x0056)
            assert_eq!(
                session.pending_changes(),
                &[
                    ConfigChange::SetDpi { dpi: 32000 },
                    ConfigChange::SetPollingRate { hz: 500 },
                    ConfigChange::SwitchProfileSlot { slot: 5 },
                    ConfigChange::SetProfileMode {
                        mode: ProfileMode::Host
                    },
                    ConfigChange::ResetButton { source_cid: 0x0056 },
                ]
            );

            // Explicit SetDpi(800) then SetDpi(1600) leaves only [SetDpi(1600)]
            let mut dedup_session =
                ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &registry, &store).unwrap();
            dedup_session
                .apply(ConfigChange::SetDpi { dpi: 800 })
                .unwrap();
            dedup_session
                .apply(ConfigChange::SetDpi { dpi: 1600 })
                .unwrap();
            assert_eq!(
                dedup_session.pending_changes(),
                &[ConfigChange::SetDpi { dpi: 1600 }]
            );

            // Preset-mode DPI and empty supported_hz polling rate
            let mut preset_driver = FakeWriteDriver::new(events.clone());
            preset_driver.capabilities = vec![
                DeviceCapability::Dpi {
                    min: Some(400),
                    max: Some(1600),
                    step: None,
                    presets: vec![400, 800, 1600],
                },
                DeviceCapability::PollingRate {
                    supported_hz: vec![],
                },
            ];
            let preset_registry = VendorRegistry::new(vec![Box::new(preset_driver)]);
            let mut preset_session =
                ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &preset_registry, &store)
                    .unwrap();
            assert!(matches!(
                preset_session.apply(ConfigChange::SetDpi { dpi: 0 }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(matches!(
                preset_session.apply(ConfigChange::SetDpi { dpi: 600 }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(
                preset_session
                    .apply(ConfigChange::SetDpi { dpi: 800 })
                    .is_ok()
            );
            assert!(matches!(
                preset_session.apply(ConfigChange::SetPollingRate { hz: 1000 }),
                Err(SessionError::ValidationFailed { .. })
            ));

            // Missing capabilities reject cleanly
            let mut empty_cap_driver = FakeWriteDriver::new(events.clone());
            empty_cap_driver.capabilities = vec![];
            let empty_registry = VendorRegistry::new(vec![Box::new(empty_cap_driver)]);
            let mut empty_session =
                ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &empty_registry, &store)
                    .unwrap();
            assert!(matches!(
                empty_session.apply(ConfigChange::SetDpi { dpi: 800 }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(matches!(
                empty_session.apply(ConfigChange::SetPollingRate { hz: 1000 }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(matches!(
                empty_session.apply(ConfigChange::SwitchProfileSlot { slot: 1 }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(matches!(
                empty_session.apply(ConfigChange::SetProfileMode {
                    mode: ProfileMode::Host
                }),
                Err(SessionError::ValidationFailed { .. })
            ));
            assert!(matches!(
                empty_session.apply(ConfigChange::ResetButton { source_cid: 0x0053 }),
                Err(SessionError::ValidationFailed { .. })
            ));
        }

        #[test]
        fn commit_saves_backup_strictly_before_write_and_aborts_on_backup_failure() {
            let hid = StubHidBackend::single_vendor_device();
            let non_hid = StubNonHidBackend(vec![]);

            // Normal commit event ordering + empty/double commit errors
            let events = Arc::new(Mutex::new(Vec::new()));
            let registry =
                VendorRegistry::new(vec![Box::new(FakeWriteDriver::new(events.clone()))]);
            let store = RecordingBackupStore::new(events.clone());
            let mut session =
                ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &registry, &store).unwrap();

            assert_eq!(session.commit(), Err(SessionError::NoPendingChanges));

            session.apply(ConfigChange::SetDpi { dpi: 1600 }).unwrap();
            let report = session.commit().unwrap();
            assert_eq!(report.device_id, DEVICE_ID);
            assert_eq!(
                report.applied_changes,
                vec![ConfigChange::SetDpi { dpi: 1600 }]
            );
            assert_eq!(
                *events.lock().unwrap(),
                vec!["capture", "backup.save", "apply_changes"]
            );
            assert_eq!(session.commit(), Err(SessionError::AlreadyCommitted));
            assert_eq!(
                session.apply(ConfigChange::SetDpi { dpi: 800 }),
                Err(SessionError::AlreadyCommitted)
            );

            // Backup failure aborts strictly before apply_changes
            let fail_events = Arc::new(Mutex::new(Vec::new()));
            let fail_registry =
                VendorRegistry::new(vec![Box::new(FakeWriteDriver::new(fail_events.clone()))]);
            let fail_store = RecordingBackupStore::with_save_error(
                fail_events.clone(),
                BackupError::Io {
                    path: PathBuf::from("/backups"),
                    message: "disk full".to_string(),
                },
            );
            let mut fail_session =
                ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &fail_registry, &fail_store)
                    .unwrap();
            fail_session
                .apply(ConfigChange::SetDpi { dpi: 1600 })
                .unwrap();
            assert!(matches!(
                fail_session.commit(),
                Err(SessionError::Backup(BackupError::Io { .. }))
            ));
            assert_eq!(*fail_events.lock().unwrap(), vec!["capture", "backup.save"]);
        }

        #[test]
        fn commit_auto_rolls_back_on_apply_error_and_reports_double_failure() {
            let hid = StubHidBackend::single_vendor_device();
            let non_hid = StubNonHidBackend(vec![]);

            // apply fails, restore succeeds
            let events = Arc::new(Mutex::new(Vec::new()));
            let mut driver = FakeWriteDriver::new(events.clone());
            driver.apply_error = Some(SessionError::Protocol("write rejected".to_string()));
            let registry = VendorRegistry::new(vec![Box::new(driver)]);
            let store = RecordingBackupStore::new(events.clone());
            let mut session =
                ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &registry, &store).unwrap();
            session.apply(ConfigChange::SetDpi { dpi: 1600 }).unwrap();
            match session.commit() {
                Err(SessionError::CommitRolledBack { cause, backup_path }) => {
                    assert!(cause.contains("write rejected"));
                    assert_eq!(backup_path, PathBuf::from("/backups/snap-1.json"));
                }
                other => panic!("expected CommitRolledBack, got {other:?}"),
            }
            assert_eq!(
                *events.lock().unwrap(),
                vec![
                    "capture",
                    "backup.save",
                    "apply_changes",
                    "restore_snapshot"
                ]
            );

            // apply fails, restore also fails
            let double_events = Arc::new(Mutex::new(Vec::new()));
            let mut double_driver = FakeWriteDriver::new(double_events.clone());
            double_driver.apply_error = Some(SessionError::Protocol("write boom".to_string()));
            let double_restore_err = double_driver.restore_error.clone();
            *double_restore_err.lock().unwrap() =
                Some(SessionError::Transport(TransportError::Timeout));
            let double_registry = VendorRegistry::new(vec![Box::new(double_driver)]);
            let double_store = RecordingBackupStore::new(double_events.clone());
            let mut double_session = ConfigSession::begin_with(
                DEVICE_ID,
                &hid,
                &non_hid,
                &double_registry,
                &double_store,
            )
            .unwrap();
            double_session
                .apply(ConfigChange::SetDpi { dpi: 1600 })
                .unwrap();
            match double_session.commit() {
                Err(SessionError::CommitRollbackFailed {
                    cause,
                    rollback_cause,
                    backup_path,
                }) => {
                    assert!(cause.contains("write boom"));
                    assert!(rollback_cause.contains("timeout"));
                    assert_eq!(backup_path, PathBuf::from("/backups/snap-1.json"));
                }
                other => panic!("expected CommitRollbackFailed, got {other:?}"),
            }
            assert_eq!(double_session.commit(), Err(SessionError::AlreadyCommitted));
            assert_eq!(
                double_session.apply(ConfigChange::SetDpi { dpi: 800 }),
                Err(SessionError::AlreadyCommitted)
            );
            *double_restore_err.lock().unwrap() = None;
            assert_eq!(
                double_session.rollback(),
                Ok(RollbackOutcome::RestoredSnapshot {
                    backup_path: Some(PathBuf::from("/backups/snap-1.json"))
                })
            );
            assert_eq!(
                *double_events.lock().unwrap(),
                vec![
                    "capture",
                    "backup.save",
                    "apply_changes",
                    "restore_snapshot",
                    "restore_snapshot"
                ]
            );
        }

        #[test]
        fn rollback_discards_pending_before_commit_and_restores_after_commit() {
            let hid = StubHidBackend::single_vendor_device();
            let non_hid = StubNonHidBackend(vec![]);
            let events = Arc::new(Mutex::new(Vec::new()));
            let driver = FakeWriteDriver::new(events.clone());
            let restored = driver.restored_snapshots.clone();
            let registry = VendorRegistry::new(vec![Box::new(driver)]);
            let store = RecordingBackupStore::new(events.clone());

            let mut session =
                ConfigSession::begin_with(DEVICE_ID, &hid, &non_hid, &registry, &store).unwrap();
            let initial = session.initial_snapshot().clone();
            session.apply(ConfigChange::SetDpi { dpi: 1600 }).unwrap();
            session
                .apply(ConfigChange::SetPollingRate { hz: 500 })
                .unwrap();

            assert_eq!(
                session.rollback(),
                Ok(RollbackOutcome::DiscardedPending { count: 2 })
            );
            assert!(session.pending_changes().is_empty());
            assert!(restored.lock().unwrap().is_empty());

            session.apply(ConfigChange::SetDpi { dpi: 3200 }).unwrap();
            let report = session.commit().unwrap();
            let outcome = session.rollback().unwrap();
            assert_eq!(
                outcome,
                RollbackOutcome::RestoredSnapshot {
                    backup_path: Some(report.backup_path)
                }
            );
            assert_eq!(*restored.lock().unwrap(), vec![initial]);
            // Committed flag cleared so a second rollback does not re-restore hardware
            assert_eq!(
                session.rollback(),
                Ok(RollbackOutcome::DiscardedPending { count: 0 })
            );
            assert_eq!(restored.lock().unwrap().len(), 1);
        }

        #[test]
        fn emits_onboard_advisory_notes_only_when_staying_in_onboard_mode() {
            let hid = StubHidBackend::single_vendor_device();
            let non_hid = StubNonHidBackend(vec![]);
            let events = Arc::new(Mutex::new(Vec::new()));
            let store = RecordingBackupStore::new(events.clone());

            let mut onboard_driver = FakeWriteDriver::new(events.clone());
            onboard_driver.profile_mode = Some(ProfileMode::Onboard);
            let onboard_registry = VendorRegistry::new(vec![Box::new(onboard_driver)]);

            let dpi_report = run_device_changes_with(
                DEVICE_ID,
                &[ConfigChange::SetDpi { dpi: 1600 }],
                &hid,
                &non_hid,
                &onboard_registry,
                &store,
            )
            .unwrap();
            assert_eq!(
                dpi_report.notes,
                vec![
                    "Device is in Onboard mode; runtime DPI/polling-rate changes are volatile and may reset when switching profiles or power-cycling."
                ]
            );

            let remap_report = run_device_changes_with(
                DEVICE_ID,
                &[ConfigChange::RemapButton {
                    source_cid: 0x0056,
                    target_cid: 0x0053,
                }],
                &hid,
                &non_hid,
                &onboard_registry,
                &store,
            )
            .unwrap();
            assert_eq!(
                remap_report.notes,
                vec![
                    "Device is in Onboard mode; button remapping may be ignored until Host mode is active (run 'hidra profile mode <id> host')."
                ]
            );

            let switching_report = run_device_changes_with(
                DEVICE_ID,
                &[
                    ConfigChange::SetProfileMode {
                        mode: ProfileMode::Host,
                    },
                    ConfigChange::RemapButton {
                        source_cid: 0x0056,
                        target_cid: 0x0053,
                    },
                ],
                &hid,
                &non_hid,
                &onboard_registry,
                &store,
            )
            .unwrap();
            assert!(switching_report.notes.is_empty());

            let mut host_driver = FakeWriteDriver::new(events.clone());
            host_driver.profile_mode = Some(ProfileMode::Host);
            let host_registry = VendorRegistry::new(vec![Box::new(host_driver)]);
            let host_report = run_device_changes_with(
                DEVICE_ID,
                &[
                    ConfigChange::SetDpi { dpi: 1600 },
                    ConfigChange::RemapButton {
                        source_cid: 0x0056,
                        target_cid: 0x0053,
                    },
                ],
                &hid,
                &non_hid,
                &host_registry,
                &store,
            )
            .unwrap();
            assert!(host_report.notes.is_empty());
        }

        #[test]
        fn begin_and_restore_reject_non_hid_generic_usb_hid_and_map_fallback_permission_denied() {
            let events = Arc::new(Mutex::new(Vec::new()));
            let store = RecordingBackupStore::new(events.clone());

            // NonHidDevice -> ReadOnlyDevice
            let non_hid = StubNonHidBackend(vec![UsbNonHidInfo {
                physical_key: "usb-9".to_string(),
                path: "/sys/bus/usb/devices/3-9".to_string(),
                vendor_id: 0x045e,
                product_id: 0x028e,
                bcd_device: None,
                serial_number: None,
                manufacturer: Some("Microsoft".to_string()),
                product: Some("Controller".to_string()),
                protocol: DeviceProtocol::XInput,
            }]);
            let empty_registry = VendorRegistry::new(vec![]);
            let empty_hid = StubHidBackend::empty();
            assert_eq!(
                ConfigSession::begin_with(
                    "045e:028e@usb-9",
                    &empty_hid,
                    &non_hid,
                    &empty_registry,
                    &store
                )
                .unwrap_err(),
                SessionError::ReadOnlyDevice {
                    id: "045e:028e@usb-9".to_string()
                }
            );
            assert_eq!(
                restore_device_config_with(
                    "045e:028e@usb-9",
                    RestoreSource::Latest,
                    &empty_hid,
                    &non_hid,
                    &empty_registry,
                    &store
                )
                .unwrap_err(),
                SessionError::ReadOnlyDevice {
                    id: "045e:028e@usb-9".to_string()
                }
            );

            // Generic UsbHid (no warning) -> UnsupportedDevice
            let generic_hid = StubHidBackend::single_vendor_device();
            let empty_non_hid = StubNonHidBackend(vec![]);
            assert_eq!(
                ConfigSession::begin_with(
                    DEVICE_ID,
                    &generic_hid,
                    &empty_non_hid,
                    &empty_registry,
                    &store
                )
                .unwrap_err(),
                SessionError::UnsupportedDevice {
                    id: DEVICE_ID.to_string()
                }
            );
            assert_eq!(
                restore_device_config_with(
                    DEVICE_ID,
                    RestoreSource::Latest,
                    &generic_hid,
                    &empty_non_hid,
                    &empty_registry,
                    &store
                )
                .unwrap_err(),
                SessionError::UnsupportedDevice {
                    id: DEVICE_ID.to_string()
                }
            );

            // Fallback UsbHid with PermissionDenied warning -> Transport(PermissionDenied)
            struct PermDeniedProbeDriver;
            impl VendorDriver for PermDeniedProbeDriver {
                fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
                    group.vendor_id == VENDOR_ID && group.product_id == PRODUCT_ID
                }

                fn probe(
                    &self,
                    _group: &PhysicalDeviceGroup,
                    _backend: &dyn HidBackend,
                ) -> Option<Vec<HidDevice>> {
                    Some(vec![HidDevice {
                        id: String::new(),
                        manufacturer: "Acme".to_string(),
                        model: "Locked Mouse".to_string(),
                        vendor_id: VENDOR_ID,
                        product_id: PRODUCT_ID,
                        protocol: DeviceProtocol::UsbHid,
                        device_type: None,
                        slot: None,
                        path: "/dev/hidraw0".to_string(),
                        warning: Some(ProbeWarning::PermissionDenied),
                    }])
                }
            }

            let denied_registry = VendorRegistry::new(vec![Box::new(PermDeniedProbeDriver)]);
            assert_eq!(
                ConfigSession::begin_with(
                    DEVICE_ID,
                    &generic_hid,
                    &empty_non_hid,
                    &denied_registry,
                    &store
                )
                .unwrap_err(),
                SessionError::Transport(TransportError::PermissionDenied)
            );
            assert_eq!(
                restore_device_config_with(
                    DEVICE_ID,
                    RestoreSource::Latest,
                    &generic_hid,
                    &empty_non_hid,
                    &denied_registry,
                    &store
                )
                .unwrap_err(),
                SessionError::Transport(TransportError::PermissionDenied)
            );
        }

        #[test]
        fn list_device_backups_falls_back_offline_and_propagates_ambiguous_target() {
            struct MultiSlotDriver;
            impl VendorDriver for MultiSlotDriver {
                fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
                    group.vendor_id == VENDOR_ID && group.product_id == PRODUCT_ID
                }

                fn probe(
                    &self,
                    _group: &PhysicalDeviceGroup,
                    _backend: &dyn HidBackend,
                ) -> Option<Vec<HidDevice>> {
                    Some(vec![
                        HidDevice {
                            id: String::new(),
                            manufacturer: "Acme".to_string(),
                            model: "Mouse 1".to_string(),
                            vendor_id: VENDOR_ID,
                            product_id: PRODUCT_ID,
                            protocol: DeviceProtocol::Vendor {
                                name: "Fake".to_string(),
                                version: None,
                            },
                            device_type: Some(DeviceType::Mouse),
                            slot: Some(1),
                            path: "/dev/hidraw0".to_string(),
                            warning: None,
                        },
                        HidDevice {
                            id: String::new(),
                            manufacturer: "Acme".to_string(),
                            model: "Mouse 2".to_string(),
                            vendor_id: VENDOR_ID,
                            product_id: PRODUCT_ID,
                            protocol: DeviceProtocol::Vendor {
                                name: "Fake".to_string(),
                                version: None,
                            },
                            device_type: Some(DeviceType::Mouse),
                            slot: Some(2),
                            path: "/dev/hidraw0".to_string(),
                            warning: None,
                        },
                    ])
                }
            }

            let hid = StubHidBackend::single_vendor_device();
            let non_hid = StubNonHidBackend(vec![]);
            let registry = VendorRegistry::new(vec![Box::new(MultiSlotDriver)]);
            let events = Arc::new(Mutex::new(Vec::new()));
            let store = RecordingBackupStore::new(events);

            let slot1_id = "1234:5678@usb-1:1";
            let offline_id = "046d:c547@offline:1";
            store.seed(
                PathBuf::from("/backups/slot1.json"),
                sample_snapshot(slot1_id, "2026-12-19T13:00:00.000Z"),
            );
            store.seed(
                PathBuf::from("/backups/offline.json"),
                sample_snapshot(offline_id, "2026-12-19T13:05:00.000Z"),
            );

            // Plugged-in device resolved by path:slot uses canonical ID
            let by_slot =
                list_device_backups_with("/dev/hidraw0:1", &hid, &non_hid, &registry, &store)
                    .unwrap();
            assert_eq!(by_slot.device_id, slot1_id);
            assert_eq!(by_slot.backups.len(), 1);
            assert_eq!(
                by_slot.backups[0].path,
                PathBuf::from("/backups/slot1.json")
            );

            // Unplugged device falls back to raw target ID
            let offline =
                list_device_backups_with(offline_id, &hid, &non_hid, &registry, &store).unwrap();
            assert_eq!(offline.device_id, offline_id);
            assert_eq!(offline.backups.len(), 1);
            assert_eq!(
                offline.backups[0].path,
                PathBuf::from("/backups/offline.json")
            );

            // Literal "." and ".." are rejected instead of falling back to backup root/parent
            for dot_target in [".", ".."] {
                assert_eq!(
                    list_device_backups_with(dot_target, &hid, &non_hid, &registry, &store)
                        .unwrap_err(),
                    SessionError::Inspect(InspectError::NotFound {
                        target: dot_target.to_string(),
                    })
                );
            }

            // Shared receiver path propagates AmbiguousTarget
            let err = list_device_backups_with("/dev/hidraw0", &hid, &non_hid, &registry, &store)
                .unwrap_err();
            assert_eq!(
                err,
                SessionError::Inspect(InspectError::AmbiguousTarget {
                    target: "/dev/hidraw0".to_string(),
                    candidates: vec![
                        "1234:5678@usb-1:1".to_string(),
                        "1234:5678@usb-1:2".to_string()
                    ],
                })
            );
        }

        #[test]
        fn restore_device_config_saves_safety_backup_and_rejects_vid_pid_mismatch() {
            let hid = StubHidBackend::single_vendor_device();
            let non_hid = StubNonHidBackend(vec![]);
            let events = Arc::new(Mutex::new(Vec::new()));
            let driver = FakeWriteDriver::new(events.clone());
            let restored = driver.restored_snapshots.clone();
            let registry = VendorRegistry::new(vec![Box::new(driver)]);
            let store = RecordingBackupStore::new(events.clone());

            let buttons = list_device_buttons_with(DEVICE_ID, &hid, &non_hid, &registry).unwrap();
            assert_eq!(buttons.device_id, DEVICE_ID);
            assert_eq!(buttons.buttons.len(), 5);
            events.lock().unwrap().clear();

            let mut old_snap = sample_snapshot(DEVICE_ID, "2026-12-19T12:00:00.000Z");
            old_snap.vendor_id = VENDOR_ID;
            old_snap.product_id = PRODUCT_ID;
            let old_path = PathBuf::from("/backups/old.json");
            store.seed(old_path.clone(), old_snap.clone());

            let mut latest_snap = old_snap.clone();
            latest_snap.captured_at = "2026-12-19T13:00:00.000Z".to_string();
            latest_snap.structured.dpi = Some(3200);
            let latest_path = PathBuf::from("/backups/latest.json");
            store.seed(latest_path.clone(), latest_snap.clone());

            // Restore latest saves safety backup strictly before restore_snapshot
            let latest_report = restore_device_config_with(
                DEVICE_ID,
                RestoreSource::Latest,
                &hid,
                &non_hid,
                &registry,
                &store,
            )
            .unwrap();
            assert_eq!(latest_report.device_id, DEVICE_ID);
            assert_eq!(latest_report.restored_from, latest_path);
            assert_eq!(
                latest_report.safety_backup_path,
                PathBuf::from("/backups/snap-3.json")
            );
            assert_eq!(
                *events.lock().unwrap(),
                vec!["capture", "backup.save", "restore_snapshot"]
            );
            assert_eq!(*restored.lock().unwrap(), vec![latest_snap]);

            // Restore baseline selects the Baseline entry
            events.lock().unwrap().clear();
            let baseline_report = restore_device_config_with(
                DEVICE_ID,
                RestoreSource::Baseline,
                &hid,
                &non_hid,
                &registry,
                &store,
            )
            .unwrap();
            assert_eq!(baseline_report.restored_from, old_path);
            assert_eq!(
                baseline_report.safety_backup_path,
                PathBuf::from("/backups/snap-4.json")
            );
            assert_eq!(
                *events.lock().unwrap(),
                vec!["capture", "backup.save", "restore_snapshot"]
            );

            // Restore explicit older path
            events.lock().unwrap().clear();
            let explicit_report = restore_device_config_with(
                DEVICE_ID,
                RestoreSource::Path(&old_path),
                &hid,
                &non_hid,
                &registry,
                &store,
            )
            .unwrap();
            assert_eq!(explicit_report.restored_from, old_path);
            assert_eq!(
                explicit_report.safety_backup_path,
                PathBuf::from("/backups/snap-5.json")
            );
            assert_eq!(
                *events.lock().unwrap(),
                vec!["capture", "backup.save", "restore_snapshot"]
            );

            // Mismatched VID/PID aborts with zero writes
            events.lock().unwrap().clear();
            restored.lock().unwrap().clear();
            let wrong_path = PathBuf::from("/backups/wrong.json");
            let wrong_snap = sample_snapshot("046d:c547@other", "2026-12-19T13:30:00.000Z");
            store.seed(wrong_path.clone(), wrong_snap);
            assert_eq!(
                restore_device_config_with(
                    DEVICE_ID,
                    RestoreSource::Path(&wrong_path),
                    &hid,
                    &non_hid,
                    &registry,
                    &store
                )
                .unwrap_err(),
                SessionError::BackupDeviceMismatch {
                    backup_vid: 0x046d,
                    backup_pid: 0xc547,
                    device_vid: VENDOR_ID,
                    device_pid: PRODUCT_ID,
                }
            );
            assert!(events.lock().unwrap().is_empty());
            assert!(restored.lock().unwrap().is_empty());
        }

        #[test]
        fn restore_device_config_aborts_on_safety_backup_failure() {
            let hid = StubHidBackend::single_vendor_device();
            let non_hid = StubNonHidBackend(vec![]);
            let events = Arc::new(Mutex::new(Vec::new()));
            let driver = FakeWriteDriver::new(events.clone());
            let restored = driver.restored_snapshots.clone();
            let registry = VendorRegistry::new(vec![Box::new(driver)]);
            let store = RecordingBackupStore::with_save_error(
                events.clone(),
                BackupError::Io {
                    path: PathBuf::from("/backups"),
                    message: "disk full".to_string(),
                },
            );

            let mut snap = sample_snapshot(DEVICE_ID, "2026-12-19T13:00:00.000Z");
            snap.vendor_id = VENDOR_ID;
            snap.product_id = PRODUCT_ID;
            store.seed(PathBuf::from("/backups/valid.json"), snap);

            assert!(matches!(
                restore_device_config_with(
                    DEVICE_ID,
                    RestoreSource::Latest,
                    &hid,
                    &non_hid,
                    &registry,
                    &store
                ),
                Err(SessionError::Backup(BackupError::Io { .. }))
            ));
            assert_eq!(*events.lock().unwrap(), vec!["capture", "backup.save"]);
            assert!(restored.lock().unwrap().is_empty());
        }

        #[test]
        fn restore_device_config_with_fs_store_swaps_latest_and_preserves_baseline() {
            let root = temp_test_dir("restore_swap");
            let store = FsBackupStore::new(root.clone());
            let hid = StubHidBackend::single_vendor_device();
            let non_hid = StubNonHidBackend(vec![]);
            let events = Arc::new(Mutex::new(Vec::new()));
            let driver = FakeWriteDriver::new(events);
            let restored = driver.restored_snapshots.clone();
            let registry = VendorRegistry::new(vec![Box::new(driver)]);

            let mut base_snap = sample_snapshot(DEVICE_ID, "2026-12-19T12:00:00.000Z");
            base_snap.vendor_id = VENDOR_ID;
            base_snap.product_id = PRODUCT_ID;
            base_snap.structured.dpi = Some(400);
            store.save(&base_snap).unwrap();

            let mut latest_snap = base_snap.clone();
            latest_snap.captured_at = "2026-12-19T13:00:00.000Z".to_string();
            latest_snap.structured.dpi = Some(3200);
            store.save(&latest_snap).unwrap();

            // FakeWriteDriver captures dpi=800; restoring Latest saves 800 to latest.json and keeps baseline=400
            let report = restore_device_config_with(
                DEVICE_ID,
                RestoreSource::Latest,
                &hid,
                &non_hid,
                &registry,
                &store,
            )
            .unwrap();
            assert_eq!(restored.lock().unwrap()[0].structured.dpi, Some(3200));
            assert_eq!(
                store
                    .load(&report.safety_backup_path)
                    .unwrap()
                    .structured
                    .dpi,
                Some(800)
            );
            assert_eq!(
                store
                    .load(&store.baseline(DEVICE_ID).unwrap().path)
                    .unwrap()
                    .structured
                    .dpi,
                Some(400)
            );

            // Restoring Baseline replays dpi=400
            restore_device_config_with(
                DEVICE_ID,
                RestoreSource::Baseline,
                &hid,
                &non_hid,
                &registry,
                &store,
            )
            .unwrap();
            assert_eq!(restored.lock().unwrap()[1].structured.dpi, Some(400));

            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
