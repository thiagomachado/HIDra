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
#[case::profile_save(
    &["hidra", "profile", "save", "dev1"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Profile {
            command: ProfileCommands::Save {
                target,
                slot: None,
                dpi_slots: None,
                default_dpi_slot: None,
                switched_dpi_slot: None,
                yes: false,
                json: false,
            }
        } if target == "dev1"
    ),
)]
#[case::profile_save_short_yes_json(
    &["hidra", "profile", "save", "dev1", "-y", "--json"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Profile {
            command: ProfileCommands::Save {
                target,
                slot: None,
                dpi_slots: None,
                default_dpi_slot: None,
                switched_dpi_slot: None,
                yes: true,
                json: true,
            }
        } if target == "dev1"
    ),
)]
#[case::profile_save_long_yes(
    &["hidra", "profile", "save", "dev1", "--yes"],
    |cmd: &Commands| matches!(
        cmd,
        Commands::Profile {
            command: ProfileCommands::Save {
                target,
                slot: None,
                dpi_slots: None,
                default_dpi_slot: None,
                switched_dpi_slot: None,
                yes: true,
                json: false,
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
#[case::profile_save(&["hidra", "profile", "save", "dev1"], false)]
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
    assert!(perm_err.contains("make install-daemon"));
    assert!(!perm_err.contains("setcap"));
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
fn test_cli_write_validation_failure_does_not_save_backup() {
    let state = Arc::new(Mutex::new(MockMouseState {
        dpi: 800,
        rate_idx: 3,
        profile_slot: 1,
        profile_mode: ProfileMode::Onboard,
        buttons: vec![],
        permission_denied_on_open: false,
    }));
    let hid = MockLogitechBackend { state };
    let non_hid = empty_non_hid_backend();
    let service = hidra_ipc::LocalHidraServiceRef::new(&hid, &non_hid);
    let temp_dir = TempTestDir::new("validation-no-backup");
    let store = FsBackupStore::new(temp_dir.path().to_path_buf());
    let dev_id = "046d:c094@usb-mouse-1";

    let err = run_with_service(
        Cli::try_parse_from(["hidra", "dpi", "set", dev_id, "40000"]).unwrap(),
        &service,
        Some(&store),
        None,
    )
    .unwrap_err();
    assert!(err.contains("validation failed"), "unexpected error: {err}");
    assert!(
        store.list(dev_id).unwrap().is_empty(),
        "validation failure must not write any backups"
    );
}

#[test]
fn test_cli_restore_mismatch_does_not_save_safety_backup() {
    use hidra_core::backup::{DeviceSnapshot, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot};

    let state = Arc::new(Mutex::new(MockMouseState {
        dpi: 1600,
        rate_idx: 3,
        profile_slot: 1,
        profile_mode: ProfileMode::Onboard,
        buttons: vec![],
        permission_denied_on_open: false,
    }));
    let hid = MockLogitechBackend { state };
    let non_hid = empty_non_hid_backend();
    let service = hidra_ipc::LocalHidraServiceRef::new(&hid, &non_hid);
    let temp_dir = TempTestDir::new("restore-mismatch-no-safety");
    let store = FsBackupStore::new(temp_dir.path().to_path_buf());
    let dev_id = "046d:c094@usb-mouse-1";

    let existing_snapshot = DeviceSnapshot {
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        device_id: dev_id.to_string(),
        vendor_id: 0x046d,
        product_id: 0xc094,
        manufacturer: "Logitech".to_string(),
        model: "G PRO X SUPERLIGHT".to_string(),
        captured_at: "2026-01-01T00:00:00.000Z".to_string(),
        structured: StructuredSnapshot {
            dpi: Some(800),
            ..StructuredSnapshot::default()
        },
        vendor_blob: None,
    };
    let latest_path = store.save(&existing_snapshot).unwrap();
    let before_bytes = std::fs::read(&latest_path).unwrap();

    let mismatched_snapshot = DeviceSnapshot {
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        device_id: "1234:5678@other".to_string(),
        vendor_id: 0x1234,
        product_id: 0x5678,
        manufacturer: "Other".to_string(),
        model: "Other Mouse".to_string(),
        captured_at: "2026-01-02T00:00:00.000Z".to_string(),
        structured: StructuredSnapshot::default(),
        vendor_blob: None,
    };
    let mismatched_path = temp_dir.path().join("mismatched.json");
    std::fs::write(
        &mismatched_path,
        serde_json::to_vec_pretty(&mismatched_snapshot).unwrap(),
    )
    .unwrap();

    let err = run_with_service(
        Cli::try_parse_from([
            "hidra",
            "config",
            "restore",
            dev_id,
            "--backup",
            mismatched_path.to_str().unwrap(),
        ])
        .unwrap(),
        &service,
        Some(&store),
        None,
    )
    .unwrap_err();
    assert!(err.contains("backup mismatch"), "unexpected error: {err}");
    let after_bytes = std::fs::read(&latest_path).unwrap();
    assert_eq!(
        before_bytes, after_bytes,
        "mismatched restore must not overwrite latest.json"
    );
}

#[test]
fn test_cli_list_persists_updated_device_config_in_client() {
    use hidra_core::device_config::{
        DEVICE_CONFIG_SCHEMA_VERSION, DeviceConfigEntry, DeviceConfigFile, FsDeviceConfigStore,
    };
    use hidra_core::model::{DeviceType, DiscoveryResult};
    use hidra_ipc::{DiscoverOutcome, HidraService, IpcError, PongInfo};
    use std::collections::BTreeMap;

    struct MockDiscoverService {
        updated_config: DeviceConfigFile,
    }

    impl HidraService for MockDiscoverService {
        fn ping(&self) -> Result<PongInfo, IpcError> {
            unimplemented!()
        }

        fn discover(
            &self,
            _device_config: Option<DeviceConfigFile>,
        ) -> Result<DiscoverOutcome, IpcError> {
            Ok(DiscoverOutcome {
                result: DiscoveryResult {
                    hid: vec![],
                    non_hid: vec![],
                },
                updated_config: Some(self.updated_config.clone()),
            })
        }

        fn inspect(&self, _target: &str) -> Result<hidra_core::DeviceInspection, IpcError> {
            unimplemented!()
        }

        fn list_buttons(&self, _target: &str) -> Result<hidra_core::ButtonListReport, IpcError> {
            unimplemented!()
        }

        fn capture_snapshot(
            &self,
            _target: &str,
            _validate_changes: Option<&[ConfigChange]>,
        ) -> Result<hidra_core::CapturedDeviceSnapshot, IpcError> {
            unimplemented!()
        }

        fn apply_changes(
            &self,
            _target: &str,
            _changes: &[ConfigChange],
        ) -> Result<hidra_ipc::ApplyChangesOutcome, IpcError> {
            unimplemented!()
        }

        fn restore_snapshot(
            &self,
            _target: &str,
            _snapshot: &hidra_core::DeviceSnapshot,
        ) -> Result<hidra_ipc::RestoreSnapshotOutcome, IpcError> {
            unimplemented!()
        }
    }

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

    let service = MockDiscoverService {
        updated_config: expected_cfg.clone(),
    };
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

#[test]
fn test_cli_pins_canonical_device_id_across_multi_step_rpcs() {
    use hidra_core::backup::{DeviceSnapshot, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot};
    use hidra_core::session::{ButtonInfo, ButtonListReport};
    use hidra_ipc::{
        ApplyChangesOutcome, DiscoverOutcome, HidraService, IpcError, PongInfo,
        RestoreSnapshotOutcome,
    };

    const CANONICAL_ID: &str = "046d:c547@3-2.3:1";
    const ALIAS_TARGET: &str = "/dev/hidraw0";

    struct RecordingService {
        list_buttons_targets: Mutex<Vec<String>>,
        capture_targets: Mutex<Vec<String>>,
        apply_targets: Mutex<Vec<String>>,
        restore_targets: Mutex<Vec<String>>,
    }

    impl RecordingService {
        fn new() -> Self {
            Self {
                list_buttons_targets: Mutex::new(Vec::new()),
                capture_targets: Mutex::new(Vec::new()),
                apply_targets: Mutex::new(Vec::new()),
                restore_targets: Mutex::new(Vec::new()),
            }
        }

        fn sample_snapshot() -> DeviceSnapshot {
            DeviceSnapshot {
                schema_version: SNAPSHOT_SCHEMA_VERSION,
                device_id: CANONICAL_ID.to_string(),
                vendor_id: 0x046d,
                product_id: 0xc547,
                manufacturer: "Logitech".to_string(),
                model: "PRO X SUPERLIGHT".to_string(),
                captured_at: "2026-12-21T15:00:00.000Z".to_string(),
                structured: StructuredSnapshot {
                    dpi: Some(800),
                    ..StructuredSnapshot::default()
                },
                vendor_blob: None,
            }
        }
    }

    impl HidraService for RecordingService {
        fn ping(&self) -> Result<PongInfo, IpcError> {
            unimplemented!()
        }

        fn discover(
            &self,
            _device_config: Option<hidra_core::DeviceConfigFile>,
        ) -> Result<DiscoverOutcome, IpcError> {
            unimplemented!()
        }

        fn inspect(&self, _target: &str) -> Result<hidra_core::DeviceInspection, IpcError> {
            unimplemented!()
        }

        fn list_buttons(&self, target: &str) -> Result<ButtonListReport, IpcError> {
            self.list_buttons_targets
                .lock()
                .unwrap()
                .push(target.to_string());
            Ok(ButtonListReport {
                device_id: CANONICAL_ID.to_string(),
                buttons: vec![
                    ButtonInfo {
                        cid: 0x0053,
                        name: Some("back".to_string()),
                        task_id: Some(0x003E),
                        remappable: true,
                        group: 2,
                        group_mask: 0x03,
                        reporting_flags: 0,
                        remapped_to: None,
                    },
                    ButtonInfo {
                        cid: 0x0056,
                        name: Some("forward".to_string()),
                        task_id: Some(0x003F),
                        remappable: true,
                        group: 2,
                        group_mask: 0x03,
                        reporting_flags: 0,
                        remapped_to: None,
                    },
                ],
            })
        }

        fn capture_snapshot(
            &self,
            target: &str,
            _validate_changes: Option<&[ConfigChange]>,
        ) -> Result<hidra_core::CapturedDeviceSnapshot, IpcError> {
            self.capture_targets
                .lock()
                .unwrap()
                .push(target.to_string());
            Ok(hidra_core::CapturedDeviceSnapshot {
                device_id: CANONICAL_ID.to_string(),
                snapshot: Self::sample_snapshot(),
            })
        }

        fn apply_changes(
            &self,
            target: &str,
            changes: &[ConfigChange],
        ) -> Result<ApplyChangesOutcome, IpcError> {
            self.apply_targets.lock().unwrap().push(target.to_string());
            Ok(ApplyChangesOutcome {
                device_id: target.to_string(),
                applied_changes: changes.to_vec(),
                notes: vec![],
            })
        }

        fn restore_snapshot(
            &self,
            target: &str,
            _snapshot: &DeviceSnapshot,
        ) -> Result<RestoreSnapshotOutcome, IpcError> {
            self.restore_targets
                .lock()
                .unwrap()
                .push(target.to_string());
            Ok(RestoreSnapshotOutcome {
                device_id: target.to_string(),
                notes: vec![],
            })
        }
    }

    let service = RecordingService::new();
    let temp_dir = TempTestDir::new("canonical-device-id-pinning");
    let store = FsBackupStore::new(temp_dir.path().to_path_buf());

    // 1. dpi set with alias target pins canonical ID for apply_changes
    let dpi_out = run_with_service(
        Cli::try_parse_from(["hidra", "dpi", "set", ALIAS_TARGET, "1600"]).unwrap(),
        &service,
        Some(&store),
        None,
    )
    .unwrap();
    assert!(dpi_out.contains(&format!("Updated {CANONICAL_ID}")));
    assert_eq!(*service.capture_targets.lock().unwrap(), vec![ALIAS_TARGET]);
    assert_eq!(*service.apply_targets.lock().unwrap(), vec![CANONICAL_ID]);

    // 2. config restore with alias target pins canonical ID for restore_snapshot
    let restore_out = run_with_service(
        Cli::try_parse_from(["hidra", "config", "restore", ALIAS_TARGET]).unwrap(),
        &service,
        Some(&store),
        None,
    )
    .unwrap();
    assert!(restore_out.contains(&format!("Restored {CANONICAL_ID}")));
    assert_eq!(*service.restore_targets.lock().unwrap(), vec![CANONICAL_ID]);

    // 3. button map & reset with alias target pin canonical ID for capture_snapshot and apply_changes
    run_with_service(
        Cli::try_parse_from(["hidra", "button", "map", ALIAS_TARGET, "back", "forward"]).unwrap(),
        &service,
        Some(&store),
        None,
    )
    .unwrap();
    run_with_service(
        Cli::try_parse_from(["hidra", "button", "reset", ALIAS_TARGET, "back"]).unwrap(),
        &service,
        Some(&store),
        None,
    )
    .unwrap();

    assert_eq!(
        *service.list_buttons_targets.lock().unwrap(),
        vec![ALIAS_TARGET, ALIAS_TARGET]
    );
    assert_eq!(
        *service.capture_targets.lock().unwrap(),
        vec![ALIAS_TARGET, ALIAS_TARGET, CANONICAL_ID, CANONICAL_ID]
    );
    assert_eq!(
        *service.apply_targets.lock().unwrap(),
        vec![CANONICAL_ID, CANONICAL_ID, CANONICAL_ID]
    );
}

struct MockSaveService {
    active_slot: Option<u8>,
    profile_mode: Option<ProfileMode>,
    dpi_telemetry: Option<hidra_core::capabilities::DpiTelemetry>,
    notes: Vec<String>,
    save_calls: Mutex<Vec<String>>,
    saved_slots: Mutex<Vec<Option<u8>>>,
    saved_dpi_stages: Mutex<Vec<Option<hidra_core::DpiStageConfig>>>,
    inspect_calls: Mutex<Vec<String>>,
}

impl MockSaveService {
    fn new(active_slot: Option<u8>, profile_mode: Option<ProfileMode>, notes: Vec<String>) -> Self {
        Self {
            active_slot,
            profile_mode,
            dpi_telemetry: None,
            notes,
            save_calls: Mutex::new(Vec::new()),
            saved_slots: Mutex::new(Vec::new()),
            saved_dpi_stages: Mutex::new(Vec::new()),
            inspect_calls: Mutex::new(Vec::new()),
        }
    }

    fn with_dpi_stages(
        active_slot: Option<u8>,
        profile_mode: Option<ProfileMode>,
        stages: hidra_core::DpiStageConfig,
    ) -> Self {
        Self {
            active_slot,
            profile_mode,
            dpi_telemetry: Some(hidra_core::capabilities::DpiTelemetry {
                current: 400,
                default: Some(400),
                stages: Some(stages),
            }),
            notes: vec![],
            save_calls: Mutex::new(Vec::new()),
            saved_slots: Mutex::new(Vec::new()),
            saved_dpi_stages: Mutex::new(Vec::new()),
            inspect_calls: Mutex::new(Vec::new()),
        }
    }
}

impl HidraService for MockSaveService {
    fn ping(&self) -> Result<hidra_ipc::PongInfo, IpcError> {
        unimplemented!()
    }

    fn discover(
        &self,
        _device_config: Option<hidra_core::DeviceConfigFile>,
    ) -> Result<hidra_ipc::DiscoverOutcome, IpcError> {
        unimplemented!()
    }

    fn inspect(&self, target: &str) -> Result<hidra_core::DeviceInspection, IpcError> {
        use hidra_core::capabilities::{
            DeviceInspection, DeviceTelemetry, InspectedDevice, ProfileSummary,
        };
        use hidra_core::model::{DeviceProtocol, DeviceType, HidDevice};

        self.inspect_calls.lock().unwrap().push(target.to_string());
        Ok(DeviceInspection {
            device: InspectedDevice::Hid(HidDevice {
                id: "046d:c094@usb-mouse-1".to_string(),
                vendor_id: 0x046d,
                product_id: 0xc094,
                manufacturer: "Logitech".to_string(),
                model: "G PRO X SUPERLIGHT".to_string(),
                protocol: DeviceProtocol::Vendor {
                    name: "HID++".to_string(),
                    version: Some("4.5".to_string()),
                },
                device_type: Some(DeviceType::Mouse),
                path: "/dev/hidraw0".to_string(),
                slot: Some(1),
                warning: None,
                configurable: false,
            }),
            capabilities: vec![],
            telemetry: DeviceTelemetry {
                dpi: self.dpi_telemetry.clone(),
                profile: Some(ProfileSummary {
                    active_slot: self.active_slot,
                    mode: self.profile_mode,
                    name: Some("Default".to_string()),
                }),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        })
    }

    fn list_buttons(&self, _target: &str) -> Result<hidra_core::ButtonListReport, IpcError> {
        unimplemented!()
    }

    fn capture_snapshot(
        &self,
        _target: &str,
        _validate_changes: Option<&[ConfigChange]>,
    ) -> Result<hidra_core::CapturedDeviceSnapshot, IpcError> {
        unimplemented!()
    }

    fn apply_changes(
        &self,
        _target: &str,
        _changes: &[ConfigChange],
    ) -> Result<hidra_ipc::ApplyChangesOutcome, IpcError> {
        unimplemented!()
    }

    fn restore_snapshot(
        &self,
        _target: &str,
        _snapshot: &hidra_core::DeviceSnapshot,
    ) -> Result<hidra_ipc::RestoreSnapshotOutcome, IpcError> {
        unimplemented!()
    }

    fn save_to_onboard(
        &self,
        target: &str,
        slot: Option<u8>,
        dpi_stages: Option<&hidra_core::DpiStageConfig>,
    ) -> Result<hidra_ipc::OnboardSavedOutcome, IpcError> {
        self.save_calls.lock().unwrap().push(target.to_string());
        self.saved_slots.lock().unwrap().push(slot);
        self.saved_dpi_stages
            .lock()
            .unwrap()
            .push(dpi_stages.cloned());
        Ok(hidra_ipc::OnboardSavedOutcome {
            device_id: "046d:c094@usb-mouse-1".to_string(),
            slot: slot.or(self.active_slot).unwrap_or(1),
            notes: self.notes.clone(),
        })
    }
}

#[test]
fn test_profile_save_with_yes_succeeds_text_and_json() {
    let dev_id = "046d:c094@usb-mouse-1";
    let note = "Saved while in Host mode; changes apply after switching to Onboard mode.";
    let service = MockSaveService::new(Some(2), Some(ProfileMode::Onboard), vec![note.to_string()]);

    let text_out = run_with_service(
        Cli::try_parse_from(["hidra", "profile", "save", dev_id, "--yes"]).unwrap(),
        &service,
        None,
        None,
    )
    .unwrap();
    assert!(
        text_out.contains("Profile 2"),
        "expected text output to mention Profile 2, got: {text_out}"
    );
    assert!(text_out.contains(dev_id));
    assert!(text_out.contains(note));

    let json_out = run_with_service(
        Cli::try_parse_from(["hidra", "profile", "save", dev_id, "-y", "--json"]).unwrap(),
        &service,
        None,
        None,
    )
    .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json_out).unwrap();
    assert_eq!(parsed["device_id"], dev_id);
    assert_eq!(parsed["slot"], 2);
    assert_eq!(parsed["notes"], serde_json::json!([note]));

    assert_eq!(
        *service.save_calls.lock().unwrap(),
        vec![dev_id.to_string(), dev_id.to_string()]
    );
}

#[test]
fn test_profile_save_json_without_yes_fails_without_writing() {
    let dev_id = "046d:c094@usb-mouse-1";
    let service = MockSaveService::new(Some(1), Some(ProfileMode::Onboard), vec![]);

    let err = run_with_service(
        Cli::try_parse_from(["hidra", "profile", "save", dev_id, "--json"]).unwrap(),
        &service,
        None,
        None,
    )
    .unwrap_err();
    assert!(
        err.contains("--yes"),
        "expected error message instructing --yes, got: {err}"
    );
    assert!(
        service.save_calls.lock().unwrap().is_empty(),
        "save_to_onboard must not be called when --json is passed without --yes"
    );
    assert!(
        service.inspect_calls.lock().unwrap().is_empty(),
        "inspect must not be called when --json is passed without --yes"
    );
}

#[test]
fn test_profile_save_interactive_confirm_yes_writes_and_no_cancels() {
    use std::io::Cursor;

    let dev_id = "046d:c094@usb-mouse-1";

    // Host mode + "y" proceeds and prints Host-mode note + active slot prompt.
    let service_yes = MockSaveService::new(Some(2), Some(ProfileMode::Host), vec![]);
    let mut out_yes = Vec::new();
    let res_yes = run_profile_save(
        dev_id,
        ProfileSaveOptions {
            slot: None,
            dpi_slots: None,
            default_dpi_slot: None,
            switched_dpi_slot: None,
            yes: false,
            json: false,
        },
        &service_yes,
        true,
        &mut Cursor::new(b"y\n"),
        &mut out_yes,
    )
    .unwrap();
    let prompt_yes = String::from_utf8(out_yes).unwrap();
    assert!(
        prompt_yes.contains("Overwrite onboard Profile 2? [y/N]: "),
        "unexpected prompt: {prompt_yes}"
    );
    assert!(
        prompt_yes.contains("Host mode"),
        "expected Host mode note in prompt, got: {prompt_yes}"
    );
    assert!(res_yes.contains("Profile 2"));
    assert_eq!(*service_yes.save_calls.lock().unwrap(), vec![dev_id]);

    // Onboard mode + "yes" proceeds without Host-mode note.
    let service_yes_word = MockSaveService::new(Some(1), Some(ProfileMode::Onboard), vec![]);
    let mut out_yes_word = Vec::new();
    run_profile_save(
        dev_id,
        ProfileSaveOptions {
            slot: None,
            dpi_slots: None,
            default_dpi_slot: None,
            switched_dpi_slot: None,
            yes: false,
            json: false,
        },
        &service_yes_word,
        true,
        &mut Cursor::new(b"YES\n"),
        &mut out_yes_word,
    )
    .unwrap();
    let prompt_onboard = String::from_utf8(out_yes_word).unwrap();
    assert!(prompt_onboard.contains("Overwrite onboard Profile 1? [y/N]: "));
    assert!(
        !prompt_onboard.contains("Host mode"),
        "did not expect Host mode note for Onboard mode: {prompt_onboard}"
    );
    assert_eq!(*service_yes_word.save_calls.lock().unwrap(), vec![dev_id]);

    // "n" cancels without calling save_to_onboard.
    let service_no = MockSaveService::new(Some(2), Some(ProfileMode::Host), vec![]);
    let mut out_no = Vec::new();
    let res_no = run_profile_save(
        dev_id,
        ProfileSaveOptions {
            slot: None,
            dpi_slots: None,
            default_dpi_slot: None,
            switched_dpi_slot: None,
            yes: false,
            json: false,
        },
        &service_no,
        true,
        &mut Cursor::new(b"n\n"),
        &mut out_no,
    )
    .unwrap();
    assert!(res_no.to_ascii_lowercase().contains("cancel"));
    assert!(service_no.save_calls.lock().unwrap().is_empty());

    // Empty input cancels without calling save_to_onboard.
    let service_empty = MockSaveService::new(Some(2), Some(ProfileMode::Onboard), vec![]);
    let mut out_empty = Vec::new();
    let res_empty = run_profile_save(
        dev_id,
        ProfileSaveOptions {
            slot: None,
            dpi_slots: None,
            default_dpi_slot: None,
            switched_dpi_slot: None,
            yes: false,
            json: false,
        },
        &service_empty,
        true,
        &mut Cursor::new(b"\n"),
        &mut out_empty,
    )
    .unwrap();
    assert!(res_empty.to_ascii_lowercase().contains("cancel"));
    assert!(service_empty.save_calls.lock().unwrap().is_empty());
}

#[test]
fn test_profile_save_non_interactive_without_yes_fails_without_writing() {
    use std::io::Cursor;

    let dev_id = "046d:c094@usb-mouse-1";
    let service = MockSaveService::new(Some(1), Some(ProfileMode::Onboard), vec![]);
    let mut out = Vec::new();

    let err = run_profile_save(
        dev_id,
        ProfileSaveOptions {
            slot: None,
            dpi_slots: None,
            default_dpi_slot: None,
            switched_dpi_slot: None,
            yes: false,
            json: false,
        },
        &service,
        false,
        &mut Cursor::new(b"y\n"),
        &mut out,
    )
    .unwrap_err();
    assert!(
        err.contains("--yes"),
        "expected error message instructing --yes, got: {err}"
    );
    assert!(service.save_calls.lock().unwrap().is_empty());
    assert!(service.inspect_calls.lock().unwrap().is_empty());
}

#[test]
fn test_inspect_formats_dpi_stages_in_text_and_json() {
    use hidra_core::capabilities::{
        DeviceInspection, DeviceTelemetry, DpiStageConfig, DpiTelemetry, InspectedDevice,
    };
    use hidra_core::model::{DeviceProtocol, DeviceType, HidDevice};

    let stages = DpiStageConfig {
        slots: vec![Some(400), Some(800), Some(1600), Some(3200), None],
        default_index: 0,
        switched_index: Some(2),
        has_cycle_control: true,
        has_shift_control: true,
    };
    let inspection = DeviceInspection {
        device: InspectedDevice::Hid(HidDevice {
            id: "046d:c094@usb-mouse-1".to_string(),
            vendor_id: 0x046d,
            product_id: 0xc094,
            manufacturer: "Logitech".to_string(),
            model: "G502".to_string(),
            protocol: DeviceProtocol::Vendor {
                name: "HID++ 2.0".to_string(),
                version: Some("HID++ 4.5".to_string()),
            },
            device_type: Some(DeviceType::Mouse),
            path: "/dev/hidraw0".to_string(),
            slot: Some(1),
            warning: None,
            configurable: false,
        }),
        capabilities: vec![],
        telemetry: DeviceTelemetry {
            dpi: Some(DpiTelemetry {
                current: 400,
                default: Some(400),
                stages: Some(stages.clone()),
            }),
            ..DeviceTelemetry::default()
        },
        warnings: vec![],
    };

    let text = format::format_inspection(&inspection);
    assert!(
        text.contains("DPI Stages:"),
        "missing DPI Stages in:\n{text}"
    );
    assert!(
        text.contains("[1] 400 (default)"),
        "missing slot 1 in:\n{text}"
    );
    assert!(text.contains("[2] 800"), "missing slot 2 in:\n{text}");
    assert!(
        text.contains("[3] 1600 (shift)"),
        "missing slot 3 in:\n{text}"
    );
    assert!(text.contains("[4] 3200"), "missing slot 4 in:\n{text}");
    assert!(text.contains("[5] off"), "missing slot 5 in:\n{text}");
    assert!(text.contains("cycle"), "missing cycle control in:\n{text}");
    assert!(text.contains("shift"), "missing shift control in:\n{text}");

    let json = format::format_inspection_json(&inspection).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(
        parsed["telemetry"]["dpi"]["stages"],
        serde_json::to_value(&stages).unwrap()
    );
}

#[test]
fn test_profile_save_parses_dpi_slots_default_and_switched_1_based() {
    let dev_id = "046d:c094@usb-mouse-1";
    let service = MockSaveService::new(Some(1), Some(ProfileMode::Onboard), vec![]);

    run_with_service(
        Cli::try_parse_from([
            "hidra",
            "profile",
            "save",
            dev_id,
            "--dpi-slots",
            "400,800,1600,3200,off",
            "--default-dpi-slot",
            "1",
            "--switched-dpi-slot",
            "3",
            "--yes",
        ])
        .unwrap(),
        &service,
        None,
        None,
    )
    .unwrap();

    let saved = service.saved_dpi_stages.lock().unwrap();
    assert_eq!(saved.len(), 1);
    let stages = saved[0].as_ref().expect("expected dpi_stages to be Some");
    assert_eq!(
        stages.slots,
        vec![Some(400), Some(800), Some(1600), Some(3200), None]
    );
    assert_eq!(stages.default_index, 0);
    assert_eq!(stages.switched_index, Some(2));
}

#[test]
fn test_profile_save_index_only_update_uses_active_slot_stages() {
    use hidra_core::capabilities::DpiStageConfig;

    let dev_id = "046d:c094@usb-mouse-1";
    let existing = DpiStageConfig {
        slots: vec![Some(400), Some(800), Some(1600), None, None],
        default_index: 0,
        switched_index: Some(2),
        has_cycle_control: true,
        has_shift_control: true,
    };
    let service = MockSaveService::with_dpi_stages(Some(1), Some(ProfileMode::Onboard), existing);

    run_with_service(
        Cli::try_parse_from([
            "hidra",
            "profile",
            "save",
            dev_id,
            "--default-dpi-slot",
            "2",
            "--yes",
        ])
        .unwrap(),
        &service,
        None,
        None,
    )
    .unwrap();

    assert_eq!(*service.inspect_calls.lock().unwrap(), vec![dev_id]);
    let saved = service.saved_dpi_stages.lock().unwrap();
    let stages = saved[0].as_ref().expect("expected patched dpi_stages");
    assert_eq!(
        stages.slots,
        vec![Some(400), Some(800), Some(1600), None, None]
    );
    assert_eq!(stages.default_index, 1);
    assert_eq!(stages.switched_index, Some(2));
    assert!(stages.has_cycle_control);
    assert!(stages.has_shift_control);
}

#[test]
fn test_profile_save_rejects_index_only_update_on_non_active_slot() {
    use hidra_core::capabilities::DpiStageConfig;

    let dev_id = "046d:c094@usb-mouse-1";
    let existing = DpiStageConfig {
        slots: vec![Some(400), Some(800), Some(1600)],
        default_index: 0,
        switched_index: None,
        has_cycle_control: true,
        has_shift_control: false,
    };
    let service = MockSaveService::with_dpi_stages(Some(1), Some(ProfileMode::Onboard), existing);

    let err = run_with_service(
        Cli::try_parse_from([
            "hidra",
            "profile",
            "save",
            dev_id,
            "--slot",
            "2",
            "--default-dpi-slot",
            "1",
            "--yes",
        ])
        .unwrap(),
        &service,
        None,
        None,
    )
    .unwrap_err();
    assert!(
        err.contains("--dpi-slots"),
        "expected error instructing to pass --dpi-slots, got: {err}"
    );
    assert!(
        service.save_calls.lock().unwrap().is_empty(),
        "save_to_onboard must not be called for non-active slot index-only update"
    );
}

#[test]
fn test_profile_save_rejects_invalid_dpi_slots_list() {
    assert!(parse_dpi_slots("0,800").is_err());
    assert!(parse_dpi_slots("65535,800").is_err());
    assert!(parse_dpi_slots("400,abc").is_err());
    assert!(parse_dpi_slots("off,-").is_err());
    assert!(parse_dpi_slots("").is_err());
    assert!(parse_dpi_slots("400,,800").is_err());

    let dev_id = "046d:c094@usb-mouse-1";
    let service = MockSaveService::new(Some(1), Some(ProfileMode::Onboard), vec![]);

    let err_zero_idx = run_with_service(
        Cli::try_parse_from([
            "hidra",
            "profile",
            "save",
            dev_id,
            "--dpi-slots",
            "400,800",
            "--default-dpi-slot",
            "0",
            "--yes",
        ])
        .unwrap(),
        &service,
        None,
        None,
    )
    .unwrap_err();
    assert!(
        err_zero_idx.contains("1-based") || err_zero_idx.contains("0"),
        "unexpected error for slot index 0: {err_zero_idx}"
    );
    assert!(service.save_calls.lock().unwrap().is_empty());
}

struct MockLightingService {
    device_id: String,
    capabilities: Vec<hidra_core::capabilities::DeviceCapability>,
    lighting: Option<hidra_core::capabilities::LightingTelemetry>,
    applied_changes: Mutex<Vec<Vec<ConfigChange>>>,
}

impl MockLightingService {
    fn with_lighting() -> Self {
        use hidra_core::capabilities::{
            DeviceCapability, LightingEffect, LightingTelemetry, LightingZoneInfo,
            LightingZoneState, RgbColor,
        };
        Self {
            device_id: "1234:5678@usb-mouse-1".to_string(),
            capabilities: vec![DeviceCapability::Lighting],
            lighting: Some(LightingTelemetry {
                enabled: true,
                zones: vec![LightingZoneInfo {
                    index: 0,
                    name: "logo".to_string(),
                    supported_effects: vec![
                        LightingEffect::Off,
                        LightingEffect::Static,
                        LightingEffect::Breathing,
                        LightingEffect::Wave,
                        LightingEffect::Spectrum,
                        LightingEffect::Reactive,
                    ],
                    supports_per_zone_color: true,
                }],
                states: vec![LightingZoneState {
                    index: 0,
                    enabled: true,
                    effect: LightingEffect::Static,
                    primary_color: Some(RgbColor {
                        r: 0x10,
                        g: 0xB9,
                        b: 0x81,
                    }),
                    secondary_color: None,
                    brightness: Some(80),
                    speed: Some(50),
                }],
                sleep_on_idle_supported: true,
                sleep_on_idle_enabled: Some(false),
                onboard_supported: true,
            }),
            applied_changes: Mutex::new(Vec::new()),
        }
    }

    fn without_lighting() -> Self {
        Self {
            device_id: "1234:5678@usb-mouse-2".to_string(),
            capabilities: vec![],
            lighting: None,
            applied_changes: Mutex::new(Vec::new()),
        }
    }
}

impl HidraService for MockLightingService {
    fn ping(&self) -> Result<hidra_ipc::PongInfo, IpcError> {
        unimplemented!()
    }

    fn discover(
        &self,
        _initial_config: Option<hidra_core::DeviceConfigFile>,
    ) -> Result<hidra_ipc::DiscoverOutcome, IpcError> {
        unimplemented!()
    }

    fn inspect(&self, _target: &str) -> Result<hidra_core::DeviceInspection, IpcError> {
        use hidra_core::capabilities::{DeviceInspection, DeviceTelemetry, InspectedDevice};
        use hidra_core::model::{DeviceProtocol, DeviceType, HidDevice};

        Ok(DeviceInspection {
            device: InspectedDevice::Hid(HidDevice {
                id: self.device_id.clone(),
                vendor_id: 0x1234,
                product_id: 0x5678,
                manufacturer: "Acme".to_string(),
                model: "Pro Mouse".to_string(),
                protocol: DeviceProtocol::UsbHid,
                device_type: Some(DeviceType::Mouse),
                path: "/dev/hidraw0".to_string(),
                slot: None,
                warning: None,
                configurable: false,
            }),
            capabilities: self.capabilities.clone(),
            telemetry: DeviceTelemetry {
                lighting: self.lighting.clone(),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        })
    }

    fn list_buttons(&self, _target: &str) -> Result<hidra_core::ButtonListReport, IpcError> {
        unimplemented!()
    }

    fn capture_snapshot(
        &self,
        _target: &str,
        _validate_changes: Option<&[ConfigChange]>,
    ) -> Result<hidra_core::CapturedDeviceSnapshot, IpcError> {
        use hidra_core::CapturedDeviceSnapshot;
        use hidra_core::backup::{DeviceSnapshot, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot};

        Ok(CapturedDeviceSnapshot {
            device_id: self.device_id.clone(),
            snapshot: DeviceSnapshot {
                schema_version: SNAPSHOT_SCHEMA_VERSION,
                device_id: self.device_id.clone(),
                vendor_id: 0x1234,
                product_id: 0x5678,
                manufacturer: "Acme".to_string(),
                model: "Pro Mouse".to_string(),
                captured_at: "2026-12-30T20:00:00.000Z".to_string(),
                structured: StructuredSnapshot {
                    lighting: self.lighting.clone(),
                    ..StructuredSnapshot::default()
                },
                vendor_blob: None,
            },
        })
    }

    fn apply_changes(
        &self,
        _target: &str,
        changes: &[ConfigChange],
    ) -> Result<hidra_ipc::ApplyChangesOutcome, IpcError> {
        self.applied_changes.lock().unwrap().push(changes.to_vec());
        Ok(hidra_ipc::ApplyChangesOutcome {
            device_id: self.device_id.clone(),
            applied_changes: changes.to_vec(),
            notes: vec![],
        })
    }

    fn restore_snapshot(
        &self,
        _target: &str,
        _snapshot: &hidra_core::DeviceSnapshot,
    ) -> Result<hidra_ipc::RestoreSnapshotOutcome, IpcError> {
        unimplemented!()
    }

    fn save_to_onboard(
        &self,
        _target: &str,
        _slot: Option<u8>,
        _dpi_stages: Option<&hidra_core::DpiStageConfig>,
    ) -> Result<hidra_ipc::OnboardSavedOutcome, IpcError> {
        unimplemented!()
    }
}

#[test]
fn test_format_inspection_renders_and_omits_lighting_summary() {
    let with_lighting = MockLightingService::with_lighting();
    let inspection = with_lighting.inspect(&with_lighting.device_id).unwrap();
    let text = format::format_inspection(&inspection);
    assert!(
        text.contains("Lighting:"),
        "expected Lighting: section, got:\n{text}"
    );
    assert!(text.contains("#10B981"), "expected hex color, got:\n{text}");
    assert!(
        text.contains("Static"),
        "expected effect name, got:\n{text}"
    );
    assert!(text.contains("80%"), "expected brightness, got:\n{text}");
    assert!(text.contains("50%"), "expected speed, got:\n{text}");
    assert!(
        text.to_ascii_lowercase().contains("sleep"),
        "expected sleep-on-idle, got:\n{text}"
    );
    assert!(
        text.to_ascii_lowercase().contains("onboard"),
        "expected onboard support, got:\n{text}"
    );

    let json = format::format_inspection_json(&inspection).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert!(parsed["telemetry"]["lighting"].is_object());

    let without_lighting = MockLightingService::without_lighting();
    let empty_inspection = without_lighting
        .inspect(&without_lighting.device_id)
        .unwrap();
    let empty_text = format::format_inspection(&empty_inspection);
    assert!(
        !empty_text.contains("Lighting:"),
        "expected no Lighting: section when None, got:\n{empty_text}"
    );
}

#[test]
fn test_lighting_set_parses_hex_rejects_invalid_and_submits_exact_change() {
    use hidra_core::capabilities::{LightingEffect, RgbColor};

    let tmp = TempTestDir::new("lighting-set");
    let store = FsBackupStore::new(tmp.path().to_path_buf());
    let service = MockLightingService::with_lighting();

    let out = run_with_service(
        Cli::try_parse_from([
            "hidra",
            "lighting",
            "set",
            &service.device_id,
            "--zone",
            "0",
            "--effect",
            "static",
            "--color",
            "#10B981",
            "--secondary-color",
            "#3B82F6",
            "--brightness",
            "80",
            "--speed",
            "50",
        ])
        .unwrap(),
        &service,
        Some(&store),
        None,
    )
    .unwrap();
    assert!(out.contains(&service.device_id));

    let applied = service.applied_changes.lock().unwrap();
    assert_eq!(applied.len(), 1);
    assert_eq!(
        applied[0],
        vec![ConfigChange::SetLighting {
            zone_index: Some(0),
            enabled: true,
            effect: LightingEffect::Static,
            primary_color: Some(RgbColor {
                r: 0x10,
                g: 0xB9,
                b: 0x81,
            }),
            secondary_color: Some(RgbColor {
                r: 0x3B,
                g: 0x82,
                b: 0xF6,
            }),
            brightness: Some(80),
            speed: Some(50),
        }]
    );
    drop(applied);

    // Invalid hex color rejected cleanly.
    let err = run_with_service(
        Cli::try_parse_from([
            "hidra",
            "lighting",
            "set",
            &service.device_id,
            "--effect",
            "static",
            "--color",
            "not-a-color",
        ])
        .unwrap(),
        &service,
        Some(&store),
        None,
    )
    .unwrap_err();
    assert!(
        err.to_ascii_lowercase().contains("hex") || err.to_ascii_lowercase().contains("color"),
        "expected invalid color error, got: {err}"
    );

    // Unsupported effect rejected by clap parsing.
    assert!(
        Cli::try_parse_from([
            "hidra",
            "lighting",
            "set",
            &service.device_id,
            "--effect",
            "rainbow-unicorn",
        ])
        .is_err()
    );
}

#[test]
fn test_lighting_sleep_on_idle_submits_exact_change() {
    let tmp = TempTestDir::new("lighting-sleep");
    let store = FsBackupStore::new(tmp.path().to_path_buf());
    let service = MockLightingService::with_lighting();

    run_with_service(
        Cli::try_parse_from([
            "hidra",
            "lighting",
            "sleep-on-idle",
            &service.device_id,
            "on",
        ])
        .unwrap(),
        &service,
        Some(&store),
        None,
    )
    .unwrap();

    let applied = service.applied_changes.lock().unwrap();
    assert_eq!(applied.len(), 1);
    assert_eq!(
        applied[0],
        vec![ConfigChange::SetLightingSleepOnIdle { enabled: true }]
    );
}

#[test]
fn test_lighting_commands_fail_cleanly_without_lighting_capability() {
    let tmp = TempTestDir::new("lighting-unsupported");
    let store = FsBackupStore::new(tmp.path().to_path_buf());
    let service = MockLightingService::without_lighting();

    for args in [
        vec!["hidra", "lighting", "get", &service.device_id],
        vec!["hidra", "lighting", "on", &service.device_id],
        vec!["hidra", "lighting", "off", &service.device_id],
        vec![
            "hidra",
            "lighting",
            "set",
            &service.device_id,
            "--effect",
            "static",
        ],
        vec![
            "hidra",
            "lighting",
            "sleep-on-idle",
            &service.device_id,
            "on",
        ],
    ] {
        let err = run_with_service(
            Cli::try_parse_from(args.clone()).unwrap(),
            &service,
            Some(&store),
            None,
        )
        .unwrap_err();
        assert!(
            err.to_ascii_lowercase().contains("lighting"),
            "expected lighting unsupported error for {args:?}, got: {err}"
        );
    }
    assert!(service.applied_changes.lock().unwrap().is_empty());
}
