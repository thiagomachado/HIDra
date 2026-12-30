//! Logitech HID++ 2.0 lighting protocol driver for `0x8071` (`RGBEffects`)
//! and `0x8081` (`PerKeyLighting2`).
//!
//! Frame structures were cross-checked against a live Logitech G705 (`046D:C547`,
//! `dev_idx = 0x01`, `0x8071` ver 3, `0x8081` ver 2) and OpenLogi v0.9.0.
//! Onboard profile lighting bytes (`0x8100` `0x01`/`0x05`) are not verified yet,
//! so `onboard_supported` is always reported as `false`.

use std::collections::HashMap;

use crate::backend::{HidTransport, TransportError};
use crate::capabilities::{
    LightingEffect, LightingTelemetry, LightingZoneInfo, LightingZoneState, RgbColor,
};
use crate::session::SessionError;

use super::hidpp::{format_hidpp2_error, send_and_receive_checked, HidppCallError};

pub(crate) const FEATURE_ID_RGB_EFFECTS: u16 = 0x8071;
pub(crate) const FEATURE_ID_PER_KEY_LIGHTING_V2: u16 = 0x8081;

const MAX_CLUSTERS: usize = 8;
const MAX_EFFECTS_PER_CLUSTER: usize = 16;
const MAX_ZONES: usize = 16;

// 0x8071 RGBEffects function IDs (verified on G705 ver=3)
const FN_8071_GET_INFO: u8 = 0x00;
const FN_8071_GET_EFFECT: u8 = 0x01;
const FN_8071_SET_EFFECT: u8 = 0x03;
const FN_8071_SLEEP_ON_IDLE: u8 = 0x05;
const FN_8071_GET_POWER_SAVE: u8 = 0x07;

// 0x8081 PerKeyLighting2 function IDs
const FN_8081_GET_ZONE_INFO: u8 = 0x00;
const FN_8081_SET_RANGE_RGB: u8 = 0x06;
const FN_8081_COMMIT: u8 = 0x07;

// Verified 0x8081 default zone group descriptors: (zone_id, base_offset).
const DEFAULT_8081_ZONES: [(u8, u16); 3] = [(0x00, 0x0000), (0x01, 0x0070), (0x02, 0x00e0)];

// Effect IDs used by 0x8071 RGBEffects cluster effect frames.
const EFFECT_ID_OFF: u8 = 0x00;
const EFFECT_ID_STATIC: u8 = 0x01;
const EFFECT_ID_BREATHING: u8 = 0x02;
const EFFECT_ID_SPECTRUM: u8 = 0x03;
const EFFECT_ID_WAVE: u8 = 0x04;
const EFFECT_ID_REACTIVE: u8 = 0x05;

/// Normalized lighting mutation passed from `write.rs` to the lighting protocol driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LightingApplyRequest {
    pub zone_index: Option<u8>,
    pub enabled: bool,
    pub effect: LightingEffect,
    pub primary_color: Option<RgbColor>,
    pub secondary_color: Option<RgbColor>,
    pub brightness: Option<u8>,
    pub speed: Option<u8>,
}

fn map_effect_from_u16_id(id: u16) -> Option<LightingEffect> {
    match id {
        0x0000 => Some(LightingEffect::Off),
        0x0001 => Some(LightingEffect::Static),
        0x0002 | 0x000a => Some(LightingEffect::Breathing),
        0x0003 | 0x0015 => Some(LightingEffect::Spectrum),
        0x0004 => Some(LightingEffect::Wave),
        0x0005 => Some(LightingEffect::Reactive),
        _ => None,
    }
}

fn map_effect_from_id(id: u8) -> Option<LightingEffect> {
    map_effect_from_u16_id(u16::from(id))
}

fn map_effect_to_id(effect: LightingEffect) -> u8 {
    match effect {
        LightingEffect::Off => EFFECT_ID_OFF,
        LightingEffect::Static => EFFECT_ID_STATIC,
        LightingEffect::Breathing => EFFECT_ID_BREATHING,
        LightingEffect::Spectrum => EFFECT_ID_SPECTRUM,
        LightingEffect::Wave => EFFECT_ID_WAVE,
        LightingEffect::Reactive => EFFECT_ID_REACTIVE,
    }
}

fn map_call_error_to_session(feature_id: u16, function_id: u8, err: HidppCallError) -> SessionError {
    match err {
        HidppCallError::Transport(t) => SessionError::Transport(t),
        HidppCallError::Hidpp2 { code } => SessionError::Protocol(format!(
            "HID++ 0x{feature_id:04X} fn 0x{function_id:02X} failed: {} (0x{code:02X})",
            format_hidpp2_error(code)
        )),
        HidppCallError::Hidpp1 { code } => SessionError::Protocol(format!(
            "HID++ 1.0 error on 0x{feature_id:04X} fn 0x{function_id:02X}: 0x{code:02X}"
        )),
    }
}

/// Optional call helper used during read-only inspection.
///
/// Propagates `TransportError::PermissionDenied` immediately; swallows protocol
/// errors and timeouts as `Ok(None)`.
fn probe_optional(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    params: &[u8],
) -> Result<Option<[u8; 20]>, SessionError> {
    match send_and_receive_checked(transport, device_index, feature_index, function_id, params) {
        Ok(reply) => Ok(Some(reply)),
        Err(HidppCallError::Transport(TransportError::PermissionDenied)) => {
            Err(SessionError::Transport(TransportError::PermissionDenied))
        }
        Err(HidppCallError::Transport(TransportError::Io(msg))) => {
            Err(SessionError::Transport(TransportError::Io(msg)))
        }
        Err(_) => Ok(None),
    }
}

/// Parses a `0x8071` `fn 0x01` active effect state reply payload (16 bytes after header).
fn parse_8071_zone_state(zone_index: u8, payload: &[u8]) -> LightingZoneState {
    if payload.len() < 7 {
        return default_zone_state(zone_index);
    }
    let effect = map_effect_from_id(payload[1]).unwrap_or(LightingEffect::Static);
    let enabled = effect != LightingEffect::Off;
    let primary_color = if matches!(
        effect,
        LightingEffect::Static | LightingEffect::Breathing | LightingEffect::Reactive
    ) {
        Some(RgbColor {
            r: payload[2],
            g: payload[3],
            b: payload[4],
        })
    } else {
        None
    };
    let brightness = (payload[5] <= 100).then_some(payload[5]);
    let speed = (payload[6] <= 100).then_some(payload[6]);
    LightingZoneState {
        index: zone_index,
        enabled,
        effect,
        primary_color,
        secondary_color: None,
        brightness,
        speed,
    }
}

fn default_zone_state(zone_index: u8) -> LightingZoneState {
    LightingZoneState {
        index: zone_index,
        enabled: true,
        effect: LightingEffect::Static,
        primary_color: None,
        secondary_color: None,
        brightness: None,
        speed: None,
    }
}

fn push_unique_effect(effects: &mut Vec<LightingEffect>, effect: LightingEffect) {
    if !effects.contains(&effect) {
        effects.push(effect);
    }
}

fn build_8071_effect_frame(zone_index: u8, req: &LightingApplyRequest) -> [u8; 16] {
    let mut params = [0u8; 16];
    let effective_effect = if req.enabled {
        req.effect
    } else {
        LightingEffect::Off
    };
    params[0] = zone_index;
    params[1] = map_effect_to_id(effective_effect);
    if let Some(color) = req.primary_color {
        params[2] = color.r;
        params[3] = color.g;
        params[4] = color.b;
    }
    params[5] = req.brightness.unwrap_or(100).min(100);
    params[6] = req.speed.unwrap_or(50).min(100);
    if let Some(secondary) = req.secondary_color {
        params[7] = secondary.r;
        params[8] = secondary.g;
        params[9] = secondary.b;
    }
    params
}

fn scale_color_by_brightness(color: RgbColor, brightness: Option<u8>) -> RgbColor {
    let pct = u16::from(brightness.unwrap_or(100).min(100));
    RgbColor {
        r: ((u16::from(color.r) * pct + 50) / 100) as u8,
        g: ((u16::from(color.g) * pct + 50) / 100) as u8,
        b: ((u16::from(color.b) * pct + 50) / 100) as u8,
    }
}

fn build_8081_set_range_frame(zone_index: u8, color: RgbColor) -> [u8; 16] {
    let mut params = [0u8; 16];
    params[0] = color.r;
    params[1] = color.g;
    params[2] = color.b;
    params[3] = zone_index;
    params
}

fn build_8081_commit_frame() -> [u8; 16] {
    [0u8; 16]
}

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
    let mut sleep_on_idle_enabled = None;

    if let Some(feat_idx) = idx_8071 {
        // Real 0x8071 ver=3 enumeration (verified on G705):
        // fn=0x00 [cluster, effect_idx] -> [cluster, effect_idx, eff_id_hi, eff_id_lo, ...].
        for cluster_idx in 0..MAX_CLUSTERS {
            let c = cluster_idx as u8;
            let mut cluster_effects: Vec<LightingEffect> = Vec::new();
            let mut found_any = false;
            for effect_idx in 0..MAX_EFFECTS_PER_CLUSTER {
                let e = effect_idx as u8;
                let Some(reply) = probe_optional(
                    transport,
                    device_index,
                    feat_idx,
                    FN_8071_GET_INFO,
                    &[c, e],
                )?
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
            let state = probe_optional(
                transport,
                device_index,
                feat_idx,
                FN_8071_GET_EFFECT,
                &[c],
            )?
            .map_or_else(|| default_zone_state(c), |r| parse_8071_zone_state(c, &r[4..]));

            zones.push(LightingZoneInfo {
                index: c,
                name: format!("Zone {}", c + 1),
                supported_effects: cluster_effects,
                supports_per_zone_color: idx_8081.is_some(),
            });
            states.push(state);
        }

        // Probe real power-save timeout (verified on G705: fn=0x07 [] -> 00 00 00 ff ff 01 2c, 300s).
        if let Some(ps_reply) = probe_optional(
            transport,
            device_index,
            feat_idx,
            FN_8071_GET_POWER_SAVE,
            &[],
        )? {
            let timeout_secs = u16::from_be_bytes([ps_reply[9], ps_reply[10]]);
            if timeout_secs > 0 {
                sleep_on_idle_supported = true;
                sleep_on_idle_enabled = Some(ps_reply[4] != 0);
            }
        }
        if !sleep_on_idle_supported
            && let Some(sleep_reply) = probe_optional(
                transport,
                device_index,
                feat_idx,
                FN_8071_SLEEP_ON_IDLE,
                &[0x00],
            )?
        {
            sleep_on_idle_supported = true;
            sleep_on_idle_enabled = Some(sleep_reply[4] != 0);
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

        for zone_id in present_8081_zones {
            if let Some(existing) = zones.iter_mut().find(|z| z.index == zone_id) {
                existing.supports_per_zone_color = true;
                push_unique_effect(&mut existing.supported_effects, LightingEffect::Off);
                push_unique_effect(&mut existing.supported_effects, LightingEffect::Static);
                for &effect in &global_8071_effects {
                    push_unique_effect(&mut existing.supported_effects, effect);
                }
            } else if zones.len() < MAX_ZONES {
                let mut supported_effects = vec![LightingEffect::Off, LightingEffect::Static];
                for &effect in &global_8071_effects {
                    push_unique_effect(&mut supported_effects, effect);
                }
                zones.push(LightingZoneInfo {
                    index: zone_id,
                    name: format!("Zone {}", zone_id + 1),
                    supported_effects,
                    supports_per_zone_color: true,
                });
                states.push(default_zone_state(zone_id));
            }
        }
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

fn target_zones(current: &LightingTelemetry, requested: Option<u8>) -> Vec<u8> {
    match requested {
        Some(idx) => vec![idx],
        None => {
            if current.zones.is_empty() {
                vec![0]
            } else {
                current.zones.iter().map(|z| z.index).collect()
            }
        }
    }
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
    .map_err(|e| map_call_error_to_session(FEATURE_ID_PER_KEY_LIGHTING_V2, FN_8081_SET_RANGE_RGB, e))?;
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
            .map_err(|e| map_call_error_to_session(FEATURE_ID_RGB_EFFECTS, FN_8071_SET_EFFECT, e))?;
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

    if pending_8081_commit
        && let Some(feat_8081) = idx_8081
    {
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
mod tests {
    use super::*;
    use crate::vendor::logitech::hidpp::{LONG_REPORT_LEN, REPORT_LONG};

    struct RecordedCall {
        feature_index: u8,
        function_id: u8,
        params: [u8; 16],
    }

    fn reply_ok(dev: u8, feat: u8, fn_id: u8, sw: u8, payload: &[u8]) -> [u8; LONG_REPORT_LEN] {
        let mut frame = [0u8; LONG_REPORT_LEN];
        frame[0] = REPORT_LONG;
        frame[1] = dev;
        frame[2] = feat;
        frame[3] = ((fn_id & 0x0F) << 4) | (sw & 0x0F);
        let n = payload.len().min(16);
        frame[4..4 + n].copy_from_slice(&payload[..n]);
        frame
    }

    fn reply_err(dev: u8, feat: u8, fn_id: u8, sw: u8, code: u8) -> [u8; LONG_REPORT_LEN] {
        let mut frame = [0u8; LONG_REPORT_LEN];
        frame[0] = REPORT_LONG;
        frame[1] = dev;
        frame[2] = 0xFF;
        frame[3] = feat;
        frame[4] = ((fn_id & 0x0F) << 4) | (sw & 0x0F);
        frame[5] = code;
        frame
    }

    type MockHandler =
        Box<dyn FnMut(u8, u8, u8, u8, &[u8; 16]) -> Result<[u8; LONG_REPORT_LEN], TransportError>>;

    struct QueuedMockTransport {
        pending_reply: Option<[u8; LONG_REPORT_LEN]>,
        pending_err: Option<TransportError>,
        sent: Vec<RecordedCall>,
        handler: MockHandler,
    }

    impl QueuedMockTransport {
        fn new<F>(handler: F) -> Self
        where
            F: FnMut(u8, u8, u8, u8, &[u8; 16]) -> Result<[u8; LONG_REPORT_LEN], TransportError>
                + 'static,
        {
            Self {
                pending_reply: None,
                pending_err: None,
                sent: Vec::new(),
                handler: Box::new(handler),
            }
        }
    }

    impl HidTransport for QueuedMockTransport {
        fn write(&mut self, data: &[u8]) -> Result<usize, TransportError> {
            let dev = data[1];
            let feat = data[2];
            let fn_id = data[3] >> 4;
            let sw = data[3] & 0x0F;
            let mut params = [0u8; 16];
            let copy_len = data.len().saturating_sub(4).min(16);
            params[..copy_len].copy_from_slice(&data[4..4 + copy_len]);
            self.sent.push(RecordedCall {
                feature_index: feat,
                function_id: fn_id,
                params,
            });
            match (self.handler)(dev, feat, fn_id, sw, &params) {
                Ok(frame) => {
                    self.pending_reply = Some(frame);
                    self.pending_err = None;
                }
                Err(err) => {
                    self.pending_reply = None;
                    self.pending_err = Some(err);
                }
            }
            Ok(data.len())
        }

        fn read_timeout(
            &mut self,
            buf: &mut [u8],
            _timeout_ms: i32,
        ) -> Result<usize, TransportError> {
            if let Some(err) = self.pending_err.take() {
                return Err(err);
            }
            if let Some(frame) = self.pending_reply.take() {
                let n = buf.len().min(frame.len());
                buf[..n].copy_from_slice(&frame[..n]);
                return Ok(n);
            }
            Err(TransportError::Timeout)
        }
    }

    fn g705_features() -> HashMap<u16, u8> {
        let mut map = HashMap::new();
        map.insert(FEATURE_ID_PER_KEY_LIGHTING_V2, 0x09);
        map.insert(FEATURE_ID_RGB_EFFECTS, 0x0A);
        map
    }

    #[test]
    fn inspect_returns_none_when_no_lighting_features_present() {
        let mut transport = QueuedMockTransport::new(|_, _, _, _, _| Err(TransportError::Timeout));
        let features = HashMap::new();
        let result = inspect_lighting(&mut transport, 0x01, &features).unwrap();
        assert!(result.is_none());
        assert!(transport.sent.is_empty());
    }

    #[test]
    fn inspect_decodes_g705_shaped_replies_and_sleep_on_idle() {
        // Real G705 probe replies:
        // 0x8071 fn=0x00 [0, 0..=3] -> 0x0000 (Off), 0x0001 (Static), 0x000a (Breathing), 0x0015 (Spectrum)
        // 0x8071 fn=0x01 [0] -> ERR 0x05 (LOGITECH_INTERNAL)
        // 0x8071 fn=0x07 [] -> 00 00 00 ff ff 01 2c (300s = 5m power-save timeout)
        // 0x8081 fn=0x00 [] -> OK [0x00, 0x00, 0x0f, ...]
        let mut transport = QueuedMockTransport::new(|dev, feat, fn_id, sw, params| {
            match (feat, fn_id) {
                (0x0A, FN_8071_GET_INFO) => {
                    let c = params[0];
                    let e = params[1];
                    match (c, e) {
                        (0, 0) => Ok(reply_ok(dev, feat, fn_id, sw, &[0, 0, 0x00, 0x00])),
                        (0, 1) => Ok(reply_ok(dev, feat, fn_id, sw, &[0, 1, 0x00, 0x01])),
                        (0, 2) => Ok(reply_ok(
                            dev,
                            feat,
                            fn_id,
                            sw,
                            &[0, 2, 0x00, 0x0a, 0xc0, 0x01, 0x1e, 0x0b],
                        )),
                        (0, 3) => Ok(reply_ok(
                            dev,
                            feat,
                            fn_id,
                            sw,
                            &[0, 3, 0x00, 0x15, 0xc0, 0x05, 0x03, 0xe0],
                        )),
                        _ => Ok(reply_err(dev, feat, fn_id, sw, 0x02)),
                    }
                }
                (0x0A, FN_8071_GET_EFFECT) => Ok(reply_err(dev, feat, fn_id, sw, 0x05)),
                (0x0A, FN_8071_GET_POWER_SAVE) => Ok(reply_ok(
                    dev,
                    feat,
                    fn_id,
                    sw,
                    &[0x00, 0x00, 0x00, 0xff, 0xff, 0x01, 0x2c],
                )),
                (0x09, FN_8081_GET_ZONE_INFO) => Ok(reply_ok(dev, feat, fn_id, sw, &[0x00, 0x00, 0x0F])),
                _ => Ok(reply_err(dev, feat, fn_id, sw, 0x07)),
            }
        });

        let telemetry = inspect_lighting(&mut transport, 0x01, &g705_features())
            .unwrap()
            .expect("expected lighting telemetry");

        assert!(!telemetry.onboard_supported);
        assert!(telemetry.sleep_on_idle_supported);
        assert_eq!(telemetry.sleep_on_idle_enabled, Some(false));
        assert_eq!(telemetry.zones.len(), 3);
        assert_eq!(telemetry.states.len(), 3);
        assert!(telemetry.zones.iter().all(|z| z.supports_per_zone_color));
        for z in &telemetry.zones {
            assert!(z.supported_effects.contains(&LightingEffect::Off));
            assert!(z.supported_effects.contains(&LightingEffect::Static));
            assert!(z.supported_effects.contains(&LightingEffect::Breathing));
            assert!(z.supported_effects.contains(&LightingEffect::Spectrum));
        }
    }

    #[test]
    fn inspect_propagates_permission_denied_immediately() {
        let mut transport =
            QueuedMockTransport::new(|_, _, _, _, _| Err(TransportError::PermissionDenied));
        let err = inspect_lighting(&mut transport, 0x01, &g705_features()).unwrap_err();
        assert_eq!(err, SessionError::Transport(TransportError::PermissionDenied));
    }

    #[test]
    fn apply_lighting_uses_8071_for_animated_and_off_and_8081_for_static() {
        let mut transport = QueuedMockTransport::new(|dev, feat, fn_id, sw, _| {
            Ok(reply_ok(dev, feat, fn_id, sw, &[]))
        });

        let current = LightingTelemetry {
            enabled: true,
            zones: vec![
                LightingZoneInfo {
                    index: 0,
                    name: "Zone 1".to_string(),
                    supported_effects: vec![
                        LightingEffect::Off,
                        LightingEffect::Static,
                        LightingEffect::Breathing,
                        LightingEffect::Wave,
                        LightingEffect::Spectrum,
                        LightingEffect::Reactive,
                    ],
                    supports_per_zone_color: true,
                },
                LightingZoneInfo {
                    index: 1,
                    name: "Zone 2".to_string(),
                    supported_effects: vec![
                        LightingEffect::Off,
                        LightingEffect::Static,
                        LightingEffect::Breathing,
                    ],
                    supports_per_zone_color: true,
                },
            ],
            states: vec![],
            sleep_on_idle_supported: true,
            sleep_on_idle_enabled: Some(true),
            onboard_supported: false,
        };

        // Animated effect -> 0x8071 fn 0x03
        apply_lighting(
            &mut transport,
            0x01,
            &g705_features(),
            &current,
            &LightingApplyRequest {
                zone_index: Some(0),
                enabled: true,
                effect: LightingEffect::Breathing,
                primary_color: Some(RgbColor {
                    r: 0x11,
                    g: 0x22,
                    b: 0x33,
                }),
                secondary_color: None,
                brightness: Some(80),
                speed: Some(50),
            },
        )
        .unwrap();

        assert_eq!(transport.sent.len(), 1);
        assert_eq!(transport.sent[0].feature_index, 0x0A);
        assert_eq!(transport.sent[0].function_id, FN_8071_SET_EFFECT);
        assert_eq!(transport.sent[0].params[0], 0);
        assert_eq!(transport.sent[0].params[1], EFFECT_ID_BREATHING);
        assert_eq!(transport.sent[0].params[2], 0x11);
        assert_eq!(transport.sent[0].params[3], 0x22);
        assert_eq!(transport.sent[0].params[4], 0x33);

        // Off (when 0x8081 is present) -> 0x8081 fn 0x06 (0, 0, 0) + commit fn 0x07
        transport.sent.clear();
        apply_lighting(
            &mut transport,
            0x01,
            &g705_features(),
            &current,
            &LightingApplyRequest {
                zone_index: Some(0),
                enabled: false,
                effect: LightingEffect::Off,
                primary_color: None,
                secondary_color: None,
                brightness: None,
                speed: None,
            },
        )
        .unwrap();

        assert_eq!(transport.sent.len(), 2);
        assert_eq!(transport.sent[0].feature_index, 0x09);
        assert_eq!(transport.sent[0].function_id, FN_8081_SET_RANGE_RGB);
        assert_eq!(&transport.sent[0].params[0..3], &[0x00, 0x00, 0x00]);
        assert_eq!(transport.sent[1].feature_index, 0x09);
        assert_eq!(transport.sent[1].function_id, FN_8081_COMMIT);

        // Static per-zone -> 0x8081 fn 0x06 + commit fn 0x07
        transport.sent.clear();
        apply_lighting(
            &mut transport,
            0x01,
            &g705_features(),
            &current,
            &LightingApplyRequest {
                zone_index: Some(1),
                enabled: true,
                effect: LightingEffect::Static,
                primary_color: Some(RgbColor {
                    r: 0xAA,
                    g: 0xBB,
                    b: 0xCC,
                }),
                secondary_color: None,
                brightness: Some(100),
                speed: None,
            },
        )
        .unwrap();

        assert_eq!(transport.sent.len(), 2);
        assert_eq!(transport.sent[0].feature_index, 0x09);
        assert_eq!(transport.sent[0].function_id, FN_8081_SET_RANGE_RGB);
        assert_eq!(transport.sent[0].params[0], 0xAA);
        assert_eq!(transport.sent[0].params[1], 0xBB);
        assert_eq!(transport.sent[0].params[2], 0xCC);
        assert_eq!(transport.sent[0].params[3], 1);
        assert_eq!(transport.sent[1].feature_index, 0x09);
        assert_eq!(transport.sent[1].function_id, FN_8081_COMMIT);
        assert_eq!(transport.sent[1].params[0], 0);
    }

    #[test]
    fn apply_sleep_on_idle_sends_only_power_frame() {
        let mut transport = QueuedMockTransport::new(|dev, feat, fn_id, sw, _| {
            Ok(reply_ok(dev, feat, fn_id, sw, &[]))
        });

        apply_sleep_on_idle(&mut transport, 0x01, &g705_features(), true).unwrap();

        assert_eq!(transport.sent.len(), 1);
        assert_eq!(transport.sent[0].feature_index, 0x0A);
        assert_eq!(transport.sent[0].function_id, FN_8071_SLEEP_ON_IDLE);
        assert_eq!(transport.sent[0].params[0], 1);
    }

    #[test]
    fn restore_lighting_replays_zones_and_sleep_on_idle() {
        let mut transport = QueuedMockTransport::new(|dev, feat, fn_id, sw, _| {
            Ok(reply_ok(dev, feat, fn_id, sw, &[]))
        });

        let snapshot = LightingTelemetry {
            enabled: true,
            zones: vec![
                LightingZoneInfo {
                    index: 0,
                    name: "Zone 1".to_string(),
                    supported_effects: vec![LightingEffect::Off, LightingEffect::Static],
                    supports_per_zone_color: true,
                },
                LightingZoneInfo {
                    index: 1,
                    name: "Zone 2".to_string(),
                    supported_effects: vec![LightingEffect::Off, LightingEffect::Spectrum],
                    supports_per_zone_color: false,
                },
            ],
            states: vec![
                LightingZoneState {
                    index: 0,
                    enabled: true,
                    effect: LightingEffect::Static,
                    primary_color: Some(RgbColor {
                        r: 0x01,
                        g: 0x02,
                        b: 0x03,
                    }),
                    secondary_color: None,
                    brightness: Some(100),
                    speed: None,
                },
                LightingZoneState {
                    index: 1,
                    enabled: true,
                    effect: LightingEffect::Spectrum,
                    primary_color: None,
                    secondary_color: None,
                    brightness: Some(75),
                    speed: Some(40),
                },
            ],
            sleep_on_idle_supported: true,
            sleep_on_idle_enabled: Some(true),
            onboard_supported: false,
        };

        restore_lighting(&mut transport, 0x01, &g705_features(), &snapshot).unwrap();

        // Zone 0 static via 0x8081 (set + commit), Zone 1 spectrum via 0x8071, sleep-on-idle via 0x8071 fn 5
        assert_eq!(transport.sent.len(), 4);
        assert_eq!(transport.sent[0].feature_index, 0x09);
        assert_eq!(transport.sent[0].function_id, FN_8081_SET_RANGE_RGB);
        assert_eq!(transport.sent[1].feature_index, 0x09);
        assert_eq!(transport.sent[1].function_id, FN_8081_COMMIT);
        assert_eq!(transport.sent[2].feature_index, 0x0A);
        assert_eq!(transport.sent[2].function_id, FN_8071_SET_EFFECT);
        assert_eq!(transport.sent[2].params[1], EFFECT_ID_SPECTRUM);
        assert_eq!(transport.sent[3].feature_index, 0x0A);
        assert_eq!(transport.sent[3].function_id, FN_8071_SLEEP_ON_IDLE);
        assert_eq!(transport.sent[3].params[0], 1);
    }
}
