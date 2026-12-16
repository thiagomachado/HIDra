pub mod hidapi;
pub mod sysfs;

pub use hidapi::{HidapiBackend, HidapiTransport};
pub use sysfs::{NoopNonHidBackend, SysfsUsbBackend, default_non_hid_backend};

use crate::model::{HidInterfaceInfo, UsbNonHidInfo};

/// Errors returned by a HID packet transport.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    #[error("permission denied")]
    PermissionDenied,
    #[error("read timeout")]
    Timeout,
    #[error("I/O error: {0}")]
    Io(String),
}

/// Errors returned while enumerating HID devices from the operating system.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DiscoveryError {
    #[error("HID enumeration failed: {0}")]
    EnumerationFailed(String),
}

/// Bidirectional HID report transport.
pub trait HidTransport {
    fn write(&mut self, data: &[u8]) -> Result<usize, TransportError>;
    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, TransportError>;
}

/// Platform abstraction for HID interface enumeration, grouping key resolution, and transport opening.
pub trait HidBackend {
    fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError>;
    fn physical_key(&self, iface: &HidInterfaceInfo) -> Option<String>;
    fn open(&self, path: &str) -> Result<Box<dyn HidTransport>, TransportError>;
}

/// Platform abstraction for read-only non-HID USB device enumeration (e.g. XInput via sysfs).
pub trait NonHidBackend {
    fn enumerate(&self) -> Result<Vec<UsbNonHidInfo>, DiscoveryError>;
}
