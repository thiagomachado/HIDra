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
