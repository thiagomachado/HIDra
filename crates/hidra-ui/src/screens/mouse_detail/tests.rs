use super::*;
use crate::app::{ActionFeedback, ActiveScreen, AppState, DiscoveryState, InspectionState};
use crate::assets::HardwarePhoto;
use crate::model::{DeviceCardModel, DeviceMediaKind};
use crate::theme::ThemeMode;
use hidra_core::capabilities::{
    BatteryChargeState, BatteryLevel, BatteryStatus, DeviceCapability, DeviceInspection,
    DeviceTelemetry, DpiTelemetry, FirmwareComponent, FirmwareEntityType, FirmwareInfo,
    InspectedDevice, LightingEffect, ProfileMode, ProfileSummary, RgbColor,
};
use hidra_core::model::{DeviceProtocol, DeviceType, HidDevice, ProbeWarning};
use rstest::rstest;

fn sample_cards() -> Vec<DeviceCardModel> {
    vec![
        DeviceCardModel {
            id: "mouse:1".to_owned(),
            name: "Aero Pro Wireless".to_owned(),
            manufacturer: "Acme".to_owned(),
            vendor_id: 0x1234,
            product_id: 0x5678,
            protocol: DeviceProtocol::Vendor {
                name: "VendorProto".to_owned(),
                version: Some("VendorProto 4.5".to_owned()),
            },
            device_type: Some(DeviceType::Mouse),
            slot: Some(1),
            path: "/dev/hidraw0".to_owned(),
            media_kind: DeviceMediaKind::Photo(HardwarePhoto::Mouse),
            configurable: true,
        },
        DeviceCardModel {
            id: "mouse:2".to_owned(),
            name: "Travel Mouse".to_owned(),
            manufacturer: "Acme".to_owned(),
            vendor_id: 0x1234,
            product_id: 0x5679,
            protocol: DeviceProtocol::UsbHid,
            device_type: Some(DeviceType::Mouse),
            slot: None,
            path: "/dev/hidraw1".to_owned(),
            media_kind: DeviceMediaKind::Photo(HardwarePhoto::Mouse),
            configurable: false,
        },
        DeviceCardModel {
            id: "kbd:1".to_owned(),
            name: "Mechanical Keyboard".to_owned(),
            manufacturer: "Acme".to_owned(),
            vendor_id: 0x1234,
            product_id: 0x5680,
            protocol: DeviceProtocol::UsbHid,
            device_type: Some(DeviceType::Keyboard),
            slot: None,
            path: "/dev/hidraw2".to_owned(),
            media_kind: DeviceMediaKind::Photo(HardwarePhoto::Keyboard),
            configurable: false,
        },
    ]
}

fn full_inspection() -> DeviceInspection {
    DeviceInspection {
        device: InspectedDevice::Hid(HidDevice {
            id: "mouse:1".to_owned(),
            manufacturer: "Acme".to_owned(),
            model: "Aero Pro Wireless".to_owned(),
            vendor_id: 0x1234,
            product_id: 0x5678,
            protocol: DeviceProtocol::Vendor {
                name: "VendorProto".to_owned(),
                version: Some("VendorProto 4.5".to_owned()),
            },
            device_type: Some(DeviceType::Mouse),
            slot: Some(1),
            path: "/dev/hidraw0".to_owned(),
            warning: None,
            configurable: false,
        }),
        capabilities: vec![
            DeviceCapability::Battery,
            DeviceCapability::Firmware,
            DeviceCapability::Dpi {
                min: Some(100),
                max: Some(25600),
                step: Some(50),
                presets: vec![400, 800, 1600, 3200],
            },
            DeviceCapability::PollingRate {
                supported_hz: vec![125, 250, 500, 1000],
            },
            DeviceCapability::OnboardProfiles {
                slot_count: Some(4),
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
                components: vec![
                    FirmwareComponent {
                        entity_type: FirmwareEntityType::Main,
                        prefix: Some("MPK".to_owned()),
                        version: "24.1.15".to_owned(),
                    },
                    FirmwareComponent {
                        entity_type: FirmwareEntityType::OpticalSensor,
                        prefix: None,
                        version: "1.0.2".to_owned(),
                    },
                ],
            }),
            dpi: Some(DpiTelemetry {
                current: 1600,
                default: Some(800),
                stages: None,
            }),
            polling_rate_hz: Some(1000),
            profile: Some(ProfileSummary {
                active_slot: Some(1),
                name: Some("Default".to_owned()),
                mode: Some(ProfileMode::Onboard),
            }),
            lighting: None,
        },
        warnings: vec![ProbeWarning::ProbeTimeout],
    }
}

fn generic_inspection() -> DeviceInspection {
    DeviceInspection {
        device: InspectedDevice::Hid(HidDevice {
            id: "mouse:2".to_owned(),
            manufacturer: "Acme".to_owned(),
            model: "Travel Mouse".to_owned(),
            vendor_id: 0x1234,
            product_id: 0x5679,
            protocol: DeviceProtocol::UsbHid,
            device_type: Some(DeviceType::Mouse),
            slot: None,
            path: "/dev/hidraw1".to_owned(),
            warning: None,
            configurable: false,
        }),
        capabilities: vec![],
        telemetry: DeviceTelemetry::default(),
        warnings: vec![],
    }
}

#[rstest]
#[case(ThemeMode::Dark)]
#[case(ThemeMode::Light)]
fn test_view_renders_all_inspection_states_in_dark_and_light(#[case] theme: ThemeMode) {
    let mut state = AppState::initial_state();
    state.theme = theme;
    state.is_refreshing = false;
    state.discovery = DiscoveryState::Loaded {
        devices: sample_cards(),
        has_permission_denied: false,
    };

    let states = [
        ("mouse:1", InspectionState::Loading),
        (
            "mouse:1",
            InspectionState::Loaded(Box::new(full_inspection())),
        ),
        (
            "mouse:2",
            InspectionState::Loaded(Box::new(generic_inspection())),
        ),
        (
            "mouse:1",
            InspectionState::Error("Device disconnected".to_owned()),
        ),
    ];

    let edit = DetailEditState::default();
    for (device_id, inspection) in &states {
        let _el = view(&state, device_id, inspection, &edit);
    }
}

#[rstest]
#[case(ThemeMode::Dark)]
#[case(ThemeMode::Light)]
fn test_view_renders_editing_states_in_dark_and_light(#[case] theme: ThemeMode) {
    let mut state = AppState::initial_state();
    state.theme = theme;
    state.is_refreshing = false;
    state.discovery = DiscoveryState::Loaded {
        devices: sample_cards(),
        has_permission_denied: false,
    };
    let loaded = InspectionState::Loaded(Box::new(full_inspection()));

    let edits = [
        DetailEditState {
            is_applying: true,
            ..DetailEditState::default()
        },
        DetailEditState {
            is_saving_onboard: true,
            has_unsaved_onboard_changes: true,
            ..DetailEditState::default()
        },
        DetailEditState {
            confirming_onboard_save: true,
            has_unsaved_onboard_changes: true,
            ..DetailEditState::default()
        },
        DetailEditState {
            dpi_draft: Some(2400),
            feedback: Some(ActionFeedback {
                kind: ActionFeedbackKind::Info,
                messages: vec!["Volatile in onboard mode".to_owned()],
            }),
            ..DetailEditState::default()
        },
        DetailEditState {
            feedback: Some(ActionFeedback {
                kind: ActionFeedbackKind::Error,
                messages: vec!["Device disconnected".to_owned()],
            }),
            ..DetailEditState::default()
        },
    ];

    for edit in &edits {
        let _el = view(&state, "mouse:1", &loaded, edit);
    }
}

#[test]
fn test_view_renders_degenerate_dpi_range_and_unknown_profile_mode_safely() {
    let mut state = AppState::initial_state();
    state.is_refreshing = false;
    state.discovery = DiscoveryState::Loaded {
        devices: sample_cards(),
        has_permission_denied: false,
    };
    let mut insp = full_inspection();
    insp.capabilities = vec![
        DeviceCapability::Dpi {
            min: Some(800),
            max: Some(800),
            step: Some(50),
            presets: vec![800],
        },
        DeviceCapability::OnboardProfiles {
            slot_count: Some(2),
        },
    ];
    insp.telemetry.dpi = Some(DpiTelemetry {
        current: 800,
        default: None,
        stages: None,
    });
    insp.telemetry.profile = Some(ProfileSummary {
        active_slot: Some(1),
        name: None,
        mode: Some(ProfileMode::Unknown(9)),
    });

    let loaded = InspectionState::Loaded(Box::new(insp));
    let edit = DetailEditState::default();
    let _el = view(&state, "mouse:1", &loaded, &edit);
}

#[test]
fn test_app_view_dispatches_to_mouse_detail() {
    let mut state = AppState::initial_state();
    state.is_refreshing = false;
    state.discovery = DiscoveryState::Loaded {
        devices: sample_cards(),
        has_permission_denied: false,
    };
    state.screen = ActiveScreen::MouseDetail {
        device_id: "mouse:1".to_owned(),
        request_id: 1,
        inspection: InspectionState::Loaded(Box::new(full_inspection())),
        edit: crate::app::DetailEditState::default(),
    };

    let _el = state.view();
}

#[test]
fn test_stage_header_left_slot_fills_available_width_without_squeezing_tabs() {
    let mut long_insp = full_inspection();
    if let InspectedDevice::Hid(ref mut dev) = long_insp.device {
        dev.model = "Ultra Long Wireless Gaming Mouse Pro Max Edition v2".to_owned();
    }
    let model = MouseDetailModel::from_inspection(&long_insp);
    let left = stage_header_identity(&model, ThemeMode::Dark.palette());
    assert_eq!(left.as_widget().size().width, Length::Fill);
}

#[rstest]
#[case(ThemeMode::Dark)]
#[case(ThemeMode::Light)]
fn test_view_renders_multi_slot_dpi_editor_in_dark_and_light(#[case] theme: ThemeMode) {
    use hidra_core::capabilities::DpiStageConfig;

    let mut state = AppState::initial_state();
    state.theme = theme;
    state.is_refreshing = false;
    state.discovery = DiscoveryState::Loaded {
        devices: sample_cards(),
        has_permission_denied: false,
    };
    let mut insp = full_inspection();
    let stage_cfg = DpiStageConfig {
        slots: vec![Some(400), Some(800), Some(1600), Some(3200), None],
        default_index: 0,
        switched_index: Some(2),
        has_cycle_control: true,
        has_shift_control: true,
    };
    insp.telemetry.dpi = Some(DpiTelemetry {
        current: 800,
        default: Some(400),
        stages: Some(stage_cfg.clone()),
    });
    let loaded = InspectionState::Loaded(Box::new(insp));

    let edit_active = DetailEditState {
        dpi_stages_draft: Some(stage_cfg.clone()),
        selected_dpi_slot: 1,
        ..DetailEditState::default()
    };
    let _el = view(&state, "mouse:1", &loaded, &edit_active);

    let edit_off = DetailEditState {
        dpi_stages_draft: Some(stage_cfg),
        selected_dpi_slot: 4,
        ..DetailEditState::default()
    };
    let _el = view(&state, "mouse:1", &loaded, &edit_off);
}

#[test]
fn test_preset_only_multi_slot_mouse_disables_slider_and_renders_presets() {
    use hidra_core::capabilities::DpiStageConfig;

    let mut state = AppState::initial_state();
    state.is_refreshing = false;
    state.discovery = DiscoveryState::Loaded {
        devices: sample_cards(),
        has_permission_denied: false,
    };
    let mut insp = full_inspection();
    insp.capabilities = vec![
        DeviceCapability::Dpi {
            min: Some(400),
            max: Some(3200),
            step: None,
            presets: vec![400, 800, 1600, 3200],
        },
        DeviceCapability::OnboardProfiles {
            slot_count: Some(2),
        },
    ];
    let stage_cfg = DpiStageConfig {
        slots: vec![Some(400), Some(800), None, None, None],
        default_index: 0,
        switched_index: None,
        has_cycle_control: true,
        has_shift_control: false,
    };
    insp.telemetry.dpi = Some(DpiTelemetry {
        current: 800,
        default: Some(400),
        stages: Some(stage_cfg.clone()),
    });

    let model = MouseDetailModel::from_inspection(&insp);
    assert!(
        !model.dpi.supports_slider(),
        "preset-only multi-slot mouse must not expose continuous slider"
    );
    assert_eq!(model.dpi.presets.len(), 4);

    let loaded = InspectionState::Loaded(Box::new(insp));
    let edit = DetailEditState {
        dpi_stages_draft: Some(stage_cfg),
        selected_dpi_slot: 1,
        ..DetailEditState::default()
    };
    let _el = view(&state, "mouse:1", &loaded, &edit);
}

fn lighting_inspection(
    enabled: bool,
    multi_zone: bool,
    effect: LightingEffect,
) -> DeviceInspection {
    use hidra_core::capabilities::{LightingTelemetry, LightingZoneInfo, LightingZoneState};

    let mut insp = full_inspection();
    insp.capabilities.push(DeviceCapability::Lighting);
    let supported = vec![
        LightingEffect::Off,
        LightingEffect::Static,
        LightingEffect::Breathing,
        LightingEffect::Wave,
        LightingEffect::Spectrum,
        LightingEffect::Reactive,
    ];
    let mut zones = vec![LightingZoneInfo {
        index: 0,
        name: "Scroll Wheel".to_owned(),
        supported_effects: supported.clone(),
        supports_per_zone_color: true,
    }];
    let mut states = vec![LightingZoneState {
        index: 0,
        enabled,
        effect,
        primary_color: Some(RgbColor {
            r: 0x10,
            g: 0xB9,
            b: 0x81,
        }),
        secondary_color: Some(RgbColor {
            r: 0x38,
            g: 0xBD,
            b: 0xF8,
        }),
        brightness: Some(80),
        speed: Some(50),
    }];
    if multi_zone {
        zones.push(LightingZoneInfo {
            index: 1,
            name: "Rear Emblem".to_owned(),
            supported_effects: supported,
            supports_per_zone_color: true,
        });
        states.push(LightingZoneState {
            index: 1,
            enabled,
            effect: LightingEffect::Static,
            primary_color: Some(RgbColor {
                r: 0x38,
                g: 0xBD,
                b: 0xF8,
            }),
            secondary_color: None,
            brightness: Some(60),
            speed: Some(40),
        });
    }
    insp.telemetry.lighting = Some(LightingTelemetry {
        enabled,
        zones,
        states,
        sleep_on_idle_supported: true,
        sleep_on_idle_enabled: Some(true),
        onboard_supported: false,
    });
    insp
}

#[rstest]
#[case(ThemeMode::Dark)]
#[case(ThemeMode::Light)]
fn test_view_renders_lighting_tab_states_in_dark_and_light(#[case] theme: ThemeMode) {
    let mut state = AppState::initial_state();
    state.theme = theme;
    state.is_refreshing = false;
    state.discovery = DiscoveryState::Loaded {
        devices: sample_cards(),
        has_permission_denied: false,
    };

    let cases = [
        (
            lighting_inspection(true, true, LightingEffect::Breathing),
            DetailEditState {
                active_tab: DetailTab::Lighting,
                selected_lighting_zone: None,
                lighting_hex_draft: Some("#10B981".to_owned()),
                lighting_brightness_draft: Some(75),
                lighting_speed_draft: Some(55),
                ..DetailEditState::default()
            },
        ),
        (
            lighting_inspection(true, false, LightingEffect::Static),
            DetailEditState {
                active_tab: DetailTab::Lighting,
                ..DetailEditState::default()
            },
        ),
        (
            lighting_inspection(true, true, LightingEffect::Spectrum),
            DetailEditState {
                active_tab: DetailTab::Lighting,
                selected_lighting_zone: Some(0),
                ..DetailEditState::default()
            },
        ),
        (
            lighting_inspection(false, true, LightingEffect::Off),
            DetailEditState {
                active_tab: DetailTab::Lighting,
                ..DetailEditState::default()
            },
        ),
    ];

    for (insp, edit) in &cases {
        let model = MouseDetailModel::from_inspection(insp);
        assert!(model.lighting.has_lighting);
        assert!(
            model
                .stage_footer_items
                .contains(&model.lighting.footer_summary),
            "stage footer must include lighting summary"
        );
        let loaded = InspectionState::Loaded(Box::new(insp.clone()));
        let _el = view(&state, "mouse:1", &loaded, edit);
    }
}

#[test]
fn test_lighting_tab_hidden_when_device_has_no_lighting_capability() {
    let insp = full_inspection();
    let model = MouseDetailModel::from_inspection(&insp);
    assert!(!model.lighting.has_lighting);
    assert!(
        model
            .stage_footer_items
            .iter()
            .all(|item| !item.starts_with("RGB:"))
    );
}
