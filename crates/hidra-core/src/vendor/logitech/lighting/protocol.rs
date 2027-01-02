use crate::backend::{HidTransport, TransportError};
use crate::capabilities::{LightingEffect, LightingTelemetry, LightingZoneState, RgbColor};
use crate::session::SessionError;
use crate::vendor::logitech::hidpp::{
    HidppCallError, format_hidpp2_error, send_and_receive_checked,
};

pub(crate) const FEATURE_ID_RGB_EFFECTS: u16 = 0x8071;
pub(crate) const FEATURE_ID_PER_KEY_LIGHTING_V2: u16 = 0x8081;

pub(super) const MAX_CLUSTERS: usize = 8;
pub(super) const MAX_EFFECTS_PER_CLUSTER: usize = 16;
pub(super) const MAX_ZONES: usize = 16;

// 0x8071 RGBEffects function IDs (verified on G705 ver=3)
pub(super) const FN_8071_GET_INFO: u8 = 0x00;
pub(super) const FN_8071_GET_EFFECT: u8 = 0x01;
pub(super) const FN_8071_SET_EFFECT: u8 = 0x03;
pub(super) const FN_8071_SLEEP_ON_IDLE: u8 = 0x05;
pub(super) const FN_8071_GET_POWER_SAVE: u8 = 0x07;

// 0x8081 PerKeyLighting2 function IDs
pub(super) const FN_8081_GET_ZONE_INFO: u8 = 0x00;
pub(super) const FN_8081_SET_RANGE_RGB: u8 = 0x06;
pub(super) const FN_8081_COMMIT: u8 = 0x07;

// Verified 0x8081 default zone group descriptors: (zone_id, base_offset).
pub(super) const DEFAULT_8081_ZONES: [(u8, u16); 3] =
    [(0x00, 0x0000), (0x01, 0x0070), (0x02, 0x00e0)];

// Effect IDs used by 0x8071 RGBEffects cluster effect frames.
pub(super) const EFFECT_ID_OFF: u8 = 0x00;
pub(super) const EFFECT_ID_STATIC: u8 = 0x01;
pub(super) const EFFECT_ID_BREATHING: u8 = 0x02;
pub(super) const EFFECT_ID_SPECTRUM: u8 = 0x03;
pub(super) const EFFECT_ID_WAVE: u8 = 0x04;
pub(super) const EFFECT_ID_REACTIVE: u8 = 0x05;

/// Normalized lighting mutation passed from `write/mod.rs` to the lighting protocol driver.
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

pub(super) fn map_effect_from_u16_id(id: u16) -> Option<LightingEffect> {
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

pub(super) fn map_call_error_to_session(
    feature_id: u16,
    function_id: u8,
    err: HidppCallError,
) -> SessionError {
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
pub(super) fn probe_optional(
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
pub(super) fn parse_8071_zone_state(zone_index: u8, payload: &[u8]) -> LightingZoneState {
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

pub(super) fn default_zone_state(zone_index: u8) -> LightingZoneState {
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

pub(super) fn push_unique_effect(effects: &mut Vec<LightingEffect>, effect: LightingEffect) {
    if !effects.contains(&effect) {
        effects.push(effect);
    }
}

pub(super) fn build_8071_effect_frame(zone_index: u8, req: &LightingApplyRequest) -> [u8; 16] {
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

pub(super) fn scale_color_by_brightness(color: RgbColor, brightness: Option<u8>) -> RgbColor {
    let pct = u16::from(brightness.unwrap_or(100).min(100));
    RgbColor {
        r: ((u16::from(color.r) * pct + 50) / 100) as u8,
        g: ((u16::from(color.g) * pct + 50) / 100) as u8,
        b: ((u16::from(color.b) * pct + 50) / 100) as u8,
    }
}

pub(super) fn build_8081_set_range_frame(zone_index: u8, color: RgbColor) -> [u8; 16] {
    let mut params = [0u8; 16];
    params[0] = color.r;
    params[1] = color.g;
    params[2] = color.b;
    params[3] = zone_index;
    params
}

pub(super) fn build_8081_commit_frame() -> [u8; 16] {
    [0u8; 16]
}

pub(super) fn target_zones(current: &LightingTelemetry, requested: Option<u8>) -> Vec<u8> {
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
