use std::collections::HashMap;
use std::time::SystemTime;

use crate::backend::HidTransport;
use crate::backup::{
    ButtonMappingState, DeviceSnapshot, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot,
    format_utc_iso_timestamp,
};
use crate::capabilities::{
    DeviceCapability, DeviceTelemetry, DpiTelemetry, InspectionDetails, LightingTelemetry,
    ProfileMode, ProfileSummary,
};
use crate::model::HidDevice;
use crate::session::{ButtonInfo, ConfigChange, SessionError};
use crate::vendor::VendorSessionSnapshot;
use crate::vendor::logitech::hidpp::{
    FEATURE_IROOT, HidppCallError, format_hidpp2_error, send_and_receive_checked,
};
use crate::vendor::logitech::inspect::{
    EXT_REPORT_RATES_HZ, FEATURE_ID_ADJUSTABLE_DPI, FEATURE_ID_EXT_REPORT_RATE,
    FEATURE_ID_FEATURE_SET, FEATURE_ID_ONBOARD_PROFILES, FEATURE_ID_REPORT_RATE,
    FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS, MAX_FEATURE_SET_COUNT, parse_dpi_list,
};
use crate::vendor::logitech::lighting::{
    FEATURE_ID_PER_KEY_LIGHTING_V2, FEATURE_ID_RGB_EFFECTS, LightingApplyRequest, apply_lighting,
    apply_sleep_on_idle, inspect_lighting, restore_lighting,
};
use crate::vendor::logitech::onboard::{
    apply_onboard_button_changes, has_onboard_button_mapping, read_onboard_buttons,
};

const MAX_BUTTON_COUNT: u8 = 64;
const WRITE_FEATURE_IDS: [u16; 7] = [
    FEATURE_ID_ADJUSTABLE_DPI,
    FEATURE_ID_EXT_REPORT_RATE,
    FEATURE_ID_REPORT_RATE,
    FEATURE_ID_ONBOARD_PROFILES,
    FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS,
    FEATURE_ID_RGB_EFFECTS,
    FEATURE_ID_PER_KEY_LIGHTING_V2,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReportRateKind {
    Extended,
    Legacy,
}

fn friendly_cid_name(cid: u16) -> Option<&'static str> {
    match cid {
        0x0050 => Some("left-click"),
        0x0051 => Some("right-click"),
        0x0052 => Some("middle-click"),
        0x0053 => Some("back"),
        0x0056 => Some("forward"),
        0x00C3 => Some("gesture"),
        0x00C4 => Some("smart-shift"),
        0x00FD => Some("dpi-switch"),
        0x00FE => Some("dpi-up"),
        0x00FF => Some("dpi-down"),
        0x0101 => Some("profile-switch"),
        _ => None,
    }
}

fn map_call_error(err: HidppCallError, action: &str) -> SessionError {
    match err {
        HidppCallError::Transport(transport_err) => SessionError::Transport(transport_err),
        HidppCallError::Hidpp2 { code } => SessionError::Protocol(format!(
            "HID++ 2.0 error 0x{code:02X} ({}) while {action}",
            format_hidpp2_error(code)
        )),
        HidppCallError::Hidpp1 { code } => {
            SessionError::Protocol(format!("HID++ 1.0 error 0x{code:02X} while {action}"))
        }
    }
}

fn resolve_feature_index(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feature_id: u16,
) -> Result<Option<u8>, SessionError> {
    let reply = send_and_receive_checked(
        transport,
        device_index,
        FEATURE_IROOT,
        0x00,
        &feature_id.to_be_bytes(),
    )
    .map_err(|err| map_call_error(err, &format!("resolving feature 0x{feature_id:04X}")))?;
    let idx = reply[4];
    Ok((idx != 0).then_some(idx))
}

fn discover_write_features(
    transport: &mut dyn HidTransport,
    device_index: u8,
) -> Result<HashMap<u16, u8>, SessionError> {
    let mut features = HashMap::new();
    if let Some(feat_set_idx) =
        resolve_feature_index(transport, device_index, FEATURE_ID_FEATURE_SET)?
    {
        let count_reply =
            send_and_receive_checked(transport, device_index, feat_set_idx, 0x00, &[])
                .map_err(|err| map_call_error(err, "reading feature set count"))?;
        let count = count_reply[4].min(MAX_FEATURE_SET_COUNT);
        for idx in 1..=count {
            let reply =
                send_and_receive_checked(transport, device_index, feat_set_idx, 0x01, &[idx])
                    .map_err(|err| {
                        map_call_error(err, &format!("reading feature ID at index {idx}"))
                    })?;
            let feature_id = u16::from_be_bytes([reply[4], reply[5]]);
            if feature_id != 0 {
                features.insert(feature_id, idx);
            }
        }
        return Ok(features);
    }

    for &feature_id in &WRITE_FEATURE_IDS {
        if let Some(idx) = resolve_feature_index(transport, device_index, feature_id)? {
            features.insert(feature_id, idx);
        }
    }

    Ok(features)
}

fn query_buttons_with_index(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feat_idx: u8,
) -> Result<Vec<ButtonInfo>, SessionError> {
    let count_reply = send_and_receive_checked(transport, device_index, feat_idx, 0x00, &[])
        .map_err(|err| map_call_error(err, "reading button count"))?;
    let count = count_reply[4].min(MAX_BUTTON_COUNT);

    let mut buttons = Vec::with_capacity(usize::from(count));
    for idx in 0..count {
        let info_reply = send_and_receive_checked(transport, device_index, feat_idx, 0x01, &[idx])
            .map_err(|err| map_call_error(err, &format!("reading button info at index {idx}")))?;

        let cid = u16::from_be_bytes([info_reply[4], info_reply[5]]);
        let raw_task = u16::from_be_bytes([info_reply[6], info_reply[7]]);
        let task_id = (raw_task != 0).then_some(raw_task);
        let remappable = (info_reply[8] & 0x10) != 0;
        let group = info_reply[10];
        let group_mask = info_reply[11];

        let (reporting_flags, remapped_to) = if remappable {
            match send_and_receive_checked(
                transport,
                device_index,
                feat_idx,
                0x02,
                &cid.to_be_bytes(),
            ) {
                Ok(rep) => {
                    let flags = rep[6];
                    let raw_remap = u16::from_be_bytes([rep[7], rep[8]]);
                    let remapped_to = (raw_remap != 0 && raw_remap != cid).then_some(raw_remap);
                    (flags, remapped_to)
                }
                Err(HidppCallError::Hidpp2 { code: 0x02 | 0x09 }) => (0, None),
                Err(err) => {
                    return Err(map_call_error(
                        err,
                        &format!("reading button reporting for CID 0x{cid:04X}"),
                    ));
                }
            }
        } else {
            (0, None)
        };

        buttons.push(ButtonInfo {
            cid,
            name: friendly_cid_name(cid).map(str::to_string),
            task_id,
            remappable,
            group,
            group_mask,
            reporting_flags,
            remapped_to,
        });
    }

    Ok(buttons)
}

fn parse_legacy_report_rates(mask: u8) -> Vec<u16> {
    let mut rates: Vec<u16> = (0u16..8)
        .filter(|&bit| (mask & (1 << bit)) != 0)
        .map(|bit| 1000 / (bit + 1))
        .collect();
    rates.sort_unstable();
    rates.dedup();
    rates
}

fn resolve_report_rate_feature(
    transport: &mut dyn HidTransport,
    device_index: u8,
) -> Result<Option<(ReportRateKind, u8)>, SessionError> {
    if let Some(idx) = resolve_feature_index(transport, device_index, FEATURE_ID_EXT_REPORT_RATE)? {
        return Ok(Some((ReportRateKind::Extended, idx)));
    }
    if let Some(idx) = resolve_feature_index(transport, device_index, FEATURE_ID_REPORT_RATE)? {
        return Ok(Some((ReportRateKind::Legacy, idx)));
    }
    Ok(None)
}

fn encode_profile_mode(mode: ProfileMode) -> Result<u8, SessionError> {
    match mode {
        ProfileMode::Onboard => Ok(1),
        ProfileMode::Host => Ok(2),
        ProfileMode::Unknown(raw) => Err(SessionError::ValidationFailed {
            reason: format!("unsupported profile mode: Unknown({raw})"),
        }),
    }
}

fn validate_profile_slot(slot: u8) -> Result<u8, SessionError> {
    if slot == 0 {
        return Err(SessionError::ValidationFailed {
            reason: "profile slot must be at least 1".to_string(),
        });
    }
    Ok(slot)
}

fn validate_dpi(dpi: u16) -> Result<u16, SessionError> {
    if dpi == 0 {
        return Err(SessionError::ValidationFailed {
            reason: "DPI value must be greater than 0".to_string(),
        });
    }
    Ok(dpi)
}

fn encode_report_rate(kind: ReportRateKind, hz: u16) -> Result<u8, SessionError> {
    match kind {
        ReportRateKind::Extended => EXT_REPORT_RATES_HZ
            .iter()
            .position(|&rate| rate == hz)
            .map(|idx| idx as u8)
            .ok_or_else(|| SessionError::ValidationFailed {
                reason: format!("polling rate {hz} Hz is not supported by extended report rate"),
            }),
        ReportRateKind::Legacy => {
            if hz == 0 || !1000u16.is_multiple_of(hz) {
                return Err(SessionError::ValidationFailed {
                    reason: format!("polling rate {hz} Hz is not supported by legacy report rate"),
                });
            }
            let period_ms = 1000 / hz;
            if !(1..=8).contains(&period_ms) {
                return Err(SessionError::ValidationFailed {
                    reason: format!("polling rate {hz} Hz is out of range for legacy report rate"),
                });
            }
            Ok(period_ms as u8)
        }
    }
}

fn write_profile_mode_byte(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feat_idx: u8,
    mode_byte: u8,
) -> Result<(), SessionError> {
    send_and_receive_checked(transport, device_index, feat_idx, 0x01, &[mode_byte])
        .map_err(|err| map_call_error(err, "setting onboard profile mode"))?;
    Ok(())
}

fn write_profile_slot(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feat_idx: u8,
    slot: u8,
) -> Result<(), SessionError> {
    let slot = validate_profile_slot(slot)?;
    send_and_receive_checked(transport, device_index, feat_idx, 0x03, &[0x00, slot])
        .map_err(|err| map_call_error(err, &format!("switching active profile slot to {slot}")))?;
    Ok(())
}

fn write_dpi(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feat_idx: u8,
    dpi: u16,
) -> Result<(), SessionError> {
    let dpi = validate_dpi(dpi)?;
    let [hi, lo] = dpi.to_be_bytes();
    send_and_receive_checked(transport, device_index, feat_idx, 0x03, &[0x00, hi, lo])
        .map_err(|err| map_call_error(err, &format!("setting DPI to {dpi}")))?;
    Ok(())
}

fn write_report_rate_param(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feat_idx: u8,
    param: u8,
    hz: u16,
) -> Result<(), SessionError> {
    send_and_receive_checked(transport, device_index, feat_idx, 0x02, &[param])
        .map_err(|err| map_call_error(err, &format!("setting polling rate to {hz} Hz")))?;
    Ok(())
}

fn write_cid_reporting(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feat_idx: u8,
    source_cid: u16,
    flags: u8,
    remap_cid: u16,
) -> Result<(), SessionError> {
    let [src_hi, src_lo] = source_cid.to_be_bytes();
    let [dst_hi, dst_lo] = remap_cid.to_be_bytes();
    send_and_receive_checked(
        transport,
        device_index,
        feat_idx,
        0x03,
        &[src_hi, src_lo, flags, dst_hi, dst_lo],
    )
    .map_err(|err| {
        map_call_error(
            err,
            &format!("setting reporting for CID 0x{source_cid:04X}"),
        )
    })?;
    Ok(())
}

/// Lists all buttons reported by HID++ 2.0 feature `0x1B04` (`SpecialKeysMSEButtons`),
/// falling back to the `0x8100` onboard profile button table when `0x1B04` is absent.
pub(crate) fn list_hidpp_buttons(
    transport: &mut dyn HidTransport,
    device_index: u8,
) -> Result<Vec<ButtonInfo>, SessionError> {
    if let Some(feat_idx) =
        resolve_feature_index(transport, device_index, FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS)?
    {
        return query_buttons_with_index(transport, device_index, feat_idx);
    }
    Ok(read_onboard_buttons(transport, device_index)?.unwrap_or_default())
}

/// Captures capabilities, telemetry, button descriptors, and a structured backup snapshot
/// using checked HID++ 2.0 calls that fail immediately on transport or protocol errors.
pub(crate) fn capture_hidpp_snapshot(
    transport: &mut dyn HidTransport,
    device: &HidDevice,
    device_index: u8,
) -> Result<VendorSessionSnapshot, SessionError> {
    let features = discover_write_features(transport, device_index)?;
    let mut capabilities = Vec::new();
    let mut telemetry = DeviceTelemetry::default();
    let mut structured = StructuredSnapshot::default();
    let mut buttons = Vec::new();

    if let Some(&idx) = features.get(&FEATURE_ID_ADJUSTABLE_DPI) {
        let list_reply = send_and_receive_checked(transport, device_index, idx, 0x01, &[0x00])
            .map_err(|err| map_call_error(err, "reading supported DPI list"))?;
        let current_reply = send_and_receive_checked(transport, device_index, idx, 0x02, &[0x00])
            .map_err(|err| map_call_error(err, "reading current DPI"))?;
        let (min, max, step, presets) = parse_dpi_list(&list_reply);
        capabilities.push(DeviceCapability::Dpi {
            min,
            max,
            step,
            presets,
        });
        let current = u16::from_be_bytes([current_reply[5], current_reply[6]]);
        let raw_default = u16::from_be_bytes([current_reply[7], current_reply[8]]);
        if current > 0 {
            telemetry.dpi = Some(DpiTelemetry {
                current,
                default: (raw_default != 0).then_some(raw_default),
                stages: None,
            });
            structured.dpi = Some(current);
        }
    }

    if let Some(&idx) = features.get(&FEATURE_ID_EXT_REPORT_RATE) {
        let caps_reply = send_and_receive_checked(transport, device_index, idx, 0x00, &[0x00])
            .map_err(|err| map_call_error(err, "reading extended polling rate capabilities"))?;
        let rate_reply = send_and_receive_checked(transport, device_index, idx, 0x01, &[])
            .map_err(|err| map_call_error(err, "reading extended polling rate"))?;
        let mask = u16::from_be_bytes([caps_reply[4], caps_reply[5]]);
        let supported_hz = EXT_REPORT_RATES_HZ
            .iter()
            .enumerate()
            .filter_map(|(bit, &hz)| ((mask & (1 << bit)) != 0).then_some(hz))
            .collect();
        capabilities.push(DeviceCapability::PollingRate { supported_hz });
        let hz = EXT_REPORT_RATES_HZ.get(usize::from(rate_reply[4])).copied();
        telemetry.polling_rate_hz = hz;
        structured.polling_rate_hz = hz;
    } else if let Some(&idx) = features.get(&FEATURE_ID_REPORT_RATE) {
        let list_reply = send_and_receive_checked(transport, device_index, idx, 0x00, &[])
            .map_err(|err| map_call_error(err, "reading legacy polling rate list"))?;
        let rate_reply = send_and_receive_checked(transport, device_index, idx, 0x01, &[])
            .map_err(|err| map_call_error(err, "reading legacy polling rate"))?;
        capabilities.push(DeviceCapability::PollingRate {
            supported_hz: parse_legacy_report_rates(list_reply[4]),
        });
        let hz = 1000u16.checked_div(u16::from(rate_reply[4]));
        telemetry.polling_rate_hz = hz;
        structured.polling_rate_hz = hz;
    }

    if let Some(&idx) = features.get(&FEATURE_ID_ONBOARD_PROFILES) {
        let desc_reply = send_and_receive_checked(transport, device_index, idx, 0x00, &[])
            .map_err(|err| map_call_error(err, "reading onboard profiles descriptor"))?;
        let mode_reply = send_and_receive_checked(transport, device_index, idx, 0x02, &[])
            .map_err(|err| map_call_error(err, "reading onboard profile mode"))?;
        let profile_reply = send_and_receive_checked(transport, device_index, idx, 0x04, &[])
            .map_err(|err| map_call_error(err, "reading active onboard profile slot"))?;

        let slot_count = (desc_reply[7] > 0).then_some(desc_reply[7]);
        capabilities.push(DeviceCapability::OnboardProfiles { slot_count });
        let mode = match mode_reply[4] {
            1 => ProfileMode::Onboard,
            2 => ProfileMode::Host,
            other => ProfileMode::Unknown(other),
        };
        let raw_slot = u16::from_be_bytes([profile_reply[4], profile_reply[5]]);
        let active_slot = (1..=255).contains(&raw_slot).then_some(raw_slot as u8);
        telemetry.profile = Some(ProfileSummary {
            active_slot,
            name: None,
            mode: Some(mode),
        });
        structured.active_profile_slot = active_slot;
        structured.profile_mode = Some(mode);
    }

    if let Some(&idx) = features.get(&FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS) {
        buttons = query_buttons_with_index(transport, device_index, idx)?;
        capabilities.push(DeviceCapability::ButtonMapping);
        structured.buttons = buttons
            .iter()
            .filter(|b| b.remappable)
            .map(|b| ButtonMappingState {
                cid: b.cid,
                reporting_flags: b.reporting_flags,
                remapped_to: b.remapped_to,
            })
            .collect();
    } else if features.contains_key(&FEATURE_ID_ONBOARD_PROFILES)
        && let Some(onboard_buttons) = read_onboard_buttons(transport, device_index)?
        && !onboard_buttons.is_empty()
    {
        buttons = onboard_buttons;
        capabilities.push(DeviceCapability::ButtonMapping);
        structured.buttons = buttons
            .iter()
            .filter(|b| b.remappable)
            .map(|b| ButtonMappingState {
                cid: b.cid,
                reporting_flags: b.reporting_flags,
                remapped_to: b.remapped_to,
            })
            .collect();
    }

    if (features.contains_key(&FEATURE_ID_RGB_EFFECTS)
        || features.contains_key(&FEATURE_ID_PER_KEY_LIGHTING_V2))
        && let Some(lighting) = inspect_lighting(transport, device_index, &features)?
    {
        capabilities.push(DeviceCapability::Lighting);
        telemetry.lighting = Some(lighting.clone());
        structured.lighting = Some(lighting);
    }

    let captured_at = format_utc_iso_timestamp(SystemTime::now());
    Ok(VendorSessionSnapshot {
        details: InspectionDetails {
            capabilities,
            telemetry,
            warnings: Vec::new(),
        },
        snapshot: DeviceSnapshot {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            device_id: device.id.clone(),
            vendor_id: device.vendor_id,
            product_id: device.product_id,
            manufacturer: device.manufacturer.clone(),
            model: device.model.clone(),
            captured_at,
            structured,
            vendor_blob: None,
        },
        buttons,
    })
}

/// Applies configuration changes in deterministic order:
/// `profile_mode -> active_profile_slot -> dpi -> polling_rate_hz -> buttons`.
///
/// Validates all inputs and resolves all required feature indices before emitting any write frame.
pub(crate) fn apply_hidpp_changes(
    transport: &mut dyn HidTransport,
    device_index: u8,
    changes: &[ConfigChange],
) -> Result<Vec<String>, SessionError> {
    let mut mode_bytes = Vec::new();
    let mut slot_changes = Vec::new();
    let mut dpi_changes = Vec::new();
    let mut rate_changes = Vec::new();
    let mut button_changes = Vec::new();
    let mut lighting_changes = Vec::new();
    let mut sleep_on_idle_changes = Vec::new();

    for change in changes {
        match change {
            ConfigChange::SetProfileMode { mode } => mode_bytes.push(encode_profile_mode(*mode)?),
            ConfigChange::SwitchProfileSlot { slot } => {
                slot_changes.push(validate_profile_slot(*slot)?);
            }
            ConfigChange::SetDpi { dpi } => dpi_changes.push(validate_dpi(*dpi)?),
            ConfigChange::SetPollingRate { hz } => {
                if *hz == 0 {
                    return Err(SessionError::ValidationFailed {
                        reason: "polling rate must be greater than 0 Hz".to_string(),
                    });
                }
                rate_changes.push(*hz);
            }
            ConfigChange::RemapButton { .. } | ConfigChange::ResetButton { .. } => {
                button_changes.push(change);
            }
            ConfigChange::SetLighting {
                zone_index,
                enabled,
                effect,
                primary_color,
                secondary_color,
                brightness,
                speed,
            } => {
                lighting_changes.push(LightingApplyRequest {
                    zone_index: *zone_index,
                    enabled: *enabled,
                    effect: *effect,
                    primary_color: *primary_color,
                    secondary_color: *secondary_color,
                    brightness: *brightness,
                    speed: *speed,
                });
            }
            ConfigChange::SetLightingSleepOnIdle { enabled } => {
                sleep_on_idle_changes.push(*enabled);
            }
        }
    }

    let onboard_idx = if !mode_bytes.is_empty() || !slot_changes.is_empty() {
        Some(
            resolve_feature_index(transport, device_index, FEATURE_ID_ONBOARD_PROFILES)?
                .ok_or_else(|| {
                    SessionError::Protocol(format!(
                        "device does not expose HID++ feature 0x{FEATURE_ID_ONBOARD_PROFILES:04X}"
                    ))
                })?,
        )
    } else {
        None
    };

    let dpi_idx = if !dpi_changes.is_empty() {
        Some(
            resolve_feature_index(transport, device_index, FEATURE_ID_ADJUSTABLE_DPI)?.ok_or_else(
                || {
                    SessionError::Protocol(format!(
                        "device does not expose HID++ feature 0x{FEATURE_ID_ADJUSTABLE_DPI:04X}"
                    ))
                },
            )?,
        )
    } else {
        None
    };

    let rate_plan = if !rate_changes.is_empty() {
        let (kind, idx) = resolve_report_rate_feature(transport, device_index)?.ok_or_else(|| {
            SessionError::Protocol(format!(
                "device does not expose HID++ feature 0x{FEATURE_ID_EXT_REPORT_RATE:04X} or 0x{FEATURE_ID_REPORT_RATE:04X}"
            ))
        })?;
        let encoded: Vec<(u16, u8)> = rate_changes
            .into_iter()
            .map(|hz| Ok((hz, encode_report_rate(kind, hz)?)))
            .collect::<Result<_, SessionError>>()?;
        Some((idx, encoded))
    } else {
        None
    };

    let mut use_onboard_buttons = false;
    let button_idx = if !button_changes.is_empty() {
        if let Some(idx) =
            resolve_feature_index(transport, device_index, FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS)?
        {
            Some(idx)
        } else if has_onboard_button_mapping(transport, device_index)? {
            use_onboard_buttons = true;
            None
        } else {
            return Err(SessionError::Protocol(format!(
                "device does not expose HID++ feature 0x{FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS:04X}"
            )));
        }
    } else {
        None
    };

    let lighting_features = if !lighting_changes.is_empty() || !sleep_on_idle_changes.is_empty() {
        let mut features = HashMap::new();
        if let Some(idx) = resolve_feature_index(transport, device_index, FEATURE_ID_RGB_EFFECTS)? {
            features.insert(FEATURE_ID_RGB_EFFECTS, idx);
        }
        if let Some(idx) =
            resolve_feature_index(transport, device_index, FEATURE_ID_PER_KEY_LIGHTING_V2)?
        {
            features.insert(FEATURE_ID_PER_KEY_LIGHTING_V2, idx);
        }
        if !lighting_changes.is_empty()
            && !features.contains_key(&FEATURE_ID_RGB_EFFECTS)
            && !features.contains_key(&FEATURE_ID_PER_KEY_LIGHTING_V2)
        {
            return Err(SessionError::Protocol(format!(
                "device does not expose HID++ feature 0x{FEATURE_ID_RGB_EFFECTS:04X} or 0x{FEATURE_ID_PER_KEY_LIGHTING_V2:04X}"
            )));
        }
        if !sleep_on_idle_changes.is_empty() && !features.contains_key(&FEATURE_ID_RGB_EFFECTS) {
            return Err(SessionError::Protocol(format!(
                "device does not expose HID++ feature 0x{FEATURE_ID_RGB_EFFECTS:04X} for sleep-on-idle control"
            )));
        }
        Some(features)
    } else {
        None
    };

    if let Some(idx) = onboard_idx {
        for mode_byte in mode_bytes {
            write_profile_mode_byte(transport, device_index, idx, mode_byte)?;
        }
        for slot in slot_changes {
            write_profile_slot(transport, device_index, idx, slot)?;
        }
    }

    if let Some(idx) = dpi_idx {
        for dpi in dpi_changes {
            write_dpi(transport, device_index, idx, dpi)?;
        }
    }

    if let Some((idx, encoded_rates)) = rate_plan {
        for (hz, param) in encoded_rates {
            write_report_rate_param(transport, device_index, idx, param, hz)?;
        }
    }

    if let Some(idx) = button_idx {
        for change in button_changes {
            match change {
                ConfigChange::RemapButton {
                    source_cid,
                    target_cid,
                } => write_cid_reporting(
                    transport,
                    device_index,
                    idx,
                    *source_cid,
                    0x00,
                    *target_cid,
                )?,
                ConfigChange::ResetButton { source_cid } => {
                    write_cid_reporting(
                        transport,
                        device_index,
                        idx,
                        *source_cid,
                        0x00,
                        *source_cid,
                    )?;
                }
                _ => unreachable!("button_changes only contains button mutations"),
            }
        }
    } else if use_onboard_buttons {
        let owned: Vec<ConfigChange> = button_changes.into_iter().cloned().collect();
        apply_onboard_button_changes(transport, device_index, &owned)?;
    }

    if let Some(features) = lighting_features {
        if !lighting_changes.is_empty() {
            let needs_inspect = lighting_changes.iter().any(|req| req.zone_index.is_none());
            let current = if needs_inspect {
                inspect_lighting(transport, device_index, &features)?
            } else {
                None
            }
            .unwrap_or(LightingTelemetry {
                enabled: true,
                zones: Vec::new(),
                states: Vec::new(),
                sleep_on_idle_supported: false,
                sleep_on_idle_enabled: None,
                onboard_supported: false,
            });
            for req in &lighting_changes {
                apply_lighting(transport, device_index, &features, &current, req)?;
            }
        }
        for enabled in sleep_on_idle_changes {
            apply_sleep_on_idle(transport, device_index, &features, enabled)?;
        }
    }

    Ok(Vec::new())
}

/// Restores a structured device snapshot in deterministic order:
/// `profile_mode -> active_profile_slot -> dpi -> polling_rate_hz -> buttons`.
///
/// Validates inputs and resolves all needed feature indices before emitting any mutating write
/// frame. Missing optional features and unknown profile modes produce informational notes while
/// validation, resolution, and write errors propagate immediately.
pub(crate) fn restore_hidpp_snapshot(
    transport: &mut dyn HidTransport,
    device_index: u8,
    snapshot: &DeviceSnapshot,
) -> Result<Vec<String>, SessionError> {
    let structured = &snapshot.structured;
    let mut notes = Vec::new();

    let mode_byte = match structured.profile_mode {
        Some(ProfileMode::Unknown(raw)) => {
            notes.push(format!(
                "Skipped restoring unsupported profile mode {:?}.",
                ProfileMode::Unknown(raw)
            ));
            None
        }
        Some(mode) => Some(encode_profile_mode(mode)?),
        None => None,
    };
    let slot = structured
        .active_profile_slot
        .map(validate_profile_slot)
        .transpose()?;
    let dpi = structured.dpi.map(validate_dpi).transpose()?;
    if structured.polling_rate_hz == Some(0) {
        return Err(SessionError::ValidationFailed {
            reason: "polling rate must be greater than 0 Hz".to_string(),
        });
    }

    let mut onboard_idx: Option<Option<u8>> = None;
    let mut get_onboard_idx =
        |transport: &mut dyn HidTransport| -> Result<Option<u8>, SessionError> {
            if let Some(cached) = onboard_idx {
                return Ok(cached);
            }
            let resolved =
                resolve_feature_index(transport, device_index, FEATURE_ID_ONBOARD_PROFILES)?;
            onboard_idx = Some(resolved);
            Ok(resolved)
        };

    let mode_plan = match mode_byte {
        Some(byte) => match get_onboard_idx(transport)? {
            Some(idx) => Some((idx, byte)),
            None => {
                notes.push(format!(
                    "Skipped restoring profile mode: device does not expose HID++ feature 0x{FEATURE_ID_ONBOARD_PROFILES:04X}."
                ));
                None
            }
        },
        None => None,
    };

    let slot_plan = match slot {
        Some(slot) => match get_onboard_idx(transport)? {
            Some(idx) => Some((idx, slot)),
            None => {
                notes.push(format!(
                    "Skipped restoring active profile slot {slot}: device does not expose HID++ feature 0x{FEATURE_ID_ONBOARD_PROFILES:04X}."
                ));
                None
            }
        },
        None => None,
    };

    let dpi_plan = match dpi {
        Some(dpi) => {
            match resolve_feature_index(transport, device_index, FEATURE_ID_ADJUSTABLE_DPI)? {
                Some(idx) => Some((idx, dpi)),
                None => {
                    notes.push(format!(
                    "Skipped restoring DPI {dpi}: device does not expose HID++ feature 0x{FEATURE_ID_ADJUSTABLE_DPI:04X}."
                ));
                    None
                }
            }
        }
        None => None,
    };

    let rate_plan = match structured.polling_rate_hz {
        Some(hz) => match resolve_report_rate_feature(transport, device_index)? {
            Some((kind, idx)) => Some((idx, hz, encode_report_rate(kind, hz)?)),
            None => {
                notes.push(format!(
                    "Skipped restoring polling rate {hz} Hz: device does not expose HID++ feature 0x{FEATURE_ID_EXT_REPORT_RATE:04X} or 0x{FEATURE_ID_REPORT_RATE:04X}."
                ));
                None
            }
        },
        None => None,
    };

    let mut restore_onboard_buttons = false;
    let button_idx = if !structured.buttons.is_empty() {
        match resolve_feature_index(transport, device_index, FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS)? {
            Some(idx) => Some(idx),
            None if has_onboard_button_mapping(transport, device_index)? => {
                restore_onboard_buttons = true;
                None
            }
            None => {
                notes.push(format!(
                    "Skipped restoring {} button mapping(s): device does not expose HID++ feature 0x{FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS:04X}.",
                    structured.buttons.len()
                ));
                None
            }
        }
    } else {
        None
    };

    let lighting_plan = if let Some(lighting) = structured.lighting.as_ref() {
        let mut features = HashMap::new();
        if let Some(idx) = resolve_feature_index(transport, device_index, FEATURE_ID_RGB_EFFECTS)? {
            features.insert(FEATURE_ID_RGB_EFFECTS, idx);
        }
        if let Some(idx) =
            resolve_feature_index(transport, device_index, FEATURE_ID_PER_KEY_LIGHTING_V2)?
        {
            features.insert(FEATURE_ID_PER_KEY_LIGHTING_V2, idx);
        }
        if features.is_empty() {
            notes.push(format!(
                "Skipped restoring lighting: device does not expose HID++ feature 0x{FEATURE_ID_RGB_EFFECTS:04X} or 0x{FEATURE_ID_PER_KEY_LIGHTING_V2:04X}."
            ));
            None
        } else {
            Some((features, lighting))
        }
    } else {
        None
    };

    if let Some((idx, mode_byte)) = mode_plan {
        write_profile_mode_byte(transport, device_index, idx, mode_byte)?;
    }

    if let Some((idx, slot)) = slot_plan {
        write_profile_slot(transport, device_index, idx, slot)?;
    }

    if let Some((idx, dpi)) = dpi_plan {
        write_dpi(transport, device_index, idx, dpi)?;
    }

    if let Some((idx, hz, param)) = rate_plan {
        write_report_rate_param(transport, device_index, idx, param, hz)?;
    }

    if let Some(idx) = button_idx {
        for state in &structured.buttons {
            let flags = (state.reporting_flags & 0x15) | 0x2A;
            let remap_cid = state
                .remapped_to
                .filter(|&cid| cid != 0)
                .unwrap_or(state.cid);
            write_cid_reporting(transport, device_index, idx, state.cid, flags, remap_cid)?;
        }
    } else if restore_onboard_buttons {
        let changes: Vec<ConfigChange> = structured
            .buttons
            .iter()
            .map(|state| match state.remapped_to.filter(|&cid| cid != 0) {
                Some(target_cid) => ConfigChange::RemapButton {
                    source_cid: state.cid,
                    target_cid,
                },
                None => ConfigChange::ResetButton {
                    source_cid: state.cid,
                },
            })
            .collect();
        apply_onboard_button_changes(transport, device_index, &changes)?;
    }

    if let Some((features, lighting)) = lighting_plan {
        restore_lighting(transport, device_index, &features, lighting)?;
    }

    Ok(notes)
}

#[cfg(test)]
mod tests;
