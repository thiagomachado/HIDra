use crate::backend::HidTransport;
use crate::capabilities::DpiStageConfig;
use crate::session::SessionError;
use crate::vendor::logitech::hidpp::{map_call_error, send_and_receive_checked};

use super::{ONBOARD_CHUNK_SIZE, ProfileLayout};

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

fn encode_report_rate_period_ms(hz: u16, profile_format_id: u8) -> Result<u8, SessionError> {
    if hz == 0 || hz > 1000 || !1000u16.is_multiple_of(hz) {
        return Err(SessionError::Protocol(format!(
            "polling rate {hz} Hz cannot be encoded in onboard profile format 0x{profile_format_id:02X}"
        )));
    }
    u8::try_from(1000 / hz).map_err(|_| {
        SessionError::Protocol(format!(
            "polling rate {hz} Hz cannot be encoded in onboard profile format 0x{profile_format_id:02X}"
        ))
    })
}

pub(super) fn read_sector_range(
    transport: &mut dyn HidTransport,
    device_index: u8,
    onboard_idx: u8,
    sector_id: u16,
    sector_size: usize,
    start: usize,
    len: usize,
) -> Result<Vec<u8>, SessionError> {
    let end = start + len;
    if end > sector_size {
        return Err(SessionError::Protocol(format!(
            "onboard sector {sector_id} read range {start}..{end} exceeds sector size {sector_size}"
        )));
    }
    let mut out = Vec::with_capacity(len);
    let [sec_hi, sec_lo] = sector_id.to_be_bytes();
    let mut offset = start;
    while offset < end {
        let remaining = end - offset;
        let (read_offset, skip) =
            if offset + ONBOARD_CHUNK_SIZE > sector_size && sector_size >= ONBOARD_CHUNK_SIZE {
                let tail_offset = sector_size - ONBOARD_CHUNK_SIZE;
                (tail_offset, offset - tail_offset)
            } else {
                (offset, 0)
            };
        let [off_hi, off_lo] = (read_offset as u16).to_be_bytes();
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
                &format!("reading onboard sector {sector_id} at offset 0x{read_offset:04X}"),
            )
        })?;
        let take = (ONBOARD_CHUNK_SIZE - skip).min(remaining);
        out.extend_from_slice(&reply[4 + skip..4 + skip + take]);
        offset += take;
    }
    Ok(out)
}

pub(super) fn read_sector(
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
        let remaining = sector_size - offset;
        let (read_offset, skip) =
            if remaining < ONBOARD_CHUNK_SIZE && sector_size >= ONBOARD_CHUNK_SIZE {
                // Some firmware (e.g. sector_size = 255) rejects `offset + 16 > sector_size`
                // with HID++ 0x02 (invalid argument); align the final 16-byte read to the tail.
                let tail_offset = sector_size - ONBOARD_CHUNK_SIZE;
                (tail_offset, offset - tail_offset)
            } else {
                (offset, 0)
            };
        let [off_hi, off_lo] = (read_offset as u16).to_be_bytes();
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
                &format!("reading onboard sector {sector_id} at offset 0x{read_offset:04X}"),
            )
        })?;
        let take = ONBOARD_CHUNK_SIZE.min(remaining);
        sector.extend_from_slice(&reply[4 + skip..4 + skip + take]);
        offset += take;
    }
    Ok(sector)
}

pub(super) fn patch_profile_sector(
    sector: &mut [u8],
    layout: &ProfileLayout,
    dpi: Option<u16>,
    dpi_stages: Option<&DpiStageConfig>,
    polling_rate_hz: Option<u16>,
) -> Result<(), SessionError> {
    let min_len = layout.min_sector_len();
    if sector.len() < min_len {
        return Err(SessionError::Protocol(format!(
            "onboard profile sector length {} is too small to patch (minimum {})",
            sector.len(),
            min_len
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
        sector[layout.report_rate_offset] =
            encode_report_rate_period_ms(hz, layout.profile_format_id)?;
    }

    if let Some(stages) = dpi_stages {
        sector[layout.default_dpi_idx_offset] = stages.default_index;
        if let Some(switched_idx) = stages.switched_index {
            sector[layout.switched_dpi_idx_offset] = switched_idx;
        }
        for (i, slot) in stages.slots.iter().enumerate() {
            let slot_offset = layout.dpi_slots_offset + i * 2;
            let raw = slot.unwrap_or(0x0000);
            sector[slot_offset..slot_offset + 2].copy_from_slice(&raw.to_le_bytes());
        }
    } else if let Some(dpi_value) = dpi {
        let default_dpi_idx = usize::from(sector[layout.default_dpi_idx_offset]);
        if default_dpi_idx >= layout.dpi_slot_count {
            return Err(SessionError::Protocol(format!(
                "default DPI slot index {default_dpi_idx} is out of range (0..{})",
                layout.dpi_slot_count
            )));
        }
        let slot_offset = layout.dpi_slots_offset + default_dpi_idx * 2;
        sector[slot_offset..slot_offset + 2].copy_from_slice(&dpi_value.to_le_bytes());
    }

    let crc = crc16_ccitt(&sector[..payload_len]);
    sector[payload_len..].copy_from_slice(&crc.to_be_bytes());
    Ok(())
}

pub(super) fn write_sector(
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
        let mut padded = [0xFFu8; ONBOARD_CHUNK_SIZE];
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
