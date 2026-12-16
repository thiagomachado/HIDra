use std::ffi::CString;

use crate::grouping::resolve_linux_usb_parent_path;
use crate::model::HidInterfaceInfo;

use super::{DiscoveryError, HidBackend, HidTransport, TransportError};

/// [`HidTransport`] backed by an opened `hidapi::HidDevice`.
pub struct HidapiTransport(pub hidapi::HidDevice);

impl HidapiTransport {
    /// Wraps an opened `hidapi::HidDevice`.
    pub fn new(device: hidapi::HidDevice) -> Self {
        Self(device)
    }
}

impl HidTransport for HidapiTransport {
    fn write(&mut self, data: &[u8]) -> Result<usize, TransportError> {
        self.0.write(data).map_err(TransportError::from)
    }

    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, TransportError> {
        match self.0.read_timeout(buf, timeout_ms) {
            Ok(0) => Err(TransportError::Timeout),
            Ok(n) => Ok(n),
            Err(err) => Err(TransportError::from(err)),
        }
    }
}

impl From<hidapi::HidError> for TransportError {
    fn from(err: hidapi::HidError) -> Self {
        match err {
            hidapi::HidError::IoError { ref error }
                if error.kind() == std::io::ErrorKind::PermissionDenied =>
            {
                Self::PermissionDenied
            }
            other => classify_error_message(&other.to_string()),
        }
    }
}

fn classify_error_message(msg: &str) -> TransportError {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("permission") || lower.contains("access") || msg.contains("EACCES") {
        TransportError::PermissionDenied
    } else {
        TransportError::Io(msg.to_string())
    }
}

/// Default [`HidBackend`] implementation backed by `hidapi`.
pub struct HidapiBackend {
    api: hidapi::HidApi,
}

impl HidapiBackend {
    /// Initializes a `hidapi` context and enumerates currently attached HID interfaces.
    pub fn new() -> Result<Self, DiscoveryError> {
        let api = hidapi::HidApi::new()
            .map_err(|err| DiscoveryError::EnumerationFailed(err.to_string()))?;
        Ok(Self { api })
    }
}

impl HidBackend for HidapiBackend {
    fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
        Ok(self
            .api
            .device_list()
            .map(|info| HidInterfaceInfo {
                path: info.path().to_string_lossy().into_owned(),
                vendor_id: info.vendor_id(),
                product_id: info.product_id(),
                serial_number: info.serial_number().map(str::to_string),
                manufacturer: info.manufacturer_string().map(str::to_string),
                product: info.product_string().map(str::to_string),
                usage_page: info.usage_page(),
                usage: info.usage(),
                interface_number: info.interface_number(),
            })
            .collect())
    }

    fn physical_key(&self, iface: &HidInterfaceInfo) -> Option<String> {
        resolve_linux_usb_parent_path(&iface.path)
    }

    fn open(&self, path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
        let c_path = CString::new(path)
            .map_err(|err| TransportError::Io(format!("invalid device path: {err}")))?;
        let device = self.api.open_path(&c_path).map_err(TransportError::from)?;
        Ok(Box::new(HidapiTransport::new(device)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_permission_errors_from_messages_and_io_kind() {
        assert_eq!(
            classify_error_message("Permission denied"),
            TransportError::PermissionDenied
        );
        assert_eq!(
            classify_error_message("Access denied by OS"),
            TransportError::PermissionDenied
        );
        assert_eq!(
            classify_error_message("open failed: EACCES"),
            TransportError::PermissionDenied
        );
        assert_eq!(
            classify_error_message("device disconnected"),
            TransportError::Io("device disconnected".to_string())
        );

        let io_err = hidapi::HidError::IoError {
            error: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        };
        assert_eq!(
            TransportError::from(io_err),
            TransportError::PermissionDenied
        );
    }
}
