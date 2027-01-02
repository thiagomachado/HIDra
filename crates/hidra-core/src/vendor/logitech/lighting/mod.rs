//! Logitech HID++ 2.0 lighting protocol driver for `0x8071` (`RGBEffects`)
//! and `0x8081` (`PerKeyLighting2`).
//!
//! Frame structures were cross-checked against a live Logitech G705 (`046D:C547`,
//! `dev_idx = 0x01`, `0x8071` ver 3, `0x8081` ver 2) and OpenLogi v0.9.0.
//! Onboard profile lighting bytes (`0x8100` `0x01`/`0x05`) are not verified yet,
//! so `onboard_supported` is always reported as `false`.

mod protocol;

use std::collections::HashMap;

use crate::backend::HidTransport;
use crate::capabilities::{
    LightingEffect, LightingTelemetry, LightingZoneInfo, LightingZoneState, RgbColor,
};
use crate::session::SessionError;

use super::hidpp::send_and_receive_checked;

use self::protocol::{
    DEFAULT_8081_ZONES, FN_8071_GET_EFFECT, FN_8071_GET_INFO, FN_8071_GET_POWER_SAVE,
    FN_8071_SET_EFFECT, FN_8071_SLEEP_ON_IDLE, FN_8081_COMMIT, FN_8081_GET_ZONE_INFO,
    FN_8081_SET_RANGE_RGB, MAX_CLUSTERS, MAX_EFFECTS_PER_CLUSTER, MAX_ZONES,
    build_8071_effect_frame, build_8081_commit_frame, build_8081_set_range_frame,
    default_zone_state, map_call_error_to_session, map_effect_from_u16_id, parse_8071_zone_state,
    probe_optional, push_unique_effect, scale_color_by_brightness, target_zones,
};
pub(crate) use self::protocol::{
    FEATURE_ID_PER_KEY_LIGHTING_V2, FEATURE_ID_RGB_EFFECTS, LightingApplyRequest,
};

/// Inspects `0x8071` (`RGBEffects`) and `0x8081` (`PerKeyLighting2`) lighting capabilities
/// and current state.
///
/// Returns `Ok(None)` when neither feature is present in `features`.
/// Propagates `TransportError::PermissionDenied` immediately.
pub(crate) fn inspect_lighting(
    transport: &mut dyn HidTransport,
    device_index: u8,
    features: &HashMap<u16, u8>,
) -> Result<Option<LightingTelemetry>, SessionError> {
    let idx_8071 = features.get(&FEATURE_ID_RGB_EFFECTS).copied();
    let idx_8081 = features.get(&FEATURE_ID_PER_KEY_LIGHTING_V2).copied();

    if idx_8071.is_none() && idx_8081.is_none() {
        return Ok(None);
    }

    let mut zones: Vec<LightingZoneInfo> = Vec::new();
    let mut states: Vec<LightingZoneState> = Vec::new();
    let mut global_8071_effects: Vec<LightingEffect> = Vec::new();
    let mut sleep_on_idle_supported = false;
    let _ = &mut sleep_on_idle_supported;
    let mut sleep_on_idle_enabled = None;

    if let Some(feat_idx) = idx_8071
        && idx_8081.is_none()
    {
        // Real 0x8071 ver=3 enumeration (verified on G705):
        // fn=0x00 [cluster, effect_idx] -> [cluster, effect_idx, eff_id_hi, eff_id_lo, ...].
        for cluster_idx in 0..MAX_CLUSTERS {
            let c = cluster_idx as u8;
            let mut cluster_effects: Vec<LightingEffect> = Vec::new();
            let mut found_any = false;
            for effect_idx in 0..MAX_EFFECTS_PER_CLUSTER {
                let e = effect_idx as u8;
                let Some(reply) =
                    probe_optional(transport, device_index, feat_idx, FN_8071_GET_INFO, &[c, e])?
                else {
                    break;
                };
                found_any = true;
                let effect_id = u16::from_be_bytes([reply[6], reply[7]]);
                if let Some(effect) = map_effect_from_u16_id(effect_id) {
                    push_unique_effect(&mut cluster_effects, effect);
                    push_unique_effect(&mut global_8071_effects, effect);
                }
            }
            if !found_any {
                break;
            }
            let state =
                probe_optional(transport, device_index, feat_idx, FN_8071_GET_EFFECT, &[c])?
                    .map_or_else(
                        || default_zone_state(c),
                        |r| parse_8071_zone_state(c, &r[4..]),
                    );

            zones.push(LightingZoneInfo {
                index: c,
                name: format!("Zone {}", c + 1),
                supported_effects: cluster_effects,
                supports_per_zone_color: false,
            });
            states.push(state);
        }

        // Probe power-save timeout (verified on G705: fn=0x07 [] -> 00 00 00 ff ff 01 2c, 300s).
        // Write frame for 0x8071 ver=3 power-save is not verified yet, so keep
        // `sleep_on_idle_supported = false` until the write payload is confirmed on hardware.
        if let Some(ps_reply) = probe_optional(
            transport,
            device_index,
            feat_idx,
            FN_8071_GET_POWER_SAVE,
            &[],
        )? {
            let timeout_secs = u16::from_be_bytes([ps_reply[9], ps_reply[10]]);
            if timeout_secs > 0 {
                sleep_on_idle_enabled = Some(ps_reply[4] != 0);
            }
        }
    }

    if let Some(feat_idx) = idx_8081 {
        let mut present_8081_zones: Vec<u8> = Vec::new();
        // On 0x8081 ver=2 (e.g. G705), `fn 0x00` with empty params returns
        // `00 00 0f 00 ...`, where byte `reply[6]` is non-zero.
        if let Some(reply) = probe_optional(
            transport,
            device_index,
            feat_idx,
            FN_8081_GET_ZONE_INFO,
            &[],
        )? && reply[6] != 0
        {
            for &(zone_id, _offset) in &DEFAULT_8081_ZONES {
                present_8081_zones.push(zone_id);
            }
        } else {
            for &(zone_id, _offset) in &DEFAULT_8081_ZONES {
                if let Some(reply) = probe_optional(
                    transport,
                    device_index,
                    feat_idx,
                    FN_8081_GET_ZONE_INFO,
                    &[0x00, zone_id, 0x00],
                )? {
                    let reported_id = if reply[4] == 0 && reply[6] != 0 {
                        zone_id
                    } else {
                        reply[4]
                    };
                    if (reported_id as usize) < MAX_ZONES
                        && !present_8081_zones.contains(&reported_id)
                    {
                        present_8081_zones.push(reported_id);
                    }
                }
            }
        }

        // Hardware animated effect writes on 0x8071 ver=3 (Breathing 0x000a / Spectrum 0x0015)
        // are not yet verified on G705 (fn=0x01/0x02 return ERR 0x05; fn=0x03 returns ERR 0x02).
        // Expose only verified writable effects (Off + Static via 0x8081) on 0x8081 zones so
        // the UI never shows broken buttons.
        for zone_id in present_8081_zones {
            if let Some(existing) = zones.iter_mut().find(|z| z.index == zone_id) {
                existing.supports_per_zone_color = true;
                existing.supported_effects = vec![LightingEffect::Off, LightingEffect::Static];
            } else if zones.len() < MAX_ZONES {
                zones.push(LightingZoneInfo {
                    index: zone_id,
                    name: format!("Zone {}", zone_id + 1),
                    supported_effects: vec![LightingEffect::Off, LightingEffect::Static],
                    supports_per_zone_color: true,
                });
                states.push(default_zone_state(zone_id));
            }
        }
        let _ = global_8071_effects;
    }

    let enabled = if states.is_empty() {
        true
    } else {
        states.iter().any(|s| s.enabled)
    };

    Ok(Some(LightingTelemetry {
        enabled,
        zones,
        states,
        sleep_on_idle_supported,
        sleep_on_idle_enabled,
        onboard_supported: false,
    }))
}

fn send_8081_range_rgb(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feat_8081: u8,
    zone_index: u8,
    color: RgbColor,
) -> Result<(), SessionError> {
    let set_params = build_8081_set_range_frame(zone_index, color);
    send_and_receive_checked(
        transport,
        device_index,
        feat_8081,
        FN_8081_SET_RANGE_RGB,
        &set_params,
    )
    .map_err(|e| {
        map_call_error_to_session(FEATURE_ID_PER_KEY_LIGHTING_V2, FN_8081_SET_RANGE_RGB, e)
    })?;
    Ok(())
}

fn commit_8081(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feat_8081: u8,
) -> Result<(), SessionError> {
    let commit_params = build_8081_commit_frame();
    send_and_receive_checked(
        transport,
        device_index,
        feat_8081,
        FN_8081_COMMIT,
        &commit_params,
    )
    .map_err(|e| map_call_error_to_session(FEATURE_ID_PER_KEY_LIGHTING_V2, FN_8081_COMMIT, e))?;
    Ok(())
}

/// Applies a lighting effect or static per-zone color update using `0x8071` / `0x8081`.
pub(crate) fn apply_lighting(
    transport: &mut dyn HidTransport,
    device_index: u8,
    features: &HashMap<u16, u8>,
    current: &LightingTelemetry,
    change: &LightingApplyRequest,
) -> Result<(), SessionError> {
    let idx_8071 = features.get(&FEATURE_ID_RGB_EFFECTS).copied();
    let idx_8081 = features.get(&FEATURE_ID_PER_KEY_LIGHTING_V2).copied();

    if idx_8071.is_none() && idx_8081.is_none() {
        return Err(SessionError::Protocol(format!(
            "device does not expose HID++ feature 0x{FEATURE_ID_RGB_EFFECTS:04X} or 0x{FEATURE_ID_PER_KEY_LIGHTING_V2:04X}"
        )));
    }

    let effective_effect = if change.enabled {
        change.effect
    } else {
        LightingEffect::Off
    };
    let zones = match change.zone_index {
        Some(idx) => vec![idx],
        None if !current.zones.is_empty() => {
            let matching: Vec<u8> = current
                .zones
                .iter()
                .filter(|z| z.supported_effects.contains(&effective_effect))
                .map(|z| z.index)
                .collect();
            if matching.is_empty() {
                return Err(SessionError::ValidationFailed {
                    reason: format!(
                        "lighting effect {effective_effect:?} is not supported by any zone"
                    ),
                });
            }
            matching
        }
        None => target_zones(current, None),
    };

    let mut pending_8081_commit = false;
    for zone_index in zones {
        if matches!(
            effective_effect,
            LightingEffect::Static | LightingEffect::Off
        ) && let Some(feat_8081) = idx_8081
        {
            let color = if effective_effect == LightingEffect::Off {
                RgbColor { r: 0, g: 0, b: 0 }
            } else {
                let raw = change.primary_color.unwrap_or(RgbColor {
                    r: 0xFF,
                    g: 0xFF,
                    b: 0xFF,
                });
                scale_color_by_brightness(raw, change.brightness)
            };
            send_8081_range_rgb(transport, device_index, feat_8081, zone_index, color)?;
            pending_8081_commit = true;
            continue;
        }

        if let Some(feat_8071) = idx_8071 {
            let params = build_8071_effect_frame(zone_index, change);
            send_and_receive_checked(
                transport,
                device_index,
                feat_8071,
                FN_8071_SET_EFFECT,
                &params,
            )
            .map_err(|e| {
                map_call_error_to_session(FEATURE_ID_RGB_EFFECTS, FN_8071_SET_EFFECT, e)
            })?;
        } else if let Some(feat_8081) = idx_8081 {
            let color = if effective_effect == LightingEffect::Off {
                RgbColor { r: 0, g: 0, b: 0 }
            } else {
                let raw = change.primary_color.unwrap_or(RgbColor {
                    r: 0xFF,
                    g: 0xFF,
                    b: 0xFF,
                });
                scale_color_by_brightness(raw, change.brightness)
            };
            send_8081_range_rgb(transport, device_index, feat_8081, zone_index, color)?;
            pending_8081_commit = true;
        }
    }

    if pending_8081_commit && let Some(feat_8081) = idx_8081 {
        commit_8081(transport, device_index, feat_8081)?;
    }

    Ok(())
}

/// Updates the `0x8071` sleep-on-idle setting without touching zone colors or effects.
pub(crate) fn apply_sleep_on_idle(
    transport: &mut dyn HidTransport,
    device_index: u8,
    features: &HashMap<u16, u8>,
    enabled: bool,
) -> Result<(), SessionError> {
    let feat_8071 = features
        .get(&FEATURE_ID_RGB_EFFECTS)
        .copied()
        .ok_or_else(|| {
            SessionError::Protocol(format!(
                "device does not expose HID++ feature 0x{FEATURE_ID_RGB_EFFECTS:04X} for sleep-on-idle control"
            ))
        })?;

    let val = u8::from(enabled);
    send_and_receive_checked(
        transport,
        device_index,
        feat_8071,
        FN_8071_SLEEP_ON_IDLE,
        &[val],
    )
    .map_err(|e| map_call_error_to_session(FEATURE_ID_RGB_EFFECTS, FN_8071_SLEEP_ON_IDLE, e))?;

    Ok(())
}

/// Replays saved zone states and `sleep_on_idle_enabled` (when supported) onto the device.
pub(crate) fn restore_lighting(
    transport: &mut dyn HidTransport,
    device_index: u8,
    features: &HashMap<u16, u8>,
    snapshot: &LightingTelemetry,
) -> Result<(), SessionError> {
    for state in &snapshot.states {
        let req = LightingApplyRequest {
            zone_index: Some(state.index),
            enabled: state.enabled,
            effect: state.effect,
            primary_color: state.primary_color,
            secondary_color: state.secondary_color,
            brightness: state.brightness,
            speed: state.speed,
        };
        apply_lighting(transport, device_index, features, snapshot, &req)?;
    }

    if snapshot.sleep_on_idle_supported
        && let Some(enabled) = snapshot.sleep_on_idle_enabled
    {
        apply_sleep_on_idle(transport, device_index, features, enabled)?;
    }

    Ok(())
}

#[cfg(test)]
mod tests;
