use hidra_core::model::{DeviceProtocol, HidDevice, ProbeWarning};

const PERMISSION_DENIED_HINT: &str = "Note: Permission denied when querying one or more HID devices. Run `make release` (or grant capabilities via `sudo setcap cap_dac_override+ep <binary>`, or run with elevated privileges) to enable full device queries.";

fn format_protocol(protocol: &DeviceProtocol, verbose: bool) -> String {
    match protocol {
        DeviceProtocol::Vendor { name, version } => {
            if verbose {
                version.clone().unwrap_or_else(|| name.clone())
            } else {
                name.clone()
            }
        }
        DeviceProtocol::UsbHid => "USB/HID".to_string(),
    }
}

fn format_warning(warning: Option<&ProbeWarning>) -> String {
    match warning {
        None => "-".to_string(),
        Some(ProbeWarning::PermissionDenied) => "Permission denied".to_string(),
        Some(ProbeWarning::NoRespondingDevices) => "No responding devices".to_string(),
        Some(ProbeWarning::ProbeTimeout) => "Probe timed out".to_string(),
        Some(ProbeWarning::ProtocolError(msg)) => format!("Protocol error: {msg}"),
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

/// Formats discovered HID devices as a pretty-printed JSON array.
pub fn format_json(devices: &[HidDevice]) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(devices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hidra_core::model::{DeviceProtocol, DeviceType, HidDevice, ProbeWarning};

    fn sample_devices() -> Vec<HidDevice> {
        vec![
            HidDevice {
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
            },
            HidDevice {
                manufacturer: "Blue Microphones".into(),
                model: "Yeti Nano".into(),
                vendor_id: 0x046d,
                product_id: 0x0ab1,
                protocol: DeviceProtocol::UsbHid,
                device_type: None,
                slot: None,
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
    fn appends_english_release_capability_hint_when_permission_denied_present() {
        let devices = vec![HidDevice {
            manufacturer: "Acme".into(),
            model: "USB Receiver".into(),
            vendor_id: 0x046d,
            product_id: 0xc547,
            protocol: DeviceProtocol::UsbHid,
            device_type: None,
            slot: None,
            path: "/dev/hidraw4".into(),
            warning: Some(ProbeWarning::PermissionDenied),
        }];
        let out = format_table(&devices, false);
        assert!(out.contains("make release"));
        assert!(out.contains("setcap cap_dac_override+ep"));
        assert!(out.contains("Permission denied"));
        assert!(!out.contains("70-hidra.rules"));
        assert!(!out.contains("Logitech"));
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
        assert_eq!(parsed[0]["slot"], 1);
        assert_eq!(parsed[0]["protocol"]["Vendor"]["name"], "HID++ 2.0");
        assert_eq!(parsed[1]["protocol"], "UsbHid");
    }

    #[test]
    fn renders_vendor_protocol_without_version_in_verbose_mode() {
        let devices = vec![HidDevice {
            manufacturer: "Acme".into(),
            model: "Custom Pad".into(),
            vendor_id: 0xfeed,
            product_id: 0x0001,
            protocol: DeviceProtocol::Vendor {
                name: "CustomHID".into(),
                version: None,
            },
            device_type: None,
            slot: None,
            path: "/dev/hidraw7".into(),
            warning: None,
        }];

        let normal = format_table(&devices, false);
        assert!(normal.contains("CustomHID"));

        let verbose = format_table(&devices, true);
        assert!(verbose.contains("CustomHID"));
    }
}
