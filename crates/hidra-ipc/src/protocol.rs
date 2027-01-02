use std::io::{Read, Write};

use hidra_core::backend::DiscoveryError;
use hidra_core::{
    ButtonListReport, ConfigChange, DeviceConfigFile, DeviceEvent, DeviceInspection,
    DeviceSnapshot, DiscoveryResult, DpiStageConfig, InspectError, SessionError,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Current wire protocol version spoken by `hidrad` and `hidra-ipc` clients.
pub const PROTOCOL_VERSION: u32 = 1;

/// Maximum allowed serialized frame payload size in bytes (4 MiB).
pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// Default UNIX domain socket path for `hidrad` on Linux.
pub const DEFAULT_SOCKET_PATH: &str = "/run/hidrad/hidrad.sock";

/// Top-level request envelope sent from a client to `hidrad`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcRequest {
    pub protocol_version: u32,
    pub payload: RequestPayload,
}

/// Operation payload inside an [`IpcRequest`].
#[allow(clippy::large_enum_variant)] // Public wire-protocol enum; boxing `RestoreSnapshot` breaks the IPC API for no steady-state gain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestPayload {
    Ping,
    Discover {
        device_config: Option<DeviceConfigFile>,
    },
    Inspect {
        target: String,
    },
    ListButtons {
        target: String,
    },
    CaptureSnapshot {
        target: String,
        validate_changes: Option<Vec<ConfigChange>>,
    },
    ApplyChanges {
        target: String,
        changes: Vec<ConfigChange>,
    },
    RestoreSnapshot {
        target: String,
        snapshot: DeviceSnapshot,
    },
    SaveToOnboard {
        target: String,
        #[serde(default)]
        slot: Option<u8>,
        #[serde(default)]
        dpi_stages: Option<DpiStageConfig>,
    },
    SubscribeEvents {
        target: String,
    },
}

/// Server-pushed event envelope streamed after [`ResponsePayload::Subscribed`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcEvent {
    pub protocol_version: u32,
    pub event: DeviceEvent,
}

/// Top-level response envelope returned from `hidrad` to a client.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IpcResponse {
    pub protocol_version: u32,
    pub result: Result<ResponsePayload, IpcError>,
}

/// Successful operation payload inside an [`IpcResponse`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResponsePayload {
    Pong {
        daemon_version: String,
        protocol_version: u32,
    },
    Discover {
        result: DiscoveryResult,
        updated_config: Option<DeviceConfigFile>,
    },
    Inspect(DeviceInspection),
    ListButtons(ButtonListReport),
    CaptureSnapshot {
        device_id: String,
        snapshot: DeviceSnapshot,
    },
    ApplyChanges(ApplyChangesOutcome),
    RestoreSnapshot(RestoreSnapshotOutcome),
    OnboardSaved(OnboardSavedOutcome),
    Subscribed {
        device_id: String,
    },
}

/// Summary returned after committing configuration changes through [`crate::HidraService`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApplyChangesOutcome {
    pub device_id: String,
    pub applied_changes: Vec<ConfigChange>,
    pub notes: Vec<String>,
}

/// Summary returned after restoring a device snapshot through [`crate::HidraService`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreSnapshotOutcome {
    pub device_id: String,
    pub notes: Vec<String>,
}

/// Summary returned after saving a device's active profile to onboard memory through [`crate::HidraService`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardSavedOutcome {
    pub device_id: String,
    pub slot: u8,
    pub notes: Vec<String>,
}

/// Serializable error type shared across IPC wire responses and local service calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum IpcError {
    #[error("unauthorized for action '{action}': {reason}")]
    Unauthorized { action: String, reason: String },
    #[error("incompatible protocol version: server v{server_version}, client v{client_version}")]
    IncompatibleProtocol {
        server_version: u32,
        client_version: u32,
    },
    #[error("device not found: {target}")]
    NotFound { target: String },
    #[error("ambiguous device target '{target}'; matching device IDs: {}", candidates.join(", "))]
    AmbiguousTarget {
        target: String,
        candidates: Vec<String>,
    },
    #[error("device is read-only and cannot be configured: {id}")]
    ReadOnlyDevice { id: String },
    #[error("device does not support configuration writes: {id}")]
    UnsupportedDevice { id: String },
    #[error("validation failed: {reason}")]
    ValidationFailed { reason: String },
    #[error(
        "backup mismatch: backup targets {backup_vid:04x}:{backup_pid:04x}, device is {device_vid:04x}:{device_pid:04x}"
    )]
    BackupDeviceMismatch {
        backup_vid: u16,
        backup_pid: u16,
        device_vid: u16,
        device_pid: u16,
    },
    #[error("commit failed ({cause}); device state was rolled back")]
    CommitRolledBack { cause: String },
    #[error("commit failed ({cause}) and automatic rollback also failed ({rollback_cause})")]
    CommitRollbackFailed {
        cause: String,
        rollback_cause: String,
    },
    #[error("discovery failed: {0}")]
    Discovery(String),
    #[error("transport error: {0}")]
    Transport(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error(
        "failed to connect to hidrad daemon at '{socket_path}': {message}. \
         Ensure the systemd socket is enabled (`sudo systemctl enable --now hidrad.socket`) \
         or run directly with `--direct` / `HIDRA_DIRECT=1`"
    )]
    ConnectionFailed {
        socket_path: String,
        message: String,
    },
    #[error("internal error: {0}")]
    Internal(String),
}

impl From<DiscoveryError> for IpcError {
    fn from(err: DiscoveryError) -> Self {
        match err {
            DiscoveryError::EnumerationFailed(msg) => Self::Discovery(msg),
        }
    }
}

impl From<InspectError> for IpcError {
    fn from(err: InspectError) -> Self {
        match err {
            InspectError::NotFound { target } => Self::NotFound { target },
            InspectError::AmbiguousTarget { target, candidates } => {
                Self::AmbiguousTarget { target, candidates }
            }
            InspectError::Discovery(err) => err.into(),
        }
    }
}

impl From<SessionError> for IpcError {
    fn from(err: SessionError) -> Self {
        match err {
            SessionError::ReadOnlyDevice { id } => Self::ReadOnlyDevice { id },
            SessionError::UnsupportedDevice { id } => Self::UnsupportedDevice { id },
            SessionError::ButtonNotFound { spec } => Self::ValidationFailed {
                reason: format!("button not found: {spec}"),
            },
            SessionError::ValidationFailed { reason } => Self::ValidationFailed { reason },
            SessionError::NoPendingChanges => Self::ValidationFailed {
                reason: "no pending configuration changes to commit".to_string(),
            },
            SessionError::AlreadyCommitted => {
                Self::Internal("configuration session has already been committed".to_string())
            }
            SessionError::BackupDeviceMismatch {
                backup_vid,
                backup_pid,
                device_vid,
                device_pid,
            } => Self::BackupDeviceMismatch {
                backup_vid,
                backup_pid,
                device_vid,
                device_pid,
            },
            SessionError::CommitRolledBack { cause, .. } => Self::CommitRolledBack { cause },
            SessionError::CommitRollbackFailed {
                cause,
                rollback_cause,
                ..
            } => Self::CommitRollbackFailed {
                cause,
                rollback_cause,
            },
            SessionError::Inspect(err) => err.into(),
            SessionError::Backup(err) => Self::Internal(err.to_string()),
            SessionError::Transport(err) => Self::Transport(err.to_string()),
            SessionError::Protocol(msg) => Self::Protocol(msg),
        }
    }
}

/// Low-level framing errors for length-prefixed JSON frames.
#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("frame payload is empty")]
    EmptyFrame,
    #[error("frame size {size} bytes exceeds maximum allowed {max} bytes")]
    TooLarge { size: usize, max: usize },
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

/// Serializes `msg` as JSON and writes a 4-byte big-endian length-prefixed frame to `writer`.
pub fn write_frame<W: Write, T: Serialize>(writer: &mut W, msg: &T) -> Result<(), FrameError> {
    let payload = serde_json::to_vec(msg)?;
    if payload.is_empty() {
        return Err(FrameError::EmptyFrame);
    }
    if payload.len() > MAX_FRAME_BYTES {
        return Err(FrameError::TooLarge {
            size: payload.len(),
            max: MAX_FRAME_BYTES,
        });
    }
    let len = u32::try_from(payload.len()).map_err(|_| FrameError::TooLarge {
        size: payload.len(),
        max: MAX_FRAME_BYTES,
    })?;
    writer.write_all(&len.to_be_bytes())?;
    writer.write_all(&payload)?;
    writer.flush()?;
    Ok(())
}

/// Reads a 4-byte big-endian length-prefixed JSON frame from `reader` and deserializes it.
pub fn read_frame<R: Read, T: DeserializeOwned>(reader: &mut R) -> Result<T, FrameError> {
    let mut header = [0u8; 4];
    reader.read_exact(&mut header)?;
    let len = u32::from_be_bytes(header) as usize;
    if len == 0 {
        return Err(FrameError::EmptyFrame);
    }
    if len > MAX_FRAME_BYTES {
        return Err(FrameError::TooLarge {
            size: len,
            max: MAX_FRAME_BYTES,
        });
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    let msg = serde_json::from_slice(&buf)?;
    Ok(msg)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use hidra_core::capabilities::{
        DeviceCapability, DeviceTelemetry, InspectedDevice, LightingEffect, LightingTelemetry,
        LightingZoneInfo, LightingZoneState, RgbColor,
    };
    use hidra_core::model::{DeviceProtocol, DeviceType, HidDevice};

    use super::*;

    fn sample_hid_device() -> HidDevice {
        HidDevice {
            id: "1234:5678@1-2:1".to_string(),
            manufacturer: "Generic".to_string(),
            model: "Mouse".to_string(),
            vendor_id: 0x1234,
            product_id: 0x5678,
            protocol: DeviceProtocol::UsbHid,
            device_type: Some(DeviceType::Mouse),
            slot: None,
            path: "/dev/hidraw0".to_string(),
            warning: None,
            configurable: false,
        }
    }

    #[test]
    fn test_lighting_config_changes_round_trip() {
        let changes = vec![
            ConfigChange::SetLighting {
                zone_index: None,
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
            },
            ConfigChange::SetLighting {
                zone_index: Some(1),
                enabled: true,
                effect: LightingEffect::Breathing,
                primary_color: Some(RgbColor {
                    r: 0xFF,
                    g: 0x00,
                    b: 0x80,
                }),
                secondary_color: Some(RgbColor {
                    r: 0x00,
                    g: 0x40,
                    b: 0xFF,
                }),
                brightness: Some(60),
                speed: Some(50),
            },
            ConfigChange::SetLightingSleepOnIdle { enabled: true },
        ];

        let req = IpcRequest {
            protocol_version: PROTOCOL_VERSION,
            payload: RequestPayload::ApplyChanges {
                target: "1234:5678@1-2:1".to_string(),
                changes: changes.clone(),
            },
        };
        let mut req_wire = Vec::new();
        write_frame(&mut req_wire, &req).expect("write_frame ApplyChanges should succeed");
        let decoded_req: IpcRequest = read_frame(&mut Cursor::new(&req_wire))
            .expect("read_frame ApplyChanges should succeed");
        assert_eq!(decoded_req, req);

        let resp = IpcResponse {
            protocol_version: PROTOCOL_VERSION,
            result: Ok(ResponsePayload::ApplyChanges(ApplyChangesOutcome {
                device_id: "1234:5678@1-2:1".to_string(),
                applied_changes: changes,
                notes: vec!["lighting updated".to_string()],
            })),
        };
        let mut resp_wire = Vec::new();
        write_frame(&mut resp_wire, &resp).expect("write_frame ApplyChangesOutcome should succeed");
        let decoded_resp: IpcResponse = read_frame(&mut Cursor::new(&resp_wire))
            .expect("read_frame ApplyChangesOutcome should succeed");
        assert_eq!(decoded_resp, resp);
    }

    #[test]
    fn test_device_inspection_with_lighting_telemetry_round_trip() {
        let lighting = LightingTelemetry {
            enabled: true,
            zones: vec![
                LightingZoneInfo {
                    index: 0,
                    name: "primary".to_string(),
                    supported_effects: vec![
                        LightingEffect::Off,
                        LightingEffect::Static,
                        LightingEffect::Breathing,
                    ],
                    supports_per_zone_color: true,
                },
                LightingZoneInfo {
                    index: 1,
                    name: "logo".to_string(),
                    supported_effects: vec![LightingEffect::Off, LightingEffect::Static],
                    supports_per_zone_color: true,
                },
            ],
            states: vec![
                LightingZoneState {
                    index: 0,
                    enabled: true,
                    effect: LightingEffect::Breathing,
                    primary_color: Some(RgbColor {
                        r: 0x38,
                        g: 0xBD,
                        b: 0xF8,
                    }),
                    secondary_color: None,
                    brightness: Some(90),
                    speed: Some(45),
                },
                LightingZoneState {
                    index: 1,
                    enabled: true,
                    effect: LightingEffect::Static,
                    primary_color: Some(RgbColor {
                        r: 0xFF,
                        g: 0xFF,
                        b: 0xFF,
                    }),
                    secondary_color: None,
                    brightness: Some(100),
                    speed: None,
                },
            ],
            sleep_on_idle_supported: true,
            sleep_on_idle_enabled: Some(false),
            onboard_supported: true,
        };

        let inspection = DeviceInspection {
            device: InspectedDevice::Hid(sample_hid_device()),
            capabilities: vec![DeviceCapability::Lighting],
            telemetry: DeviceTelemetry {
                polling_rate_hz: Some(1000),
                lighting: Some(lighting.clone()),
                ..DeviceTelemetry::default()
            },
            warnings: Vec::new(),
        };

        let resp = IpcResponse {
            protocol_version: PROTOCOL_VERSION,
            result: Ok(ResponsePayload::Inspect(inspection)),
        };
        let mut wire = Vec::new();
        write_frame(&mut wire, &resp).expect("write_frame Inspect with lighting should succeed");
        let decoded: IpcResponse = read_frame(&mut Cursor::new(&wire))
            .expect("read_frame Inspect with lighting should succeed");
        assert_eq!(decoded, resp);

        if let Ok(ResponsePayload::Inspect(decoded_inspection)) = decoded.result {
            assert_eq!(decoded_inspection.telemetry.lighting, Some(lighting));
        } else {
            panic!("expected ResponsePayload::Inspect");
        }
    }

    #[test]
    fn test_legacy_device_inspection_json_without_lighting_deserializes_to_none() {
        let legacy_json = r#"{
            "device": {
                "Hid": {
                    "id": "1234:5678@1-2:1",
                    "manufacturer": "Generic",
                    "model": "Mouse",
                    "vendor_id": 4660,
                    "product_id": 22136,
                    "protocol": "UsbHid",
                    "device_type": "Mouse",
                    "slot": null,
                    "path": "/dev/hidraw0",
                    "warning": null
                }
            },
            "capabilities": [],
            "telemetry": {
                "battery": null,
                "firmware": null,
                "dpi": null,
                "polling_rate_hz": 1000,
                "profile": null
            },
            "warnings": []
        }"#;

        let decoded: DeviceInspection = serde_json::from_str(legacy_json)
            .expect("legacy DeviceInspection JSON without lighting should deserialize");
        assert_eq!(decoded.telemetry.polling_rate_hz, Some(1000));
        assert_eq!(decoded.telemetry.lighting, None);

        let legacy_resp_json = format!(
            r#"{{"protocol_version":{},"result":{{"Ok":{{"Inspect":{legacy_json}}}}}}}"#,
            PROTOCOL_VERSION
        );
        let payload = legacy_resp_json.into_bytes();
        let len = u32::try_from(payload.len()).unwrap();
        let mut wire = Vec::new();
        wire.extend_from_slice(&len.to_be_bytes());
        wire.extend_from_slice(&payload);

        let decoded_resp: IpcResponse = read_frame(&mut Cursor::new(&wire))
            .expect("legacy Inspect response frame without lighting should deserialize");
        assert_eq!(decoded_resp.protocol_version, PROTOCOL_VERSION);
        match decoded_resp.result {
            Ok(ResponsePayload::Inspect(insp)) => {
                assert_eq!(insp.telemetry.lighting, None);
                assert_eq!(insp.telemetry.polling_rate_hz, Some(1000));
            }
            other => panic!("expected Ok(ResponsePayload::Inspect), got {other:?}"),
        }
    }
}
