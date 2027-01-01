#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use hidra_core::DeviceConfigFile;
use hidra_core::backend::{
    DiscoveryError, HidBackend, HidTransport, NonHidBackend, TransportError,
};
use hidra_core::backup::{DeviceSnapshot, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot};
use hidra_core::capabilities::{
    DeviceCapability, DeviceTelemetry, DpiStageConfig, DpiTelemetry, InspectionDetails, ProfileMode,
};
use hidra_core::model::{
    DeviceProtocol, DeviceType, HidDevice, HidInterfaceInfo, PhysicalDeviceGroup, UsbNonHidInfo,
};
use hidra_core::session::{ButtonInfo, ConfigChange, SessionError};
use hidra_core::vendor::{VendorDriver, VendorOnboardSave, VendorRegistry, VendorSessionSnapshot};
use hidra_ipc::{
    HidraService, IpcError, IpcRequest, IpcResponse, MAX_FRAME_BYTES, PROTOCOL_VERSION,
    RequestPayload, UnixSocketClient, read_frame, write_frame,
};
use hidrad::activation::{ListenerSource, resolve_listener};
use hidrad::auth::{AuthError, Authorizer, PeerCredentials, PolkitAction};
use hidrad::handler::DaemonHandler;
use hidrad::server::{ServerConfig, run_server};

const TEST_VID: u16 = 0x046d;
const TEST_PID: u16 = 0xc547;
const TEST_DEVICE_ID: &str = "046d:c547@usb-1";

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

struct TempSocketDir {
    dir: PathBuf,
}

impl TempSocketDir {
    fn new(label: &str) -> Self {
        let id = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hidrad-ipc-test-{}-{}-{}",
            std::process::id(),
            label,
            id
        ));
        std::fs::create_dir_all(&dir).expect("create temp socket dir");
        Self { dir }
    }

    fn socket_path(&self) -> PathBuf {
        self.dir.join("hidrad.sock")
    }
}

impl Drop for TempSocketDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[derive(Clone, Copy)]
enum AuthPolicy {
    AllowAll,
    DenyAll,
    AllowReadDenyConfigure,
}

struct MockAuthorizer {
    policy: AuthPolicy,
    recorded_actions: Arc<Mutex<Vec<PolkitAction>>>,
}

impl MockAuthorizer {
    fn new(policy: AuthPolicy) -> (Self, Arc<Mutex<Vec<PolkitAction>>>) {
        let recorded = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                policy,
                recorded_actions: Arc::clone(&recorded),
            },
            recorded,
        )
    }
}

impl Authorizer for MockAuthorizer {
    fn authorize(&self, _peer: &PeerCredentials, action: PolkitAction) -> Result<(), AuthError> {
        self.recorded_actions.lock().unwrap().push(action);
        match (self.policy, action) {
            (AuthPolicy::AllowAll, _) => Ok(()),
            (AuthPolicy::AllowReadDenyConfigure, PolkitAction::Read) => Ok(()),
            (AuthPolicy::DenyAll, _)
            | (AuthPolicy::AllowReadDenyConfigure, PolkitAction::Configure) => {
                Err(AuthError::Denied {
                    action: action.as_str().to_string(),
                    reason: "denied by mock policy".to_string(),
                })
            }
        }
    }
}

struct MockHidBackend {
    interfaces: Vec<HidInterfaceInfo>,
    physical_keys: HashMap<String, String>,
}

impl MockHidBackend {
    fn single_mouse() -> Self {
        let iface = HidInterfaceInfo {
            path: "/dev/hidraw0".to_string(),
            vendor_id: TEST_VID,
            product_id: TEST_PID,
            serial_number: Some("SN12345".to_string()),
            manufacturer: Some("Logitech".to_string()),
            product: Some("PRO X SUPERLIGHT".to_string()),
            usage_page: 0xff00,
            usage: 0x0001,
            interface_number: 2,
        };
        let mut physical_keys = HashMap::new();
        physical_keys.insert("/dev/hidraw0".to_string(), "usb-1".to_string());
        Self {
            interfaces: vec![iface],
            physical_keys,
        }
    }
}

impl HidBackend for MockHidBackend {
    fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
        Ok(self.interfaces.clone())
    }

    fn physical_key(&self, iface: &HidInterfaceInfo) -> Option<String> {
        self.physical_keys.get(&iface.path).cloned()
    }

    fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
        Err(TransportError::Io("mock transport not used".to_string()))
    }
}

struct MockNonHidBackend;

impl NonHidBackend for MockNonHidBackend {
    fn enumerate(&self) -> Result<Vec<UsbNonHidInfo>, DiscoveryError> {
        Ok(Vec::new())
    }
}

struct MockMouseDriver {
    dpi: Arc<Mutex<u16>>,
}

impl MockMouseDriver {
    fn new(initial_dpi: u16) -> (Self, Arc<Mutex<u16>>) {
        let dpi = Arc::new(Mutex::new(initial_dpi));
        (
            Self {
                dpi: Arc::clone(&dpi),
            },
            dpi,
        )
    }

    fn inspection_details(&self) -> InspectionDetails {
        let current_dpi = *self.dpi.lock().unwrap();
        InspectionDetails {
            capabilities: vec![DeviceCapability::Dpi {
                min: Some(100),
                max: Some(3200),
                step: Some(50),
                presets: vec![],
            }],
            telemetry: DeviceTelemetry {
                dpi: Some(DpiTelemetry {
                    current: current_dpi,
                    default: Some(800),
                    stages: None,
                }),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        }
    }
}

impl VendorDriver for MockMouseDriver {
    fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
        group.vendor_id == TEST_VID && group.product_id == TEST_PID
    }

    fn probe(
        &self,
        _group: &PhysicalDeviceGroup,
        _backend: &dyn HidBackend,
    ) -> Option<Vec<HidDevice>> {
        Some(vec![HidDevice {
            id: String::new(),
            manufacturer: "Logitech".to_string(),
            model: "PRO X SUPERLIGHT".to_string(),
            vendor_id: TEST_VID,
            product_id: TEST_PID,
            protocol: DeviceProtocol::Vendor {
                name: "HID++".to_string(),
                version: Some("4.5".to_string()),
            },
            device_type: Some(DeviceType::Mouse),
            slot: None,
            path: "/dev/hidraw0".to_string(),
            warning: None,
            configurable: false,
        }])
    }

    fn inspect(
        &self,
        _device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _backend: &dyn HidBackend,
    ) -> Option<InspectionDetails> {
        Some(self.inspection_details())
    }

    fn list_buttons(
        &self,
        _device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _backend: &dyn HidBackend,
    ) -> Result<Vec<ButtonInfo>, SessionError> {
        Ok(Vec::new())
    }

    fn capture_snapshot(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _backend: &dyn HidBackend,
    ) -> Result<VendorSessionSnapshot, SessionError> {
        let current_dpi = *self.dpi.lock().unwrap();
        let snapshot = DeviceSnapshot {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            device_id: device.id.clone(),
            vendor_id: device.vendor_id,
            product_id: device.product_id,
            manufacturer: device.manufacturer.clone(),
            model: device.model.clone(),
            captured_at: "2026-12-21T12:00:00.000Z".to_string(),
            structured: StructuredSnapshot {
                dpi: Some(current_dpi),
                polling_rate_hz: Some(1000),
                active_profile_slot: Some(0),
                profile_mode: Some(ProfileMode::Onboard),
                buttons: vec![],
                lighting: None,
            },
            vendor_blob: None,
        };
        Ok(VendorSessionSnapshot {
            details: self.inspection_details(),
            snapshot,
            buttons: vec![],
        })
    }

    fn apply_changes(
        &self,
        _device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        changes: &[ConfigChange],
        _backend: &dyn HidBackend,
    ) -> Result<Vec<String>, SessionError> {
        for change in changes {
            if let ConfigChange::SetDpi { dpi } = change {
                *self.dpi.lock().unwrap() = *dpi;
            }
        }
        Ok(vec!["Applied mock changes".to_string()])
    }

    fn restore_snapshot(
        &self,
        _device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        snapshot: &DeviceSnapshot,
        _backend: &dyn HidBackend,
    ) -> Result<Vec<String>, SessionError> {
        if let Some(dpi) = snapshot.structured.dpi {
            *self.dpi.lock().unwrap() = dpi;
        }
        Ok(vec!["Restored mock snapshot".to_string()])
    }

    fn save_onboard_profile(
        &self,
        _device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _slot: Option<u8>,
        _dpi_stages: Option<&DpiStageConfig>,
        _backend: &dyn HidBackend,
    ) -> Result<VendorOnboardSave, SessionError> {
        Ok(VendorOnboardSave {
            slot: 0,
            notes: vec!["Saved mock profile to onboard memory".to_string()],
        })
    }
}

struct TestDaemon {
    handle: thread::JoinHandle<std::io::Result<()>>,
    recorded_actions: Arc<Mutex<Vec<PolkitAction>>>,
    dpi_state: Arc<Mutex<u16>>,
}

fn spawn_test_daemon(socket_path: &Path, policy: AuthPolicy, config: ServerConfig) -> TestDaemon {
    let listener = match resolve_listener(Some(socket_path)).expect("bind test listener") {
        ListenerSource::BoundPath { listener, .. } => listener,
        ListenerSource::SystemdActivated(_) => {
            panic!("test should not be systemd socket-activated")
        }
    };
    let (authorizer, recorded_actions) = MockAuthorizer::new(policy);
    let (driver, dpi_state) = MockMouseDriver::new(800);
    let registry = VendorRegistry::new(vec![Box::new(driver)]);
    let handler = DaemonHandler::with_backends_and_registry(
        authorizer,
        Box::new(MockHidBackend::single_mouse()),
        Box::new(MockNonHidBackend),
        registry,
    );

    let handle = thread::spawn(move || run_server(listener, &handler, config));
    TestDaemon {
        handle,
        recorded_actions,
        dpi_state,
    }
}

#[test]
fn test_ping_succeeds_even_when_polkit_denies_all() {
    let tmp = TempSocketDir::new("ping");
    let socket_path = tmp.socket_path();
    let daemon = spawn_test_daemon(
        &socket_path,
        AuthPolicy::DenyAll,
        ServerConfig {
            idle_timeout: Some(Duration::from_millis(200)),
            io_timeout: Duration::from_secs(2),
        },
    );

    let client = UnixSocketClient::new(socket_path);
    let pong = client
        .ping()
        .expect("ping should succeed even when Polkit denies all");
    assert_eq!(pong.protocol_version, PROTOCOL_VERSION);
    assert!(!pong.daemon_version.is_empty());
    assert!(
        daemon.recorded_actions.lock().unwrap().is_empty(),
        "Ping must not invoke Polkit"
    );

    daemon
        .handle
        .join()
        .expect("server thread panicked")
        .expect("server exited cleanly");
}

#[test]
fn test_discover_and_inspect_through_unix_socket() {
    let tmp = TempSocketDir::new("discover-inspect");
    let socket_path = tmp.socket_path();
    let daemon = spawn_test_daemon(
        &socket_path,
        AuthPolicy::AllowAll,
        ServerConfig {
            idle_timeout: Some(Duration::from_millis(200)),
            io_timeout: Duration::from_secs(2),
        },
    );

    let client = UnixSocketClient::new(socket_path);
    let discover_outcome = client
        .discover(Some(DeviceConfigFile::default()))
        .expect("discover should succeed");
    assert_eq!(discover_outcome.result.hid.len(), 1);
    assert_eq!(discover_outcome.result.hid[0].id, TEST_DEVICE_ID);
    assert!(
        discover_outcome.updated_config.is_some(),
        "discover with config should return updated DeviceConfigFile"
    );

    let inspection = client
        .inspect(TEST_DEVICE_ID)
        .expect("inspect should succeed");
    assert!(
        matches!(
            inspection.device,
            hidra_core::capabilities::InspectedDevice::Hid(ref dev) if dev.id == TEST_DEVICE_ID
        ),
        "expected InspectedDevice::Hid({TEST_DEVICE_ID}), got: {:?}",
        inspection.device
    );
    assert!(!inspection.capabilities.is_empty());
    assert_eq!(
        inspection.telemetry.dpi.as_ref().map(|d| d.current),
        Some(800)
    );

    assert_eq!(
        *daemon.recorded_actions.lock().unwrap(),
        vec![PolkitAction::Read, PolkitAction::Read]
    );

    daemon
        .handle
        .join()
        .expect("server thread panicked")
        .expect("server exited cleanly");
}

#[test]
fn test_write_flow_capture_apply_and_restore_through_unix_socket() {
    let tmp = TempSocketDir::new("write-flow");
    let socket_path = tmp.socket_path();
    let daemon = spawn_test_daemon(
        &socket_path,
        AuthPolicy::AllowAll,
        ServerConfig {
            idle_timeout: Some(Duration::from_millis(200)),
            io_timeout: Duration::from_secs(2),
        },
    );

    let client = UnixSocketClient::new(socket_path);
    let changes = vec![ConfigChange::SetDpi { dpi: 1600 }];

    let captured = client
        .capture_snapshot(TEST_DEVICE_ID, Some(&changes))
        .expect("capture_snapshot should succeed");
    assert_eq!(captured.device_id, TEST_DEVICE_ID);
    assert_eq!(captured.snapshot.structured.dpi, Some(800));

    let apply_outcome = client
        .apply_changes(TEST_DEVICE_ID, &changes)
        .expect("apply_changes should succeed");
    assert_eq!(apply_outcome.device_id, TEST_DEVICE_ID);
    assert_eq!(apply_outcome.applied_changes, changes);
    assert_eq!(*daemon.dpi_state.lock().unwrap(), 1600);

    let restore_outcome = client
        .restore_snapshot(TEST_DEVICE_ID, &captured.snapshot)
        .expect("restore_snapshot should succeed");
    assert_eq!(restore_outcome.device_id, TEST_DEVICE_ID);
    assert_eq!(*daemon.dpi_state.lock().unwrap(), 800);

    assert_eq!(
        *daemon.recorded_actions.lock().unwrap(),
        vec![
            PolkitAction::Read,
            PolkitAction::Configure,
            PolkitAction::Configure,
        ]
    );

    daemon
        .handle
        .join()
        .expect("server thread panicked")
        .expect("server exited cleanly");
}

#[test]
fn test_polkit_denial_returns_unauthorized() {
    let tmp = TempSocketDir::new("polkit-deny");
    let socket_path = tmp.socket_path();
    let daemon = spawn_test_daemon(
        &socket_path,
        AuthPolicy::AllowReadDenyConfigure,
        ServerConfig {
            idle_timeout: Some(Duration::from_millis(200)),
            io_timeout: Duration::from_secs(2),
        },
    );

    let client = UnixSocketClient::new(socket_path);
    let err = client
        .apply_changes(TEST_DEVICE_ID, &[ConfigChange::SetDpi { dpi: 1600 }])
        .expect_err("ApplyChanges should be denied when Polkit denies Configure");

    assert!(
        matches!(
            err,
            IpcError::Unauthorized { ref action, .. } if action == "io.github.hidra.configure"
        ),
        "expected Unauthorized for io.github.hidra.configure, got: {err:?}"
    );

    let save_err = client
        .save_to_onboard(TEST_DEVICE_ID, None, None)
        .expect_err("SaveToOnboard should be denied when Polkit denies Configure");
    assert!(
        matches!(
            save_err,
            IpcError::Unauthorized { ref action, .. } if action == "io.github.hidra.configure"
        ),
        "expected Unauthorized for io.github.hidra.configure on SaveToOnboard, got: {save_err:?}"
    );

    let stages = DpiStageConfig {
        slots: vec![Some(800), Some(1600), None, None, None],
        default_index: 0,
        switched_index: None,
        has_cycle_control: true,
        has_shift_control: false,
    };
    let save_stages_err = client
        .save_to_onboard(TEST_DEVICE_ID, None, Some(&stages))
        .expect_err("SaveToOnboard with dpi_stages should be denied when Polkit denies Configure");
    assert!(
        matches!(
            save_stages_err,
            IpcError::Unauthorized { ref action, .. } if action == "io.github.hidra.configure"
        ),
        "expected Unauthorized for io.github.hidra.configure on SaveToOnboard with dpi_stages, got: {save_stages_err:?}"
    );

    daemon
        .handle
        .join()
        .expect("server thread panicked")
        .expect("server exited cleanly");
}

#[test]
fn test_save_to_onboard_authorized_through_unix_socket() {
    let tmp = TempSocketDir::new("save-to-onboard");
    let socket_path = tmp.socket_path();
    let daemon = spawn_test_daemon(
        &socket_path,
        AuthPolicy::AllowAll,
        ServerConfig {
            idle_timeout: Some(Duration::from_millis(200)),
            io_timeout: Duration::from_secs(2),
        },
    );

    let client = UnixSocketClient::new(socket_path);
    let outcome = client
        .save_to_onboard(TEST_DEVICE_ID, None, None)
        .expect("authorized SaveToOnboard should succeed");
    assert_eq!(outcome.device_id, TEST_DEVICE_ID);
    assert_eq!(outcome.slot, 0);
    assert_eq!(outcome.notes, vec!["Saved mock profile to onboard memory"]);
    assert_eq!(
        *daemon.recorded_actions.lock().unwrap(),
        vec![PolkitAction::Configure]
    );

    daemon
        .handle
        .join()
        .expect("server thread panicked")
        .expect("server exited cleanly");
}

#[test]
fn test_incompatible_protocol_version_rejected() {
    let tmp = TempSocketDir::new("bad-proto");
    let socket_path = tmp.socket_path();
    let daemon = spawn_test_daemon(
        &socket_path,
        AuthPolicy::AllowAll,
        ServerConfig {
            idle_timeout: Some(Duration::from_millis(200)),
            io_timeout: Duration::from_secs(2),
        },
    );

    let mut stream = UnixStream::connect(&socket_path).expect("connect raw client");
    stream
        .set_read_timeout(Some(Duration::from_secs(2)))
        .expect("set read timeout");
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .expect("set write timeout");

    let req = IpcRequest {
        protocol_version: 99,
        payload: RequestPayload::Ping,
    };
    write_frame(&mut stream, &req).expect("write incompatible request");
    let resp: IpcResponse = read_frame(&mut stream).expect("read error response");
    assert_eq!(resp.protocol_version, PROTOCOL_VERSION);
    assert_eq!(
        resp.result,
        Err(IpcError::IncompatibleProtocol {
            server_version: PROTOCOL_VERSION,
            client_version: 99,
        })
    );

    daemon
        .handle
        .join()
        .expect("server thread panicked")
        .expect("server exited cleanly");
}

#[test]
fn test_stalled_or_oversized_client_does_not_wedge_daemon() {
    let tmp = TempSocketDir::new("malformed-client");
    let socket_path = tmp.socket_path();
    let daemon = spawn_test_daemon(
        &socket_path,
        AuthPolicy::AllowAll,
        ServerConfig {
            idle_timeout: Some(Duration::from_millis(500)),
            io_timeout: Duration::from_millis(100),
        },
    );

    // Client 1: sends an oversized frame header.
    {
        let mut stream = UnixStream::connect(&socket_path).expect("connect oversized client");
        let oversized_len = (MAX_FRAME_BYTES as u32) + 1;
        stream
            .write_all(&oversized_len.to_be_bytes())
            .expect("write oversized header");
        let _ = stream.flush();
    }

    // Client 2: sends partial frame header/payload and disconnects mid-frame.
    {
        let mut stream = UnixStream::connect(&socket_path).expect("connect truncated client");
        stream
            .write_all(&100u32.to_be_bytes())
            .expect("write truncated header");
        stream
            .write_all(b"{\"partial\":")
            .expect("write partial body");
        let _ = stream.flush();
    }

    // Client 3: connects and stalls without writing until the server's io_timeout fires.
    let _stalled_stream = UnixStream::connect(&socket_path).expect("connect stalled client");

    // Client 4: valid Ping must still succeed cleanly once the stalled client times out.
    let client = UnixSocketClient::new(socket_path);
    let pong = client
        .ping()
        .expect("valid Ping should succeed after malformed and stalled clients");
    assert_eq!(pong.protocol_version, PROTOCOL_VERSION);

    daemon
        .handle
        .join()
        .expect("server thread panicked")
        .expect("server exited cleanly");
}

#[test]
fn test_server_exits_cleanly_on_idle_timeout() {
    let tmp = TempSocketDir::new("idle-timeout");
    let socket_path = tmp.socket_path();
    let start = Instant::now();
    let daemon = spawn_test_daemon(
        &socket_path,
        AuthPolicy::AllowAll,
        ServerConfig {
            idle_timeout: Some(Duration::from_millis(150)),
            io_timeout: Duration::from_secs(2),
        },
    );

    daemon
        .handle
        .join()
        .expect("server thread panicked")
        .expect("server should exit cleanly on idle timeout");
    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_millis(120) && elapsed < Duration::from_secs(2),
        "expected server to exit promptly after ~150ms idle timeout, took {elapsed:?}"
    );
}

#[test]
fn test_stalled_client_does_not_block_concurrent_ping() {
    let tmp = TempSocketDir::new("concurrent-ping");
    let socket_path = tmp.socket_path();
    let daemon = spawn_test_daemon(
        &socket_path,
        AuthPolicy::AllowAll,
        ServerConfig {
            idle_timeout: Some(Duration::from_millis(200)),
            io_timeout: Duration::from_secs(5),
        },
    );

    // Connect a stalled client that never sends any bytes.
    let stalled_stream = UnixStream::connect(&socket_path).expect("connect stalled client");
    thread::sleep(Duration::from_millis(25));

    // A concurrent second client must complete Ping immediately without waiting for the
    // 5-second io_timeout on the stalled client.
    let ping_start = Instant::now();
    let client = UnixSocketClient::new(socket_path);
    let pong = client
        .ping()
        .expect("concurrent Ping must succeed while another client is stalled");
    assert_eq!(pong.protocol_version, PROTOCOL_VERSION);
    assert!(
        ping_start.elapsed() < Duration::from_secs(1),
        "Ping was blocked by stalled client (took {:?})",
        ping_start.elapsed()
    );

    // Release the stalled client so the server exits cleanly after its idle timeout.
    drop(stalled_stream);

    daemon
        .handle
        .join()
        .expect("server thread panicked")
        .expect("server should exit cleanly after stalled client disconnects");
}
