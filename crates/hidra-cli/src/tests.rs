use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use clap::Parser;
use hidra_core::backend::DiscoveryError;
use hidra_core::backup::FsBackupStore;
use hidra_core::capabilities::ProfileMode;
use rstest::rstest;

use super::*;
use crate::test_support::{
    ButtonRecord, MockLogitechBackend, MockMouseState, StubHidBackend, StubNonHidBackend,
    TempTestDir, empty_non_hid_backend, sample_hid_backend, sample_non_hid_backend,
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

#[rstest]
#[case::text(&["hidra", "inspect", "046d:c547@3-2.3:1"], "046d:c547@3-2.3:1", false)]
#[case::json(&["hidra", "inspect", "/dev/hidraw2", "--json"], "/dev/hidraw2", true)]
fn parses_inspect_flags(
    #[case] args: &[&str],
    #[case] expected_target: &str,
    #[case] expected_json: bool,
) {
    let cli = Cli::try_parse_from(args).unwrap();
    match cli.command {
        Commands::Inspect { target, json } => {
            assert_eq!(target, expected_target);
            assert_eq!(json, expected_json);
        }
        _ => panic!("expected inspect command"),
    }
}

#[rstest]
#[case::dpi_set(
    &["hidra", "dpi", "set", "dev1", "1600"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Dpi {
            command: DpiCommands::Set {
                target,
                dpi: 1600,
                json: false,
            }
        } if target == "dev1"
    ),
)]
#[case::dpi_set_json(
    &["hidra", "dpi", "set", "dev1", "1600", "--json"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Dpi {
            command: DpiCommands::Set {
                target,
                dpi: 1600,
                json: true,
            }
        } if target == "dev1"
    ),
)]
#[case::rate_set(
    &["hidra", "rate", "set", "dev1", "1000"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Rate {
            command: RateCommands::Set {
                target,
                hz: 1000,
                json: false,
            }
        } if target == "dev1"
    ),
)]
#[case::rate_set_json(
    &["hidra", "rate", "set", "dev1", "1000", "--json"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Rate {
            command: RateCommands::Set {
                target,
                hz: 1000,
                json: true,
            }
        } if target == "dev1"
    ),
)]
#[case::profile_switch(
    &["hidra", "profile", "switch", "dev1", "2"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Profile {
            command: ProfileCommands::Switch {
                target,
                slot: 2,
                json: false,
            }
        } if target == "dev1"
    ),
)]
#[case::profile_switch_json(
    &["hidra", "profile", "switch", "dev1", "2", "--json"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Profile {
            command: ProfileCommands::Switch {
                target,
                slot: 2,
                json: true,
            }
        } if target == "dev1"
    ),
)]
#[case::profile_mode_onboard(
    &["hidra", "profile", "mode", "dev1", "onboard"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Profile {
            command: ProfileCommands::Mode {
                target,
                mode: CliProfileMode::Onboard,
                json: false,
            }
        } if target == "dev1"
    ),
)]
#[case::profile_mode_host_json(
    &["hidra", "profile", "mode", "dev1", "host", "--json"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Profile {
            command: ProfileCommands::Mode {
                target,
                mode: CliProfileMode::Host,
                json: true,
            }
        } if target == "dev1"
    ),
)]
#[case::button_list(
    &["hidra", "button", "list", "dev1"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Button {
            command: ButtonCommands::List {
                target,
                json: false,
            }
        } if target == "dev1"
    ),
)]
#[case::button_list_json(
    &["hidra", "button", "list", "dev1", "--json"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Button {
            command: ButtonCommands::List {
                target,
                json: true,
            }
        } if target == "dev1"
    ),
)]
#[case::button_map(
    &["hidra", "button", "map", "dev1", "back", "forward"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Button {
            command: ButtonCommands::Map {
                target,
                from,
                to,
                json: false,
            }
        } if target == "dev1" && from == "back" && to == "forward"
    ),
)]
#[case::button_map_json(
    &["hidra", "button", "map", "dev1", "0x0053", "0x0056", "--json"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Button {
            command: ButtonCommands::Map {
                target,
                from,
                to,
                json: true,
            }
        } if target == "dev1" && from == "0x0053" && to == "0x0056"
    ),
)]
#[case::button_reset(
    &["hidra", "button", "reset", "dev1", "back"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Button {
            command: ButtonCommands::Reset {
                target,
                button,
                json: false,
            }
        } if target == "dev1" && button == "back"
    ),
)]
#[case::button_reset_json(
    &["hidra", "button", "reset", "dev1", "back", "--json"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Button {
            command: ButtonCommands::Reset {
                target,
                button,
                json: true,
            }
        } if target == "dev1" && button == "back"
    ),
)]
#[case::config_backups(
    &["hidra", "config", "backups", "dev1"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Config {
            command: ConfigCommands::Backups {
                target,
                json: false,
            }
        } if target == "dev1"
    ),
)]
#[case::config_backups_json(
    &["hidra", "config", "backups", "dev1", "--json"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Config {
            command: ConfigCommands::Backups {
                target,
                json: true,
            }
        } if target == "dev1"
    ),
)]
#[case::config_restore_default(
    &["hidra", "config", "restore", "dev1"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Config {
            command: ConfigCommands::Restore {
                target,
                backup: None,
                baseline: false,
                json: false,
            }
        } if target == "dev1"
    ),
)]
#[case::config_restore_backup_json(
    &["hidra", "config", "restore", "dev1", "--backup", "/tmp/b.json", "--json"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Config {
            command: ConfigCommands::Restore {
                target,
                backup,
                baseline: false,
                json: true,
            }
        } if target == "dev1" && *backup == Some(PathBuf::from("/tmp/b.json"))
    ),
)]
#[case::config_restore_baseline(
    &["hidra", "config", "restore", "dev1", "--baseline"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Config {
            command: ConfigCommands::Restore {
                target,
                backup: None,
                baseline: true,
                json: false,
            }
        } if target == "dev1"
    ),
)]
fn parses_phase3a_write_and_config_subcommands(
    #[case] args: &[&str],
    #[case] predicate: fn(&Commands) -> bool,
) {
    let cli = Cli::try_parse_from(args).unwrap();
    assert!(
        predicate(&cli.command),
        "unexpected command: {:?}",
        cli.command
    );
}

#[rstest]
#[case::invalid_profile_mode(&["hidra", "profile", "mode", "dev1", "invalid"])]
#[case::conflicting_restore_flags(&[
    "hidra",
    "config",
    "restore",
    "dev1",
    "--baseline",
    "--backup",
    "/tmp/b.json",
])]
fn rejects_invalid_phase3a_subcommand_args(#[case] args: &[&str]) {
    assert!(Cli::try_parse_from(args).is_err());
}

#[rstest]
#[case::list(&["hidra", "list"], false)]
#[case::inspect(&["hidra", "inspect", "dev1"], false)]
#[case::button_list(&["hidra", "button", "list", "dev1"], false)]
#[case::dpi_set(&["hidra", "dpi", "set", "dev1", "1600"], true)]
#[case::rate_set(&["hidra", "rate", "set", "dev1", "1000"], true)]
#[case::profile_switch(&["hidra", "profile", "switch", "dev1", "2"], true)]
#[case::profile_mode(&["hidra", "profile", "mode", "dev1", "onboard"], true)]
#[case::button_map(&["hidra", "button", "map", "dev1", "back", "forward"], true)]
#[case::button_reset(&["hidra", "button", "reset", "dev1", "back"], true)]
#[case::config_backups(&["hidra", "config", "backups", "dev1"], true)]
#[case::config_restore(&["hidra", "config", "restore", "dev1"], true)]
fn command_requires_backup_store_by_subcommand(
    #[case] args: &[&str],
    #[case] expected_requires_store: bool,
) {
    let cli = Cli::try_parse_from(args).unwrap();
    assert_eq!(
        command_requires_backup_store(&cli.command),
        expected_requires_store
    );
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
fn run_with_backends_and_store_executes_dpi_rate_profile_button_config_and_errors() {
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
    let temp_dir = TempTestDir::new("phase3a");
    let store = FsBackupStore::new(temp_dir.path().to_path_buf());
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
    let restore_latest_json: serde_json::Value = serde_json::from_str(&restore_latest_out).unwrap();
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
        &FsBackupStore::new(temp_dir.path().join("empty-store")),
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
