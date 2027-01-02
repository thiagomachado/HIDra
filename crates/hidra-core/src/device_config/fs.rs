use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use crate::fs_util::{resolve_state_dir, write_atomic};

use super::{DEVICE_CONFIG_SCHEMA_VERSION, DeviceConfigError, DeviceConfigFile, DeviceConfigStore};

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
        let payload = serde_json::to_vec_pretty(config).map_err(|err| DeviceConfigError::Io {
            path: self.path.clone(),
            message: err.to_string(),
        })?;

        write_atomic(&self.path, &payload, "devices").map_err(|err| DeviceConfigError::Io {
            path: self.path.clone(),
            message: err.to_string(),
        })?;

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
