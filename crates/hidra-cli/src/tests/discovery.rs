use clap::Parser;
use hidra_core::backend::DiscoveryError;
use hidra_core::device_config::DeviceConfigStore;
use rstest::rstest;

use crate::cli::{Cli, Commands};
use crate::commands::{run_with_backends, run_with_backends_and_device_config, run_with_service};
use crate::test_support::{
    StubHidBackend, StubNonHidBackend, TempTestDir, empty_non_hid_backend, sample_hid_backend,
    sample_non_hid_backend,
};

#[rstest]
#[case::json_and_verbose(&["hidra", "list", "--json", "--verbose"], true, true)]
#[case::short_verbose(&["hidra", "list", "-v"], false, true)]
#[case::default(&["hidra", "list"], false, false)]
fn parses_list_flags(
    #[case] args: &[&str],
    #[case] expected_json: bool,
    #[case] expected_verbose: bool,
) {
    let cli = Cli::try_parse_from(args).unwrap();
    match cli.command {
        Commands::List { json, verbose } => {
            assert_eq!(json, expected_json);
            assert_eq!(verbose, expected_verbose);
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
fn list_with_device_config_store_restores_idle_device_in_table_and_json() {
    use hidra_core::backend::{HidBackend, HidTransport, TransportError};
    use hidra_core::device_config::FsDeviceConfigStore;
    use hidra_core::model::HidInterfaceInfo;

    struct IdleReceiverBackend {
        active: bool,
    }

    struct ScriptedTransport {
        packets: std::collections::VecDeque<Result<Vec<u8>, TransportError>>,
    }

    impl HidTransport for ScriptedTransport {
        fn write(&mut self, data: &[u8]) -> Result<usize, TransportError> {
            Ok(data.len())
        }

        fn read_timeout(
            &mut self,
            buf: &mut [u8],
            _timeout_ms: i32,
        ) -> Result<usize, TransportError> {
            match self.packets.pop_front() {
                Some(Ok(pkt)) => {
                    let n = pkt.len().min(buf.len());
                    buf[..n].copy_from_slice(&pkt[..n]);
                    Ok(n)
                }
                Some(Err(err)) => Err(err),
                None => Err(TransportError::Timeout),
            }
        }
    }

    fn reply(dev_idx: u8, feat_idx: u8, func_id: u8, params: &[u8]) -> Vec<u8> {
        let mut pkt = vec![0u8; 20];
        pkt[0] = 0x11;
        pkt[1] = dev_idx;
        pkt[2] = feat_idx;
        pkt[3] = ((func_id & 0x0F) << 4) | 0x0A;
        pkt[4..4 + params.len()].copy_from_slice(params);
        pkt
    }

    impl HidBackend for IdleReceiverBackend {
        fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
            Ok(vec![HidInterfaceInfo {
                path: "/dev/hidraw9".into(),
                vendor_id: 0x046d,
                product_id: 0xc547,
                serial_number: None,
                manufacturer: Some("Logitech".into()),
                product: Some("USB Receiver".into()),
                usage_page: 0xff00,
                usage: 0x0002,
                interface_number: 2,
            }])
        }

        fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
            Some("/sys/devices/usb3/3-2.3".into())
        }

        fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
            let mut packets = std::collections::VecDeque::new();
            if self.active {
                let name = b"PRO X SUPERLIGHT";
                packets.push_back(Ok(reply(1, 0x00, 0x01, &[4, 5, 0x55])));
                packets.push_back(Ok(reply(1, 0x00, 0x00, &[0x03])));
                packets.push_back(Ok(reply(1, 0x03, 0x00, &[name.len() as u8])));
                packets.push_back(Ok(reply(1, 0x03, 0x01, name)));
                packets.push_back(Ok(reply(1, 0x03, 0x02, &[3])));
                for _ in 0..5 {
                    packets.push_back(Err(TransportError::Timeout));
                }
            } else {
                for _ in 0..6 {
                    packets.push_back(Err(TransportError::Timeout));
                }
            }
            Ok(Box::new(ScriptedTransport { packets }))
        }
    }

    let temp_dir = TempTestDir::new("cli-idle-config");
    let config_store = FsDeviceConfigStore::new(temp_dir.path().join("devices.json"));
    let non_hid = empty_non_hid_backend();

    // 1. Active discovery persists metadata
    let active_json = run_with_backends_and_device_config(
        Cli::try_parse_from(["hidra", "list", "--json"]).unwrap(),
        &IdleReceiverBackend { active: true },
        &non_hid,
        &config_store,
    )
    .unwrap();
    assert!(active_json.contains("PRO X SUPERLIGHT"));

    // 2. Idle discovery restores model and category in both table and JSON
    let idle_table = run_with_backends_and_device_config(
        Cli::try_parse_from(["hidra", "list"]).unwrap(),
        &IdleReceiverBackend { active: false },
        &non_hid,
        &config_store,
    )
    .unwrap();
    assert!(idle_table.contains("PRO X SUPERLIGHT"));
    assert!(idle_table.contains("046d:c547@3-2.3:1"));

    let idle_json = run_with_backends_and_device_config(
        Cli::try_parse_from(["hidra", "list", "--json"]).unwrap(),
        &IdleReceiverBackend { active: false },
        &non_hid,
        &config_store,
    )
    .unwrap();
    assert!(idle_json.contains("PRO X SUPERLIGHT"));
    assert!(idle_json.contains("\"device_type\": \"Mouse\""));
}

#[test]
fn test_cli_parses_global_direct_flag() {
    let default_cli = Cli::try_parse_from(["hidra", "list"]).unwrap();
    assert!(!default_cli.direct);

    let before_subcommand = Cli::try_parse_from(["hidra", "--direct", "list"]).unwrap();
    assert!(before_subcommand.direct);

    let after_subcommand = Cli::try_parse_from(["hidra", "list", "--direct"]).unwrap();
    assert!(after_subcommand.direct);
}

#[test]
fn test_cli_list_persists_updated_device_config_in_client() {
    use hidra_core::device_config::{
        DEVICE_CONFIG_SCHEMA_VERSION, DeviceConfigEntry, DeviceConfigFile, FsDeviceConfigStore,
    };
    use hidra_core::model::{DeviceType, DiscoveryResult};
    use hidra_ipc::DiscoverOutcome;
    use hidra_ipc::test_support::FakeHidraService;
    use std::collections::BTreeMap;

    let mut devices = BTreeMap::new();
    devices.insert(
        "046d:c547@3-2.3:1".to_string(),
        DeviceConfigEntry {
            vendor_id: 0x046d,
            product_id: 0xc547,
            topology_key: "3-2.3".to_string(),
            slot: Some(1),
            detected_category: Some(DeviceType::Mouse),
            category_override: None,
            last_model: Some("PRO X SUPERLIGHT".to_string()),
            last_manufacturer: Some("Logitech".to_string()),
            last_lighting: None,
            last_buttons: None,
            last_seen_at: "2026-01-01T00:00:00.000Z".to_string(),
        },
    );
    let expected_cfg = DeviceConfigFile {
        schema_version: DEVICE_CONFIG_SCHEMA_VERSION,
        devices,
    };

    let cfg_clone = expected_cfg.clone();
    let service = FakeHidraService::default().with_discover(move |_| {
        Ok(DiscoverOutcome {
            result: DiscoveryResult {
                hid: vec![],
                non_hid: vec![],
            },
            updated_config: Some(cfg_clone.clone()),
        })
    });
    let temp_dir = TempTestDir::new("cli-client-config-persist");
    let config_store = FsDeviceConfigStore::new(temp_dir.path().join("devices.json"));

    let out = run_with_service(
        Cli::try_parse_from(["hidra", "list"]).unwrap(),
        &service,
        None,
        Some(&config_store),
    )
    .unwrap();
    assert_eq!(out, "No devices found.\n");
    assert_eq!(config_store.load().unwrap(), Some(expected_cfg));
}
