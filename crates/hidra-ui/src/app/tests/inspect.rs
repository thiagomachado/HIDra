use super::super::effects::{discover_via_service, inspect_via_service};
use super::*;
use hidra_core::model::DiscoveryResult;

#[test]
fn test_select_mouse_navigates_to_mouse_detail_and_starts_loading() {
    let mut state = loaded_state_with_mice();
    assert_eq!(state.screen, ActiveScreen::Home);

    assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));
    assert_eq!(
        state.screen,
        ActiveScreen::MouseDetail {
            device_id: "mouse:1".to_owned(),
            request_id: 1,
            inspection: InspectionState::Loading,
            edit: DetailEditState::default(),
        }
    );
    assert!(state.is_inspecting());
}

#[test]
fn test_select_unknown_device_is_noop_and_non_mouse_opens_inspect() {
    let mut state = loaded_state_with_mice();

    assert!(!state.apply_message(Message::SelectDevice("unknown:99".into())));
    assert_eq!(state.screen, ActiveScreen::Home);

    for target in ["kbd:1", "pad:1", "raw:1"] {
        assert!(state.apply_message(Message::SelectDevice(target.into())));
        assert!(matches!(
            &state.screen,
            ActiveScreen::DeviceInspect {
                device_id,
                inspection: InspectionState::Loading,
                ..
            } if device_id == target
        ));
    }
}

#[test]
fn test_select_same_mouse_noop_unless_error() {
    let mut state = loaded_state_with_mice();
    assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));

    // While Loading -> no-op
    assert!(!state.apply_message(Message::SelectDevice("mouse:1".into())));

    // While Loaded -> no-op
    assert!(state.apply_message(Message::InspectionFinished {
        device_id: "mouse:1".to_owned(),
        request_id: 1,
        result: Ok(Box::new(sample_inspection("mouse:1"))),
    }));
    assert!(!state.apply_message(Message::SelectDevice("mouse:1".into())));

    // While Error -> retries with incremented request_id
    assert!(state.apply_message(Message::RefreshRequested));
    assert!(state.apply_message(Message::InspectionFinished {
        device_id: "mouse:1".to_owned(),
        request_id: 2,
        result: Err("disconnected".to_owned()),
    }));
    assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));
    assert_eq!(
        state.screen,
        ActiveScreen::MouseDetail {
            device_id: "mouse:1".to_owned(),
            request_id: 3,
            inspection: InspectionState::Loading,
            edit: DetailEditState::default(),
        }
    );
}

#[test]
fn test_navigate_home_returns_to_home_screen() {
    let mut state = loaded_state_with_mice();
    assert!(!state.apply_message(Message::NavigateHome));

    assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));
    assert!(state.apply_message(Message::NavigateHome));
    assert_eq!(state.screen, ActiveScreen::Home);
}

#[test]
fn test_stale_inspection_finished_is_ignored() {
    let mut state = loaded_state_with_mice();
    assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));

    // Switch quickly to mouse:2 (request_id = 2)
    assert!(state.apply_message(Message::SelectDevice("mouse:2".into())));

    // Delayed response for mouse:1 (wrong device_id & request_id)
    assert!(!state.apply_message(Message::InspectionFinished {
        device_id: "mouse:1".to_owned(),
        request_id: 1,
        result: Ok(Box::new(sample_inspection("mouse:1"))),
    }));

    // Wrong request_id for mouse:2
    assert!(!state.apply_message(Message::InspectionFinished {
        device_id: "mouse:2".to_owned(),
        request_id: 99,
        result: Ok(Box::new(sample_inspection("mouse:2"))),
    }));

    // Navigate back Home, then delayed response for mouse:2 arrives
    assert!(state.apply_message(Message::NavigateHome));
    assert!(!state.apply_message(Message::InspectionFinished {
        device_id: "mouse:2".to_owned(),
        request_id: 2,
        result: Ok(Box::new(sample_inspection("mouse:2"))),
    }));
    assert_eq!(state.screen, ActiveScreen::Home);
}

#[test]
fn test_refresh_on_mouse_detail_retriggers_inspect_only_when_not_loading() {
    let mut state = loaded_state_with_mice();
    assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));

    // Already Loading -> ignored
    assert!(!state.apply_message(Message::RefreshRequested));

    // After Loaded -> retriggers with request_id 2
    assert!(state.apply_message(Message::InspectionFinished {
        device_id: "mouse:1".to_owned(),
        request_id: 1,
        result: Ok(Box::new(sample_inspection("mouse:1"))),
    }));
    assert!(state.apply_message(Message::RefreshRequested));
    assert_eq!(
        state.screen,
        ActiveScreen::MouseDetail {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            inspection: InspectionState::Loading,
            edit: DetailEditState::default(),
        }
    );

    // After Error -> retriggers with request_id 3
    assert!(state.apply_message(Message::InspectionFinished {
        device_id: "mouse:1".to_owned(),
        request_id: 2,
        result: Err("timeout".to_owned()),
    }));
    assert!(state.apply_message(Message::RefreshRequested));
    assert_eq!(
        state.screen,
        ActiveScreen::MouseDetail {
            device_id: "mouse:1".to_owned(),
            request_id: 3,
            inspection: InspectionState::Loading,
            edit: DetailEditState::default(),
        }
    );
}

#[test]
fn test_inspect_via_service_returns_inspection_or_formatted_error() {
    use hidra_ipc::IpcError;
    use hidra_ipc::test_support::FakeHidraService;

    let expected = sample_inspection("mouse:1");
    let expected_clone = expected.clone();
    let ok_service = FakeHidraService::default().with_inspect(move |_| Ok(expected_clone.clone()));
    assert_eq!(
        inspect_via_service(&ok_service, "mouse:1").unwrap(),
        expected
    );

    let err_service = FakeHidraService::default().with_inspect(|_| {
        Err(IpcError::NotFound {
            target: "mouse:1".to_owned(),
        })
    });
    let err = inspect_via_service(&err_service, "mouse:1").unwrap_err();
    assert!(err.contains("mouse:1"), "unexpected error: {err}");
}

#[test]
fn test_run_discovery_with_service_persists_updated_config() {
    use hidra_core::device_config::{
        DEVICE_CONFIG_SCHEMA_VERSION, DeviceConfigEntry, DeviceConfigFile, DeviceConfigStore,
        MemoryDeviceConfigStore,
    };
    use hidra_ipc::test_support::FakeHidraService;
    use hidra_ipc::{DiscoverOutcome, IpcError};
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
    let updated_cfg = DeviceConfigFile {
        schema_version: DEVICE_CONFIG_SCHEMA_VERSION,
        devices,
    };
    let expected_result = DiscoveryResult {
        hid: vec![sample_hid(
            "046d:c547@3-2.3:1",
            "Logitech",
            "PRO X SUPERLIGHT",
            Some(DeviceType::Mouse),
            None,
        )],
        non_hid: vec![],
    };

    let ok_outcome = Ok(DiscoverOutcome {
        result: expected_result.clone(),
        updated_config: Some(updated_cfg.clone()),
    });
    let ok_service = FakeHidraService::default().with_discover(move |_| ok_outcome.clone());
    let config_store = MemoryDeviceConfigStore::new(None);
    let actual = discover_via_service(&ok_service, Some(&config_store)).unwrap();
    assert_eq!(actual, expected_result);
    assert_eq!(config_store.load().unwrap(), Some(updated_cfg));

    let err_service = FakeHidraService::default().with_discover(|_| {
        Err(IpcError::ConnectionFailed {
            socket_path: "/run/hidrad/hidrad.sock".to_string(),
            message: "No such file or directory".to_string(),
        })
    });
    let err = discover_via_service(&err_service, None).unwrap_err();
    assert!(err.contains("hidrad.socket"), "unexpected error: {err}");
    assert!(err.contains("--direct"), "unexpected error: {err}");
}
