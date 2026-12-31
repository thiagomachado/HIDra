use std::collections::HashMap;

use crate::backend::{HidTransport, TransportError};
use crate::capabilities::{
    BatteryChargeState, BatteryLevel, BatteryStatus, DeviceCapability, DpiTelemetry,
    FirmwareComponent, FirmwareEntityType, FirmwareInfo, InspectionDetails, ProfileMode,
    ProfileSummary,
};
use crate::model::ProbeWarning;
use crate::session::SessionError;
use crate::vendor::logitech::hidpp::{FEATURE_IROOT, LONG_REPORT_LEN, send_and_receive_strict};
use crate::vendor::logitech::lighting::{
    FEATURE_ID_PER_KEY_LIGHTING_V2, FEATURE_ID_RGB_EFFECTS, inspect_lighting,
};
use crate::vendor::logitech::onboard::read_onboard_dpi_stages;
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
pub(crate) const FEATURE_ID_ONBOARD_PROFILES: u16 = 0x8100;

pub(crate) const MAX_FEATURE_SET_COUNT: u8 = 128;
const MAX_CONTROL_COUNT: u8 = 64;
const MAX_FW_ENTITIES: usize = 16;
const CID_DPI_SWITCH: u16 = 0x00FD;
const CID_DPI_UP: u16 = 0x00FE;
const CID_DPI_DOWN: u16 = 0x00FF;
pub(crate) const EXT_REPORT_RATES_HZ: [u16; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];
const FALLBACK_FEATURE_IDS: [u16; 11] = [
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
    FEATURE_ID_PER_KEY_LIGHTING_V2,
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
                stages: None,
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
    let supports_onboard_buttons = desc_reply
        .as_ref()
        .map(|reply| crate::vendor::logitech::onboard::descriptor_supports_button_mapping(reply))
        .unwrap_or(false);
    session
        .details
        .capabilities
        .push(DeviceCapability::OnboardProfiles { slot_count });
    if supports_onboard_buttons && !features.contains_key(&FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS) {
        session
            .details
            .capabilities
            .push(DeviceCapability::ButtonMapping);
    }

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

fn inspect_dpi_controls(
    session: &mut QuerySession<'_>,
    features: &HashMap<u16, u8>,
) -> (bool, bool) {
    let Some(&idx) = features.get(&FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS) else {
        return (false, false);
    };
    let Some(count_reply) = session.query(idx, 0x00, &[]) else {
        return (false, false);
    };

    let count = count_reply[4].min(MAX_CONTROL_COUNT);
    let mut has_cycle_control = false;
    let mut has_shift_control = false;

    for ctrl_idx in 0..count {
        let Some(reply) = session.query(idx, 0x01, &[ctrl_idx]) else {
            if session.halted {
                return (has_cycle_control, has_shift_control);
            }
            continue;
        };
        let cid = u16::from_be_bytes([reply[4], reply[5]]);
        if cid == CID_DPI_UP || cid == CID_DPI_DOWN {
            has_cycle_control = true;
        } else if cid == CID_DPI_SWITCH {
            has_shift_control = true;
        }
    }

    (has_cycle_control, has_shift_control)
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

    if session.details.telemetry.dpi.is_some()
        && features.contains_key(&FEATURE_ID_ONBOARD_PROFILES)
    {
        match read_onboard_dpi_stages(session.transport, session.device_index) {
            Ok(Some(mut stages)) => {
                let (has_cycle_control, has_shift_control) =
                    inspect_dpi_controls(&mut session, &features);
                if session.halted {
                    return session.details;
                }
                stages.has_cycle_control = has_cycle_control;
                stages.has_shift_control = has_shift_control;
                if let Some(dpi) = session.details.telemetry.dpi.as_mut() {
                    dpi.stages = Some(stages);
                }
            }
            Ok(None) => {}
            Err(SessionError::Transport(TransportError::PermissionDenied)) => {
                push_warning(
                    &mut session.details.warnings,
                    ProbeWarning::PermissionDenied,
                );
                session.halted = true;
                return session.details;
            }
            Err(err) => {
                push_warning(
                    &mut session.details.warnings,
                    ProbeWarning::ProtocolError(err.to_string()),
                );
            }
        }
    }

    if features.contains_key(&FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS) {
        session
            .details
            .capabilities
            .push(DeviceCapability::ButtonMapping);
    }

    if features.contains_key(&FEATURE_ID_RGB_EFFECTS)
        || features.contains_key(&FEATURE_ID_PER_KEY_LIGHTING_V2)
    {
        match inspect_lighting(session.transport, session.device_index, &features) {
            Ok(lighting) => {
                session.details.telemetry.lighting = lighting;
            }
            Err(SessionError::Transport(TransportError::PermissionDenied)) => {
                push_warning(
                    &mut session.details.warnings,
                    ProbeWarning::PermissionDenied,
                );
                session.halted = true;
                return session.details;
            }
            Err(err) => {
                push_warning(
                    &mut session.details.warnings,
                    ProbeWarning::ProtocolError(err.to_string()),
                );
            }
        }
    }

    if features.contains_key(&FEATURE_ID_COLOR_LED_EFFECTS)
        || features.contains_key(&FEATURE_ID_RGB_EFFECTS)
        || features.contains_key(&FEATURE_ID_PER_KEY_LIGHTING_V2)
    {
        session
            .details
            .capabilities
            .push(DeviceCapability::Lighting);
    }

    session.details
}
