use crate::backend::{HidTransport, TransportError};
use crate::model::DeviceType;

const REPORT_SHORT: u8 = 0x10;
const REPORT_LONG: u8 = 0x11;
const SHORT_REPORT_LEN: usize = 7;
pub(crate) const LONG_REPORT_LEN: usize = 20;
const SW_ID: u8 = 0x0A;
pub(crate) const FEATURE_IROOT: u8 = 0x00;
const FEATURE_ID_DEVICE_NAME: u16 = 0x0005;
const PING_DATA: u8 = 0x55;
const READ_TIMEOUT_MS: i32 = 200;
const MAX_SKIPPED_PACKETS: usize = 32;
pub(crate) const DIRECT_DEVICE_INDEX: u8 = 0xFF;

/// Metadata extracted from a single responding HID++ 2.0 device or receiver slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidppDeviceInfo {
    pub slot: u8,
    pub protocol_major: u8,
    pub protocol_minor: u8,
    pub name: String,
    pub device_type: Option<DeviceType>,
}

/// Returns `true` if `pid` is a known Logitech wireless receiver USB Product ID
/// (Unifying, LIGHTSPEED, or Bolt).
pub fn is_known_receiver_pid(pid: u16) -> bool {
    matches!(
        pid,
        0xc52b
            | 0xc52e
            | 0xc52f
            | 0xc531
            | 0xc532
            | 0xc534
            | 0xc537
            | 0xc539
            | 0xc53a
            | 0xc53d
            | 0xc53f
            | 0xc541
            | 0xc545
            | 0xc547
            | 0xc548
    )
}

/// Error returned by checked HID++ 2.0 request/reply exchanges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HidppCallError {
    Transport(TransportError),
    Hidpp2 { code: u8 },
    Hidpp1 { code: u8 },
}

/// Formats a HID++ 2.0 error code (`0xFF` error frame) into a human-readable English message.
pub(crate) fn format_hidpp2_error(code: u8) -> &'static str {
    match code {
        0x01 => "unknown error",
        0x02 => "invalid argument",
        0x03 => "out of range",
        0x04 => "hardware error",
        0x05 => "Logitech internal error",
        0x06 => "invalid feature index",
        0x07 => "invalid function ID",
        0x08 => "device busy",
        0x09 => "unsupported",
        _ => "protocol error",
    }
}

fn build_long_frame(
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    params: &[u8],
) -> [u8; LONG_REPORT_LEN] {
    let mut frame = [0u8; LONG_REPORT_LEN];
    frame[0] = REPORT_LONG;
    frame[1] = device_index;
    frame[2] = feature_index;
    frame[3] = ((function_id & 0x0F) << 4) | (SW_ID & 0x0F);
    let param_len = params.len().min(LONG_REPORT_LEN - 4);
    frame[4..4 + param_len].copy_from_slice(&params[..param_len]);
    frame
}

fn send_and_receive_core(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    params: &[u8],
) -> Result<Option<[u8; LONG_REPORT_LEN]>, HidppCallError> {
    let frame = build_long_frame(device_index, feature_index, function_id, params);
    transport.write(&frame).map_err(HidppCallError::Transport)?;

    for _ in 0..MAX_SKIPPED_PACKETS {
        let mut buf = [0u8; LONG_REPORT_LEN];
        let n = transport
            .read_timeout(&mut buf, READ_TIMEOUT_MS)
            .map_err(HidppCallError::Transport)?;

        let valid_report = (buf[0] == REPORT_SHORT && n >= SHORT_REPORT_LEN)
            || (buf[0] == REPORT_LONG && n >= LONG_REPORT_LEN);
        if !valid_report || buf[1] != device_index {
            continue;
        }

        if buf[2] == 0xFF {
            if buf[3] == feature_index
                && (buf[4] >> 4) == (function_id & 0x0F)
                && (buf[4] & 0x0F) == SW_ID
            {
                return Err(HidppCallError::Hidpp2 { code: buf[5] });
            }
            continue;
        }

        if buf[2] == 0x8F {
            if buf[3] == feature_index {
                return Err(HidppCallError::Hidpp1 { code: buf[5] });
            }
            continue;
        }

        if buf[2] == feature_index
            && (buf[3] >> 4) == (function_id & 0x0F)
            && (buf[3] & 0x0F) == SW_ID
        {
            return Ok(Some(buf));
        }
    }

    Ok(None)
}

fn send_and_receive_inner(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    params: &[u8],
    timeout_as_err: bool,
) -> Result<Option<[u8; LONG_REPORT_LEN]>, TransportError> {
    match send_and_receive_core(transport, device_index, feature_index, function_id, params) {
        Ok(reply) => Ok(reply),
        Err(HidppCallError::Hidpp2 { .. } | HidppCallError::Hidpp1 { .. }) => Ok(None),
        Err(HidppCallError::Transport(TransportError::Timeout)) => {
            if timeout_as_err {
                Err(TransportError::Timeout)
            } else {
                Ok(None)
            }
        }
        Err(HidppCallError::Transport(err)) => Err(err),
    }
}

/// Sends a single HID++ 2.0 long request and returns the matching reply or a typed protocol/transport error.
pub(crate) fn send_and_receive_checked(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    params: &[u8],
) -> Result<[u8; LONG_REPORT_LEN], HidppCallError> {
    send_and_receive_core(transport, device_index, feature_index, function_id, params)?
        .ok_or(HidppCallError::Transport(TransportError::Timeout))
}

/// Sends a single HID++ 2.0 long request and waits for the matching reply, returning `Ok(None)` on timeout.
pub(crate) fn send_and_receive(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    params: &[u8],
) -> Result<Option<[u8; LONG_REPORT_LEN]>, TransportError> {
    send_and_receive_inner(
        transport,
        device_index,
        feature_index,
        function_id,
        params,
        false,
    )
}

/// Sends a single HID++ 2.0 long request and waits for the matching reply, propagating timeouts as `Err`.
pub(crate) fn send_and_receive_strict(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    params: &[u8],
) -> Result<Option<[u8; LONG_REPORT_LEN]>, TransportError> {
    send_and_receive_inner(
        transport,
        device_index,
        feature_index,
        function_id,
        params,
        true,
    )
}

fn map_device_type(code: u8) -> DeviceType {
    match code {
        0 => DeviceType::Keyboard,
        1 => DeviceType::RemoteControl,
        2 => DeviceType::Numpad,
        3 => DeviceType::Mouse,
        4 => DeviceType::Touchpad,
        5 => DeviceType::Trackball,
        6 => DeviceType::Presenter,
        7 => DeviceType::Receiver,
        8 => DeviceType::Headset,
        9 => DeviceType::Webcam,
        10 => DeviceType::SteeringWheel,
        11 => DeviceType::Joystick,
        12 => DeviceType::Gamepad,
        13 => DeviceType::Dock,
        14 => DeviceType::Speaker,
        15 => DeviceType::Microphone,
        16 => DeviceType::IlluminationLight,
        17 => DeviceType::ProgrammableController,
        18 => DeviceType::CarSimPedals,
        19 => DeviceType::Adapter,
        other => DeviceType::Unknown(other),
    }
}

fn probe_slot(
    transport: &mut dyn HidTransport,
    slot: u8,
) -> Result<Option<HidppDeviceInfo>, TransportError> {
    let Some(ver_reply) = send_and_receive(
        transport,
        slot,
        FEATURE_IROOT,
        0x01,
        &[0x00, 0x00, PING_DATA],
    )?
    else {
        return Ok(None);
    };

    let protocol_major = ver_reply[4];
    let protocol_minor = ver_reply[5];
    if protocol_major < 2 {
        return Ok(None);
    }

    let feat_bytes = FEATURE_ID_DEVICE_NAME.to_be_bytes();
    let Some(feat_reply) = send_and_receive(transport, slot, FEATURE_IROOT, 0x00, &feat_bytes)?
    else {
        return Ok(None);
    };
    let name_feat_idx = feat_reply[4];
    if name_feat_idx == 0 {
        return Ok(None);
    }

    let Some(len_reply) = send_and_receive(transport, slot, name_feat_idx, 0x00, &[])? else {
        return Ok(None);
    };
    let name_len = len_reply[4] as usize;

    let mut raw_name = Vec::with_capacity(name_len);
    let mut offset = 0usize;
    while offset < name_len {
        let Some(chunk_reply) =
            send_and_receive(transport, slot, name_feat_idx, 0x01, &[offset as u8])?
        else {
            return Ok(None);
        };
        let chunk_len = 16usize.min(name_len - offset);
        if chunk_len == 0 {
            break;
        }
        raw_name.extend_from_slice(&chunk_reply[4..4 + chunk_len]);
        offset += chunk_len;
    }

    while raw_name.last() == Some(&0) {
        raw_name.pop();
    }
    let name = String::from_utf8_lossy(&raw_name).into_owned();

    let device_type = send_and_receive(transport, slot, name_feat_idx, 0x02, &[])?
        .map(|type_reply| map_device_type(type_reply[4]));

    Ok(Some(HidppDeviceInfo {
        slot,
        protocol_major,
        protocol_minor,
        name,
        device_type,
    }))
}

/// Probes a Logitech HID++ endpoint for connected HID++ 2.0 devices.
///
/// When `is_receiver` is `true`, probes paired wireless receiver slots `1..=6`;
/// otherwise probes direct device index `0xFF`.
pub fn probe_hidpp_devices(
    transport: &mut dyn HidTransport,
    is_receiver: bool,
) -> Result<Vec<HidppDeviceInfo>, TransportError> {
    let mut devices = Vec::new();
    if is_receiver {
        for slot in 1..=6 {
            if let Some(info) = probe_slot(transport, slot)? {
                devices.push(info);
            }
        }
    } else if let Some(info) = probe_slot(transport, DIRECT_DEVICE_INDEX)? {
        devices.push(info);
    }
    Ok(devices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{HidTransport, TransportError};
    use std::collections::VecDeque;

    struct MockTransport {
        written: Vec<Vec<u8>>,
        responses: VecDeque<Result<Vec<u8>, TransportError>>,
    }

    impl MockTransport {
        fn new(responses: Vec<Result<Vec<u8>, TransportError>>) -> Self {
            Self {
                written: Vec::new(),
                responses: responses.into(),
            }
        }
    }

    impl HidTransport for MockTransport {
        fn write(&mut self, data: &[u8]) -> Result<usize, TransportError> {
            self.written.push(data.to_vec());
            Ok(data.len())
        }

        fn read_timeout(
            &mut self,
            buf: &mut [u8],
            _timeout_ms: i32,
        ) -> Result<usize, TransportError> {
            match self.responses.pop_front() {
                Some(Ok(pkt)) => {
                    let n = pkt.len().min(buf.len());
                    buf[..n].copy_from_slice(&pkt[..n]);
                    Ok(n)
                }
                Some(Err(e)) => Err(e),
                None => Err(TransportError::Timeout),
            }
        }
    }

    #[test]
    fn probes_direct_device_and_reassembles_multichunk_nul_padded_name() {
        // Full name: "PRO X SUPERLIGHT 2" (18 bytes -> 2 chunks of 16 + 2)
        let mut resp_ver = vec![0u8; 20];
        resp_ver[0..7].copy_from_slice(&[0x11, 0xff, 0x00, 0x1a, 0x04, 0x05, 0x55]);

        let mut resp_feat = vec![0u8; 20];
        resp_feat[0..5].copy_from_slice(&[0x11, 0xff, 0x00, 0x0a, 0x03]); // feature 0x0005 -> idx 0x03

        let mut resp_len = vec![0u8; 20];
        resp_len[0..5].copy_from_slice(&[0x11, 0xff, 0x03, 0x0a, 18]);

        let mut resp_chunk1 = vec![0u8; 20];
        resp_chunk1[0..4].copy_from_slice(&[0x11, 0xff, 0x03, 0x1a]);
        resp_chunk1[4..20].copy_from_slice(b"PRO X SUPERLIGHT");

        let mut resp_chunk2 = vec![0u8; 20];
        resp_chunk2[0..4].copy_from_slice(&[0x11, 0xff, 0x03, 0x1a]);
        resp_chunk2[4..6].copy_from_slice(b" 2"); // remaining bytes are 0x00 NUL-padded

        let mut resp_type = vec![0u8; 20];
        resp_type[0..5].copy_from_slice(&[0x11, 0xff, 0x03, 0x2a, 0x03]); // Mouse

        let mut transport = MockTransport::new(vec![
            Ok(resp_ver),
            Ok(resp_feat),
            Ok(resp_len),
            Ok(resp_chunk1),
            Ok(resp_chunk2),
            Ok(resp_type),
        ]);

        let devices = probe_hidpp_devices(&mut transport, false).unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].slot, 0xff);
        assert_eq!(devices[0].protocol_major, 4);
        assert_eq!(devices[0].protocol_minor, 5);
        assert_eq!(devices[0].name, "PRO X SUPERLIGHT 2");
        assert_eq!(devices[0].device_type, Some(DeviceType::Mouse));
    }

    #[test]
    fn skips_unrelated_async_packets_while_waiting_for_matching_reply() {
        let mut async_notif = vec![0u8; 20];
        async_notif[0..4].copy_from_slice(&[0x11, 0x01, 0x07, 0x00]); // sw_id=0 notification

        let mut resp_ver = vec![0u8; 20];
        resp_ver[0..7].copy_from_slice(&[0x11, 0xff, 0x00, 0x1a, 0x04, 0x02, 0x55]);

        let mut resp_feat = vec![0u8; 20];
        resp_feat[0..5].copy_from_slice(&[0x11, 0xff, 0x00, 0x0a, 0x05]);

        let mut resp_len = vec![0u8; 20];
        resp_len[0..5].copy_from_slice(&[0x11, 0xff, 0x05, 0x0a, 4]);

        let mut resp_chunk = vec![0u8; 20];
        resp_chunk[0..4].copy_from_slice(&[0x11, 0xff, 0x05, 0x1a]);
        resp_chunk[4..8].copy_from_slice(b"G915");

        let mut resp_type = vec![0u8; 20];
        resp_type[0..5].copy_from_slice(&[0x11, 0xff, 0x05, 0x2a, 0x00]); // Keyboard

        let mut transport = MockTransport::new(vec![
            Ok(async_notif),
            Ok(resp_ver),
            Ok(resp_feat),
            Ok(resp_len),
            Ok(resp_chunk),
            Ok(resp_type),
        ]);

        let devices = probe_hidpp_devices(&mut transport, false).unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].name, "G915");
        assert_eq!(devices[0].device_type, Some(DeviceType::Keyboard));
    }

    #[test]
    fn receiver_skips_error_slots_and_returns_active_slots() {
        // Slot 1: HID++ 1.0 error 0x8F (asleep/disconnected)
        let mut slot1_err = vec![0u8; 7];
        slot1_err[0..5].copy_from_slice(&[0x10, 0x01, 0x8f, 0x00, 0x08]);

        // Slot 2: active keyboard "G PRO X TKL"
        let mut slot2_ver = vec![0u8; 20];
        slot2_ver[0..7].copy_from_slice(&[0x11, 0x02, 0x00, 0x1a, 0x04, 0x05, 0x55]);
        let mut slot2_feat = vec![0u8; 20];
        slot2_feat[0..5].copy_from_slice(&[0x11, 0x02, 0x00, 0x0a, 0x02]);
        let mut slot2_len = vec![0u8; 20];
        slot2_len[0..5].copy_from_slice(&[0x11, 0x02, 0x02, 0x0a, 11]);
        let mut slot2_chunk = vec![0u8; 20];
        slot2_chunk[0..4].copy_from_slice(&[0x11, 0x02, 0x02, 0x1a]);
        slot2_chunk[4..15].copy_from_slice(b"G PRO X TKL");
        let mut slot2_type = vec![0u8; 20];
        slot2_type[0..5].copy_from_slice(&[0x11, 0x02, 0x02, 0x2a, 0x00]);

        // Slots 3..=6: timeout (None in queue -> Timeout)
        let mut transport = MockTransport::new(vec![
            Ok(slot1_err),
            Ok(slot2_ver),
            Ok(slot2_feat),
            Ok(slot2_len),
            Ok(slot2_chunk),
            Ok(slot2_type),
        ]);

        let devices = probe_hidpp_devices(&mut transport, true).unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].slot, 2);
        assert_eq!(devices[0].name, "G PRO X TKL");
    }

    #[test]
    fn recognizes_known_receiver_pids_and_rejects_non_receivers() {
        for pid in [
            0xc52b, 0xc52e, 0xc52f, 0xc531, 0xc532, 0xc534, 0xc537, 0xc539, 0xc53a, 0xc53d, 0xc53f,
            0xc541, 0xc545, 0xc547, 0xc548,
        ] {
            assert!(
                is_known_receiver_pid(pid),
                "expected 0x{pid:04x} to be a receiver"
            );
        }
        assert!(!is_known_receiver_pid(0xc092));
        assert!(!is_known_receiver_pid(0x0000));
    }

    #[test]
    fn skips_hidpp1_devices_and_missing_device_name_feature() {
        let mut hidpp1_ver = vec![0u8; 20];
        hidpp1_ver[0..7].copy_from_slice(&[0x11, 0xff, 0x00, 0x1a, 0x01, 0x00, 0x55]);
        let mut transport = MockTransport::new(vec![Ok(hidpp1_ver)]);
        assert!(
            probe_hidpp_devices(&mut transport, false)
                .unwrap()
                .is_empty()
        );

        let mut hidpp2_ver = vec![0u8; 20];
        hidpp2_ver[0..7].copy_from_slice(&[0x11, 0xff, 0x00, 0x1a, 0x04, 0x05, 0x55]);
        let mut missing_feat = vec![0u8; 20];
        missing_feat[0..5].copy_from_slice(&[0x11, 0xff, 0x00, 0x0a, 0x00]);
        let mut transport = MockTransport::new(vec![Ok(hidpp2_ver), Ok(missing_feat)]);
        assert!(
            probe_hidpp_devices(&mut transport, false)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn propagates_transport_errors_and_handles_hidpp2_error_frame() {
        let mut transport = MockTransport::new(vec![Err(TransportError::PermissionDenied)]);
        assert_eq!(
            probe_hidpp_devices(&mut transport, false),
            Err(TransportError::PermissionDenied)
        );

        let mut hidpp2_err = vec![0u8; 20];
        hidpp2_err[0..6].copy_from_slice(&[0x11, 0xff, 0xff, 0x00, 0x1a, 0x02]);
        let mut transport = MockTransport::new(vec![Ok(hidpp2_err)]);
        assert!(
            probe_hidpp_devices(&mut transport, false)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn stops_skipping_after_max_skipped_packets_and_trims_embedded_trailing_nuls() {
        let notif = vec![
            0x11, 0x01, 0x07, 0x00, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        let mut resp_ver = vec![0u8; 20];
        resp_ver[0..7].copy_from_slice(&[0x11, 0xff, 0x00, 0x1a, 0x04, 0x05, 0x55]);
        let mut packets: Vec<Result<Vec<u8>, TransportError>> =
            std::iter::repeat_n(Ok(notif), MAX_SKIPPED_PACKETS).collect();
        packets.push(Ok(resp_ver));
        let mut transport = MockTransport::new(packets);
        assert!(
            probe_hidpp_devices(&mut transport, false)
                .unwrap()
                .is_empty()
        );

        // Also verify trailing NULs within reported name_len are stripped and Unknown(99) maps.
        let mut ver = vec![0u8; 20];
        ver[0..7].copy_from_slice(&[0x11, 0xff, 0x00, 0x1a, 0x04, 0x05, 0x55]);
        let mut feat = vec![0u8; 20];
        feat[0..5].copy_from_slice(&[0x11, 0xff, 0x00, 0x0a, 0x01]);
        let mut len = vec![0u8; 20];
        len[0..5].copy_from_slice(&[0x11, 0xff, 0x01, 0x0a, 6]);
        let mut chunk = vec![0u8; 20];
        chunk[0..4].copy_from_slice(&[0x11, 0xff, 0x01, 0x1a]);
        chunk[4..10].copy_from_slice(b"MX\0\0\0\0");
        let mut typ = vec![0u8; 20];
        typ[0..5].copy_from_slice(&[0x11, 0xff, 0x01, 0x2a, 99]);

        let mut transport =
            MockTransport::new(vec![Ok(ver), Ok(feat), Ok(len), Ok(chunk), Ok(typ)]);
        let devices = probe_hidpp_devices(&mut transport, false).unwrap();
        assert_eq!(devices[0].name, "MX");
        assert_eq!(devices[0].device_type, Some(DeviceType::Unknown(99)));
    }

    #[test]
    fn skips_reply_with_wrong_function_id_on_same_feature_and_sw_id() {
        let mut wrong_func = vec![0u8; 20];
        wrong_func[0..5].copy_from_slice(&[0x11, 0xff, 0x03, 0x2a, 0x99]);

        let mut real_reply = vec![0u8; 20];
        real_reply[0..6].copy_from_slice(&[0x11, 0xff, 0x03, 0x1a, b'O', b'K']);

        let mut transport = MockTransport::new(vec![Ok(wrong_func), Ok(real_reply)]);
        let reply = send_and_receive(&mut transport, 0xff, 0x03, 0x01, &[0x00])
            .unwrap()
            .expect("expected real reply after skipping wrong function_id");
        assert_eq!(&reply[4..6], b"OK");
    }

    #[test]
    fn skips_foreign_hidpp2_error_with_different_sw_id_before_real_reply() {
        // Foreign HID++ 2.0 0xFF error for same device/feature/function, but sw_id=0x05 != SW_ID (0x0A)
        let mut foreign_err = vec![0u8; 20];
        foreign_err[0..6].copy_from_slice(&[0x11, 0xff, 0xff, 0x03, 0x15, 0x02]);

        // Also skip a foreign HID++ 1.0 0x8F error on a different feature index (0x01 != 0x03)
        let mut foreign_hidpp1_err = vec![0u8; 7];
        foreign_hidpp1_err[0..5].copy_from_slice(&[0x10, 0xff, 0x8f, 0x01, 0x08]);

        let mut real_reply = vec![0u8; 20];
        real_reply[0..6].copy_from_slice(&[0x11, 0xff, 0x03, 0x1a, b'O', b'K']);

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
        let mut ok_reply = vec![0u8; LONG_REPORT_LEN];
        ok_reply[0..6].copy_from_slice(&[0x11, 0xff, 0x03, 0x1a, 0x12, 0x34]);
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
        for (code, expected_msg) in [
            (0x02u8, "invalid argument"),
            (0x03u8, "out of range"),
            (0x08u8, "device busy"),
        ] {
            let mut err_frame = vec![0u8; LONG_REPORT_LEN];
            err_frame[0..6].copy_from_slice(&[0x11, 0xff, 0xff, 0x03, 0x1a, code]);
            let mut transport = MockTransport::new(vec![Ok(err_frame)]);
            assert_eq!(
                send_and_receive_checked(&mut transport, 0xff, 0x03, 0x01, &[]),
                Err(HidppCallError::Hidpp2 { code })
            );
            assert_eq!(format_hidpp2_error(code), expected_msg);
        }

        // Remaining format_hidpp2_error mappings
        assert_eq!(format_hidpp2_error(0x01), "unknown error");
        assert_eq!(format_hidpp2_error(0x04), "hardware error");
        assert_eq!(format_hidpp2_error(0x05), "Logitech internal error");
        assert_eq!(format_hidpp2_error(0x06), "invalid feature index");
        assert_eq!(format_hidpp2_error(0x07), "invalid function ID");
        assert_eq!(format_hidpp2_error(0x09), "unsupported");
        assert_eq!(format_hidpp2_error(0x7F), "protocol error");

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
}
