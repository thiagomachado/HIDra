use rstest::rstest;

use super::*;
use crate::backend::TransportError;
use crate::backup::{ButtonMappingState, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot};
use crate::capabilities::{
    DeviceCapability, DpiTelemetry, LightingEffect, LightingTelemetry, LightingZoneInfo,
    LightingZoneState, ProfileMode, ProfileSummary, RgbColor,
};
use crate::model::{DeviceProtocol, DeviceType};
use crate::test_support::{MockTransport, hidpp_reply, hidpp2_error};
use crate::vendor::logitech::hidpp::FEATURE_IROOT;
use crate::vendor::logitech::inspect::{
    FEATURE_ID_ADJUSTABLE_DPI, FEATURE_ID_EXT_REPORT_RATE, FEATURE_ID_FEATURE_SET,
    FEATURE_ID_ONBOARD_PROFILES, FEATURE_ID_REPORT_RATE, FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS,
};

const SW_ID: u8 = 0x0A;

fn reply(device_index: u8, feature_index: u8, function_id: u8, payload: &[u8]) -> Vec<u8> {
    hidpp_reply(device_index, feature_index, function_id, SW_ID, payload)
}

fn sample_device() -> HidDevice {
    HidDevice {
        id: "046d:c547@3-2.3:1".into(),
        manufacturer: "Logitech".into(),
        model: "PRO X SUPERLIGHT 2".into(),
        vendor_id: 0x046d,
        product_id: 0xc547,
        protocol: DeviceProtocol::Vendor {
            name: "HID++ 2.0".into(),
            version: Some("HID++ 4.5".into()),
        },
        device_type: Some(DeviceType::Mouse),
        slot: Some(1),
        path: "/dev/hidraw2".into(),
        warning: None,
    }
}

#[rstest]
#[case::zero_rejected(0, false)]
#[case::min_valid(1, true)]
#[case::typical_1600(1600, true)]
#[case::max_u16(u16::MAX, true)]
fn validates_dpi_values(#[case] dpi: u16, #[case] should_succeed: bool) {
    let result = validate_dpi(dpi);
    if should_succeed {
        assert_eq!(result, Ok(dpi));
    } else {
        assert!(matches!(result, Err(SessionError::ValidationFailed { .. })));
    }
}

#[rstest]
#[case::zero_rejected(0, false)]
#[case::slot_1(1, true)]
#[case::slot_5(5, true)]
#[case::slot_255(255, true)]
fn validates_profile_slots(#[case] slot: u8, #[case] should_succeed: bool) {
    let result = validate_profile_slot(slot);
    if should_succeed {
        assert_eq!(result, Ok(slot));
    } else {
        assert!(matches!(result, Err(SessionError::ValidationFailed { .. })));
    }
}

#[rstest]
#[case::onboard(ProfileMode::Onboard, Some(1))]
#[case::host(ProfileMode::Host, Some(2))]
#[case::unknown_rejected(ProfileMode::Unknown(99), None)]
fn encodes_profile_modes(#[case] mode: ProfileMode, #[case] expected: Option<u8>) {
    let result = encode_profile_mode(mode);
    match expected {
        Some(byte) => assert_eq!(result, Ok(byte)),
        None => assert!(matches!(result, Err(SessionError::ValidationFailed { .. }))),
    }
}

#[rstest]
#[case::extended_125_hz(ReportRateKind::Extended, 125, Some(0))]
#[case::extended_1000_hz(ReportRateKind::Extended, 1000, Some(3))]
#[case::extended_2000_hz(ReportRateKind::Extended, 2000, Some(4))]
#[case::extended_8000_hz(ReportRateKind::Extended, 8000, Some(6))]
#[case::extended_unsupported_333_hz(ReportRateKind::Extended, 333, None)]
#[case::extended_zero_hz(ReportRateKind::Extended, 0, None)]
#[case::legacy_1000_hz(ReportRateKind::Legacy, 1000, Some(1))]
#[case::legacy_500_hz(ReportRateKind::Legacy, 500, Some(2))]
#[case::legacy_250_hz(ReportRateKind::Legacy, 250, Some(4))]
#[case::legacy_125_hz(ReportRateKind::Legacy, 125, Some(8))]
#[case::legacy_non_divisor_333_hz(ReportRateKind::Legacy, 333, None)]
#[case::legacy_zero_hz(ReportRateKind::Legacy, 0, None)]
#[case::legacy_out_of_range_100_hz(ReportRateKind::Legacy, 100, None)]
fn encodes_report_rates(
    #[case] kind: ReportRateKind,
    #[case] hz: u16,
    #[case] expected: Option<u8>,
) {
    let result = encode_report_rate(kind, hz);
    match expected {
        Some(encoded) => assert_eq!(result, Ok(encoded)),
        None => assert!(matches!(result, Err(SessionError::ValidationFailed { .. }))),
    }
}

#[rstest]
#[case::empty_mask(0x00, vec![])]
#[case::single_1000_hz(0x01, vec![1000])]
#[case::standard_125_250_500_1000(0x8B, vec![125, 250, 500, 1000])]
#[case::all_bits_sorted_and_deduped(0xFF, vec![125, 142, 166, 200, 250, 333, 500, 1000])]
fn parses_legacy_report_rate_masks(#[case] mask: u8, #[case] expected: Vec<u16>) {
    assert_eq!(parse_legacy_report_rates(mask), expected);
}

#[rstest]
#[case::left_click(0x0050, Some("left-click"))]
#[case::right_click(0x0051, Some("right-click"))]
#[case::middle_click(0x0052, Some("middle-click"))]
#[case::back(0x0053, Some("back"))]
#[case::forward(0x0056, Some("forward"))]
#[case::gesture(0x00C3, Some("gesture"))]
#[case::smart_shift(0x00C4, Some("smart-shift"))]
#[case::dpi_switch(0x00FD, Some("dpi-switch"))]
#[case::dpi_up(0x00FE, Some("dpi-up"))]
#[case::dpi_down(0x00FF, Some("dpi-down"))]
#[case::profile_switch(0x0101, Some("profile-switch"))]
#[case::unknown_cid(0x0099, None)]
fn resolves_friendly_cid_names(#[case] cid: u16, #[case] expected: Option<&str>) {
    assert_eq!(friendly_cid_name(cid), expected);
}

#[test]
fn lists_buttons_skips_get_reporting_for_non_remappable_and_tolerates_02_or_09() {
    let dev = 0x01;
    let btn_idx = 0x07;

    for tolerated_err in [0x02u8, 0x09u8] {
        let mut transport = MockTransport::new(vec![
            // IRoot(0x1B04) -> btn_idx
            Ok(reply(dev, FEATURE_IROOT, 0x00, &[btn_idx])),
            // fn 0x00 getCount -> 4
            Ok(reply(dev, btn_idx, 0x00, &[4])),
            // Control 0: 0x0050 left-click, task 0x0038, flags 0x00 (NOT remappable), group 1, mask 0
            Ok(reply(
                dev,
                btn_idx,
                0x01,
                &[0x00, 0x50, 0x00, 0x38, 0x00, 0x00, 0x01, 0x00],
            )),
            // Control 1: 0x0053 back, task 0x003E, flags 0x10 (remappable), group 2, mask 0x06
            Ok(reply(
                dev,
                btn_idx,
                0x01,
                &[0x00, 0x53, 0x00, 0x3E, 0x10, 0x00, 0x02, 0x06],
            )),
            // getCidReporting(0x0053) -> flags 0x05, remapped to 0x0056
            Ok(reply(dev, btn_idx, 0x02, &[0x00, 0x53, 0x05, 0x00, 0x56])),
            // Control 2: 0x0056 forward, task 0x003F, flags 0x10 (remappable), group 2, mask 0x06
            Ok(reply(
                dev,
                btn_idx,
                0x01,
                &[0x00, 0x56, 0x00, 0x3F, 0x10, 0x00, 0x02, 0x06],
            )),
            // getCidReporting(0x0056) -> HID++ error 0x02 or 0x09 (tolerated)
            Ok(hidpp2_error(dev, btn_idx, 0x02, tolerated_err)),
            // Control 3: 0x00C3 gesture, task 0x0000 (None), flags 0x10 (remappable), group 3, mask 0x07
            Ok(reply(
                dev,
                btn_idx,
                0x01,
                &[0x00, 0xC3, 0x00, 0x00, 0x10, 0x00, 0x03, 0x07],
            )),
            // getCidReporting(0x00C3) -> raw_remap == 0x00C3 (normalized to None)
            Ok(reply(dev, btn_idx, 0x02, &[0x00, 0xC3, 0x01, 0x00, 0xC3])),
        ]);

        let buttons = list_hidpp_buttons(&mut transport, dev).expect("expected buttons");
        assert_eq!(buttons.len(), 4);

        assert_eq!(
            buttons[0],
            ButtonInfo {
                cid: 0x0050,
                name: Some("left-click".into()),
                task_id: Some(0x0038),
                remappable: false,
                group: 1,
                group_mask: 0,
                reporting_flags: 0,
                remapped_to: None,
            }
        );
        assert_eq!(
            buttons[1],
            ButtonInfo {
                cid: 0x0053,
                name: Some("back".into()),
                task_id: Some(0x003E),
                remappable: true,
                group: 2,
                group_mask: 0x06,
                reporting_flags: 0x05,
                remapped_to: Some(0x0056),
            }
        );
        assert_eq!(
            buttons[2],
            ButtonInfo {
                cid: 0x0056,
                name: Some("forward".into()),
                task_id: Some(0x003F),
                remappable: true,
                group: 2,
                group_mask: 0x06,
                reporting_flags: 0,
                remapped_to: None,
            }
        );
        assert_eq!(
            buttons[3],
            ButtonInfo {
                cid: 0x00C3,
                name: Some("gesture".into()),
                task_id: None,
                remappable: true,
                group: 3,
                group_mask: 0x07,
                reporting_flags: 0x01,
                remapped_to: None,
            }
        );

        // Ensure NO 0x1B04 fn 0x02 request was ever emitted for non-remappable 0x0050.
        let asked_for_left_click = transport
            .written
            .iter()
            .any(|pkt| pkt[2] == btn_idx && (pkt[3] >> 4) == 0x02 && pkt[4..6] == [0x00, 0x50]);
        assert!(
            !asked_for_left_click,
            "must not call getCidReporting for non-remappable CID 0x0050"
        );
    }
}

#[test]
fn capture_snapshot_succeeds_with_full_state_and_fails_hard_on_errors() {
    let dev = 0x01;
    let device = sample_device();
    let feat_set_idx = 0x01;

    let mut transport = MockTransport::new(vec![
        // IRoot(0x0001) -> 1
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[feat_set_idx])),
        // IFeatureSet.getCount -> 4
        Ok(reply(dev, feat_set_idx, 0x00, &[4])),
        Ok(reply(
            dev,
            feat_set_idx,
            0x01,
            &FEATURE_ID_ADJUSTABLE_DPI.to_be_bytes(),
        )), // idx 1
        Ok(reply(
            dev,
            feat_set_idx,
            0x01,
            &FEATURE_ID_EXT_REPORT_RATE.to_be_bytes(),
        )), // idx 2
        Ok(reply(
            dev,
            feat_set_idx,
            0x01,
            &FEATURE_ID_ONBOARD_PROFILES.to_be_bytes(),
        )), // idx 3
        Ok(reply(
            dev,
            feat_set_idx,
            0x01,
            &FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS.to_be_bytes(),
        )), // idx 4
        // 0x2201 (idx 1): range 100..=32000 step 50, current 1600 default 800
        Ok(reply(
            dev,
            0x01,
            0x01,
            &[0x00, 0x00, 0x64, 0xE0, 0x32, 0x7D, 0x00],
        )),
        Ok(reply(dev, 0x01, 0x02, &[0x00, 0x06, 0x40, 0x03, 0x20])),
        // 0x8061 (idx 2): mask 0x001F (125..=2000), current idx 3 (1000 Hz)
        Ok(reply(dev, 0x02, 0x00, &[0x00, 0x1F])),
        Ok(reply(dev, 0x02, 0x01, &[3])),
        // 0x8100 (idx 3): slot_count 5, mode Host (2), active slot 2
        Ok(reply(dev, 0x03, 0x00, &[0x00, 0x00, 0x01, 5])),
        Ok(reply(dev, 0x03, 0x02, &[2])),
        Ok(reply(dev, 0x03, 0x04, &[0x00, 0x02])),
        // 0x1B04 (idx 4): 2 controls (left-click non-remappable, back remappable -> 0x0056)
        Ok(reply(dev, 0x04, 0x00, &[2])),
        Ok(reply(
            dev,
            0x04,
            0x01,
            &[0x00, 0x50, 0x00, 0x38, 0x00, 0x00, 0x01, 0x00],
        )),
        Ok(reply(
            dev,
            0x04,
            0x01,
            &[0x00, 0x53, 0x00, 0x3E, 0x10, 0x00, 0x02, 0x06],
        )),
        Ok(reply(dev, 0x04, 0x02, &[0x00, 0x53, 0x05, 0x00, 0x56])),
    ]);

    let captured = capture_hidpp_snapshot(&mut transport, &device, dev)
        .expect("expected full snapshot capture");
    assert_eq!(
        captured.details.capabilities,
        vec![
            DeviceCapability::Dpi {
                min: Some(100),
                max: Some(32000),
                step: Some(50),
                presets: vec![],
            },
            DeviceCapability::PollingRate {
                supported_hz: vec![125, 250, 500, 1000, 2000],
            },
            DeviceCapability::OnboardProfiles {
                slot_count: Some(5),
            },
            DeviceCapability::ButtonMapping,
        ]
    );
    assert_eq!(
        captured.details.telemetry.dpi,
        Some(DpiTelemetry {
            current: 1600,
            default: Some(800),
            stages: None,
        })
    );
    assert_eq!(captured.details.telemetry.polling_rate_hz, Some(1000));
    assert_eq!(
        captured.details.telemetry.profile,
        Some(ProfileSummary {
            active_slot: Some(2),
            name: None,
            mode: Some(ProfileMode::Host),
        })
    );
    assert_eq!(captured.buttons.len(), 2);
    assert_eq!(captured.snapshot.schema_version, SNAPSHOT_SCHEMA_VERSION);
    assert!(!captured.snapshot.captured_at.is_empty());
    assert_eq!(captured.snapshot.vendor_blob, None);
    assert_eq!(captured.snapshot.device_id, device.id);
    assert_eq!(
        captured.snapshot.structured,
        StructuredSnapshot {
            dpi: Some(1600),
            polling_rate_hz: Some(1000),
            active_profile_slot: Some(2),
            profile_mode: Some(ProfileMode::Host),
            buttons: vec![ButtonMappingState {
                cid: 0x0053,
                reporting_flags: 0x05,
                remapped_to: Some(0x0056),
            }],
            lighting: None,
        }
    );

    // Transport errors (Timeout / PermissionDenied) on 0x2201 fail hard with Err(SessionError::Transport(_))
    for transport_err in [TransportError::Timeout, TransportError::PermissionDenied] {
        let mut err_transport = MockTransport::new(vec![
            Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // no 0x0001 -> IRoot fallback
            Err(transport_err.clone()),
        ]);
        assert_eq!(
            capture_hidpp_snapshot(&mut err_transport, &device, dev),
            Err(SessionError::Transport(transport_err))
        );
    }

    // HID++ 2.0 error 0x04 on 0x2201 fn 0x01 fails hard with Err(SessionError::Protocol(_))
    let mut proto_transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // no 0x0001 -> fallback
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x02])), // 0x2201 -> idx 2
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8061
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8060
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8100
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x1B04
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8071
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8081
        Ok(hidpp2_error(dev, 0x02, 0x01, 0x04)),
    ]);
    let err = capture_hidpp_snapshot(&mut proto_transport, &device, dev)
        .expect_err("expected Protocol error on 0x2201 fn 0x01 failure");
    assert!(
        matches!(err, SessionError::Protocol(ref msg) if msg.contains("0x04") && msg.contains("hardware error")),
        "unexpected error: {err:?}"
    );
}

#[test]
fn apply_changes_encodes_exact_frames_and_uses_deterministic_order() {
    let dev = 0x01;
    let changes = vec![
        ConfigChange::ResetButton { source_cid: 0x0056 },
        ConfigChange::RemapButton {
            source_cid: 0x0053,
            target_cid: 0x0056,
        },
        ConfigChange::SetPollingRate { hz: 2000 },
        ConfigChange::SetDpi { dpi: 1600 },
        ConfigChange::SwitchProfileSlot { slot: 2 },
        ConfigChange::SetProfileMode {
            mode: ProfileMode::Host,
        },
    ];

    let mut transport = MockTransport::new(vec![
        // Resolve all required features first: 0x8100 -> 0x2201 -> 0x8061 -> 0x1B04
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x06])), // 0x8100
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x04])), // 0x2201
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x05])), // 0x8061
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x07])), // 0x1B04
        // Then emit all write frames in deterministic order
        Ok(reply(dev, 0x06, 0x01, &[])), // setMode(Host)
        Ok(reply(dev, 0x06, 0x03, &[])), // setCurrentProfile(2)
        Ok(reply(dev, 0x04, 0x03, &[])), // setSensorDpi(1600)
        Ok(reply(dev, 0x05, 0x02, &[])), // setReportRate(2000 -> idx 4)
        Ok(reply(dev, 0x07, 0x03, &[])), // reset 0x0056 -> 0x0056
        Ok(reply(dev, 0x07, 0x03, &[])), // remap 0x0053 -> 0x0056
    ]);

    let notes = apply_hidpp_changes(&mut transport, dev, &changes)
        .expect("expected apply_hidpp_changes to succeed");
    assert!(notes.is_empty());

    let write_frames: Vec<(u8, u8, Vec<u8>)> = transport
        .written
        .iter()
        .filter(|pkt| pkt[2] != FEATURE_IROOT)
        .map(|pkt| (pkt[2], pkt[3] >> 4, pkt[4..9].to_vec()))
        .collect();
    assert_eq!(
        write_frames,
        vec![
            (0x06, 0x01, vec![0x02, 0x00, 0x00, 0x00, 0x00]),
            (0x06, 0x03, vec![0x00, 0x02, 0x00, 0x00, 0x00]),
            (0x04, 0x03, vec![0x00, 0x06, 0x40, 0x00, 0x00]),
            (0x05, 0x02, vec![0x04, 0x00, 0x00, 0x00, 0x00]),
            (0x07, 0x03, vec![0x00, 0x56, 0x00, 0x00, 0x56]),
            (0x07, 0x03, vec![0x00, 0x53, 0x00, 0x00, 0x56]),
        ]
    );

    // Fallback to 0x8060 when 0x8061 is absent: 500 Hz -> period 2 ms
    let mut legacy_transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // no 0x8061
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x08])), // 0x8060 -> idx 8
        Ok(reply(dev, 0x08, 0x02, &[])),
    ]);
    apply_hidpp_changes(
        &mut legacy_transport,
        dev,
        &[ConfigChange::SetPollingRate { hz: 500 }],
    )
    .expect("expected legacy 0x8060 polling rate change to succeed");
    let legacy_tx = legacy_transport
        .written
        .iter()
        .find(|pkt| pkt[2] == 0x08)
        .expect("expected write to 0x8060");
    assert_eq!(legacy_tx[3] >> 4, 0x02);
    assert_eq!(legacy_tx[4], 0x02);

    // Invalid rate 333 Hz on 0x8060 -> ValidationFailed
    let mut invalid_transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // no 0x8061
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x08])), // 0x8060 -> idx 8
    ]);
    let err = apply_hidpp_changes(
        &mut invalid_transport,
        dev,
        &[ConfigChange::SetPollingRate { hz: 333 }],
    )
    .expect_err("expected ValidationFailed for 333 Hz");
    assert!(matches!(err, SessionError::ValidationFailed { .. }));

    // Verify IRoot lookup constants match expected feature IDs
    let root_ids: Vec<u16> = transport
        .written
        .iter()
        .filter(|pkt| pkt[2] == FEATURE_IROOT)
        .map(|pkt| u16::from_be_bytes([pkt[4], pkt[5]]))
        .collect();
    assert_eq!(
        root_ids,
        vec![
            FEATURE_ID_ONBOARD_PROFILES,
            FEATURE_ID_ADJUSTABLE_DPI,
            FEATURE_ID_EXT_REPORT_RATE,
            FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS,
        ]
    );
    // Ensure FEATURE_ID_FEATURE_SET and FEATURE_ID_REPORT_RATE are used across tests
    assert_eq!(FEATURE_ID_FEATURE_SET, 0x0001);
    assert_eq!(FEATURE_ID_REPORT_RATE, 0x8060);
}

#[test]
fn restore_snapshot_encodes_paired_valid_flags_and_notes_missing_features() {
    let dev = 0x01;
    let snapshot = DeviceSnapshot {
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        device_id: "046d:c547@3-2.3:1".into(),
        vendor_id: 0x046d,
        product_id: 0xc547,
        manufacturer: "Logitech".into(),
        model: "PRO X SUPERLIGHT 2".into(),
        captured_at: "2026-12-19T13:40:12.481Z".into(),
        structured: StructuredSnapshot {
            dpi: Some(800),
            polling_rate_hz: Some(1000),
            active_profile_slot: Some(1),
            profile_mode: Some(ProfileMode::Onboard),
            buttons: vec![ButtonMappingState {
                cid: 0x0053,
                reporting_flags: 0x05,
                remapped_to: None,
            }],
            lighting: None,
        },
        vendor_blob: None,
    };

    let mut transport = MockTransport::new(vec![
        // Resolve all needed feature indices upfront: 0x8100 -> 0x2201 -> 0x8061 -> 0x1B04
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x06])), // 0x8100
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x2201 MISSING
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x05])), // 0x8061
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x07])), // 0x1B04
        // Then emit all mutating write frames in deterministic order
        Ok(reply(dev, 0x06, 0x01, &[])), // setMode(Onboard)
        Ok(reply(dev, 0x06, 0x03, &[])), // setCurrentProfile(1)
        Ok(reply(dev, 0x05, 0x02, &[])), // setReportRate(1000 -> idx 3)
        Ok(reply(dev, 0x07, 0x03, &[])), // setCidReporting(0x0053, 0x2F, 0x0053)
    ]);

    let notes = restore_hidpp_snapshot(&mut transport, dev, &snapshot)
        .expect("expected restore to continue despite missing 0x2201");
    assert!(
        notes.iter().any(|n| n.contains("0x2201")),
        "expected informational note about missing 0x2201, got {notes:?}"
    );

    let write_frames: Vec<(u8, u8, Vec<u8>)> = transport
        .written
        .iter()
        .filter(|pkt| pkt[2] != FEATURE_IROOT)
        .map(|pkt| (pkt[2], pkt[3] >> 4, pkt[4..9].to_vec()))
        .collect();
    assert_eq!(
        write_frames,
        vec![
            (0x06, 0x01, vec![0x01, 0x00, 0x00, 0x00, 0x00]),
            (0x06, 0x03, vec![0x00, 0x01, 0x00, 0x00, 0x00]),
            (0x05, 0x02, vec![0x03, 0x00, 0x00, 0x00, 0x00]),
            (0x07, 0x03, vec![0x00, 0x53, 0x2F, 0x00, 0x53]),
        ]
    );

    // PermissionDenied propagates immediately without silencing write failures
    let mut denied_transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x06])), // 0x8100
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x2201
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x05])), // 0x8061
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x07])), // 0x1B04
        Err(TransportError::PermissionDenied),
    ]);
    assert_eq!(
        restore_hidpp_snapshot(&mut denied_transport, dev, &snapshot),
        Err(SessionError::Transport(TransportError::PermissionDenied))
    );
}

#[test]
fn apply_changes_prevalidates_and_resolves_before_sending_any_write_frame() {
    let dev = 0x01;

    // Invalid polling rate after valid mode change -> zero non-IRoot writes
    let mut bad_rate_transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x06])), // 0x8100
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // no 0x8061
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x08])), // 0x8060
    ]);
    let err = apply_hidpp_changes(
        &mut bad_rate_transport,
        dev,
        &[
            ConfigChange::SetProfileMode {
                mode: ProfileMode::Onboard,
            },
            ConfigChange::SetPollingRate { hz: 333 },
        ],
    )
    .expect_err("expected ValidationFailed for 333 Hz");
    assert!(matches!(err, SessionError::ValidationFailed { .. }));
    assert!(
        bad_rate_transport
            .written
            .iter()
            .all(|pkt| pkt[2] == FEATURE_IROOT),
        "must not emit any mutating write frame when polling rate is invalid"
    );

    // Missing 0x2201 after valid mode change -> zero non-IRoot writes
    let mut missing_feat_transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x06])), // 0x8100
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x2201 missing
    ]);
    let err = apply_hidpp_changes(
        &mut missing_feat_transport,
        dev,
        &[
            ConfigChange::SetProfileMode {
                mode: ProfileMode::Onboard,
            },
            ConfigChange::SetDpi { dpi: 800 },
        ],
    )
    .expect_err("expected Protocol error for missing 0x2201");
    assert!(matches!(err, SessionError::Protocol(_)));
    assert!(
        missing_feat_transport
            .written
            .iter()
            .all(|pkt| pkt[2] == FEATURE_IROOT),
        "must not emit any mutating write frame when a required feature is missing"
    );

    // Pure input validation errors fail before any I/O at all (zero frames sent)
    for invalid_changes in [
        vec![
            ConfigChange::SetProfileMode {
                mode: ProfileMode::Onboard,
            },
            ConfigChange::SetDpi { dpi: 0 },
        ],
        vec![
            ConfigChange::SetProfileMode {
                mode: ProfileMode::Unknown(99),
            },
            ConfigChange::SetDpi { dpi: 800 },
        ],
        vec![
            ConfigChange::SetProfileMode {
                mode: ProfileMode::Onboard,
            },
            ConfigChange::SwitchProfileSlot { slot: 0 },
        ],
    ] {
        let mut transport = MockTransport::new(vec![]);
        let err = apply_hidpp_changes(&mut transport, dev, &invalid_changes)
            .expect_err("expected ValidationFailed");
        assert!(matches!(err, SessionError::ValidationFailed { .. }));
        assert!(
            transport.written.is_empty(),
            "pure validation failures must not emit any HID++ frames"
        );
    }
}

#[test]
fn restore_snapshot_prevalidates_before_sending_any_write_frame() {
    let dev = 0x01;
    let base_snapshot = |structured: StructuredSnapshot| DeviceSnapshot {
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        device_id: "046d:c547@3-2.3:1".into(),
        vendor_id: 0x046d,
        product_id: 0xc547,
        manufacturer: "Logitech".into(),
        model: "PRO X SUPERLIGHT 2".into(),
        captured_at: "2026-12-19T13:40:12.481Z".into(),
        structured,
        vendor_blob: None,
    };

    // Valid earlier profile_mode + invalid later polling rate on legacy 0x8060 -> zero non-IRoot writes
    let rate_snapshot = base_snapshot(StructuredSnapshot {
        profile_mode: Some(ProfileMode::Host),
        polling_rate_hz: Some(333),
        ..StructuredSnapshot::default()
    });
    let mut bad_rate_transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x06])), // 0x8100
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // no 0x8061
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x08])), // 0x8060
    ]);
    let err = restore_hidpp_snapshot(&mut bad_rate_transport, dev, &rate_snapshot)
        .expect_err("expected ValidationFailed for 333 Hz on legacy 0x8060");
    assert!(matches!(err, SessionError::ValidationFailed { .. }));
    assert!(
        bad_rate_transport
            .written
            .iter()
            .all(|pkt| pkt[2] == FEATURE_IROOT),
        "must not emit any mutating write frame when polling rate is invalid"
    );

    // Valid earlier profile_mode + pure invalid later fields (dpi=0, active_profile_slot=0) -> zero frames
    for invalid_structured in [
        StructuredSnapshot {
            profile_mode: Some(ProfileMode::Host),
            dpi: Some(0),
            ..StructuredSnapshot::default()
        },
        StructuredSnapshot {
            profile_mode: Some(ProfileMode::Host),
            active_profile_slot: Some(0),
            ..StructuredSnapshot::default()
        },
        StructuredSnapshot {
            profile_mode: Some(ProfileMode::Host),
            polling_rate_hz: Some(0),
            ..StructuredSnapshot::default()
        },
    ] {
        let mut transport = MockTransport::new(vec![]);
        let err = restore_hidpp_snapshot(&mut transport, dev, &base_snapshot(invalid_structured))
            .expect_err("expected ValidationFailed");
        assert!(matches!(err, SessionError::ValidationFailed { .. }));
        assert!(
            transport.written.is_empty(),
            "pure validation failures must not emit any HID++ frames"
        );
    }
}

#[test]
fn capture_snapshot_populates_lighting_when_present() {
    let dev = 0x01;
    let device = sample_device();
    let feat_set_idx = 0x01;

    let mut transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[feat_set_idx])),
        Ok(reply(dev, feat_set_idx, 0x00, &[2])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x80, 0x81])), // idx 1 -> 0x8081
        Ok(reply(dev, feat_set_idx, 0x01, &[0x80, 0x71])), // idx 2 -> 0x8071
        // 0x8071 fn 0x00 [0, 0] -> end (ERR 0x02), fn 0x07 power-save (0x012c), fn 0x05 fallback enabled (1)
        Ok(vec![0x11, dev, 0xFF, 0x02, 0x0A, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        Ok(reply(dev, 0x02, 0x07, &[0x00; 16])),
        Ok(reply(dev, 0x02, 0x05, &[0x01, 0x00])),
        // 0x8081 fn 0x00 [] -> OK [0x00, 0x00, 0x0F]
        Ok(reply(dev, 0x01, 0x00, &[0x00, 0x00, 0x0F])),
    ]);

    let captured = capture_hidpp_snapshot(&mut transport, &device, dev)
        .expect("expected snapshot capture with lighting to succeed");

    assert!(
        captured
            .details
            .capabilities
            .contains(&DeviceCapability::Lighting)
    );
    let lighting = captured
        .snapshot
        .structured
        .lighting
        .expect("expected structured.lighting to be populated");
    assert_eq!(captured.details.telemetry.lighting, Some(lighting.clone()));
    assert!(lighting.sleep_on_idle_supported);
    assert_eq!(lighting.sleep_on_idle_enabled, Some(true));
    assert_eq!(lighting.zones.len(), 3);
}

#[test]
fn apply_changes_handles_set_lighting_and_sleep_on_idle_separately() {
    let dev = 0x01;

    // 1. SetLightingSleepOnIdle ONLY -> resolves 0x8071 (and optionally 0x8081) and sends ONLY fn 0x05
    let mut sleep_transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x0A])), // 0x8071
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x09])), // 0x8081
        Ok(reply(dev, 0x0A, 0x05, &[])),              // sleep_on_idle(true)
    ]);
    let notes = apply_hidpp_changes(
        &mut sleep_transport,
        dev,
        &[ConfigChange::SetLightingSleepOnIdle { enabled: true }],
    )
    .expect("expected sleep-on-idle change to succeed");
    assert!(notes.is_empty());

    let non_root: Vec<(u8, u8, u8)> = sleep_transport
        .written
        .iter()
        .filter(|pkt| pkt[2] != FEATURE_IROOT)
        .map(|pkt| (pkt[2], pkt[3] >> 4, pkt[4]))
        .collect();
    assert_eq!(
        non_root,
        vec![(0x0A, 0x05, 1)],
        "SetLightingSleepOnIdle must not rewrite per-zone colors"
    );

    // 2. SetLighting Static on zone 1 -> inspects lighting, then sends 0x8081 fn 0x06 + fn 0x07
    let mut lighting_transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x0A])), // 0x8071
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x09])), // 0x8081
        // inspect_lighting: 0x8071 fn 0x00 [0,0] -> ERR 0x02, fn 0x07, fn 0x05, 0x8081 fn 0x00 []
        Ok(vec![0x11, dev, 0xFF, 0x0A, 0x0A, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        Ok(reply(dev, 0x0A, 0x07, &[0x00; 16])),
        Ok(reply(dev, 0x0A, 0x05, &[0x00, 0x00])),
        Ok(reply(dev, 0x09, 0x00, &[0x00, 0x00, 0x0F])),
        // apply_lighting: 0x8081 fn 0x06 + fn 0x07
        Ok(reply(dev, 0x09, 0x06, &[])),
        Ok(reply(dev, 0x09, 0x07, &[])),
    ]);
    let notes = apply_hidpp_changes(
        &mut lighting_transport,
        dev,
        &[ConfigChange::SetLighting {
            zone_index: Some(1),
            enabled: true,
            effect: LightingEffect::Static,
            primary_color: Some(RgbColor {
                r: 0x11,
                g: 0x22,
                b: 0x33,
            }),
            secondary_color: None,
            brightness: Some(100),
            speed: None,
        }],
    )
    .expect("expected static SetLighting change to succeed");
    assert!(notes.is_empty());

    let writes: Vec<(u8, u8)> = lighting_transport
        .written
        .iter()
        .filter(|pkt| {
            pkt[2] != FEATURE_IROOT && ((pkt[2] == 0x09 && (pkt[3] >> 4) >= 0x06) || (pkt[2] == 0x0A && (pkt[3] >> 4) == 0x03))
        })
        .map(|pkt| (pkt[2], pkt[3] >> 4))
        .collect();
    assert_eq!(writes, vec![(0x09, 0x06), (0x09, 0x07)]);
}

#[test]
fn restore_snapshot_restores_lighting_when_some_and_skips_when_none() {
    let dev = 0x01;
    let lighting = LightingTelemetry {
        enabled: true,
        zones: vec![LightingZoneInfo {
            index: 0,
            name: "Zone 1".to_string(),
            supported_effects: vec![LightingEffect::Off, LightingEffect::Static],
            supports_per_zone_color: true,
        }],
        states: vec![LightingZoneState {
            index: 0,
            enabled: true,
            effect: LightingEffect::Static,
            primary_color: Some(RgbColor {
                r: 0xAA,
                g: 0xBB,
                b: 0xCC,
            }),
            secondary_color: None,
            brightness: Some(100),
            speed: None,
        }],
        sleep_on_idle_supported: true,
        sleep_on_idle_enabled: Some(true),
        onboard_supported: false,
    };

    let snapshot_with_lighting = DeviceSnapshot {
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        device_id: "046d:c547@3-2.3:1".into(),
        vendor_id: 0x046d,
        product_id: 0xc547,
        manufacturer: "Logitech".into(),
        model: "G705".into(),
        captured_at: "2026-12-30T20:00:00.000Z".into(),
        structured: StructuredSnapshot {
            lighting: Some(lighting),
            ..StructuredSnapshot::default()
        },
        vendor_blob: None,
    };

    let mut transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x0A])), // 0x8071
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x09])), // 0x8081
        Ok(reply(dev, 0x09, 0x06, &[])),              // set range RGB
        Ok(reply(dev, 0x09, 0x07, &[])),              // commit
        Ok(reply(dev, 0x0A, 0x05, &[])),              // sleep on idle
    ]);
    let notes = restore_hidpp_snapshot(&mut transport, dev, &snapshot_with_lighting)
        .expect("expected lighting restore to succeed");
    assert!(notes.is_empty());

    let writes: Vec<(u8, u8)> = transport
        .written
        .iter()
        .filter(|pkt| pkt[2] != FEATURE_IROOT)
        .map(|pkt| (pkt[2], pkt[3] >> 4))
        .collect();
    assert_eq!(writes, vec![(0x09, 0x06), (0x09, 0x07), (0x0A, 0x05)]);

    // When structured.lighting is None, zero frames are emitted
    let snapshot_without_lighting = DeviceSnapshot {
        structured: StructuredSnapshot::default(),
        ..snapshot_with_lighting
    };
    let mut empty_transport = MockTransport::new(vec![]);
    let notes = restore_hidpp_snapshot(&mut empty_transport, dev, &snapshot_without_lighting)
        .expect("expected empty restore to succeed");
    assert!(notes.is_empty());
    assert!(empty_transport.written.is_empty());
}
