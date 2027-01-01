use std::path::PathBuf;

use hidra_core::backend::TransportError;
use hidra_core::backup::{BackupEntry, BackupKind, SNAPSHOT_SCHEMA_VERSION};
use hidra_core::capabilities::{
    BatteryChargeState, BatteryLevel, BatteryStatus, DeviceCapability, DeviceInspection,
    DeviceTelemetry, DpiTelemetry, FirmwareComponent, FirmwareEntityType, FirmwareInfo,
    InspectedDevice, ProfileMode, ProfileSummary,
};
use hidra_core::model::{
    DeviceProtocol, DeviceType, DiscoveryResult, HidDevice, NonHidDevice, ProbeWarning,
};
use hidra_core::session::{
    BackupListReport, ButtonInfo, ButtonListReport, CommitReport, ConfigChange, RestoreReport,
    SessionError,
};
use rstest::rstest;

use super::*;
use crate::test_support::{sample_hid_devices, sample_non_hid_device};

fn permission_denied_hid_device() -> HidDevice {
    HidDevice {
        id: "046d:c547@hidraw4".into(),
        manufacturer: "Acme".into(),
        model: "USB Receiver".into(),
        vendor_id: 0x046d,
        product_id: 0xc547,
        protocol: DeviceProtocol::UsbHid,
        device_type: None,
        slot: None,
        path: "/dev/hidraw4".into(),
        warning: Some(ProbeWarning::PermissionDenied),
        configurable: false,
    }
}

fn vendor_without_version_hid_device() -> HidDevice {
    HidDevice {
        id: "feed:0001@hidraw7".into(),
        manufacturer: "Acme".into(),
        model: "Custom Pad".into(),
        vendor_id: 0xfeed,
        product_id: 0x0001,
        protocol: DeviceProtocol::Vendor {
            name: "CustomHID".into(),
            version: None,
        },
        device_type: None,
        slot: None,
        path: "/dev/hidraw7".into(),
        warning: None,
        configurable: false,
    }
}

#[rstest]
#[case::empty(
    DiscoveryResult { hid: vec![], non_hid: vec![] },
    false,
    &["No devices found.\n"],
    &["HID Devices:", "Non-HID Devices (Read-Only):"],
)]
#[case::hid_only_default(
    DiscoveryResult { hid: sample_hid_devices(), non_hid: vec![] },
    false,
    &[
        "ID",
        "MANUFACTURER",
        "MODEL",
        "PROTOCOL",
        "VID:PID",
        "046d:c547@3-2.3:1",
        "046d:0ab1@3-2.4",
        "Logitech",
        "PRO X SUPERLIGHT",
        "HID++ 2.0",
        "046d:c547",
        "Blue Microphones",
        "Yeti Nano",
        "USB/HID",
    ],
    &["SLOT", "PATH", "NOTE", "HID Devices:", "Non-HID Devices (Read-Only):"],
)]
#[case::hid_only_verbose(
    DiscoveryResult { hid: sample_hid_devices(), non_hid: vec![] },
    true,
    &["SLOT", "PATH", "NOTE", "HID++ 4.5", "/dev/hidraw4", "/dev/hidraw10"],
    &["HID Devices:"],
)]
#[case::hid_permission_denied_warning(
    DiscoveryResult { hid: vec![permission_denied_hid_device()], non_hid: vec![] },
    false,
    &["make install-daemon", "udevadm trigger --subsystem-match=hidraw", "Permission denied"],
    &["setcap", "cap_dac_override", "70-hidra.rules", "Logitech"],
)]
#[case::vendor_without_version_default(
    DiscoveryResult { hid: vec![vendor_without_version_hid_device()], non_hid: vec![] },
    false,
    &["CustomHID"],
    &[],
)]
#[case::vendor_without_version_verbose(
    DiscoveryResult { hid: vec![vendor_without_version_hid_device()], non_hid: vec![] },
    true,
    &["CustomHID"],
    &[],
)]
#[case::non_hid_only(
    DiscoveryResult { hid: vec![], non_hid: vec![sample_non_hid_device()] },
    false,
    &["Non-HID Devices (Read-Only):", "8BitDo", "Not configurable via HID"],
    &["HID Devices:"],
)]
fn formats_table_variants(
    #[case] result: DiscoveryResult,
    #[case] verbose: bool,
    #[case] expected_contains: &[&str],
    #[case] expected_absent: &[&str],
) {
    let out = format_table(&result, verbose);
    if result.hid.is_empty() && result.non_hid.is_empty() {
        assert_eq!(out, "No devices found.\n");
    }
    for needle in expected_contains {
        assert!(
            out.contains(needle),
            "expected output to contain {needle:?}, got:\n{out}"
        );
    }
    for needle in expected_absent {
        assert!(
            !out.contains(needle),
            "expected output not to contain {needle:?}, got:\n{out}"
        );
    }
}

#[test]
fn renders_valid_json_object() {
    let result = DiscoveryResult {
        hid: sample_hid_devices(),
        non_hid: vec![sample_non_hid_device()],
    };
    let json = format_json(&result).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed["hid"].as_array().unwrap().len(), 2);
    assert_eq!(parsed["hid"][0]["id"], "046d:c547@3-2.3:1");
    assert_eq!(parsed["hid"][0]["model"], "PRO X SUPERLIGHT");
    assert_eq!(parsed["hid"][0]["slot"], 1);
    assert_eq!(parsed["hid"][0]["protocol"]["Vendor"]["name"], "HID++ 2.0");
    assert_eq!(parsed["hid"][1]["id"], "046d:0ab1@3-2.4");
    assert_eq!(parsed["hid"][1]["protocol"], "UsbHid");
    assert_eq!(parsed["non_hid"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["non_hid"][0]["id"], "2dc8:3106@3-2.1");
    assert_eq!(parsed["non_hid"][0]["manufacturer"], "8BitDo");
    assert_eq!(parsed["non_hid"][0]["model"], "Ultimate 2.4G");
    assert_eq!(parsed["non_hid"][0]["protocol"], "XInput");
    assert_eq!(parsed["non_hid"][0]["status"], "Not configurable via HID");
}

#[test]
fn mixed_hid_and_non_hid_renders_separate_sections_and_verbose_columns() {
    let result = DiscoveryResult {
        hid: sample_hid_devices(),
        non_hid: vec![sample_non_hid_device()],
    };

    let default_out = format_table(&result, false);
    assert!(default_out.contains("HID Devices:"));
    assert!(default_out.contains("Non-HID Devices (Read-Only):"));
    assert!(default_out.contains("ID"));
    assert!(default_out.contains("2dc8:3106@3-2.1"));
    assert!(default_out.contains("STATUS"));
    assert!(default_out.contains("8BitDo"));
    assert!(default_out.contains("Ultimate 2.4G"));
    assert!(default_out.contains("XInput"));
    assert!(default_out.contains("2dc8:3106"));
    assert!(default_out.contains("Not configurable via HID"));
    assert!(!default_out.contains("FIRMWARE"));
    assert!(!default_out.contains("/sys/bus/usb/devices"));

    let verbose_out = format_table(&result, true);
    assert!(verbose_out.contains("FIRMWARE"));
    assert!(verbose_out.contains("02.00"));
    assert!(verbose_out.contains("/sys/bus/usb/devices/3-2.1"));
    let (_, non_hid_section) = verbose_out
        .split_once("Non-HID Devices (Read-Only):")
        .expect("missing non-HID section");
    assert!(!non_hid_section.contains("SLOT"));

    let mixed_with_warning = DiscoveryResult {
        hid: vec![permission_denied_hid_device()],
        non_hid: vec![sample_non_hid_device()],
    };
    let warning_out = format_table(&mixed_with_warning, false);
    let hint_idx = warning_out
        .find(PERMISSION_DENIED_HINT)
        .expect("missing permission denied hint");
    let non_hid_idx = warning_out
        .find("Non-HID Devices (Read-Only):")
        .expect("missing non-HID section");
    assert!(hint_idx < non_hid_idx);
}

#[test]
fn renders_usb_video_protocol_in_table_and_json() {
    let result = DiscoveryResult {
        hid: vec![],
        non_hid: vec![NonHidDevice {
            id: "1bcf:28c4@1-2".into(),
            manufacturer: "HX  210107".into(),
            model: "FHD Camera Microphone".into(),
            vendor_id: 0x1bcf,
            product_id: 0x28c4,
            bcd_device: Some("0111".into()),
            serial_number: None,
            protocol: DeviceProtocol::UsbVideo,
            device_type: Some(DeviceType::Webcam),
            path: "/sys/bus/usb/devices/1-2".into(),
            status: "Not configurable via HID".into(),
        }],
    };

    let table = format_table(&result, false);
    assert!(table.contains("Non-HID Devices (Read-Only):"));
    assert!(table.contains("FHD Camera Microphone"));
    assert!(table.contains("USB/Video"));
    assert!(table.contains("1bcf:28c4"));

    let json = format_json(&result).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed["non_hid"][0]["protocol"], "UsbVideo");
    assert_eq!(parsed["non_hid"][0]["device_type"], "Webcam");
}

#[rstest]
#[case::four_hex_digits(Some("0200"), "02.00")]
#[case::non_bcd_version(Some("1.2"), "1.2")]
#[case::none(None, "-")]
fn formats_bcd_device_variants_safely(#[case] input: Option<&str>, #[case] expected: &str) {
    assert_eq!(format_bcd_device(input), expected);
}

#[test]
fn formats_full_hid_inspection_text_and_json() {
    let inspection = DeviceInspection {
        device: InspectedDevice::Hid(HidDevice {
            id: "046d:c547@3-2.3:1".into(),
            manufacturer: "Logitech".into(),
            model: "PRO X SUPERLIGHT 2".into(),
            vendor_id: 0x046d,
            product_id: 0xc547,
            protocol: DeviceProtocol::Vendor {
                name: "HID++ 2.0".into(),
                version: Some("HID++ 4.5".into()),
            },
            device_type: Some(DeviceType::Mouse),
            slot: Some(1),
            path: "/dev/hidraw2".into(),
            warning: None,
            configurable: false,
        }),
        capabilities: vec![
            DeviceCapability::Battery,
            DeviceCapability::Firmware,
            DeviceCapability::Dpi {
                min: Some(100),
                max: Some(32000),
                step: Some(50),
                presets: vec![],
            },
            DeviceCapability::PollingRate {
                supported_hz: vec![125, 250, 500, 1000],
            },
            DeviceCapability::OnboardProfiles {
                slot_count: Some(5),
            },
            DeviceCapability::ButtonMapping,
        ],
        telemetry: DeviceTelemetry {
            battery: Some(BatteryStatus {
                percentage: Some(84),
                level: Some(BatteryLevel::Good),
                charging_state: BatteryChargeState::Discharging,
            }),
            firmware: Some(FirmwareInfo {
                components: vec![FirmwareComponent {
                    entity_type: FirmwareEntityType::Main,
                    prefix: Some("MPM".into()),
                    version: "32.01.B0015".into(),
                }],
            }),
            dpi: Some(DpiTelemetry {
                current: 1600,
                default: Some(800),
                stages: None,
            }),
            polling_rate_hz: Some(1000),
            profile: Some(ProfileSummary {
                active_slot: Some(1),
                name: None,
                mode: Some(ProfileMode::Onboard),
            }),
            lighting: None,
        },
        warnings: vec![],
    };

    let out = format_inspection(&inspection);
    assert!(out.contains("Device:       PRO X SUPERLIGHT 2 (Logitech)"));
    assert!(out.contains("ID:           046d:c547@3-2.3:1"));
    assert!(out.contains("VID:PID:      046d:c547"));
    assert!(out.contains("Type:         Mouse"));
    assert!(out.contains("Protocol:     HID++ 4.5"));
    assert!(out.contains("Path:         /dev/hidraw2 (slot 1)"));
    assert!(out.contains("Capabilities:"));
    assert!(out.contains("  - Battery"));
    assert!(out.contains("  - Firmware"));
    assert!(out.contains("  - DPI (100-32000, step 50)"));
    assert!(out.contains("  - Polling Rate (125, 250, 500, 1000 Hz)"));
    assert!(out.contains("  - Onboard Profiles (5 slots)"));
    assert!(out.contains("  - Button Mapping"));
    assert!(out.contains("Telemetry:"));
    assert!(out.contains("Battery:"));
    assert!(out.contains("84%"));
    assert!(out.contains("Firmware:"));
    assert!(out.contains("MPM 32.01.B0015"));
    assert!(out.contains("DPI:"));
    assert!(out.contains("1600"));
    assert!(out.contains("Polling Rate:"));
    assert!(out.contains("1000 Hz"));
    assert!(out.contains("Profile:"));
    assert!(!out.contains("Warnings:"));

    let json = format_inspection_json(&inspection).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed["device"]["Hid"]["id"], "046d:c547@3-2.3:1");
    assert_eq!(parsed["capabilities"][2]["Dpi"]["max"], 32000);
    assert_eq!(parsed["telemetry"]["battery"]["percentage"], 84);
    assert_eq!(parsed["telemetry"]["polling_rate_hz"], 1000);
    assert_eq!(parsed["warnings"], serde_json::json!([]));
}

#[test]
fn formats_empty_capabilities_preset_dpi_non_hid_and_permission_denied_warning() {
    let empty_hid = DeviceInspection {
        device: InspectedDevice::Hid(HidDevice {
            id: "046d:0ab1@3-2.4".into(),
            manufacturer: "Blue Microphones".into(),
            model: "Yeti Nano".into(),
            vendor_id: 0x046d,
            product_id: 0x0ab1,
            protocol: DeviceProtocol::UsbHid,
            device_type: None,
            slot: Some(0xFF),
            path: "/dev/hidraw10".into(),
            warning: Some(ProbeWarning::PermissionDenied),
            configurable: false,
        }),
        capabilities: vec![],
        telemetry: DeviceTelemetry::default(),
        warnings: vec![ProbeWarning::PermissionDenied],
    };

    let empty_out = format_inspection(&empty_hid);
    assert!(empty_out.contains("Path:         /dev/hidraw10\n"));
    assert!(!empty_out.contains("(slot 255)"));
    assert!(empty_out.contains("  None reported"));
    assert!(empty_out.contains("  No telemetry available"));
    assert!(empty_out.contains("Warnings:"));
    assert!(empty_out.contains("Permission denied"));
    assert!(empty_out.contains(PERMISSION_DENIED_HINT));

    let preset_dpi = DeviceInspection {
        device: InspectedDevice::Hid(HidDevice {
            id: "046d:c52b@3-1:1".into(),
            manufacturer: "Logitech".into(),
            model: "G305".into(),
            vendor_id: 0x046d,
            product_id: 0xc52b,
            protocol: DeviceProtocol::Vendor {
                name: "HID++ 2.0".into(),
                version: None,
            },
            device_type: Some(DeviceType::Mouse),
            slot: Some(1),
            path: "/dev/hidraw1".into(),
            warning: None,
            configurable: false,
        }),
        capabilities: vec![DeviceCapability::Dpi {
            min: Some(400),
            max: Some(3200),
            step: None,
            presets: vec![400, 800, 1600, 3200],
        }],
        telemetry: DeviceTelemetry::default(),
        warnings: vec![],
    };
    let preset_out = format_inspection(&preset_dpi);
    assert!(preset_out.contains("DPI (presets: 400, 800, 1600, 3200)"));

    let non_hid = DeviceInspection {
        device: InspectedDevice::NonHid(sample_non_hid_device()),
        capabilities: vec![DeviceCapability::Firmware],
        telemetry: DeviceTelemetry {
            firmware: Some(FirmwareInfo {
                components: vec![FirmwareComponent {
                    entity_type: FirmwareEntityType::Hardware,
                    prefix: Some("USB".into()),
                    version: "02.00".into(),
                }],
            }),
            ..DeviceTelemetry::default()
        },
        warnings: vec![],
    };
    let non_hid_out = format_inspection(&non_hid);
    assert!(non_hid_out.contains("Device:       Ultimate 2.4G (8BitDo)"));
    assert!(non_hid_out.contains("ID:           2dc8:3106@3-2.1"));
    assert!(non_hid_out.contains("Status:       Not configurable via HID"));
    assert!(non_hid_out.contains("USB 02.00"));
}

#[test]
fn formats_commit_restore_buttons_and_backups_text_and_json() {
    let commit = CommitReport {
        device_id: "046d:c547@3-2.3:1".into(),
        backup_path: PathBuf::from("/tmp/backups/20261219T134012481Z.json"),
        applied_changes: vec![
            ConfigChange::SetDpi { dpi: 1600 },
            ConfigChange::SetPollingRate { hz: 1000 },
            ConfigChange::SwitchProfileSlot { slot: 2 },
            ConfigChange::SetProfileMode {
                mode: ProfileMode::Host,
            },
            ConfigChange::RemapButton {
                source_cid: 0x0056,
                target_cid: 0x0053,
            },
            ConfigChange::ResetButton { source_cid: 0x0053 },
        ],
        notes: vec![
            "Device is in Onboard mode; runtime DPI/polling-rate changes are volatile.".into(),
        ],
    };
    let commit_text = format_commit_report(&commit);
    assert!(commit_text.starts_with("Updated 046d:c547@3-2.3:1\n"));
    assert!(commit_text.contains("  Change: DPI -> 1600\n"));
    assert!(commit_text.contains("  Change: Polling Rate -> 1000 Hz\n"));
    assert!(commit_text.contains("  Change: Profile Slot -> 2\n"));
    assert!(commit_text.contains("  Change: Profile Mode -> Host\n"));
    assert!(commit_text.contains("  Change: Button 0x0056 -> 0x0053\n"));
    assert!(commit_text.contains("  Change: Button 0x0053 -> default\n"));
    assert!(commit_text.contains("  Backup: /tmp/backups/20261219T134012481Z.json\n"));
    assert!(commit_text.contains(
        "  Note:   Device is in Onboard mode; runtime DPI/polling-rate changes are volatile.\n"
    ));

    let commit_json: serde_json::Value =
        serde_json::from_str(&format_commit_report_json(&commit).unwrap()).unwrap();
    assert_eq!(commit_json["device_id"], "046d:c547@3-2.3:1");
    assert_eq!(
        commit_json["backup_path"],
        "/tmp/backups/20261219T134012481Z.json"
    );
    assert_eq!(commit_json["applied_changes"].as_array().unwrap().len(), 6);
    assert_eq!(commit_json["notes"].as_array().unwrap().len(), 1);

    let restore = RestoreReport {
        device_id: "046d:c547@3-2.3:1".into(),
        restored_from: PathBuf::from("/tmp/backups/20261219T120000000Z.json"),
        safety_backup_path: PathBuf::from("/tmp/backups/20261219T134500000Z.json"),
        notes: vec!["Skipped restoring polling rate 1000 Hz.".into()],
    };
    let restore_text = format_restore_report(&restore);
    assert!(restore_text.starts_with("Restored 046d:c547@3-2.3:1\n"));
    assert!(restore_text.contains("  From:          /tmp/backups/20261219T120000000Z.json\n"));
    assert!(restore_text.contains("  Safety Backup: /tmp/backups/20261219T134500000Z.json\n"));
    assert!(restore_text.contains("  Note:          Skipped restoring polling rate 1000 Hz.\n"));

    let restore_json: serde_json::Value =
        serde_json::from_str(&format_restore_report_json(&restore).unwrap()).unwrap();
    assert_eq!(restore_json["device_id"], "046d:c547@3-2.3:1");
    assert_eq!(
        restore_json["restored_from"],
        "/tmp/backups/20261219T120000000Z.json"
    );
    assert_eq!(
        restore_json["safety_backup_path"],
        "/tmp/backups/20261219T134500000Z.json"
    );

    let buttons = ButtonListReport {
        device_id: "046d:c547@3-2.3:1".into(),
        buttons: vec![
            ButtonInfo {
                cid: 0x0050,
                name: Some("left-click".into()),
                task_id: Some(0x0038),
                remappable: false,
                group: 1,
                group_mask: 0x01,
                reporting_flags: 0,
                remapped_to: None,
            },
            ButtonInfo {
                cid: 0x0053,
                name: Some("back".into()),
                task_id: Some(0x003E),
                remappable: true,
                group: 2,
                group_mask: 0x03,
                reporting_flags: 0x01,
                remapped_to: None,
            },
            ButtonInfo {
                cid: 0x0056,
                name: Some("forward".into()),
                task_id: Some(0x003F),
                remappable: true,
                group: 2,
                group_mask: 0x03,
                reporting_flags: 0x01,
                remapped_to: Some(0x0053),
            },
            ButtonInfo {
                cid: 0x00c3,
                name: None,
                task_id: None,
                remappable: true,
                group: 3,
                group_mask: 0x07,
                reporting_flags: 0,
                remapped_to: Some(0x0099),
            },
        ],
    };
    let buttons_text = format_button_list(&buttons);
    assert!(buttons_text.starts_with("Buttons for 046d:c547@3-2.3:1:\n"));
    assert!(buttons_text.contains("CID"));
    assert!(buttons_text.contains("NAME"));
    assert!(buttons_text.contains("REMAPPABLE"));
    assert!(buttons_text.contains("GROUP"));
    assert!(buttons_text.contains("MASK"));
    assert!(buttons_text.contains("REMAPPED TO"));
    assert!(buttons_text.contains("0x0050"));
    assert!(buttons_text.contains("left-click"));
    assert!(buttons_text.contains("no"));
    assert!(buttons_text.contains("0x0056"));
    assert!(buttons_text.contains("forward"));
    assert!(buttons_text.contains("0x0053 (back)"));
    assert!(buttons_text.contains("0x0099"));

    let empty_buttons = ButtonListReport {
        device_id: "046d:c547@3-2.3:1".into(),
        buttons: vec![],
    };
    let empty_buttons_text = format_button_list(&empty_buttons);
    assert!(empty_buttons_text.contains("No buttons reported"));
    assert_eq!(
        empty_buttons_text,
        "No buttons reported for 046d:c547@3-2.3:1.\n"
    );

    let buttons_json: serde_json::Value =
        serde_json::from_str(&format_button_list_json(&buttons).unwrap()).unwrap();
    assert_eq!(buttons_json["device_id"], "046d:c547@3-2.3:1");
    assert_eq!(buttons_json["buttons"].as_array().unwrap().len(), 4);

    let backups = BackupListReport {
        device_id: "046d:c547@3-2.3:1".into(),
        backups: vec![
            BackupEntry {
                kind: BackupKind::Latest,
                path: PathBuf::from("/path/to/latest.json"),
                device_id: "046d:c547@3-2.3:1".into(),
                captured_at: "2026-12-19T13:45:00.000Z".into(),
                schema_version: SNAPSHOT_SCHEMA_VERSION,
            },
            BackupEntry {
                kind: BackupKind::Baseline,
                path: PathBuf::from("/path/to/baseline.json"),
                device_id: "046d:c547@3-2.3:1".into(),
                captured_at: "2026-12-19T13:40:12.481Z".into(),
                schema_version: SNAPSHOT_SCHEMA_VERSION,
            },
        ],
    };
    let backups_text = format_backup_list(&backups);
    assert!(backups_text.starts_with("Backups for 046d:c547@3-2.3:1:\n"));
    assert!(backups_text.contains("KIND"));
    assert!(backups_text.contains("CAPTURED AT"));
    assert!(backups_text.contains("PATH"));
    assert!(backups_text.contains("latest"));
    assert!(backups_text.contains("baseline"));
    assert!(backups_text.contains("2026-12-19T13:45:00.000Z"));
    assert!(backups_text.contains("/path/to/latest.json"));
    assert!(backups_text.contains("2026-12-19T13:40:12.481Z"));
    assert!(backups_text.contains("/path/to/baseline.json"));

    let empty_backups = BackupListReport {
        device_id: "046d:c547@3-2.3:1".into(),
        backups: vec![],
    };
    let empty_backups_text = format_backup_list(&empty_backups);
    assert!(empty_backups_text.contains("No backups found"));
    assert_eq!(
        empty_backups_text,
        "No backups found for 046d:c547@3-2.3:1.\n"
    );

    let backups_json: serde_json::Value =
        serde_json::from_str(&format_backup_list_json(&backups).unwrap()).unwrap();
    assert_eq!(backups_json["device_id"], "046d:c547@3-2.3:1");
    assert_eq!(backups_json["backups"].as_array().unwrap().len(), 2);
    assert_eq!(backups_json["backups"][0]["kind"], "Latest");
    assert_eq!(backups_json["backups"][1]["kind"], "Baseline");
}

#[test]
fn format_session_error_appends_permission_hint_for_permission_denied() {
    let perm_err = SessionError::Transport(TransportError::PermissionDenied);
    let perm_msg = format_session_error(&perm_err);
    assert!(perm_msg.contains(PERMISSION_DENIED_HINT));
    assert!(perm_msg.contains(&perm_err.to_string()));

    let val_err = SessionError::ValidationFailed {
        reason: "DPI 99999 exceeds maximum 32000".into(),
    };
    let val_msg = format_session_error(&val_err);
    assert!(!val_msg.contains(PERMISSION_DENIED_HINT));
    assert!(val_msg.contains("DPI 99999 exceeds maximum 32000"));
}
