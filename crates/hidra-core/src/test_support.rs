use std::collections::VecDeque;

use crate::backend::{HidTransport, TransportError};
use crate::vendor::logitech::hidpp::LONG_REPORT_LEN;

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
