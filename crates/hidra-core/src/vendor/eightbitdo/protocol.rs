use crate::backend::{HidTransport, TransportError};
use crate::vendor::eightbitdo::pids::{omits_tx_length_byte, uses_payload_crc};

/// Fixed HID report length used by 8BitDo's vendor protocol.
pub const REPORT_LEN: usize = 64;
/// Outbound HID report ID for 8BitDo vendor commands.
pub const REPORT_ID_OUT: u8 = 0x81;
/// Inbound HID report ID for 8BitDo vendor responses.
pub const REPORT_ID_IN: u8 = 0x02;
/// Vendor protocol channel for configuration and firmware metadata commands.
pub const CHANNEL_CONFIG: u8 = 0x04;
/// Vendor protocol channel for device info / PID resolution commands.
pub const CHANNEL_INFO: u8 = 0x05;
/// Byte length of the little-endian 8BitDo vendor command header.
pub const HEADER_LEN: usize = 16;
/// Maximum payload bytes accepted by 8BitDo vendor frames.
pub const MAX_PAYLOAD_LEN: usize = 32;
/// Channel `0x05` command to query the active controller PID behind a receiver or device.
pub const CMD_GET_DEVICE_PID1: u16 = 0x0008;
/// Channel `0x04` command to initiate a configuration session.
pub const CMD_START_CONFIG: u16 = 0x0013;
/// Sub-command for `CMD_START_CONFIG`.
pub const SUBCMD_START_CONFIG: u16 = 0x0001;
/// Channel `0x04` command to read the device boot/firmware version.
pub const CMD_GET_BOOT_VERSION: u16 = 0x0014;

const MAX_SKIPPED_PACKETS: usize = 32;
const TIMEOUT_INFO_MS: i32 = 200;
const TIMEOUT_CONFIG_MS: i32 = 150;
const MODBUS_POLY_REFLECTED: u16 = 0xA001;

/// Errors returned when constructing an 8BitDo vendor HID frame.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    #[error("payload length {len} exceeds maximum {max} bytes")]
    PayloadTooLarge { len: usize, max: usize },
}

/// Metadata extracted by probing an 8BitDo HID interface over vendor channels `0x05` and `0x04`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EightBitDoProbeInfo {
    pub resolved_pid: Option<u16>,
    pub firmware_version: Option<String>,
}

/// Computes the CRC-16/MODBUS checksum (init `0xFFFF`, reflected polynomial `0xA001`, no final XOR).
pub fn crc16_modbus(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for &byte in data {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            if crc & 0x0001 != 0 {
                crc = (crc >> 1) ^ MODBUS_POLY_REFLECTED;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

fn write_header(
    dst: &mut [u8],
    cmd: u16,
    sub_cmd: u16,
    data_len: u16,
    payload_crc16: u16,
    param1: u32,
    param2: u32,
) {
    dst[0..2].copy_from_slice(&cmd.to_le_bytes());
    dst[2..4].copy_from_slice(&sub_cmd.to_le_bytes());
    dst[4..6].copy_from_slice(&data_len.to_le_bytes());
    dst[6..8].copy_from_slice(&payload_crc16.to_le_bytes());
    dst[8..12].copy_from_slice(&param1.to_le_bytes());
    dst[12..16].copy_from_slice(&param2.to_le_bytes());
}

/// Builds a 64-byte channel `0x05` (`CHANNEL_INFO`) outbound HID frame.
pub fn build_info_frame(
    cmd: u16,
    sub_cmd: u16,
    data_len: u16,
    param1: u32,
    param2: u32,
    payload: &[u8],
) -> Result<[u8; REPORT_LEN], FrameError> {
    if payload.len() > MAX_PAYLOAD_LEN {
        return Err(FrameError::PayloadTooLarge {
            len: payload.len(),
            max: MAX_PAYLOAD_LEN,
        });
    }

    let mut frame = [0u8; REPORT_LEN];
    frame[0] = REPORT_ID_OUT;
    frame[1] = CHANNEL_INFO;
    write_header(
        &mut frame[2..2 + HEADER_LEN],
        cmd,
        sub_cmd,
        data_len,
        0,
        param1,
        param2,
    );
    let payload_start = 2 + HEADER_LEN;
    frame[payload_start..payload_start + payload.len()].copy_from_slice(payload);
    Ok(frame)
}

/// Builds a 64-byte channel `0x04` (`CHANNEL_CONFIG`) outbound HID frame for `usb_pid`.
pub fn build_config_frame(
    usb_pid: u16,
    cmd: u16,
    sub_cmd: u16,
    param1: u32,
    param2: u32,
    payload: &[u8],
) -> Result<[u8; REPORT_LEN], FrameError> {
    if payload.len() > MAX_PAYLOAD_LEN {
        return Err(FrameError::PayloadTooLarge {
            len: payload.len(),
            max: MAX_PAYLOAD_LEN,
        });
    }

    let mut frame = [0u8; REPORT_LEN];
    frame[0] = REPORT_ID_OUT;
    let payload_crc16 = if uses_payload_crc(usb_pid) {
        crc16_modbus(payload)
    } else {
        0
    };
    let channel_offset = if omits_tx_length_byte(usb_pid) {
        1
    } else {
        frame[1] = (1 + HEADER_LEN + payload.len()) as u8;
        2
    };
    frame[channel_offset] = CHANNEL_CONFIG;
    let header_start = channel_offset + 1;
    write_header(
        &mut frame[header_start..header_start + HEADER_LEN],
        cmd,
        sub_cmd,
        payload.len() as u16,
        payload_crc16,
        param1,
        param2,
    );
    let payload_start = header_start + HEADER_LEN;
    frame[payload_start..payload_start + payload.len()].copy_from_slice(payload);
    Ok(frame)
}

fn u16_le(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

enum PacketMatch<T> {
    Matched(T),
    Reject,
    Skip,
}

fn send_and_receive<T>(
    transport: &mut dyn HidTransport,
    frame: &[u8; REPORT_LEN],
    timeout_ms: i32,
    mut match_packet: impl FnMut(&[u8]) -> PacketMatch<T>,
) -> Result<Option<T>, TransportError> {
    transport.write(frame)?;

    for _ in 0..MAX_SKIPPED_PACKETS {
        let mut buf = [0u8; REPORT_LEN];
        let n = match transport.read_timeout(&mut buf, timeout_ms) {
            Ok(n) => n,
            Err(TransportError::Timeout) => return Ok(None),
            Err(err) => return Err(err),
        };

        let pkt = &buf[..n.min(REPORT_LEN)];
        if pkt.is_empty() || pkt[0] != REPORT_ID_IN {
            continue;
        }

        match match_packet(pkt) {
            PacketMatch::Matched(val) => return Ok(Some(val)),
            PacketMatch::Reject => return Ok(None),
            PacketMatch::Skip => continue,
        }
    }

    Ok(None)
}

fn parse_pid_response(pkt: &[u8]) -> PacketMatch<Option<u16>> {
    if pkt.len() < 21
        || pkt[1] != CHANNEL_INFO
        || pkt[2] != 0x00
        || u16_le(&pkt[3..5]) != 0x0000
        || u16_le(&pkt[5..7]) != CMD_GET_DEVICE_PID1
    {
        return PacketMatch::Skip;
    }

    let pid = u16_le(&pkt[19..21]);
    PacketMatch::Matched((pid != 0).then_some(pid))
}

fn parse_start_config_response(pkt: &[u8]) -> PacketMatch<()> {
    if pkt.len() >= 18
        && pkt[1] == CHANNEL_CONFIG
        && u16_le(&pkt[2..4]) == 0x0004
        && u16_le(&pkt[4..6]) == CMD_START_CONFIG
    {
        PacketMatch::Matched(())
    } else {
        PacketMatch::Skip
    }
}

fn parse_boot_version_response(pkt: &[u8], usb_pid: u16) -> PacketMatch<String> {
    if pkt.len() < 18
        || pkt[1] != CHANNEL_CONFIG
        || u16_le(&pkt[2..4]) != 0x0004
        || u16_le(&pkt[4..6]) != CMD_GET_BOOT_VERSION
    {
        return PacketMatch::Skip;
    }

    let data_len = usize::from(u16_le(&pkt[6..8]));
    let resp_crc = u16_le(&pkt[8..10]);
    if !(2..=MAX_PAYLOAD_LEN).contains(&data_len) || 18 + data_len > pkt.len() {
        return PacketMatch::Reject;
    }

    if uses_payload_crc(usb_pid)
        && resp_crc != 0
        && crc16_modbus(&pkt[18..18 + data_len]) != resp_crc
    {
        return PacketMatch::Reject;
    }

    let raw_ver = u16_le(&pkt[18..20]);
    if raw_ver == 0x0000 || raw_ver == 0xFFFF {
        return PacketMatch::Reject;
    }

    PacketMatch::Matched(format!("8BitDo FW {}.{:02}", raw_ver / 100, raw_ver % 100))
}

/// Probes an 8BitDo HID interface with read-only `getDevicePID1`, `StartConfig`, and `getBootVersion`.
pub fn probe_eightbitdo_device(
    transport: &mut dyn HidTransport,
    usb_pid: u16,
) -> Result<Option<EightBitDoProbeInfo>, TransportError> {
    let pid_frame = build_info_frame(CMD_GET_DEVICE_PID1, 0, 4, 4, 0, &[])
        .map_err(|err| TransportError::Io(err.to_string()))?;
    let resolved_pid =
        send_and_receive(transport, &pid_frame, TIMEOUT_INFO_MS, parse_pid_response)?.flatten();

    let start_frame = build_config_frame(usb_pid, CMD_START_CONFIG, SUBCMD_START_CONFIG, 0, 0, &[])
        .map_err(|err| TransportError::Io(err.to_string()))?;
    let start_config_acked = send_and_receive(
        transport,
        &start_frame,
        TIMEOUT_CONFIG_MS,
        parse_start_config_response,
    )?
    .is_some();

    let firmware_version = if start_config_acked {
        let ver_frame = build_config_frame(usb_pid, CMD_GET_BOOT_VERSION, 0, 0, 0, &[])
            .map_err(|err| TransportError::Io(err.to_string()))?;
        send_and_receive(transport, &ver_frame, TIMEOUT_CONFIG_MS, |pkt| {
            parse_boot_version_response(pkt, usb_pid)
        })?
    } else {
        None
    };

    if resolved_pid.is_none() && !start_config_acked {
        return Ok(None);
    }

    Ok(Some(EightBitDoProbeInfo {
        resolved_pid,
        firmware_version,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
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
                Some(Err(err)) => Err(err),
                None => Err(TransportError::Timeout),
            }
        }
    }

    fn config_rx(cmd: u16, payload: &[u8], with_crc: bool) -> Vec<u8> {
        let mut rx = vec![0u8; REPORT_LEN];
        rx[0] = REPORT_ID_IN;
        rx[1] = CHANNEL_CONFIG;
        rx[2..4].copy_from_slice(&0x0004u16.to_le_bytes());
        rx[4..6].copy_from_slice(&cmd.to_le_bytes());
        rx[6..8].copy_from_slice(&(payload.len() as u16).to_le_bytes());
        let crc = if with_crc { crc16_modbus(payload) } else { 0 };
        rx[8..10].copy_from_slice(&crc.to_le_bytes());
        rx[18..18 + payload.len()].copy_from_slice(payload);
        rx
    }

    fn pid_rx(pid: u16) -> Vec<u8> {
        let mut rx = vec![0u8; REPORT_LEN];
        rx[0..19].copy_from_slice(&[
            0x02, 0x05, 0x00, 0x00, 0x00, 0x08, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00,
        ]);
        rx[19..21].copy_from_slice(&pid.to_le_bytes());
        rx
    }

    #[test]
    fn computes_crc16_modbus_standard_vectors() {
        assert_eq!(crc16_modbus(&[]), 0xFFFF);
        assert_eq!(crc16_modbus(b"123456789"), 0x4B37);
        assert_eq!(crc16_modbus(&[0u8; 4]), 0x2400);
    }

    #[test]
    fn builds_channel_04_frames_with_and_without_length_byte_and_crc_and_rejects_oversized_payload()
    {
        let f_idle =
            build_config_frame(0x3109, CMD_START_CONFIG, SUBCMD_START_CONFIG, 0, 0, &[]).unwrap();
        assert_eq!(
            &f_idle[..19],
            &[
                0x81, 0x11, 0x04, 0x13, 0x00, 0x01, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00,
            ]
        );

        let f_pro3 = build_config_frame(
            0x6009,
            CMD_START_CONFIG,
            SUBCMD_START_CONFIG,
            0,
            0,
            &[0xAA, 0xBB],
        )
        .unwrap();
        let expected_crc = crc16_modbus(&[0xAA, 0xBB]).to_le_bytes();
        assert_eq!(
            &f_pro3[..10],
            &[
                0x81,
                0x04,
                0x13,
                0x00,
                0x01,
                0x00,
                0x02,
                0x00,
                expected_crc[0],
                expected_crc[1]
            ]
        );
        assert_eq!(&f_pro3[18..20], &[0xAA, 0xBB]);

        let f_3012 =
            build_config_frame(0x3012, CMD_START_CONFIG, SUBCMD_START_CONFIG, 0, 0, &[]).unwrap();
        assert_eq!(
            &f_3012[..11],
            &[
                0x81, 0x11, 0x04, 0x13, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00
            ]
        );

        assert_eq!(
            build_config_frame(0x3109, CMD_START_CONFIG, 0, 0, 0, &[0u8; 33]),
            Err(FrameError::PayloadTooLarge { len: 33, max: 32 })
        );
    }

    #[test]
    fn builds_channel_05_get_device_pid1_frame_matching_captured_hardware_tx() {
        let frame = build_info_frame(CMD_GET_DEVICE_PID1, 0, 4, 4, 0, &[]).unwrap();
        assert_eq!(
            &frame[..18],
            &[
                0x81, 0x05, 0x08, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00
            ]
        );
        assert!(frame[18..].iter().all(|&b| b == 0));
    }

    #[test]
    fn parses_captured_live_pid_responses_when_config_channel_times_out() {
        let mut t_idle = MockTransport::new(vec![Ok(pid_rx(0x3013))]);
        assert_eq!(
            probe_eightbitdo_device(&mut t_idle, 0x3109).unwrap(),
            Some(EightBitDoProbeInfo {
                resolved_pid: Some(0x3013),
                firmware_version: None
            })
        );
        assert_eq!(t_idle.written.len(), 2);

        let mut t_wired = MockTransport::new(vec![Ok(pid_rx(0x3012))]);
        assert_eq!(
            probe_eightbitdo_device(&mut t_wired, 0x3012).unwrap(),
            Some(EightBitDoProbeInfo {
                resolved_pid: Some(0x3012),
                firmware_version: None
            })
        );
    }

    #[test]
    fn probes_full_dual_channel_flow_with_firmware_version_and_crc_validation() {
        let mut transport = MockTransport::new(vec![
            Ok(pid_rx(0x6009)),
            Ok(config_rx(CMD_START_CONFIG, &[], false)),
            Ok(config_rx(CMD_GET_BOOT_VERSION, &105u16.to_le_bytes(), true)),
        ]);
        assert_eq!(
            probe_eightbitdo_device(&mut transport, 0x6009).unwrap(),
            Some(EightBitDoProbeInfo {
                resolved_pid: Some(0x6009),
                firmware_version: Some("8BitDo FW 1.05".to_string()),
            })
        );
        assert_eq!(transport.written.len(), 3);
    }

    #[test]
    fn rejects_corrupted_crc_and_sentinel_or_short_boot_version_without_losing_pid() {
        let mut bad_crc = config_rx(CMD_GET_BOOT_VERSION, &105u16.to_le_bytes(), true);
        bad_crc[8] ^= 0xFF;
        let mut t_bad = MockTransport::new(vec![
            Ok(pid_rx(0x3013)),
            Ok(config_rx(CMD_START_CONFIG, &[], false)),
            Ok(bad_crc),
        ]);
        assert_eq!(
            probe_eightbitdo_device(&mut t_bad, 0x3109).unwrap(),
            Some(EightBitDoProbeInfo {
                resolved_pid: Some(0x3013),
                firmware_version: None
            })
        );

        for bad_payload in [
            &0u16.to_le_bytes()[..],
            &0xFFFFu16.to_le_bytes()[..],
            &[0x01][..],
        ] {
            let mut t = MockTransport::new(vec![
                Ok(pid_rx(0x3012)),
                Ok(config_rx(CMD_START_CONFIG, &[], false)),
                Ok(config_rx(CMD_GET_BOOT_VERSION, bad_payload, false)),
            ]);
            assert_eq!(
                probe_eightbitdo_device(&mut t, 0x3012).unwrap(),
                Some(EightBitDoProbeInfo {
                    resolved_pid: Some(0x3012),
                    firmware_version: None
                })
            );
        }

        let truncated =
            config_rx(CMD_GET_BOOT_VERSION, &105u16.to_le_bytes(), false)[..19].to_vec();
        let mut t_trunc = MockTransport::new(vec![
            Ok(pid_rx(0x3012)),
            Ok(config_rx(CMD_START_CONFIG, &[], false)),
            Ok(truncated),
        ]);
        assert_eq!(
            probe_eightbitdo_device(&mut t_trunc, 0x3012).unwrap(),
            Some(EightBitDoProbeInfo {
                resolved_pid: Some(0x3012),
                firmware_version: None
            })
        );
    }

    #[test]
    fn skips_async_gamepad_reports_and_stops_at_max_skipped_packets() {
        let gamepad_report = vec![0x03u8; 16];
        let mut t_ok = MockTransport::new(vec![
            Ok(gamepad_report.clone()),
            Ok(gamepad_report.clone()),
            Ok(pid_rx(0x3012)),
        ]);
        assert_eq!(
            probe_eightbitdo_device(&mut t_ok, 0x3012).unwrap(),
            Some(EightBitDoProbeInfo {
                resolved_pid: Some(0x3012),
                firmware_version: None
            })
        );

        let mut flood: Vec<Result<Vec<u8>, TransportError>> =
            std::iter::repeat_n(Ok(gamepad_report), MAX_SKIPPED_PACKETS).collect();
        flood.push(Ok(pid_rx(0x3012))); // 33rd packet must not be read for channel 0x05
        let mut t_flood = MockTransport::new(flood);
        assert_eq!(probe_eightbitdo_device(&mut t_flood, 0x3012).unwrap(), None);
    }

    #[test]
    fn handles_zero_pid_start_config_only_total_timeout_and_transport_errors() {
        let mut t_sc_only = MockTransport::new(vec![
            Ok(pid_rx(0x0000)),
            Ok(config_rx(CMD_START_CONFIG, &[], false)),
        ]);
        assert_eq!(
            probe_eightbitdo_device(&mut t_sc_only, 0x3109).unwrap(),
            Some(EightBitDoProbeInfo {
                resolved_pid: None,
                firmware_version: None
            })
        );

        let mut t_none = MockTransport::new(vec![]);
        assert_eq!(probe_eightbitdo_device(&mut t_none, 0x3109).unwrap(), None);

        let mut t_perm = MockTransport::new(vec![Err(TransportError::PermissionDenied)]);
        assert_eq!(
            probe_eightbitdo_device(&mut t_perm, 0x3109),
            Err(TransportError::PermissionDenied)
        );

        let mut t_io = MockTransport::new(vec![Err(TransportError::Io("disconnected".into()))]);
        assert_eq!(
            probe_eightbitdo_device(&mut t_io, 0x3109),
            Err(TransportError::Io("disconnected".into()))
        );
    }
}
