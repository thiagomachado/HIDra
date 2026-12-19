use std::collections::HashMap;
use std::time::SystemTime;

use crate::backend::HidTransport;
use crate::capabilities::{
    DeviceCapability, DeviceTelemetry, DpiTelemetry, InspectionDetails, ProfileMode, ProfileSummary,
};
use crate::model::HidDevice;
use crate::session::{
    ButtonInfo, ButtonMappingState, ConfigChange, DeviceSnapshot, SNAPSHOT_SCHEMA_VERSION,
    SessionError, StructuredSnapshot, format_utc_timestamp_pair,
};
use crate::vendor::VendorSessionSnapshot;
use crate::vendor::logitech::hidpp::{
    FEATURE_IROOT, HidppCallError, format_hidpp2_error, send_and_receive_checked,
};
use crate::vendor::logitech::inspect::{
    EXT_REPORT_RATES_HZ, FEATURE_ID_ADJUSTABLE_DPI, FEATURE_ID_EXT_REPORT_RATE,
    FEATURE_ID_FEATURE_SET, FEATURE_ID_ONBOARD_PROFILES, FEATURE_ID_REPORT_RATE,
    FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS, MAX_FEATURE_SET_COUNT, parse_dpi_list,
};

const MAX_BUTTON_COUNT: u8 = 64;
const WRITE_FEATURE_IDS: [u16; 5] = [
    FEATURE_ID_ADJUSTABLE_DPI,
    FEATURE_ID_EXT_REPORT_RATE,
    FEATURE_ID_REPORT_RATE,
    FEATURE_ID_ONBOARD_PROFILES,
    FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS,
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

/// Lists all buttons reported by HID++ 2.0 feature `0x1B04` (`SpecialKeysMSEButtons`).
pub(crate) fn list_hidpp_buttons(
    transport: &mut dyn HidTransport,
    device_index: u8,
) -> Result<Vec<ButtonInfo>, SessionError> {
    let Some(feat_idx) =
        resolve_feature_index(transport, device_index, FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS)?
    else {
        return Ok(Vec::new());
    };
    query_buttons_with_index(transport, device_index, feat_idx)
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
    }

    let (_, captured_at) = format_utc_timestamp_pair(SystemTime::now());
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

    let button_idx = if !button_changes.is_empty() {
        Some(
            resolve_feature_index(transport, device_index, FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS)?
                .ok_or_else(|| {
                    SessionError::Protocol(format!(
                        "device does not expose HID++ feature 0x{FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS:04X}"
                    ))
                })?,
        )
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

    let button_idx = if !structured.buttons.is_empty() {
        match resolve_feature_index(transport, device_index, FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS)? {
            Some(idx) => Some(idx),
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
    }

    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{HidTransport, TransportError};
    use crate::capabilities::{DeviceCapability, DpiTelemetry, ProfileMode, ProfileSummary};
    use crate::model::{DeviceProtocol, DeviceType};
    use crate::session::{ButtonMappingState, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot};
    use crate::vendor::logitech::hidpp::{FEATURE_IROOT, LONG_REPORT_LEN};
    use crate::vendor::logitech::inspect::{
        FEATURE_ID_ADJUSTABLE_DPI, FEATURE_ID_EXT_REPORT_RATE, FEATURE_ID_FEATURE_SET,
        FEATURE_ID_ONBOARD_PROFILES, FEATURE_ID_REPORT_RATE, FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS,
    };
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

    fn hidpp2_error(device_index: u8, feature_index: u8, function_id: u8, code: u8) -> Vec<u8> {
        let mut pkt = vec![0u8; LONG_REPORT_LEN];
        pkt[0] = 0x11;
        pkt[1] = device_index;
        pkt[2] = 0xFF;
        pkt[3] = feature_index;
        pkt[4] = ((function_id & 0x0F) << 4) | 0x0A;
        pkt[5] = code;
        pkt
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

    #[test]
    fn lists_buttons_skips_get_reporting_for_non_remappable_and_tolerates_02_or_09() {
        let dev = 0x01;
        let btn_idx = 0x07;

        for tolerated_err in [0x02u8, 0x09u8] {
            let mut transport = MockTransport::new(vec![
                // IRoot(0x1B04) -> btn_idx
                Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[btn_idx])),
                // fn 0x00 getCount -> 4
                Ok(hidpp_reply(dev, btn_idx, 0x00, &[4])),
                // Control 0: 0x0050 left-click, task 0x0038, flags 0x00 (NOT remappable), group 1, mask 0
                Ok(hidpp_reply(
                    dev,
                    btn_idx,
                    0x01,
                    &[0x00, 0x50, 0x00, 0x38, 0x00, 0x00, 0x01, 0x00],
                )),
                // Control 1: 0x0053 back, task 0x003E, flags 0x10 (remappable), group 2, mask 0x06
                Ok(hidpp_reply(
                    dev,
                    btn_idx,
                    0x01,
                    &[0x00, 0x53, 0x00, 0x3E, 0x10, 0x00, 0x02, 0x06],
                )),
                // getCidReporting(0x0053) -> flags 0x05, remapped to 0x0056
                Ok(hidpp_reply(
                    dev,
                    btn_idx,
                    0x02,
                    &[0x00, 0x53, 0x05, 0x00, 0x56],
                )),
                // Control 2: 0x0056 forward, task 0x003F, flags 0x10 (remappable), group 2, mask 0x06
                Ok(hidpp_reply(
                    dev,
                    btn_idx,
                    0x01,
                    &[0x00, 0x56, 0x00, 0x3F, 0x10, 0x00, 0x02, 0x06],
                )),
                // getCidReporting(0x0056) -> HID++ error 0x02 or 0x09 (tolerated)
                Ok(hidpp2_error(dev, btn_idx, 0x02, tolerated_err)),
                // Control 3: 0x00C3 gesture, task 0x0000 (None), flags 0x10 (remappable), group 3, mask 0x07
                Ok(hidpp_reply(
                    dev,
                    btn_idx,
                    0x01,
                    &[0x00, 0xC3, 0x00, 0x00, 0x10, 0x00, 0x03, 0x07],
                )),
                // getCidReporting(0x00C3) -> raw_remap == 0x00C3 (normalized to None)
                Ok(hidpp_reply(
                    dev,
                    btn_idx,
                    0x02,
                    &[0x00, 0xC3, 0x01, 0x00, 0xC3],
                )),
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
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[feat_set_idx])),
            // IFeatureSet.getCount -> 4
            Ok(hidpp_reply(dev, feat_set_idx, 0x00, &[4])),
            Ok(hidpp_reply(
                dev,
                feat_set_idx,
                0x01,
                &FEATURE_ID_ADJUSTABLE_DPI.to_be_bytes(),
            )), // idx 1
            Ok(hidpp_reply(
                dev,
                feat_set_idx,
                0x01,
                &FEATURE_ID_EXT_REPORT_RATE.to_be_bytes(),
            )), // idx 2
            Ok(hidpp_reply(
                dev,
                feat_set_idx,
                0x01,
                &FEATURE_ID_ONBOARD_PROFILES.to_be_bytes(),
            )), // idx 3
            Ok(hidpp_reply(
                dev,
                feat_set_idx,
                0x01,
                &FEATURE_ID_SPECIAL_KEYS_MSE_BUTTONS.to_be_bytes(),
            )), // idx 4
            // 0x2201 (idx 1): range 100..=32000 step 50, current 1600 default 800
            Ok(hidpp_reply(
                dev,
                0x01,
                0x01,
                &[0x00, 0x00, 0x64, 0xE0, 0x32, 0x7D, 0x00],
            )),
            Ok(hidpp_reply(
                dev,
                0x01,
                0x02,
                &[0x00, 0x06, 0x40, 0x03, 0x20],
            )),
            // 0x8061 (idx 2): mask 0x001F (125..=2000), current idx 3 (1000 Hz)
            Ok(hidpp_reply(dev, 0x02, 0x00, &[0x00, 0x1F])),
            Ok(hidpp_reply(dev, 0x02, 0x01, &[3])),
            // 0x8100 (idx 3): slot_count 5, mode Host (2), active slot 2
            Ok(hidpp_reply(dev, 0x03, 0x00, &[0x00, 0x00, 0x01, 5])),
            Ok(hidpp_reply(dev, 0x03, 0x02, &[2])),
            Ok(hidpp_reply(dev, 0x03, 0x04, &[0x00, 0x02])),
            // 0x1B04 (idx 4): 2 controls (left-click non-remappable, back remappable -> 0x0056)
            Ok(hidpp_reply(dev, 0x04, 0x00, &[2])),
            Ok(hidpp_reply(
                dev,
                0x04,
                0x01,
                &[0x00, 0x50, 0x00, 0x38, 0x00, 0x00, 0x01, 0x00],
            )),
            Ok(hidpp_reply(
                dev,
                0x04,
                0x01,
                &[0x00, 0x53, 0x00, 0x3E, 0x10, 0x00, 0x02, 0x06],
            )),
            Ok(hidpp_reply(
                dev,
                0x04,
                0x02,
                &[0x00, 0x53, 0x05, 0x00, 0x56],
            )),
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
            }
        );

        // Transport errors (Timeout / PermissionDenied) on 0x2201 fail hard with Err(SessionError::Transport(_))
        for transport_err in [TransportError::Timeout, TransportError::PermissionDenied] {
            let mut err_transport = MockTransport::new(vec![
                Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // no 0x0001 -> IRoot fallback
                Err(transport_err.clone()),
            ]);
            assert_eq!(
                capture_hidpp_snapshot(&mut err_transport, &device, dev),
                Err(SessionError::Transport(transport_err))
            );
        }

        // HID++ 2.0 error 0x04 on 0x2201 fn 0x01 fails hard with Err(SessionError::Protocol(_))
        let mut proto_transport = MockTransport::new(vec![
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // no 0x0001 -> fallback
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x02])), // 0x2201 -> idx 2
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8061
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8060
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x8100
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x1B04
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
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x06])), // 0x8100
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x04])), // 0x2201
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x05])), // 0x8061
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x07])), // 0x1B04
            // Then emit all write frames in deterministic order
            Ok(hidpp_reply(dev, 0x06, 0x01, &[])), // setMode(Host)
            Ok(hidpp_reply(dev, 0x06, 0x03, &[])), // setCurrentProfile(2)
            Ok(hidpp_reply(dev, 0x04, 0x03, &[])), // setSensorDpi(1600)
            Ok(hidpp_reply(dev, 0x05, 0x02, &[])), // setReportRate(2000 -> idx 4)
            Ok(hidpp_reply(dev, 0x07, 0x03, &[])), // reset 0x0056 -> 0x0056
            Ok(hidpp_reply(dev, 0x07, 0x03, &[])), // remap 0x0053 -> 0x0056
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
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // no 0x8061
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x08])), // 0x8060 -> idx 8
            Ok(hidpp_reply(dev, 0x08, 0x02, &[])),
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
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // no 0x8061
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x08])), // 0x8060 -> idx 8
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
            },
            vendor_blob: None,
        };

        let mut transport = MockTransport::new(vec![
            // Resolve all needed feature indices upfront: 0x8100 -> 0x2201 -> 0x8061 -> 0x1B04
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x06])), // 0x8100
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x2201 MISSING
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x05])), // 0x8061
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x07])), // 0x1B04
            // Then emit all mutating write frames in deterministic order
            Ok(hidpp_reply(dev, 0x06, 0x01, &[])), // setMode(Onboard)
            Ok(hidpp_reply(dev, 0x06, 0x03, &[])), // setCurrentProfile(1)
            Ok(hidpp_reply(dev, 0x05, 0x02, &[])), // setReportRate(1000 -> idx 3)
            Ok(hidpp_reply(dev, 0x07, 0x03, &[])), // setCidReporting(0x0053, 0x2F, 0x0053)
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
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x06])), // 0x8100
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x2201
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x05])), // 0x8061
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x07])), // 0x1B04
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
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x06])), // 0x8100
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // no 0x8061
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x08])), // 0x8060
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
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x06])), // 0x8100
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // 0x2201 missing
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
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x06])), // 0x8100
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x00])), // no 0x8061
            Ok(hidpp_reply(dev, FEATURE_IROOT, 0x00, &[0x08])), // 0x8060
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
            let err =
                restore_hidpp_snapshot(&mut transport, dev, &base_snapshot(invalid_structured))
                    .expect_err("expected ValidationFailed");
            assert!(matches!(err, SessionError::ValidationFailed { .. }));
            assert!(
                transport.written.is_empty(),
                "pure validation failures must not emit any HID++ frames"
            );
        }
    }
}
