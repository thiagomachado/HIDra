use crate::backend::HidTransport;
use crate::session::{ButtonInfo, ConfigChange, SessionError};
use crate::vendor::logitech::hidpp::resolve_feature_index;
use crate::vendor::logitech::inspect::FEATURE_ID_ONBOARD_PROFILES;

use super::sector::{crc16_ccitt, read_sector, read_sector_range, write_sector};
use super::{
    MAX_ONBOARD_BUTTON_COUNT, PROFILE_BUTTON_ENTRY_SIZE, PROFILE_OFFSET_BUTTONS,
    lookup_profile_layout, read_active_slot, read_descriptor, validate_descriptor,
};

fn onboard_button_slot_meta(slot_idx: usize) -> (u16, Option<&'static str>, bool, [u8; 4]) {
    match slot_idx {
        0 => (0x0050, Some("left-click"), false, [0x80, 0x01, 0x00, 0x01]),
        1 => (0x0051, Some("right-click"), true, [0x80, 0x01, 0x00, 0x02]),
        2 => (0x0052, Some("middle-click"), true, [0x80, 0x01, 0x00, 0x04]),
        3 => (0x0053, Some("back"), true, [0x80, 0x01, 0x00, 0x08]),
        4 => (0x0056, Some("forward"), true, [0x80, 0x01, 0x00, 0x10]),
        5 => (0x00FD, Some("dpi-cycle"), true, [0x90, 0x05, 0x00, 0x00]),
        _ => (
            0x1000 + slot_idx as u16,
            None,
            true,
            [0xFF, 0xFF, 0xFF, 0xFF],
        ),
    }
}

fn decode_onboard_button_action_cid(entry: [u8; 4]) -> Option<u16> {
    match entry {
        [0x80, 0x01, 0x00, 0x01] => Some(0x0050),
        [0x80, 0x01, 0x00, 0x02] => Some(0x0051),
        [0x80, 0x01, 0x00, 0x04] => Some(0x0052),
        [0x80, 0x01, 0x00, 0x08] => Some(0x0053),
        [0x80, 0x01, 0x00, 0x10] => Some(0x0056),
        [0x90, 0x05, 0x00, 0x00] => Some(0x00FD),
        _ => None,
    }
}

fn encode_onboard_button_action(cid: u16) -> Option<[u8; 4]> {
    match cid {
        0x0050 => Some([0x80, 0x01, 0x00, 0x01]),
        0x0051 => Some([0x80, 0x01, 0x00, 0x02]),
        0x0052 => Some([0x80, 0x01, 0x00, 0x04]),
        0x0053 => Some([0x80, 0x01, 0x00, 0x08]),
        0x0056 => Some([0x80, 0x01, 0x00, 0x10]),
        0x00FD => Some([0x90, 0x05, 0x00, 0x00]),
        _ => None,
    }
}

fn onboard_buttons_end_offset(button_count: u8) -> usize {
    let count = usize::from(button_count).min(MAX_ONBOARD_BUTTON_COUNT);
    PROFILE_OFFSET_BUTTONS + count * PROFILE_BUTTON_ENTRY_SIZE
}

fn decode_onboard_button_entries(raw: &[u8], button_count: u8) -> Vec<ButtonInfo> {
    let count = usize::from(button_count).min(MAX_ONBOARD_BUTTON_COUNT);
    let mut buttons = Vec::with_capacity(count);
    for idx in 0..count {
        let offset = idx * PROFILE_BUTTON_ENTRY_SIZE;
        let entry: [u8; 4] = [
            raw[offset],
            raw[offset + 1],
            raw[offset + 2],
            raw[offset + 3],
        ];
        let (cid, name, remappable, default_entry) = onboard_button_slot_meta(idx);
        let remapped_to = if entry == default_entry {
            None
        } else {
            decode_onboard_button_action_cid(entry)
        };
        buttons.push(ButtonInfo {
            cid,
            name: name.map(str::to_owned),
            task_id: None,
            remappable,
            group: 0,
            group_mask: 0,
            reporting_flags: 0,
            remapped_to,
        });
    }
    buttons
}

#[cfg(test)]
pub(crate) fn parse_onboard_buttons(
    sector: &[u8],
    button_count: u8,
) -> Result<Vec<ButtonInfo>, SessionError> {
    let count = usize::from(button_count).min(MAX_ONBOARD_BUTTON_COUNT);
    let needed = onboard_buttons_end_offset(button_count) + 2;
    if sector.len() < needed {
        return Err(SessionError::Protocol(format!(
            "onboard profile sector length {} is too small for {count} buttons (minimum {needed})",
            sector.len()
        )));
    }
    let payload_len = sector.len() - 2;
    let expected_crc = crc16_ccitt(&sector[..payload_len]);
    let actual_crc = u16::from_be_bytes([sector[payload_len], sector[payload_len + 1]]);
    if actual_crc != expected_crc {
        return Err(SessionError::Protocol(format!(
            "onboard profile sector CRC mismatch (expected 0x{expected_crc:04X}, got 0x{actual_crc:04X})"
        )));
    }

    let end = onboard_buttons_end_offset(button_count);
    Ok(decode_onboard_button_entries(
        &sector[PROFILE_OFFSET_BUTTONS..end],
        button_count,
    ))
}

pub(crate) fn patch_onboard_buttons(
    sector: &mut [u8],
    button_count: u8,
    changes: &[ConfigChange],
) -> Result<(), SessionError> {
    let count = usize::from(button_count).min(MAX_ONBOARD_BUTTON_COUNT);
    let needed = onboard_buttons_end_offset(button_count) + 2;
    if sector.len() < needed {
        return Err(SessionError::Protocol(format!(
            "onboard profile sector length {} is too small for {count} buttons (minimum {needed})",
            sector.len()
        )));
    }
    let payload_len = sector.len() - 2;
    let expected_crc = crc16_ccitt(&sector[..payload_len]);
    let actual_crc = u16::from_be_bytes([sector[payload_len], sector[payload_len + 1]]);
    if actual_crc != expected_crc {
        return Err(SessionError::Protocol(format!(
            "onboard profile sector CRC mismatch (expected 0x{expected_crc:04X}, got 0x{actual_crc:04X})"
        )));
    }

    for change in changes {
        let (source_cid, target_cid) = match change {
            ConfigChange::RemapButton {
                source_cid,
                target_cid,
            } => (*source_cid, Some(*target_cid)),
            ConfigChange::ResetButton { source_cid } => (*source_cid, None),
            _ => continue,
        };
        let Some(slot_idx) = (0..count).find(|&idx| onboard_button_slot_meta(idx).0 == source_cid)
        else {
            return Err(SessionError::ButtonNotFound {
                spec: format!("0x{source_cid:04X}"),
            });
        };
        let (_, _, _, default_entry) = onboard_button_slot_meta(slot_idx);
        let new_entry = match target_cid {
            Some(cid) => encode_onboard_button_action(cid).ok_or_else(|| {
                SessionError::ValidationFailed {
                    reason: format!(
                        "target action 0x{cid:04X} cannot be encoded in onboard profile button table"
                    ),
                }
            })?,
            None => default_entry,
        };
        let offset = PROFILE_OFFSET_BUTTONS + slot_idx * PROFILE_BUTTON_ENTRY_SIZE;
        sector[offset..offset + PROFILE_BUTTON_ENTRY_SIZE].copy_from_slice(&new_entry);
    }

    let crc = crc16_ccitt(&sector[..payload_len]);
    sector[payload_len..].copy_from_slice(&crc.to_be_bytes());
    Ok(())
}

/// Returns `true` if a raw `0x8100 fn=0x00` descriptor reply supports onboard button mapping.
pub(crate) fn descriptor_supports_button_mapping(reply: &[u8]) -> bool {
    if reply.len() < 13 {
        return false;
    }
    let memory_model_id = reply[4];
    let profile_format_id = reply[5];
    let slot_count = reply[7];
    let button_count = reply[9];
    let sector_size = u16::from_be_bytes([reply[11], reply[12]]);
    lookup_profile_layout(memory_model_id, profile_format_id).is_some()
        && button_count > 0
        && slot_count > 0
        && usize::from(sector_size) >= onboard_buttons_end_offset(button_count) + 2
}

/// Returns `true` if the device exposes a supported `0x8100` onboard profile layout with buttons.
pub(crate) fn has_onboard_button_mapping(
    transport: &mut dyn HidTransport,
    device_index: u8,
) -> Result<bool, SessionError> {
    let Some(onboard_idx) =
        resolve_feature_index(transport, device_index, FEATURE_ID_ONBOARD_PROFILES)?
    else {
        return Ok(false);
    };
    let desc = read_descriptor(transport, device_index, onboard_idx)?;
    Ok(
        lookup_profile_layout(desc.memory_model_id, desc.profile_format_id).is_some()
            && desc.button_count > 0
            && desc.slot_count > 0
            && usize::from(desc.sector_size) >= onboard_buttons_end_offset(desc.button_count) + 2,
    )
}

/// Reads button mappings from the active HID++ `0x8100` onboard profile sector,
/// fetching only the button table byte range (`0x20..`) to minimize wireless round-trips.
pub(crate) fn read_onboard_buttons(
    transport: &mut dyn HidTransport,
    device_index: u8,
) -> Result<Option<Vec<ButtonInfo>>, SessionError> {
    let Some(onboard_idx) =
        resolve_feature_index(transport, device_index, FEATURE_ID_ONBOARD_PROFILES)?
    else {
        return Ok(None);
    };
    let desc = read_descriptor(transport, device_index, onboard_idx)?;
    if lookup_profile_layout(desc.memory_model_id, desc.profile_format_id).is_none()
        || desc.button_count == 0
        || desc.slot_count == 0
    {
        return Ok(None);
    }
    let active_slot =
        match read_active_slot(transport, device_index, onboard_idx, desc.slot_count, true)? {
            Some(slot) => slot,
            None if desc.slot_count == 1 => 1,
            None => return Ok(None),
        };
    let count = usize::from(desc.button_count).min(MAX_ONBOARD_BUTTON_COUNT);
    let table_len = count * PROFILE_BUTTON_ENTRY_SIZE;
    let raw = read_sector_range(
        transport,
        device_index,
        onboard_idx,
        u16::from(active_slot),
        usize::from(desc.sector_size),
        PROFILE_OFFSET_BUTTONS,
        table_len,
    )?;
    Ok(Some(decode_onboard_button_entries(&raw, desc.button_count)))
}

/// Applies `RemapButton` / `ResetButton` changes directly into the active `0x8100` onboard sector
/// and verifies flash persistence by reading the sector back.
pub(crate) fn apply_onboard_button_changes(
    transport: &mut dyn HidTransport,
    device_index: u8,
    changes: &[ConfigChange],
) -> Result<(), SessionError> {
    let onboard_idx = resolve_feature_index(transport, device_index, FEATURE_ID_ONBOARD_PROFILES)?
        .ok_or_else(|| {
            SessionError::Protocol(format!(
                "device does not expose HID++ feature 0x{FEATURE_ID_ONBOARD_PROFILES:04X}"
            ))
        })?;
    let desc = read_descriptor(transport, device_index, onboard_idx)?;
    validate_descriptor(&desc)?;
    if desc.button_count == 0 {
        return Err(SessionError::Protocol(
            "onboard profile descriptor reported zero buttons".to_string(),
        ));
    }
    let active_slot =
        match read_active_slot(transport, device_index, onboard_idx, desc.slot_count, true)? {
            Some(slot) => slot,
            None if desc.slot_count == 1 => 1,
            None => {
                return Err(SessionError::Protocol(
                    "no active onboard profile slot available for button mapping".to_string(),
                ));
            }
        };
    let sector_id = u16::from(active_slot);
    let sector_size = usize::from(desc.sector_size);
    let mut sector = read_sector(transport, device_index, onboard_idx, sector_id, sector_size)?;
    patch_onboard_buttons(&mut sector, desc.button_count, changes)?;
    write_sector(transport, device_index, onboard_idx, sector_id, &sector)?;
    let readback = read_sector(transport, device_index, onboard_idx, sector_id, sector_size)?;
    if readback != sector {
        return Err(SessionError::Protocol(format!(
            "onboard Profile {active_slot} button mapping write was not persisted (read-back mismatch)"
        )));
    }
    Ok(())
}
