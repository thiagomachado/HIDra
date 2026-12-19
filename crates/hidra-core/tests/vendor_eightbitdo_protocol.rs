mod common;

use common::MockTransport;
use hidra_core::backend::TransportError;
use hidra_core::capabilities::{
    BatteryChargeState, BatteryStatus, DeviceCapability, FirmwareComponent, FirmwareEntityType,
    FirmwareInfo, ProfileMode, ProfileSummary,
};
use hidra_core::model::ProbeWarning;
use hidra_core::vendor::eightbitdo::pids::PID_IDLE;
use hidra_core::vendor::eightbitdo::protocol::{
    CHANNEL_CONFIG, CMD_GET_BOOT_VERSION, CMD_GET_CURRENT_SLOT, CMD_GET_DEVICE_PID1,
    CMD_LEGACY_GET_BATTERY, CMD_LEGACY_GET_PROFILE_NAME, CMD_START_CONFIG, EightBitDoProbeInfo,
    FrameError, LEGACY_FRAME_LEN, LEGACY_REPORT_ID, REPORT_ID_IN, REPORT_ID_OUT, REPORT_LEN,
    SUBCMD_START_CONFIG, build_config_frame, build_info_frame, crc16_modbus,
    inspect_eightbitdo_device, probe_eightbitdo_device,
};
use rstest::rstest;

const MAX_SKIPPED_PACKETS: usize = 32;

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
        0x02, 0x05, 0x00, 0x00, 0x00, 0x08, 0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00,
    ]);
    rx[19..21].copy_from_slice(&pid.to_le_bytes());
    rx
}

#[rstest]
#[case::empty(&[], 0xFFFF)]
#[case::standard_check_string(b"123456789", 0x4B37)]
#[case::four_zero_bytes(&[0u8; 4], 0x2400)]
fn computes_crc16_modbus_standard_vectors(#[case] input: &[u8], #[case] expected: u16) {
    assert_eq!(crc16_modbus(input), expected);
}

#[rstest]
#[case::idle_with_length_byte_and_crc(
    0x3109,
    &[],
    vec![
        0x81, 0x11, 0x04, 0x13, 0x00, 0x01, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00,
    ],
    None
)]
#[case::pro3_without_length_byte_with_crc_and_payload(
    0x6009,
    &[0xAA, 0xBB],
    {
        let expected_crc = crc16_modbus(&[0xAA, 0xBB]).to_le_bytes();
        vec![
            0x81,
            0x04,
            0x13,
            0x00,
            0x01,
            0x00,
            0x02,
            0x00,
            expected_crc[0],
            expected_crc[1],
        ]
    },
    Some((18usize, vec![0xAA, 0xBB]))
)]
#[case::ultimate_2_4g_with_length_byte_without_crc(
    0x3012,
    &[],
    vec![0x81, 0x11, 0x04, 0x13, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00],
    None
)]
fn builds_channel_04_frames_with_and_without_length_byte_and_crc(
    #[case] usb_pid: u16,
    #[case] payload: &[u8],
    #[case] expected_prefix: Vec<u8>,
    #[case] expected_payload_at: Option<(usize, Vec<u8>)>,
) {
    let frame = build_config_frame(
        usb_pid,
        CMD_START_CONFIG,
        SUBCMD_START_CONFIG,
        0,
        0,
        payload,
    )
    .unwrap();
    assert_eq!(&frame[..expected_prefix.len()], expected_prefix.as_slice());
    if let Some((offset, expected_payload)) = expected_payload_at {
        assert_eq!(
            &frame[offset..offset + expected_payload.len()],
            expected_payload.as_slice()
        );
    }
}

#[test]
fn rejects_oversized_channel_04_payload() {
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

    let truncated = config_rx(CMD_GET_BOOT_VERSION, &105u16.to_le_bytes(), false)[..19].to_vec();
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
    assert_eq!(
        u16::from_le_bytes([slot_tx[3], slot_tx[4]]),
        CMD_GET_CURRENT_SLOT
    );
    assert_eq!(u16::from_le_bytes([slot_tx[7], slot_tx[8]]), 0x14);
    assert_eq!(
        u16::from_le_bytes([slot_tx[9], slot_tx[10]]),
        crc16_modbus(&[0u8; 0x14])
    );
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
    let mut t_unknown = MockTransport::new(vec![Err(TransportError::Timeout), Ok(unknown_state)]);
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
    assert_eq!(d_perm.warnings, vec![ProbeWarning::PermissionDenied]);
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
        Some(ProfileSummary {
            active_slot: Some(1),
            name: Some("Custom".to_string()),
            mode: Some(ProfileMode::Onboard),
        })
    );
    assert!(d_merged.warnings.is_empty());
}
