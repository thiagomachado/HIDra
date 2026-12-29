use crate::backend::HidTransport;
use crate::session::SessionError;
use crate::vendor::logitech::hidpp::{
    FEATURE_IROOT, HidppCallError, format_hidpp2_error, send_and_receive_checked,
};
use crate::vendor::logitech::inspect::{
    EXT_REPORT_RATES_HZ, FEATURE_ID_ADJUSTABLE_DPI, FEATURE_ID_EXT_REPORT_RATE,
    FEATURE_ID_ONBOARD_PROFILES, FEATURE_ID_REPORT_RATE,
};

/// Supported `0x8100` (`OnboardProfiles`) memory model identifier.
pub(crate) const SUPPORTED_MEMORY_MODEL_ID: u8 = 0x01;

/// Supported `0x8100` (`OnboardProfiles`) profile format identifier.
///
/// Layout:
/// - `0x00`: report rate (period in ms: `1000 / hz`, or `0` if unsupported)
/// - `0x01`: `default_dpi_idx` (0-based index into the 5 DPI slots)
/// - `0x02`: `switched_dpi_idx`
/// - `0x03..0x0D`: 5× `u16` little-endian DPI stage slots
/// - last 2 bytes of sector: big-endian CRC-16/CCITT over `&sector[..sector.len() - 2]`
pub(crate) const SUPPORTED_PROFILE_FORMAT_ID: u8 = 0x01;

/// Byte offset of the report rate period field in the supported profile format.
pub(crate) const PROFILE_OFFSET_REPORT_RATE: usize = 0x00;

/// Byte offset of the default (active) DPI slot index in the supported profile format.
pub(crate) const PROFILE_OFFSET_DEFAULT_DPI_IDX: usize = 0x01;

/// Byte offset of the switched DPI slot index in the supported profile format.
#[allow(dead_code)]
pub(crate) const PROFILE_OFFSET_SWITCHED_DPI_IDX: usize = 0x02;

/// Starting byte offset of the 5 little-endian `u16` DPI stage slots.
pub(crate) const PROFILE_OFFSET_DPI_SLOTS: usize = 0x03;

/// Number of DPI stage slots stored in the supported profile format.
pub(crate) const PROFILE_DPI_SLOT_COUNT: usize = 5;

const MIN_PROFILE_SECTOR_LEN: usize = PROFILE_OFFSET_DPI_SLOTS + PROFILE_DPI_SLOT_COUNT * 2 + 2;

const ONBOARD_CHUNK_SIZE: usize = 16;
const MODE_HOST: u8 = 2;

const HOST_MODE_ADVISORY_NOTE: &str =
    "Device is in Host mode; saved profile will be used in Onboard mode or on other computers.";

/// Summary returned after writing the active Logitech HID++ `0x8100` onboard profile sector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OnboardSaveResult {
    pub slot: u8,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OnboardDescriptor {
    memory_model_id: u8,
    profile_format_id: u8,
    slot_count: u8,
    sector_size: u16,
}

/// Computes CRC-16/CCITT-FALSE (initial value `0xFFFF`, polynomial `0x1021`).
///
/// For the standard check vector `b"123456789"`, this returns `0x29B1`.
pub(crate) fn crc16_ccitt(data: &[u8]) -> u16 {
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

fn read_descriptor(
    transport: &mut dyn HidTransport,
    device_index: u8,
    onboard_idx: u8,
) -> Result<OnboardDescriptor, SessionError> {
    let reply = send_and_receive_checked(transport, device_index, onboard_idx, 0x00, &[])
        .map_err(|err| map_call_error(err, "reading onboard profiles descriptor"))?;
    Ok(OnboardDescriptor {
        memory_model_id: reply[4],
        profile_format_id: reply[5],
        slot_count: reply[7],
        sector_size: u16::from_be_bytes([reply[11], reply[12]]),
    })
}

fn validate_descriptor(desc: &OnboardDescriptor) -> Result<(), SessionError> {
    if desc.memory_model_id != SUPPORTED_MEMORY_MODEL_ID
        || desc.profile_format_id != SUPPORTED_PROFILE_FORMAT_ID
    {
        return Err(SessionError::Protocol(format!(
            "unsupported onboard profile layout (memory_model_id=0x{:02X}, profile_format_id=0x{:02X})",
            desc.memory_model_id, desc.profile_format_id
        )));
    }
    if desc.slot_count == 0 {
        return Err(SessionError::Protocol(
            "onboard profile descriptor reported zero profile slots".to_string(),
        ));
    }
    if usize::from(desc.sector_size) < MIN_PROFILE_SECTOR_LEN {
        return Err(SessionError::Protocol(format!(
            "onboard profile sector size {} is too small (minimum {})",
            desc.sector_size, MIN_PROFILE_SECTOR_LEN
        )));
    }
    Ok(())
}

fn read_mode(
    transport: &mut dyn HidTransport,
    device_index: u8,
    onboard_idx: u8,
) -> Result<u8, SessionError> {
    let reply = send_and_receive_checked(transport, device_index, onboard_idx, 0x02, &[])
        .map_err(|err| map_call_error(err, "reading onboard profile mode"))?;
    Ok(reply[4])
}

fn read_active_slot(
    transport: &mut dyn HidTransport,
    device_index: u8,
    onboard_idx: u8,
    slot_count: u8,
) -> Result<u8, SessionError> {
    let reply = send_and_receive_checked(transport, device_index, onboard_idx, 0x04, &[])
        .map_err(|err| map_call_error(err, "reading active onboard profile slot"))?;
    let raw_slot = u16::from_be_bytes([reply[4], reply[5]]);
    if raw_slot == 0 || raw_slot > u16::from(slot_count) {
        return Err(SessionError::Protocol(format!(
            "active onboard profile slot {raw_slot} is out of range (1..={slot_count})"
        )));
    }
    Ok(raw_slot as u8)
}

fn read_runtime_dpi(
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

fn read_runtime_polling_rate_hz(
    transport: &mut dyn HidTransport,
    device_index: u8,
) -> Result<Option<u16>, SessionError> {
    if let Some(ext_idx) =
        resolve_feature_index(transport, device_index, FEATURE_ID_EXT_REPORT_RATE)?
    {
        let reply = send_and_receive_checked(transport, device_index, ext_idx, 0x01, &[])
            .map_err(|err| map_call_error(err, "reading extended polling rate"))?;
        return Ok(EXT_REPORT_RATES_HZ.get(usize::from(reply[4])).copied());
    }
    if let Some(legacy_idx) =
        resolve_feature_index(transport, device_index, FEATURE_ID_REPORT_RATE)?
    {
        let reply = send_and_receive_checked(transport, device_index, legacy_idx, 0x01, &[])
            .map_err(|err| map_call_error(err, "reading legacy polling rate"))?;
        return Ok(1000u16.checked_div(u16::from(reply[4])));
    }
    Ok(None)
}

fn encode_report_rate_period_ms(hz: u16) -> Result<u8, SessionError> {
    if hz == 0 || hz > 1000 || !1000u16.is_multiple_of(hz) {
        return Err(SessionError::Protocol(format!(
            "polling rate {hz} Hz cannot be encoded in onboard profile format 0x{SUPPORTED_PROFILE_FORMAT_ID:02X}"
        )));
    }
    u8::try_from(1000 / hz).map_err(|_| {
        SessionError::Protocol(format!(
            "polling rate {hz} Hz cannot be encoded in onboard profile format 0x{SUPPORTED_PROFILE_FORMAT_ID:02X}"
        ))
    })
}

fn read_sector(
    transport: &mut dyn HidTransport,
    device_index: u8,
    onboard_idx: u8,
    sector_id: u16,
    sector_size: usize,
) -> Result<Vec<u8>, SessionError> {
    let mut sector = Vec::with_capacity(sector_size);
    let [sec_hi, sec_lo] = sector_id.to_be_bytes();
    let mut offset = 0usize;
    while offset < sector_size {
        let [off_hi, off_lo] = (offset as u16).to_be_bytes();
        let reply = send_and_receive_checked(
            transport,
            device_index,
            onboard_idx,
            0x05,
            &[sec_hi, sec_lo, off_hi, off_lo],
        )
        .map_err(|err| {
            map_call_error(
                err,
                &format!("reading onboard sector {sector_id} at offset 0x{offset:04X}"),
            )
        })?;
        let take = ONBOARD_CHUNK_SIZE.min(sector_size - offset);
        sector.extend_from_slice(&reply[4..4 + take]);
        offset += take;
    }
    Ok(sector)
}

fn patch_profile_sector(
    sector: &mut [u8],
    dpi: Option<u16>,
    polling_rate_hz: Option<u16>,
) -> Result<(), SessionError> {
    if sector.len() < MIN_PROFILE_SECTOR_LEN {
        return Err(SessionError::Protocol(format!(
            "onboard profile sector length {} is too small to patch (minimum {})",
            sector.len(),
            MIN_PROFILE_SECTOR_LEN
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

    if let Some(hz) = polling_rate_hz {
        sector[PROFILE_OFFSET_REPORT_RATE] = encode_report_rate_period_ms(hz)?;
    }

    if let Some(dpi_value) = dpi {
        let default_dpi_idx = usize::from(sector[PROFILE_OFFSET_DEFAULT_DPI_IDX]);
        if default_dpi_idx >= PROFILE_DPI_SLOT_COUNT {
            return Err(SessionError::Protocol(format!(
                "default DPI slot index {default_dpi_idx} is out of range (0..{PROFILE_DPI_SLOT_COUNT})"
            )));
        }
        let slot_offset = PROFILE_OFFSET_DPI_SLOTS + default_dpi_idx * 2;
        sector[slot_offset..slot_offset + 2].copy_from_slice(&dpi_value.to_le_bytes());
    }

    let crc = crc16_ccitt(&sector[..payload_len]);
    sector[payload_len..].copy_from_slice(&crc.to_be_bytes());
    Ok(())
}

fn write_sector(
    transport: &mut dyn HidTransport,
    device_index: u8,
    onboard_idx: u8,
    sector_id: u16,
    sector: &[u8],
) -> Result<(), SessionError> {
    let [sec_hi, sec_lo] = sector_id.to_be_bytes();
    let [len_hi, len_lo] = (sector.len() as u16).to_be_bytes();

    send_and_receive_checked(
        transport,
        device_index,
        onboard_idx,
        0x06,
        &[sec_hi, sec_lo, 0x00, 0x00, len_hi, len_lo],
    )
    .map_err(|err| {
        map_call_error(
            err,
            &format!("starting write to onboard sector {sector_id}"),
        )
    })?;

    for (chunk_idx, chunk) in sector.chunks(ONBOARD_CHUNK_SIZE).enumerate() {
        let mut padded = [0u8; ONBOARD_CHUNK_SIZE];
        padded[..chunk.len()].copy_from_slice(chunk);
        send_and_receive_checked(transport, device_index, onboard_idx, 0x07, &padded).map_err(
            |err| {
                map_call_error(
                    err,
                    &format!("writing chunk {chunk_idx} to onboard sector {sector_id}"),
                )
            },
        )?;
    }

    send_and_receive_checked(transport, device_index, onboard_idx, 0x08, &[]).map_err(|err| {
        map_call_error(
            err,
            &format!("finalizing write to onboard sector {sector_id}"),
        )
    })?;

    Ok(())
}

/// Reads the active HID++ `0x8100` onboard profile sector, patches runtime DPI and polling rate
/// while preserving all other bytes, recomputes the trailing CRC-16/CCITT checksum, and writes
/// the updated sector back to onboard memory.
pub(crate) fn save_hidpp_onboard_profile(
    transport: &mut dyn HidTransport,
    device_index: u8,
) -> Result<OnboardSaveResult, SessionError> {
    let onboard_idx = resolve_feature_index(transport, device_index, FEATURE_ID_ONBOARD_PROFILES)?
        .ok_or_else(|| {
            SessionError::Protocol(format!(
                "device does not expose HID++ feature 0x{FEATURE_ID_ONBOARD_PROFILES:04X}"
            ))
        })?;

    let desc = read_descriptor(transport, device_index, onboard_idx)?;
    validate_descriptor(&desc)?;

    let mode = read_mode(transport, device_index, onboard_idx)?;
    let slot = read_active_slot(transport, device_index, onboard_idx, desc.slot_count)?;

    let dpi = read_runtime_dpi(transport, device_index)?;
    let polling_rate_hz = read_runtime_polling_rate_hz(transport, device_index)?;

    let sector_id = u16::from(slot);
    let mut sector = read_sector(
        transport,
        device_index,
        onboard_idx,
        sector_id,
        usize::from(desc.sector_size),
    )?;

    patch_profile_sector(&mut sector, dpi, polling_rate_hz)?;
    write_sector(transport, device_index, onboard_idx, sector_id, &sector)?;

    let mut notes = Vec::new();
    if mode == MODE_HOST {
        notes.push(HOST_MODE_ADVISORY_NOTE.to_string());
    }

    Ok(OnboardSaveResult { slot, notes })
}

#[cfg(test)]
mod tests;
