use std::sync::Mutex;

use clap::Parser;
use hidra_core::backup::FsBackupStore;
use hidra_core::session::ConfigChange;
use hidra_ipc::HidraService;
use rstest::rstest;

use crate::cli::{Cli, Commands};
use crate::commands::{run_with_backends, run_with_service};
use crate::format;
use crate::test_support::{TempTestDir, sample_hid_backend, sample_non_hid_backend};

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

struct MockLightingService {
    service: hidra_ipc::test_support::FakeHidraService,
    device_id: String,
    applied_changes: std::sync::Arc<Mutex<Vec<Vec<ConfigChange>>>>,
}

impl MockLightingService {
    fn build(
        device_id: String,
        capabilities: Vec<hidra_core::capabilities::DeviceCapability>,
        lighting: Option<hidra_core::capabilities::LightingTelemetry>,
    ) -> Self {
        use hidra_core::CapturedDeviceSnapshot;
        use hidra_core::backup::{DeviceSnapshot, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot};
        use hidra_core::capabilities::{DeviceInspection, DeviceTelemetry, InspectedDevice};
        use hidra_core::model::{DeviceProtocol, DeviceType, HidDevice};
        use std::sync::Arc;

        let applied_changes = Arc::new(Mutex::new(Vec::new()));
        let applied_log = Arc::clone(&applied_changes);

        let inspect_id = device_id.clone();
        let inspect_lighting = lighting.clone();
        let capture_id = device_id.clone();
        let capture_lighting = lighting;
        let apply_id = device_id.clone();

        let service = hidra_ipc::test_support::FakeHidraService::default()
            .with_inspect(move |_| {
                Ok(DeviceInspection {
                    device: InspectedDevice::Hid(HidDevice {
                        id: inspect_id.clone(),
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
                    capabilities: capabilities.clone(),
                    telemetry: DeviceTelemetry {
                        lighting: inspect_lighting.clone(),
                        ..DeviceTelemetry::default()
                    },
                    warnings: vec![],
                })
            })
            .with_capture_snapshot(move |_, _| {
                Ok(CapturedDeviceSnapshot {
                    device_id: capture_id.clone(),
                    snapshot: DeviceSnapshot {
                        schema_version: SNAPSHOT_SCHEMA_VERSION,
                        device_id: capture_id.clone(),
                        vendor_id: 0x1234,
                        product_id: 0x5678,
                        manufacturer: "Acme".to_string(),
                        model: "Pro Mouse".to_string(),
                        captured_at: "2026-12-30T20:00:00.000Z".to_string(),
                        structured: StructuredSnapshot {
                            lighting: capture_lighting.clone(),
                            ..StructuredSnapshot::default()
                        },
                        vendor_blob: None,
                    },
                })
            })
            .with_apply_changes(move |_, changes| {
                applied_log.lock().unwrap().push(changes.to_vec());
                Ok(hidra_ipc::ApplyChangesOutcome {
                    device_id: apply_id.clone(),
                    applied_changes: changes.to_vec(),
                    notes: vec![],
                })
            });

        Self {
            service,
            device_id,
            applied_changes,
        }
    }

    fn with_lighting() -> Self {
        use hidra_core::capabilities::{
            DeviceCapability, LightingEffect, LightingTelemetry, LightingZoneInfo,
            LightingZoneState, RgbColor,
        };
        Self::build(
            "1234:5678@usb-mouse-1".to_string(),
            vec![DeviceCapability::Lighting],
            Some(LightingTelemetry {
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
        )
    }

    fn without_lighting() -> Self {
        Self::build("1234:5678@usb-mouse-2".to_string(), vec![], None)
    }
}

#[test]
fn test_format_inspection_renders_and_omits_lighting_summary() {
    let with_lighting = MockLightingService::with_lighting();
    let inspection = with_lighting
        .service
        .inspect(&with_lighting.device_id)
        .unwrap();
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
        .service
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
        &service.service,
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
        &service.service,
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
        &service.service,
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
            &service.service,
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
