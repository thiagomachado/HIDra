#![allow(dead_code)]

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hidra_core::backend::{
    DiscoveryError, HidBackend, HidTransport, NonHidBackend, TransportError,
};
use hidra_core::backup::{
    ButtonMappingState, DeviceSnapshot, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot,
};
use hidra_core::capabilities::ProfileMode;
use hidra_core::model::{HidInterfaceInfo, UsbNonHidInfo};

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
