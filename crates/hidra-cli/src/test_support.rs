use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use hidra_core::backend::{
    DiscoveryError, HidBackend, HidTransport, NonHidBackend, TransportError,
};
use hidra_core::capabilities::ProfileMode;
use hidra_core::model::{
    DeviceProtocol, DeviceType, HidDevice, HidInterfaceInfo, NonHidDevice, UsbNonHidInfo,
};

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// Stub [`HidBackend`] returning a fixed enumeration result and denying transport opens.
pub(crate) struct StubHidBackend {
    pub(crate) result: Result<Vec<HidInterfaceInfo>, DiscoveryError>,
}

impl HidBackend for StubHidBackend {
    fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
        self.result.clone()
    }

    fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
        None
    }

    fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
        Err(TransportError::PermissionDenied)
    }
}

/// Stub [`NonHidBackend`] returning a fixed USB non-HID enumeration result.
pub(crate) struct StubNonHidBackend {
    pub(crate) result: Result<Vec<UsbNonHidInfo>, DiscoveryError>,
}

impl NonHidBackend for StubNonHidBackend {
    fn enumerate(&self) -> Result<Vec<UsbNonHidInfo>, DiscoveryError> {
        self.result.clone()
    }
}

/// Returns a [`StubHidBackend`] populated with a single sample USB/HID device.
pub(crate) fn sample_hid_backend() -> StubHidBackend {
    StubHidBackend {
        result: Ok(vec![HidInterfaceInfo {
            path: "/dev/hidraw0".into(),
            vendor_id: 0x9886,
            product_id: 0x004f,
            serial_number: None,
            manufacturer: Some("ASTRO Gaming".into()),
            product: Some("ASTRO A30".into()),
            usage_page: 0xff00,
            usage: 0x0002,
            interface_number: 0,
        }]),
    }
}

/// Returns a [`StubNonHidBackend`] populated with a single sample 8BitDo XInput device.
pub(crate) fn sample_non_hid_backend() -> StubNonHidBackend {
    StubNonHidBackend {
        result: Ok(vec![UsbNonHidInfo {
            physical_key: "/sys/devices/pci0000:00/usb3/3-2.1".into(),
            path: "/sys/bus/usb/devices/3-2.1".into(),
            vendor_id: 0x2dc8,
            product_id: 0x3106,
            bcd_device: Some("0200".into()),
            serial_number: None,
            manufacturer: Some("8BitDo".into()),
            product: Some("8BitDo Ultimate wireless Controller".into()),
            protocol: DeviceProtocol::XInput,
        }]),
    }
}

/// Returns an empty [`StubNonHidBackend`].
pub(crate) fn empty_non_hid_backend() -> StubNonHidBackend {
    StubNonHidBackend { result: Ok(vec![]) }
}

/// RAII temporary directory removed automatically on drop.
pub(crate) struct TempTestDir(PathBuf);

impl TempTestDir {
    pub(crate) fn new(label: &str) -> Self {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hidra-cli-test-{}-{seq}-{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempTestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Simulated button state entry for [`MockMouseState`].
#[derive(Clone)]
pub(crate) struct ButtonRecord {
    pub(crate) cid: u16,
    pub(crate) task_id: u16,
    pub(crate) remappable: bool,
    pub(crate) group: u8,
    pub(crate) group_mask: u8,
    pub(crate) reporting_flags: u8,
    pub(crate) remapped_to: u16,
}

/// Mutable in-memory state of a simulated Logitech HID++ 2.0 mouse.
pub(crate) struct MockMouseState {
    pub(crate) dpi: u16,
    pub(crate) rate_idx: u8,
    pub(crate) profile_slot: u8,
    pub(crate) profile_mode: ProfileMode,
    pub(crate) buttons: Vec<ButtonRecord>,
    pub(crate) permission_denied_on_open: bool,
}

struct StatefulHidppTransport {
    state: Arc<Mutex<MockMouseState>>,
    replies: VecDeque<Vec<u8>>,
}

fn push_reply(
    replies: &mut VecDeque<Vec<u8>>,
    dev_idx: u8,
    feat_idx: u8,
    fn_id: u8,
    payload: &[u8],
) {
    let mut pkt = vec![0u8; 20];
    pkt[0] = 0x11;
    pkt[1] = dev_idx;
    pkt[2] = feat_idx;
    pkt[3] = ((fn_id & 0x0F) << 4) | 0x0A;
    let len = payload.len().min(16);
    pkt[4..4 + len].copy_from_slice(&payload[..len]);
    replies.push_back(pkt);
}

impl HidTransport for StatefulHidppTransport {
    fn write(&mut self, data: &[u8]) -> Result<usize, TransportError> {
        if data.len() < 4 {
            return Ok(data.len());
        }
        let dev_idx = data[1];
        if dev_idx != 0xFF {
            return Ok(data.len());
        }
        let feat_idx = data[2];
        let fn_id = data[3] >> 4;
        let params = &data[4..];

        const FEAT_NAME: u8 = 0x01;
        const FEAT_SET: u8 = 0x02;
        const FEAT_DPI: u8 = 0x03;
        const FEAT_RATE: u8 = 0x04;
        const FEAT_PROFILES: u8 = 0x05;
        const FEAT_BUTTONS: u8 = 0x06;

        let mut state = self.state.lock().unwrap();
        match (feat_idx, fn_id) {
            // IRoot
            (0x00, 0x01) => {
                let ping = params.get(2).copied().unwrap_or(0);
                push_reply(&mut self.replies, dev_idx, 0x00, 0x01, &[4, 5, ping]);
            }
            (0x00, 0x00) => {
                let fid = u16::from_be_bytes([params[0], params[1]]);
                let resolved = match fid {
                    0x0005 => FEAT_NAME,
                    0x0001 => FEAT_SET,
                    0x2201 => FEAT_DPI,
                    0x8061 => FEAT_RATE,
                    0x8100 => FEAT_PROFILES,
                    0x1B04 => FEAT_BUTTONS,
                    _ => 0,
                };
                push_reply(&mut self.replies, dev_idx, 0x00, 0x00, &[resolved]);
            }
            // IDeviceName
            (FEAT_NAME, 0x00) => {
                push_reply(&mut self.replies, dev_idx, FEAT_NAME, 0x00, &[10]);
            }
            (FEAT_NAME, 0x01) => {
                push_reply(&mut self.replies, dev_idx, FEAT_NAME, 0x01, b"Mock Mouse");
            }
            (FEAT_NAME, 0x02) => {
                push_reply(&mut self.replies, dev_idx, FEAT_NAME, 0x02, &[3]);
            }
            // IFeatureSet
            (FEAT_SET, 0x00) => {
                push_reply(&mut self.replies, dev_idx, FEAT_SET, 0x00, &[6]);
            }
            (FEAT_SET, 0x01) => {
                let fid: u16 = match params[0] {
                    1 => 0x0005,
                    2 => 0x0001,
                    3 => 0x2201,
                    4 => 0x8061,
                    5 => 0x8100,
                    6 => 0x1B04,
                    _ => 0,
                };
                push_reply(
                    &mut self.replies,
                    dev_idx,
                    FEAT_SET,
                    0x01,
                    &fid.to_be_bytes(),
                );
            }
            // AdjustableDPI (0x2201)
            (FEAT_DPI, 0x01) => {
                // min=100, max=32000, step=50
                push_reply(
                    &mut self.replies,
                    dev_idx,
                    FEAT_DPI,
                    0x01,
                    &[0x00, 0x00, 0x64, 0xE0, 0x32, 0x7D, 0x00],
                );
            }
            (FEAT_DPI, 0x02) => {
                let [hi, lo] = state.dpi.to_be_bytes();
                push_reply(
                    &mut self.replies,
                    dev_idx,
                    FEAT_DPI,
                    0x02,
                    &[0x00, hi, lo, 0x03, 0x20],
                );
            }
            (FEAT_DPI, 0x03) => {
                state.dpi = u16::from_be_bytes([params[1], params[2]]);
                push_reply(&mut self.replies, dev_idx, FEAT_DPI, 0x03, &[]);
            }
            // ExtendedReportRate (0x8061)
            (FEAT_RATE, 0x00) => {
                // mask 0x001F -> 125, 250, 500, 1000, 2000
                push_reply(&mut self.replies, dev_idx, FEAT_RATE, 0x00, &[0x00, 0x1F]);
            }
            (FEAT_RATE, 0x01) => {
                let idx = state.rate_idx;
                push_reply(&mut self.replies, dev_idx, FEAT_RATE, 0x01, &[idx]);
            }
            (FEAT_RATE, 0x02) => {
                state.rate_idx = params[0];
                push_reply(&mut self.replies, dev_idx, FEAT_RATE, 0x02, &[]);
            }
            // OnboardProfiles (0x8100)
            (FEAT_PROFILES, 0x00) => {
                push_reply(
                    &mut self.replies,
                    dev_idx,
                    FEAT_PROFILES,
                    0x00,
                    &[0x00, 0x00, 0x01, 5],
                );
            }
            (FEAT_PROFILES, 0x01) => {
                state.profile_mode = match params[0] {
                    1 => ProfileMode::Onboard,
                    2 => ProfileMode::Host,
                    other => ProfileMode::Unknown(other),
                };
                push_reply(&mut self.replies, dev_idx, FEAT_PROFILES, 0x01, &[]);
            }
            (FEAT_PROFILES, 0x02) => {
                let mode_byte = match state.profile_mode {
                    ProfileMode::Onboard => 1,
                    ProfileMode::Host => 2,
                    ProfileMode::Unknown(raw) => raw,
                };
                push_reply(
                    &mut self.replies,
                    dev_idx,
                    FEAT_PROFILES,
                    0x02,
                    &[mode_byte],
                );
            }
            (FEAT_PROFILES, 0x03) => {
                state.profile_slot = params[1];
                push_reply(&mut self.replies, dev_idx, FEAT_PROFILES, 0x03, &[]);
            }
            (FEAT_PROFILES, 0x04) => {
                let slot = state.profile_slot;
                push_reply(
                    &mut self.replies,
                    dev_idx,
                    FEAT_PROFILES,
                    0x04,
                    &[0x00, slot],
                );
            }
            // SpecialKeysMseButtons (0x1B04)
            (FEAT_BUTTONS, 0x00) => {
                let count = state.buttons.len() as u8;
                push_reply(&mut self.replies, dev_idx, FEAT_BUTTONS, 0x00, &[count]);
            }
            (FEAT_BUTTONS, 0x01) => {
                let b = &state.buttons[params[0] as usize];
                let [cid_hi, cid_lo] = b.cid.to_be_bytes();
                let [task_hi, task_lo] = b.task_id.to_be_bytes();
                let flags = if b.remappable { 0x10 } else { 0x00 };
                push_reply(
                    &mut self.replies,
                    dev_idx,
                    FEAT_BUTTONS,
                    0x01,
                    &[
                        cid_hi,
                        cid_lo,
                        task_hi,
                        task_lo,
                        flags,
                        0x00,
                        b.group,
                        b.group_mask,
                    ],
                );
            }
            (FEAT_BUTTONS, 0x02) => {
                let cid = u16::from_be_bytes([params[0], params[1]]);
                let b = state.buttons.iter().find(|b| b.cid == cid).unwrap();
                let [cid_hi, cid_lo] = b.cid.to_be_bytes();
                let [map_hi, map_lo] = b.remapped_to.to_be_bytes();
                push_reply(
                    &mut self.replies,
                    dev_idx,
                    FEAT_BUTTONS,
                    0x02,
                    &[cid_hi, cid_lo, b.reporting_flags, map_hi, map_lo],
                );
            }
            (FEAT_BUTTONS, 0x03) => {
                let cid = u16::from_be_bytes([params[0], params[1]]);
                let flags = params[2];
                let remap = u16::from_be_bytes([params[3], params[4]]);
                let b = state.buttons.iter_mut().find(|b| b.cid == cid).unwrap();
                b.reporting_flags = flags & 0x15;
                b.remapped_to = if remap == cid { 0 } else { remap };
                push_reply(&mut self.replies, dev_idx, FEAT_BUTTONS, 0x03, &[]);
            }
            _ => {}
        }
        Ok(data.len())
    }

    fn read_timeout(&mut self, buf: &mut [u8], _timeout_ms: i32) -> Result<usize, TransportError> {
        if let Some(pkt) = self.replies.pop_front() {
            let n = pkt.len().min(buf.len());
            buf[..n].copy_from_slice(&pkt[..n]);
            Ok(n)
        } else {
            Err(TransportError::Timeout)
        }
    }
}

/// Stateful mock [`HidBackend`] exposing a simulated Logitech HID++ 2.0 mouse.
pub(crate) struct MockLogitechBackend {
    pub(crate) state: Arc<Mutex<MockMouseState>>,
}

impl HidBackend for MockLogitechBackend {
    fn enumerate(&self) -> Result<Vec<HidInterfaceInfo>, DiscoveryError> {
        Ok(vec![HidInterfaceInfo {
            path: "/dev/hidraw5".into(),
            vendor_id: 0x046d,
            product_id: 0xc094,
            serial_number: None,
            manufacturer: Some("Logitech".into()),
            product: Some("Mock Mouse".into()),
            usage_page: 0xff00,
            usage: 0x0002,
            interface_number: 2,
        }])
    }

    fn physical_key(&self, _iface: &HidInterfaceInfo) -> Option<String> {
        Some("usb-mouse-1".into())
    }

    fn open(&self, _path: &str) -> Result<Box<dyn HidTransport>, TransportError> {
        if self.state.lock().unwrap().permission_denied_on_open {
            return Err(TransportError::PermissionDenied);
        }
        Ok(Box::new(StatefulHidppTransport {
            state: self.state.clone(),
            replies: VecDeque::new(),
        }))
    }
}

/// Returns a representative pair of [`HidDevice`] fixtures for formatting tests.
pub(crate) fn sample_hid_devices() -> Vec<HidDevice> {
    vec![
        HidDevice {
            id: "046d:c547@3-2.3:1".into(),
            manufacturer: "Logitech".into(),
            model: "PRO X SUPERLIGHT".into(),
            vendor_id: 0x046d,
            product_id: 0xc547,
            protocol: DeviceProtocol::Vendor {
                name: "HID++ 2.0".into(),
                version: Some("HID++ 4.5".into()),
            },
            device_type: Some(DeviceType::Mouse),
            slot: Some(1),
            path: "/dev/hidraw4".into(),
            warning: None,
            configurable: false,
        },
        HidDevice {
            id: "046d:0ab1@3-2.4".into(),
            manufacturer: "Blue Microphones".into(),
            model: "Yeti Nano".into(),
            vendor_id: 0x046d,
            product_id: 0x0ab1,
            protocol: DeviceProtocol::UsbHid,
            device_type: None,
            slot: None,
            path: "/dev/hidraw10".into(),
            warning: None,
            configurable: false,
        },
    ]
}

/// Returns a representative [`NonHidDevice`] fixture for formatting tests.
pub(crate) fn sample_non_hid_device() -> NonHidDevice {
    NonHidDevice {
        id: "2dc8:3106@3-2.1".into(),
        manufacturer: "8BitDo".into(),
        model: "Ultimate 2.4G".into(),
        vendor_id: 0x2dc8,
        product_id: 0x3106,
        bcd_device: Some("0200".into()),
        serial_number: None,
        protocol: DeviceProtocol::XInput,
        device_type: Some(DeviceType::Gamepad),
        path: "/sys/bus/usb/devices/3-2.1".into(),
        status: "Not configurable via HID".into(),
    }
}
