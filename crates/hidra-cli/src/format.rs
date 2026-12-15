use hidra_core::model::{DeviceProtocol, HidDevice, HidppWarning};

const PERMISSION_DENIED_HINT: &str = "Note: Permission denied when querying HID++ on one or more devices. Install contrib/70-hidra.rules (or run with elevated privileges) to resolve Logitech HID++ model names.";

fn format_protocol(protocol: &DeviceProtocol, verbose: bool) -> String {
    match protocol {
        DeviceProtocol::Hidpp20 { major, minor } => {
            if verbose {
                format!("HID++ {major}.{minor}")
            } else {
                "HID++ 2.0".to_string()
            }
        }
        DeviceProtocol::UsbHid => "USB/HID".to_string(),
    }
}

fn format_warning(warning: Option<&HidppWarning>) -> String {
    match warning {
        None => "-".to_string(),
        Some(HidppWarning::PermissionDenied) => "Permission denied".to_string(),
        Some(HidppWarning::NoRespondingDevices) => "No responding devices".to_string(),
        Some(HidppWarning::ProbeTimeout) => "Probe timed out".to_string(),
        Some(HidppWarning::ProtocolError(msg)) => format!("Protocol error: {msg}"),
    }
}

fn render_aligned_rows(rows: &[Vec<String>]) -> String {
    let col_count = rows.first().map_or(0, Vec::len);
    if col_count == 0 {
        return String::new();
    }

    let mut widths = vec![0usize; col_count];
    for row in rows {
        for (idx, cell) in row.iter().enumerate() {
            widths[idx] = widths[idx].max(cell.chars().count());
        }
    }

    let mut out = String::new();
    for row in rows {
        for (idx, cell) in row.iter().enumerate() {
            if idx + 1 < col_count {
                let pad = widths[idx].saturating_sub(cell.chars().count());
                out.push_str(cell);
                for _ in 0..pad {
                    out.push(' ');
                }
                out.push_str("  ");
            } else {
                out.push_str(cell);
            }
        }
        out.push('\n');
    }
    out
}

/// Formats discovered HID devices as an aligned English text table.
pub fn format_table(devices: &[HidDevice], verbose: bool) -> String {
    if devices.is_empty() {
        return "No HID devices found.\n".to_string();
    }

    let headers = if verbose {
        vec![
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
            device.manufacturer.clone(),
            device.model.clone(),
            format_protocol(&device.protocol, verbose),
            format!("{:04x}:{:04x}", device.vendor_id, device.product_id),
        ];

        if verbose {
            let slot = device
                .hidpp_slot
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
        .any(|d| matches!(d.warning, Some(HidppWarning::PermissionDenied)));

    if has_permission_denied {
        out.push('\n');
        out.push_str(PERMISSION_DENIED_HINT);
        out.push('\n');
    }

    out
}

/// Formats discovered HID devices as a pretty-printed JSON array.
pub fn format_json(devices: &[HidDevice]) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(devices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hidra_core::model::{DeviceProtocol, HidDevice, HidppDeviceType, HidppWarning};

    fn sample_devices() -> Vec<HidDevice> {
        vec![
            HidDevice {
                manufacturer: "Logitech".into(),
                model: "PRO X SUPERLIGHT".into(),
                vendor_id: 0x046d,
                product_id: 0xc547,
                protocol: DeviceProtocol::Hidpp20 { major: 4, minor: 5 },
                device_type: Some(HidppDeviceType::Mouse),
                hidpp_slot: Some(1),
                path: "/dev/hidraw4".into(),
                warning: None,
            },
            HidDevice {
                manufacturer: "Blue Microphones".into(),
                model: "Yeti Nano".into(),
                vendor_id: 0x046d,
                product_id: 0x0ab1,
                protocol: DeviceProtocol::UsbHid,
                device_type: None,
                hidpp_slot: None,
                path: "/dev/hidraw10".into(),
                warning: None,
            },
        ]
    }

    #[test]
    fn renders_english_table_headers_and_rows() {
        let out = format_table(&sample_devices(), false);
        assert!(out.contains("MANUFACTURER"));
        assert!(out.contains("MODEL"));
        assert!(out.contains("PROTOCOL"));
        assert!(out.contains("VID:PID"));
        assert!(out.contains("Logitech"));
        assert!(out.contains("PRO X SUPERLIGHT"));
        assert!(out.contains("HID++ 2.0"));
        assert!(out.contains("046d:c547"));
        assert!(out.contains("Blue Microphones"));
        assert!(out.contains("Yeti Nano"));
        assert!(out.contains("USB/HID"));
        assert!(!out.contains("SLOT"));
        assert!(!out.contains("PATH"));
        assert!(!out.contains("NOTE"));
    }

    #[test]
    fn renders_verbose_columns_and_exact_hidpp_version() {
        let out = format_table(&sample_devices(), true);
        assert!(out.contains("SLOT"));
        assert!(out.contains("PATH"));
        assert!(out.contains("NOTE"));
        assert!(out.contains("HID++ 4.5"));
        assert!(out.contains("/dev/hidraw4"));
        assert!(out.contains("/dev/hidraw10"));
    }

    #[test]
    fn appends_english_udev_hint_when_permission_denied_present() {
        let devices = vec![HidDevice {
            manufacturer: "Logitech".into(),
            model: "USB Receiver".into(),
            vendor_id: 0x046d,
            product_id: 0xc547,
            protocol: DeviceProtocol::UsbHid,
            device_type: None,
            hidpp_slot: None,
            path: "/dev/hidraw4".into(),
            warning: Some(HidppWarning::PermissionDenied),
        }];
        let out = format_table(&devices, false);
        assert!(out.contains("contrib/70-hidra.rules"));
        assert!(out.contains("Permission denied"));
        assert!(out.contains("Logitech HID++ model names"));
        assert_eq!(out.matches("contrib/70-hidra.rules").count(), 1);
    }

    #[test]
    fn renders_empty_state_in_english() {
        assert_eq!(format_table(&[], false), "No HID devices found.\n");
    }

    #[test]
    fn renders_valid_json_array() {
        let json = format_json(&sample_devices()).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.as_array().unwrap().len(), 2);
        assert_eq!(parsed[0]["model"], "PRO X SUPERLIGHT");
    }
}
