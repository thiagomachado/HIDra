use std::io::{BufRead, Write};

use hidra_core::capabilities::{
    DeviceCapability, InspectedDevice, LightingTelemetry, ProfileMode, RgbColor,
};
use hidra_ipc::HidraService;

use crate::cli::{ButtonCommands, Commands, LightingCommands, ProfileCommands};
use crate::format;

pub(crate) fn command_requires_backup_store(command: &Commands) -> bool {
    !matches!(
        command,
        Commands::List { .. }
            | Commands::Inspect { .. }
            | Commands::Button {
                command: ButtonCommands::List { .. }
            }
            | Commands::Lighting {
                command: LightingCommands::Get { .. }
            }
            | Commands::Profile {
                command: ProfileCommands::Save { .. }
            }
    )
}

pub(crate) fn require_lighting_capability(
    service: &dyn HidraService,
    target: &str,
) -> Result<(String, Option<LightingTelemetry>), String> {
    let inspection = service
        .inspect(target)
        .map_err(|err| format::format_ipc_error(&err))?;
    let device_id = match inspection.device {
        InspectedDevice::Hid(dev) => dev.id,
        InspectedDevice::NonHid(dev) => dev.id,
    };
    if !inspection
        .capabilities
        .contains(&DeviceCapability::Lighting)
    {
        return Err(format!(
            "Device '{device_id}' does not support lighting configuration"
        ));
    }
    Ok((device_id, inspection.telemetry.lighting))
}

pub(crate) fn parse_hex_color_flag(flag: &str, raw: &str) -> Result<RgbColor, String> {
    RgbColor::from_hex(raw)
        .ok_or_else(|| format!("Invalid hex color '{raw}' for {flag}; expected #RRGGBB"))
}

const HOST_MODE_SAVE_NOTE: &str = "Note: Device is currently in Host mode. Saving writes current runtime settings to onboard flash, which will take effect after switching back to Onboard mode.";
pub(crate) const SAVE_CONFIRMATION_REFUSED: &str =
    "Refusing to overwrite onboard memory without confirmation; re-run with --yes";

pub(crate) fn confirm_onboard_save(
    slot: Option<u8>,
    mode: Option<ProfileMode>,
    is_terminal: bool,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> Result<bool, String> {
    if !is_terminal {
        return Err(SAVE_CONFIRMATION_REFUSED.to_string());
    }
    if mode == Some(ProfileMode::Host) {
        writeln!(writer, "{HOST_MODE_SAVE_NOTE}").map_err(|err| format!("I/O error: {err}"))?;
    }
    let prompt = match slot {
        Some(slot) => format!("Overwrite onboard Profile {slot}? [y/N]: "),
        None => "Overwrite active onboard profile slot? [y/N]: ".to_string(),
    };
    write!(writer, "{prompt}").map_err(|err| format!("I/O error: {err}"))?;
    writer.flush().map_err(|err| format!("I/O error: {err}"))?;
    let mut line = String::new();
    reader
        .read_line(&mut line)
        .map_err(|err| format!("I/O error: {err}"))?;
    let answer = line.trim().to_ascii_lowercase();
    Ok(matches!(answer.as_str(), "y" | "yes"))
}

pub(crate) fn parse_dpi_slots(spec: &str) -> Result<Vec<Option<u16>>, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err("DPI slots list cannot be empty".to_string());
    }
    let mut slots = Vec::new();
    for raw in trimmed.split(',') {
        let token = raw.trim();
        if token.is_empty() {
            return Err(format!("Empty entry in --dpi-slots list: '{spec}'"));
        }
        if token.eq_ignore_ascii_case("off") || token == "-" {
            slots.push(None);
        } else {
            let value = token.parse::<u16>().map_err(|_| {
                format!(
                    "Invalid DPI slot value '{token}'; expected a positive integer, 'off', or '-'"
                )
            })?;
            if value == 0 || value == u16::MAX {
                return Err(format!(
                    "DPI slot value {value} is reserved and cannot be used"
                ));
            }
            slots.push(Some(value));
        }
    }
    if slots.iter().all(Option::is_none) {
        return Err("At least one DPI slot must be enabled".to_string());
    }
    Ok(slots)
}

pub(crate) fn resolve_1based_slot_index(
    flag: &str,
    slot_1based: u8,
    slots: &[Option<u16>],
) -> Result<u8, String> {
    if slot_1based == 0 {
        return Err(format!("{flag} must be a 1-based slot index (>= 1), got 0"));
    }
    let idx = (slot_1based - 1) as usize;
    if idx >= slots.len() {
        return Err(format!(
            "{flag} {slot_1based} is out of range for {} DPI slots",
            slots.len()
        ));
    }
    if slots[idx].is_none() {
        return Err(format!(
            "{flag} {slot_1based} references a disabled DPI slot"
        ));
    }
    Ok(idx as u8)
}
