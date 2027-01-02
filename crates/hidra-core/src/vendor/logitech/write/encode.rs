use crate::backend::HidTransport;
use crate::capabilities::ProfileMode;
use crate::session::SessionError;
use crate::vendor::logitech::hidpp::{map_call_error, send_and_receive_checked};
use crate::vendor::logitech::inspect::EXT_REPORT_RATES_HZ;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReportRateKind {
    Extended,
    Legacy,
}

pub(super) fn friendly_cid_name(cid: u16) -> Option<&'static str> {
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

pub(super) fn parse_legacy_report_rates(mask: u8) -> Vec<u16> {
    let mut rates: Vec<u16> = (0u16..8)
        .filter(|&bit| (mask & (1 << bit)) != 0)
        .map(|bit| 1000 / (bit + 1))
        .collect();
    rates.sort_unstable();
    rates.dedup();
    rates
}

pub(super) fn encode_profile_mode(mode: ProfileMode) -> Result<u8, SessionError> {
    match mode {
        ProfileMode::Onboard => Ok(1),
        ProfileMode::Host => Ok(2),
        ProfileMode::Unknown(raw) => Err(SessionError::ValidationFailed {
            reason: format!("unsupported profile mode: Unknown({raw})"),
        }),
    }
}

pub(super) fn validate_profile_slot(slot: u8) -> Result<u8, SessionError> {
    if slot == 0 {
        return Err(SessionError::ValidationFailed {
            reason: "profile slot must be at least 1".to_string(),
        });
    }
    Ok(slot)
}

pub(super) fn validate_dpi(dpi: u16) -> Result<u16, SessionError> {
    if dpi == 0 {
        return Err(SessionError::ValidationFailed {
            reason: "DPI value must be greater than 0".to_string(),
        });
    }
    Ok(dpi)
}

pub(super) fn encode_report_rate(kind: ReportRateKind, hz: u16) -> Result<u8, SessionError> {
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

pub(super) fn write_profile_mode_byte(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feat_idx: u8,
    mode_byte: u8,
) -> Result<(), SessionError> {
    send_and_receive_checked(transport, device_index, feat_idx, 0x01, &[mode_byte])
        .map_err(|err| map_call_error(err, "setting onboard profile mode"))?;
    Ok(())
}

pub(super) fn write_profile_slot(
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

pub(super) fn write_dpi(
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

pub(super) fn write_report_rate_param(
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

pub(super) fn write_cid_reporting(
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
