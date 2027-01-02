use std::sync::Mutex;

use clap::Parser;
use hidra_core::capabilities::ProfileMode;

use crate::cli::Cli;
use crate::commands::{ProfileSaveOptions, run_profile_save, run_with_service};
use crate::parse::parse_dpi_slots;

struct MockSaveService {
    service: hidra_ipc::test_support::FakeHidraService,
    save_calls: std::sync::Arc<Mutex<Vec<String>>>,
    saved_dpi_stages: std::sync::Arc<Mutex<Vec<Option<hidra_core::DpiStageConfig>>>>,
    inspect_calls: std::sync::Arc<Mutex<Vec<String>>>,
}

impl MockSaveService {
    fn build(
        active_slot: Option<u8>,
        profile_mode: Option<ProfileMode>,
        dpi_telemetry: Option<hidra_core::capabilities::DpiTelemetry>,
        notes: Vec<String>,
    ) -> Self {
        use hidra_core::capabilities::{
            DeviceInspection, DeviceTelemetry, InspectedDevice, ProfileSummary,
        };
        use hidra_core::model::{DeviceProtocol, DeviceType, HidDevice};
        use std::sync::Arc;

        let save_calls = Arc::new(Mutex::new(Vec::new()));
        let saved_dpi_stages = Arc::new(Mutex::new(Vec::new()));
        let inspect_calls = Arc::new(Mutex::new(Vec::new()));

        let inspect_log = Arc::clone(&inspect_calls);
        let save_log = Arc::clone(&save_calls);
        let dpi_log = Arc::clone(&saved_dpi_stages);

        let service = hidra_ipc::test_support::FakeHidraService::default()
            .with_inspect(move |target| {
                inspect_log.lock().unwrap().push(target.to_string());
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
                        dpi: dpi_telemetry.clone(),
                        profile: Some(ProfileSummary {
                            active_slot,
                            mode: profile_mode,
                            name: Some("Default".to_string()),
                        }),
                        ..DeviceTelemetry::default()
                    },
                    warnings: vec![],
                })
            })
            .with_save_to_onboard(move |target, slot, dpi_stages| {
                save_log.lock().unwrap().push(target.to_string());
                dpi_log.lock().unwrap().push(dpi_stages.cloned());
                Ok(hidra_ipc::OnboardSavedOutcome {
                    device_id: "046d:c094@usb-mouse-1".to_string(),
                    slot: slot.or(active_slot).unwrap_or(1),
                    notes: notes.clone(),
                })
            });

        Self {
            service,
            save_calls,
            saved_dpi_stages,
            inspect_calls,
        }
    }

    fn new(active_slot: Option<u8>, profile_mode: Option<ProfileMode>, notes: Vec<String>) -> Self {
        Self::build(active_slot, profile_mode, None, notes)
    }

    fn with_dpi_stages(
        active_slot: Option<u8>,
        profile_mode: Option<ProfileMode>,
        stages: hidra_core::DpiStageConfig,
    ) -> Self {
        Self::build(
            active_slot,
            profile_mode,
            Some(hidra_core::capabilities::DpiTelemetry {
                current: 400,
                default: Some(400),
                stages: Some(stages),
            }),
            vec![],
        )
    }
}

#[test]
fn test_profile_save_with_yes_succeeds_text_and_json() {
    let dev_id = "046d:c094@usb-mouse-1";
    let note = "Saved while in Host mode; changes apply after switching to Onboard mode.";
    let service = MockSaveService::new(Some(2), Some(ProfileMode::Onboard), vec![note.to_string()]);

    let text_out = run_with_service(
        Cli::try_parse_from(["hidra", "profile", "save", dev_id, "--yes"]).unwrap(),
        &service.service,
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
        &service.service,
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
        &service.service,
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
        &service_yes.service,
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
        &service_yes_word.service,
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
        &service_no.service,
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
        &service_empty.service,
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
        &service.service,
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
        &service.service,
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
        &service.service,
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
        &service.service,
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
        &service.service,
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
