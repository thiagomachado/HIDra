use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::backup::resolve_state_dir;

use super::{
    DEVICE_CONFIG_SCHEMA_VERSION, DeviceConfigError, DeviceConfigFile, DeviceConfigStore,
};

static TMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

const DEVICES_CONFIG_FILENAME: &str = "devices.json";

/// Filesystem-backed [`DeviceConfigStore`] persisting device metadata atomically to `devices.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsDeviceConfigStore {
    path: PathBuf,
}

impl FsDeviceConfigStore {
    /// Create a device config store targeting `path`.
    pub fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// Return the file path configured for this store.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Resolve the default `devices.json` path from `$XDG_STATE_HOME` or `$HOME`.
    pub fn default_path() -> Result<PathBuf, DeviceConfigError> {
        resolve_config_path(
            std::env::var_os("XDG_STATE_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        )
    }

    /// Open a [`FsDeviceConfigStore`] at [`FsDeviceConfigStore::default_path`].
    pub fn open_default() -> Result<Self, DeviceConfigError> {
        Ok(Self::new(Self::default_path()?))
    }
}

fn write_temp_file(parent_dir: &Path, payload: &[u8]) -> Result<PathBuf, DeviceConfigError> {
    let seq = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent_dir.join(format!(".tmp-devices-{}-{seq}", std::process::id()));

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
        return Err(DeviceConfigError::Io {
            path: tmp_path,
            message: err.to_string(),
        });
    }

    Ok(tmp_path)
}

impl DeviceConfigStore for FsDeviceConfigStore {
    fn load(&self) -> Result<Option<DeviceConfigFile>, DeviceConfigError> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(err) => {
                return Err(DeviceConfigError::Io {
                    path: self.path.clone(),
                    message: err.to_string(),
                });
            }
        };

        let config: DeviceConfigFile =
            serde_json::from_slice(&bytes).map_err(|err| DeviceConfigError::InvalidFormat {
                path: self.path.clone(),
                reason: err.to_string(),
            })?;

        if config.schema_version != DEVICE_CONFIG_SCHEMA_VERSION {
            return Err(DeviceConfigError::InvalidFormat {
                path: self.path.clone(),
                reason: format!(
                    "unsupported device config schema version {}; expected {}",
                    config.schema_version, DEVICE_CONFIG_SCHEMA_VERSION
                ),
            });
        }

        Ok(Some(config))
    }

    fn save(&self, config: &DeviceConfigFile) -> Result<PathBuf, DeviceConfigError> {
        let parent_dir = self
            .path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));

        std::fs::create_dir_all(parent_dir).map_err(|err| DeviceConfigError::Io {
            path: parent_dir.to_path_buf(),
            message: err.to_string(),
        })?;

        let payload = serde_json::to_vec_pretty(config).map_err(|err| DeviceConfigError::Io {
            path: self.path.clone(),
            message: err.to_string(),
        })?;

        let tmp_path = write_temp_file(parent_dir, &payload)?;
        if let Err(err) = std::fs::rename(&tmp_path, &self.path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(DeviceConfigError::Io {
                path: self.path.clone(),
                message: err.to_string(),
            });
        }

        Ok(self.path.clone())
    }
}

fn resolve_config_path(
    xdg: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<PathBuf, DeviceConfigError> {
    resolve_state_dir(xdg, home)
        .map(|dir| dir.join(DEVICES_CONFIG_FILENAME))
        .ok_or(DeviceConfigError::UnavailableRoot)
}

#[cfg(test)]
mod tests;
