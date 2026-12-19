#![allow(dead_code)]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::backend::{HidTransport, TransportError};
use crate::vendor::logitech::hidpp::LONG_REPORT_LEN;

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// Recording and scripted mock implementation of [`HidTransport`] for unit tests.
pub(crate) struct MockTransport {
    pub(crate) written: Vec<Vec<u8>>,
    responses: VecDeque<Result<Vec<u8>, TransportError>>,
}

impl MockTransport {
    pub(crate) fn new(responses: Vec<Result<Vec<u8>, TransportError>>) -> Self {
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

/// Builds a 20-byte HID++ 2.0 long reply packet.
pub(crate) fn hidpp_reply(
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
pub(crate) fn hidpp2_error(
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    code: u8,
) -> Vec<u8> {
    let mut pkt = vec![0u8; LONG_REPORT_LEN];
    pkt[0] = 0x11;
    pkt[1] = device_index;
    pkt[2] = 0xFF;
    pkt[3] = feature_index;
    pkt[4] = ((function_id & 0x0F) << 4) | 0x0A;
    pkt[5] = code;
    pkt
}

/// RAII temporary directory removed automatically on drop.
pub(crate) struct TempTestDir(PathBuf);

impl TempTestDir {
    pub(crate) fn new(label: &str) -> Self {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hidra-unit-test-{}-{seq}-{label}",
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
