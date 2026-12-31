use crate::backend::{HidTransport, TransportError};
use crate::capabilities::{DeviceEvent, DpiStageConfig};
use crate::session::{ButtonInfo, ConfigChange, SessionError};
use crate::vendor::DeviceEventStream;
use crate::vendor::logitech::hidpp::{
    FEATURE_IROOT, HidppCallError, REPORT_LONG, format_hidpp2_error, send_and_receive_checked,
};
use crate::vendor::logitech::inspect::{
    EXT_REPORT_RATES_HZ, FEATURE_ID_ADJUSTABLE_DPI, FEATURE_ID_EXT_REPORT_RATE,
    FEATURE_ID_ONBOARD_PROFILES, FEATURE_ID_REPORT_RATE, parse_dpi_list,
};

/// Supported `0x8100` (`OnboardProfiles`) memory model identifier.
pub(crate) const SUPPORTED_MEMORY_MODEL_ID: u8 = 0x01;

/// Supported `0x8100` (`OnboardProfiles`) profile format identifier (classic layout).
pub(crate) const SUPPORTED_PROFILE_FORMAT_ID: u8 = 0x01;

/// Supported `0x8100` (`OnboardProfiles`) profile format identifier (e.g. G705 / newer mice).
/// Verified on hardware: 255-byte sector (`0x00..=0xFE`), big-endian CRC-16/CCITT at `253..255`.
pub(crate) const PROFILE_FORMAT_ID_V5: u8 = 0x05;

/// Byte offset of the report rate period field in supported profile formats.
pub(crate) const PROFILE_OFFSET_REPORT_RATE: usize = 0x00;

/// Byte offset of the default (active) DPI slot index in supported profile formats.
pub(crate) const PROFILE_OFFSET_DEFAULT_DPI_IDX: usize = 0x01;

/// Byte offset of the switched DPI slot index in supported profile formats.
pub(crate) const PROFILE_OFFSET_SWITCHED_DPI_IDX: usize = 0x02;

/// Starting byte offset of the 5 little-endian `u16` DPI stage slots.
pub(crate) const PROFILE_OFFSET_DPI_SLOTS: usize = 0x03;

/// Number of DPI stage slots stored in supported profile formats.
pub(crate) const PROFILE_DPI_SLOT_COUNT: usize = 5;

/// Starting byte offset of the base button mapping table in `0x8100` profile formats `0x01`/`0x05`.
pub(crate) const PROFILE_OFFSET_BUTTONS: usize = 0x20;

/// Byte width of each button mapping entry in `0x8100` profile formats `0x01`/`0x05`.
pub(crate) const PROFILE_BUTTON_ENTRY_SIZE: usize = 4;

/// Maximum number of entries in the `0x8100` base button mapping table (`0x20..0x60`).
pub(crate) const MAX_ONBOARD_BUTTON_COUNT: usize = 16;

/// Hardware DPI constraints reported by HID++ feature `0x2201` (`AdjustableDPI`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DpiConstraints {
    pub min: Option<u16>,
    pub max: Option<u16>,
    pub step: Option<u16>,
    pub presets: Vec<u16>,
}

/// Declarative binary layout for a Logitech HID++ `0x8100` profile format,
/// keyed by `(memory_model_id, profile_format_id)` instead of device model or PID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProfileLayout {
    memory_model_id: u8,
    profile_format_id: u8,
    report_rate_offset: usize,
    default_dpi_idx_offset: usize,
    switched_dpi_idx_offset: usize,
    dpi_slots_offset: usize,
    dpi_slot_count: usize,
}

impl ProfileLayout {
    const fn min_sector_len(self) -> usize {
        self.dpi_slots_offset + self.dpi_slot_count * 2 + 2
    }
}

const SUPPORTED_LAYOUTS: [ProfileLayout; 2] = [
    ProfileLayout {
        memory_model_id: SUPPORTED_MEMORY_MODEL_ID,
        profile_format_id: SUPPORTED_PROFILE_FORMAT_ID,
        report_rate_offset: PROFILE_OFFSET_REPORT_RATE,
        default_dpi_idx_offset: PROFILE_OFFSET_DEFAULT_DPI_IDX,
        switched_dpi_idx_offset: PROFILE_OFFSET_SWITCHED_DPI_IDX,
        dpi_slots_offset: PROFILE_OFFSET_DPI_SLOTS,
        dpi_slot_count: PROFILE_DPI_SLOT_COUNT,
    },
    ProfileLayout {
        memory_model_id: SUPPORTED_MEMORY_MODEL_ID,
        profile_format_id: PROFILE_FORMAT_ID_V5,
        report_rate_offset: PROFILE_OFFSET_REPORT_RATE,
        default_dpi_idx_offset: PROFILE_OFFSET_DEFAULT_DPI_IDX,
        switched_dpi_idx_offset: PROFILE_OFFSET_SWITCHED_DPI_IDX,
        dpi_slots_offset: PROFILE_OFFSET_DPI_SLOTS,
        dpi_slot_count: PROFILE_DPI_SLOT_COUNT,
    },
];

fn lookup_profile_layout(memory_model_id: u8, profile_format_id: u8) -> Option<ProfileLayout> {
    SUPPORTED_LAYOUTS.iter().copied().find(|layout| {
        layout.memory_model_id == memory_model_id && layout.profile_format_id == profile_format_id
    })
}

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
    button_count: u8,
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
        button_count: reply[9],
        sector_size: u16::from_be_bytes([reply[11], reply[12]]),
    })
}

fn validate_descriptor(desc: &OnboardDescriptor) -> Result<ProfileLayout, SessionError> {
    let layout = lookup_profile_layout(desc.memory_model_id, desc.profile_format_id).ok_or_else(
        || {
            SessionError::Protocol(format!(
                "unsupported onboard profile layout (memory_model_id=0x{:02X}, profile_format_id=0x{:02X})",
                desc.memory_model_id, desc.profile_format_id
            ))
        },
    )?;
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
    Ok(layout)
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

fn resolve_target_slot(
    slot_count: u8,
    active_slot: Option<u8>,
    requested_slot: Option<u8>,
) -> Result<u8, SessionError> {
    if let Some(slot) = requested_slot {
        if slot == 0 || slot > slot_count {
            return Err(SessionError::Protocol(format!(
                "requested onboard profile slot {slot} is out of range (1..={slot_count})"
            )));
        }
        return Ok(slot);
    }
    active_slot.ok_or_else(|| {
        SessionError::Protocol(format!(
            "active onboard profile slot 0 is out of range (1..={slot_count})"
        ))
    })
}

fn read_active_slot(
    transport: &mut dyn HidTransport,
    device_index: u8,
    onboard_idx: u8,
    slot_count: u8,
    allow_zero: bool,
) -> Result<Option<u8>, SessionError> {
    let reply = send_and_receive_checked(transport, device_index, onboard_idx, 0x04, &[])
        .map_err(|err| map_call_error(err, "reading active onboard profile slot"))?;
    let raw_slot = u16::from_be_bytes([reply[4], reply[5]]);
    if raw_slot == 0 && allow_zero {
        return Ok(None);
    }
    if raw_slot == 0 || raw_slot > u16::from(slot_count) {
        return Err(SessionError::Protocol(format!(
            "active onboard profile slot {raw_slot} is out of range (1..={slot_count})"
        )));
    }
    Ok(Some(raw_slot as u8))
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

fn write_runtime_dpi(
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

fn read_sector_range(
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

fn read_dpi_constraints(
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

fn patch_profile_sector(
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

/// Reads the target (or active) HID++ `0x8100` onboard profile sector, patches runtime DPI (or
/// an explicit multi-slot `DpiStageConfig`) and polling rate while preserving all other bytes,
/// recomputes the trailing CRC-16/CCITT checksum, writes the updated sector back to onboard
/// memory, and verifies the write by reading back.
pub(crate) fn save_hidpp_onboard_profile(
    transport: &mut dyn HidTransport,
    device_index: u8,
    requested_slot: Option<u8>,
    dpi_stages: Option<&DpiStageConfig>,
) -> Result<OnboardSaveResult, SessionError> {
    let onboard_idx = resolve_feature_index(transport, device_index, FEATURE_ID_ONBOARD_PROFILES)?
        .ok_or_else(|| {
            SessionError::Protocol(format!(
                "device does not expose HID++ feature 0x{FEATURE_ID_ONBOARD_PROFILES:04X}"
            ))
        })?;

    let desc = read_descriptor(transport, device_index, onboard_idx)?;
    let layout = validate_descriptor(&desc)?;

    let mode = read_mode(transport, device_index, onboard_idx)?;

    if let Some(stages) = dpi_stages {
        let constraints = read_dpi_constraints(transport, device_index)?;
        validate_dpi_stages(stages, &layout, constraints.as_ref())?;
    }

    let active_slot = read_active_slot(
        transport,
        device_index,
        onboard_idx,
        desc.slot_count,
        requested_slot.is_some(),
    )?;
    let slot = resolve_target_slot(desc.slot_count, active_slot, requested_slot)?;

    let dpi = if dpi_stages.is_some() {
        None
    } else {
        read_runtime_dpi(transport, device_index)?
    };
    let polling_rate_hz = read_runtime_polling_rate_hz(transport, device_index)?;

    let sector_id = u16::from(slot);
    let sector_size = usize::from(desc.sector_size);
    let mut sector = read_sector(transport, device_index, onboard_idx, sector_id, sector_size)?;

    patch_profile_sector(&mut sector, &layout, dpi, dpi_stages, polling_rate_hz)?;
    write_sector(transport, device_index, onboard_idx, sector_id, &sector)?;

    // Read back the sector to confirm flash actually persisted the updated bytes.
    let readback = read_sector(transport, device_index, onboard_idx, sector_id, sector_size)?;
    if readback != sector {
        return Err(SessionError::Protocol(format!(
            "onboard Profile {slot} write was not persisted by the device (read-back mismatch)"
        )));
    }

    // Activate the saved DPI value immediately only when saving to the currently active slot.
    if active_slot == Some(slot) {
        let target_runtime_dpi = if let Some(stages) = dpi_stages {
            stages
                .slots
                .get(usize::from(stages.default_index))
                .copied()
                .flatten()
        } else {
            dpi
        };
        if let Some(dpi_value) = target_runtime_dpi {
            write_runtime_dpi(transport, device_index, dpi_value)?;
        }
    }

    let mut notes = Vec::new();
    if mode == MODE_HOST {
        notes.push(HOST_MODE_ADVISORY_NOTE.to_string());
    }

    Ok(OnboardSaveResult { slot, notes })
}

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

/// Parses an unsolicited HID++ 2.0 `0x8100` (`OnboardProfiles`) DPI stage change event.
///
/// Matches long reports (`0x11`) matching `expected_device_index`, `onboard_feature_index`,
/// event ID `1` (upper nibble), and software ID `0` (lower nibble): `0x10`.
pub(crate) fn parse_hidpp_dpi_event(
    report: &[u8],
    expected_device_index: u8,
    onboard_feature_index: u8,
) -> Option<DeviceEvent> {
    if report.len() < 5
        || report[0] != REPORT_LONG
        || report[1] != expected_device_index
        || report[2] != onboard_feature_index
        || report[3] != 0x10
    {
        return None;
    }
    Some(DeviceEvent::DpiStageChanged {
        slot_index: report[4],
    })
}

/// Read-only event stream listening for HID++ 2.0 `0x8100` DPI stage notifications.
pub(crate) struct HidppEventStream {
    transport: Box<dyn HidTransport>,
    device_index: u8,
    onboard_feature_index: u8,
}

impl HidppEventStream {
    pub(crate) fn open(
        mut transport: Box<dyn HidTransport>,
        device_index: u8,
        device_id: &str,
    ) -> Result<Self, SessionError> {
        let Some(onboard_feature_index) = resolve_feature_index(
            transport.as_mut(),
            device_index,
            FEATURE_ID_ONBOARD_PROFILES,
        )?
        else {
            return Err(SessionError::UnsupportedDevice {
                id: device_id.to_string(),
            });
        };
        Ok(Self {
            transport,
            device_index,
            onboard_feature_index,
        })
    }
}

impl DeviceEventStream for HidppEventStream {
    fn next_event(&mut self, timeout_ms: i32) -> Result<Option<DeviceEvent>, SessionError> {
        let mut buf = [0u8; 64];
        match self.transport.read_timeout(&mut buf, timeout_ms) {
            Ok(len) => {
                let slice = &buf[..len.min(buf.len())];
                Ok(parse_hidpp_dpi_event(
                    slice,
                    self.device_index,
                    self.onboard_feature_index,
                ))
            }
            Err(TransportError::Timeout) => Ok(None),
            Err(err) => Err(SessionError::Transport(err)),
        }
    }
}

#[cfg(test)]
mod tests;
