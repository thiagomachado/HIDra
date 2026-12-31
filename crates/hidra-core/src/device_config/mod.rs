mod fs;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::backup::ButtonMappingState;
use crate::capabilities::LightingTelemetry;
use crate::model::DeviceType;

pub use fs::FsDeviceConfigStore;

/// Schema version written into `devices.json`.
pub const DEVICE_CONFIG_SCHEMA_VERSION: u32 = 1;

/// Returns `true` if `device_type` represents a concrete peripheral category
/// (excluding `None`, generic `Receiver`, and `Unknown(_)`).
pub fn is_concrete_category(device_type: Option<DeviceType>) -> bool {
    !matches!(
        device_type,
        None | Some(DeviceType::Receiver | DeviceType::Unknown(_))
    )
}

/// Persisted metadata and category configuration for a single known device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceConfigEntry {
    pub vendor_id: u16,
    pub product_id: u16,
    pub topology_key: String,
    pub slot: Option<u8>,
    pub detected_category: Option<DeviceType>,
    pub category_override: Option<DeviceType>,
    pub last_model: Option<String>,
    pub last_manufacturer: Option<String>,
    /// Last lighting state applied locally (used to restore write-only lighting devices on startup).
    #[serde(default)]
    pub last_lighting: Option<LightingTelemetry>,
    /// Last button mapping state applied locally (used to re-apply saved remaps on startup).
    #[serde(default)]
    pub last_buttons: Option<Vec<ButtonMappingState>>,
    /// UTC timestamp formatted as `YYYY-MM-DDTHH:MM:SS.mmmZ`.
    pub last_seen_at: String,
}

impl DeviceConfigEntry {
    /// Returns the effective category for this device, giving precedence to any manual override.
    pub fn effective_category(&self) -> Option<DeviceType> {
        self.category_override.or(self.detected_category)
    }

    /// Compares all persisted fields except `last_seen_at` to avoid redundant disk writes.
    pub fn state_eq(&self, other: &Self) -> bool {
        self.vendor_id == other.vendor_id
            && self.product_id == other.product_id
            && self.topology_key == other.topology_key
            && self.slot == other.slot
            && self.detected_category == other.detected_category
            && self.category_override == other.category_override
            && self.last_model == other.last_model
            && self.last_manufacturer == other.last_manufacturer
            && self.last_lighting == other.last_lighting
            && self.last_buttons == other.last_buttons
    }
}

/// Top-level JSON document stored in `<state_dir>/devices.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceConfigFile {
    pub schema_version: u32,
    pub devices: BTreeMap<String, DeviceConfigEntry>,
}

impl Default for DeviceConfigFile {
    fn default() -> Self {
        Self {
            schema_version: DEVICE_CONFIG_SCHEMA_VERSION,
            devices: BTreeMap::new(),
        }
    }
}

/// Errors returned while locating, reading, or writing `devices.json`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeviceConfigError {
    #[error("unable to determine device config directory: neither XDG_STATE_HOME nor HOME is set")]
    UnavailableRoot,
    #[error("invalid device config file '{}': {reason}", path.display())]
    InvalidFormat { path: PathBuf, reason: String },
    #[error("device config I/O error at '{}': {message}", path.display())]
    Io { path: PathBuf, message: String },
}

/// Persistence abstraction for storing and loading [`DeviceConfigFile`].
pub trait DeviceConfigStore: Send + Sync {
    fn load(&self) -> Result<Option<DeviceConfigFile>, DeviceConfigError>;
    fn save(&self, config: &DeviceConfigFile) -> Result<PathBuf, DeviceConfigError>;
}

/// In-memory [`DeviceConfigStore`] that tracks whether `save()` was called.
#[derive(Debug)]
pub struct MemoryDeviceConfigStore {
    state: Mutex<(Option<DeviceConfigFile>, bool)>,
}

impl MemoryDeviceConfigStore {
    /// Creates an in-memory device config store pre-seeded with `initial`.
    pub fn new(initial: Option<DeviceConfigFile>) -> Self {
        Self {
            state: Mutex::new((initial, false)),
        }
    }

    /// Consumes the store and returns the updated config only if `save()` was called.
    pub fn into_updated(self) -> Option<DeviceConfigFile> {
        let (config, dirty) = self
            .state
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if dirty { config } else { None }
    }
}

impl DeviceConfigStore for MemoryDeviceConfigStore {
    fn load(&self) -> Result<Option<DeviceConfigFile>, DeviceConfigError> {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(guard.0.clone())
    }

    fn save(&self, config: &DeviceConfigFile) -> Result<PathBuf, DeviceConfigError> {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.0 = Some(config.clone());
        guard.1 = true;
        Ok(PathBuf::from("/memory/devices.json"))
    }
}
