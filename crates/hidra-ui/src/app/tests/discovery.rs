use super::*;
use crate::assets::HardwarePhoto;
use crate::model::DeviceMediaKind;
use crate::theme::ThemeMode;
use hidra_core::model::{DeviceType, DiscoveryResult, ProbeWarning};

#[test]
fn test_initial_state_starts_dark_loading_and_refreshing() {
    let state = AppState::initial_state();
    assert_eq!(state.theme, ThemeMode::Dark);
    assert_eq!(state.window_width, INITIAL_WINDOW_WIDTH);
    assert!(!state.unsupported_expanded);
    assert_eq!(state.window_width, 1280.0);
    assert_eq!(INITIAL_WINDOW_HEIGHT, 760.0);
    assert_eq!(MIN_WINDOW_WIDTH, 1080.0);
    assert_eq!(MIN_WINDOW_HEIGHT, 680.0);
    assert_eq!(state.discovery, DiscoveryState::Loading);
    assert!(state.is_refreshing);
    assert_eq!(state.title(), "HIDra");
    assert_eq!(
        state.iced_theme().palette().background,
        ThemeMode::Dark.palette().bg
    );
}

#[test]
fn test_toggle_unsupported_section() {
    let mut state = AppState::initial_state();
    assert!(!state.unsupported_expanded);
    assert!(state.apply_message(Message::ToggleUnsupportedSection));
    assert!(state.unsupported_expanded);
    assert!(state.apply_message(Message::ToggleUnsupportedSection));
    assert!(!state.unsupported_expanded);
}

#[test]
fn test_select_device_routes_editable_mouse_to_detail_and_others_to_inspect() {
    let mut mouse = sample_hid("m1", "Logi", "Mouse", Some(DeviceType::Mouse), None);
    mouse.configurable = true;
    let kb = sample_hid("k1", "Acme", "KB", Some(DeviceType::Keyboard), None);
    let recv = sample_hid("u1", "Acme", "Recv", Some(DeviceType::Receiver), None);
    let pad = sample_non_hid("p1", "Acme", "Pad", Some(DeviceType::Gamepad));

    let mut state = AppState::initial_state();
    state.apply_message(Message::DiscoveryFinished(Ok(DiscoveryResult {
        hid: vec![mouse, kb, recv],
        non_hid: vec![pad],
    })));

    assert!(state.apply_message(Message::SelectDevice("m1".to_owned())));
    assert!(matches!(
        &state.screen,
        ActiveScreen::MouseDetail { device_id, .. } if device_id == "m1"
    ));

    for id in ["k1", "p1", "u1"] {
        assert!(state.apply_message(Message::SelectDevice(id.to_owned())));
        assert!(matches!(
            &state.screen,
            ActiveScreen::DeviceInspect {
                device_id,
                inspection: InspectionState::Loading,
                ..
            } if device_id == id
        ));
    }
}

#[test]
fn test_device_inspect_ignores_stale_inspection_response() {
    let kb = sample_hid("k1", "Acme", "KB", Some(DeviceType::Keyboard), None);
    let mut state = AppState::initial_state();
    state.apply_message(Message::DiscoveryFinished(Ok(DiscoveryResult {
        hid: vec![kb.clone()],
        non_hid: vec![],
    })));

    assert!(state.apply_message(Message::SelectDevice("k1".to_owned())));
    assert!(state.is_inspecting());
    let ActiveScreen::DeviceInspect { request_id, .. } = state.screen else {
        panic!("expected DeviceInspect");
    };

    let sample_inspection = || {
        Box::new(DeviceInspection {
            device: hidra_core::capabilities::InspectedDevice::Hid(kb.clone()),
            capabilities: vec![],
            telemetry: hidra_core::capabilities::DeviceTelemetry::default(),
            warnings: vec![],
        })
    };

    assert!(!state.apply_message(Message::InspectionFinished {
        device_id: "other".to_owned(),
        request_id,
        result: Ok(sample_inspection()),
    }));
    assert!(!state.apply_message(Message::InspectionFinished {
        device_id: "k1".to_owned(),
        request_id: request_id + 1,
        result: Ok(sample_inspection()),
    }));
    assert!(state.apply_message(Message::InspectionFinished {
        device_id: "k1".to_owned(),
        request_id,
        result: Ok(sample_inspection()),
    }));
    assert!(matches!(
        &state.screen,
        ActiveScreen::DeviceInspect {
            inspection: InspectionState::Loaded(_),
            ..
        }
    ));
}

#[test]
fn test_device_inspect_refresh_restarts_inspection() {
    let kb = sample_hid("k1", "Acme", "KB", Some(DeviceType::Keyboard), None);
    let mut state = AppState::initial_state();
    state.apply_message(Message::DiscoveryFinished(Ok(DiscoveryResult {
        hid: vec![kb.clone()],
        non_hid: vec![],
    })));
    assert!(state.apply_message(Message::SelectDevice("k1".to_owned())));
    assert!(state.is_inspecting());
    let ActiveScreen::DeviceInspect {
        request_id: req1, ..
    } = state.screen
    else {
        panic!("expected DeviceInspect");
    };
    assert!(state.apply_message(Message::InspectionFinished {
        device_id: "k1".to_owned(),
        request_id: req1,
        result: Ok(Box::new(DeviceInspection {
            device: hidra_core::capabilities::InspectedDevice::Hid(kb),
            capabilities: vec![],
            telemetry: hidra_core::capabilities::DeviceTelemetry::default(),
            warnings: vec![],
        })),
    }));

    assert!(state.apply_message(Message::RefreshRequested));
    assert!(matches!(
        &state.screen,
        ActiveScreen::DeviceInspect {
            device_id,
            request_id,
            inspection: InspectionState::Loading,
        } if device_id == "k1" && *request_id > req1
    ));
}

#[test]
fn test_new_update_and_subscription_wire_cleanly() {
    let (mut state, _startup_task) = AppState::new();
    assert!(state.is_refreshing);

    let _ignored_refresh = state.update(Message::RefreshRequested);
    assert!(state.is_refreshing);

    let initial_theme = state.theme;
    assert!(state.apply_message(Message::ToggleTheme));
    assert_eq!(state.theme, initial_theme.toggle());

    let _finish_task = state.update(Message::DiscoveryFinished(Ok(DiscoveryResult {
        hid: vec![],
        non_hid: vec![],
    })));
    assert!(!state.is_refreshing);

    let _manual_refresh = state.update(Message::RefreshRequested);
    assert!(state.is_refreshing);

    let _sub = state.subscription();
}

#[test]
fn test_refresh_ignored_while_already_scanning() {
    let mut state = AppState::initial_state();
    assert!(state.is_refreshing);

    let changed = state.apply_message(Message::RefreshRequested);
    assert!(!changed);
    assert!(state.is_refreshing);
    assert_eq!(state.discovery, DiscoveryState::Loading);
}

#[test]
fn test_discovery_finished_ok_populates_devices_and_clears_refreshing() {
    let mut state = AppState::initial_state();
    let result = DiscoveryResult {
        hid: vec![sample_hid(
            "hid:1",
            "Acme",
            "Generic Mouse",
            Some(DeviceType::Mouse),
            Some(ProbeWarning::PermissionDenied),
        )],
        non_hid: vec![sample_non_hid(
            "usb:1",
            "Acme",
            "Generic Gamepad",
            Some(DeviceType::Gamepad),
        )],
    };

    let changed = state.apply_message(Message::DiscoveryFinished(Ok(result)));
    assert!(changed);
    assert!(!state.is_refreshing);
    assert_eq!(
        state.discovery,
        DiscoveryState::Loaded {
            devices: vec![
                DeviceCardModel {
                    id: "hid:1".to_owned(),
                    name: "Generic Mouse".to_owned(),
                    manufacturer: "Acme".to_owned(),
                    vendor_id: 0x1234,
                    product_id: 0x0001,
                    protocol: DeviceProtocol::UsbHid,
                    device_type: Some(DeviceType::Mouse),
                    slot: None,
                    path: "/dev/hidraw-hid:1".to_owned(),
                    media_kind: DeviceMediaKind::Photo(HardwarePhoto::Mouse),
                    configurable: true,
                },
                DeviceCardModel {
                    id: "usb:1".to_owned(),
                    name: "Generic Gamepad".to_owned(),
                    manufacturer: "Acme".to_owned(),
                    vendor_id: 0x1234,
                    product_id: 0x0002,
                    protocol: DeviceProtocol::XInput,
                    device_type: Some(DeviceType::Gamepad),
                    slot: None,
                    path: "/dev/usb-usb:1".to_owned(),
                    media_kind: DeviceMediaKind::Photo(HardwarePhoto::Gamepad),
                    configurable: false,
                },
            ],
            has_permission_denied: true,
        }
    );
}

#[test]
fn test_manual_refresh_keeps_existing_devices_visible_until_finished() {
    let mut state = AppState::initial_state();
    let initial_result = DiscoveryResult {
        hid: vec![sample_hid(
            "hid:1",
            "Acme",
            "Generic Keyboard",
            Some(DeviceType::Keyboard),
            None,
        )],
        non_hid: vec![],
    };
    assert!(state.apply_message(Message::DiscoveryFinished(Ok(initial_result))));

    let expected_loaded = state.discovery.clone();
    let changed = state.apply_message(Message::RefreshRequested);
    assert!(changed);
    assert!(state.is_refreshing);
    assert_eq!(state.discovery, expected_loaded);
}

#[test]
fn test_discovery_finished_err_sets_error_and_allows_retry() {
    let mut state = AppState::initial_state();

    let err_changed = state.apply_message(Message::DiscoveryFinished(Err("boom".into())));
    assert!(err_changed);
    assert!(!state.is_refreshing);
    assert_eq!(state.discovery, DiscoveryState::Error("boom".to_owned()));

    let retry_changed = state.apply_message(Message::RefreshRequested);
    assert!(retry_changed);
    assert!(state.is_refreshing);
}

#[test]
fn test_toggle_theme_switches_between_dark_and_light() {
    let mut state = AppState::initial_state();
    assert_eq!(state.theme, ThemeMode::Dark);

    assert!(state.apply_message(Message::ToggleTheme));
    assert_eq!(state.theme, ThemeMode::Light);

    assert!(state.apply_message(Message::ToggleTheme));
    assert_eq!(state.theme, ThemeMode::Dark);
}

#[test]
fn test_window_resized_updates_valid_width_and_ignores_invalid() {
    let mut state = AppState::initial_state();

    assert!(state.apply_message(Message::WindowResized(900.0)));
    assert_eq!(state.window_width, 900.0);

    for invalid in [0.0, -50.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert!(!state.apply_message(Message::WindowResized(invalid)));
        assert_eq!(state.window_width, 900.0);
    }
}
