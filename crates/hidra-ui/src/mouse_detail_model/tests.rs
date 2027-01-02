use super::*;
use crate::assets::HardwarePhoto;
use crate::model::{DeviceCardModel, DeviceMediaKind};
use hidra_core::capabilities::{
    BatteryChargeState, BatteryLevel, BatteryStatus, DeviceCapability, DeviceInspection,
    DeviceTelemetry, DpiTelemetry, FirmwareComponent, FirmwareEntityType, FirmwareInfo,
    InspectedDevice, ProfileMode, ProfileSummary,
};
use hidra_core::model::{DeviceProtocol, DeviceType, HidDevice, ProbeWarning};
use rstest::rstest;

fn sample_hid_mouse(slot: Option<u8>, protocol: DeviceProtocol) -> HidDevice {
    HidDevice {
        id: "dev:mouse-1".to_owned(),
        manufacturer: "Acme".to_owned(),
        model: "Aero Pro Wireless".to_owned(),
        vendor_id: 0x1234,
        product_id: 0x5678,
        protocol,
        device_type: Some(DeviceType::Mouse),
        slot,
        path: "/dev/hidraw2".to_owned(),
        warning: None,
        configurable: false,
    }
}

#[test]
fn test_from_inspection_full_mouse_populates_all_sections() {
    let inspection = DeviceInspection {
        device: InspectedDevice::Hid(sample_hid_mouse(
            Some(1),
            DeviceProtocol::Vendor {
                name: "VendorProto".to_owned(),
                version: Some("VendorProto 4.5".to_owned()),
            },
        )),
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
                        entity_type: FirmwareEntityType::Bootloader,
                        prefix: Some("BOT".to_owned()),
                        version: "1.0.0".to_owned(),
                    },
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
        warnings: vec![],
    };

    let model = MouseDetailModel::from_inspection(&inspection);

    assert_eq!(model.id, "dev:mouse-1");
    assert_eq!(model.name, "Aero Pro Wireless");
    assert_eq!(model.header_meta, vec!["Mouse", "VendorProto"]);

    let battery = model.battery.expect("battery should be populated");
    assert_eq!(battery.short_label, "84%");
    assert_eq!(battery.detail_label, "84% · Discharging");
    assert_eq!(battery.level_label.as_deref(), Some("Good"));
    assert_eq!(battery.severity, BatterySeverity::Ok);

    assert!(model.dpi.editable);
    assert_eq!(model.dpi.current, Some(1600));
    assert!(!model.dpi.supports_slider());
    assert_eq!(model.dpi.default, Some(800));
    let range = model.dpi.range.expect("DPI range should be populated");
    assert_eq!(range.min, 100);
    assert_eq!(range.max, 25600);
    assert_eq!(range.step, Some(50));
    let expected_ratio = (1600.0 - 100.0) / (25600.0 - 100.0);
    assert!((range.fill_ratio - expected_ratio).abs() < 1e-5);
    assert_eq!(
        model.dpi.presets,
        vec![
            DpiPresetItem {
                dpi: 400,
                is_active: false
            },
            DpiPresetItem {
                dpi: 800,
                is_active: false
            },
            DpiPresetItem {
                dpi: 1600,
                is_active: true
            },
            DpiPresetItem {
                dpi: 3200,
                is_active: false
            },
        ]
    );

    assert!(model.polling.editable);
    assert_eq!(model.polling.current_hz, Some(1000));
    assert_eq!(
        model.polling.supported,
        vec![
            PollingRateItem {
                hz: 125,
                is_active: false
            },
            PollingRateItem {
                hz: 250,
                is_active: false
            },
            PollingRateItem {
                hz: 500,
                is_active: false
            },
            PollingRateItem {
                hz: 1000,
                is_active: true
            },
        ]
    );

    let profile = model.profile.expect("profile should be populated");
    assert_eq!(profile.slot_label.as_deref(), Some("Profile 1 / 4"));
    assert_eq!(profile.name.as_deref(), Some("Default"));
    assert_eq!(profile.mode_label.as_deref(), Some("Onboard"));
    assert_eq!(profile.current_mode, Some(ProfileMode::Onboard));
    assert!(profile.supports_profile_mode);
    assert!(profile.supports_onboard_save);
    assert_eq!(profile.active_slot, Some(1));
    assert_eq!(model.onboard_slot_footer.as_deref(), Some("Profile 1/4"));

    assert_eq!(model.firmware_footer.as_deref(), Some("24.1.15"));
    assert_eq!(model.firmware_rows.len(), 3);
    assert_eq!(model.firmware_rows[1].entity_label, "Main");
    assert_eq!(model.firmware_rows[1].version_label, "MPK 24.1.15");

    assert_eq!(model.device_info.manufacturer.as_deref(), Some("Acme"));
    assert_eq!(model.device_info.protocol_short, "VendorProto");
    assert_eq!(model.device_info.protocol_detailed, "VendorProto 4.5");
    assert_eq!(model.device_info.vid_pid, "0x1234:0x5678");
    assert_eq!(model.device_info.path, "/dev/hidraw2");
    assert_eq!(model.device_info.slot_label.as_deref(), Some("Slot 1"));

    assert_eq!(model.capabilities.len(), 6);
    assert!(model.warnings.is_empty());
    assert_eq!(
        model.stage_footer_items,
        vec!["Active DPI: 1600", "Polling: 1000 Hz", "Profile: 1/4",]
    );
}

#[test]
fn test_from_inspection_generic_mouse_handles_missing_telemetry() {
    let inspection = DeviceInspection {
        device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
        capabilities: vec![],
        telemetry: DeviceTelemetry::default(),
        warnings: vec![ProbeWarning::PermissionDenied],
    };

    let model = MouseDetailModel::from_inspection(&inspection);

    assert!(model.battery.is_none());
    assert!(!model.dpi.editable);
    assert_eq!(model.dpi.current, None);
    assert_eq!(model.dpi.default, None);
    assert!(model.dpi.range.is_none());
    assert!(model.dpi.presets.is_empty());
    assert!(!model.polling.editable);
    assert_eq!(model.polling.current_hz, None);
    assert!(model.polling.supported.is_empty());
    assert!(model.profile.is_none());
    assert!(model.onboard_slot_footer.is_none());
    assert!(model.firmware_footer.is_none());
    assert!(model.firmware_rows.is_empty());
    assert!(model.capabilities.is_empty());
    assert_eq!(model.warnings.len(), 1);
    assert_eq!(model.stage_footer_items, vec!["Protocol: USB/HID"]);
}

#[rstest]
#[case(50, 100, 25600, 0.0)]
#[case(30000, 100, 25600, 1.0)]
#[case(800, 800, 800, 0.0)]
#[case(800, 1600, 800, 0.0)]
fn test_dpi_range_clamps_out_of_bounds_and_handles_degenerate_bounds(
    #[case] current: u16,
    #[case] min: u16,
    #[case] max: u16,
    #[case] expected_ratio: f32,
) {
    let inspection = DeviceInspection {
        device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
        capabilities: vec![DeviceCapability::Dpi {
            min: Some(min),
            max: Some(max),
            step: None,
            presets: vec![],
        }],
        telemetry: DeviceTelemetry {
            dpi: Some(DpiTelemetry {
                current,
                default: None,
                stages: None,
            }),
            ..DeviceTelemetry::default()
        },
        warnings: vec![],
    };

    let model = MouseDetailModel::from_inspection(&inspection);
    let range = model.dpi.range.as_ref().expect("range should exist");
    assert!(!range.fill_ratio.is_nan());
    assert!((range.fill_ratio - expected_ratio).abs() < 1e-5);
    assert_eq!(model.dpi.supports_slider(), max > min);
}

#[test]
fn test_slot_ff_omitted_and_firmware_falls_back_to_first_component() {
    let inspection = DeviceInspection {
        device: InspectedDevice::Hid(sample_hid_mouse(Some(0xFF), DeviceProtocol::UsbHid)),
        capabilities: vec![DeviceCapability::Firmware],
        telemetry: DeviceTelemetry {
            firmware: Some(FirmwareInfo {
                components: vec![FirmwareComponent {
                    entity_type: FirmwareEntityType::OpticalSensor,
                    prefix: None,
                    version: "2.3.4".to_owned(),
                }],
            }),
            ..DeviceTelemetry::default()
        },
        warnings: vec![],
    };

    let model = MouseDetailModel::from_inspection(&inspection);
    assert_eq!(model.device_info.slot_label, None);
    assert_eq!(model.firmware_footer.as_deref(), Some("2.3.4"));
}

#[rstest]
#[case(
    Some(84),
    Some(BatteryLevel::Good),
    BatteryChargeState::Discharging,
    BatterySeverity::Ok
)]
#[case(Some(20), None, BatteryChargeState::Discharging, BatterySeverity::Warn)]
#[case(
    Some(50),
    Some(BatteryLevel::Low),
    BatteryChargeState::Discharging,
    BatterySeverity::Warn
)]
#[case(
    Some(10),
    Some(BatteryLevel::Critical),
    BatteryChargeState::Discharging,
    BatterySeverity::Err
)]
#[case(
    Some(80),
    Some(BatteryLevel::Good),
    BatteryChargeState::Error,
    BatterySeverity::Err
)]
#[case(
    Some(15),
    Some(BatteryLevel::Low),
    BatteryChargeState::Charging,
    BatterySeverity::Ok
)]
fn test_battery_severity_mapping(
    #[case] percentage: Option<u8>,
    #[case] level: Option<BatteryLevel>,
    #[case] charging_state: BatteryChargeState,
    #[case] expected: BatterySeverity,
) {
    let inspection = DeviceInspection {
        device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
        capabilities: vec![DeviceCapability::Battery],
        telemetry: DeviceTelemetry {
            battery: Some(BatteryStatus {
                percentage,
                level,
                charging_state,
            }),
            ..DeviceTelemetry::default()
        },
        warnings: vec![],
    };

    let model = MouseDetailModel::from_inspection(&inspection);
    assert_eq!(model.battery.unwrap().severity, expected);
}

#[test]
fn test_from_summary_populates_fallback_metadata() {
    let card = DeviceCardModel {
        id: "dev:1".to_owned(),
        name: "Aero Mouse".to_owned(),
        manufacturer: "Acme".to_owned(),
        vendor_id: 0x1234,
        product_id: 0x0001,
        protocol: DeviceProtocol::UsbHid,
        device_type: Some(DeviceType::Mouse),
        slot: None,
        path: "/dev/hidraw0".to_owned(),
        media_kind: DeviceMediaKind::Photo(HardwarePhoto::Mouse),
        configurable: false,
    };

    let model = MouseDetailModel::from_summary(&card);
    assert_eq!(model.id, "dev:1");
    assert_eq!(model.name, "Aero Mouse");
    assert_eq!(model.header_meta, vec!["Mouse", "USB/HID"]);
    assert_eq!(model.device_info.vid_pid, "0x1234:0x0001");
    assert_eq!(model.device_info.path, "/dev/hidraw0");
    assert!(model.battery.is_none());
    assert!(!model.dpi.editable);
    assert_eq!(model.dpi.current, None);
    assert!(model.firmware_rows.is_empty());
}

#[test]
fn test_profile_mode_not_editable_when_unknown_or_missing() {
    let unknown_mode = DeviceInspection {
        device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
        capabilities: vec![DeviceCapability::OnboardProfiles {
            slot_count: Some(2),
        }],
        telemetry: DeviceTelemetry {
            profile: Some(ProfileSummary {
                active_slot: Some(1),
                name: None,
                mode: Some(ProfileMode::Unknown(9)),
            }),
            ..DeviceTelemetry::default()
        },
        warnings: vec![],
    };
    let model = MouseDetailModel::from_inspection(&unknown_mode);
    let profile = model.profile.expect("profile should exist");
    assert_eq!(profile.current_mode, Some(ProfileMode::Unknown(9)));
    assert!(!profile.supports_profile_mode);

    let missing_mode = DeviceInspection {
        device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
        capabilities: vec![DeviceCapability::OnboardProfiles {
            slot_count: Some(2),
        }],
        telemetry: DeviceTelemetry {
            profile: Some(ProfileSummary {
                active_slot: Some(1),
                name: None,
                mode: None,
            }),
            ..DeviceTelemetry::default()
        },
        warnings: vec![],
    };
    let model = MouseDetailModel::from_inspection(&missing_mode);
    let profile = model.profile.expect("profile should exist");
    assert_eq!(profile.current_mode, None);
    assert!(!profile.supports_profile_mode);

    let no_capability = DeviceInspection {
        device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
        capabilities: vec![],
        telemetry: DeviceTelemetry {
            profile: Some(ProfileSummary {
                active_slot: Some(1),
                name: None,
                mode: Some(ProfileMode::Onboard),
            }),
            ..DeviceTelemetry::default()
        },
        warnings: vec![],
    };
    let model = MouseDetailModel::from_inspection(&no_capability);
    let profile = model.profile.expect("profile should exist");
    assert_eq!(profile.current_mode, Some(ProfileMode::Onboard));
    assert!(!profile.supports_profile_mode);
}

#[test]
fn test_from_inspection_populates_dpi_stages_and_fallback_when_none() {
    use hidra_core::capabilities::DpiStageConfig;

    let stages_cfg = DpiStageConfig {
        slots: vec![Some(400), Some(800), Some(1600), Some(3200), None],
        default_index: 0,
        switched_index: Some(2),
        has_cycle_control: true,
        has_shift_control: true,
    };

    let with_stages = DeviceInspection {
        device: InspectedDevice::Hid(sample_hid_mouse(Some(1), DeviceProtocol::UsbHid)),
        capabilities: vec![DeviceCapability::Dpi {
            min: Some(100),
            max: Some(25600),
            step: Some(50),
            presets: vec![],
        }],
        telemetry: DeviceTelemetry {
            dpi: Some(DpiTelemetry {
                current: 800,
                default: Some(400),
                stages: Some(stages_cfg),
            }),
            ..DeviceTelemetry::default()
        },
        warnings: vec![],
    };

    let model = MouseDetailModel::from_inspection(&with_stages);
    let stages = model
        .dpi
        .stages
        .as_ref()
        .expect("stages view should be populated");
    assert_eq!(stages.default_index, 0);
    assert_eq!(stages.switched_index, Some(2));
    assert!(stages.has_cycle_control);
    assert!(stages.has_shift_control);
    assert!(stages.show_shift_control());
    assert_eq!(stages.slots.len(), 5);
    assert_eq!(stages.slots[0].label, "1: 400★");
    assert_eq!(stages.slots[1].label, "2: 800");
    assert_eq!(stages.slots[2].label, "3: 1600◆");
    assert_eq!(stages.slots[3].label, "4: 3200");
    assert_eq!(stages.slots[4].label, "5: Off");

    // Guard checks: cannot disable default (0), shift (2), or disabled (4).
    assert!(!stages.can_disable_slot(0));
    assert!(!stages.slots[0].can_disable);
    assert!(stages.can_disable_slot(1));
    assert!(stages.slots[1].can_disable);
    assert!(!stages.can_disable_slot(2));
    assert!(!stages.slots[2].can_disable);
    assert!(stages.can_disable_slot(3));
    assert!(stages.slots[3].can_disable);
    assert!(!stages.can_disable_slot(4));
    assert!(!stages.slots[4].can_disable);

    // Single active slot cannot be disabled either.
    let single_active = DpiStagesView::from_config(&DpiStageConfig {
        slots: vec![Some(800), None],
        default_index: 0,
        switched_index: None,
        has_cycle_control: false,
        has_shift_control: false,
    });
    assert!(!single_active.can_disable_slot(0));
    assert!(!single_active.show_shift_control());

    // Fallback when stages is None.
    let without_stages = DeviceInspection {
        device: InspectedDevice::Hid(sample_hid_mouse(Some(1), DeviceProtocol::UsbHid)),
        capabilities: vec![DeviceCapability::Dpi {
            min: Some(100),
            max: Some(25600),
            step: Some(50),
            presets: vec![],
        }],
        telemetry: DeviceTelemetry {
            dpi: Some(DpiTelemetry {
                current: 800,
                default: Some(400),
                stages: None,
            }),
            ..DeviceTelemetry::default()
        },
        warnings: vec![],
    };
    let fallback_model = MouseDetailModel::from_inspection(&without_stages);
    assert!(fallback_model.dpi.stages.is_none());
}

#[test]
fn test_from_inspection_lighting_absent_and_present() {
    use hidra_core::capabilities::{
        LightingEffect, LightingTelemetry, LightingZoneInfo, LightingZoneState, RgbColor,
    };

    let without_lighting = DeviceInspection {
        device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
        capabilities: vec![],
        telemetry: DeviceTelemetry::default(),
        warnings: vec![],
    };
    let model_without = MouseDetailModel::from_inspection(&without_lighting);
    assert!(!model_without.lighting.has_lighting);
    assert!(!model_without.lighting.enabled);
    assert!(model_without.lighting.zones.is_empty());

    let with_lighting = DeviceInspection {
        device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
        capabilities: vec![DeviceCapability::Lighting],
        telemetry: DeviceTelemetry {
            lighting: Some(LightingTelemetry {
                enabled: true,
                zones: vec![LightingZoneInfo {
                    index: 0,
                    name: "Zone 1".to_owned(),
                    supported_effects: vec![
                        LightingEffect::Off,
                        LightingEffect::Static,
                        LightingEffect::Breathing,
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
                sleep_on_idle_enabled: Some(true),
                onboard_supported: false,
            }),
            ..DeviceTelemetry::default()
        },
        warnings: vec![],
    };

    let model_with = MouseDetailModel::from_inspection(&with_lighting);
    assert!(model_with.lighting.has_lighting);
    assert!(model_with.lighting.enabled);
    assert!(model_with.lighting.sleep_on_idle_supported);
    assert_eq!(model_with.lighting.sleep_on_idle_enabled, Some(true));
    assert!(!model_with.lighting.onboard_supported);
    assert_eq!(model_with.lighting.zones.len(), 1);
    assert_eq!(model_with.lighting.zones[0].primary_color_hex, "#10B981");
    assert_eq!(model_with.lighting.zones[0].brightness, 80);
    assert_eq!(model_with.lighting.zones[0].speed, 50);
    assert_eq!(model_with.lighting.footer_summary, "RGB: #10B981 (80%)");
    assert!(
        model_with
            .stage_footer_items
            .contains(&"RGB: #10B981 (80%)".to_owned())
    );

    let mut off_lighting = with_lighting;
    let telemetry = off_lighting.telemetry.lighting.as_mut().unwrap();
    telemetry.enabled = false;
    telemetry.states[0].enabled = false;
    telemetry.states[0].effect = LightingEffect::Off;

    let model_off = MouseDetailModel::from_inspection(&off_lighting);
    assert!(model_off.lighting.has_lighting);
    assert!(!model_off.lighting.enabled);
    assert_eq!(model_off.lighting.footer_summary, "RGB: Off");
    assert!(
        model_off
            .stage_footer_items
            .contains(&"RGB: Off".to_owned())
    );
}

#[test]
fn test_has_mixed_fields_detects_differences_anchored_on_zone_zero() {
    use hidra_core::capabilities::LightingEffect;

    let zone0 = LightingZoneView {
        index: 0,
        name: "Zone 1".to_owned(),
        enabled: true,
        effect: LightingEffect::Static,
        supported_effects: vec![LightingEffect::Off, LightingEffect::Static],
        primary_color_hex: "#10B981".to_owned(),
        secondary_color_hex: None,
        brightness: 80,
        speed: 50,
        supports_per_zone_color: true,
    };

    // Single zone or identical zones -> nothing mixed.
    assert_eq!(
        has_mixed_fields(std::slice::from_ref(&zone0)),
        MixedLightingFields::default()
    );
    let mut zone1_same = zone0.clone();
    zone1_same.index = 1;
    zone1_same.name = "Zone 2".to_owned();
    assert_eq!(
        has_mixed_fields(&[zone0.clone(), zone1_same]),
        MixedLightingFields::default()
    );

    // Differing effect, color, brightness, and speed.
    let mut zone1_diff = zone0.clone();
    zone1_diff.index = 1;
    zone1_diff.name = "Zone 2".to_owned();
    zone1_diff.effect = LightingEffect::Breathing;
    zone1_diff.primary_color_hex = "#38BDF8".to_owned();
    zone1_diff.brightness = 40;
    zone1_diff.speed = 75;

    let mixed = has_mixed_fields(&[zone0, zone1_diff]);
    assert!(mixed.effect);
    assert!(mixed.primary_color);
    assert!(mixed.brightness);
    assert!(mixed.speed);
    assert!(mixed.any());
}

fn make_button(
    cid: u16,
    name: Option<&str>,
    remappable: bool,
    group: u8,
    group_mask: u8,
    remapped_to: Option<u16>,
) -> ButtonInfo {
    ButtonInfo {
        cid,
        name: name.map(str::to_owned),
        task_id: None,
        remappable,
        group,
        group_mask,
        reporting_flags: 0,
        remapped_to,
    }
}

#[test]
fn classify_buttons_splits_hotspots_and_extras_without_collisions() {
    let buttons = vec![
        make_button(0x0050, Some("left-click"), false, 1, 0x01, None),
        make_button(0x0051, Some("right-click"), false, 1, 0x01, None),
        make_button(0x0052, Some("middle-click"), true, 2, 0x06, None),
        make_button(0x0053, Some("back"), true, 2, 0x06, None),
        make_button(0x0056, Some("forward"), true, 2, 0x06, None),
        make_button(0x00FD, Some("dpi-switch"), true, 2, 0x06, None),
        make_button(0x00D7, Some("tilt-left"), true, 3, 0x06, None),
        make_button(0x00D8, Some("sniper"), true, 3, 0x06, None),
        make_button(0x0099, Some("back"), true, 2, 0x06, None),
        make_button(0x00C4, None, true, 0, 0, None),
    ];

    let layout = classify_buttons(&buttons);
    let hotspot_pairs: Vec<(MouseHotspot, u16)> =
        layout.hotspots.iter().map(|(h, b)| (*h, b.cid)).collect();
    assert_eq!(
        hotspot_pairs,
        vec![
            (MouseHotspot::Left, 0x0050),
            (MouseHotspot::Right, 0x0051),
            (MouseHotspot::Middle, 0x0052),
            (MouseHotspot::Back, 0x0053),
            (MouseHotspot::Forward, 0x0056),
            (MouseHotspot::DpiCycle, 0x00FD),
        ]
    );
    let extra_cids: Vec<u16> = layout.extras.iter().map(|b| b.cid).collect();
    assert_eq!(extra_cids, vec![0x00D7, 0x00D8, 0x0099, 0x00C4]);
}

#[test]
fn compatible_remap_targets_respects_group_mask_and_excludes_self() {
    let g1 = make_button(0x0050, Some("left-click"), false, 1, 0x01, None);
    let src_masked = make_button(0x0053, Some("back"), true, 2, 0x06, None);
    let g2 = make_button(0x0056, Some("forward"), true, 2, 0x06, None);
    let g3 = make_button(0x0052, Some("middle-click"), true, 3, 0x06, None);
    let g0 = make_button(0x00C4, None, true, 0, 0, None);
    let g9 = make_button(0x00C5, Some("invalid-group"), true, 9, 0, None);
    let src_open = make_button(0x00FE, Some("dpi-up"), true, 2, 0, None);

    let all = vec![
        g1.clone(),
        src_masked.clone(),
        g2.clone(),
        g3.clone(),
        g0.clone(),
        g9.clone(),
        src_open.clone(),
    ];

    let masked_cids: Vec<u16> = compatible_remap_targets(&src_masked, &all)
        .into_iter()
        .map(|b| b.cid)
        .collect();
    assert_eq!(masked_cids, vec![0x0056, 0x0052, 0x00C4, 0x00FE]);

    let open_cids: Vec<u16> = compatible_remap_targets(&src_open, &all)
        .into_iter()
        .map(|b| b.cid)
        .collect();
    assert_eq!(
        open_cids,
        vec![0x0050, 0x0053, 0x0056, 0x0052, 0x00C4, 0x00C5]
    );
}

#[test]
fn button_display_label_formats_slugs_and_fallback_cid() {
    assert_eq!(
        button_display_label(&make_button(0x0053, Some("back"), true, 2, 0x06, None)),
        "Back"
    );
    assert_eq!(
        button_display_label(&make_button(
            0x00FD,
            Some("dpi-switch"),
            true,
            2,
            0x06,
            None
        )),
        "DPI Switch"
    );
    assert_eq!(
        button_display_label(&make_button(0x00D7, Some("tilt-left"), true, 3, 0x06, None)),
        "Tilt Left"
    );
    assert_eq!(
        button_display_label(&make_button(0x00C4, None, true, 0, 0, None)),
        "0x00C4"
    );
}

#[test]
fn button_target_summary_shows_default_or_resolved_target() {
    let back = make_button(0x0053, Some("back"), true, 2, 0x06, None);
    let back_to_fwd = make_button(0x0053, Some("back"), true, 2, 0x06, Some(0x0056));
    let back_to_unknown = make_button(0x0053, Some("back"), true, 2, 0x06, Some(0x0099));
    let forward = make_button(0x0056, Some("forward"), true, 2, 0x06, None);
    let all = vec![back.clone(), forward];

    assert_eq!(button_target_summary(&back, &all), "Default");
    assert_eq!(
        button_target_summary(&back_to_fwd, &all),
        "Forward (0x0056)"
    );
    assert_eq!(button_target_summary(&back_to_unknown, &all), "0x0099");
}
