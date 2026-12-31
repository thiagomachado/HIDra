use crate::capabilities::{DeviceCapability, LightingEffect, LightingTelemetry, ProfileMode};

use super::types::{ButtonInfo, ConfigChange, SessionError};

pub const ONBOARD_RUNTIME_NOTE: &str = "Device is in Onboard mode; runtime DPI/polling-rate changes are volatile and may reset when switching profiles or power-cycling.";
pub const ONBOARD_BUTTON_NOTE: &str = "Device is in Onboard mode; button remapping may be ignored until Host mode is active (run 'hidra profile mode <id> host').";

/// Resolve a user-supplied button specifier (hex CID, decimal CID, or normalized name slug)
/// against the buttons reported by a device.
pub fn resolve_button_spec(spec: &str, buttons: &[ButtonInfo]) -> Result<u16, SessionError> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(SessionError::ButtonNotFound {
            spec: spec.to_string(),
        });
    }

    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        if !hex.is_empty()
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(cid) = u16::from_str_radix(hex, 16)
            && buttons.iter().any(|b| b.cid == cid)
        {
            return Ok(cid);
        }
        return Err(SessionError::ButtonNotFound {
            spec: spec.to_string(),
        });
    }

    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        if let Ok(cid) = trimmed.parse::<u16>()
            && buttons.iter().any(|b| b.cid == cid)
        {
            return Ok(cid);
        }
        return Err(SessionError::ButtonNotFound {
            spec: spec.to_string(),
        });
    }

    let normalized: String = trimmed
        .chars()
        .map(|c| match c {
            '_' | ' ' => '-',
            _ => c.to_ascii_lowercase(),
        })
        .collect();

    buttons
        .iter()
        .find(|b| b.name.as_deref() == Some(normalized.as_str()))
        .map(|b| b.cid)
        .ok_or_else(|| SessionError::ButtonNotFound {
            spec: spec.to_string(),
        })
}

pub(super) fn validate_change(
    change: &ConfigChange,
    capabilities: &[DeviceCapability],
    buttons: &[ButtonInfo],
    lighting: Option<&LightingTelemetry>,
) -> Result<(), SessionError> {
    match change {
        ConfigChange::SetDpi { dpi } => {
            let Some(DeviceCapability::Dpi {
                min,
                max,
                step,
                presets,
            }) = capabilities
                .iter()
                .find(|cap| matches!(cap, DeviceCapability::Dpi { .. }))
            else {
                return Err(SessionError::ValidationFailed {
                    reason: "device does not support DPI configuration".to_string(),
                });
            };
            if *dpi == 0 {
                return Err(SessionError::ValidationFailed {
                    reason: "DPI value must be greater than 0".to_string(),
                });
            }
            if !presets.is_empty() {
                if !presets.contains(dpi) {
                    return Err(SessionError::ValidationFailed {
                        reason: format!("DPI {dpi} is not one of supported presets: {presets:?}"),
                    });
                }
                return Ok(());
            }
            if let Some(min_dpi) = min
                && dpi < min_dpi
            {
                return Err(SessionError::ValidationFailed {
                    reason: format!("DPI {dpi} is below minimum {min_dpi}"),
                });
            }
            if let Some(max_dpi) = max
                && dpi > max_dpi
            {
                return Err(SessionError::ValidationFailed {
                    reason: format!("DPI {dpi} exceeds maximum {max_dpi}"),
                });
            }
            if let Some(step_dpi) = step
                && *step_dpi > 0
            {
                let base = min.unwrap_or(0);
                if !(dpi - base).is_multiple_of(*step_dpi) {
                    return Err(SessionError::ValidationFailed {
                        reason: format!(
                            "DPI {dpi} is not aligned to step {step_dpi} from base {base}"
                        ),
                    });
                }
            }
            Ok(())
        }
        ConfigChange::SetPollingRate { hz } => {
            let Some(DeviceCapability::PollingRate { supported_hz }) = capabilities
                .iter()
                .find(|cap| matches!(cap, DeviceCapability::PollingRate { .. }))
            else {
                return Err(SessionError::ValidationFailed {
                    reason: "device does not support polling rate configuration".to_string(),
                });
            };
            if supported_hz.is_empty() || !supported_hz.contains(hz) {
                return Err(SessionError::ValidationFailed {
                    reason: format!(
                        "polling rate {hz} Hz is not supported (available: {supported_hz:?})"
                    ),
                });
            }
            Ok(())
        }
        ConfigChange::SwitchProfileSlot { slot } => {
            let Some(DeviceCapability::OnboardProfiles { slot_count }) = capabilities
                .iter()
                .find(|cap| matches!(cap, DeviceCapability::OnboardProfiles { .. }))
            else {
                return Err(SessionError::ValidationFailed {
                    reason: "device does not support onboard profile slots".to_string(),
                });
            };
            if *slot == 0 {
                return Err(SessionError::ValidationFailed {
                    reason: "profile slot must be at least 1".to_string(),
                });
            }
            if let Some(count) = slot_count
                && slot > count
            {
                return Err(SessionError::ValidationFailed {
                    reason: format!("profile slot {slot} exceeds available slot count {count}"),
                });
            }
            Ok(())
        }
        ConfigChange::SetProfileMode { mode } => {
            if !capabilities
                .iter()
                .any(|cap| matches!(cap, DeviceCapability::OnboardProfiles { .. }))
            {
                return Err(SessionError::ValidationFailed {
                    reason: "device does not support onboard profile mode switching".to_string(),
                });
            }
            match mode {
                ProfileMode::Onboard | ProfileMode::Host => Ok(()),
                ProfileMode::Unknown(raw) => Err(SessionError::ValidationFailed {
                    reason: format!("unsupported profile mode: Unknown({raw})"),
                }),
            }
        }
        ConfigChange::RemapButton {
            source_cid,
            target_cid,
        } => {
            ensure_button_mapping_capability(capabilities)?;
            if *target_cid == 0 {
                return Err(SessionError::ValidationFailed {
                    reason: "target button CID cannot be 0".to_string(),
                });
            }
            let source = find_remappable_source(*source_cid, buttons)?;
            let Some(target) = buttons.iter().find(|b| b.cid == *target_cid) else {
                return Err(SessionError::ValidationFailed {
                    reason: format!("target button 0x{target_cid:04x} was not found on device"),
                });
            };
            if source.group_mask != 0 && target.group != 0 {
                let allowed =
                    target.group <= 8 && (source.group_mask & (1u8 << (target.group - 1))) != 0;
                if !allowed {
                    return Err(SessionError::ValidationFailed {
                        reason: format!(
                            "button 0x{source_cid:04x} (group_mask=0x{:02x}) cannot be remapped to target 0x{target_cid:04x} (group={})",
                            source.group_mask, target.group
                        ),
                    });
                }
            }
            Ok(())
        }
        ConfigChange::ResetButton { source_cid } => {
            ensure_button_mapping_capability(capabilities)?;
            find_remappable_source(*source_cid, buttons)?;
            Ok(())
        }
        ConfigChange::SetLighting {
            zone_index,
            enabled,
            effect,
            brightness,
            speed,
            ..
        } => {
            ensure_lighting_capability(capabilities)?;
            if *enabled && *effect == LightingEffect::Off {
                return Err(SessionError::ValidationFailed {
                    reason: "cannot enable lighting with effect Off".to_string(),
                });
            }
            if let Some(b) = brightness {
                if *enabled && *b == 0 {
                    return Err(SessionError::ValidationFailed {
                        reason: "brightness must be at least 1 when lighting is enabled"
                            .to_string(),
                    });
                }
                if *b > 100 {
                    return Err(SessionError::ValidationFailed {
                        reason: format!("brightness {b} exceeds maximum 100"),
                    });
                }
            }
            if let Some(s) = speed
                && !(10..=100).contains(s)
            {
                return Err(SessionError::ValidationFailed {
                    reason: format!("speed {s} must be between 10 and 100"),
                });
            }
            if let Some(idx) = zone_index {
                let Some(info) = lighting else {
                    return Err(SessionError::ValidationFailed {
                        reason: format!(
                            "lighting zone {idx} is unavailable: no lighting telemetry"
                        ),
                    });
                };
                let Some(zone) = info.zones.iter().find(|z| z.index == *idx) else {
                    return Err(SessionError::ValidationFailed {
                        reason: format!("lighting zone {idx} was not found on device"),
                    });
                };
                if !zone.supported_effects.contains(effect) {
                    return Err(SessionError::ValidationFailed {
                        reason: format!(
                            "lighting effect {effect:?} is not supported by zone {idx} ({})",
                            zone.name
                        ),
                    });
                }
            } else if *enabled
                && let Some(info) = lighting
                && !info.zones.is_empty()
                && !info
                    .zones
                    .iter()
                    .any(|z| z.supported_effects.contains(effect))
            {
                return Err(SessionError::ValidationFailed {
                    reason: format!("lighting effect {effect:?} is not supported by any zone"),
                });
            }
            Ok(())
        }
        ConfigChange::SetLightingSleepOnIdle { .. } => {
            ensure_lighting_capability(capabilities)?;
            if !lighting.is_some_and(|l| l.sleep_on_idle_supported) {
                return Err(SessionError::ValidationFailed {
                    reason: "device does not support lighting sleep-on-idle configuration"
                        .to_string(),
                });
            }
            Ok(())
        }
    }
}

fn ensure_lighting_capability(capabilities: &[DeviceCapability]) -> Result<(), SessionError> {
    if capabilities
        .iter()
        .any(|cap| matches!(cap, DeviceCapability::Lighting))
    {
        Ok(())
    } else {
        Err(SessionError::ValidationFailed {
            reason: "device does not support lighting configuration".to_string(),
        })
    }
}

fn ensure_button_mapping_capability(capabilities: &[DeviceCapability]) -> Result<(), SessionError> {
    if capabilities
        .iter()
        .any(|cap| matches!(cap, DeviceCapability::ButtonMapping))
    {
        Ok(())
    } else {
        Err(SessionError::ValidationFailed {
            reason: "device does not support button mapping".to_string(),
        })
    }
}

fn find_remappable_source(
    source_cid: u16,
    buttons: &[ButtonInfo],
) -> Result<&ButtonInfo, SessionError> {
    let Some(source) = buttons.iter().find(|b| b.cid == source_cid) else {
        return Err(SessionError::ValidationFailed {
            reason: format!("source button 0x{source_cid:04x} was not found on device"),
        });
    };
    if !source.remappable {
        return Err(SessionError::ValidationFailed {
            reason: format!("button 0x{source_cid:04x} is not remappable"),
        });
    }
    Ok(source)
}

pub(super) fn same_change_key(a: &ConfigChange, b: &ConfigChange) -> bool {
    match (a, b) {
        (ConfigChange::SetDpi { .. }, ConfigChange::SetDpi { .. })
        | (ConfigChange::SetPollingRate { .. }, ConfigChange::SetPollingRate { .. })
        | (ConfigChange::SwitchProfileSlot { .. }, ConfigChange::SwitchProfileSlot { .. })
        | (ConfigChange::SetProfileMode { .. }, ConfigChange::SetProfileMode { .. })
        | (
            ConfigChange::SetLightingSleepOnIdle { .. },
            ConfigChange::SetLightingSleepOnIdle { .. },
        ) => true,
        (
            ConfigChange::SetLighting { zone_index: a, .. },
            ConfigChange::SetLighting { zone_index: b, .. },
        ) => a == b,
        (
            ConfigChange::RemapButton { source_cid: a, .. }
            | ConfigChange::ResetButton { source_cid: a },
            ConfigChange::RemapButton { source_cid: b, .. }
            | ConfigChange::ResetButton { source_cid: b },
        ) => a == b,
        _ => false,
    }
}

pub(super) fn append_onboard_notes(
    notes: &mut Vec<String>,
    initial_mode: Option<ProfileMode>,
    changes: &[ConfigChange],
) {
    if initial_mode != Some(ProfileMode::Onboard) {
        return;
    }
    let switching_to_host = changes.iter().any(|c| {
        matches!(
            c,
            ConfigChange::SetProfileMode {
                mode: ProfileMode::Host
            }
        )
    });
    if switching_to_host {
        return;
    }
    if changes.iter().any(|c| {
        matches!(
            c,
            ConfigChange::SetDpi { .. } | ConfigChange::SetPollingRate { .. }
        )
    }) {
        notes.push(ONBOARD_RUNTIME_NOTE.to_string());
    }
    if changes.iter().any(|c| {
        matches!(
            c,
            ConfigChange::RemapButton { .. } | ConfigChange::ResetButton { .. }
        )
    }) {
        notes.push(ONBOARD_BUTTON_NOTE.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::{LightingEffect, LightingTelemetry, LightingZoneInfo, RgbColor};

    fn sample_lighting(sleep_on_idle_supported: bool) -> LightingTelemetry {
        LightingTelemetry {
            enabled: true,
            zones: vec![LightingZoneInfo {
                index: 0,
                name: "logo".to_string(),
                supported_effects: vec![
                    LightingEffect::Off,
                    LightingEffect::Static,
                    LightingEffect::Breathing,
                ],
                supports_per_zone_color: true,
            }],
            states: Vec::new(),
            sleep_on_idle_supported,
            sleep_on_idle_enabled: None,
            onboard_supported: true,
        }
    }

    #[test]
    fn test_validate_lighting_rejects_missing_capability() {
        let lighting = sample_lighting(true);
        let change = ConfigChange::SetLighting {
            zone_index: Some(0),
            enabled: true,
            effect: LightingEffect::Static,
            primary_color: Some(RgbColor {
                r: 0x10,
                g: 0xB9,
                b: 0x81,
            }),
            secondary_color: None,
            brightness: Some(80),
            speed: None,
        };
        assert!(matches!(
            validate_change(&change, &[], &[], Some(&lighting)),
            Err(SessionError::ValidationFailed { .. })
        ));
    }

    #[test]
    fn test_validate_lighting_rejects_invalid_effect_and_ranges() {
        let caps = [DeviceCapability::Lighting];
        let lighting = sample_lighting(true);

        // enabled: true with effect: Off
        assert!(matches!(
            validate_change(
                &ConfigChange::SetLighting {
                    zone_index: Some(0),
                    enabled: true,
                    effect: LightingEffect::Off,
                    primary_color: None,
                    secondary_color: None,
                    brightness: Some(80),
                    speed: None,
                },
                &caps,
                &[],
                Some(&lighting),
            ),
            Err(SessionError::ValidationFailed { .. })
        ));

        // enabled: true with brightness 0 and 101
        for bad_brightness in [0u8, 101u8] {
            assert!(matches!(
                validate_change(
                    &ConfigChange::SetLighting {
                        zone_index: Some(0),
                        enabled: true,
                        effect: LightingEffect::Static,
                        primary_color: None,
                        secondary_color: None,
                        brightness: Some(bad_brightness),
                        speed: None,
                    },
                    &caps,
                    &[],
                    Some(&lighting),
                ),
                Err(SessionError::ValidationFailed { .. })
            ));
        }

        // speed 9 and 101
        for bad_speed in [9u8, 101u8] {
            assert!(matches!(
                validate_change(
                    &ConfigChange::SetLighting {
                        zone_index: Some(0),
                        enabled: true,
                        effect: LightingEffect::Breathing,
                        primary_color: None,
                        secondary_color: None,
                        brightness: Some(80),
                        speed: Some(bad_speed),
                    },
                    &caps,
                    &[],
                    Some(&lighting),
                ),
                Err(SessionError::ValidationFailed { .. })
            ));
        }

        // unknown zone_index
        assert!(matches!(
            validate_change(
                &ConfigChange::SetLighting {
                    zone_index: Some(99),
                    enabled: true,
                    effect: LightingEffect::Static,
                    primary_color: None,
                    secondary_color: None,
                    brightness: Some(80),
                    speed: None,
                },
                &caps,
                &[],
                Some(&lighting),
            ),
            Err(SessionError::ValidationFailed { .. })
        ));

        // unsupported effect for zone
        assert!(matches!(
            validate_change(
                &ConfigChange::SetLighting {
                    zone_index: Some(0),
                    enabled: true,
                    effect: LightingEffect::Reactive,
                    primary_color: None,
                    secondary_color: None,
                    brightness: Some(80),
                    speed: None,
                },
                &caps,
                &[],
                Some(&lighting),
            ),
            Err(SessionError::ValidationFailed { .. })
        ));

        // sleep_on_idle_supported == false
        let no_sleep = sample_lighting(false);
        assert!(matches!(
            validate_change(
                &ConfigChange::SetLightingSleepOnIdle { enabled: true },
                &caps,
                &[],
                Some(&no_sleep),
            ),
            Err(SessionError::ValidationFailed { .. })
        ));
    }

    #[test]
    fn test_validate_lighting_accepts_valid_changes() {
        let caps = [DeviceCapability::Lighting];
        let lighting = sample_lighting(true);

        assert!(
            validate_change(
                &ConfigChange::SetLighting {
                    zone_index: None,
                    enabled: false,
                    effect: LightingEffect::Off,
                    primary_color: None,
                    secondary_color: None,
                    brightness: None,
                    speed: None,
                },
                &caps,
                &[],
                Some(&lighting),
            )
            .is_ok()
        );

        assert!(
            validate_change(
                &ConfigChange::SetLighting {
                    zone_index: Some(0),
                    enabled: true,
                    effect: LightingEffect::Breathing,
                    primary_color: Some(RgbColor {
                        r: 0x10,
                        g: 0xB9,
                        b: 0x81,
                    }),
                    secondary_color: None,
                    brightness: Some(80),
                    speed: Some(50),
                },
                &caps,
                &[],
                Some(&lighting),
            )
            .is_ok()
        );

        assert!(
            validate_change(
                &ConfigChange::SetLightingSleepOnIdle { enabled: true },
                &caps,
                &[],
                Some(&lighting),
            )
            .is_ok()
        );
    }
}
