mod format;
#[cfg(test)]
mod test_support;

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
#[cfg(test)]
use hidra_core::backend::{HidBackend, NonHidBackend};
use hidra_core::backup::{BackupStore, FsBackupStore, RestoreSource};
use hidra_core::capabilities::{
    DeviceCapability, DpiStageConfig, InspectedDevice, LightingEffect, LightingTelemetry,
    ProfileMode, RgbColor,
};
use hidra_core::device_config::{DeviceConfigStore, FsDeviceConfigStore};
use hidra_core::session::{BackupListReport, ConfigChange, RestoreReport, resolve_button_spec};
#[cfg(test)]
use hidra_ipc::LocalHidraServiceRef;
use hidra_ipc::{CommitError, HidraService, IpcError};

#[derive(Debug, Parser)]
#[command(
    name = "hidra",
    about = "Lightweight peripheral configurator and HID inspector"
)]
struct Cli {
    #[arg(
        long,
        global = true,
        help = "Bypass hidrad and access HID devices directly"
    )]
    direct: bool,
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    #[command(about = "List connected HID and read-only non-HID devices")]
    List {
        #[arg(long, help = "Output devices as JSON")]
        json: bool,
        #[arg(
            short,
            long,
            help = "Show protocol version, slot, device path, and diagnostic notes"
        )]
        verbose: bool,
    },
    #[command(about = "Inspect capabilities and read-only telemetry for a device")]
    Inspect {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(long, help = "Output device inspection as JSON")]
        json: bool,
    },
    #[command(about = "Configure device DPI")]
    Dpi {
        #[command(subcommand)]
        command: DpiCommands,
    },
    #[command(about = "Configure device polling rate")]
    Rate {
        #[command(subcommand)]
        command: RateCommands,
    },
    #[command(about = "Manage onboard and host profiles")]
    Profile {
        #[command(subcommand)]
        command: ProfileCommands,
    },
    #[command(about = "Inspect and remap device buttons")]
    Button {
        #[command(subcommand)]
        command: ButtonCommands,
    },
    #[command(about = "Configure device lighting")]
    Lighting {
        #[command(subcommand)]
        command: LightingCommands,
    },
    #[command(about = "Manage saved configuration backups")]
    Config {
        #[command(subcommand)]
        command: ConfigCommands,
    },
}

#[derive(Debug, Subcommand)]
enum DpiCommands {
    #[command(about = "Set active sensor DPI")]
    Set {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(help = "Target DPI value")]
        dpi: u16,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum RateCommands {
    #[command(about = "Set polling rate in Hz")]
    Set {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(help = "Polling rate in Hz")]
        hz: u16,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum CliProfileMode {
    Onboard,
    Host,
}

impl From<CliProfileMode> for ProfileMode {
    fn from(mode: CliProfileMode) -> Self {
        match mode {
            CliProfileMode::Onboard => ProfileMode::Onboard,
            CliProfileMode::Host => ProfileMode::Host,
        }
    }
}

#[derive(Debug, Subcommand)]
enum ProfileCommands {
    #[command(about = "Switch active onboard profile slot")]
    Switch {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(help = "1-based profile slot number")]
        slot: u8,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
    #[command(about = "Switch between onboard and host profile mode")]
    Mode {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(value_enum, help = "Target profile mode")]
        mode: CliProfileMode,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
    #[command(about = "Overwrite an onboard memory profile slot with current runtime settings")]
    Save {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(
            long,
            help = "1-based onboard profile slot to overwrite (defaults to active slot)"
        )]
        slot: Option<u8>,
        #[arg(
            long,
            value_name = "LIST",
            help = "Comma-separated DPI stage values (e.g. 400,800,1600,3200,off)"
        )]
        dpi_slots: Option<String>,
        #[arg(long, value_name = "N", help = "1-based default DPI stage index")]
        default_dpi_slot: Option<u8>,
        #[arg(
            long,
            value_name = "N",
            help = "1-based switched/DPI-shift stage index"
        )]
        switched_dpi_slot: Option<u8>,
        #[arg(short, long, help = "Skip interactive confirmation prompt")]
        yes: bool,
        #[arg(long, help = "Output save report as JSON")]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ButtonCommands {
    #[command(about = "List device buttons and current remappings")]
    List {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(long, help = "Output button list as JSON")]
        json: bool,
    },
    #[command(about = "Remap a button to another control")]
    Map {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(help = "Source button name or CID (hex/decimal)")]
        from: String,
        #[arg(help = "Target button name or CID (hex/decimal)")]
        to: String,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
    #[command(about = "Reset a button to its default action")]
    Reset {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(help = "Button name or CID (hex/decimal)")]
        button: String,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum CliLightingEffect {
    Static,
    Breathing,
    Wave,
    Spectrum,
    Reactive,
}

impl From<CliLightingEffect> for LightingEffect {
    fn from(effect: CliLightingEffect) -> Self {
        match effect {
            CliLightingEffect::Static => LightingEffect::Static,
            CliLightingEffect::Breathing => LightingEffect::Breathing,
            CliLightingEffect::Wave => LightingEffect::Wave,
            CliLightingEffect::Spectrum => LightingEffect::Spectrum,
            CliLightingEffect::Reactive => LightingEffect::Reactive,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum CliToggle {
    On,
    Off,
}

impl CliToggle {
    fn is_enabled(self) -> bool {
        matches!(self, CliToggle::On)
    }
}

#[derive(Debug, Subcommand)]
enum LightingCommands {
    #[command(about = "Show current device lighting state")]
    Get {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(long, help = "Output lighting state as JSON")]
        json: bool,
    },
    #[command(about = "Turn device lighting on")]
    On {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
    #[command(about = "Turn device lighting off")]
    Off {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(
            long,
            value_name = "N",
            help = "Target zone index (defaults to all zones)"
        )]
        zone: Option<u8>,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
    #[command(about = "Configure lighting effect, color, brightness, and speed")]
    Set {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(long, value_enum, help = "Lighting effect")]
        effect: CliLightingEffect,
        #[arg(
            long,
            value_name = "N",
            help = "Target zone index (defaults to all zones)"
        )]
        zone: Option<u8>,
        #[arg(long, value_name = "HEX", help = "Primary RGB color as #RRGGBB")]
        color: Option<String>,
        #[arg(long, value_name = "HEX", help = "Secondary RGB color as #RRGGBB")]
        secondary_color: Option<String>,
        #[arg(
            long,
            value_name = "PCT",
            value_parser = clap::value_parser!(u8).range(5..=100),
            help = "Brightness percentage (5-100)"
        )]
        brightness: Option<u8>,
        #[arg(
            long,
            value_name = "PCT",
            value_parser = clap::value_parser!(u8).range(10..=100),
            help = "Animation speed percentage (10-100)"
        )]
        speed: Option<u8>,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
    #[command(about = "Enable or disable lighting sleep on idle")]
    SleepOnIdle {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(value_enum, help = "Turn sleep on idle on or off")]
        state: CliToggle,
        #[arg(long, help = "Output commit report as JSON")]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigCommands {
    #[command(about = "List saved configuration backups for a device")]
    Backups {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(long, help = "Output backup list as JSON")]
        json: bool,
    },
    #[command(about = "Restore a device configuration from a saved backup")]
    Restore {
        #[arg(help = "Device ID, device path, or path:slot")]
        target: String,
        #[arg(
            long,
            value_name = "PATH",
            conflicts_with = "baseline",
            help = "Path to a specific backup file (defaults to latest)"
        )]
        backup: Option<PathBuf>,
        #[arg(
            long,
            conflicts_with = "backup",
            help = "Restore the original baseline backup captured before the first HIDra write"
        )]
        baseline: bool,
        #[arg(long, help = "Output restore report as JSON")]
        json: bool,
    },
}

fn command_requires_backup_store(command: &Commands) -> bool {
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

fn require_lighting_capability(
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

fn parse_hex_color_flag(flag: &str, raw: &str) -> Result<RgbColor, String> {
    RgbColor::from_hex(raw)
        .ok_or_else(|| format!("Invalid hex color '{raw}' for {flag}; expected #RRGGBB"))
}

const HOST_MODE_SAVE_NOTE: &str = "Note: Device is currently in Host mode. Saving writes current runtime settings to onboard flash, which will take effect after switching back to Onboard mode.";
const SAVE_CONFIRMATION_REFUSED: &str =
    "Refusing to overwrite onboard memory without confirmation; re-run with --yes";

fn confirm_onboard_save(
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

struct ProfileSaveOptions {
    slot: Option<u8>,
    dpi_slots: Option<String>,
    default_dpi_slot: Option<u8>,
    switched_dpi_slot: Option<u8>,
    yes: bool,
    json: bool,
}

fn parse_dpi_slots(spec: &str) -> Result<Vec<Option<u16>>, String> {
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

fn resolve_1based_slot_index(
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

fn run_profile_save(
    target: &str,
    opts: ProfileSaveOptions,
    service: &dyn HidraService,
    is_terminal: bool,
    reader: &mut dyn BufRead,
    writer: &mut dyn Write,
) -> Result<String, String> {
    if !opts.yes && (opts.json || !is_terminal) {
        return Err(SAVE_CONFIRMATION_REFUSED.to_string());
    }

    let needs_index_patch = opts.dpi_slots.is_none()
        && (opts.default_dpi_slot.is_some() || opts.switched_dpi_slot.is_some());
    let inspection = if !opts.yes || needs_index_patch {
        Some(
            service
                .inspect(target)
                .map_err(|err| format::format_ipc_error(&err))?,
        )
    } else {
        None
    };

    let dpi_stages = if let Some(spec) = opts.dpi_slots.as_deref() {
        let slots = parse_dpi_slots(spec)?;
        let default_index = match opts.default_dpi_slot {
            Some(s) => resolve_1based_slot_index("--default-dpi-slot", s, &slots)?,
            None => slots
                .iter()
                .position(Option::is_some)
                .ok_or_else(|| "At least one DPI slot must be enabled".to_string())?
                as u8,
        };
        let switched_index = match opts.switched_dpi_slot {
            Some(s) => Some(resolve_1based_slot_index("--switched-dpi-slot", s, &slots)?),
            None => None,
        };
        Some(DpiStageConfig {
            slots,
            default_index,
            switched_index,
            has_cycle_control: false,
            has_shift_control: false,
        })
    } else if needs_index_patch {
        let insp = inspection
            .as_ref()
            .expect("inspection fetched when needs_index_patch is true");
        let active_slot = insp.telemetry.profile.as_ref().and_then(|p| p.active_slot);
        if let Some(requested_slot) = opts.slot
            && active_slot != Some(requested_slot)
        {
            let active_desc = active_slot.map_or_else(|| "unknown".to_string(), |s| s.to_string());
            return Err(format!(
                "Cannot update DPI slot indices for non-active slot {requested_slot} (active slot is {active_desc}) without --dpi-slots; pass --dpi-slots explicitly to avoid overwriting slot {requested_slot} with the active slot's stages"
            ));
        }
        let mut stages = insp
            .telemetry
            .dpi
            .as_ref()
            .and_then(|d| d.stages.clone())
            .ok_or_else(|| {
                "Device does not report multi-slot DPI stages; pass --dpi-slots explicitly"
                    .to_string()
            })?;
        if let Some(s) = opts.default_dpi_slot {
            stages.default_index =
                resolve_1based_slot_index("--default-dpi-slot", s, &stages.slots)?;
        }
        if let Some(s) = opts.switched_dpi_slot {
            stages.switched_index = Some(resolve_1based_slot_index(
                "--switched-dpi-slot",
                s,
                &stages.slots,
            )?);
        }
        Some(stages)
    } else {
        None
    };

    let (save_target, resolved_slot) = if !opts.yes {
        let insp = inspection
            .as_ref()
            .expect("inspection fetched when !opts.yes");
        let display_slot = opts
            .slot
            .or_else(|| insp.telemetry.profile.as_ref().and_then(|p| p.active_slot));
        let mode = insp.telemetry.profile.as_ref().and_then(|p| p.mode);
        let confirmed = confirm_onboard_save(display_slot, mode, is_terminal, reader, writer)?;
        if !confirmed {
            return Ok("Cancelled; onboard memory was not modified.\n".to_string());
        }
        let dev_id = match &insp.device {
            InspectedDevice::Hid(dev) => dev.id.clone(),
            InspectedDevice::NonHid(dev) => dev.id.clone(),
        };
        (dev_id, display_slot)
    } else {
        (target.to_string(), opts.slot)
    };

    let outcome = service
        .save_to_onboard(&save_target, resolved_slot, dpi_stages.as_ref())
        .map_err(|err| format::format_ipc_error(&err))?;
    if opts.json {
        format::format_onboard_saved_json(&outcome)
            .map_err(|err| format!("Failed to serialize onboard save report as JSON: {err}"))
    } else {
        Ok(format::format_onboard_saved(&outcome))
    }
}

fn run_commit_command(
    target: &str,
    changes: &[ConfigChange],
    json: bool,
    service: &dyn HidraService,
    backup_store: Option<&dyn BackupStore>,
) -> Result<String, String> {
    let store = backup_store.ok_or_else(|| "Backup store is unavailable".to_string())?;
    let report = hidra_ipc::commit_device_changes(service, store, target, changes).map_err(
        |err| match err {
            CommitError::Ipc(err) => format::format_ipc_error(&err),
            CommitError::Backup(err) => err.to_string(),
        },
    )?;
    if json {
        format::format_commit_report_json(&report)
            .map_err(|err| format!("Failed to serialize commit report as JSON: {err}"))
    } else {
        Ok(format::format_commit_report(&report))
    }
}

fn run_with_service(
    cli: Cli,
    service: &dyn HidraService,
    backup_store: Option<&dyn BackupStore>,
    device_config_store: Option<&dyn DeviceConfigStore>,
) -> Result<String, String> {
    match cli.command {
        Commands::List { json, verbose } => {
            let initial_config = device_config_store.and_then(|store| store.load().ok().flatten());
            let outcome = service
                .discover(initial_config)
                .map_err(|err| format::format_ipc_error(&err))?;
            if let (Some(store), Some(updated)) = (device_config_store, outcome.updated_config) {
                let _ = store.save(&updated);
            }
            if json {
                format::format_json(&outcome.result)
                    .map_err(|err| format!("Failed to serialize device list as JSON: {err}"))
            } else {
                Ok(format::format_table(&outcome.result, verbose))
            }
        }
        Commands::Inspect { target, json } => {
            let inspection = service
                .inspect(&target)
                .map_err(|err| format::format_ipc_error(&err))?;
            if json {
                format::format_inspection_json(&inspection)
                    .map_err(|err| format!("Failed to serialize device inspection as JSON: {err}"))
            } else {
                Ok(format::format_inspection(&inspection))
            }
        }
        Commands::Button {
            command: ButtonCommands::List { target, json },
        } => {
            let report = service
                .list_buttons(&target)
                .map_err(|err| format::format_ipc_error(&err))?;
            if json {
                format::format_button_list_json(&report)
                    .map_err(|err| format!("Failed to serialize button list as JSON: {err}"))
            } else {
                Ok(format::format_button_list(&report))
            }
        }
        Commands::Dpi {
            command: DpiCommands::Set { target, dpi, json },
        } => run_commit_command(
            &target,
            &[ConfigChange::SetDpi { dpi }],
            json,
            service,
            backup_store,
        ),
        Commands::Rate {
            command: RateCommands::Set { target, hz, json },
        } => run_commit_command(
            &target,
            &[ConfigChange::SetPollingRate { hz }],
            json,
            service,
            backup_store,
        ),
        Commands::Profile {
            command: ProfileCommands::Switch { target, slot, json },
        } => run_commit_command(
            &target,
            &[ConfigChange::SwitchProfileSlot { slot }],
            json,
            service,
            backup_store,
        ),
        Commands::Profile {
            command: ProfileCommands::Mode { target, mode, json },
        } => run_commit_command(
            &target,
            &[ConfigChange::SetProfileMode { mode: mode.into() }],
            json,
            service,
            backup_store,
        ),
        Commands::Profile {
            command:
                ProfileCommands::Save {
                    target,
                    slot,
                    dpi_slots,
                    default_dpi_slot,
                    switched_dpi_slot,
                    yes,
                    json,
                },
        } => {
            let stdin = io::stdin();
            let is_terminal = stdin.is_terminal();
            let mut reader = stdin.lock();
            let mut writer = io::stderr();
            run_profile_save(
                &target,
                ProfileSaveOptions {
                    slot,
                    dpi_slots,
                    default_dpi_slot,
                    switched_dpi_slot,
                    yes,
                    json,
                },
                service,
                is_terminal,
                &mut reader,
                &mut writer,
            )
        }
        Commands::Button {
            command:
                ButtonCommands::Map {
                    target,
                    from,
                    to,
                    json,
                },
        } => {
            let button_report = service
                .list_buttons(&target)
                .map_err(|err| format::format_ipc_error(&err))?;
            let source_cid = resolve_button_spec(&from, &button_report.buttons)
                .map_err(|err| format::format_session_error(&err))?;
            let target_cid = resolve_button_spec(&to, &button_report.buttons)
                .map_err(|err| format::format_session_error(&err))?;
            run_commit_command(
                &button_report.device_id,
                &[ConfigChange::RemapButton {
                    source_cid,
                    target_cid,
                }],
                json,
                service,
                backup_store,
            )
        }
        Commands::Button {
            command:
                ButtonCommands::Reset {
                    target,
                    button,
                    json,
                },
        } => {
            let button_report = service
                .list_buttons(&target)
                .map_err(|err| format::format_ipc_error(&err))?;
            let source_cid = resolve_button_spec(&button, &button_report.buttons)
                .map_err(|err| format::format_session_error(&err))?;
            run_commit_command(
                &button_report.device_id,
                &[ConfigChange::ResetButton { source_cid }],
                json,
                service,
                backup_store,
            )
        }
        Commands::Lighting {
            command: LightingCommands::Get { target, json },
        } => {
            let (device_id, lighting) = require_lighting_capability(service, &target)?;
            let lighting = lighting.ok_or_else(|| {
                format!("Device '{device_id}' did not report lighting telemetry")
            })?;
            if json {
                format::format_lighting_report_json(&device_id, &lighting)
                    .map_err(|err| format!("Failed to serialize lighting report as JSON: {err}"))
            } else {
                Ok(format::format_lighting_report(&device_id, &lighting))
            }
        }
        Commands::Lighting {
            command: LightingCommands::On { target, json },
        } => {
            let (device_id, lighting) = require_lighting_capability(service, &target)?;
            let (effect, primary_color, secondary_color, brightness, speed) = lighting
                .as_ref()
                .and_then(|l| l.states.first())
                .filter(|s| s.effect != LightingEffect::Off)
                .map(|s| {
                    (
                        s.effect,
                        s.primary_color,
                        s.secondary_color,
                        s.brightness,
                        s.speed,
                    )
                })
                .unwrap_or_else(|| {
                    let fallback = lighting
                        .as_ref()
                        .and_then(|l| l.zones.first())
                        .and_then(|z| {
                            z.supported_effects
                                .iter()
                                .copied()
                                .find(|e| *e != LightingEffect::Off)
                        })
                        .unwrap_or(LightingEffect::Static);
                    (fallback, None, None, None, None)
                });
            run_commit_command(
                &device_id,
                &[ConfigChange::SetLighting {
                    zone_index: None,
                    enabled: true,
                    effect,
                    primary_color,
                    secondary_color,
                    brightness,
                    speed,
                }],
                json,
                service,
                backup_store,
            )
        }
        Commands::Lighting {
            command:
                LightingCommands::Off {
                    target,
                    zone,
                    json,
                },
        } => {
            let (device_id, _lighting) = require_lighting_capability(service, &target)?;
            run_commit_command(
                &device_id,
                &[ConfigChange::SetLighting {
                    zone_index: zone,
                    enabled: false,
                    effect: LightingEffect::Off,
                    primary_color: None,
                    secondary_color: None,
                    brightness: None,
                    speed: None,
                }],
                json,
                service,
                backup_store,
            )
        }
        Commands::Lighting {
            command:
                LightingCommands::Set {
                    target,
                    effect,
                    zone,
                    color,
                    secondary_color,
                    brightness,
                    speed,
                    json,
                },
        } => {
            let primary_color = color
                .as_deref()
                .map(|raw| parse_hex_color_flag("--color", raw))
                .transpose()?;
            let secondary_color = secondary_color
                .as_deref()
                .map(|raw| parse_hex_color_flag("--secondary-color", raw))
                .transpose()?;
            let (device_id, _lighting) = require_lighting_capability(service, &target)?;
            run_commit_command(
                &device_id,
                &[ConfigChange::SetLighting {
                    zone_index: zone,
                    enabled: true,
                    effect: effect.into(),
                    primary_color,
                    secondary_color,
                    brightness,
                    speed,
                }],
                json,
                service,
                backup_store,
            )
        }
        Commands::Lighting {
            command:
                LightingCommands::SleepOnIdle {
                    target,
                    state,
                    json,
                },
        } => {
            let (device_id, _lighting) = require_lighting_capability(service, &target)?;
            run_commit_command(
                &device_id,
                &[ConfigChange::SetLightingSleepOnIdle {
                    enabled: state.is_enabled(),
                }],
                json,
                service,
                backup_store,
            )
        }
        Commands::Config {
            command: ConfigCommands::Backups { target, json },
        } => {
            let store = backup_store.ok_or_else(|| "Backup store is unavailable".to_string())?;
            let trimmed = target.trim();
            if trimmed.is_empty() {
                return Err(format::format_ipc_error(&IpcError::NotFound {
                    target: String::new(),
                }));
            }
            let device_id = match service.inspect(trimmed) {
                Ok(inspection) => match inspection.device {
                    InspectedDevice::Hid(dev) => dev.id,
                    InspectedDevice::NonHid(dev) => dev.id,
                },
                Err(IpcError::NotFound { .. }) => {
                    if matches!(trimmed, "." | "..") {
                        return Err(format::format_ipc_error(&IpcError::NotFound {
                            target: trimmed.to_string(),
                        }));
                    }
                    trimmed.to_string()
                }
                Err(err) => return Err(format::format_ipc_error(&err)),
            };
            let backups = store.list(&device_id).map_err(|err| err.to_string())?;
            let report = BackupListReport { device_id, backups };
            if json {
                format::format_backup_list_json(&report)
                    .map_err(|err| format!("Failed to serialize backup list as JSON: {err}"))
            } else {
                Ok(format::format_backup_list(&report))
            }
        }
        Commands::Config {
            command:
                ConfigCommands::Restore {
                    target,
                    backup,
                    baseline,
                    json,
                },
        } => {
            let store = backup_store.ok_or_else(|| "Backup store is unavailable".to_string())?;
            let source = match (backup.as_deref(), baseline) {
                (Some(path), false) => RestoreSource::Path(path),
                (None, true) => RestoreSource::Baseline,
                (None, false) => RestoreSource::Latest,
                (Some(_), true) => unreachable!("clap enforces --backup conflicts with --baseline"),
            };
            let current = service
                .capture_snapshot(&target, None)
                .map_err(|err| format::format_ipc_error(&err))?;
            let (restored_from, snapshot) = match source {
                RestoreSource::Path(path) => (
                    path.to_path_buf(),
                    store.load(path).map_err(|err| err.to_string())?,
                ),
                RestoreSource::Baseline => {
                    let entry = store
                        .baseline(&current.device_id)
                        .map_err(|err| err.to_string())?;
                    let loaded = store.load(&entry.path).map_err(|err| err.to_string())?;
                    (entry.path, loaded)
                }
                RestoreSource::Latest => {
                    let entry = store
                        .latest(&current.device_id)
                        .map_err(|err| err.to_string())?;
                    let loaded = store.load(&entry.path).map_err(|err| err.to_string())?;
                    (entry.path, loaded)
                }
            };
            if snapshot.vendor_id != current.snapshot.vendor_id
                || snapshot.product_id != current.snapshot.product_id
            {
                return Err(format::format_ipc_error(&IpcError::BackupDeviceMismatch {
                    backup_vid: snapshot.vendor_id,
                    backup_pid: snapshot.product_id,
                    device_vid: current.snapshot.vendor_id,
                    device_pid: current.snapshot.product_id,
                }));
            }
            let safety_backup_path = store
                .save(&current.snapshot)
                .map_err(|err| err.to_string())?;
            let outcome = service
                .restore_snapshot(&current.device_id, &snapshot)
                .map_err(|err| format::format_ipc_error(&err))?;
            let report = RestoreReport {
                device_id: outcome.device_id,
                restored_from,
                safety_backup_path,
                notes: outcome.notes,
            };
            if json {
                format::format_restore_report_json(&report)
                    .map_err(|err| format!("Failed to serialize restore report as JSON: {err}"))
            } else {
                Ok(format::format_restore_report(&report))
            }
        }
    }
}

#[cfg(test)]
fn run_with_backends_impl(
    cli: Cli,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    backup_store: Option<&dyn BackupStore>,
    device_config_store: Option<&dyn DeviceConfigStore>,
) -> Result<String, String> {
    let service = LocalHidraServiceRef::new(hid_backend, non_hid_backend);
    run_with_service(cli, &service, backup_store, device_config_store)
}

#[cfg(test)]
fn run_with_backends_and_store(
    cli: Cli,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    backup_store: &dyn BackupStore,
) -> Result<String, String> {
    run_with_backends_impl(cli, hid_backend, non_hid_backend, Some(backup_store), None)
}

#[cfg(test)]
fn run_with_backends_and_device_config(
    cli: Cli,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    device_config_store: &dyn DeviceConfigStore,
) -> Result<String, String> {
    run_with_backends_impl(
        cli,
        hid_backend,
        non_hid_backend,
        None,
        Some(device_config_store),
    )
}

#[cfg(test)]
fn run_with_backends(
    cli: Cli,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
) -> Result<String, String> {
    if command_requires_backup_store(&cli.command) {
        let backup_store = FsBackupStore::open_default().map_err(|err| err.to_string())?;
        run_with_backends_and_store(cli, hid_backend, non_hid_backend, &backup_store)
    } else {
        run_with_backends_impl(cli, hid_backend, non_hid_backend, None, None)
    }
}

fn run(cli: Cli) -> Result<String, String> {
    let service =
        hidra_ipc::resolve_service(cli.direct).map_err(|err| format::format_ipc_error(&err))?;
    if command_requires_backup_store(&cli.command) {
        let backup_store = FsBackupStore::open_default().map_err(|err| err.to_string())?;
        run_with_service(cli, service.as_ref(), Some(&backup_store), None)
    } else {
        let device_config_store = FsDeviceConfigStore::open_default().ok();
        run_with_service(
            cli,
            service.as_ref(),
            None,
            device_config_store
                .as_ref()
                .map(|store| store as &dyn DeviceConfigStore),
        )
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(cli) {
        Ok(output) => {
            if output.ends_with('\n') {
                print!("{output}");
            } else {
                println!("{output}");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("Error: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
