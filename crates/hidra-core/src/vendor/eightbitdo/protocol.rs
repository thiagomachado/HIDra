use crate::backend::{HidTransport, TransportError};
use crate::capabilities::{
    BatteryChargeState, BatteryStatus, DeviceCapability, FirmwareComponent, FirmwareEntityType,
    FirmwareInfo, InspectionDetails, ProfileMode, ProfileSummary,
};
use crate::vendor::eightbitdo::pids::{PID_IDLE, omits_tx_length_byte, uses_payload_crc};
use crate::vendor::eightbitdo::warning_from_transport_error;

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
/// Channel `0x04` command to read the currently active onboard profile slot.
pub const CMD_GET_CURRENT_SLOT: u16 = 0x0002;
/// HID report ID used by 8BitDo's legacy 34-byte telemetry protocol.
pub const LEGACY_REPORT_ID: u8 = 0x52;
/// Fixed frame length for legacy `0x52` commands (`1` report ID byte + `33` payload bytes).
pub const LEGACY_FRAME_LEN: usize = 34;
/// Legacy `0x52` opcode to query battery percentage and charging state.
pub const CMD_LEGACY_GET_BATTERY: u8 = 0x06;
/// Legacy `0x52` opcode to query the active onboard profile name across up to 3 chunks.
pub const CMD_LEGACY_GET_PROFILE_NAME: u8 = 0x80;

const MAX_SKIPPED_PACKETS: usize = 32;
const TIMEOUT_INFO_MS: i32 = 200;
const TIMEOUT_CONFIG_MS: i32 = 150;
const MODBUS_POLY_REFLECTED: u16 = 0xA001;
const LEGACY_PROFILE_CHUNK_ENDS: [usize; 3] = [32, 32, 6];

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

fn read_matching_packet<T>(
    transport: &mut dyn HidTransport,
    timeout_ms: i32,
    mut match_packet: impl FnMut(&[u8]) -> PacketMatch<T>,
) -> Result<Option<T>, TransportError> {
    for _ in 0..MAX_SKIPPED_PACKETS {
        let mut buf = [0u8; REPORT_LEN];
        let n = match transport.read_timeout(&mut buf, timeout_ms) {
            Ok(n) => n,
            Err(TransportError::Timeout) => return Ok(None),
            Err(err) => return Err(err),
        };

        let pkt = &buf[..n.min(REPORT_LEN)];
        if pkt.is_empty() {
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

fn send_and_receive<T>(
    transport: &mut dyn HidTransport,
    frame: &[u8; REPORT_LEN],
    timeout_ms: i32,
    mut match_packet: impl FnMut(&[u8]) -> PacketMatch<T>,
) -> Result<Option<T>, TransportError> {
    transport.write(frame)?;
    read_matching_packet(transport, timeout_ms, |pkt| {
        if pkt[0] != REPORT_ID_IN {
            PacketMatch::Skip
        } else {
            match_packet(pkt)
        }
    })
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

fn parse_config_payload(
    pkt: &[u8],
    expected_cmd: u16,
    min_payload_len: usize,
    usb_pid: u16,
) -> PacketMatch<&[u8]> {
    if pkt.len() < 18
        || pkt[1] != CHANNEL_CONFIG
        || u16_le(&pkt[2..4]) != 0x0004
        || u16_le(&pkt[4..6]) != expected_cmd
    {
        return PacketMatch::Skip;
    }

    let data_len = usize::from(u16_le(&pkt[6..8]));
    let resp_crc = u16_le(&pkt[8..10]);
    if data_len < min_payload_len || data_len > MAX_PAYLOAD_LEN || 18 + data_len > pkt.len() {
        return PacketMatch::Reject;
    }

    if uses_payload_crc(usb_pid)
        && resp_crc != 0
        && crc16_modbus(&pkt[18..18 + data_len]) != resp_crc
    {
        return PacketMatch::Reject;
    }

    PacketMatch::Matched(&pkt[18..18 + data_len])
}

fn parse_boot_version_response(pkt: &[u8], usb_pid: u16) -> PacketMatch<String> {
    let payload = match parse_config_payload(pkt, CMD_GET_BOOT_VERSION, 2, usb_pid) {
        PacketMatch::Matched(payload) => payload,
        PacketMatch::Reject => return PacketMatch::Reject,
        PacketMatch::Skip => return PacketMatch::Skip,
    };

    let raw_ver = u16_le(&payload[0..2]);
    if raw_ver == 0x0000 || raw_ver == 0xFFFF {
        return PacketMatch::Reject;
    }

    PacketMatch::Matched(format!("8BitDo FW {}.{:02}", raw_ver / 100, raw_ver % 100))
}

fn parse_current_slot_response(pkt: &[u8], usb_pid: u16) -> PacketMatch<u8> {
    let payload = match parse_config_payload(pkt, CMD_GET_CURRENT_SLOT, 2, usb_pid) {
        PacketMatch::Matched(payload) => payload,
        PacketMatch::Reject => return PacketMatch::Reject,
        PacketMatch::Skip => return PacketMatch::Skip,
    };

    let slot = u16_le(&payload[0..2]);
    if slot == 0xFFFF || slot > u16::from(u8::MAX) {
        return PacketMatch::Reject;
    }

    PacketMatch::Matched(slot as u8)
}

fn build_legacy_frame(opcode: u8) -> [u8; LEGACY_FRAME_LEN] {
    let mut frame = [0u8; LEGACY_FRAME_LEN];
    frame[0] = LEGACY_REPORT_ID;
    frame[1] = opcode;
    frame
}

fn legacy_payload(pkt: &[u8], opcode: u8, min_payload_len: usize) -> Option<&[u8]> {
    if pkt.len() > min_payload_len && pkt[0] == LEGACY_REPORT_ID && pkt[1] == opcode {
        Some(&pkt[1..])
    } else if pkt.len() >= min_payload_len && pkt[0] == opcode {
        Some(pkt)
    } else {
        None
    }
}

fn parse_legacy_battery_response(pkt: &[u8]) -> PacketMatch<BatteryStatus> {
    let Some(payload) = legacy_payload(pkt, CMD_LEGACY_GET_BATTERY, 16) else {
        return PacketMatch::Skip;
    };

    let raw_pct = payload[1];
    if raw_pct > 100 {
        return PacketMatch::Reject;
    }

    let charging_state = match payload[2] {
        0 => BatteryChargeState::Discharging,
        1 => BatteryChargeState::Charging,
        2 => BatteryChargeState::Full,
        other => BatteryChargeState::Unknown(other),
    };

    PacketMatch::Matched(BatteryStatus {
        percentage: Some(raw_pct),
        level: None,
        charging_state,
    })
}

fn query_legacy_profile_name(
    transport: &mut dyn HidTransport,
) -> Result<Option<String>, TransportError> {
    let frame = build_legacy_frame(CMD_LEGACY_GET_PROFILE_NAME);
    transport.write(&frame)?;

    let mut raw_name = Vec::with_capacity(61);
    for end in LEGACY_PROFILE_CHUNK_ENDS {
        let chunk = read_matching_packet(transport, TIMEOUT_CONFIG_MS, |pkt| {
            let Some(payload) = legacy_payload(pkt, CMD_LEGACY_GET_PROFILE_NAME, end) else {
                return PacketMatch::Skip;
            };
            PacketMatch::Matched((payload[2], payload[3..end].to_vec()))
        })?;

        let Some((continuation, bytes)) = chunk else {
            break;
        };
        raw_name.extend_from_slice(&bytes);
        if continuation != 0x01 {
            break;
        }
    }

    let end = raw_name
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(raw_name.len());
    let trimmed = std::str::from_utf8(&raw_name[..end])
        .ok()
        .map(|s| s.trim_end().to_string())
        .filter(|s| !s.is_empty());

    Ok(trimmed)
}

fn record_firmware(details: &mut InspectionDetails, version: String) {
    if !details.capabilities.contains(&DeviceCapability::Firmware) {
        details.capabilities.push(DeviceCapability::Firmware);
    }
    details.telemetry.firmware = Some(FirmwareInfo {
        components: vec![FirmwareComponent {
            entity_type: FirmwareEntityType::Main,
            prefix: None,
            version,
        }],
    });
}

pub(crate) fn seed_inspection_details(seed_firmware: Option<&str>) -> InspectionDetails {
    let mut details = InspectionDetails::default();
    if let Some(version) = seed_firmware.filter(|v| !v.is_empty()) {
        record_firmware(&mut details, version.to_string());
    }
    details
}

fn record_transport_error(details: &mut InspectionDetails, err: TransportError) -> bool {
    match err {
        TransportError::Timeout => false,
        other => {
            details.warnings.push(warning_from_transport_error(other));
            true
        }
    }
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

/// Inspects read-only capabilities and telemetry for an 8BitDo HID device.
pub fn inspect_eightbitdo_device(
    transport: &mut dyn HidTransport,
    usb_pid: u16,
    seed_firmware: Option<&str>,
) -> InspectionDetails {
    let mut details = seed_inspection_details(seed_firmware);

    let Ok(start_frame) =
        build_config_frame(usb_pid, CMD_START_CONFIG, SUBCMD_START_CONFIG, 0, 0, &[])
    else {
        return details;
    };

    let start_acked = match send_and_receive(
        transport,
        &start_frame,
        TIMEOUT_CONFIG_MS,
        parse_start_config_response,
    ) {
        Ok(acked) => acked.is_some(),
        Err(err) => {
            if record_transport_error(&mut details, err) {
                return details;
            }
            false
        }
    };

    if start_acked {
        if details.telemetry.firmware.is_none()
            && let Ok(ver_frame) = build_config_frame(usb_pid, CMD_GET_BOOT_VERSION, 0, 0, 0, &[])
        {
            match send_and_receive(transport, &ver_frame, TIMEOUT_CONFIG_MS, |pkt| {
                parse_boot_version_response(pkt, usb_pid)
            }) {
                Ok(Some(version)) => record_firmware(&mut details, version),
                Ok(None) => {}
                Err(err) => {
                    if record_transport_error(&mut details, err) {
                        return details;
                    }
                }
            }
        }

        if let Ok(slot_frame) =
            build_config_frame(usb_pid, CMD_GET_CURRENT_SLOT, 0, 0x14, 0, &[0u8; 0x14])
        {
            match send_and_receive(transport, &slot_frame, TIMEOUT_CONFIG_MS, |pkt| {
                parse_current_slot_response(pkt, usb_pid)
            }) {
                Ok(Some(slot)) => {
                    details
                        .capabilities
                        .push(DeviceCapability::OnboardProfiles {
                            slot_count: Some(3),
                        });
                    details.telemetry.profile = Some(ProfileSummary {
                        active_slot: Some(slot),
                        name: None,
                        mode: Some(ProfileMode::Onboard),
                    });
                }
                Ok(None) => {}
                Err(err) => {
                    if record_transport_error(&mut details, err) {
                        return details;
                    }
                }
            }
        }
    }

    if usb_pid != PID_IDLE {
        let bat_frame = build_legacy_frame(CMD_LEGACY_GET_BATTERY);
        match transport.write(&bat_frame).and_then(|_| {
            read_matching_packet(transport, TIMEOUT_CONFIG_MS, parse_legacy_battery_response)
        }) {
            Ok(Some(battery)) => {
                details.capabilities.push(DeviceCapability::Battery);
                details.telemetry.battery = Some(battery);
            }
            Ok(None) => {}
            Err(err) => {
                if record_transport_error(&mut details, err) {
                    return details;
                }
            }
        }

        match query_legacy_profile_name(transport) {
            Ok(Some(name)) => {
                if !details
                    .capabilities
                    .iter()
                    .any(|cap| matches!(cap, DeviceCapability::OnboardProfiles { .. }))
                {
                    details
                        .capabilities
                        .push(DeviceCapability::OnboardProfiles { slot_count: None });
                }
                let profile = details.telemetry.profile.get_or_insert(ProfileSummary {
                    active_slot: None,
                    name: None,
                    mode: None,
                });
                profile.name = Some(name);
            }
            Ok(None) => {}
            Err(err) => {
                let _ = record_transport_error(&mut details, err);
            }
        }
    }

    details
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

    #[test]
    fn inspects_channel_04_boot_version_and_current_slot_with_crc_and_tx_length_byte() {
        use crate::capabilities::{
            DeviceCapability, FirmwareComponent, FirmwareEntityType, FirmwareInfo, ProfileMode,
            ProfileSummary,
        };

        let mut start_cfg_ack = vec![0u8; 64];
        start_cfg_ack[0..6].copy_from_slice(&[0x02, 0x04, 0x04, 0x00, 0x13, 0x00]);

        let mut slot_payload = [0u8; 0x14];
        slot_payload[0..2].copy_from_slice(&2u16.to_le_bytes());

        let mut transport = MockTransport::new(vec![
            Ok(start_cfg_ack),
            Ok(config_rx(CMD_GET_BOOT_VERSION, &105u16.to_le_bytes(), true)),
            Ok(config_rx(CMD_GET_CURRENT_SLOT, &slot_payload, true)),
        ]);

        let details = inspect_eightbitdo_device(&mut transport, 0x3109, None);
        assert_eq!(transport.written.len(), 3);

        let slot_tx = &transport.written[2];
        assert_eq!(slot_tx[0], REPORT_ID_OUT);
        assert_eq!(slot_tx[1], 0x25);
        assert_eq!(slot_tx[2], CHANNEL_CONFIG);
        assert_eq!(u16_le(&slot_tx[3..5]), CMD_GET_CURRENT_SLOT);
        assert_eq!(u16_le(&slot_tx[7..9]), 0x14);
        assert_eq!(u16_le(&slot_tx[9..11]), crc16_modbus(&[0u8; 0x14]));
        assert_eq!(
            u32::from_le_bytes([slot_tx[11], slot_tx[12], slot_tx[13], slot_tx[14]]),
            0x14
        );

        assert_eq!(
            details.capabilities,
            vec![
                DeviceCapability::Firmware,
                DeviceCapability::OnboardProfiles {
                    slot_count: Some(3)
                },
            ]
        );
        assert_eq!(
            details.telemetry.firmware,
            Some(FirmwareInfo {
                components: vec![FirmwareComponent {
                    entity_type: FirmwareEntityType::Main,
                    prefix: None,
                    version: "8BitDo FW 1.05".to_string(),
                }],
            })
        );
        assert_eq!(
            details.telemetry.profile,
            Some(ProfileSummary {
                active_slot: Some(2),
                name: None,
                mode: Some(ProfileMode::Onboard),
            })
        );
        assert!(details.warnings.is_empty());
    }

    #[test]
    fn inspects_legacy_0x52_battery_and_multichunk_profile_name_and_skips_async_reports() {
        use crate::capabilities::{BatteryChargeState, BatteryStatus, DeviceCapability};

        fn legacy_pkt(opcode: u8, continuation: u8, text: &[u8], with_report_id: bool) -> Vec<u8> {
            let mut pkt = if with_report_id {
                let mut buf = vec![0u8; LEGACY_FRAME_LEN];
                buf[0] = LEGACY_REPORT_ID;
                buf[1] = opcode;
                buf[3] = continuation;
                let end = (4 + text.len()).min(buf.len());
                buf[4..end].copy_from_slice(&text[..end - 4]);
                buf
            } else {
                let mut buf = vec![0u8; LEGACY_FRAME_LEN - 1];
                buf[0] = opcode;
                buf[2] = continuation;
                let end = (3 + text.len()).min(buf.len());
                buf[3..end].copy_from_slice(&text[..end - 3]);
                buf
            };
            let _ = &mut pkt;
            pkt
        }

        let mut battery_prefixed = vec![0u8; LEGACY_FRAME_LEN];
        battery_prefixed[0] = LEGACY_REPORT_ID;
        battery_prefixed[1] = CMD_LEGACY_GET_BATTERY;
        battery_prefixed[2] = 75;
        battery_prefixed[3] = 1; // Charging

        let full_name = "ABCDEFGHIJKLMNOPQRSTUVWXYZ123abcdefghijklmnopqrstuvwxyz456789";
        assert_eq!(full_name.len(), 61);
        let chunk1 = legacy_pkt(
            CMD_LEGACY_GET_PROFILE_NAME,
            0x01,
            &full_name.as_bytes()[0..29],
            true,
        );
        let chunk2 = legacy_pkt(
            CMD_LEGACY_GET_PROFILE_NAME,
            0x01,
            &full_name.as_bytes()[29..58],
            false,
        );
        let chunk3 = legacy_pkt(
            CMD_LEGACY_GET_PROFILE_NAME,
            0x00,
            &full_name.as_bytes()[58..61],
            true,
        );

        let async_gamepad = vec![0x03u8; 16];
        let mut transport = MockTransport::new(vec![
            Err(TransportError::Timeout), // StartConfig times out
            Ok(async_gamepad.clone()),
            Ok(battery_prefixed),
            Ok(async_gamepad),
            Ok(chunk1),
            Ok(chunk2),
            Ok(chunk3),
        ]);

        let details = inspect_eightbitdo_device(&mut transport, 0x3012, None);
        assert_eq!(transport.written.len(), 3);
        assert_eq!(transport.written[1].len(), LEGACY_FRAME_LEN);
        assert_eq!(
            &transport.written[1][..2],
            &[LEGACY_REPORT_ID, CMD_LEGACY_GET_BATTERY]
        );
        assert_eq!(transport.written[2].len(), LEGACY_FRAME_LEN);
        assert_eq!(
            &transport.written[2][..2],
            &[LEGACY_REPORT_ID, CMD_LEGACY_GET_PROFILE_NAME]
        );

        assert_eq!(
            details.capabilities,
            vec![
                DeviceCapability::Battery,
                DeviceCapability::OnboardProfiles { slot_count: None },
            ]
        );
        assert_eq!(
            details.telemetry.battery,
            Some(BatteryStatus {
                percentage: Some(75),
                level: None,
                charging_state: BatteryChargeState::Charging,
            })
        );
        assert_eq!(
            details
                .telemetry
                .profile
                .as_ref()
                .and_then(|p| p.name.as_deref()),
            Some(full_name)
        );
        assert!(details.warnings.is_empty());

        // Also test Report-ID-stripped battery packet and NUL-trimmed 1-chunk profile name
        let mut battery_stripped = vec![0u8; 16];
        battery_stripped[0] = CMD_LEGACY_GET_BATTERY;
        battery_stripped[1] = 75;
        battery_stripped[2] = 1;

        let short_name = legacy_pkt(CMD_LEGACY_GET_PROFILE_NAME, 0x00, b"FPS\0\0\0", false);
        let mut t_stripped = MockTransport::new(vec![
            Err(TransportError::Timeout), // StartConfig times out
            Ok(battery_stripped),
            Ok(short_name),
        ]);
        let d_stripped = inspect_eightbitdo_device(&mut t_stripped, 0x3012, None);
        assert_eq!(
            d_stripped.telemetry.battery,
            Some(BatteryStatus {
                percentage: Some(75),
                level: None,
                charging_state: BatteryChargeState::Charging,
            })
        );
        assert_eq!(
            d_stripped
                .telemetry
                .profile
                .as_ref()
                .and_then(|p| p.name.as_deref()),
            Some("FPS")
        );
    }

    #[test]
    fn skips_legacy_0x52_on_pid_idle_rejects_invalid_battery_and_degrades_silently_on_timeouts() {
        use crate::capabilities::{
            BatteryChargeState, BatteryStatus, DeviceCapability, FirmwareComponent,
            FirmwareEntityType, FirmwareInfo,
        };
        use crate::vendor::eightbitdo::pids::PID_IDLE;

        let mut t_idle = MockTransport::new(vec![]);
        let d_idle = inspect_eightbitdo_device(&mut t_idle, PID_IDLE, Some("8BitDo FW 1.02"));
        assert_eq!(t_idle.written.len(), 1);
        assert_eq!(d_idle.capabilities, vec![DeviceCapability::Firmware]);
        assert_eq!(
            d_idle.telemetry.firmware,
            Some(FirmwareInfo {
                components: vec![FirmwareComponent {
                    entity_type: FirmwareEntityType::Main,
                    prefix: None,
                    version: "8BitDo FW 1.02".to_string(),
                }],
            })
        );
        assert!(d_idle.warnings.is_empty());

        let mut invalid_pct = vec![0u8; LEGACY_FRAME_LEN];
        invalid_pct[0] = LEGACY_REPORT_ID;
        invalid_pct[1] = CMD_LEGACY_GET_BATTERY;
        invalid_pct[2] = 150;
        invalid_pct[3] = 1;
        let mut t_invalid = MockTransport::new(vec![Err(TransportError::Timeout), Ok(invalid_pct)]);
        let d_invalid = inspect_eightbitdo_device(&mut t_invalid, 0x3012, None);
        assert_eq!(d_invalid.telemetry.battery, None);
        assert!(!d_invalid.capabilities.contains(&DeviceCapability::Battery));
        assert!(d_invalid.warnings.is_empty());

        let mut unknown_state = vec![0u8; LEGACY_FRAME_LEN];
        unknown_state[0] = LEGACY_REPORT_ID;
        unknown_state[1] = CMD_LEGACY_GET_BATTERY;
        unknown_state[2] = 50;
        unknown_state[3] = 9;
        let mut t_unknown =
            MockTransport::new(vec![Err(TransportError::Timeout), Ok(unknown_state)]);
        let d_unknown = inspect_eightbitdo_device(&mut t_unknown, 0x3012, None);
        assert_eq!(
            d_unknown.telemetry.battery,
            Some(BatteryStatus {
                percentage: Some(50),
                level: None,
                charging_state: BatteryChargeState::Unknown(9),
            })
        );
        assert!(d_unknown.warnings.is_empty());

        // Real transport errors halt further writes and record the corresponding ProbeWarning
        let mut t_perm = MockTransport::new(vec![Err(TransportError::PermissionDenied)]);
        let d_perm = inspect_eightbitdo_device(&mut t_perm, 0x3012, Some("8BitDo FW 1.01"));
        assert_eq!(t_perm.written.len(), 1);
        assert_eq!(
            d_perm.warnings,
            vec![crate::model::ProbeWarning::PermissionDenied]
        );
        assert!(d_perm.telemetry.firmware.is_some());

        // Channel 0x04 slot + legacy 0x52 profile name merge without duplicating OnboardProfiles
        let mut start_cfg_ack = vec![0u8; 64];
        start_cfg_ack[0..6].copy_from_slice(&[0x02, 0x04, 0x04, 0x00, 0x13, 0x00]);
        let mut slot_payload = [0u8; 0x14];
        slot_payload[0..2].copy_from_slice(&1u16.to_le_bytes());
        let mut name_pkt = vec![0u8; LEGACY_FRAME_LEN];
        name_pkt[0] = LEGACY_REPORT_ID;
        name_pkt[1] = CMD_LEGACY_GET_PROFILE_NAME;
        name_pkt[3] = 0x00;
        name_pkt[4..10].copy_from_slice(b"Custom");
        let mut t_merged = MockTransport::new(vec![
            Ok(start_cfg_ack),
            Ok(config_rx(CMD_GET_CURRENT_SLOT, &slot_payload, false)),
            Err(TransportError::Timeout), // battery times out
            Ok(name_pkt),
        ]);
        let d_merged = inspect_eightbitdo_device(&mut t_merged, 0x3012, Some("8BitDo FW 1.05"));
        assert_eq!(
            d_merged.capabilities,
            vec![
                DeviceCapability::Firmware,
                DeviceCapability::OnboardProfiles {
                    slot_count: Some(3)
                },
            ]
        );
        assert_eq!(
            d_merged.telemetry.profile,
            Some(crate::capabilities::ProfileSummary {
                active_slot: Some(1),
                name: Some("Custom".to_string()),
                mode: Some(crate::capabilities::ProfileMode::Onboard),
            })
        );
        assert!(d_merged.warnings.is_empty());
    }
}
