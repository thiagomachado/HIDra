use super::protocol::{
    EFFECT_ID_BREATHING, EFFECT_ID_SPECTRUM, FN_8071_GET_EFFECT, FN_8071_GET_INFO,
    FN_8071_GET_POWER_SAVE, FN_8071_SET_EFFECT, FN_8071_SLEEP_ON_IDLE, FN_8081_COMMIT,
    FN_8081_GET_ZONE_INFO, FN_8081_SET_RANGE_RGB,
};
use super::*;
use crate::backend::TransportError;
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

    fn read_timeout(&mut self, buf: &mut [u8], _timeout_ms: i32) -> Result<usize, TransportError> {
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
    let mut transport =
        QueuedMockTransport::new(|dev, feat, fn_id, sw, params| match (feat, fn_id) {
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
            (0x09, FN_8081_GET_ZONE_INFO) => {
                Ok(reply_ok(dev, feat, fn_id, sw, &[0x00, 0x00, 0x0F]))
            }
            _ => Ok(reply_err(dev, feat, fn_id, sw, 0x07)),
        });

    let telemetry = inspect_lighting(&mut transport, 0x01, &g705_features())
        .unwrap()
        .expect("expected lighting telemetry");

    assert!(!telemetry.onboard_supported);
    assert!(!telemetry.sleep_on_idle_supported);
    assert_eq!(telemetry.sleep_on_idle_enabled, None);
    assert_eq!(telemetry.zones.len(), 3);
    assert_eq!(telemetry.states.len(), 3);
    assert!(telemetry.zones.iter().all(|z| z.supports_per_zone_color));
    for z in &telemetry.zones {
        assert_eq!(
            z.supported_effects,
            vec![LightingEffect::Off, LightingEffect::Static]
        );
    }
}

#[test]
fn inspect_propagates_permission_denied_immediately() {
    let mut transport =
        QueuedMockTransport::new(|_, _, _, _, _| Err(TransportError::PermissionDenied));
    let err = inspect_lighting(&mut transport, 0x01, &g705_features()).unwrap_err();
    assert_eq!(
        err,
        SessionError::Transport(TransportError::PermissionDenied)
    );
}

#[test]
fn apply_lighting_uses_8071_for_animated_and_off_and_8081_for_static() {
    let mut transport =
        QueuedMockTransport::new(|dev, feat, fn_id, sw, _| Ok(reply_ok(dev, feat, fn_id, sw, &[])));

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
    let mut transport =
        QueuedMockTransport::new(|dev, feat, fn_id, sw, _| Ok(reply_ok(dev, feat, fn_id, sw, &[])));

    apply_sleep_on_idle(&mut transport, 0x01, &g705_features(), true).unwrap();

    assert_eq!(transport.sent.len(), 1);
    assert_eq!(transport.sent[0].feature_index, 0x0A);
    assert_eq!(transport.sent[0].function_id, FN_8071_SLEEP_ON_IDLE);
    assert_eq!(transport.sent[0].params[0], 1);
}

#[test]
fn restore_lighting_replays_zones_and_sleep_on_idle() {
    let mut transport =
        QueuedMockTransport::new(|dev, feat, fn_id, sw, _| Ok(reply_ok(dev, feat, fn_id, sw, &[])));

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
