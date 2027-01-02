#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use hidra_core::backend::{
    DiscoveryError, HidBackend, HidTransport, NonHidBackend, TransportError,
};
use hidra_core::backup::{
    BackupEntry, BackupError, BackupKind, BackupStore, ButtonMappingState, DeviceSnapshot,
    SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot,
};
use hidra_core::capabilities::{
    DeviceCapability, DeviceTelemetry, DpiStageConfig, InspectionDetails, ProfileMode,
};
use hidra_core::model::{
    DeviceProtocol, DeviceType, HidDevice, HidInterfaceInfo, PhysicalDeviceGroup, UsbNonHidInfo,
};
use hidra_core::session::{ButtonInfo, ConfigChange, SessionError};
use hidra_core::vendor::{VendorDriver, VendorOnboardSave, VendorSessionSnapshot};

const LONG_REPORT_LEN: usize = 20;

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// Scripted stub implementation of [`HidTransport`] for integration tests.
pub struct StubTransport(pub VecDeque<Result<Vec<u8>, TransportError>>);

impl HidTransport for StubTransport {
    fn write(&mut self, data: &[u8]) -> Result<usize, TransportError> {
        Ok(data.len())
    }

    fn read_timeout(&mut self, buf: &mut [u8], _timeout_ms: i32) -> Result<usize, TransportError> {
        match self.0.pop_front() {
            Some(Ok(pkt)) => {
                let n = pkt.len().min(buf.len());
                buf[..n].copy_from_slice(&pkt[..n]);
                Ok(n)
            }
            Some(Err(err)) => Err(err),
            None => Err(TransportError::Timeout),
        }
    }
}

/// Recording and scripted mock implementation of [`HidTransport`] for integration tests.
pub struct MockTransport {
    pub written: Vec<Vec<u8>>,
    responses: VecDeque<Result<Vec<u8>, TransportError>>,
}

impl MockTransport {
    pub fn new(responses: Vec<Result<Vec<u8>, TransportError>>) -> Self {
        Self {
            written: Vec::new(),
            responses: responses.into(),
        }
    }
}

impl HidTransport for MockTransport {
    fn write(&mut self, data: &[u8]) -> Result<usize, TransportError> {
        self.written.push(data.to_vec());
        Ok(data.len())
    }

    fn read_timeout(&mut self, buf: &mut [u8], _timeout_ms: i32) -> Result<usize, TransportError> {
        match self.responses.pop_front() {
            Some(Ok(pkt)) => {
                let n = pkt.len().min(buf.len());
                buf[..n].copy_from_slice(&pkt[..n]);
                Ok(n)
            }
            Some(Err(err)) => Err(err),
            None => Err(TransportError::Timeout),
        }
    }
}

/// Scripted responses returned when opening a HID device path on [`StubHidBackend`].
pub type OpenResponses = Result<Vec<Result<Vec<u8>, TransportError>>, TransportError>;

/// Stub [`HidBackend`] returning scripted interfaces, grouping keys, and transport packets.
pub struct StubHidBackend {
    pub interfaces: Vec<HidInterfaceInfo>,
    pub keys: HashMap<String, String>,
    pub opens: HashMap<String, OpenResponses>,
}

impl HidBackend for StubHidBackend {
    fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
        Ok(self.interfaces.clone())
    }

    fn physical_key(&self, iface: &HidInterfaceInfo) -> Option<String> {
        self.keys.get(&iface.path).cloned()
    }

    fn open(&self, path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
        match self.opens.get(path) {
            Some(Ok(pkts)) => Ok(Box::new(StubTransport(pkts.clone().into()))),
            Some(Err(TransportError::PermissionDenied)) => Err(TransportError::PermissionDenied),
            Some(Err(TransportError::Timeout)) => Err(TransportError::Timeout),
            Some(Err(TransportError::Io(msg))) => Err(TransportError::Io(msg.clone())),
            None => Err(TransportError::Io("not found".into())),
        }
    }
}

/// Stub [`NonHidBackend`] returning a scripted USB non-HID enumeration result.
pub struct StubNonHidBackend(pub Result<Vec<UsbNonHidInfo>, DiscoveryError>);

impl NonHidBackend for StubNonHidBackend {
    fn enumerate(&self) -> Result<Vec<UsbNonHidInfo>, DiscoveryError> {
        self.0.clone()
    }
}

/// RAII temporary directory removed automatically on drop.
pub struct TempTestDir(PathBuf);

impl TempTestDir {
    pub fn new(label: &str) -> Self {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hidra-int-test-{}-{seq}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempTestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Builds a 20-byte HID++ 2.0 long reply packet.
pub fn hidpp_reply(
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    sw_id: u8,
    params: &[u8],
) -> Vec<u8> {
    let mut pkt = vec![0u8; LONG_REPORT_LEN];
    pkt[0] = 0x11;
    pkt[1] = device_index;
    pkt[2] = feature_index;
    pkt[3] = ((function_id & 0x0F) << 4) | (sw_id & 0x0F);
    let len = params.len().min(LONG_REPORT_LEN - 4);
    pkt[4..4 + len].copy_from_slice(&params[..len]);
    pkt
}

/// Builds a 20-byte HID++ 2.0 error packet (feature `0xFF`).
pub fn hidpp2_error(device_index: u8, feature_index: u8, function_id: u8, code: u8) -> Vec<u8> {
    let mut pkt = vec![0u8; LONG_REPORT_LEN];
    pkt[0] = 0x11;
    pkt[1] = device_index;
    pkt[2] = 0xFF;
    pkt[3] = feature_index;
    pkt[4] = ((function_id & 0x0F) << 4) | 0x0A;
    pkt[5] = code;
    pkt
}

/// Builds the standard HID++ 2.0 probe packet sequence for a device with an explicit device type.
pub fn hidpp_device_packets_with_type(
    device_index: u8,
    protocol_major: u8,
    protocol_minor: u8,
    name: &str,
    device_type: u8,
) -> Vec<Result<Vec<u8>, TransportError>> {
    let ver = hidpp_reply(
        device_index,
        0x00,
        0x01,
        0x0A,
        &[protocol_major, protocol_minor, 0x55],
    );
    let feat = hidpp_reply(device_index, 0x00, 0x00, 0x0A, &[0x03]);
    let len = hidpp_reply(device_index, 0x03, 0x00, 0x0A, &[name.len() as u8]);

    let mut packets = vec![Ok(ver), Ok(feat), Ok(len)];
    for chunk in name.as_bytes().chunks(16) {
        packets.push(Ok(hidpp_reply(device_index, 0x03, 0x01, 0x0A, chunk)));
    }
    packets.push(Ok(hidpp_reply(
        device_index,
        0x03,
        0x02,
        0x0A,
        &[device_type],
    )));
    packets
}

/// Builds the standard HID++ 2.0 probe packet sequence for a mouse (`device_type = 3`).
pub fn hidpp_device_packets(
    device_index: u8,
    protocol_major: u8,
    protocol_minor: u8,
    name: &str,
) -> Vec<Result<Vec<u8>, TransportError>> {
    hidpp_device_packets_with_type(device_index, protocol_major, protocol_minor, name, 3)
}

/// Builds a representative [`DeviceSnapshot`] fixture for session and backup tests.
pub fn sample_snapshot(device_id: &str, captured_at: &str) -> DeviceSnapshot {
    DeviceSnapshot {
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        device_id: device_id.to_string(),
        vendor_id: 0x046d,
        product_id: 0xc547,
        manufacturer: "Logitech".to_string(),
        model: "PRO X SUPERLIGHT 2".to_string(),
        captured_at: captured_at.to_string(),
        structured: StructuredSnapshot {
            dpi: Some(1600),
            polling_rate_hz: Some(1000),
            active_profile_slot: Some(1),
            profile_mode: Some(ProfileMode::Onboard),
            buttons: vec![ButtonMappingState {
                cid: 0x0053,
                reporting_flags: 0x20,
                remapped_to: None,
            }],
            lighting: None,
        },
        vendor_blob: None,
    }
}

/// Shared vendor ID for synthetic session orchestration tests.
pub const SESSION_VENDOR_ID: u16 = 0x1234;
/// Shared product ID for synthetic session orchestration tests.
pub const SESSION_PRODUCT_ID: u16 = 0x5678;
/// Shared canonical device ID for synthetic session orchestration tests.
pub const SESSION_DEVICE_ID: &str = "1234:5678@usb-1";

/// In-memory [`BackupStore`] that records every `backup.save` call into an event log.
#[derive(Clone)]
pub struct RecordingBackupStore {
    pub events: Arc<Mutex<Vec<String>>>,
    pub saved: Arc<Mutex<Vec<(PathBuf, DeviceSnapshot)>>>,
    save_error: Option<BackupError>,
}

impl RecordingBackupStore {
    pub fn new(events: Arc<Mutex<Vec<String>>>) -> Self {
        Self {
            events,
            saved: Arc::new(Mutex::new(Vec::new())),
            save_error: None,
        }
    }

    pub fn with_save_error(events: Arc<Mutex<Vec<String>>>, err: BackupError) -> Self {
        Self {
            events,
            saved: Arc::new(Mutex::new(Vec::new())),
            save_error: Some(err),
        }
    }

    pub fn seed(&self, path: PathBuf, snapshot: DeviceSnapshot) {
        self.saved.lock().unwrap().push((path, snapshot));
    }
}

impl BackupStore for RecordingBackupStore {
    fn save(&self, snapshot: &DeviceSnapshot) -> Result<PathBuf, BackupError> {
        self.events.lock().unwrap().push("backup.save".to_string());
        if let Some(err) = &self.save_error {
            return Err(err.clone());
        }
        let mut saved = self.saved.lock().unwrap();
        let path = PathBuf::from(format!("/backups/snap-{}.json", saved.len() + 1));
        saved.push((path.clone(), snapshot.clone()));
        Ok(path)
    }

    fn load(&self, path: &Path) -> Result<DeviceSnapshot, BackupError> {
        self.saved
            .lock()
            .unwrap()
            .iter()
            .find(|(p, _)| p == path)
            .map(|(_, s)| s.clone())
            .ok_or_else(|| BackupError::Io {
                path: path.to_path_buf(),
                message: "not found".to_string(),
            })
    }

    fn latest(&self, device_id: &str) -> Result<BackupEntry, BackupError> {
        self.list(device_id)?
            .into_iter()
            .next()
            .ok_or_else(|| BackupError::NotFound {
                device_id: device_id.to_string(),
            })
    }

    fn list(&self, device_id: &str) -> Result<Vec<BackupEntry>, BackupError> {
        let saved = self.saved.lock().unwrap();
        let matching: Vec<_> = saved
            .iter()
            .rev()
            .filter(|(_, s)| s.device_id == device_id)
            .collect();
        let count = matching.len();
        Ok(matching
            .into_iter()
            .enumerate()
            .map(|(idx, (p, s))| BackupEntry {
                kind: if idx == 0 {
                    BackupKind::Latest
                } else if idx + 1 == count {
                    BackupKind::Baseline
                } else {
                    BackupKind::Custom
                },
                path: p.clone(),
                device_id: s.device_id.clone(),
                captured_at: s.captured_at.clone(),
                schema_version: s.schema_version,
            })
            .collect())
    }
}

/// Configurable fake [`VendorDriver`] recording lifecycle events for session tests.
pub struct FakeWriteDriver {
    pub events: Arc<Mutex<Vec<String>>>,
    pub capabilities: Vec<DeviceCapability>,
    pub buttons: Vec<ButtonInfo>,
    pub profile_mode: Option<ProfileMode>,
    pub apply_error: Option<SessionError>,
    pub restore_error: Arc<Mutex<Option<SessionError>>>,
    pub restored_snapshots: Arc<Mutex<Vec<DeviceSnapshot>>>,
    pub applied_batches: Arc<Mutex<Vec<Vec<ConfigChange>>>>,
    pub onboard_save_notes: Vec<String>,
    pub onboard_save_error: Option<SessionError>,
    pub supports_onboard_save: bool,
}

impl FakeWriteDriver {
    pub fn new(events: Arc<Mutex<Vec<String>>>) -> Self {
        Self {
            events,
            capabilities: vec![
                DeviceCapability::Dpi {
                    min: Some(100),
                    max: Some(32000),
                    step: Some(50),
                    presets: vec![],
                },
                DeviceCapability::PollingRate {
                    supported_hz: vec![125, 250, 500, 1000],
                },
                DeviceCapability::OnboardProfiles {
                    slot_count: Some(5),
                },
                DeviceCapability::ButtonMapping,
            ],
            buttons: vec![
                ButtonInfo {
                    cid: 0x0050,
                    name: Some("left-click".to_string()),
                    task_id: None,
                    remappable: false,
                    group: 1,
                    group_mask: 0x01,
                    reporting_flags: 0,
                    remapped_to: None,
                },
                ButtonInfo {
                    cid: 0x0053,
                    name: Some("back".to_string()),
                    task_id: None,
                    remappable: true,
                    group: 2,
                    group_mask: 0x03, // groups 1 and 2
                    reporting_flags: 0x10,
                    remapped_to: None,
                },
                ButtonInfo {
                    cid: 0x0056,
                    name: Some("forward".to_string()),
                    task_id: None,
                    remappable: true,
                    group: 2,
                    group_mask: 0x02, // group 2 only
                    reporting_flags: 0x20,
                    remapped_to: None,
                },
                ButtonInfo {
                    cid: 0x0099,
                    name: Some("dpi-switch".to_string()),
                    task_id: None,
                    remappable: true,
                    group: 3,
                    group_mask: 0x04,
                    reporting_flags: 0,
                    remapped_to: None,
                },
                ButtonInfo {
                    cid: 0x00aa,
                    name: Some("ungrouped".to_string()),
                    task_id: None,
                    remappable: true,
                    group: 0,
                    group_mask: 0,
                    reporting_flags: 0,
                    remapped_to: None,
                },
            ],
            profile_mode: Some(ProfileMode::Host),
            apply_error: None,
            restore_error: Arc::new(Mutex::new(None)),
            restored_snapshots: Arc::new(Mutex::new(Vec::new())),
            applied_batches: Arc::new(Mutex::new(Vec::new())),
            onboard_save_notes: vec![],
            onboard_save_error: None,
            supports_onboard_save: true,
        }
    }
}

impl VendorDriver for FakeWriteDriver {
    fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
        group.vendor_id == SESSION_VENDOR_ID && group.product_id == SESSION_PRODUCT_ID
    }

    fn probe(
        &self,
        _group: &PhysicalDeviceGroup,
        _backend: &dyn HidBackend,
    ) -> Option<Vec<HidDevice>> {
        Some(vec![HidDevice {
            id: String::new(),
            manufacturer: "Acme".to_string(),
            model: "Pro Mouse".to_string(),
            vendor_id: SESSION_VENDOR_ID,
            product_id: SESSION_PRODUCT_ID,
            protocol: DeviceProtocol::Vendor {
                name: "FakeProto".to_string(),
                version: Some("1.0".to_string()),
            },
            device_type: Some(DeviceType::Mouse),
            slot: None,
            path: "/dev/hidraw0".to_string(),
            warning: None,
            configurable: false,
        }])
    }

    fn list_buttons(
        &self,
        _device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _backend: &dyn HidBackend,
    ) -> Result<Vec<ButtonInfo>, SessionError> {
        self.events.lock().unwrap().push("list_buttons".to_string());
        Ok(self.buttons.clone())
    }

    fn capture_snapshot(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _backend: &dyn HidBackend,
    ) -> Result<VendorSessionSnapshot, SessionError> {
        self.events.lock().unwrap().push("capture".to_string());
        Ok(VendorSessionSnapshot {
            details: InspectionDetails {
                capabilities: self.capabilities.clone(),
                telemetry: DeviceTelemetry::default(),
                warnings: vec![],
            },
            snapshot: DeviceSnapshot {
                schema_version: SNAPSHOT_SCHEMA_VERSION,
                device_id: device.id.clone(),
                vendor_id: device.vendor_id,
                product_id: device.product_id,
                manufacturer: device.manufacturer.clone(),
                model: device.model.clone(),
                captured_at: "2026-12-19T14:00:00.000Z".to_string(),
                structured: StructuredSnapshot {
                    dpi: Some(800),
                    polling_rate_hz: Some(1000),
                    active_profile_slot: Some(1),
                    profile_mode: self.profile_mode,
                    buttons: vec![ButtonMappingState {
                        cid: 0x0056,
                        reporting_flags: 0x20,
                        remapped_to: None,
                    }],
                    lighting: None,
                },
                vendor_blob: None,
            },
            buttons: self.buttons.clone(),
        })
    }

    fn apply_changes(
        &self,
        _device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        changes: &[ConfigChange],
        _backend: &dyn HidBackend,
    ) -> Result<Vec<String>, SessionError> {
        self.events
            .lock()
            .unwrap()
            .push("apply_changes".to_string());
        self.applied_batches.lock().unwrap().push(changes.to_vec());
        if let Some(err) = &self.apply_error {
            return Err(err.clone());
        }
        Ok(vec![])
    }

    fn restore_snapshot(
        &self,
        _device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        snapshot: &DeviceSnapshot,
        _backend: &dyn HidBackend,
    ) -> Result<Vec<String>, SessionError> {
        self.events
            .lock()
            .unwrap()
            .push("restore_snapshot".to_string());
        self.restored_snapshots
            .lock()
            .unwrap()
            .push(snapshot.clone());
        if let Some(err) = self.restore_error.lock().unwrap().as_ref() {
            return Err(err.clone());
        }
        Ok(vec![])
    }

    fn save_onboard_profile(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        _slot: Option<u8>,
        _dpi_stages: Option<&DpiStageConfig>,
        _backend: &dyn HidBackend,
    ) -> Result<VendorOnboardSave, SessionError> {
        if !self.supports_onboard_save {
            return Err(SessionError::UnsupportedDevice {
                id: device.id.clone(),
            });
        }
        self.events
            .lock()
            .unwrap()
            .push("save_onboard_profile".to_string());
        if let Some(err) = &self.onboard_save_error {
            return Err(err.clone());
        }
        Ok(VendorOnboardSave {
            slot: 1,
            notes: self.onboard_save_notes.clone(),
        })
    }
}

/// Returns a [`StubHidBackend`] exposing a single synthetic vendor HID device.
pub fn single_vendor_hid_backend() -> StubHidBackend {
    StubHidBackend {
        interfaces: vec![HidInterfaceInfo {
            path: "/dev/hidraw0".to_string(),
            vendor_id: SESSION_VENDOR_ID,
            product_id: SESSION_PRODUCT_ID,
            serial_number: None,
            manufacturer: Some("Acme".to_string()),
            product: Some("Pro Mouse".to_string()),
            usage_page: 0xff00,
            usage: 0x0001,
            interface_number: 0,
        }],
        keys: HashMap::from([("/dev/hidraw0".to_string(), "usb-1".to_string())]),
        opens: HashMap::new(),
    }
}

/// Returns an empty [`StubHidBackend`] with no HID interfaces.
pub fn empty_hid_backend() -> StubHidBackend {
    StubHidBackend {
        interfaces: vec![],
        keys: HashMap::new(),
        opens: HashMap::new(),
    }
}
