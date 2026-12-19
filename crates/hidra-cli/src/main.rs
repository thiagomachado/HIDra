mod format;
#[cfg(test)]
mod test_support;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use hidra_core::backend::{HidBackend, HidapiBackend, NonHidBackend, default_non_hid_backend};
use hidra_core::capabilities::ProfileMode;
use hidra_core::session::{
    BackupStore, ConfigChange, FsBackupStore, RestoreSource, list_device_backups_with,
    list_device_buttons_with, resolve_button_spec, restore_device_config_with,
    run_device_changes_with,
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
) -> Result<String, String> {
    let registry = VendorRegistry::default();
    match cli.command {
        Commands::List { json, verbose } => {
            let result =
                hidra_core::discovery::discover_devices_with_backends(hid_backend, non_hid_backend)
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

fn run_with_backends_and_store(
    cli: Cli,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
    backup_store: &dyn BackupStore,
) -> Result<String, String> {
    run_with_backends_impl(cli, hid_backend, non_hid_backend, Some(backup_store))
}

fn run_with_backends(
    cli: Cli,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
) -> Result<String, String> {
    if command_requires_backup_store(&cli.command) {
        let backup_store = FsBackupStore::open_default().map_err(|err| err.to_string())?;
        run_with_backends_and_store(cli, hid_backend, non_hid_backend, &backup_store)
    } else {
        run_with_backends_impl(cli, hid_backend, non_hid_backend, None)
    }
}

fn run(cli: Cli) -> Result<String, String> {
    let hid_backend = HidapiBackend::new().map_err(|err| err.to_string())?;
    let non_hid_backend = default_non_hid_backend();
    run_with_backends(cli, &hid_backend, non_hid_backend.as_ref())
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
mod tests {
    use super::*;
    use hidra_core::backend::{
        DiscoveryError, HidBackend, HidTransport, NonHidBackend, TransportError,
    };
    use hidra_core::model::{DeviceProtocol, HidInterfaceInfo, UsbNonHidInfo};

    struct StubHidBackend {
        result: Result<Vec<HidInterfaceInfo>, DiscoveryError>,
    }

    impl HidBackend for StubHidBackend {
        fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
            self.result.clone()
        }

        fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
            None
        }

        fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
            Err(TransportError::PermissionDenied)
        }
    }

    struct StubNonHidBackend {
        result: Result<Vec<UsbNonHidInfo>, DiscoveryError>,
    }

    impl NonHidBackend for StubNonHidBackend {
        fn enumerate(&self) -> Result<Vec<UsbNonHidInfo>, DiscoveryError> {
            self.result.clone()
        }
    }

    fn sample_hid_backend() -> StubHidBackend {
        StubHidBackend {
            result: Ok(vec![HidInterfaceInfo {
                path: "/dev/hidraw0".into(),
                vendor_id: 0x9886,
                product_id: 0x004f,
                serial_number: None,
                manufacturer: Some("ASTRO Gaming".into()),
                product: Some("ASTRO A30".into()),
                usage_page: 0xff00,
                usage: 0x0002,
                interface_number: 0,
            }]),
        }
    }

    fn sample_non_hid_backend() -> StubNonHidBackend {
        StubNonHidBackend {
            result: Ok(vec![UsbNonHidInfo {
                physical_key: "/sys/devices/pci0000:00/usb3/3-2.1".into(),
                path: "/sys/bus/usb/devices/3-2.1".into(),
                vendor_id: 0x2dc8,
                product_id: 0x3106,
                bcd_device: Some("0200".into()),
                serial_number: None,
                manufacturer: Some("8BitDo".into()),
                product: Some("8BitDo Ultimate wireless Controller".into()),
                protocol: DeviceProtocol::XInput,
            }]),
        }
    }

    fn empty_non_hid_backend() -> StubNonHidBackend {
        StubNonHidBackend { result: Ok(vec![]) }
    }

    #[test]
    fn parses_list_flags() {
        let cli = Cli::try_parse_from(["hidra", "list", "--json", "--verbose"]).unwrap();
        match cli.command {
            Commands::List { json, verbose } => {
                assert!(json);
                assert!(verbose);
            }
            _ => panic!("expected list command"),
        }
    }

    #[test]
    fn parses_list_short_verbose_flag() {
        let cli = Cli::try_parse_from(["hidra", "list", "-v"]).unwrap();
        match cli.command {
            Commands::List { json, verbose } => {
                assert!(!json);
                assert!(verbose);
            }
            _ => panic!("expected list command"),
        }
    }

    #[test]
    fn run_with_backends_renders_mixed_table_for_list() {
        let cli = Cli::try_parse_from(["hidra", "list"]).unwrap();
        let out = run_with_backends(cli, &sample_hid_backend(), &sample_non_hid_backend()).unwrap();
        assert!(out.contains("HID Devices:"));
        assert!(out.contains("Non-HID Devices (Read-Only):"));
        assert!(out.contains("ID"));
        assert!(out.contains("9886:004f@hidraw0"));
        assert!(out.contains("2dc8:3106@3-2.1"));
        assert!(out.contains("MANUFACTURER"));
        assert!(out.contains("ASTRO Gaming"));
        assert!(out.contains("ASTRO A30"));
        assert!(out.contains("USB/HID"));
        assert!(out.contains("9886:004f"));
        assert!(out.contains("8BitDo"));
        assert!(out.contains("Ultimate 2.4G"));
        assert!(out.contains("XInput"));
        assert!(out.contains("2dc8:3106"));
        assert!(out.contains("Not configurable via HID"));
        assert!(!out.contains("/dev/hidraw0"));
        assert!(!out.contains("/sys/bus/usb/devices"));
    }

    #[test]
    fn run_with_backends_renders_verbose_table_for_list() {
        let cli = Cli::try_parse_from(["hidra", "list", "--verbose"]).unwrap();
        let out = run_with_backends(cli, &sample_hid_backend(), &sample_non_hid_backend()).unwrap();
        assert!(out.contains("SLOT"));
        assert!(out.contains("PATH"));
        assert!(out.contains("NOTE"));
        assert!(out.contains("FIRMWARE"));
        assert!(out.contains("02.00"));
        assert!(out.contains("/dev/hidraw0"));
        assert!(out.contains("/sys/bus/usb/devices/3-2.1"));
    }

    #[test]
    fn run_with_backends_renders_valid_json_for_list() {
        let cli = Cli::try_parse_from(["hidra", "list", "--json"]).unwrap();
        let out = run_with_backends(cli, &sample_hid_backend(), &sample_non_hid_backend()).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&out).unwrap();
        let hid_items = parsed["hid"].as_array().unwrap();
        let non_hid_items = parsed["non_hid"].as_array().unwrap();
        assert_eq!(hid_items.len(), 1);
        assert_eq!(hid_items[0]["id"], "9886:004f@hidraw0");
        assert_eq!(hid_items[0]["manufacturer"], "ASTRO Gaming");
        assert_eq!(hid_items[0]["model"], "ASTRO A30");
        assert_eq!(hid_items[0]["path"], "/dev/hidraw0");
        assert_eq!(non_hid_items.len(), 1);
        assert_eq!(non_hid_items[0]["id"], "2dc8:3106@3-2.1");
        assert_eq!(non_hid_items[0]["manufacturer"], "8BitDo");
        assert_eq!(non_hid_items[0]["model"], "Ultimate 2.4G");
        assert_eq!(non_hid_items[0]["protocol"], "XInput");
        assert_eq!(non_hid_items[0]["status"], "Not configurable via HID");
        assert_eq!(non_hid_items[0]["path"], "/sys/bus/usb/devices/3-2.1");
    }

    #[test]
    fn run_with_backends_renders_empty_state_when_no_devices() {
        let cli = Cli::try_parse_from(["hidra", "list"]).unwrap();
        let hid_backend = StubHidBackend { result: Ok(vec![]) };
        let out = run_with_backends(cli, &hid_backend, &empty_non_hid_backend()).unwrap();
        assert_eq!(out, "No devices found.\n");
    }

    #[test]
    fn run_with_backends_propagates_hid_enumeration_error() {
        let cli = Cli::try_parse_from(["hidra", "list"]).unwrap();
        let hid_backend = StubHidBackend {
            result: Err(DiscoveryError::EnumerationFailed("udev unavailable".into())),
        };
        let err = run_with_backends(cli, &hid_backend, &empty_non_hid_backend()).unwrap_err();
        assert!(err.contains("udev unavailable"));
    }

    #[test]
    fn run_with_backends_propagates_non_hid_enumeration_error() {
        let cli = Cli::try_parse_from(["hidra", "list"]).unwrap();
        let non_hid_backend = StubNonHidBackend {
            result: Err(DiscoveryError::EnumerationFailed(
                "sysfs scan failed".into(),
            )),
        };
        let err = run_with_backends(cli, &sample_hid_backend(), &non_hid_backend).unwrap_err();
        assert!(err.contains("sysfs scan failed"));
    }

    #[test]
    fn parses_inspect_command_with_and_without_json() {
        let cli = Cli::try_parse_from(["hidra", "inspect", "046d:c547@3-2.3:1"]).unwrap();
        match cli.command {
            Commands::Inspect { target, json } => {
                assert_eq!(target, "046d:c547@3-2.3:1");
                assert!(!json);
            }
            _ => panic!("expected inspect command"),
        }

        let cli_json = Cli::try_parse_from(["hidra", "inspect", "/dev/hidraw2", "--json"]).unwrap();
        match cli_json.command {
            Commands::Inspect { target, json } => {
                assert_eq!(target, "/dev/hidraw2");
                assert!(json);
            }
            _ => panic!("expected inspect command"),
        }
    }

    #[test]
    fn run_with_backends_executes_inspect_text_json_and_errors() {
        let cli_text = Cli::try_parse_from(["hidra", "inspect", "9886:004f@hidraw0"]).unwrap();
        let text_out =
            run_with_backends(cli_text, &sample_hid_backend(), &sample_non_hid_backend()).unwrap();
        assert!(text_out.contains("Device:       ASTRO A30 (ASTRO Gaming)"));
        assert!(text_out.contains("ID:           9886:004f@hidraw0"));
        assert!(text_out.contains("Path:         /dev/hidraw0"));

        let cli_json = Cli::try_parse_from(["hidra", "inspect", "/dev/hidraw0", "--json"]).unwrap();
        let json_out =
            run_with_backends(cli_json, &sample_hid_backend(), &sample_non_hid_backend()).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json_out).unwrap();
        assert_eq!(parsed["device"]["Hid"]["id"], "9886:004f@hidraw0");
        assert_eq!(parsed["device"]["Hid"]["model"], "ASTRO A30");

        let cli_non_hid = Cli::try_parse_from(["hidra", "inspect", "2dc8:3106@3-2.1"]).unwrap();
        let non_hid_out = run_with_backends(
            cli_non_hid,
            &sample_hid_backend(),
            &sample_non_hid_backend(),
        )
        .unwrap();
        assert!(non_hid_out.contains("Device:       Ultimate 2.4G (8BitDo)"));
        assert!(non_hid_out.contains("Status:       Not configurable via HID"));
        assert!(non_hid_out.contains("USB 02.00"));

        let cli_missing = Cli::try_parse_from(["hidra", "inspect", "missing-id"]).unwrap();
        let err = run_with_backends(
            cli_missing,
            &sample_hid_backend(),
            &sample_non_hid_backend(),
        )
        .unwrap_err();
        assert!(err.contains("device not found"));
    }

    #[test]
    fn parses_all_phase3a_write_and_config_subcommands() {
        let dpi_cli = Cli::try_parse_from(["hidra", "dpi", "set", "dev1", "1600"]).unwrap();
        assert!(matches!(
            dpi_cli.command,
            Commands::Dpi {
                command: DpiCommands::Set {
                    ref target,
                    dpi: 1600,
                    json: false,
                }
            } if target == "dev1"
        ));

        let dpi_json =
            Cli::try_parse_from(["hidra", "dpi", "set", "dev1", "1600", "--json"]).unwrap();
        assert!(matches!(
            dpi_json.command,
            Commands::Dpi {
                command: DpiCommands::Set { json: true, .. }
            }
        ));

        let rate_cli = Cli::try_parse_from(["hidra", "rate", "set", "dev1", "1000"]).unwrap();
        assert!(matches!(
            rate_cli.command,
            Commands::Rate {
                command: RateCommands::Set {
                    ref target,
                    hz: 1000,
                    json: false,
                }
            } if target == "dev1"
        ));

        let rate_json =
            Cli::try_parse_from(["hidra", "rate", "set", "dev1", "1000", "--json"]).unwrap();
        assert!(matches!(
            rate_json.command,
            Commands::Rate {
                command: RateCommands::Set { json: true, .. }
            }
        ));

        let prof_switch = Cli::try_parse_from(["hidra", "profile", "switch", "dev1", "2"]).unwrap();
        assert!(matches!(
            prof_switch.command,
            Commands::Profile {
                command: ProfileCommands::Switch {
                    ref target,
                    slot: 2,
                    json: false,
                }
            } if target == "dev1"
        ));

        let prof_switch_json =
            Cli::try_parse_from(["hidra", "profile", "switch", "dev1", "2", "--json"]).unwrap();
        assert!(matches!(
            prof_switch_json.command,
            Commands::Profile {
                command: ProfileCommands::Switch { json: true, .. }
            }
        ));

        let prof_onboard =
            Cli::try_parse_from(["hidra", "profile", "mode", "dev1", "onboard"]).unwrap();
        assert!(matches!(
            prof_onboard.command,
            Commands::Profile {
                command: ProfileCommands::Mode {
                    ref target,
                    mode: CliProfileMode::Onboard,
                    json: false,
                }
            } if target == "dev1"
        ));

        let prof_host_json =
            Cli::try_parse_from(["hidra", "profile", "mode", "dev1", "host", "--json"]).unwrap();
        assert!(matches!(
            prof_host_json.command,
            Commands::Profile {
                command: ProfileCommands::Mode {
                    mode: CliProfileMode::Host,
                    json: true,
                    ..
                }
            }
        ));

        assert!(Cli::try_parse_from(["hidra", "profile", "mode", "dev1", "invalid"]).is_err());

        let btn_list = Cli::try_parse_from(["hidra", "button", "list", "dev1"]).unwrap();
        assert!(matches!(
            btn_list.command,
            Commands::Button {
                command: ButtonCommands::List {
                    ref target,
                    json: false,
                }
            } if target == "dev1"
        ));

        let btn_list_json =
            Cli::try_parse_from(["hidra", "button", "list", "dev1", "--json"]).unwrap();
        assert!(matches!(
            btn_list_json.command,
            Commands::Button {
                command: ButtonCommands::List { json: true, .. }
            }
        ));

        let btn_map =
            Cli::try_parse_from(["hidra", "button", "map", "dev1", "back", "forward"]).unwrap();
        assert!(matches!(
            btn_map.command,
            Commands::Button {
                command: ButtonCommands::Map {
                    ref target,
                    ref from,
                    ref to,
                    json: false,
                }
            } if target == "dev1" && from == "back" && to == "forward"
        ));

        let btn_map_json = Cli::try_parse_from([
            "hidra", "button", "map", "dev1", "0x0053", "0x0056", "--json",
        ])
        .unwrap();
        assert!(matches!(
            btn_map_json.command,
            Commands::Button {
                command: ButtonCommands::Map { json: true, .. }
            }
        ));

        let btn_reset = Cli::try_parse_from(["hidra", "button", "reset", "dev1", "back"]).unwrap();
        assert!(matches!(
            btn_reset.command,
            Commands::Button {
                command: ButtonCommands::Reset {
                    ref target,
                    ref button,
                    json: false,
                }
            } if target == "dev1" && button == "back"
        ));

        let btn_reset_json =
            Cli::try_parse_from(["hidra", "button", "reset", "dev1", "back", "--json"]).unwrap();
        assert!(matches!(
            btn_reset_json.command,
            Commands::Button {
                command: ButtonCommands::Reset { json: true, .. }
            }
        ));

        let cfg_backups = Cli::try_parse_from(["hidra", "config", "backups", "dev1"]).unwrap();
        assert!(matches!(
            cfg_backups.command,
            Commands::Config {
                command: ConfigCommands::Backups {
                    ref target,
                    json: false,
                }
            } if target == "dev1"
        ));

        let cfg_backups_json =
            Cli::try_parse_from(["hidra", "config", "backups", "dev1", "--json"]).unwrap();
        assert!(matches!(
            cfg_backups_json.command,
            Commands::Config {
                command: ConfigCommands::Backups { json: true, .. }
            }
        ));

        let cfg_restore = Cli::try_parse_from(["hidra", "config", "restore", "dev1"]).unwrap();
        assert!(matches!(
            cfg_restore.command,
            Commands::Config {
                command: ConfigCommands::Restore {
                    ref target,
                    backup: None,
                    baseline: false,
                    json: false,
                }
            } if target == "dev1"
        ));

        let cfg_restore_flags = Cli::try_parse_from([
            "hidra",
            "config",
            "restore",
            "dev1",
            "--backup",
            "/tmp/b.json",
            "--json",
        ])
        .unwrap();
        assert!(!command_requires_backup_store(
            &Cli::try_parse_from(["hidra", "list"]).unwrap().command
        ));
        assert!(!command_requires_backup_store(
            &Cli::try_parse_from(["hidra", "inspect", "dev1"])
                .unwrap()
                .command
        ));
        assert!(!command_requires_backup_store(&btn_list.command));
        assert!(command_requires_backup_store(&dpi_cli.command));
        assert!(command_requires_backup_store(&rate_cli.command));
        assert!(command_requires_backup_store(&prof_switch.command));
        assert!(command_requires_backup_store(&prof_onboard.command));
        assert!(command_requires_backup_store(&btn_map.command));
        assert!(command_requires_backup_store(&btn_reset.command));
        assert!(command_requires_backup_store(&cfg_backups.command));
        assert!(command_requires_backup_store(&cfg_restore.command));

        match cfg_restore_flags.command {
            Commands::Config {
                command:
                    ConfigCommands::Restore {
                        target,
                        backup,
                        baseline,
                        json,
                    },
            } => {
                assert_eq!(target, "dev1");
                assert_eq!(backup, Some(std::path::PathBuf::from("/tmp/b.json")));
                assert!(!baseline);
                assert!(json);
            }
            _ => panic!("expected config restore command"),
        }

        let cfg_restore_baseline =
            Cli::try_parse_from(["hidra", "config", "restore", "dev1", "--baseline"]).unwrap();
        match cfg_restore_baseline.command {
            Commands::Config {
                command:
                    ConfigCommands::Restore {
                        target,
                        backup,
                        baseline,
                        json,
                    },
            } => {
                assert_eq!(target, "dev1");
                assert_eq!(backup, None);
                assert!(baseline);
                assert!(!json);
            }
            _ => panic!("expected config restore command"),
        }

        assert!(
            Cli::try_parse_from([
                "hidra",
                "config",
                "restore",
                "dev1",
                "--baseline",
                "--backup",
                "/tmp/b.json"
            ])
            .is_err()
        );
    }

    #[test]
    fn run_with_backends_and_store_executes_dpi_rate_profile_button_config_and_errors() {
        use hidra_core::capabilities::ProfileMode;
        use hidra_core::session::FsBackupStore;
        use std::collections::VecDeque;
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::sync::{Arc, Mutex};

        static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

        struct TempDirGuard(std::path::PathBuf);
        impl TempDirGuard {
            fn new() -> Self {
                let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir()
                    .join(format!("hidra-cli-test-{}-{seq}", std::process::id()));
                std::fs::create_dir_all(&path).unwrap();
                Self(path)
            }
        }
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        #[derive(Clone)]
        struct ButtonRecord {
            cid: u16,
            task_id: u16,
            remappable: bool,
            group: u8,
            group_mask: u8,
            reporting_flags: u8,
            remapped_to: u16,
        }

        struct MockMouseState {
            dpi: u16,
            rate_idx: u8,
            profile_slot: u8,
            profile_mode: ProfileMode,
            buttons: Vec<ButtonRecord>,
            permission_denied_on_open: bool,
        }

        struct StatefulHidppTransport {
            state: Arc<Mutex<MockMouseState>>,
            replies: VecDeque<Vec<u8>>,
        }

        fn push_reply(
            replies: &mut VecDeque<Vec<u8>>,
            dev_idx: u8,
            feat_idx: u8,
            fn_id: u8,
            payload: &[u8],
        ) {
            let mut pkt = vec![0u8; 20];
            pkt[0] = 0x11;
            pkt[1] = dev_idx;
            pkt[2] = feat_idx;
            pkt[3] = ((fn_id & 0x0F) << 4) | 0x0A;
            let len = payload.len().min(16);
            pkt[4..4 + len].copy_from_slice(&payload[..len]);
            replies.push_back(pkt);
        }

        impl HidTransport for StatefulHidppTransport {
            fn write(&mut self, data: &[u8]) -> Result<usize, TransportError> {
                if data.len() < 4 {
                    return Ok(data.len());
                }
                let dev_idx = data[1];
                if dev_idx != 0xFF {
                    return Ok(data.len());
                }
                let feat_idx = data[2];
                let fn_id = data[3] >> 4;
                let params = &data[4..];

                const FEAT_NAME: u8 = 0x01;
                const FEAT_SET: u8 = 0x02;
                const FEAT_DPI: u8 = 0x03;
                const FEAT_RATE: u8 = 0x04;
                const FEAT_PROFILES: u8 = 0x05;
                const FEAT_BUTTONS: u8 = 0x06;

                let mut state = self.state.lock().unwrap();
                match (feat_idx, fn_id) {
                    // IRoot
                    (0x00, 0x01) => {
                        let ping = params.get(2).copied().unwrap_or(0);
                        push_reply(&mut self.replies, dev_idx, 0x00, 0x01, &[4, 5, ping]);
                    }
                    (0x00, 0x00) => {
                        let fid = u16::from_be_bytes([params[0], params[1]]);
                        let resolved = match fid {
                            0x0005 => FEAT_NAME,
                            0x0001 => FEAT_SET,
                            0x2201 => FEAT_DPI,
                            0x8061 => FEAT_RATE,
                            0x8100 => FEAT_PROFILES,
                            0x1B04 => FEAT_BUTTONS,
                            _ => 0,
                        };
                        push_reply(&mut self.replies, dev_idx, 0x00, 0x00, &[resolved]);
                    }
                    // IDeviceName
                    (FEAT_NAME, 0x00) => {
                        push_reply(&mut self.replies, dev_idx, FEAT_NAME, 0x00, &[10])
                    }
                    (FEAT_NAME, 0x01) => {
                        push_reply(&mut self.replies, dev_idx, FEAT_NAME, 0x01, b"Mock Mouse")
                    }
                    (FEAT_NAME, 0x02) => {
                        push_reply(&mut self.replies, dev_idx, FEAT_NAME, 0x02, &[3])
                    }
                    // IFeatureSet
                    (FEAT_SET, 0x00) => {
                        push_reply(&mut self.replies, dev_idx, FEAT_SET, 0x00, &[6])
                    }
                    (FEAT_SET, 0x01) => {
                        let fid: u16 = match params[0] {
                            1 => 0x0005,
                            2 => 0x0001,
                            3 => 0x2201,
                            4 => 0x8061,
                            5 => 0x8100,
                            6 => 0x1B04,
                            _ => 0,
                        };
                        push_reply(
                            &mut self.replies,
                            dev_idx,
                            FEAT_SET,
                            0x01,
                            &fid.to_be_bytes(),
                        );
                    }
                    // AdjustableDPI (0x2201)
                    (FEAT_DPI, 0x01) => {
                        // min=100, max=32000, step=50
                        push_reply(
                            &mut self.replies,
                            dev_idx,
                            FEAT_DPI,
                            0x01,
                            &[0x00, 0x00, 0x64, 0xE0, 0x32, 0x7D, 0x00],
                        );
                    }
                    (FEAT_DPI, 0x02) => {
                        let [hi, lo] = state.dpi.to_be_bytes();
                        push_reply(
                            &mut self.replies,
                            dev_idx,
                            FEAT_DPI,
                            0x02,
                            &[0x00, hi, lo, 0x03, 0x20],
                        );
                    }
                    (FEAT_DPI, 0x03) => {
                        state.dpi = u16::from_be_bytes([params[1], params[2]]);
                        push_reply(&mut self.replies, dev_idx, FEAT_DPI, 0x03, &[]);
                    }
                    // ExtendedReportRate (0x8061)
                    (FEAT_RATE, 0x00) => {
                        // mask 0x001F -> 125, 250, 500, 1000, 2000
                        push_reply(&mut self.replies, dev_idx, FEAT_RATE, 0x00, &[0x00, 0x1F]);
                    }
                    (FEAT_RATE, 0x01) => {
                        let idx = state.rate_idx;
                        push_reply(&mut self.replies, dev_idx, FEAT_RATE, 0x01, &[idx]);
                    }
                    (FEAT_RATE, 0x02) => {
                        state.rate_idx = params[0];
                        push_reply(&mut self.replies, dev_idx, FEAT_RATE, 0x02, &[]);
                    }
                    // OnboardProfiles (0x8100)
                    (FEAT_PROFILES, 0x00) => {
                        push_reply(
                            &mut self.replies,
                            dev_idx,
                            FEAT_PROFILES,
                            0x00,
                            &[0x00, 0x00, 0x01, 5],
                        );
                    }
                    (FEAT_PROFILES, 0x01) => {
                        state.profile_mode = match params[0] {
                            1 => ProfileMode::Onboard,
                            2 => ProfileMode::Host,
                            other => ProfileMode::Unknown(other),
                        };
                        push_reply(&mut self.replies, dev_idx, FEAT_PROFILES, 0x01, &[]);
                    }
                    (FEAT_PROFILES, 0x02) => {
                        let mode_byte = match state.profile_mode {
                            ProfileMode::Onboard => 1,
                            ProfileMode::Host => 2,
                            ProfileMode::Unknown(raw) => raw,
                        };
                        push_reply(
                            &mut self.replies,
                            dev_idx,
                            FEAT_PROFILES,
                            0x02,
                            &[mode_byte],
                        );
                    }
                    (FEAT_PROFILES, 0x03) => {
                        state.profile_slot = params[1];
                        push_reply(&mut self.replies, dev_idx, FEAT_PROFILES, 0x03, &[]);
                    }
                    (FEAT_PROFILES, 0x04) => {
                        let slot = state.profile_slot;
                        push_reply(
                            &mut self.replies,
                            dev_idx,
                            FEAT_PROFILES,
                            0x04,
                            &[0x00, slot],
                        );
                    }
                    // SpecialKeysMseButtons (0x1B04)
                    (FEAT_BUTTONS, 0x00) => {
                        let count = state.buttons.len() as u8;
                        push_reply(&mut self.replies, dev_idx, FEAT_BUTTONS, 0x00, &[count]);
                    }
                    (FEAT_BUTTONS, 0x01) => {
                        let b = &state.buttons[params[0] as usize];
                        let [cid_hi, cid_lo] = b.cid.to_be_bytes();
                        let [task_hi, task_lo] = b.task_id.to_be_bytes();
                        let flags = if b.remappable { 0x10 } else { 0x00 };
                        push_reply(
                            &mut self.replies,
                            dev_idx,
                            FEAT_BUTTONS,
                            0x01,
                            &[
                                cid_hi,
                                cid_lo,
                                task_hi,
                                task_lo,
                                flags,
                                0x00,
                                b.group,
                                b.group_mask,
                            ],
                        );
                    }
                    (FEAT_BUTTONS, 0x02) => {
                        let cid = u16::from_be_bytes([params[0], params[1]]);
                        let b = state.buttons.iter().find(|b| b.cid == cid).unwrap();
                        let [cid_hi, cid_lo] = b.cid.to_be_bytes();
                        let [map_hi, map_lo] = b.remapped_to.to_be_bytes();
                        push_reply(
                            &mut self.replies,
                            dev_idx,
                            FEAT_BUTTONS,
                            0x02,
                            &[cid_hi, cid_lo, b.reporting_flags, map_hi, map_lo],
                        );
                    }
                    (FEAT_BUTTONS, 0x03) => {
                        let cid = u16::from_be_bytes([params[0], params[1]]);
                        let flags = params[2];
                        let remap = u16::from_be_bytes([params[3], params[4]]);
                        let b = state.buttons.iter_mut().find(|b| b.cid == cid).unwrap();
                        b.reporting_flags = flags & 0x15;
                        b.remapped_to = if remap == cid { 0 } else { remap };
                        push_reply(&mut self.replies, dev_idx, FEAT_BUTTONS, 0x03, &[]);
                    }
                    _ => {}
                }
                Ok(data.len())
            }

            fn read_timeout(
                &mut self,
                buf: &mut [u8],
                _timeout_ms: i32,
            ) -> Result<usize, TransportError> {
                if let Some(pkt) = self.replies.pop_front() {
                    let n = pkt.len().min(buf.len());
                    buf[..n].copy_from_slice(&pkt[..n]);
                    Ok(n)
                } else {
                    Err(TransportError::Timeout)
                }
            }
        }

        struct MockLogitechBackend {
            state: Arc<Mutex<MockMouseState>>,
        }

        impl HidBackend for MockLogitechBackend {
            fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
                Ok(vec![HidInterfaceInfo {
                    path: "/dev/hidraw5".into(),
                    vendor_id: 0x046d,
                    product_id: 0xc094,
                    serial_number: None,
                    manufacturer: Some("Logitech".into()),
                    product: Some("Mock Mouse".into()),
                    usage_page: 0xff00,
                    usage: 0x0002,
                    interface_number: 2,
                }])
            }

            fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
                Some("usb-mouse-1".into())
            }

            fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
                if self.state.lock().unwrap().permission_denied_on_open {
                    return Err(TransportError::PermissionDenied);
                }
                Ok(Box::new(StatefulHidppTransport {
                    state: self.state.clone(),
                    replies: VecDeque::new(),
                }))
            }
        }

        let state = Arc::new(Mutex::new(MockMouseState {
            dpi: 800,
            rate_idx: 3, // 1000 Hz
            profile_slot: 1,
            profile_mode: ProfileMode::Onboard,
            buttons: vec![
                ButtonRecord {
                    cid: 0x0050,
                    task_id: 0x0038,
                    remappable: false,
                    group: 1,
                    group_mask: 0x01,
                    reporting_flags: 0,
                    remapped_to: 0,
                },
                ButtonRecord {
                    cid: 0x0053,
                    task_id: 0x003E,
                    remappable: true,
                    group: 2,
                    group_mask: 0x03,
                    reporting_flags: 0,
                    remapped_to: 0,
                },
                ButtonRecord {
                    cid: 0x0056,
                    task_id: 0x003F,
                    remappable: true,
                    group: 2,
                    group_mask: 0x03,
                    reporting_flags: 0,
                    remapped_to: 0,
                },
            ],
            permission_denied_on_open: false,
        }));

        let hid = MockLogitechBackend {
            state: state.clone(),
        };
        let non_hid = sample_non_hid_backend();
        let temp_dir = TempDirGuard::new();
        let store = FsBackupStore::new(temp_dir.0.clone());
        let dev_id = "046d:c094@usb-mouse-1";

        // 1. dpi set (text, while in Onboard mode -> shows advisory note)
        let dpi_out = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "dpi", "set", dev_id, "1600"]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap();
        assert!(dpi_out.contains(&format!("Updated {dev_id}")));
        assert!(dpi_out.contains("Change: DPI -> 1600"));
        assert!(dpi_out.contains("Backup:"));
        assert!(dpi_out.contains("Note:"));
        assert_eq!(state.lock().unwrap().dpi, 1600);

        // 2. rate set (--json)
        let rate_out = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "rate", "set", dev_id, "2000", "--json"]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap();
        let rate_json: serde_json::Value = serde_json::from_str(&rate_out).unwrap();
        assert_eq!(rate_json["device_id"], dev_id);
        assert_eq!(
            rate_json["applied_changes"][0]["SetPollingRate"]["hz"],
            2000
        );
        assert_eq!(state.lock().unwrap().rate_idx, 4);

        // 3. profile switch (text)
        let switch_out = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "profile", "switch", dev_id, "2"]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap();
        assert!(switch_out.contains("Change: Profile Slot -> 2"));
        assert_eq!(state.lock().unwrap().profile_slot, 2);

        // 4. profile mode host (--json)
        let mode_out = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "profile", "mode", dev_id, "host", "--json"]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap();
        let mode_json: serde_json::Value = serde_json::from_str(&mode_out).unwrap();
        assert_eq!(
            mode_json["applied_changes"][0]["SetProfileMode"]["mode"],
            "Host"
        );
        assert_eq!(state.lock().unwrap().profile_mode, ProfileMode::Host);

        // 5. button map <target> back forward (text)
        let map_out = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "button", "map", dev_id, "back", "forward"]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap();
        assert!(map_out.contains("Change: Button 0x0053 -> 0x0056"));
        assert_eq!(state.lock().unwrap().buttons[1].remapped_to, 0x0056);

        // 6. button list (text & --json)
        let btn_list_out = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "button", "list", dev_id]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap();
        assert!(btn_list_out.contains("Buttons for 046d:c094@usb-mouse-1:"));
        assert!(btn_list_out.contains("0x0056 (forward)"));

        let btn_list_json_out = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "button", "list", dev_id, "--json"]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap();
        let btn_list_json: serde_json::Value = serde_json::from_str(&btn_list_json_out).unwrap();
        assert_eq!(btn_list_json["buttons"].as_array().unwrap().len(), 3);

        // 7. button reset <target> back (--json)
        let reset_out = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "button", "reset", dev_id, "back", "--json"]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap();
        let reset_json: serde_json::Value = serde_json::from_str(&reset_out).unwrap();
        assert_eq!(
            reset_json["applied_changes"][0]["ResetButton"]["source_cid"],
            0x0053
        );
        assert_eq!(state.lock().unwrap().buttons[1].remapped_to, 0);

        // 8. config backups (online + offline ID lookup + --json)
        let backups_out = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "config", "backups", dev_id]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap();
        assert!(backups_out.contains("KIND"));
        assert!(backups_out.contains("CAPTURED AT"));
        assert!(backups_out.contains("PATH"));
        assert!(backups_out.contains("latest"));
        assert!(backups_out.contains("baseline"));

        let backups_json_out = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "config", "backups", dev_id, "--json"]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap();
        let backups_json: serde_json::Value = serde_json::from_str(&backups_json_out).unwrap();
        let all_backups = backups_json["backups"].as_array().unwrap();
        assert_eq!(all_backups.len(), 2);
        assert_eq!(all_backups[0]["kind"], "Latest");
        assert_eq!(all_backups[1]["kind"], "Baseline");
        let baseline_backup = all_backups[1]["path"].as_str().unwrap();

        // Offline ID lookup when device is unplugged
        let empty_hid = StubHidBackend { result: Ok(vec![]) };
        let offline_backups = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "config", "backups", dev_id]).unwrap(),
            &empty_hid,
            &empty_non_hid_backend(),
            &store,
        )
        .unwrap();
        assert!(offline_backups.contains(&format!("Backups for {dev_id}:")));
        assert!(offline_backups.contains(baseline_backup));

        // 9. config restore (latest --json, then --baseline text)
        let restore_latest_out = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "config", "restore", dev_id, "--json"]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap();
        let restore_latest_json: serde_json::Value =
            serde_json::from_str(&restore_latest_out).unwrap();
        assert_eq!(restore_latest_json["device_id"], dev_id);
        assert!(restore_latest_json["safety_backup_path"].as_str().is_some());

        let restore_baseline_out = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "config", "restore", dev_id, "--baseline"]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap();
        assert!(restore_baseline_out.contains(&format!("Restored {dev_id}")));
        assert!(restore_baseline_out.contains(baseline_backup));
        assert_eq!(state.lock().unwrap().dpi, 800);
        assert_eq!(state.lock().unwrap().profile_mode, ProfileMode::Onboard);

        // Explicit --backup path also works against baseline.json
        let restore_explicit_out = run_with_backends_and_store(
            Cli::try_parse_from([
                "hidra",
                "config",
                "restore",
                dev_id,
                "--backup",
                baseline_backup,
            ])
            .unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap();
        assert!(restore_explicit_out.contains(baseline_backup));

        // 10. Error paths:
        // ReadOnlyDevice
        let ro_err = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "dpi", "set", "2dc8:3106@3-2.1", "800"]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap_err();
        assert!(ro_err.contains("read-only"));

        // ValidationFailed
        let val_err = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "dpi", "set", dev_id, "40000"]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap_err();
        assert!(val_err.contains("validation failed"));

        // BackupNotFound
        let missing_backup_err = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "config", "restore", dev_id]).unwrap(),
            &hid,
            &non_hid,
            &FsBackupStore::new(temp_dir.0.join("empty-store")),
        )
        .unwrap_err();
        assert!(missing_backup_err.contains("backup not found"));

        // PermissionDenied includes PERMISSION_DENIED_HINT
        state.lock().unwrap().permission_denied_on_open = true;
        let perm_err = run_with_backends_and_store(
            Cli::try_parse_from(["hidra", "dpi", "set", dev_id, "800"]).unwrap(),
            &hid,
            &non_hid,
            &store,
        )
        .unwrap_err();
        assert!(perm_err.contains("permission denied"));
        assert!(perm_err.contains("make release"));
    }
}
