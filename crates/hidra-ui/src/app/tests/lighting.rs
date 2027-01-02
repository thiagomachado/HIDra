use super::*;
use hidra_core::capabilities::DeviceCapability;

fn loaded_lighting_detail_state(
    supported_effects: Vec<hidra_core::capabilities::LightingEffect>,
) -> AppState {
    use hidra_core::capabilities::{
        LightingEffect, LightingTelemetry, LightingZoneInfo, LightingZoneState, RgbColor,
    };

    let mut state = loaded_state_with_mice();
    assert!(state.apply_message(Message::SelectDevice("mouse:1".to_owned())));
    let mut inspection = sample_inspection("mouse:1");
    inspection.capabilities.push(DeviceCapability::Lighting);
    inspection.telemetry.lighting = Some(LightingTelemetry {
        enabled: true,
        zones: vec![
            LightingZoneInfo {
                index: 0,
                name: "Zone 1".to_owned(),
                supported_effects: supported_effects.clone(),
                supports_per_zone_color: true,
            },
            LightingZoneInfo {
                index: 1,
                name: "Zone 2".to_owned(),
                supported_effects,
                supports_per_zone_color: true,
            },
        ],
        states: vec![
            LightingZoneState {
                index: 0,
                enabled: true,
                effect: LightingEffect::Breathing,
                primary_color: Some(RgbColor {
                    r: 0x10,
                    g: 0xB9,
                    b: 0x81,
                }),
                secondary_color: None,
                brightness: Some(80),
                speed: Some(60),
            },
            LightingZoneState {
                index: 1,
                enabled: true,
                effect: LightingEffect::Breathing,
                primary_color: Some(RgbColor {
                    r: 0x38,
                    g: 0xBD,
                    b: 0xF8,
                }),
                secondary_color: None,
                brightness: Some(80),
                speed: Some(60),
            },
        ],
        sleep_on_idle_supported: true,
        sleep_on_idle_enabled: Some(false),
        onboard_supported: false,
    });
    assert!(state.apply_message(Message::InspectionFinished {
        device_id: "mouse:1".to_owned(),
        request_id: 1,
        result: Ok(Box::new(inspection)),
    }));
    state
}

#[test]
fn test_toggle_lighting_master_caches_and_restores_last_active_lighting() {
    use hidra_core::capabilities::{LightingEffect, RgbColor};

    let mut state = loaded_lighting_detail_state(vec![
        LightingEffect::Off,
        LightingEffect::Static,
        LightingEffect::Breathing,
    ]);

    // Toggle On -> Off caches active zone state and emits SetLighting { enabled: false }.
    let (applied, pending) = state.apply_message_inner(Message::ToggleLightingMaster);
    assert!(applied);
    match pending {
        Some(PendingTask::ApplyChange {
            change:
                ConfigChange::SetLighting {
                    zone_index: None,
                    enabled: false,
                    effect: LightingEffect::Off,
                    ..
                },
            ..
        }) => {}
        other => panic!("expected SetLighting off pending task, got {other:?}"),
    }
    if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
        let cached = edit
            .last_active_lighting
            .as_ref()
            .expect("last_active_lighting should be cached on On -> Off");
        assert_eq!(cached.effect, LightingEffect::Breathing);
        assert_eq!(
            cached.primary_color,
            Some(RgbColor {
                r: 0x10,
                g: 0xB9,
                b: 0x81,
            })
        );
        assert_eq!(cached.brightness, Some(80));
        assert_eq!(cached.speed, Some(60));
    } else {
        panic!("expected MouseDetail screen");
    }

    // Complete the off transition.
    let ActiveScreen::MouseDetail {
        request_id,
        inspection: InspectionState::Loaded(data),
        ..
    } = &state.screen
    else {
        panic!("expected loaded MouseDetail");
    };
    let off_req = *request_id;
    let off_insp = data.clone();
    assert!(state.apply_message(Message::ApplyChangeFinished {
        device_id: "mouse:1".to_owned(),
        request_id: off_req,
        result: Ok(ApplyResult {
            inspection: off_insp,
            notes: vec![],
        }),
    }));

    // Toggle Off -> On restores cached effect, color, brightness, and speed.
    let (applied, pending) = state.apply_message_inner(Message::ToggleLightingMaster);
    assert!(applied);
    match pending {
        Some(PendingTask::ApplyChange {
            change:
                ConfigChange::SetLighting {
                    zone_index: None,
                    enabled: true,
                    effect: LightingEffect::Breathing,
                    primary_color:
                        Some(RgbColor {
                            r: 0x10,
                            g: 0xB9,
                            b: 0x81,
                        }),
                    brightness: Some(80),
                    speed: Some(60),
                    ..
                },
            ..
        }) => {}
        other => panic!("expected restored SetLighting pending task, got {other:?}"),
    }
}

#[test]
fn test_toggle_lighting_sleep_on_idle_emits_dedicated_change_without_mutating_colors() {
    use hidra_core::capabilities::{LightingEffect, RgbColor};

    let mut state = loaded_lighting_detail_state(vec![
        LightingEffect::Off,
        LightingEffect::Static,
        LightingEffect::Breathing,
    ]);

    let (applied, pending) = state.apply_message_inner(Message::ToggleLightingSleepOnIdle);
    assert!(applied);
    match pending {
        Some(PendingTask::ApplyChange {
            change: ConfigChange::SetLightingSleepOnIdle { enabled: true },
            ..
        }) => {}
        other => panic!("expected SetLightingSleepOnIdle pending task, got {other:?}"),
    }

    if let ActiveScreen::MouseDetail {
        inspection: InspectionState::Loaded(data),
        ..
    } = &state.screen
    {
        let lighting = data.telemetry.lighting.as_ref().unwrap();
        assert_eq!(lighting.sleep_on_idle_enabled, Some(true));
        assert_eq!(
            lighting.states[0].primary_color,
            Some(RgbColor {
                r: 0x10,
                g: 0xB9,
                b: 0x81,
            })
        );
        assert_eq!(
            lighting.states[1].primary_color,
            Some(RgbColor {
                r: 0x38,
                g: 0xBD,
                b: 0xF8,
            })
        );
    } else {
        panic!("expected loaded MouseDetail");
    }
}

#[test]
fn test_apply_lighting_preset_falls_back_to_static_when_preferred_effect_unsupported() {
    use crate::mouse_detail_model::LightingPreset;
    use hidra_core::capabilities::{LightingEffect, RgbColor};

    // Only Off and Static are supported; PelagicCurrent prefers Wave.
    let mut state = loaded_lighting_detail_state(vec![LightingEffect::Off, LightingEffect::Static]);

    let (applied, pending) =
        state.apply_message_inner(Message::ApplyLightingPreset(LightingPreset::PelagicCurrent));
    assert!(applied);
    match pending {
        Some(PendingTask::ApplyChange {
            change:
                ConfigChange::SetLighting {
                    zone_index: None,
                    enabled: true,
                    effect: LightingEffect::Static,
                    primary_color:
                        Some(RgbColor {
                            r: 0x38,
                            g: 0xBD,
                            b: 0xF8,
                        }),
                    ..
                },
            ..
        }) => {}
        other => panic!("expected Static fallback preset pending task, got {other:?}"),
    }
}

#[test]
fn test_active_tab_falls_back_to_sensor_and_dpi_when_inspection_lacks_lighting() {
    use crate::mouse_detail_model::DetailTab;
    use hidra_core::capabilities::LightingEffect;

    let mut state = loaded_lighting_detail_state(vec![LightingEffect::Off, LightingEffect::Static]);
    assert!(state.apply_message(Message::SelectDetailTab(DetailTab::Lighting)));
    if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
        assert_eq!(edit.active_tab, DetailTab::Lighting);
    }

    // Trigger a refresh and finish with an inspection without Lighting.
    assert!(state.apply_message(Message::RefreshRequested));
    let ActiveScreen::MouseDetail { request_id, .. } = &state.screen else {
        panic!("expected MouseDetail");
    };
    let req_id = *request_id;
    assert!(state.apply_message(Message::InspectionFinished {
        device_id: "mouse:1".to_owned(),
        request_id: req_id,
        result: Ok(Box::new(sample_inspection("mouse:1"))),
    }));
    if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
        assert_eq!(edit.active_tab, DetailTab::SensorAndDpi);
    }
}
