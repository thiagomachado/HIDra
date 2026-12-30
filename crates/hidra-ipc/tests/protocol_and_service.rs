use std::io::Cursor;
use std::path::PathBuf;

use hidra_core::backend::{
    DiscoveryError, HidBackend, HidTransport, NonHidBackend, TransportError,
};
use hidra_core::model::{HidInterfaceInfo, UsbNonHidInfo};
use hidra_core::{
    ConfigChange, DeviceConfigFile, DeviceSnapshot, DiscoveryResult, DpiStageConfig, InspectError,
    SessionError, StructuredSnapshot,
};
use hidra_ipc::{
    ApplyChangesOutcome, FrameError, HidraService, IpcError, IpcRequest, IpcResponse,
    LocalHidraService, LocalHidraServiceRef, MAX_FRAME_BYTES, OnboardSavedOutcome,
    PROTOCOL_VERSION, RequestPayload, ResponsePayload, RestoreSnapshotOutcome, read_frame,
    resolve_service, resolve_service_with_env, write_frame,
};

#[cfg(unix)]
use hidra_ipc::UnixSocketClient;

struct EmptyHidBackend;

impl HidBackend for EmptyHidBackend {
    fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
        Ok(Vec::new())
    }

    fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
        None
    }

    fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
        Err(TransportError::Io("no device".to_string()))
    }
}

struct EmptyNonHidBackend;

impl NonHidBackend for EmptyNonHidBackend {
    fn enumerate(&self) -> Result<Vec<UsbNonHidInfo>, DiscoveryError> {
        Ok(Vec::new())
    }
}

#[test]
fn test_frame_round_trip() {
    let request = IpcRequest {
        protocol_version: PROTOCOL_VERSION,
        payload: RequestPayload::CaptureSnapshot {
            target: "046d:c547@1-2:1".to_string(),
            validate_changes: Some(vec![ConfigChange::SetDpi { dpi: 1600 }]),
        },
    };

    let mut wire = Vec::new();
    write_frame(&mut wire, &request).expect("write_frame should succeed");

    let mut cursor = Cursor::new(&wire);
    let decoded_req: IpcRequest = read_frame(&mut cursor).expect("read_frame should succeed");
    assert_eq!(decoded_req, request);

    let response = IpcResponse {
        protocol_version: PROTOCOL_VERSION,
        result: Ok(ResponsePayload::Discover {
            result: DiscoveryResult {
                hid: Vec::new(),
                non_hid: Vec::new(),
            },
            updated_config: Some(DeviceConfigFile::default()),
        }),
    };

    let mut resp_wire = Vec::new();
    write_frame(&mut resp_wire, &response).expect("write_frame response should succeed");
    let mut resp_cursor = Cursor::new(&resp_wire);
    let decoded_resp: IpcResponse =
        read_frame(&mut resp_cursor).expect("read_frame response should succeed");
    assert_eq!(decoded_resp, response);

    let apply_resp = IpcResponse {
        protocol_version: PROTOCOL_VERSION,
        result: Ok(ResponsePayload::ApplyChanges(ApplyChangesOutcome {
            device_id: "046d:c547@1-2:1".to_string(),
            applied_changes: vec![ConfigChange::SetPollingRate { hz: 1000 }],
            notes: vec!["applied".to_string()],
        })),
    };
    let mut apply_wire = Vec::new();
    write_frame(&mut apply_wire, &apply_resp).expect("write_frame apply should succeed");
    let decoded_apply: IpcResponse =
        read_frame(&mut Cursor::new(&apply_wire)).expect("read_frame apply should succeed");
    assert_eq!(decoded_apply, apply_resp);

    let restore_req = IpcRequest {
        protocol_version: PROTOCOL_VERSION,
        payload: RequestPayload::RestoreSnapshot {
            target: "046d:c547@1-2:1".to_string(),
            snapshot: DeviceSnapshot {
                schema_version: 1,
                device_id: "046d:c547@1-2:1".to_string(),
                vendor_id: 0x046d,
                product_id: 0xc547,
                manufacturer: "Logitech".to_string(),
                model: "G Pro".to_string(),
                captured_at: "2026-01-01T00:00:00.000Z".to_string(),
                structured: StructuredSnapshot::default(),
                vendor_blob: None,
            },
        },
    };
    let mut restore_wire = Vec::new();
    write_frame(&mut restore_wire, &restore_req).expect("write_frame restore should succeed");
    let decoded_restore: IpcRequest =
        read_frame(&mut Cursor::new(&restore_wire)).expect("read_frame restore should succeed");
    assert_eq!(decoded_restore, restore_req);

    let restore_resp = IpcResponse {
        protocol_version: PROTOCOL_VERSION,
        result: Ok(ResponsePayload::RestoreSnapshot(RestoreSnapshotOutcome {
            device_id: "046d:c547@1-2:1".to_string(),
            notes: vec!["restored".to_string()],
        })),
    };
    let mut restore_resp_wire = Vec::new();
    write_frame(&mut restore_resp_wire, &restore_resp).expect("write_frame restore resp");
    let decoded_restore_resp: IpcResponse =
        read_frame(&mut Cursor::new(&restore_resp_wire)).expect("read_frame restore resp");
    assert_eq!(decoded_restore_resp, restore_resp);

    let save_onboard_req = IpcRequest {
        protocol_version: PROTOCOL_VERSION,
        payload: RequestPayload::SaveToOnboard {
            target: "046d:c547@1-2:1".to_string(),
            slot: Some(1),
            dpi_stages: None,
        },
    };
    let mut save_onboard_wire = Vec::new();
    write_frame(&mut save_onboard_wire, &save_onboard_req).expect("write_frame save_onboard req");
    let decoded_save_onboard: IpcRequest =
        read_frame(&mut Cursor::new(&save_onboard_wire)).expect("read_frame save_onboard req");
    assert_eq!(decoded_save_onboard, save_onboard_req);

    let save_onboard_resp = IpcResponse {
        protocol_version: PROTOCOL_VERSION,
        result: Ok(ResponsePayload::OnboardSaved(OnboardSavedOutcome {
            device_id: "046d:c547@1-2:1".to_string(),
            slot: 0,
            notes: vec!["saved to onboard memory".to_string()],
        })),
    };
    let mut save_onboard_resp_wire = Vec::new();
    write_frame(&mut save_onboard_resp_wire, &save_onboard_resp)
        .expect("write_frame save_onboard resp");
    let decoded_save_onboard_resp: IpcResponse =
        read_frame(&mut Cursor::new(&save_onboard_resp_wire))
            .expect("read_frame save_onboard resp");
    assert_eq!(decoded_save_onboard_resp, save_onboard_resp);
}

#[test]
fn test_frame_rejects_oversized_length_prefix() {
    let oversized_len = (MAX_FRAME_BYTES as u32) + 1;
    let header = oversized_len.to_be_bytes();
    let mut cursor = Cursor::new(&header[..]);

    let err = read_frame::<_, IpcRequest>(&mut cursor).expect_err("oversized frame must fail");
    assert!(
        matches!(
            err,
            FrameError::TooLarge { size, max }
                if size == MAX_FRAME_BYTES + 1 && max == MAX_FRAME_BYTES
        ),
        "expected FrameError::TooLarge, got: {err:?}"
    );
}

#[test]
fn test_frame_rejects_zero_length_prefix() {
    let header = 0u32.to_be_bytes();
    let mut cursor = Cursor::new(&header[..]);

    let err = read_frame::<_, IpcRequest>(&mut cursor).expect_err("empty frame must fail");
    assert!(
        matches!(err, FrameError::EmptyFrame),
        "expected FrameError::EmptyFrame, got: {err:?}"
    );
}

#[test]
fn test_frame_rejects_truncated_payload() {
    let mut wire = Vec::new();
    wire.extend_from_slice(&100u32.to_be_bytes());
    wire.extend_from_slice(&[b'{'; 10]);

    let mut cursor = Cursor::new(&wire);
    let err = read_frame::<_, IpcRequest>(&mut cursor).expect_err("truncated payload must fail");
    assert!(
        matches!(err, FrameError::Io(_)),
        "expected FrameError::Io, got: {err:?}"
    );
}

#[cfg(unix)]
#[test]
fn test_unix_socket_client_missing_socket_returns_actionable_error() {
    let missing_path = PathBuf::from("/tmp/hidra-nonexistent-test-socket-does-not-exist.sock");
    let client = UnixSocketClient::new(missing_path.clone());

    let err = client
        .ping()
        .expect_err("connecting to missing socket must fail");
    assert!(
        matches!(err, IpcError::ConnectionFailed { ref socket_path, .. } if socket_path == missing_path.to_str().unwrap()),
        "expected IpcError::ConnectionFailed, got: {err:?}"
    );

    let msg = err.to_string();
    assert!(
        msg.contains("hidrad.socket"),
        "error message should mention hidrad.socket, got: {msg}"
    );
    assert!(
        msg.contains("--direct") && msg.contains("HIDRA_DIRECT=1"),
        "error message should mention --direct and HIDRA_DIRECT=1, got: {msg}"
    );
}

#[cfg(unix)]
#[test]
fn test_unix_socket_client_round_trip_and_protocol_errors() {
    use std::os::unix::net::UnixListener;
    use std::thread;

    let socket_path = std::env::temp_dir().join(format!(
        "hidra-ipc-test-{}-{}.sock",
        std::process::id(),
        "roundtrip"
    ));
    let _ = std::fs::remove_file(&socket_path);

    let listener = UnixListener::bind(&socket_path).expect("bind test unix socket");
    let server = thread::spawn(move || {
        // Request 1: Ping -> Pong
        let (mut stream, _) = listener.accept().expect("accept 1");
        let req: IpcRequest = read_frame(&mut stream).expect("read req 1");
        assert_eq!(req.protocol_version, PROTOCOL_VERSION);
        assert_eq!(req.payload, RequestPayload::Ping);
        let resp = IpcResponse {
            protocol_version: PROTOCOL_VERSION,
            result: Ok(ResponsePayload::Pong {
                daemon_version: "0.9.0-test".to_string(),
                protocol_version: PROTOCOL_VERSION,
            }),
        };
        write_frame(&mut stream, &resp).expect("write resp 1");

        // Request 2: Server replies with Unauthorized
        let (mut stream, _) = listener.accept().expect("accept 2");
        let _req: IpcRequest = read_frame(&mut stream).expect("read req 2");
        let resp = IpcResponse {
            protocol_version: PROTOCOL_VERSION,
            result: Err(IpcError::Unauthorized {
                action: "dev.hidra.daemon.write".to_string(),
                reason: "not active session".to_string(),
            }),
        };
        write_frame(&mut stream, &resp).expect("write resp 2");

        // Request 3: Server replies with mismatched protocol version
        let (mut stream, _) = listener.accept().expect("accept 3");
        let _req: IpcRequest = read_frame(&mut stream).expect("read req 3");
        let resp = IpcResponse {
            protocol_version: PROTOCOL_VERSION + 1,
            result: Ok(ResponsePayload::Pong {
                daemon_version: "2.0.0".to_string(),
                protocol_version: PROTOCOL_VERSION + 1,
            }),
        };
        write_frame(&mut stream, &resp).expect("write resp 3");
    });

    let client = UnixSocketClient::new(socket_path.clone());
    let pong = client.ping().expect("ping over unix socket should succeed");
    assert_eq!(pong.daemon_version, "0.9.0-test");
    assert_eq!(pong.protocol_version, PROTOCOL_VERSION);

    let auth_err = client
        .inspect("any")
        .expect_err("unauthorized response must error");
    assert_eq!(
        auth_err,
        IpcError::Unauthorized {
            action: "dev.hidra.daemon.write".to_string(),
            reason: "not active session".to_string(),
        }
    );

    let version_err = client
        .ping()
        .expect_err("mismatched protocol version must error");
    assert_eq!(
        version_err,
        IpcError::IncompatibleProtocol {
            server_version: PROTOCOL_VERSION + 1,
            client_version: PROTOCOL_VERSION,
        }
    );

    server.join().expect("server thread should finish cleanly");
    let _ = std::fs::remove_file(&socket_path);
}

#[test]
fn test_resolve_service_direct_flag_selects_local() {
    let service = resolve_service(true).expect("resolve_service(true) should succeed");
    let pong = service.ping().expect("local service ping should succeed");
    assert_eq!(pong.protocol_version, PROTOCOL_VERSION);
    assert!(!pong.daemon_version.is_empty());
}

#[test]
fn test_resolve_service_with_env_honors_direct_and_socket_override() {
    let direct_service =
        resolve_service_with_env(false, Some("1"), None).expect("HIDRA_DIRECT=1 selects local");
    let pong = direct_service
        .ping()
        .expect("local service from HIDRA_DIRECT=1 should ping");
    assert_eq!(pong.protocol_version, PROTOCOL_VERSION);

    #[cfg(target_os = "linux")]
    {
        let custom_path = "/tmp/hidra-custom-env-override-nonexistent.sock";
        let socket_service = resolve_service_with_env(false, None, Some(custom_path))
            .expect("HIDRA_SOCKET selects UnixSocketClient");
        let err = socket_service
            .ping()
            .expect_err("connecting to custom nonexistent socket must fail");
        assert!(
            matches!(err, IpcError::ConnectionFailed { ref socket_path, .. } if socket_path == custom_path),
            "expected ConnectionFailed for {custom_path}, got: {err:?}"
        );
    }
}

#[test]
fn test_local_hidra_service_with_backends_and_ref() {
    let owned =
        LocalHidraService::with_backends(Box::new(EmptyHidBackend), Box::new(EmptyNonHidBackend));
    let outcome = owned
        .discover(None)
        .expect("discover on empty backends succeeds");
    assert!(outcome.result.hid.is_empty());
    assert!(outcome.result.non_hid.is_empty());
    assert!(outcome.updated_config.is_none());

    let err = owned
        .inspect("missing-id")
        .expect_err("inspect missing device returns NotFound");
    assert_eq!(
        err,
        IpcError::NotFound {
            target: "missing-id".to_string()
        }
    );

    let hid = EmptyHidBackend;
    let non_hid = EmptyNonHidBackend;
    let borrowed = LocalHidraServiceRef::new(&hid, &non_hid);
    let borrowed_outcome = borrowed
        .discover(None)
        .expect("borrowed discover on empty backends succeeds");
    assert!(borrowed_outcome.result.hid.is_empty());
    assert_eq!(
        borrowed.list_buttons("missing-id").unwrap_err(),
        IpcError::NotFound {
            target: "missing-id".to_string()
        }
    );
}

#[test]
fn test_ipc_error_conversions_from_core_errors() {
    let disc: IpcError = DiscoveryError::EnumerationFailed("boom".to_string()).into();
    assert_eq!(disc, IpcError::Discovery("boom".to_string()));

    let ambig: IpcError = InspectError::AmbiguousTarget {
        target: "/dev/hidraw0".to_string(),
        candidates: vec!["a".to_string(), "b".to_string()],
    }
    .into();
    assert_eq!(
        ambig,
        IpcError::AmbiguousTarget {
            target: "/dev/hidraw0".to_string(),
            candidates: vec!["a".to_string(), "b".to_string()],
        }
    );

    let ro: IpcError = SessionError::ReadOnlyDevice {
        id: "dev1".to_string(),
    }
    .into();
    assert_eq!(
        ro,
        IpcError::ReadOnlyDevice {
            id: "dev1".to_string()
        }
    );

    let rolled_back: IpcError = SessionError::CommitRolledBack {
        cause: "timeout".to_string(),
        backup_path: PathBuf::from("/tmp/backup.json"),
    }
    .into();
    assert_eq!(
        rolled_back,
        IpcError::CommitRolledBack {
            cause: "timeout".to_string()
        }
    );
}

struct GenericMouseHidBackend;

impl HidBackend for GenericMouseHidBackend {
    fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
        Ok(vec![HidInterfaceInfo {
            path: "/dev/hidraw9".to_string(),
            vendor_id: 0x1234,
            product_id: 0x5678,
            serial_number: None,
            manufacturer: Some("Generic".to_string()),
            product: Some("Mouse".to_string()),
            usage_page: 0x0001,
            usage: 0x0002,
            interface_number: 0,
        }])
    }

    fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
        Some("usb-9".to_string())
    }

    fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
        Err(TransportError::Io("mock transport not used".to_string()))
    }
}

#[test]
fn test_local_hidra_service_ref_save_to_onboard_unsupported_and_missing() {
    let hid = GenericMouseHidBackend;
    let non_hid = EmptyNonHidBackend;
    let borrowed = LocalHidraServiceRef::new(&hid, &non_hid);

    let err = borrowed
        .save_to_onboard("1234:5678@usb-9", None, None)
        .expect_err("generic mouse should not support onboard save");
    assert_eq!(
        err,
        IpcError::UnsupportedDevice {
            id: "1234:5678@usb-9".to_string(),
        }
    );

    let missing_err = borrowed
        .save_to_onboard("missing-id", None, None)
        .expect_err("missing device should return NotFound");
    assert_eq!(
        missing_err,
        IpcError::NotFound {
            target: "missing-id".to_string(),
        }
    );
}

#[test]
fn test_save_to_onboard_deserializes_legacy_payload_without_dpi_stages() {
    let json = r#"{
        "protocol_version": 1,
        "payload": {
            "SaveToOnboard": {
                "target": "046d:c547@1-2:1",
                "slot": 1
            }
        }
    }"#;
    let req: IpcRequest = serde_json::from_str(json).expect("legacy SaveToOnboard should parse");
    assert_eq!(
        req.payload,
        RequestPayload::SaveToOnboard {
            target: "046d:c547@1-2:1".to_string(),
            slot: Some(1),
            dpi_stages: None,
        }
    );
}

#[test]
fn test_save_to_onboard_round_trips_dpi_stages() {
    let stages = DpiStageConfig {
        slots: vec![Some(800), Some(1600), None, Some(3200), None],
        default_index: 1,
        switched_index: Some(0),
        has_cycle_control: true,
        has_shift_control: true,
    };
    let req = IpcRequest {
        protocol_version: PROTOCOL_VERSION,
        payload: RequestPayload::SaveToOnboard {
            target: "046d:c547@1-2:1".to_string(),
            slot: Some(2),
            dpi_stages: Some(stages),
        },
    };
    let mut wire = Vec::new();
    write_frame(&mut wire, &req).expect("write_frame save_onboard with dpi_stages");
    let decoded: IpcRequest =
        read_frame(&mut Cursor::new(&wire)).expect("read_frame save_onboard with dpi_stages");
    assert_eq!(decoded, req);
}
