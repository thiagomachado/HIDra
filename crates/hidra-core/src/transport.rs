/// Errors returned by a HID++ packet transport.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    #[error("permission denied")]
    PermissionDenied,
    #[error("read timeout")]
    Timeout,
    #[error("I/O error: {0}")]
    Io(String),
}

/// Bidirectional HID report transport used by the HID++ 2.0 protocol client.
pub trait HidppTransport {
    fn write(&mut self, data: &[u8]) -> Result<usize, TransportError>;
    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, TransportError>;
}

/// `HidppTransport` backed by an opened `hidapi::HidDevice`.
pub struct HidapiTransport(pub hidapi::HidDevice);

impl HidapiTransport {
    /// Wraps an opened `hidapi::HidDevice`.
    pub fn new(device: hidapi::HidDevice) -> Self {
        Self(device)
    }
}

impl HidppTransport for HidapiTransport {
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
