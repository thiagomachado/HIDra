use std::borrow::Cow;
use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use super::{
    BackupEntry, BackupError, BackupKind, BackupStore, DeviceSnapshot, SNAPSHOT_SCHEMA_VERSION,
    format_utc_iso_timestamp,
};

static TMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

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

pub(crate) fn resolve_state_dir(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    if let Some(xdg) = xdg.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("hidra"));
    }
    if let Some(home) = home.filter(|v| !v.is_empty()) {
        return Some(
            PathBuf::from(home)
                .join(".local")
                .join("state")
                .join("hidra"),
        );
    }
    None
}

fn resolve_backup_root(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Result<PathBuf, BackupError> {
    resolve_state_dir(xdg, home)
        .map(|dir| dir.join("backups"))
        .ok_or(BackupError::UnavailableRoot)
}

#[cfg(test)]
mod tests;
