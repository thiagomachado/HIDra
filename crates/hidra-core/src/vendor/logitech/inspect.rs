use std::collections::HashMap;

use crate::backend::{HidTransport, TransportError};
use crate::capabilities::{
    BatteryChargeState, BatteryLevel, BatteryStatus, DeviceCapability, DpiTelemetry,
    FirmwareComponent, FirmwareEntityType, FirmwareInfo, InspectionDetails, ProfileMode,
    ProfileSummary,
};
use crate::model::ProbeWarning;
use crate::vendor::logitech::hidpp::{FEATURE_IROOT, LONG_REPORT_LEN, send_and_receive_strict};
use crate::vendor::logitech::warning_from_transport_error;

pub(crate) const FEATURE_ID_FEATURE_SET: u16 = 0x0001;
const FEATURE_ID_DEVICE_FW_VERSION: u16 = 0x0003;
const FEATURE_ID_BATTERY_STATUS: u16 = 0x1000;
const FEATURE_ID_UNIFIED_BATTERY: u16 = 0x1004;
pub(crate) const FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS: u16 = 0x1B04;
pub(crate) const FEATURE_ID_ADJUSTABLE_DPI: u16 = 0x2201;
pub(crate) const FEATURE_ID_REPORT_RATE: u16 = 0x8060;
pub(crate) const FEATURE_ID_EXT_REPORT_RATE: u16 = 0x8061;
const FEATURE_ID_COLOR_LED_EFFECTS: u16 = 0x8070;
const FEATURE_ID_RGB_EFFECTS: u16 = 0x8071;
pub(crate) const FEATURE_ID_ONBOARD_PROFILES: u16 = 0x8100;

pub(crate) const MAX_FEATURE_SET_COUNT: u8 = 128;
const MAX_FW_ENTITIES: usize = 16;
pub(crate) const EXT_REPORT_RATES_HZ: [u16; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];
const FALLBACK_FEATURE_IDS: [u16; 10] = [
    FEATURE_ID_DEVICE_FW_VERSION,
    FEATURE_ID_UNIFIED_BATTERY,
    FEATURE_ID_BATTERY_STATUS,
    FEATURE_ID_ADJUSTABLE_DPI,
    FEATURE_ID_EXT_REPORT_RATE,
    FEATURE_ID_REPORT_RATE,
    FEATURE_ID_ONBOARD_PROFILES,
    FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS,
    FEATURE_ID_COLOR_LED_EFFECTS,
    FEATURE_ID_RGB_EFFECTS,
];

struct QuerySession<'a> {
    transport: &'a mut dyn HidTransport,
    device_index: u8,
    details: InspectionDetails,
    halted: bool,
}

impl<'a> QuerySession<'a> {
    fn new(transport: &'a mut dyn HidTransport, device_index: u8) -> Self {
        Self {
            transport,
            device_index,
            details: InspectionDetails::default(),
            halted: false,
        }
    }

    fn query(
        &mut self,
        feature_index: u8,
        function_id: u8,
        params: &[u8],
    ) -> Option<[u8; LONG_REPORT_LEN]> {
        if self.halted {
            return None;
        }
        match send_and_receive_strict(
            self.transport,
            self.device_index,
            feature_index,
            function_id,
            params,
        ) {
            Ok(reply) => reply,
            Err(TransportError::PermissionDenied) => {
                push_warning(&mut self.details.warnings, ProbeWarning::PermissionDenied);
                self.halted = true;
                None
            }
            Err(err) => {
                push_warning(
                    &mut self.details.warnings,
                    warning_from_transport_error(err),
                );
                None
            }
        }
    }
}

fn push_warning(warnings: &mut Vec<ProbeWarning>, warning: ProbeWarning) {
    if !warnings.contains(&warning) {
        warnings.push(warning);
    }
}

fn discover_features(session: &mut QuerySession<'_>) -> HashMap<u16, u8> {
    let mut features = HashMap::new();
    let feat_set_idx = session
        .query(FEATURE_IROOT, 0x00, &FEATURE_ID_FEATURE_SET.to_be_bytes())
        .map(|reply| reply[4])
        .unwrap_or(0);
    if session.halted {
        return features;
    }

    if feat_set_idx != 0
        && let Some(count_reply) = session.query(feat_set_idx, 0x00, &[])
    {
        let count = count_reply[4].min(MAX_FEATURE_SET_COUNT);
        for idx in 1..=count {
            let Some(reply) = session.query(feat_set_idx, 0x01, &[idx]) else {
                if session.halted {
                    return features;
                }
                continue;
            };
            let feature_id = u16::from_be_bytes([reply[4], reply[5]]);
            if feature_id != 0 {
                features.insert(feature_id, idx);
            }
        }
        return features;
    }
    if session.halted {
        return features;
    }

    for &feature_id in &FALLBACK_FEATURE_IDS {
        if let Some(reply) = session.query(FEATURE_IROOT, 0x00, &feature_id.to_be_bytes()) {
            let idx = reply[4];
            if idx != 0 {
                features.insert(feature_id, idx);
            }
        } else if session.halted {
            return features;
        }
    }

    features
}

fn parse_unified_battery(reply: &[u8; LONG_REPORT_LEN], pct_supported: bool) -> BatteryStatus {
    let raw_pct = reply[4];
    let level_mask = reply[5];
    let raw_state = reply[6];
    let percentage = if raw_pct <= 100 && (raw_pct > 0 || pct_supported) {
        Some(raw_pct)
    } else {
        None
    };
    let level = if (level_mask & 0x08) != 0 {
        Some(BatteryLevel::Full)
    } else if (level_mask & 0x04) != 0 {
        Some(BatteryLevel::Good)
    } else if (level_mask & 0x02) != 0 {
        Some(BatteryLevel::Low)
    } else if (level_mask & 0x01) != 0 {
        Some(BatteryLevel::Critical)
    } else {
        None
    };
    let charging_state = match raw_state {
        0 => BatteryChargeState::Discharging,
        1 => BatteryChargeState::Charging,
        2 => BatteryChargeState::SlowCharging,
        3 => BatteryChargeState::Full,
        4 => BatteryChargeState::Error,
        other => BatteryChargeState::Unknown(other),
    };
    BatteryStatus {
        percentage,
        level,
        charging_state,
    }
}

fn parse_legacy_battery(reply: &[u8; LONG_REPORT_LEN]) -> BatteryStatus {
    let raw_pct = reply[4];
    let raw_status = reply[6];
    let percentage = (raw_pct <= 100).then_some(raw_pct);
    let charging_state = match raw_status {
        0 => BatteryChargeState::Discharging,
        1 => BatteryChargeState::Charging,
        2 => BatteryChargeState::AlmostFull,
        3 => BatteryChargeState::Full,
        4 => BatteryChargeState::SlowCharging,
        5 | 6 => BatteryChargeState::Error,
        other => BatteryChargeState::Unknown(other),
    };
    BatteryStatus {
        percentage,
        level: None,
        charging_state,
    }
}

fn inspect_battery(session: &mut QuerySession<'_>, features: &HashMap<u16, u8>) {
    if let Some(&idx) = features.get(&FEATURE_ID_UNIFIED_BATTERY) {
        let caps_reply = session.query(idx, 0x00, &[]);
        if session.halted {
            return;
        }
        let pct_supported = caps_reply.is_some_and(|r| (r[5] & 0x02) != 0);
        let status_reply = session.query(idx, 0x01, &[]);
        if session.halted {
            return;
        }
        session.details.capabilities.push(DeviceCapability::Battery);
        session.details.telemetry.battery =
            status_reply.map(|reply| parse_unified_battery(&reply, pct_supported));
    } else if let Some(&idx) = features.get(&FEATURE_ID_BATTERY_STATUS) {
        let status_reply = session.query(idx, 0x00, &[]);
        if session.halted {
            return;
        }
        session.details.capabilities.push(DeviceCapability::Battery);
        session.details.telemetry.battery = status_reply.map(|reply| parse_legacy_battery(&reply));
    }
}

fn parse_firmware_component(reply: &[u8; LONG_REPORT_LEN]) -> Option<FirmwareComponent> {
    let entity_type = match reply[4] & 0x0F {
        0 => FirmwareEntityType::Main,
        1 => FirmwareEntityType::Bootloader,
        2 => FirmwareEntityType::Hardware,
        3 => FirmwareEntityType::Touchpad,
        4 => FirmwareEntityType::OpticalSensor,
        5 => FirmwareEntityType::SoftDevice,
        6 => FirmwareEntityType::RfCompanion,
        other => FirmwareEntityType::Other(other),
    };
    let prefix_raw = String::from_utf8_lossy(&reply[5..8])
        .replace('\0', "")
        .trim()
        .to_string();
    let prefix = (!prefix_raw.is_empty()).then_some(prefix_raw);
    let rev = reply[8];
    let sub_rev = reply[9];
    let build = u16::from_be_bytes([reply[10], reply[11]]);

    if prefix.is_none() && rev == 0 && sub_rev == 0 && build == 0 {
        return None;
    }

    let version = if entity_type == FirmwareEntityType::Hardware && sub_rev == 0 && build == 0 {
        format!("{rev}")
    } else if build != 0 {
        format!("{rev:02x}.{sub_rev:02x}.B{build:04X}")
    } else {
        format!("{rev:02x}.{sub_rev:02x}")
    };

    Some(FirmwareComponent {
        entity_type,
        prefix,
        version,
    })
}

fn inspect_firmware(session: &mut QuerySession<'_>, features: &HashMap<u16, u8>) {
    let Some(&idx) = features.get(&FEATURE_ID_DEVICE_FW_VERSION) else {
        return;
    };
    let mut components = Vec::new();
    if let Some(count_reply) = session.query(idx, 0x00, &[]) {
        let count = usize::from(count_reply[4]).min(MAX_FW_ENTITIES);
        for entity_idx in 0..count {
            let Some(reply) = session.query(idx, 0x01, &[entity_idx as u8]) else {
                if session.halted {
                    return;
                }
                continue;
            };
            if let Some(component) = parse_firmware_component(&reply) {
                components.push(component);
            }
        }
    } else if session.halted {
        return;
    }

    session
        .details
        .capabilities
        .push(DeviceCapability::Firmware);
    if !components.is_empty() {
        session.details.telemetry.firmware = Some(FirmwareInfo { components });
    }
}

pub(crate) fn parse_dpi_list(
    reply: &[u8; LONG_REPORT_LEN],
) -> (Option<u16>, Option<u16>, Option<u16>, Vec<u16>) {
    let mut words = Vec::with_capacity(7);
    for chunk in reply[5..19].as_chunks::<2>().0 {
        let word = u16::from_be_bytes(*chunk);
        if word == 0 {
            break;
        }
        words.push(word);
    }

    if let Some(range) = words.windows(3).find(|win| win[1] > 0xE000) {
        return (
            Some(range[0]),
            Some(range[2]),
            Some(range[1] - 0xE000),
            Vec::new(),
        );
    }

    let min = words.first().copied();
    let max = words.last().copied();
    (min, max, None, words)
}

fn inspect_dpi(session: &mut QuerySession<'_>, features: &HashMap<u16, u8>) {
    let Some(&idx) = features.get(&FEATURE_ID_ADJUSTABLE_DPI) else {
        return;
    };
    let list_reply = session.query(idx, 0x01, &[0x00]);
    if session.halted {
        return;
    }
    let current_reply = session.query(idx, 0x02, &[0x00]);
    if session.halted {
        return;
    }

    let (min, max, step, presets) =
        list_reply
            .as_ref()
            .map(parse_dpi_list)
            .unwrap_or((None, None, None, Vec::new()));

    session.details.capabilities.push(DeviceCapability::Dpi {
        min,
        max,
        step,
        presets,
    });

    if let Some(reply) = current_reply {
        let current = u16::from_be_bytes([reply[5], reply[6]]);
        let raw_default = u16::from_be_bytes([reply[7], reply[8]]);
        if current > 0 {
            session.details.telemetry.dpi = Some(DpiTelemetry {
                current,
                default: (raw_default != 0).then_some(raw_default),
            });
        }
    }
}

fn inspect_polling_rate(session: &mut QuerySession<'_>, features: &HashMap<u16, u8>) {
    if let Some(&idx) = features.get(&FEATURE_ID_EXT_REPORT_RATE) {
        let caps_reply = session.query(idx, 0x00, &[0x00]);
        if session.halted {
            return;
        }
        let rate_reply = session.query(idx, 0x01, &[]);
        if session.halted {
            return;
        }

        let supported_hz = caps_reply
            .map(|reply| {
                let mask = u16::from_be_bytes([reply[4], reply[5]]);
                EXT_REPORT_RATES_HZ
                    .iter()
                    .enumerate()
                    .filter_map(|(bit, &hz)| ((mask & (1 << bit)) != 0).then_some(hz))
                    .collect()
            })
            .unwrap_or_default();

        session
            .details
            .capabilities
            .push(DeviceCapability::PollingRate { supported_hz });

        if let Some(reply) = rate_reply {
            let rate_idx = usize::from(reply[4]);
            if let Some(&hz) = EXT_REPORT_RATES_HZ.get(rate_idx) {
                session.details.telemetry.polling_rate_hz = Some(hz);
            }
        }
    } else if let Some(&idx) = features.get(&FEATURE_ID_REPORT_RATE) {
        let list_reply = session.query(idx, 0x00, &[]);
        if session.halted {
            return;
        }
        let rate_reply = session.query(idx, 0x01, &[]);
        if session.halted {
            return;
        }

        let supported_hz = list_reply
            .map(|reply| {
                let mask = reply[4];
                let mut rates: Vec<u16> = (0u16..8)
                    .filter(|&bit| (mask & (1 << bit)) != 0)
                    .map(|bit| 1000 / (bit + 1))
                    .collect();
                rates.sort_unstable();
                rates.dedup();
                rates
            })
            .unwrap_or_default();

        session
            .details
            .capabilities
            .push(DeviceCapability::PollingRate { supported_hz });

        if let Some(reply) = rate_reply {
            session.details.telemetry.polling_rate_hz = 1000u16.checked_div(u16::from(reply[4]));
        }
    }
}

fn inspect_onboard_profiles(session: &mut QuerySession<'_>, features: &HashMap<u16, u8>) {
    let Some(&idx) = features.get(&FEATURE_ID_ONBOARD_PROFILES) else {
        return;
    };
    let desc_reply = session.query(idx, 0x00, &[]);
    if session.halted {
        return;
    }
    let mode_reply = session.query(idx, 0x02, &[]);
    if session.halted {
        return;
    }
    let profile_reply = session.query(idx, 0x04, &[]);
    if session.halted {
        return;
    }

    let slot_count = desc_reply.and_then(|reply| (reply[7] > 0).then_some(reply[7]));
    session
        .details
        .capabilities
        .push(DeviceCapability::OnboardProfiles { slot_count });

    let mode = mode_reply.map(|reply| match reply[4] {
        1 => ProfileMode::Onboard,
        2 => ProfileMode::Host,
        other => ProfileMode::Unknown(other),
    });
    let active_slot = profile_reply.and_then(|reply| {
        let raw_id = u16::from_be_bytes([reply[4], reply[5]]);
        (1..=255).contains(&raw_id).then_some(raw_id as u8)
    });

    if active_slot.is_some() || mode.is_some() {
        session.details.telemetry.profile = Some(ProfileSummary {
            active_slot,
            name: None,
            mode,
        });
    }
}

/// Inspects capabilities and read-only telemetry for a single HID++ 2.0 device or slot.
pub fn inspect_hidpp_device(
    transport: &mut dyn HidTransport,
    device_index: u8,
) -> InspectionDetails {
    let mut session = QuerySession::new(transport, device_index);
    let features = discover_features(&mut session);
    if session.halted {
        return session.details;
    }

    let inspectors = [
        inspect_battery,
        inspect_firmware,
        inspect_dpi,
        inspect_polling_rate,
        inspect_onboard_profiles,
    ];
    for inspect_fn in inspectors {
        inspect_fn(&mut session, &features);
        if session.halted {
            return session.details;
        }
    }

    if features.contains_key(&FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS) {
        session
            .details
            .capabilities
            .push(DeviceCapability::ButtonMapping);
    }
    if features.contains_key(&FEATURE_ID_COLOR_LED_EFFECTS)
        || features.contains_key(&FEATURE_ID_RGB_EFFECTS)
    {
        session
            .details
            .capabilities
            .push(DeviceCapability::Lighting);
    }

    session.details
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{HidTransport, TransportError};
    use crate::capabilities::{
        BatteryChargeState, BatteryLevel, DeviceCapability, DpiTelemetry, FirmwareComponent,
        FirmwareEntityType, ProfileMode, ProfileSummary,
    };
    use crate::model::ProbeWarning;
    use crate::vendor::logitech::hidpp::{DIRECT_DEVICE_INDEX, FEATURE_IROOT, LONG_REPORT_LEN};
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

    fn hidpp_reply(
        device_index: u8,
        feature_index: u8,
        function_id: u8,
        payload: &[u8],
    ) -> Vec<u8> {
        let mut pkt = vec![0u8; LONG_REPORT_LEN];
        pkt[0] = 0x11;
        pkt[1] = device_index;
        pkt[2] = feature_index;
        pkt[3] = ((function_id & 0x0F) << 4) | 0x0A;
        let len = payload.len().min(LONG_REPORT_LEN - 4);
        pkt[4..4 + len].copy_from_slice(&payload[..len]);
        pkt
    }

    fn hidpp2_error(device_index: u8, feature_index: u8, function_id: u8, err_code: u8) -> Vec<u8> {
        let mut pkt = vec![0u8; LONG_REPORT_LEN];
        pkt[0] = 0x11;
        pkt[1] = device_index;
        pkt[2] = 0xFF;
        pkt[3] = feature_index;
        pkt[4] = ((function_id & 0x0F) << 4) | 0x0A;
        pkt[5] = err_code;
        pkt
    }

    #[test]
    fn inspects_full_mouse_via_feature_set_with_unified_battery_range_dpi_ext_rate_and_profiles() {
        let dev = 0x01;
        let feat_set_idx = 0x01;

        let mut transport = MockTransport::new(vec![
            // IRoot(0x0001) -> feature index 1
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[feat_set_idx])),
            // IFeatureSet.getCount() -> 8 features
            Ok(hidpp_reply(dev, feat_set_idx, 0x00, &[8])),
            // getFeatureID(1..=8)
            Ok(hidpp_reply(dev, feat_set_idx, 0x01, &[0x00, 0x01])),
            Ok(hidpp_reply(dev, feat_set_idx, 0x01, &[0x00, 0x03])),
            Ok(hidpp_reply(dev, feat_set_idx, 0x01, &[0x10, 0x04])),
            Ok(hidpp_reply(dev, feat_set_idx, 0x01, &[0x22, 0x01])),
            Ok(hidpp_reply(dev, feat_set_idx, 0x01, &[0x80, 0x61])),
            Ok(hidpp_reply(dev, feat_set_idx, 0x01, &[0x81, 0x00])),
            Ok(hidpp_reply(dev, feat_set_idx, 0x01, &[0x1B, 0x04])),
            Ok(hidpp_reply(dev, feat_set_idx, 0x01, &[0x80, 0x71])),
            // 0x1004 UnifiedBattery (idx 3): fn 0x00 capabilities (pct supported bit 0x02), fn 0x01 status
            Ok(hidpp_reply(dev, 0x03, 0x00, &[0x00, 0x02])),
            Ok(hidpp_reply(dev, 0x03, 0x01, &[84, 0x04, 0x00])),
            // 0x0003 DeviceFwVersion (idx 2): getCount=3, Main "MPM" 32.01.B0015, all-zero entity, Hardware rev 2
            Ok(hidpp_reply(dev, 0x02, 0x00, &[3])),
            Ok(hidpp_reply(
                dev,
                0x02,
                0x01,
                &[0x00, b'M', b'P', b'M', 0x32, 0x01, 0x00, 0x15],
            )),
            Ok(hidpp_reply(dev, 0x02, 0x01, &[0x00; 8])),
            Ok(hidpp_reply(
                dev,
                0x02,
                0x01,
                &[0x02, 0x00, 0x00, 0x00, 2, 0x00, 0x00, 0x00],
            )),
            // 0x2201 AdjustableDPI (idx 4): fn 0x01 range 100..=32000 step 50 (0xE032), fn 0x02 1600/800
            Ok(hidpp_reply(
                dev,
                0x04,
                0x01,
                &[0x00, 0x00, 0x64, 0xE0, 0x32, 0x7D, 0x00],
            )),
            Ok(hidpp_reply(
                dev,
                0x04,
                0x02,
                &[0x00, 0x06, 0x40, 0x03, 0x20],
            )),
            // 0x8061 ExtendedAdjustableReportRate (idx 5): mask 0x000F, current idx 3 (1000 Hz)
            Ok(hidpp_reply(dev, 0x05, 0x00, &[0x00, 0x0F])),
            Ok(hidpp_reply(dev, 0x05, 0x01, &[3])),
            // 0x8100 OnboardProfiles (idx 6): fn 0x00 reply[6]=0x01 reply[7]=5, fn 0x02 Onboard(1), fn 0x04 slot 1
            Ok(hidpp_reply(dev, 0x06, 0x00, &[0x00, 0x00, 0x01, 5])),
            Ok(hidpp_reply(dev, 0x06, 0x02, &[1])),
            Ok(hidpp_reply(dev, 0x06, 0x04, &[0x00, 0x01])),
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
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])),
            // Fallback IRoot queries for known feature IDs:
            // [0x0003, 0x1004, 0x1000, 0x2201, 0x8061, 0x8060, 0x8100, 0x1B04, 0x8070, 0x8071]
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x0003
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x1004
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x02])), // 0x1000 -> idx 2
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x03])), // 0x2201 -> idx 3
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8061
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x04])), // 0x8060 -> idx 4
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8100
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x1B04
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8070
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8071
            // 0x1000 BatteryStatus (idx 2): 50%, AlmostFull (2)
            Ok(hidpp_reply(dev, 0x02, 0x00, &[50, 20, 2])),
            // 0x2201 AdjustableDPI (idx 3): presets [400, 800, 1600, 3200], current 800, default 0
            Ok(hidpp_reply(
                dev,
                0x03,
                0x01,
                &[0x00, 0x01, 0x90, 0x03, 0x20, 0x06, 0x40, 0x0C, 0x80],
            )),
            Ok(hidpp_reply(
                dev,
                0x03,
                0x02,
                &[0x00, 0x03, 0x20, 0x00, 0x00],
            )),
            // 0x8060 ReportRate (idx 4): mask 0x8B -> [125, 250, 500, 1000], period_ms=2 -> 500 Hz
            Ok(hidpp_reply(dev, 0x04, 0x00, &[0x8B])),
            Ok(hidpp_reply(dev, 0x04, 0x01, &[2])),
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
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x01])),
            Ok(hidpp_reply(dev, 0x01, 0x00, &[4])),
            Ok(hidpp_reply(dev, 0x01, 0x01, &[0x10, 0x00])), // idx 1 -> 0x1000
            Ok(hidpp_reply(dev, 0x01, 0x01, &[0x22, 0x01])), // idx 2 -> 0x2201
            Ok(hidpp_reply(dev, 0x01, 0x01, &[0x80, 0x60])), // idx 3 -> 0x8060
            Ok(hidpp_reply(dev, 0x01, 0x01, &[0x81, 0x00])), // idx 4 -> 0x8100
            // 0x1000 out-of-range percentage 200 -> percentage: None
            Ok(hidpp_reply(dev, 0x01, 0x00, &[200, 0, 0])),
            // 0x2201 fn 0x01 and fn 0x02 both time out -> single deduplicated ProbeTimeout
            Err(TransportError::Timeout),
            Err(TransportError::Timeout),
            // 0x8060 fn 0x00 and fn 0x01 return HID++ error 0xFF -> None without warnings
            Ok(hidpp2_error(dev, 0x03, 0x00, 0x02)),
            Ok(hidpp2_error(dev, 0x03, 0x01, 0x02)),
            // 0x8100 continues and succeeds after prior failures
            Ok(hidpp_reply(dev, 0x04, 0x00, &[0x00, 0x00, 0x01, 3])),
            Ok(hidpp_reply(dev, 0x04, 0x02, &[2])), // Host
            Ok(hidpp_reply(dev, 0x04, 0x04, &[0x00, 0x02])),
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
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x01])),
            Ok(hidpp_reply(dev, 0x01, 0x00, &[2])),
            Ok(hidpp_reply(dev, 0x01, 0x01, &[0x10, 0x00])),
            Ok(hidpp_reply(dev, 0x01, 0x01, &[0x22, 0x01])),
            Err(TransportError::PermissionDenied),
            // Trailing packet that must NOT be read because PermissionDenied halts immediately
            Ok(hidpp_reply(dev, 0x02, 0x01, &[0x00, 0x03, 0x20])),
        ]);
        let perm = inspect_hidpp_device(&mut perm_transport, dev);
        assert_eq!(perm.warnings, vec![ProbeWarning::PermissionDenied]);
        assert!(perm.telemetry.dpi.is_none());
        assert_eq!(perm_transport.responses.len(), 1);
    }

    #[test]
    fn parses_remaining_variants_deduplicates_lighting_and_caps_counts() {
        let dev = 0x02;
        let mut transport = MockTransport::new(vec![
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x01])),
            Ok(hidpp_reply(dev, 0x01, 0x00, &[6])),
            Ok(hidpp_reply(dev, 0x01, 0x01, &[0x10, 0x04])), // idx 1 -> 0x1004
            Ok(hidpp_reply(dev, 0x01, 0x01, &[0x00, 0x03])), // idx 2 -> 0x0003
            Ok(hidpp_reply(dev, 0x01, 0x01, &[0x80, 0x61])), // idx 3 -> 0x8061
            Ok(hidpp_reply(dev, 0x01, 0x01, &[0x81, 0x00])), // idx 4 -> 0x8100
            Ok(hidpp_reply(dev, 0x01, 0x01, &[0x80, 0x70])), // idx 5 -> 0x8070
            Ok(hidpp_reply(dev, 0x01, 0x01, &[0x80, 0x71])), // idx 6 -> 0x8071
            // 0x1004: fn 0x00 unsupported (0xFF), fn 0x01 returns 0% + Critical(0x01) + Unknown(9) -> percentage: None
            Ok(hidpp2_error(dev, 0x01, 0x00, 0x02)),
            Ok(hidpp_reply(dev, 0x01, 0x01, &[0, 0x01, 9])),
            // 0x0003: count = 20 (capped at 16), plus an Io error on one entity -> ProtocolError deduplicated
            Ok(hidpp_reply(dev, 0x02, 0x00, &[20])),
            Ok(hidpp_reply(
                dev,
                0x02,
                0x01,
                &[0x01, b'B', b'O', b'T', 0x01, 0x02, 0x00, 0x00],
            )), // Bootloader, no build -> "01.02"
            Ok(hidpp_reply(
                dev,
                0x02,
                0x01,
                &[0x03, b' ', b'\0', b'T', 0x00, 0x01, 0x00, 0x02],
            )), // Touchpad, prefix "T"
            Ok(hidpp_reply(
                dev,
                0x02,
                0x01,
                &[0x04, 0, 0, 0, 0x01, 0x00, 0x00, 0x00],
            )), // OpticalSensor
            Ok(hidpp_reply(
                dev,
                0x02,
                0x01,
                &[0x05, 0, 0, 0, 0x01, 0x00, 0x00, 0x00],
            )), // SoftDevice
            Ok(hidpp_reply(
                dev,
                0x02,
                0x01,
                &[0x06, 0, 0, 0, 0x01, 0x00, 0x00, 0x00],
            )), // RfCompanion
            Ok(hidpp_reply(
                dev,
                0x02,
                0x01,
                &[0x09, 0, 0, 0, 0x01, 0x00, 0x00, 0x00],
            )), // Other(9)
            Err(TransportError::Io("bus glitch".into())),
            Err(TransportError::Io("bus glitch".into())),
            Ok(hidpp_reply(dev, 0x02, 0x01, &[0x00; 8])),
            Ok(hidpp_reply(dev, 0x02, 0x01, &[0x00; 8])),
            Ok(hidpp_reply(dev, 0x02, 0x01, &[0x00; 8])),
            Ok(hidpp_reply(dev, 0x02, 0x01, &[0x00; 8])),
            Ok(hidpp_reply(dev, 0x02, 0x01, &[0x00; 8])),
            Ok(hidpp_reply(dev, 0x02, 0x01, &[0x00; 8])),
            Ok(hidpp_reply(dev, 0x02, 0x01, &[0x00; 8])),
            Ok(hidpp_reply(dev, 0x02, 0x01, &[0x00; 8])),
            Ok(hidpp_reply(dev, 0x02, 0x01, &[0x00; 8])),
            Ok(hidpp_reply(dev, 0x02, 0x01, &[0x00; 8])),
            // 0x8061: bits 4..=6 -> [2000, 4000, 8000], out-of-range rate idx 9 -> None
            Ok(hidpp_reply(dev, 0x03, 0x00, &[0x00, 0x70])),
            Ok(hidpp_reply(dev, 0x03, 0x01, &[9])),
            // 0x8100: slot_count=0 -> None, Unknown(99) mode, active_slot=0x0101 (>255 -> None)
            Ok(hidpp_reply(dev, 0x04, 0x00, &[0x00, 0x00, 0x00, 0])),
            Ok(hidpp_reply(dev, 0x04, 0x02, &[99])),
            Ok(hidpp_reply(dev, 0x04, 0x04, &[0x01, 0x01])),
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
        // Only 16 firmware queries were issued despite count=20 (plus 1+1+6 feature table + 2 batt + 1 count + 2 rate + 3 profile = 32)
        assert_eq!(transport.written.len(), 32);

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
}
