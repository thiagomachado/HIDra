use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use clap::Parser;
use hidra_core::backup::{BackupStore, FsBackupStore};
use hidra_core::capabilities::ProfileMode;
use rstest::rstest;

use crate::cli::{
    ButtonCommands, Cli, CliProfileMode, Commands, ConfigCommands, DpiCommands, ProfileCommands,
    RateCommands,
};
use crate::commands::{run_with_backends_and_store, run_with_service};
use crate::parse::command_requires_backup_store;
use crate::test_support::{
    ButtonRecord, MockLogitechBackend, MockMouseState, StubHidBackend, TempTestDir,
    empty_non_hid_backend, sample_non_hid_backend,
};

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
fn test_cli_pins_canonical_device_id_across_multi_step_rpcs() {
    use hidra_core::backup::{DeviceSnapshot, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot};
    use hidra_core::session::{ButtonInfo, ButtonListReport};
    use hidra_ipc::test_support::FakeHidraService;
    use hidra_ipc::{ApplyChangesOutcome, RestoreSnapshotOutcome};
    use std::sync::Arc;

    const CANONICAL_ID: &str = "046d:c547@3-2.3:1";
    const ALIAS_TARGET: &str = "/dev/hidraw0";

    let list_buttons_targets = Arc::new(Mutex::new(Vec::new()));
    let capture_targets = Arc::new(Mutex::new(Vec::new()));
    let apply_targets = Arc::new(Mutex::new(Vec::new()));
    let restore_targets = Arc::new(Mutex::new(Vec::new()));

    let lb_log = Arc::clone(&list_buttons_targets);
    let cap_log = Arc::clone(&capture_targets);
    let app_log = Arc::clone(&apply_targets);
    let res_log = Arc::clone(&restore_targets);

    let service = FakeHidraService::default()
        .with_list_buttons(move |target| {
            lb_log.lock().unwrap().push(target.to_string());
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
        })
        .with_capture_snapshot(move |target, _| {
            cap_log.lock().unwrap().push(target.to_string());
            Ok(hidra_core::CapturedDeviceSnapshot {
                device_id: CANONICAL_ID.to_string(),
                snapshot: DeviceSnapshot {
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
                },
            })
        })
        .with_apply_changes(move |target, changes| {
            app_log.lock().unwrap().push(target.to_string());
            Ok(ApplyChangesOutcome {
                device_id: target.to_string(),
                applied_changes: changes.to_vec(),
                notes: vec![],
            })
        })
        .with_restore_snapshot(move |target, _| {
            res_log.lock().unwrap().push(target.to_string());
            Ok(RestoreSnapshotOutcome {
                device_id: target.to_string(),
                notes: vec![],
            })
        });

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
    assert_eq!(*capture_targets.lock().unwrap(), vec![ALIAS_TARGET]);
    assert_eq!(*apply_targets.lock().unwrap(), vec![CANONICAL_ID]);

    // 2. config restore with alias target pins canonical ID for restore_snapshot
    let restore_out = run_with_service(
        Cli::try_parse_from(["hidra", "config", "restore", ALIAS_TARGET]).unwrap(),
        &service,
        Some(&store),
        None,
    )
    .unwrap();
    assert!(restore_out.contains(&format!("Restored {CANONICAL_ID}")));
    assert_eq!(*restore_targets.lock().unwrap(), vec![CANONICAL_ID]);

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
        *list_buttons_targets.lock().unwrap(),
        vec![ALIAS_TARGET, ALIAS_TARGET]
    );
    assert_eq!(
        *capture_targets.lock().unwrap(),
        vec![ALIAS_TARGET, ALIAS_TARGET, CANONICAL_ID, CANONICAL_ID]
    );
    assert_eq!(
        *apply_targets.lock().unwrap(),
        vec![CANONICAL_ID, CANONICAL_ID, CANONICAL_ID]
    );
}
