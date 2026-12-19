use rstest::rstest;

use super::*;
use crate::backend::TransportError;
use crate::test_support::{MockTransport, hidpp_reply, hidpp2_error};

#[test]
fn skips_reply_with_wrong_function_id_on_same_feature_and_sw_id() {
    let wrong_func = hidpp_reply(0xff, 0x03, 0x02, SW_ID, &[0x99]);
    let real_reply = hidpp_reply(0xff, 0x03, 0x01, SW_ID, b"OK");

    let mut transport = MockTransport::new(vec![Ok(wrong_func), Ok(real_reply)]);
    let reply = send_and_receive(&mut transport, 0xff, 0x03, 0x01, &[0x00])
        .unwrap()
        .expect("expected real reply after skipping wrong function_id");
    assert_eq!(&reply[4..6], b"OK");
}

#[test]
fn skips_foreign_hidpp2_error_with_different_sw_id_before_real_reply() {
    // Foreign HID++ 2.0 0xFF error for same device/feature/function, but sw_id=0x05 != SW_ID (0x0A)
    let mut foreign_err = vec![0u8; LONG_REPORT_LEN];
    foreign_err[0..6].copy_from_slice(&[0x11, 0xff, 0xff, 0x03, 0x15, 0x02]);

    // Also skip a foreign HID++ 1.0 0x8F error on a different feature index (0x01 != 0x03)
    let mut foreign_hidpp1_err = vec![0u8; SHORT_REPORT_LEN];
    foreign_hidpp1_err[0..5].copy_from_slice(&[0x10, 0xff, 0x8f, 0x01, 0x08]);

    let real_reply = hidpp_reply(0xff, 0x03, 0x01, SW_ID, b"OK");

    let mut transport = MockTransport::new(vec![
        Ok(foreign_err),
        Ok(foreign_hidpp1_err),
        Ok(real_reply),
    ]);
    let reply = send_and_receive(&mut transport, 0xff, 0x03, 0x01, &[0x00])
        .unwrap()
        .expect("expected real reply after skipping foreign errors");
    assert_eq!(&reply[4..6], b"OK");
}

#[test]
fn send_and_receive_strict_propagates_timeout_while_non_strict_returns_none() {
    let mut transport = MockTransport::new(vec![]);
    assert_eq!(
        send_and_receive(
            &mut transport,
            DIRECT_DEVICE_INDEX,
            FEATURE_IROOT,
            0x00,
            &[0x00, 0x01]
        ),
        Ok(None)
    );
    assert_eq!(
        send_and_receive_strict(
            &mut transport,
            DIRECT_DEVICE_INDEX,
            FEATURE_IROOT,
            0x00,
            &[0x00, 0x01]
        ),
        Err(TransportError::Timeout)
    );
}

#[test]
fn send_and_receive_checked_reports_errors_and_skips_foreign_sw_id() {
    // Normal reply -> Ok(frame)
    let ok_reply = hidpp_reply(0xff, 0x03, 0x01, SW_ID, &[0x12, 0x34]);
    let mut transport = MockTransport::new(vec![Ok(ok_reply.clone())]);
    let reply = send_and_receive_checked(&mut transport, 0xff, 0x03, 0x01, &[0x00]).unwrap();
    assert_eq!(reply.as_slice(), ok_reply.as_slice());

    // Timeout -> Err(HidppCallError::Transport(TransportError::Timeout))
    let mut transport = MockTransport::new(vec![]);
    assert_eq!(
        send_and_receive_checked(&mut transport, 0xff, 0x03, 0x01, &[]),
        Err(HidppCallError::Transport(TransportError::Timeout))
    );

    // HID++ 2.0 errors 0x02, 0x03, 0x08 -> Err(HidppCallError::Hidpp2 { code })
    for code in [0x02u8, 0x03u8, 0x08u8] {
        let mut transport = MockTransport::new(vec![Ok(hidpp2_error(0xff, 0x03, 0x01, code))]);
        assert_eq!(
            send_and_receive_checked(&mut transport, 0xff, 0x03, 0x01, &[]),
            Err(HidppCallError::Hidpp2 { code })
        );
    }

    // HID++ 1.0 error 0x8F matching feature_index -> Err(HidppCallError::Hidpp1 { code: buf[5] })
    let mut hidpp1_err = vec![0u8; SHORT_REPORT_LEN];
    hidpp1_err.copy_from_slice(&[0x10, 0xff, 0x8f, 0x03, 0x1a, 0x09, 0x00]);
    let mut transport = MockTransport::new(vec![Ok(hidpp1_err)]);
    assert_eq!(
        send_and_receive_checked(&mut transport, 0xff, 0x03, 0x01, &[]),
        Err(HidppCallError::Hidpp1 { code: 0x09 })
    );

    // Foreign SW_ID error skipped before matching reply -> Ok(frame)
    let mut foreign_err = vec![0u8; LONG_REPORT_LEN];
    foreign_err[0..6].copy_from_slice(&[0x11, 0xff, 0xff, 0x03, 0x15, 0x02]);
    let mut transport = MockTransport::new(vec![Ok(foreign_err), Ok(ok_reply.clone())]);
    let reply = send_and_receive_checked(&mut transport, 0xff, 0x03, 0x01, &[0x00]).unwrap();
    assert_eq!(reply.as_slice(), ok_reply.as_slice());
}

#[rstest]
#[case::unknown_error(0x01, "unknown error")]
#[case::invalid_argument(0x02, "invalid argument")]
#[case::out_of_range(0x03, "out of range")]
#[case::hardware_error(0x04, "hardware error")]
#[case::logitech_internal_error(0x05, "Logitech internal error")]
#[case::invalid_feature_index(0x06, "invalid feature index")]
#[case::invalid_function_id(0x07, "invalid function ID")]
#[case::device_busy(0x08, "device busy")]
#[case::unsupported(0x09, "unsupported")]
#[case::unmapped_code(0x7F, "protocol error")]
fn formats_hidpp2_error_codes(#[case] code: u8, #[case] expected: &str) {
    assert_eq!(format_hidpp2_error(code), expected);
}
