mod common;

use hidra_core::backend::{HidTransport, TransportError};
use hidra_core::capabilities::{
    BatteryChargeState, BatteryLevel, DeviceCapability, DpiStageConfig, DpiTelemetry,
    FirmwareComponent, FirmwareEntityType, LightingEffect, ProfileMode, ProfileSummary,
};
use hidra_core::model::ProbeWarning;
use hidra_core::vendor::logitech::inspect::inspect_hidpp_device;

use common::{MockTransport, hidpp_reply, hidpp2_error};

const DIRECT_DEVICE_INDEX: u8 = 0xFF;
const FEATURE_IROOT: u8 = 0x00;
const SW_ID: u8 = 0x0A;

fn reply(device_index: u8, feature_index: u8, function_id: u8, payload: &[u8]) -> Vec<u8> {
    hidpp_reply(device_index, feature_index, function_id, SW_ID, payload)
}

#[test]
fn inspects_full_mouse_via_feature_set_with_unified_battery_range_dpi_ext_rate_and_profiles() {
    let dev = 0x01;
    let feat_set_idx = 0x01;

    let mut transport = MockTransport::new(vec![
        // IRoot(0x0001) -> feature index 1
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[feat_set_idx])),
        // IFeatureSet.getCount() -> 8 features
        Ok(reply(dev, feat_set_idx, 0x00, &[8])),
        // getFeatureID(1..=8)
        Ok(reply(dev, feat_set_idx, 0x01, &[0x00, 0x01])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x00, 0x03])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x10, 0x04])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x22, 0x01])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x80, 0x61])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x81, 0x00])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x1B, 0x04])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x80, 0x71])),
        // 0x1004 UnifiedBattery (idx 3): fn 0x00 capabilities (pct supported bit 0x02), fn 0x01 status
        Ok(reply(dev, 0x03, 0x00, &[0x00, 0x02])),
        Ok(reply(dev, 0x03, 0x01, &[84, 0x04, 0x00])),
        // 0x0003 DeviceFwVersion (idx 2): getCount=3, Main "MPM" 32.01.B0015, all-zero entity, Hardware rev 2
        Ok(reply(dev, 0x02, 0x00, &[3])),
        Ok(reply(
            dev,
            0x02,
            0x01,
            &[0x00, b'M', b'P', b'M', 0x32, 0x01, 0x00, 0x15],
        )),
        Ok(reply(dev, 0x02, 0x01, &[0x00; 8])),
        Ok(reply(
            dev,
            0x02,
            0x01,
            &[0x02, 0x00, 0x00, 0x00, 2, 0x00, 0x00, 0x00],
        )),
        // 0x2201 AdjustableDPI (idx 4): fn 0x01 range 100..=32000 step 50 (0xE032), fn 0x02 1600/800
        Ok(reply(
            dev,
            0x04,
            0x01,
            &[0x00, 0x00, 0x64, 0xE0, 0x32, 0x7D, 0x00],
        )),
        Ok(reply(dev, 0x04, 0x02, &[0x00, 0x06, 0x40, 0x03, 0x20])),
        // 0x8061 ExtendedAdjustableReportRate (idx 5): mask 0x000F, current idx 3 (1000 Hz)
        Ok(reply(dev, 0x05, 0x00, &[0x00, 0x0F])),
        Ok(reply(dev, 0x05, 0x01, &[3])),
        // 0x8100 OnboardProfiles (idx 6): fn 0x00 reply[6]=0x01 reply[7]=5, fn 0x02 Onboard(1), fn 0x04 slot 1
        Ok(reply(dev, 0x06, 0x00, &[0x00, 0x00, 0x01, 5])),
        Ok(reply(dev, 0x06, 0x02, &[1])),
        Ok(reply(dev, 0x06, 0x04, &[0x00, 0x01])),
        // read_onboard_dpi_stages: resolve 0x8100, fn 0x00 (unsupported layout -> Ok(None))
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x06])),
        Ok(reply(dev, 0x06, 0x00, &[0x00, 0x00, 0x01, 5])),
    ]);

    let details = inspect_hidpp_device(&mut transport, dev);

    assert_eq!(
        details.capabilities,
        vec![
            DeviceCapability::Battery,
            DeviceCapability::Firmware,
            DeviceCapability::Dpi {
                min: Some(100),
                max: Some(32000),
                step: Some(50),
                presets: vec![],
            },
            DeviceCapability::PollingRate {
                supported_hz: vec![125, 250, 500, 1000],
            },
            DeviceCapability::OnboardProfiles {
                slot_count: Some(5),
            },
            DeviceCapability::ButtonMapping,
            DeviceCapability::Lighting,
        ]
    );

    let battery = details.telemetry.battery.expect("expected battery");
    assert_eq!(battery.percentage, Some(84));
    assert_eq!(battery.level, Some(BatteryLevel::Good));
    assert_eq!(battery.charging_state, BatteryChargeState::Discharging);

    let firmware = details.telemetry.firmware.expect("expected firmware");
    assert_eq!(
        firmware.components,
        vec![
            FirmwareComponent {
                entity_type: FirmwareEntityType::Main,
                prefix: Some("MPM".into()),
                version: "32.01.B0015".into(),
            },
            FirmwareComponent {
                entity_type: FirmwareEntityType::Hardware,
                prefix: None,
                version: "2".into(),
            },
        ]
    );

    assert_eq!(
        details.telemetry.dpi,
        Some(DpiTelemetry {
            current: 1600,
            default: Some(800),
            stages: None,
        })
    );
    assert_eq!(details.telemetry.polling_rate_hz, Some(1000));
    assert_eq!(
        details.telemetry.profile,
        Some(ProfileSummary {
            active_slot: Some(1),
            name: None,
            mode: Some(ProfileMode::Onboard),
        })
    );
    assert!(details.warnings.is_empty());
}

#[test]
fn falls_back_to_iroot_when_feature_set_missing_and_parses_legacy_battery_preset_dpi_and_report_rate()
 {
    let dev = DIRECT_DEVICE_INDEX;
    let mut transport = MockTransport::new(vec![
        // IRoot(0x0001) -> 0 (missing)
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])),
        // Fallback IRoot queries for known feature IDs:
        // [0x0003, 0x1004, 0x1000, 0x2201, 0x8061, 0x8060, 0x8100, 0x1B04, 0x8070, 0x8071, 0x8081]
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x0003
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x1004
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x02])), // 0x1000 -> idx 2
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x03])), // 0x2201 -> idx 3
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8061
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x04])), // 0x8060 -> idx 4
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8100
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x1B04
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8070
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8071
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8081
        // 0x1000 BatteryStatus (idx 2): 50%, AlmostFull (2)
        Ok(reply(dev, 0x02, 0x00, &[50, 20, 2])),
        // 0x2201 AdjustableDPI (idx 3): presets [400, 800, 1600, 3200], current 800, default 0
        Ok(reply(
            dev,
            0x03,
            0x01,
            &[0x00, 0x01, 0x90, 0x03, 0x20, 0x06, 0x40, 0x0C, 0x80],
        )),
        Ok(reply(dev, 0x03, 0x02, &[0x00, 0x03, 0x20, 0x00, 0x00])),
        // 0x8060 ReportRate (idx 4): mask 0x8B -> [125, 250, 500, 1000], period_ms=2 -> 500 Hz
        Ok(reply(dev, 0x04, 0x00, &[0x8B])),
        Ok(reply(dev, 0x04, 0x01, &[2])),
    ]);

    let details = inspect_hidpp_device(&mut transport, dev);

    assert_eq!(
        details.capabilities,
        vec![
            DeviceCapability::Battery,
            DeviceCapability::Dpi {
                min: Some(400),
                max: Some(3200),
                step: None,
                presets: vec![400, 800, 1600, 3200],
            },
            DeviceCapability::PollingRate {
                supported_hz: vec![125, 250, 500, 1000],
            },
        ]
    );

    let battery = details.telemetry.battery.expect("expected battery");
    assert_eq!(battery.percentage, Some(50));
    assert_eq!(battery.level, None);
    assert_eq!(battery.charging_state, BatteryChargeState::AlmostFull);

    assert_eq!(
        details.telemetry.dpi,
        Some(DpiTelemetry {
            current: 800,
            default: None,
            stages: None,
        })
    );
    assert_eq!(details.telemetry.polling_rate_hz, Some(500));
    assert!(details.warnings.is_empty());
}

#[test]
fn degrades_gracefully_on_partial_timeouts_hidpp_errors_out_of_range_battery_and_halts_on_permission_denied()
 {
    let dev = DIRECT_DEVICE_INDEX;
    let mut partial_transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x01])),
        Ok(reply(dev, 0x01, 0x00, &[4])),
        Ok(reply(dev, 0x01, 0x01, &[0x10, 0x00])), // idx 1 -> 0x1000
        Ok(reply(dev, 0x01, 0x01, &[0x22, 0x01])), // idx 2 -> 0x2201
        Ok(reply(dev, 0x01, 0x01, &[0x80, 0x60])), // idx 3 -> 0x8060
        Ok(reply(dev, 0x01, 0x01, &[0x81, 0x00])), // idx 4 -> 0x8100
        // 0x1000 out-of-range percentage 200 -> percentage: None
        Ok(reply(dev, 0x01, 0x00, &[200, 0, 0])),
        // 0x2201 fn 0x01 and fn 0x02 both time out -> single deduplicated ProbeTimeout
        Err(TransportError::Timeout),
        Err(TransportError::Timeout),
        // 0x8060 fn 0x00 and fn 0x01 return HID++ error 0xFF -> None without warnings
        Ok(hidpp2_error(dev, 0x03, 0x00, 0x02)),
        Ok(hidpp2_error(dev, 0x03, 0x01, 0x02)),
        // 0x8100 continues and succeeds after prior failures
        Ok(reply(dev, 0x04, 0x00, &[0x00, 0x00, 0x01, 3])),
        Ok(reply(dev, 0x04, 0x02, &[2])), // Host
        Ok(reply(dev, 0x04, 0x04, &[0x00, 0x02])),
    ]);

    let partial = inspect_hidpp_device(&mut partial_transport, dev);
    assert_eq!(
        partial.capabilities,
        vec![
            DeviceCapability::Battery,
            DeviceCapability::Dpi {
                min: None,
                max: None,
                step: None,
                presets: vec![],
            },
            DeviceCapability::PollingRate {
                supported_hz: vec![],
            },
            DeviceCapability::OnboardProfiles {
                slot_count: Some(3),
            },
        ]
    );
    let battery = partial.telemetry.battery.expect("expected battery");
    assert_eq!(battery.percentage, None);
    assert_eq!(battery.charging_state, BatteryChargeState::Discharging);
    assert_eq!(partial.telemetry.dpi, None);
    assert_eq!(partial.telemetry.polling_rate_hz, None);
    assert_eq!(
        partial.telemetry.profile,
        Some(ProfileSummary {
            active_slot: Some(2),
            name: None,
            mode: Some(ProfileMode::Host),
        })
    );
    assert_eq!(partial.warnings, vec![ProbeWarning::ProbeTimeout]);

    // Separate PermissionDenied case halts immediately
    let mut perm_transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x01])),
        Ok(reply(dev, 0x01, 0x00, &[2])),
        Ok(reply(dev, 0x01, 0x01, &[0x10, 0x00])),
        Ok(reply(dev, 0x01, 0x01, &[0x22, 0x01])),
        Err(TransportError::PermissionDenied),
        // Trailing packet that must NOT be read because PermissionDenied halts immediately
        Ok(reply(dev, 0x02, 0x01, &[0x00, 0x03, 0x20])),
    ]);
    let perm = inspect_hidpp_device(&mut perm_transport, dev);
    assert_eq!(perm.warnings, vec![ProbeWarning::PermissionDenied]);
    assert!(perm.telemetry.dpi.is_none());
    assert_eq!(perm_transport.written.len(), 5);
    let mut trailing = [0u8; 20];
    assert!(perm_transport.read_timeout(&mut trailing, 0).is_ok());
    assert_eq!(
        perm_transport.read_timeout(&mut trailing, 0),
        Err(TransportError::Timeout)
    );
}

#[test]
fn parses_remaining_variants_deduplicates_lighting_and_caps_counts() {
    let dev = 0x02;
    let mut transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[0x01])),
        Ok(reply(dev, 0x01, 0x00, &[6])),
        Ok(reply(dev, 0x01, 0x01, &[0x10, 0x04])), // idx 1 -> 0x1004
        Ok(reply(dev, 0x01, 0x01, &[0x00, 0x03])), // idx 2 -> 0x0003
        Ok(reply(dev, 0x01, 0x01, &[0x80, 0x61])), // idx 3 -> 0x8061
        Ok(reply(dev, 0x01, 0x01, &[0x81, 0x00])), // idx 4 -> 0x8100
        Ok(reply(dev, 0x01, 0x01, &[0x80, 0x70])), // idx 5 -> 0x8070
        Ok(reply(dev, 0x01, 0x01, &[0x80, 0x71])), // idx 6 -> 0x8071
        // 0x1004: fn 0x00 unsupported (0xFF), fn 0x01 returns 0% + Critical(0x01) + Unknown(9) -> percentage: None
        Ok(hidpp2_error(dev, 0x01, 0x00, 0x02)),
        Ok(reply(dev, 0x01, 0x01, &[0, 0x01, 9])),
        // 0x0003: count = 20 (capped at 16), plus an Io error on one entity -> ProtocolError deduplicated
        Ok(reply(dev, 0x02, 0x00, &[20])),
        Ok(reply(
            dev,
            0x02,
            0x01,
            &[0x01, b'B', b'O', b'T', 0x01, 0x02, 0x00, 0x00],
        )), // Bootloader, no build -> "01.02"
        Ok(reply(
            dev,
            0x02,
            0x01,
            &[0x03, b' ', b'\0', b'T', 0x00, 0x01, 0x00, 0x02],
        )), // Touchpad, prefix "T"
        Ok(reply(
            dev,
            0x02,
            0x01,
            &[0x04, 0, 0, 0, 0x01, 0x00, 0x00, 0x00],
        )), // OpticalSensor
        Ok(reply(
            dev,
            0x02,
            0x01,
            &[0x05, 0, 0, 0, 0x01, 0x00, 0x00, 0x00],
        )), // SoftDevice
        Ok(reply(
            dev,
            0x02,
            0x01,
            &[0x06, 0, 0, 0, 0x01, 0x00, 0x00, 0x00],
        )), // RfCompanion
        Ok(reply(
            dev,
            0x02,
            0x01,
            &[0x09, 0, 0, 0, 0x01, 0x00, 0x00, 0x00],
        )), // Other(9)
        Err(TransportError::Io("bus glitch".into())),
        Err(TransportError::Io("bus glitch".into())),
        Ok(reply(dev, 0x02, 0x01, &[0x00; 8])),
        Ok(reply(dev, 0x02, 0x01, &[0x00; 8])),
        Ok(reply(dev, 0x02, 0x01, &[0x00; 8])),
        Ok(reply(dev, 0x02, 0x01, &[0x00; 8])),
        Ok(reply(dev, 0x02, 0x01, &[0x00; 8])),
        Ok(reply(dev, 0x02, 0x01, &[0x00; 8])),
        Ok(reply(dev, 0x02, 0x01, &[0x00; 8])),
        Ok(reply(dev, 0x02, 0x01, &[0x00; 8])),
        Ok(reply(dev, 0x02, 0x01, &[0x00; 8])),
        Ok(reply(dev, 0x02, 0x01, &[0x00; 8])),
        // 0x8061: bits 4..=6 -> [2000, 4000, 8000], out-of-range rate idx 9 -> None
        Ok(reply(dev, 0x03, 0x00, &[0x00, 0x70])),
        Ok(reply(dev, 0x03, 0x01, &[9])),
        // 0x8100: slot_count=0 -> None, Unknown(99) mode, active_slot=0x0101 (>255 -> None)
        Ok(reply(dev, 0x04, 0x00, &[0x00, 0x00, 0x00, 0])),
        Ok(reply(dev, 0x04, 0x02, &[99])),
        Ok(reply(dev, 0x04, 0x04, &[0x01, 0x01])),
    ]);

    let details = inspect_hidpp_device(&mut transport, dev);
    assert_eq!(
        details.capabilities,
        vec![
            DeviceCapability::Battery,
            DeviceCapability::Firmware,
            DeviceCapability::PollingRate {
                supported_hz: vec![2000, 4000, 8000],
            },
            DeviceCapability::OnboardProfiles { slot_count: None },
            DeviceCapability::Lighting,
        ]
    );
    // Only 16 firmware queries were issued despite count=20 (plus 1+1+6 feature table + 2 batt + 1 count + 2 rate + 3 profile + 2 lighting probes = 34)
    assert_eq!(transport.written.len(), 34);

    let battery = details.telemetry.battery.unwrap();
    assert_eq!(battery.percentage, None);
    assert_eq!(battery.level, Some(BatteryLevel::Critical));
    assert_eq!(battery.charging_state, BatteryChargeState::Unknown(9));

    let fw = details.telemetry.firmware.unwrap();
    assert_eq!(fw.components.len(), 6);
    assert_eq!(fw.components[0].entity_type, FirmwareEntityType::Bootloader);
    assert_eq!(fw.components[0].prefix, Some("BOT".into()));
    assert_eq!(fw.components[0].version, "01.02");
    assert_eq!(fw.components[1].entity_type, FirmwareEntityType::Touchpad);
    assert_eq!(fw.components[1].prefix, Some("T".into()));
    assert_eq!(
        fw.components[2].entity_type,
        FirmwareEntityType::OpticalSensor
    );
    assert_eq!(fw.components[3].entity_type, FirmwareEntityType::SoftDevice);
    assert_eq!(
        fw.components[4].entity_type,
        FirmwareEntityType::RfCompanion
    );
    assert_eq!(fw.components[5].entity_type, FirmwareEntityType::Other(9));

    assert_eq!(details.telemetry.polling_rate_hz, None);
    assert_eq!(
        details.telemetry.profile,
        Some(ProfileSummary {
            active_slot: None,
            name: None,
            mode: Some(ProfileMode::Unknown(99)),
        })
    );
    assert_eq!(
        details.warnings,
        vec![ProbeWarning::ProtocolError("bus glitch".into())]
    );
}

fn crc16_ccitt(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

fn build_v5_sector(
    size: usize,
    default_idx: u8,
    switched_idx: u8,
    slots: [u16; 5],
    corrupt_crc: bool,
) -> Vec<u8> {
    let mut sector = vec![0x00u8; size];
    sector[0x00] = 1; // 1000 Hz
    sector[0x01] = default_idx;
    sector[0x02] = switched_idx;
    for (i, dpi) in slots.iter().enumerate() {
        let offset = 0x03 + i * 2;
        sector[offset..offset + 2].copy_from_slice(&dpi.to_le_bytes());
    }
    let crc = crc16_ccitt(&sector[..size - 2]);
    let written_crc = if corrupt_crc { crc ^ 0x00FF } else { crc };
    sector[size - 2..].copy_from_slice(&written_crc.to_be_bytes());
    sector
}

#[test]
fn test_inspect_populates_dpi_stages_and_0x1b04_controls() {
    let dev = 0x01;
    let feat_set_idx = 0x01;
    let dpi_idx = 0x02;
    let onboard_idx = 0x03;
    let buttons_idx = 0x04;
    let sector_size = 32usize;
    let sector = build_v5_sector(sector_size, 1, 0, [400, 800, 1600, 3200, 0], false);
    let [sz_hi, sz_lo] = (sector_size as u16).to_be_bytes();

    let mut responses = vec![
        // IRoot(0x0001) -> feature set idx 1
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[feat_set_idx])),
        // IFeatureSet.getCount() -> 4 features
        Ok(reply(dev, feat_set_idx, 0x00, &[4])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x00, 0x01])), // idx 1
        Ok(reply(dev, feat_set_idx, 0x01, &[0x22, 0x01])), // idx 2
        Ok(reply(dev, feat_set_idx, 0x01, &[0x81, 0x00])), // idx 3
        Ok(reply(dev, feat_set_idx, 0x01, &[0x1B, 0x04])), // idx 4
        // 0x2201 AdjustableDPI: range 100..=32000 step 50, current 800, default 800
        Ok(reply(
            dev,
            dpi_idx,
            0x01,
            &[0x00, 0x00, 0x64, 0xE0, 0x32, 0x7D, 0x00],
        )),
        Ok(reply(dev, dpi_idx, 0x02, &[0x00, 0x03, 0x20, 0x03, 0x20])),
        // 0x8100 OnboardProfiles (inspect_onboard_profiles)
        Ok(reply(
            dev,
            onboard_idx,
            0x00,
            &[0x01, 0x05, 0x01, 1, 0x00, 0x00, 0x00, sz_hi, sz_lo],
        )),
        Ok(reply(dev, onboard_idx, 0x02, &[1])), // Onboard mode
        Ok(reply(dev, onboard_idx, 0x04, &[0x00, 0x01])), // slot 1
        // read_onboard_dpi_stages: resolve 0x8100, desc, active slot, sector chunks
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[onboard_idx])),
        Ok(reply(
            dev,
            onboard_idx,
            0x00,
            &[0x01, 0x05, 0x01, 1, 0x00, 0x00, 0x00, sz_hi, sz_lo],
        )),
        Ok(reply(dev, onboard_idx, 0x04, &[0x00, 0x01])),
    ];
    for chunk in sector.chunks(16) {
        responses.push(Ok(reply(dev, onboard_idx, 0x05, chunk)));
    }
    // 0x1B04 SpecialKeysMSEButtons: count = 3, CIDs: 0x0050 (left), 0x00FD (dpi-switch), 0x00FE (dpi-up)
    responses.push(Ok(reply(dev, buttons_idx, 0x00, &[3])));
    responses.push(Ok(reply(dev, buttons_idx, 0x01, &[0x00, 0x50])));
    responses.push(Ok(reply(dev, buttons_idx, 0x01, &[0x00, 0xFD])));
    responses.push(Ok(reply(dev, buttons_idx, 0x01, &[0x00, 0xFE])));

    let mut transport = MockTransport::new(responses);
    let details = inspect_hidpp_device(&mut transport, dev);

    let dpi = details.telemetry.dpi.expect("expected dpi telemetry");
    assert_eq!(
        dpi.stages,
        Some(DpiStageConfig {
            slots: vec![Some(400), Some(800), Some(1600), Some(3200), None],
            default_index: 1,
            switched_index: Some(0),
            has_cycle_control: true,
            has_shift_control: true,
        })
    );
    assert!(details.warnings.is_empty());
}

#[test]
fn test_inspect_leaves_stages_none_for_unsupported_onboard_layout() {
    let dev = 0x01;
    let feat_set_idx = 0x01;
    let dpi_idx = 0x02;
    let onboard_idx = 0x03;

    let mut transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[feat_set_idx])),
        Ok(reply(dev, feat_set_idx, 0x00, &[3])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x00, 0x01])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x22, 0x01])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x81, 0x00])),
        // 0x2201 AdjustableDPI
        Ok(reply(
            dev,
            dpi_idx,
            0x01,
            &[0x00, 0x00, 0x64, 0xE0, 0x32, 0x7D, 0x00],
        )),
        Ok(reply(dev, dpi_idx, 0x02, &[0x00, 0x03, 0x20, 0x03, 0x20])),
        // 0x8100 OnboardProfiles: unknown (memory_model_id=0x09, profile_format_id=0x99)
        Ok(reply(
            dev,
            onboard_idx,
            0x00,
            &[0x09, 0x99, 0x01, 2, 0x00, 0x00, 0x00, 0x00, 0x20],
        )),
        Ok(reply(dev, onboard_idx, 0x02, &[1])),
        Ok(reply(dev, onboard_idx, 0x04, &[0x00, 0x01])),
        // read_onboard_dpi_stages: resolve 0x8100, desc (unknown layout -> Ok(None))
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[onboard_idx])),
        Ok(reply(
            dev,
            onboard_idx,
            0x00,
            &[0x09, 0x99, 0x01, 2, 0x00, 0x00, 0x00, 0x00, 0x20],
        )),
    ]);

    let details = inspect_hidpp_device(&mut transport, dev);

    let dpi = details.telemetry.dpi.expect("expected dpi telemetry");
    assert_eq!(dpi.stages, None);
    assert!(details.warnings.is_empty());
}

#[test]
fn test_inspect_records_warning_and_continues_on_stage_crc_error() {
    let dev = 0x01;
    let feat_set_idx = 0x01;
    let dpi_idx = 0x02;
    let onboard_idx = 0x03;
    let sector_size = 32usize;
    let sector = build_v5_sector(sector_size, 0, 0, [400, 800, 1600, 3200, 0], true);
    let [sz_hi, sz_lo] = (sector_size as u16).to_be_bytes();

    let mut responses = vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[feat_set_idx])),
        Ok(reply(dev, feat_set_idx, 0x00, &[5])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x00, 0x01])), // idx 1
        Ok(reply(dev, feat_set_idx, 0x01, &[0x22, 0x01])), // idx 2
        Ok(reply(dev, feat_set_idx, 0x01, &[0x81, 0x00])), // idx 3
        Ok(reply(dev, feat_set_idx, 0x01, &[0x1B, 0x04])), // idx 4
        Ok(reply(dev, feat_set_idx, 0x01, &[0x80, 0x71])), // idx 5
        // 0x2201 AdjustableDPI
        Ok(reply(
            dev,
            dpi_idx,
            0x01,
            &[0x00, 0x00, 0x64, 0xE0, 0x32, 0x7D, 0x00],
        )),
        Ok(reply(dev, dpi_idx, 0x02, &[0x00, 0x03, 0x20, 0x03, 0x20])),
        // 0x8100 OnboardProfiles
        Ok(reply(
            dev,
            onboard_idx,
            0x00,
            &[0x01, 0x05, 0x01, 1, 0x00, 0x00, 0x00, sz_hi, sz_lo],
        )),
        Ok(reply(dev, onboard_idx, 0x02, &[1])),
        Ok(reply(dev, onboard_idx, 0x04, &[0x00, 0x01])),
        // read_onboard_dpi_stages: resolve 0x8100, desc, active slot, corrupted sector
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[onboard_idx])),
        Ok(reply(
            dev,
            onboard_idx,
            0x00,
            &[0x01, 0x05, 0x01, 1, 0x00, 0x00, 0x00, sz_hi, sz_lo],
        )),
        Ok(reply(dev, onboard_idx, 0x04, &[0x00, 0x01])),
    ];
    for chunk in sector.chunks(16) {
        responses.push(Ok(reply(dev, onboard_idx, 0x05, chunk)));
    }

    let mut transport = MockTransport::new(responses);
    let details = inspect_hidpp_device(&mut transport, dev);

    let dpi = details.telemetry.dpi.expect("expected dpi telemetry");
    assert_eq!(dpi.stages, None);
    assert!(
        details
            .warnings
            .iter()
            .any(|w| matches!(w, ProbeWarning::ProtocolError(msg) if msg.contains("CRC"))),
        "expected CRC ProtocolError warning, got {:?}",
        details.warnings
    );
    assert!(
        details
            .capabilities
            .contains(&DeviceCapability::ButtonMapping)
    );
    assert!(details.capabilities.contains(&DeviceCapability::Lighting));
}

#[test]
fn inspect_populates_lighting_telemetry_and_single_capability_for_8071_and_8081() {
    let dev = 0x01;
    let feat_set_idx = 0x01;

    let mut transport = MockTransport::new(vec![
        // IRoot(0x0001) -> feature set idx 1
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[feat_set_idx])),
        // IFeatureSet.getCount() -> 2 features: 0x8081 (idx 1), 0x8071 (idx 2)
        Ok(reply(dev, feat_set_idx, 0x00, &[2])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x80, 0x81])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x80, 0x71])),
        // 0x8071 (idx 2): fn 0x00 cluster count 0 (G705 style), fn 0x05 sleep-on-idle -> 0 (disabled)
        Ok(reply(dev, 0x02, 0x00, &[0x00; 16])),
        Ok(reply(dev, 0x02, 0x05, &[0x00, 0x00])),
        // 0x8081 (idx 1): fn 0x00 zone info for zones 0, 1, 2
        Ok(reply(dev, 0x01, 0x00, &[0x00, 0x00, 0x0F])),
        Ok(reply(dev, 0x01, 0x00, &[0x01, 0x00, 0x0F])),
        Ok(reply(dev, 0x01, 0x00, &[0x02, 0x00, 0x0F])),
    ]);

    let details = inspect_hidpp_device(&mut transport, dev);

    assert_eq!(
        details
            .capabilities
            .iter()
            .filter(|c| **c == DeviceCapability::Lighting)
            .count(),
        1,
        "DeviceCapability::Lighting must be pushed exactly once"
    );

    let lighting = details
        .telemetry
        .lighting
        .expect("expected lighting telemetry to be populated");
    assert!(!lighting.onboard_supported);
    assert!(lighting.sleep_on_idle_supported);
    assert_eq!(lighting.sleep_on_idle_enabled, Some(false));
    assert_eq!(lighting.zones.len(), 3);
    assert!(lighting.zones.iter().all(|z| z.supports_per_zone_color));
    assert!(
        lighting.zones[0]
            .supported_effects
            .contains(&LightingEffect::Static)
    );
    assert!(details.warnings.is_empty());
}

#[test]
fn inspect_lighting_protocol_error_records_warning_and_preserves_telemetry() {
    let dev = 0x01;
    let feat_set_idx = 0x01;

    let mut transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[feat_set_idx])),
        Ok(reply(dev, feat_set_idx, 0x00, &[3])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x10, 0x00])), // idx 1 -> 0x1000 battery
        Ok(reply(dev, feat_set_idx, 0x01, &[0x22, 0x01])), // idx 2 -> 0x2201 dpi
        Ok(reply(dev, feat_set_idx, 0x01, &[0x80, 0x71])), // idx 3 -> 0x8071 lighting
        // Battery: 75%, discharging
        Ok(reply(dev, 0x01, 0x00, &[75, 0, 0])),
        // DPI: range 400..=3200 step 400, current 800 default 800
        Ok(reply(
            dev,
            0x02,
            0x01,
            &[0x00, 0x01, 0x90, 0xE1, 0x90, 0x0C, 0x80],
        )),
        Ok(reply(dev, 0x02, 0x02, &[0x00, 0x03, 0x20, 0x03, 0x20])),
        // 0x8071 fn 0x00 returns transport I/O error
        Err(TransportError::Io("lighting bus error".into())),
    ]);

    let details = inspect_hidpp_device(&mut transport, dev);

    assert_eq!(
        details.telemetry.battery.as_ref().and_then(|b| b.percentage),
        Some(75)
    );
    assert_eq!(
        details.telemetry.dpi.as_ref().map(|d| d.current),
        Some(800)
    );
    assert!(details.telemetry.lighting.is_none());
    assert!(
        details
            .warnings
            .iter()
            .any(|w| matches!(w, ProbeWarning::ProtocolError(msg) if msg.contains("lighting bus error"))),
        "expected ProtocolError warning for lighting failure, got {:?}",
        details.warnings
    );
}

#[test]
fn inspect_lighting_permission_denied_halts_immediately() {
    let dev = 0x01;
    let feat_set_idx = 0x01;

    let mut transport = MockTransport::new(vec![
        Ok(reply(dev, FEATURE_IROOT, 0x00, &[feat_set_idx])),
        Ok(reply(dev, feat_set_idx, 0x00, &[2])),
        Ok(reply(dev, feat_set_idx, 0x01, &[0x80, 0x71])), // idx 1 -> 0x8071
        Ok(reply(dev, feat_set_idx, 0x01, &[0x80, 0x81])), // idx 2 -> 0x8081
        Err(TransportError::PermissionDenied),
        // Trailing packet must NOT be read after PermissionDenied
        Ok(reply(dev, 0x02, 0x00, &[0x00, 0x00, 0x0F])),
    ]);

    let details = inspect_hidpp_device(&mut transport, dev);

    assert_eq!(details.warnings, vec![ProbeWarning::PermissionDenied]);
    assert!(details.telemetry.lighting.is_none());
    let mut trailing = [0u8; 20];
    assert!(transport.read_timeout(&mut trailing, 0).is_ok());
}
