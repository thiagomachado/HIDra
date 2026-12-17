use hidra_core::model::{DeviceProtocol, DiscoveryResult, HidDevice, NonHidDevice, ProbeWarning};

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
        DeviceProtocol::XInput => "XInput".to_string(),
        DeviceProtocol::UsbVideo => "USB/Video".to_string(),
    }
}

fn format_bcd_device(bcd: Option<&str>) -> String {
    match bcd {
        Some(s) if s.len() == 4 && s.bytes().all(|b| b.is_ascii_hexdigit()) => {
            format!("{}.{}", &s[..2], &s[2..])
        }
        Some(s) if !s.is_empty() => s.to_string(),
        _ => "-".to_string(),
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

fn format_hid_section(devices: &[HidDevice], verbose: bool) -> String {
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

fn format_non_hid_section(devices: &[NonHidDevice], verbose: bool) -> String {
    let headers = if verbose {
        vec![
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

#[cfg(test)]
mod tests {
    use super::*;
    use hidra_core::model::{
        DeviceProtocol, DeviceType, DiscoveryResult, HidDevice, NonHidDevice, ProbeWarning,
    };

    fn sample_hid_devices() -> Vec<HidDevice> {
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
            },
        ]
    }

    fn sample_non_hid_device() -> NonHidDevice {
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

    #[test]
    fn renders_english_table_headers_and_rows() {
        let result = DiscoveryResult {
            hid: sample_hid_devices(),
            non_hid: vec![],
        };
        let out = format_table(&result, false);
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
    fn hid_only_output_omits_section_headers() {
        let result = DiscoveryResult {
            hid: sample_hid_devices(),
            non_hid: vec![],
        };
        let out = format_table(&result, false);
        assert!(out.contains("MANUFACTURER"));
        assert!(!out.contains("HID Devices:"));
        assert!(!out.contains("Non-HID Devices (Read-Only):"));
    }

    #[test]
    fn renders_verbose_columns_and_exact_hidpp_version() {
        let result = DiscoveryResult {
            hid: sample_hid_devices(),
            non_hid: vec![],
        };
        let out = format_table(&result, true);
        assert!(out.contains("SLOT"));
        assert!(out.contains("PATH"));
        assert!(out.contains("NOTE"));
        assert!(out.contains("HID++ 4.5"));
        assert!(out.contains("/dev/hidraw4"));
        assert!(out.contains("/dev/hidraw10"));
    }

    #[test]
    fn appends_english_release_capability_hint_when_permission_denied_present() {
        let result = DiscoveryResult {
            hid: vec![HidDevice {
                id: "046d:c547@hidraw4".into(),
                manufacturer: "Acme".into(),
                model: "USB Receiver".into(),
                vendor_id: 0x046d,
                product_id: 0xc547,
                protocol: DeviceProtocol::UsbHid,
                device_type: None,
                slot: None,
                path: "/dev/hidraw4".into(),
                warning: Some(ProbeWarning::PermissionDenied),
            }],
            non_hid: vec![],
        };
        let out = format_table(&result, false);
        assert!(out.contains("make release"));
        assert!(out.contains("setcap cap_dac_override+ep"));
        assert!(out.contains("Permission denied"));
        assert!(!out.contains("70-hidra.rules"));
        assert!(!out.contains("Logitech"));
    }

    #[test]
    fn renders_empty_state_in_english() {
        let result = DiscoveryResult {
            hid: vec![],
            non_hid: vec![],
        };
        assert_eq!(format_table(&result, false), "No devices found.\n");
    }

    #[test]
    fn renders_valid_json_object() {
        let result = DiscoveryResult {
            hid: sample_hid_devices(),
            non_hid: vec![sample_non_hid_device()],
        };
        let json = format_json(&result).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["hid"].as_array().unwrap().len(), 2);
        assert_eq!(parsed["hid"][0]["model"], "PRO X SUPERLIGHT");
        assert_eq!(parsed["hid"][0]["slot"], 1);
        assert_eq!(parsed["hid"][0]["protocol"]["Vendor"]["name"], "HID++ 2.0");
        assert_eq!(parsed["hid"][1]["protocol"], "UsbHid");
        assert_eq!(parsed["non_hid"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["non_hid"][0]["manufacturer"], "8BitDo");
        assert_eq!(parsed["non_hid"][0]["model"], "Ultimate 2.4G");
        assert_eq!(parsed["non_hid"][0]["protocol"], "XInput");
        assert_eq!(parsed["non_hid"][0]["status"], "Not configurable via HID");
    }

    #[test]
    fn renders_vendor_protocol_without_version_in_verbose_mode() {
        let result = DiscoveryResult {
            hid: vec![HidDevice {
                id: "feed:0001@hidraw7".into(),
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
            }],
            non_hid: vec![],
        };

        let normal = format_table(&result, false);
        assert!(normal.contains("CustomHID"));

        let verbose = format_table(&result, true);
        assert!(verbose.contains("CustomHID"));
    }

    #[test]
    fn mixed_hid_and_non_hid_renders_separate_sections_and_verbose_columns() {
        let result = DiscoveryResult {
            hid: sample_hid_devices(),
            non_hid: vec![sample_non_hid_device()],
        };

        let default_out = format_table(&result, false);
        assert!(default_out.contains("HID Devices:"));
        assert!(default_out.contains("Non-HID Devices (Read-Only):"));
        assert!(default_out.contains("STATUS"));
        assert!(default_out.contains("8BitDo"));
        assert!(default_out.contains("Ultimate 2.4G"));
        assert!(default_out.contains("XInput"));
        assert!(default_out.contains("2dc8:3106"));
        assert!(default_out.contains("Not configurable via HID"));
        assert!(!default_out.contains("FIRMWARE"));
        assert!(!default_out.contains("/sys/bus/usb/devices"));

        let verbose_out = format_table(&result, true);
        assert!(verbose_out.contains("FIRMWARE"));
        assert!(verbose_out.contains("02.00"));
        assert!(verbose_out.contains("/sys/bus/usb/devices/3-2.1"));
        let (_, non_hid_section) = verbose_out
            .split_once("Non-HID Devices (Read-Only):")
            .expect("missing non-HID section");
        assert!(!non_hid_section.contains("SLOT"));

        let mixed_with_warning = DiscoveryResult {
            hid: vec![HidDevice {
                id: "046d:c547@hidraw4".into(),
                manufacturer: "Acme".into(),
                model: "USB Receiver".into(),
                vendor_id: 0x046d,
                product_id: 0xc547,
                protocol: DeviceProtocol::UsbHid,
                device_type: None,
                slot: None,
                path: "/dev/hidraw4".into(),
                warning: Some(ProbeWarning::PermissionDenied),
            }],
            non_hid: vec![sample_non_hid_device()],
        };
        let warning_out = format_table(&mixed_with_warning, false);
        let hint_idx = warning_out
            .find(PERMISSION_DENIED_HINT)
            .expect("missing permission denied hint");
        let non_hid_idx = warning_out
            .find("Non-HID Devices (Read-Only):")
            .expect("missing non-HID section");
        assert!(hint_idx < non_hid_idx);
    }

    #[test]
    fn non_hid_only_renders_only_non_hid_section() {
        let result = DiscoveryResult {
            hid: vec![],
            non_hid: vec![sample_non_hid_device()],
        };
        let out = format_table(&result, false);
        assert!(out.contains("Non-HID Devices (Read-Only):"));
        assert!(!out.contains("HID Devices:"));
        assert!(out.contains("8BitDo"));
        assert!(out.contains("Not configurable via HID"));
    }

    #[test]
    fn renders_usb_video_protocol_in_table_and_json() {
        let result = DiscoveryResult {
            hid: vec![],
            non_hid: vec![NonHidDevice {
                id: "1bcf:28c4@1-2".into(),
                manufacturer: "HX  210107".into(),
                model: "FHD Camera Microphone".into(),
                vendor_id: 0x1bcf,
                product_id: 0x28c4,
                bcd_device: Some("0111".into()),
                serial_number: None,
                protocol: DeviceProtocol::UsbVideo,
                device_type: Some(DeviceType::Webcam),
                path: "/sys/bus/usb/devices/1-2".into(),
                status: "Not configurable via HID".into(),
            }],
        };

        let table = format_table(&result, false);
        assert!(table.contains("Non-HID Devices (Read-Only):"));
        assert!(table.contains("FHD Camera Microphone"));
        assert!(table.contains("USB/Video"));
        assert!(table.contains("1bcf:28c4"));

        let json = format_json(&result).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["non_hid"][0]["protocol"], "UsbVideo");
        assert_eq!(parsed["non_hid"][0]["device_type"], "Webcam");
    }

    #[test]
    fn formats_bcd_device_variants_safely() {
        assert_eq!(format_bcd_device(Some("0200")), "02.00");
        assert_eq!(format_bcd_device(Some("1.2")), "1.2");
        assert_eq!(format_bcd_device(None), "-");
    }
}
