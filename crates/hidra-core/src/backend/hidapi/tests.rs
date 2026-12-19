use rstest::rstest;

use super::*;

#[rstest]
#[case::permission_denied("Permission denied", TransportError::PermissionDenied)]
#[case::access_denied("Access denied by OS", TransportError::PermissionDenied)]
#[case::eacces("open failed: EACCES", TransportError::PermissionDenied)]
#[case::disconnected(
    "device disconnected",
    TransportError::Io("device disconnected".to_string())
)]
fn classifies_error_message(#[case] message: &str, #[case] expected: TransportError) {
    assert_eq!(classify_error_message(message), expected);
}

#[test]
fn classifies_permission_denied_io_error_kind() {
    let io_err = hidapi::HidError::IoError {
        error: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
    };
    assert_eq!(
        TransportError::from(io_err),
        TransportError::PermissionDenied
    );
}
