mod format;

use std::process::ExitCode;

use clap::{Parser, Subcommand};
use hidra_core::backend::{HidBackend, HidapiBackend, NonHidBackend, default_non_hid_backend};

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
}

fn run_with_backends(
    cli: Cli,
    hid_backend: &dyn HidBackend,
    non_hid_backend: &dyn NonHidBackend,
) -> Result<String, String> {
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
}
