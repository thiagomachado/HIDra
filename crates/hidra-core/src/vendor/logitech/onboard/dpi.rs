use crate::backend::HidTransport;
use crate::capabilities::DpiStageConfig;
use crate::session::SessionError;
use crate::vendor::logitech::hidpp::{
    map_call_error, resolve_feature_index, send_and_receive_checked,
};
use crate::vendor::logitech::inspect::{
    FEATURE_ID_ADJUSTABLE_DPI, FEATURE_ID_ONBOARD_PROFILES, parse_dpi_list,
};

use super::sector::{crc16_ccitt, read_sector};
use super::{ProfileLayout, lookup_profile_layout, read_active_slot, read_descriptor};

/// Hardware DPI constraints reported by HID++ feature `0x2201` (`AdjustableDPI`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DpiConstraints {
    pub min: Option<u16>,
    pub max: Option<u16>,
    pub step: Option<u16>,
    pub presets: Vec<u16>,
}

pub(super) fn read_runtime_dpi(
    transport: &mut dyn HidTransport,
    device_index: u8,
) -> Result<Option<u16>, SessionError> {
    let Some(dpi_idx) = resolve_feature_index(transport, device_index, FEATURE_ID_ADJUSTABLE_DPI)?
    else {
        return Ok(None);
    };
    let reply = send_and_receive_checked(transport, device_index, dpi_idx, 0x02, &[0x00])
        .map_err(|err| map_call_error(err, "reading current DPI"))?;
    let current = u16::from_be_bytes([reply[5], reply[6]]);
    Ok((current > 0).then_some(current))
}

pub(super) fn write_runtime_dpi(
    transport: &mut dyn HidTransport,
    device_index: u8,
    dpi: u16,
) -> Result<(), SessionError> {
    let Some(dpi_idx) = resolve_feature_index(transport, device_index, FEATURE_ID_ADJUSTABLE_DPI)?
    else {
        return Ok(());
    };
    let [hi, lo] = dpi.to_be_bytes();
    send_and_receive_checked(transport, device_index, dpi_idx, 0x03, &[0x00, hi, lo])
        .map_err(|err| map_call_error(err, &format!("activating saved DPI {dpi}")))?;
    Ok(())
}

pub(super) fn read_dpi_constraints(
    transport: &mut dyn HidTransport,
    device_index: u8,
) -> Result<Option<DpiConstraints>, SessionError> {
    let Some(dpi_idx) = resolve_feature_index(transport, device_index, FEATURE_ID_ADJUSTABLE_DPI)?
    else {
        return Ok(None);
    };
    let reply = send_and_receive_checked(transport, device_index, dpi_idx, 0x01, &[0x00])
        .map_err(|err| map_call_error(err, "reading DPI constraints"))?;
    let (min, max, step, presets) = parse_dpi_list(&reply);
    Ok(Some(DpiConstraints {
        min,
        max,
        step,
        presets,
    }))
}

pub(crate) fn validate_dpi_stages(
    stages: &DpiStageConfig,
    layout: &ProfileLayout,
    constraints: Option<&DpiConstraints>,
) -> Result<(), SessionError> {
    if stages.slots.len() != layout.dpi_slot_count {
        return Err(SessionError::Protocol(format!(
            "expected {} DPI stage slots, got {}",
            layout.dpi_slot_count,
            stages.slots.len()
        )));
    }

    if !stages.slots.iter().any(Option::is_some) {
        return Err(SessionError::Protocol(
            "at least one DPI stage slot must be enabled".to_string(),
        ));
    }

    let default_idx = usize::from(stages.default_index);
    if default_idx >= layout.dpi_slot_count {
        return Err(SessionError::Protocol(format!(
            "default DPI slot index {default_idx} is out of range (0..{})",
            layout.dpi_slot_count
        )));
    }
    if stages.slots[default_idx].is_none() {
        return Err(SessionError::Protocol(format!(
            "default DPI slot index {default_idx} points to a disabled slot"
        )));
    }

    if let Some(switched_raw) = stages.switched_index {
        let switched_idx = usize::from(switched_raw);
        if switched_idx >= layout.dpi_slot_count {
            return Err(SessionError::Protocol(format!(
                "switched DPI slot index {switched_idx} is out of range (0..{})",
                layout.dpi_slot_count
            )));
        }
        if stages.slots[switched_idx].is_none() {
            return Err(SessionError::Protocol(format!(
                "switched DPI slot index {switched_idx} points to a disabled slot"
            )));
        }
    }

    for (slot_idx, slot) in stages.slots.iter().enumerate() {
        let Some(dpi) = *slot else {
            continue;
        };
        if dpi == 0 || dpi == u16::MAX {
            return Err(SessionError::Protocol(format!(
                "DPI value {dpi} in slot {slot_idx} is reserved for disabled slots"
            )));
        }
        if let Some(c) = constraints {
            if !c.presets.is_empty() {
                if !c.presets.contains(&dpi) {
                    return Err(SessionError::Protocol(format!(
                        "DPI value {dpi} in slot {slot_idx} is not in supported presets {:?}",
                        c.presets
                    )));
                }
            } else {
                if let Some(min) = c.min
                    && dpi < min
                {
                    return Err(SessionError::Protocol(format!(
                        "DPI value {dpi} in slot {slot_idx} is below minimum {min}"
                    )));
                }
                if let Some(max) = c.max
                    && dpi > max
                {
                    return Err(SessionError::Protocol(format!(
                        "DPI value {dpi} in slot {slot_idx} exceeds maximum {max}"
                    )));
                }
                if let (Some(min), Some(step)) = (c.min, c.step)
                    && step > 0
                    && !(dpi - min).is_multiple_of(step)
                {
                    return Err(SessionError::Protocol(format!(
                        "DPI value {dpi} in slot {slot_idx} is not aligned to step {step} from minimum {min}"
                    )));
                }
            }
        }
    }

    Ok(())
}

/// Reads multi-slot DPI configuration from the active HID++ `0x8100` onboard profile sector.
///
/// Returns `Ok(None)` when the device does not expose `0x8100` or uses an unsupported
/// `(memory_model_id, profile_format_id)` layout.
pub(crate) fn read_onboard_dpi_stages(
    transport: &mut dyn HidTransport,
    device_index: u8,
) -> Result<Option<DpiStageConfig>, SessionError> {
    let Some(onboard_idx) =
        resolve_feature_index(transport, device_index, FEATURE_ID_ONBOARD_PROFILES)?
    else {
        return Ok(None);
    };

    let desc = read_descriptor(transport, device_index, onboard_idx)?;
    let Some(layout) = lookup_profile_layout(desc.memory_model_id, desc.profile_format_id) else {
        return Ok(None);
    };
    if desc.slot_count == 0 {
        return Err(SessionError::Protocol(
            "onboard profile descriptor reported zero profile slots".to_string(),
        ));
    }
    let min_len = layout.min_sector_len();
    if usize::from(desc.sector_size) < min_len {
        return Err(SessionError::Protocol(format!(
            "onboard profile sector size {} is too small (minimum {})",
            desc.sector_size, min_len
        )));
    }

    let active_slot =
        match read_active_slot(transport, device_index, onboard_idx, desc.slot_count, true)? {
            Some(slot) => slot,
            // In Host mode, Logitech firmware may report active slot 0 (no active onboard profile).
            // For single-profile mice (slot_count == 1), read the lone onboard slot; otherwise skip
            // cleanly without emitting a warning.
            None if desc.slot_count == 1 => 1,
            None => return Ok(None),
        };
    let sector = read_sector(
        transport,
        device_index,
        onboard_idx,
        u16::from(active_slot),
        usize::from(desc.sector_size),
    )?;

    let payload_len = sector.len() - 2;
    let expected_crc = crc16_ccitt(&sector[..payload_len]);
    let actual_crc = u16::from_be_bytes([sector[payload_len], sector[payload_len + 1]]);
    if actual_crc != expected_crc {
        return Err(SessionError::Protocol(format!(
            "onboard profile sector CRC mismatch (expected 0x{expected_crc:04X}, got 0x{actual_crc:04X})"
        )));
    }

    let mut slots = Vec::with_capacity(layout.dpi_slot_count);
    for i in 0..layout.dpi_slot_count {
        let offset = layout.dpi_slots_offset + i * 2;
        let raw = u16::from_le_bytes([sector[offset], sector[offset + 1]]);
        slots.push(if raw == 0x0000 || raw == 0xFFFF {
            None
        } else {
            Some(raw)
        });
    }

    let default_index = sector[layout.default_dpi_idx_offset];
    if usize::from(default_index) >= layout.dpi_slot_count {
        return Err(SessionError::Protocol(format!(
            "default DPI slot index {default_index} is out of range (0..{})",
            layout.dpi_slot_count
        )));
    }

    let raw_switched = sector[layout.switched_dpi_idx_offset];
    let switched_index = if usize::from(raw_switched) < layout.dpi_slot_count
        && slots[usize::from(raw_switched)].is_some()
    {
        Some(raw_switched)
    } else {
        None
    };

    Ok(Some(DpiStageConfig {
        slots,
        default_index,
        switched_index,
        has_cycle_control: false,
        has_shift_control: false,
    }))
}
