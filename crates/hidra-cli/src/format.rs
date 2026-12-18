use hidra_core::capabilities::{
    BatteryChargeState, BatteryLevel, BatteryStatus, DeviceCapability, DeviceInspection,
    FirmwareComponent, FirmwareEntityType, InspectedDevice, ProfileMode, ProfileSummary,
};
use hidra_core::model::{
    DeviceProtocol, DeviceType, DiscoveryResult, HidDevice, NonHidDevice, ProbeWarning,
};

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

fn push_kv(out: &mut String, indent: &str, label: &str, value: &str) {
    out.push_str(&format!("{indent}{label:<14}{value}\n"));
}

fn format_device_type(device_type: DeviceType) -> String {
    match device_type {
        DeviceType::Keyboard => "Keyboard".to_string(),
        DeviceType::RemoteControl => "Remote Control".to_string(),
        DeviceType::Numpad => "Numpad".to_string(),
        DeviceType::Mouse => "Mouse".to_string(),
        DeviceType::Touchpad => "Touchpad".to_string(),
        DeviceType::Trackball => "Trackball".to_string(),
        DeviceType::Presenter => "Presenter".to_string(),
        DeviceType::Receiver => "Receiver".to_string(),
        DeviceType::Headset => "Headset".to_string(),
        DeviceType::Webcam => "Webcam".to_string(),
        DeviceType::SteeringWheel => "Steering Wheel".to_string(),
        DeviceType::Joystick => "Joystick".to_string(),
        DeviceType::Gamepad => "Gamepad".to_string(),
        DeviceType::Dock => "Dock".to_string(),
        DeviceType::Speaker => "Speaker".to_string(),
        DeviceType::Microphone => "Microphone".to_string(),
        DeviceType::IlluminationLight => "Illumination Light".to_string(),
        DeviceType::ProgrammableController => "Programmable Controller".to_string(),
        DeviceType::CarSimPedals => "Car Sim Pedals".to_string(),
        DeviceType::Adapter => "Adapter".to_string(),
        DeviceType::Unknown(code) => format!("Unknown ({code})"),
    }
}

fn format_u16_list(values: &[u16]) -> String {
    values
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_capability(cap: &DeviceCapability) -> String {
    match cap {
        DeviceCapability::Battery => "Battery".to_string(),
        DeviceCapability::Firmware => "Firmware".to_string(),
        DeviceCapability::Dpi {
            min,
            max,
            step,
            presets,
        } => {
            if !presets.is_empty() {
                format!("DPI (presets: {})", format_u16_list(presets))
            } else if let (Some(lo), Some(hi)) = (min, max) {
                if let Some(step) = step {
                    format!("DPI ({lo}-{hi}, step {step})")
                } else {
                    format!("DPI ({lo}-{hi})")
                }
            } else if let Some(lo) = min {
                format!("DPI (min {lo})")
            } else if let Some(hi) = max {
                format!("DPI (max {hi})")
            } else {
                "DPI".to_string()
            }
        }
        DeviceCapability::PollingRate { supported_hz } => {
            if supported_hz.is_empty() {
                "Polling Rate".to_string()
            } else {
                format!("Polling Rate ({} Hz)", format_u16_list(supported_hz))
            }
        }
        DeviceCapability::OnboardProfiles { slot_count } => match slot_count {
            Some(1) => "Onboard Profiles (1 slot)".to_string(),
            Some(count) => format!("Onboard Profiles ({count} slots)"),
            None => "Onboard Profiles".to_string(),
        },
        DeviceCapability::ButtonMapping => "Button Mapping".to_string(),
        DeviceCapability::Lighting => "Lighting".to_string(),
        DeviceCapability::StickConfig => "Stick Configuration".to_string(),
        DeviceCapability::TriggerConfig => "Trigger Configuration".to_string(),
        DeviceCapability::RumbleConfig => "Rumble Configuration".to_string(),
        DeviceCapability::GyroConfig => "Gyro Configuration".to_string(),
        DeviceCapability::Macros => "Macros".to_string(),
    }
}

fn format_battery_level(level: BatteryLevel) -> &'static str {
    match level {
        BatteryLevel::Critical => "Critical",
        BatteryLevel::Low => "Low",
        BatteryLevel::Good => "Good",
        BatteryLevel::Full => "Full",
    }
}

fn format_charging_state(state: BatteryChargeState) -> String {
    match state {
        BatteryChargeState::Discharging => "Discharging".to_string(),
        BatteryChargeState::Charging => "Charging".to_string(),
        BatteryChargeState::SlowCharging => "Slow charging".to_string(),
        BatteryChargeState::Full => "Full".to_string(),
        BatteryChargeState::AlmostFull => "Almost full".to_string(),
        BatteryChargeState::Error => "Error".to_string(),
        BatteryChargeState::Unknown(code) => format!("Unknown ({code})"),
    }
}

fn format_battery_status(battery: &BatteryStatus) -> String {
    let charge = format_charging_state(battery.charging_state);
    match (battery.percentage, battery.level) {
        (Some(pct), Some(level)) => format!("{pct}% ({}, {charge})", format_battery_level(level)),
        (Some(pct), None) => format!("{pct}% ({charge})"),
        (None, Some(level)) => format!("{} ({charge})", format_battery_level(level)),
        (None, None) => charge,
    }
}

fn format_firmware_entity_type(entity_type: FirmwareEntityType) -> String {
    match entity_type {
        FirmwareEntityType::Main => "Main".to_string(),
        FirmwareEntityType::Bootloader => "Bootloader".to_string(),
        FirmwareEntityType::Hardware => "Hardware".to_string(),
        FirmwareEntityType::Touchpad => "Touchpad".to_string(),
        FirmwareEntityType::OpticalSensor => "Optical Sensor".to_string(),
        FirmwareEntityType::SoftDevice => "SoftDevice".to_string(),
        FirmwareEntityType::RfCompanion => "RF Companion".to_string(),
        FirmwareEntityType::Other(code) => format!("Other ({code})"),
    }
}

fn format_firmware_component(component: &FirmwareComponent) -> String {
    let entity = format_firmware_entity_type(component.entity_type);
    match &component.prefix {
        Some(prefix) if !prefix.is_empty() => format!("{entity}: {prefix} {}", component.version),
        _ => format!("{entity}: {}", component.version),
    }
}

fn format_profile_mode(mode: ProfileMode) -> String {
    match mode {
        ProfileMode::Onboard => "Onboard".to_string(),
        ProfileMode::Host => "Host".to_string(),
        ProfileMode::Unknown(code) => format!("Unknown ({code})"),
    }
}

fn format_profile_summary(profile: &ProfileSummary) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(slot) = profile.active_slot {
        parts.push(format!("Slot {slot}"));
    }
    if let Some(name) = profile.name.as_deref().filter(|s| !s.is_empty()) {
        parts.push(format!("\"{name}\""));
    }
    if let Some(mode) = profile.mode {
        let mode_str = format_profile_mode(mode);
        if parts.is_empty() {
            parts.push(mode_str);
        } else {
            parts.push(format!("({mode_str})"));
        }
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

fn format_inspection_header(out: &mut String, device: &InspectedDevice) {
    let (id, manufacturer, model, vid, pid, device_type, protocol, path, slot, status) =
        match device {
            InspectedDevice::Hid(dev) => (
                &dev.id,
                &dev.manufacturer,
                &dev.model,
                dev.vendor_id,
                dev.product_id,
                dev.device_type,
                &dev.protocol,
                &dev.path,
                dev.slot,
                None,
            ),
            InspectedDevice::NonHid(dev) => (
                &dev.id,
                &dev.manufacturer,
                &dev.model,
                dev.vendor_id,
                dev.product_id,
                dev.device_type,
                &dev.protocol,
                &dev.path,
                None,
                Some(dev.status.as_str()),
            ),
        };

    let display_name = if manufacturer.is_empty() {
        model.clone()
    } else {
        format!("{model} ({manufacturer})")
    };
    push_kv(out, "", "Device:", &display_name);
    push_kv(out, "", "ID:", id);
    push_kv(out, "", "VID:PID:", &format!("{vid:04x}:{pid:04x}"));
    if let Some(dt) = device_type {
        push_kv(out, "", "Type:", &format_device_type(dt));
    }
    push_kv(out, "", "Protocol:", &format_protocol(protocol, true));

    let path_display = match slot {
        Some(s) if s != 0xFF => format!("{path} (slot {s})"),
        _ => path.clone(),
    };
    push_kv(out, "", "Path:", &path_display);

    if let Some(status) = status {
        push_kv(out, "", "Status:", status);
    }
}

/// Formats a single device inspection report as aligned English text.
pub fn format_inspection(inspection: &DeviceInspection) -> String {
    let mut out = String::new();
    format_inspection_header(&mut out, &inspection.device);

    out.push_str("\nCapabilities:\n");
    if inspection.capabilities.is_empty() {
        out.push_str("  None reported\n");
    } else {
        for cap in &inspection.capabilities {
            out.push_str(&format!("  - {}\n", format_capability(cap)));
        }
    }

    out.push_str("\nTelemetry:\n");
    let mut telemetry_lines = Vec::new();
    if let Some(battery) = &inspection.telemetry.battery {
        telemetry_lines.push(("Battery:", format_battery_status(battery)));
    }
    if let Some(firmware) = &inspection.telemetry.firmware
        && !firmware.components.is_empty()
    {
        let formatted = firmware
            .components
            .iter()
            .map(format_firmware_component)
            .collect::<Vec<_>>()
            .join(", ");
        telemetry_lines.push(("Firmware:", formatted));
    }
    if let Some(dpi) = &inspection.telemetry.dpi {
        let formatted = match dpi.default {
            Some(default) => format!("{} (default {default})", dpi.current),
            None => dpi.current.to_string(),
        };
        telemetry_lines.push(("DPI:", formatted));
    }
    if let Some(hz) = inspection.telemetry.polling_rate_hz {
        telemetry_lines.push(("Polling Rate:", format!("{hz} Hz")));
    }
    if let Some(profile) = &inspection.telemetry.profile
        && let Some(formatted) = format_profile_summary(profile)
    {
        telemetry_lines.push(("Profile:", formatted));
    }

    if telemetry_lines.is_empty() {
        out.push_str("  No telemetry available\n");
    } else {
        for (label, value) in telemetry_lines {
            push_kv(&mut out, "  ", label, &value);
        }
    }

    if !inspection.warnings.is_empty() {
        out.push_str("\nWarnings:\n");
        for warning in &inspection.warnings {
            out.push_str(&format!("  - {}\n", format_warning(Some(warning))));
        }
        if inspection
            .warnings
            .iter()
            .any(|w| matches!(w, ProbeWarning::PermissionDenied))
        {
            out.push('\n');
            out.push_str(PERMISSION_DENIED_HINT);
            out.push('\n');
        }
    }

    out
}

/// Formats a device inspection report as a pretty-printed JSON object.
pub fn format_inspection_json(inspection: &DeviceInspection) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(inspection)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hidra_core::capabilities::{
        BatteryChargeState, BatteryLevel, BatteryStatus, DeviceCapability, DeviceInspection,
        DeviceTelemetry, DpiTelemetry, FirmwareComponent, FirmwareEntityType, FirmwareInfo,
        InspectedDevice, ProfileMode, ProfileSummary,
    };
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
        assert!(out.contains("ID"));
        assert!(out.contains("MANUFACTURER"));
        assert!(out.contains("MODEL"));
        assert!(out.contains("PROTOCOL"));
        assert!(out.contains("VID:PID"));
        assert!(out.contains("046d:c547@3-2.3:1"));
        assert!(out.contains("046d:0ab1@3-2.4"));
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
        assert!(out.contains("ID"));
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
        assert_eq!(parsed["hid"][0]["id"], "046d:c547@3-2.3:1");
        assert_eq!(parsed["hid"][0]["model"], "PRO X SUPERLIGHT");
        assert_eq!(parsed["hid"][0]["slot"], 1);
        assert_eq!(parsed["hid"][0]["protocol"]["Vendor"]["name"], "HID++ 2.0");
        assert_eq!(parsed["hid"][1]["id"], "046d:0ab1@3-2.4");
        assert_eq!(parsed["hid"][1]["protocol"], "UsbHid");
        assert_eq!(parsed["non_hid"].as_array().unwrap().len(), 1);
        assert_eq!(parsed["non_hid"][0]["id"], "2dc8:3106@3-2.1");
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
        assert!(default_out.contains("ID"));
        assert!(default_out.contains("2dc8:3106@3-2.1"));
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

    #[test]
    fn formats_full_hid_inspection_text_and_json() {
        let inspection = DeviceInspection {
            device: InspectedDevice::Hid(HidDevice {
                id: "046d:c547@3-2.3:1".into(),
                manufacturer: "Logitech".into(),
                model: "PRO X SUPERLIGHT 2".into(),
                vendor_id: 0x046d,
                product_id: 0xc547,
                protocol: DeviceProtocol::Vendor {
                    name: "HID++ 2.0".into(),
                    version: Some("HID++ 4.5".into()),
                },
                device_type: Some(DeviceType::Mouse),
                slot: Some(1),
                path: "/dev/hidraw2".into(),
                warning: None,
            }),
            capabilities: vec![
                DeviceCapability::Battery,
                DeviceCapability::Firmware,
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
            telemetry: DeviceTelemetry {
                battery: Some(BatteryStatus {
                    percentage: Some(84),
                    level: Some(BatteryLevel::Good),
                    charging_state: BatteryChargeState::Discharging,
                }),
                firmware: Some(FirmwareInfo {
                    components: vec![FirmwareComponent {
                        entity_type: FirmwareEntityType::Main,
                        prefix: Some("MPM".into()),
                        version: "32.01.B0015".into(),
                    }],
                }),
                dpi: Some(DpiTelemetry {
                    current: 1600,
                    default: Some(800),
                }),
                polling_rate_hz: Some(1000),
                profile: Some(ProfileSummary {
                    active_slot: Some(1),
                    name: None,
                    mode: Some(ProfileMode::Onboard),
                }),
            },
            warnings: vec![],
        };

        let out = format_inspection(&inspection);
        assert!(out.contains("Device:       PRO X SUPERLIGHT 2 (Logitech)"));
        assert!(out.contains("ID:           046d:c547@3-2.3:1"));
        assert!(out.contains("VID:PID:      046d:c547"));
        assert!(out.contains("Type:         Mouse"));
        assert!(out.contains("Protocol:     HID++ 4.5"));
        assert!(out.contains("Path:         /dev/hidraw2 (slot 1)"));
        assert!(out.contains("Capabilities:"));
        assert!(out.contains("  - Battery"));
        assert!(out.contains("  - Firmware"));
        assert!(out.contains("  - DPI (100-32000, step 50)"));
        assert!(out.contains("  - Polling Rate (125, 250, 500, 1000 Hz)"));
        assert!(out.contains("  - Onboard Profiles (5 slots)"));
        assert!(out.contains("  - Button Mapping"));
        assert!(out.contains("Telemetry:"));
        assert!(out.contains("Battery:"));
        assert!(out.contains("84%"));
        assert!(out.contains("Firmware:"));
        assert!(out.contains("MPM 32.01.B0015"));
        assert!(out.contains("DPI:"));
        assert!(out.contains("1600"));
        assert!(out.contains("Polling Rate:"));
        assert!(out.contains("1000 Hz"));
        assert!(out.contains("Profile:"));
        assert!(!out.contains("Warnings:"));

        let json = format_inspection_json(&inspection).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["device"]["Hid"]["id"], "046d:c547@3-2.3:1");
        assert_eq!(parsed["capabilities"][2]["Dpi"]["max"], 32000);
        assert_eq!(parsed["telemetry"]["battery"]["percentage"], 84);
        assert_eq!(parsed["telemetry"]["polling_rate_hz"], 1000);
        assert_eq!(parsed["warnings"], serde_json::json!([]));
    }

    #[test]
    fn formats_empty_capabilities_preset_dpi_non_hid_and_permission_denied_warning() {
        let empty_hid = DeviceInspection {
            device: InspectedDevice::Hid(HidDevice {
                id: "046d:0ab1@3-2.4".into(),
                manufacturer: "Blue Microphones".into(),
                model: "Yeti Nano".into(),
                vendor_id: 0x046d,
                product_id: 0x0ab1,
                protocol: DeviceProtocol::UsbHid,
                device_type: None,
                slot: Some(0xFF),
                path: "/dev/hidraw10".into(),
                warning: Some(ProbeWarning::PermissionDenied),
            }),
            capabilities: vec![],
            telemetry: DeviceTelemetry::default(),
            warnings: vec![ProbeWarning::PermissionDenied],
        };

        let empty_out = format_inspection(&empty_hid);
        assert!(empty_out.contains("Path:         /dev/hidraw10\n"));
        assert!(!empty_out.contains("(slot 255)"));
        assert!(empty_out.contains("  None reported"));
        assert!(empty_out.contains("  No telemetry available"));
        assert!(empty_out.contains("Warnings:"));
        assert!(empty_out.contains("Permission denied"));
        assert!(empty_out.contains(PERMISSION_DENIED_HINT));

        let preset_dpi = DeviceInspection {
            device: InspectedDevice::Hid(HidDevice {
                id: "046d:c52b@3-1:1".into(),
                manufacturer: "Logitech".into(),
                model: "G305".into(),
                vendor_id: 0x046d,
                product_id: 0xc52b,
                protocol: DeviceProtocol::Vendor {
                    name: "HID++ 2.0".into(),
                    version: None,
                },
                device_type: Some(DeviceType::Mouse),
                slot: Some(1),
                path: "/dev/hidraw1".into(),
                warning: None,
            }),
            capabilities: vec![DeviceCapability::Dpi {
                min: Some(400),
                max: Some(3200),
                step: None,
                presets: vec![400, 800, 1600, 3200],
            }],
            telemetry: DeviceTelemetry::default(),
            warnings: vec![],
        };
        let preset_out = format_inspection(&preset_dpi);
        assert!(preset_out.contains("DPI (presets: 400, 800, 1600, 3200)"));

        let non_hid = DeviceInspection {
            device: InspectedDevice::NonHid(sample_non_hid_device()),
            capabilities: vec![DeviceCapability::Firmware],
            telemetry: DeviceTelemetry {
                firmware: Some(FirmwareInfo {
                    components: vec![FirmwareComponent {
                        entity_type: FirmwareEntityType::Hardware,
                        prefix: Some("USB".into()),
                        version: "02.00".into(),
                    }],
                }),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        };
        let non_hid_out = format_inspection(&non_hid);
        assert!(non_hid_out.contains("Device:       Ultimate 2.4G (8BitDo)"));
        assert!(non_hid_out.contains("ID:           2dc8:3106@3-2.1"));
        assert!(non_hid_out.contains("Status:       Not configurable via HID"));
        assert!(non_hid_out.contains("USB 02.00"));
    }
}
