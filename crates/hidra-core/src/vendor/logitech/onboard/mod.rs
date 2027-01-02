mod buttons;
mod dpi;
mod sector;

use crate::backend::{HidTransport, TransportError};
use crate::capabilities::{DeviceEvent, DpiStageConfig};
use crate::session::SessionError;
use crate::vendor::DeviceEventStream;
use crate::vendor::logitech::hidpp::{
    REPORT_LONG, map_call_error, resolve_feature_index, send_and_receive_checked,
};
use crate::vendor::logitech::inspect::{
    EXT_REPORT_RATES_HZ, FEATURE_ID_EXT_REPORT_RATE, FEATURE_ID_ONBOARD_PROFILES,
    FEATURE_ID_REPORT_RATE,
};

pub(crate) use self::buttons::{
    apply_onboard_button_changes, descriptor_supports_button_mapping, has_onboard_button_mapping,
    read_onboard_buttons,
};
#[cfg(test)]
pub(crate) use self::buttons::{parse_onboard_buttons, patch_onboard_buttons};
#[cfg(test)]
pub(crate) use self::dpi::DpiConstraints;
use self::dpi::{read_dpi_constraints, read_runtime_dpi, write_runtime_dpi};
pub(crate) use self::dpi::{read_onboard_dpi_stages, validate_dpi_stages};
#[cfg(test)]
pub(crate) use self::sector::crc16_ccitt;
use self::sector::{patch_profile_sector, read_sector, write_sector};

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

/// Declarative binary layout for a Logitech HID++ `0x8100` profile format,
/// keyed by `(memory_model_id, profile_format_id)` instead of device model or PID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProfileLayout {
    pub(super) memory_model_id: u8,
    pub(super) profile_format_id: u8,
    pub(super) report_rate_offset: usize,
    pub(super) default_dpi_idx_offset: usize,
    pub(super) switched_dpi_idx_offset: usize,
    pub(super) dpi_slots_offset: usize,
    pub(super) dpi_slot_count: usize,
}

impl ProfileLayout {
    pub(super) const fn min_sector_len(self) -> usize {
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

pub(super) fn lookup_profile_layout(
    memory_model_id: u8,
    profile_format_id: u8,
) -> Option<ProfileLayout> {
    SUPPORTED_LAYOUTS.iter().copied().find(|layout| {
        layout.memory_model_id == memory_model_id && layout.profile_format_id == profile_format_id
    })
}

pub(super) const ONBOARD_CHUNK_SIZE: usize = 16;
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
pub(super) struct OnboardDescriptor {
    pub(super) memory_model_id: u8,
    pub(super) profile_format_id: u8,
    pub(super) slot_count: u8,
    pub(super) button_count: u8,
    pub(super) sector_size: u16,
}

pub(super) fn read_descriptor(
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

pub(super) fn validate_descriptor(desc: &OnboardDescriptor) -> Result<ProfileLayout, SessionError> {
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

pub(super) fn read_active_slot(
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
