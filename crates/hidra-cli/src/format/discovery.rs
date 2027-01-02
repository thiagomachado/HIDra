use hidra_core::model::{DiscoveryResult, HidDevice, NonHidDevice, ProbeWarning};

use super::{PERMISSION_DENIED_HINT, format_protocol, format_warning, render_aligned_rows};

pub(super) fn format_bcd_device(bcd: Option<&str>) -> String {
    match bcd {
        Some(s) if s.len() == 4 && s.bytes().all(|b| b.is_ascii_hexdigit()) => {
            format!("{}.{}", &s[..2], &s[2..])
        }
        Some(s) if !s.is_empty() => s.to_string(),
        _ => "-".to_string(),
    }
}

fn format_hid_section(devices: &[HidDevice], verbose: bool) -> String {
    let headers = if verbose {
        vec![
            "ID".to_string(),
            "MANUFACTURER".to_string(),
            "MODEL".to_string(),
            "PROTOCOL".to_string(),
            "VID:PID".to_string(),
            "SLOT".to_string(),
            "PATH".to_string(),
            "NOTE".to_string(),
        ]
    } else {
        vec![
            "ID".to_string(),
            "MANUFACTURER".to_string(),
            "MODEL".to_string(),
            "PROTOCOL".to_string(),
            "VID:PID".to_string(),
        ]
    };

    let mut rows = Vec::with_capacity(devices.len() + 1);
    rows.push(headers);

    for device in devices {
        let mut row = vec![
            device.id.clone(),
            device.manufacturer.clone(),
            device.model.clone(),
            format_protocol(&device.protocol, verbose),
            format!("{:04x}:{:04x}", device.vendor_id, device.product_id),
        ];

        if verbose {
            let slot = device
                .slot
                .map_or_else(|| "-".to_string(), |s| s.to_string());
            row.push(slot);
            row.push(device.path.clone());
            row.push(format_warning(device.warning.as_ref()));
        }

        rows.push(row);
    }

    let mut out = render_aligned_rows(&rows);
    let has_permission_denied = devices
        .iter()
        .any(|d| matches!(d.warning, Some(ProbeWarning::PermissionDenied)));

    if has_permission_denied {
        out.push('\n');
        out.push_str(PERMISSION_DENIED_HINT);
        out.push('\n');
    }

    out
}

fn format_non_hid_section(devices: &[NonHidDevice], verbose: bool) -> String {
    let headers = if verbose {
        vec![
            "ID".to_string(),
            "MANUFACTURER".to_string(),
            "MODEL".to_string(),
            "PROTOCOL".to_string(),
            "VID:PID".to_string(),
            "FIRMWARE".to_string(),
            "PATH".to_string(),
            "STATUS".to_string(),
        ]
    } else {
        vec![
            "ID".to_string(),
            "MANUFACTURER".to_string(),
            "MODEL".to_string(),
            "PROTOCOL".to_string(),
            "VID:PID".to_string(),
            "STATUS".to_string(),
        ]
    };

    let mut rows = Vec::with_capacity(devices.len() + 1);
    rows.push(headers);

    for device in devices {
        let mut row = vec![
            device.id.clone(),
            device.manufacturer.clone(),
            device.model.clone(),
            format_protocol(&device.protocol, verbose),
            format!("{:04x}:{:04x}", device.vendor_id, device.product_id),
        ];

        if verbose {
            row.push(format_bcd_device(device.bcd_device.as_deref()));
            row.push(device.path.clone());
        }

        row.push(device.status.clone());
        rows.push(row);
    }

    render_aligned_rows(&rows)
}

/// Formats discovered HID and read-only non-HID devices as aligned English text tables.
pub fn format_table(result: &DiscoveryResult, verbose: bool) -> String {
    match (result.hid.is_empty(), result.non_hid.is_empty()) {
        (true, true) => "No devices found.\n".to_string(),
        (false, true) => format_hid_section(&result.hid, verbose),
        (true, false) => format!(
            "Non-HID Devices (Read-Only):\n{}",
            format_non_hid_section(&result.non_hid, verbose)
        ),
        (false, false) => format!(
            "HID Devices:\n{}\nNon-HID Devices (Read-Only):\n{}",
            format_hid_section(&result.hid, verbose),
            format_non_hid_section(&result.non_hid, verbose)
        ),
    }
}

/// Formats discovered HID and non-HID devices as a pretty-printed JSON object.
pub fn format_json(result: &DiscoveryResult) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(result)
}
