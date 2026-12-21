mod format;
#[cfg(test)]
mod test_support;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use hidra_core::backend::{HidBackend, HidapiBackend, NonHidBackend, default_non_hid_backend};
use hidra_core::backup::{BackupStore, FsBackupStore, RestoreSource};
use hidra_core::capabilities::ProfileMode;
use hidra_core::device_config::{DeviceConfigStore, FsDeviceConfigStore};
use hidra_core::session::{
    ConfigChange, list_device_backups_with, list_device_buttons_with, resolve_button_spec,
    restore_device_config_with, run_device_changes_with,
};
use hidra_core::vendor::VendorRegistry;

#[derive(Debug, Parser)]
#[command(
    name = "hidra",
    about = "Lightweight peripheral configurator and HID inspector"
)]
struct Cli {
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
    )
}

fn run_commit_command(
    target: &str,
    changes: &[ConfigChange],
    json: bool,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    registry: &VendorRegistry,
    backup_store: Option<&dyn BackupStore>,
) -> Result<String, String> {
    let store = backup_store.ok_or_else(|| "Backup store is unavailable".to_string())?;
    let report = run_device_changes_with(
        target,
        changes,
        hid_backend,
        non_hid_backend,
        registry,
        store,
    )
    .map_err(|err| format::format_session_error(&err))?;
    if json {
        format::format_commit_report_json(&report)
            .map_err(|err| format!("Failed to serialize commit report as JSON: {err}"))
    } else {
        Ok(format::format_commit_report(&report))
    }
}

fn run_with_backends_impl(
    cli: Cli,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    backup_store: Option<&dyn BackupStore>,
    device_config_store: Option<&dyn DeviceConfigStore>,
) -> Result<String, String> {
    let registry = VendorRegistry::default();
    match cli.command {
        Commands::List { json, verbose } => {
            let result = match device_config_store {
                Some(store) => hidra_core::discovery::discover_devices_with_config(
                    hid_backend,
                    non_hid_backend,
                    &registry,
                    store,
                ),
                None => hidra_core::discovery::discover_devices_with_backends(
                    hid_backend,
                    non_hid_backend,
                ),
            }
            .map_err(|err| err.to_string())?;
            if json {
                format::format_json(&result)
                    .map_err(|err| format!("Failed to serialize device list as JSON: {err}"))
            } else {
                Ok(format::format_table(&result, verbose))
            }
        }
        Commands::Inspect { target, json } => {
            let inspection =
                hidra_core::inspect_device_with_backends(&target, hid_backend, non_hid_backend)
                    .map_err(|err| err.to_string())?;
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
            let report = list_device_buttons_with(&target, hid_backend, non_hid_backend, &registry)
                .map_err(|err| format::format_session_error(&err))?;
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
            hid_backend,
            non_hid_backend,
            &registry,
            backup_store,
        ),
        Commands::Rate {
            command: RateCommands::Set { target, hz, json },
        } => run_commit_command(
            &target,
            &[ConfigChange::SetPollingRate { hz }],
            json,
            hid_backend,
            non_hid_backend,
            &registry,
            backup_store,
        ),
        Commands::Profile {
            command: ProfileCommands::Switch { target, slot, json },
        } => run_commit_command(
            &target,
            &[ConfigChange::SwitchProfileSlot { slot }],
            json,
            hid_backend,
            non_hid_backend,
            &registry,
            backup_store,
        ),
        Commands::Profile {
            command: ProfileCommands::Mode { target, mode, json },
        } => run_commit_command(
            &target,
            &[ConfigChange::SetProfileMode { mode: mode.into() }],
            json,
            hid_backend,
            non_hid_backend,
            &registry,
            backup_store,
        ),
        Commands::Button {
            command:
                ButtonCommands::Map {
                    target,
                    from,
                    to,
                    json,
                },
        } => {
            let button_report =
                list_device_buttons_with(&target, hid_backend, non_hid_backend, &registry)
                    .map_err(|err| format::format_session_error(&err))?;
            let source_cid = resolve_button_spec(&from, &button_report.buttons)
                .map_err(|err| format::format_session_error(&err))?;
            let target_cid = resolve_button_spec(&to, &button_report.buttons)
                .map_err(|err| format::format_session_error(&err))?;
            run_commit_command(
                &target,
                &[ConfigChange::RemapButton {
                    source_cid,
                    target_cid,
                }],
                json,
                hid_backend,
                non_hid_backend,
                &registry,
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
            let button_report =
                list_device_buttons_with(&target, hid_backend, non_hid_backend, &registry)
                    .map_err(|err| format::format_session_error(&err))?;
            let source_cid = resolve_button_spec(&button, &button_report.buttons)
                .map_err(|err| format::format_session_error(&err))?;
            run_commit_command(
                &target,
                &[ConfigChange::ResetButton { source_cid }],
                json,
                hid_backend,
                non_hid_backend,
                &registry,
                backup_store,
            )
        }
        Commands::Config {
            command: ConfigCommands::Backups { target, json },
        } => {
            let store = backup_store.ok_or_else(|| "Backup store is unavailable".to_string())?;
            let report =
                list_device_backups_with(&target, hid_backend, non_hid_backend, &registry, store)
                    .map_err(|err| format::format_session_error(&err))?;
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
            let report = restore_device_config_with(
                &target,
                source,
                hid_backend,
                non_hid_backend,
                &registry,
                store,
            )
            .map_err(|err| format::format_session_error(&err))?;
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
    let hid_backend = HidapiBackend::new().map_err(|err| err.to_string())?;
    let non_hid_backend = default_non_hid_backend();
    if command_requires_backup_store(&cli.command) {
        let backup_store = FsBackupStore::open_default().map_err(|err| err.to_string())?;
        run_with_backends_impl(
            cli,
            &hid_backend,
            non_hid_backend.as_ref(),
            Some(&backup_store),
            None,
        )
    } else {
        let device_config_store = FsDeviceConfigStore::open_default().ok();
        run_with_backends_impl(
            cli,
            &hid_backend,
            non_hid_backend.as_ref(),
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
