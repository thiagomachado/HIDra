use crate::backend::{HidTransport, TransportError};
use crate::model::DeviceType;
use crate::session::SessionError;

const REPORT_SHORT: u8 = 0x10;
pub(crate) const REPORT_LONG: u8 = 0x11;
const SHORT_REPORT_LEN: usize = 7;
pub(crate) const LONG_REPORT_LEN: usize = 20;
const SW_ID: u8 = 0x0A;
pub(crate) const FEATURE_IROOT: u8 = 0x00;
const FEATURE_ID_DEVICE_NAME: u16 = 0x0005;
const PING_DATA: u8 = 0x55;
const READ_TIMEOUT_MS: i32 = 200;
const MAX_SKIPPED_PACKETS: usize = 32;
pub(crate) const DIRECT_DEVICE_INDEX: u8 = 0xFF;

/// Metadata extracted from a single responding HID++ 2.0 device or receiver slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidppDeviceInfo {
    pub slot: u8,
    pub protocol_major: u8,
    pub protocol_minor: u8,
    pub name: String,
    pub device_type: Option<DeviceType>,
}

/// Returns `true` if `pid` is a known Logitech wireless receiver USB Product ID
/// (Unifying, LIGHTSPEED, or Bolt).
pub fn is_known_receiver_pid(pid: u16) -> bool {
    matches!(
        pid,
        0xc52b
            | 0xc52e
            | 0xc52f
            | 0xc531
            | 0xc532
            | 0xc534
            | 0xc537
            | 0xc539
            | 0xc53a
            | 0xc53d
            | 0xc53f
            | 0xc541
            | 0xc545
            | 0xc547
            | 0xc548
    )
}

/// Error returned by checked HID++ 2.0 request/reply exchanges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum HidppCallError {
    Transport(TransportError),
    Hidpp2 { code: u8 },
    Hidpp1 { code: u8 },
}

/// Formats a HID++ 2.0 error code (`0xFF` error frame) into a human-readable English message.
pub(crate) fn format_hidpp2_error(code: u8) -> &'static str {
    match code {
        0x01 => "unknown error",
        0x02 => "invalid argument",
        0x03 => "out of range",
        0x04 => "hardware error",
        0x05 => "Logitech internal error",
        0x06 => "invalid feature index",
        0x07 => "invalid function ID",
        0x08 => "device busy",
        0x09 => "unsupported",
        _ => "protocol error",
    }
}

/// Maps a typed HID++ call error into a `SessionError` with a contextual action phrase.
pub(crate) fn map_call_error(err: HidppCallError, action: &str) -> SessionError {
    match err {
        HidppCallError::Transport(transport_err) => SessionError::Transport(transport_err),
        HidppCallError::Hidpp2 { code } => SessionError::Protocol(format!(
            "HID++ 2.0 error 0x{code:02X} ({}) while {action}",
            format_hidpp2_error(code)
        )),
        HidppCallError::Hidpp1 { code } => {
            SessionError::Protocol(format!("HID++ 1.0 error 0x{code:02X} while {action}"))
        }
    }
}

/// Queries `IRoot` (`0x0000`) to resolve the runtime feature table index for `feature_id`.
///
/// Returns `Ok(None)` when the device reports index `0` (feature not supported).
pub(crate) fn resolve_feature_index(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feature_id: u16,
) -> Result<Option<u8>, SessionError> {
    let reply = send_and_receive_checked(
        transport,
        device_index,
        FEATURE_IROOT,
        0x00,
        &feature_id.to_be_bytes(),
    )
    .map_err(|err| map_call_error(err, &format!("resolving feature 0x{feature_id:04X}")))?;
    let idx = reply[4];
    Ok((idx != 0).then_some(idx))
}

fn build_long_frame(
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    params: &[u8],
) -> [u8; LONG_REPORT_LEN] {
    let mut frame = [0u8; LONG_REPORT_LEN];
    frame[0] = REPORT_LONG;
    frame[1] = device_index;
    frame[2] = feature_index;
    frame[3] = ((function_id & 0x0F) << 4) | (SW_ID & 0x0F);
    let param_len = params.len().min(LONG_REPORT_LEN - 4);
    frame[4..4 + param_len].copy_from_slice(&params[..param_len]);
    frame
}

fn send_and_receive_core(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    params: &[u8],
) -> Result<Option<[u8; LONG_REPORT_LEN]>, HidppCallError> {
    let frame = build_long_frame(device_index, feature_index, function_id, params);
    transport.write(&frame).map_err(HidppCallError::Transport)?;

    for _ in 0..MAX_SKIPPED_PACKETS {
        let mut buf = [0u8; LONG_REPORT_LEN];
        let n = transport
            .read_timeout(&mut buf, READ_TIMEOUT_MS)
            .map_err(HidppCallError::Transport)?;

        let valid_report = (buf[0] == REPORT_SHORT && n >= SHORT_REPORT_LEN)
            || (buf[0] == REPORT_LONG && n >= LONG_REPORT_LEN);
        if !valid_report || buf[1] != device_index {
            continue;
        }

        if buf[2] == 0xFF {
            if buf[3] == feature_index
                && (buf[4] >> 4) == (function_id & 0x0F)
                && (buf[4] & 0x0F) == SW_ID
            {
                return Err(HidppCallError::Hidpp2 { code: buf[5] });
            }
            continue;
        }

        if buf[2] == 0x8F {
            if buf[3] == feature_index {
                return Err(HidppCallError::Hidpp1 { code: buf[5] });
            }
            continue;
        }

        if buf[2] == feature_index
            && (buf[3] >> 4) == (function_id & 0x0F)
            && (buf[3] & 0x0F) == SW_ID
        {
            return Ok(Some(buf));
        }
    }

    Ok(None)
}

fn send_and_receive_inner(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    params: &[u8],
    timeout_as_err: bool,
) -> Result<Option<[u8; LONG_REPORT_LEN]>, TransportError> {
    match send_and_receive_core(transport, device_index, feature_index, function_id, params) {
        Ok(reply) => Ok(reply),
        Err(HidppCallError::Hidpp2 { .. } | HidppCallError::Hidpp1 { .. }) => Ok(None),
        Err(HidppCallError::Transport(TransportError::Timeout)) => {
            if timeout_as_err {
                Err(TransportError::Timeout)
            } else {
                Ok(None)
            }
        }
        Err(HidppCallError::Transport(err)) => Err(err),
    }
}

/// Sends a single HID++ 2.0 long request and returns the matching reply or a typed protocol/transport error.
pub(crate) fn send_and_receive_checked(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    params: &[u8],
) -> Result<[u8; LONG_REPORT_LEN], HidppCallError> {
    send_and_receive_core(transport, device_index, feature_index, function_id, params)?
        .ok_or(HidppCallError::Transport(TransportError::Timeout))
}

/// Sends a single HID++ 2.0 long request and waits for the matching reply, returning `Ok(None)` on timeout.
pub(crate) fn send_and_receive(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    params: &[u8],
) -> Result<Option<[u8; LONG_REPORT_LEN]>, TransportError> {
    send_and_receive_inner(
        transport,
        device_index,
        feature_index,
        function_id,
        params,
        false,
    )
}

/// Sends a single HID++ 2.0 long request and waits for the matching reply, propagating timeouts as `Err`.
pub(crate) fn send_and_receive_strict(
    transport: &mut dyn HidTransport,
    device_index: u8,
    feature_index: u8,
    function_id: u8,
    params: &[u8],
) -> Result<Option<[u8; LONG_REPORT_LEN]>, TransportError> {
    send_and_receive_inner(
        transport,
        device_index,
        feature_index,
        function_id,
        params,
        true,
    )
}

fn map_device_type(code: u8) -> DeviceType {
    match code {
        0 => DeviceType::Keyboard,
        1 => DeviceType::RemoteControl,
        2 => DeviceType::Numpad,
        3 => DeviceType::Mouse,
        4 => DeviceType::Touchpad,
        5 => DeviceType::Trackball,
        6 => DeviceType::Presenter,
        7 => DeviceType::Receiver,
        8 => DeviceType::Headset,
        9 => DeviceType::Webcam,
        10 => DeviceType::SteeringWheel,
        11 => DeviceType::Joystick,
        12 => DeviceType::Gamepad,
        13 => DeviceType::Dock,
        14 => DeviceType::Speaker,
        15 => DeviceType::Microphone,
        16 => DeviceType::IlluminationLight,
        17 => DeviceType::ProgrammableController,
        18 => DeviceType::CarSimPedals,
        19 => DeviceType::Adapter,
        other => DeviceType::Unknown(other),
    }
}

fn probe_slot(
    transport: &mut dyn HidTransport,
    slot: u8,
) -> Result<Option<HidppDeviceInfo>, TransportError> {
    let Some(ver_reply) = send_and_receive(
        transport,
        slot,
        FEATURE_IROOT,
        0x01,
        &[0x00, 0x00, PING_DATA],
    )?
    else {
        return Ok(None);
    };

    let protocol_major = ver_reply[4];
    let protocol_minor = ver_reply[5];
    if protocol_major < 2 {
        return Ok(None);
    }

    let feat_bytes = FEATURE_ID_DEVICE_NAME.to_be_bytes();
    let Some(feat_reply) = send_and_receive(transport, slot, FEATURE_IROOT, 0x00, &feat_bytes)?
    else {
        return Ok(None);
    };
    let name_feat_idx = feat_reply[4];
    if name_feat_idx == 0 {
        return Ok(None);
    }

    let Some(len_reply) = send_and_receive(transport, slot, name_feat_idx, 0x00, &[])? else {
        return Ok(None);
    };
    let name_len = len_reply[4] as usize;

    let mut raw_name = Vec::with_capacity(name_len);
    let mut offset = 0usize;
    while offset < name_len {
        let Some(chunk_reply) =
            send_and_receive(transport, slot, name_feat_idx, 0x01, &[offset as u8])?
        else {
            return Ok(None);
        };
        let chunk_len = 16usize.min(name_len - offset);
        if chunk_len == 0 {
            break;
        }
        raw_name.extend_from_slice(&chunk_reply[4..4 + chunk_len]);
        offset += chunk_len;
    }

    while raw_name.last() == Some(&0) {
        raw_name.pop();
    }
    let name = String::from_utf8_lossy(&raw_name).into_owned();

    let device_type = send_and_receive(transport, slot, name_feat_idx, 0x02, &[])?
        .map(|type_reply| map_device_type(type_reply[4]));

    Ok(Some(HidppDeviceInfo {
        slot,
        protocol_major,
        protocol_minor,
        name,
        device_type,
    }))
}

/// Probes a Logitech HID++ endpoint for connected HID++ 2.0 devices.
///
/// When `is_receiver` is `true`, probes paired wireless receiver slots `1..=6`;
/// otherwise probes direct device index `0xFF`.
pub fn probe_hidpp_devices(
    transport: &mut dyn HidTransport,
    is_receiver: bool,
) -> Result<Vec<HidppDeviceInfo>, TransportError> {
    let mut devices = Vec::new();
    if is_receiver {
        for slot in 1..=6 {
            if let Some(info) = probe_slot(transport, slot)? {
                devices.push(info);
            }
        }
    } else if let Some(info) = probe_slot(transport, DIRECT_DEVICE_INDEX)? {
        devices.push(info);
    }
    Ok(devices)
}

#[cfg(test)]
mod tests;
