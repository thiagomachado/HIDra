use hidra_core::backend::TransportError;
use hidra_core::backup::BackupKind;
use hidra_core::capabilities::{
    BatteryChargeState, BatteryLevel, BatteryStatus, DeviceCapability, DeviceInspection,
    DpiStageConfig, FirmwareComponent, FirmwareEntityType, InspectedDevice, LightingEffect,
    LightingTelemetry, LightingZoneState, ProfileMode, ProfileSummary,
};
use hidra_core::model::{
    DeviceProtocol, DeviceType, DiscoveryResult, HidDevice, NonHidDevice, ProbeWarning,
};
use hidra_core::session::{
    BackupListReport, ButtonInfo, ButtonListReport, CommitReport, ConfigChange, RestoreReport,
    SessionError,
};
use hidra_ipc::{IpcError, OnboardSavedOutcome};

const PERMISSION_DENIED_HINT: &str = "Note: Permission denied when querying one or more HID devices. Install and enable the hidrad daemon (`sudo make install-daemon`) or reload udev rules (`sudo udevadm trigger --subsystem-match=hidraw`) to enable full device queries.";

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

fn push_kv_width(out: &mut String, indent: &str, width: usize, label: &str, value: &str) {
    out.push_str(&format!("{indent}{label:<width$}{value}\n"));
}

fn push_kv(out: &mut String, indent: &str, label: &str, value: &str) {
    push_kv_width(out, indent, 14, label, value);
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

fn format_dpi_stages(stages: &DpiStageConfig) -> String {
    let items: Vec<String> = stages
        .slots
        .iter()
        .enumerate()
        .map(|(idx, slot)| {
            let num = idx + 1;
            match slot {
                Some(dpi) => {
                    let mut tags = Vec::new();
                    if idx == stages.default_index as usize {
                        tags.push("default");
                    }
                    if stages.switched_index == Some(idx as u8) {
                        tags.push("shift");
                    }
                    if tags.is_empty() {
                        format!("[{num}] {dpi}")
                    } else {
                        format!("[{num}] {dpi} ({})", tags.join(", "))
                    }
                }
                None => format!("[{num}] off"),
            }
        })
        .collect();
    let mut out = items.join(", ");
    let mut controls = Vec::new();
    if stages.has_cycle_control {
        controls.push("cycle");
    }
    if stages.has_shift_control {
        controls.push("shift");
    }
    if !controls.is_empty() {
        out.push_str(&format!(" | controls: {}", controls.join(", ")));
    }
    out
}

fn format_profile_mode(mode: ProfileMode) -> String {
    match mode {
        ProfileMode::Onboard => "Onboard".to_string(),
        ProfileMode::Host => "Host".to_string(),
        ProfileMode::Unknown(code) => format!("Unknown ({code})"),
    }
}

fn format_lighting_effect(effect: LightingEffect) -> &'static str {
    match effect {
        LightingEffect::Off => "Off",
        LightingEffect::Static => "Static",
        LightingEffect::Breathing => "Breathing",
        LightingEffect::Wave => "Wave",
        LightingEffect::Spectrum => "Spectrum",
        LightingEffect::Reactive => "Reactive",
    }
}

fn format_lighting_zone_details(state: &LightingZoneState) -> String {
    let mut parts = vec![
        if state.enabled { "on" } else { "off" }.to_string(),
        format_lighting_effect(state.effect).to_string(),
    ];
    if let Some(color) = state.primary_color {
        parts.push(color.to_hex());
    }
    if let Some(color) = state.secondary_color {
        parts.push(format!("secondary {}", color.to_hex()));
    }
    if let Some(brightness) = state.brightness {
        parts.push(format!("{brightness}%"));
    }
    if let Some(speed) = state.speed {
        parts.push(format!("speed {speed}%"));
    }
    parts.join(", ")
}

fn format_lighting_summary(lighting: &LightingTelemetry) -> String {
    let mut parts = vec![if lighting.enabled { "On" } else { "Off" }.to_string()];
    let zone_count = lighting.zones.len();
    if zone_count > 0 {
        parts.push(if zone_count == 1 {
            "1 zone".to_string()
        } else {
            format!("{zone_count} zones")
        });
    }
    if let Some(first) = lighting.states.first() {
        parts.push(format_lighting_effect(first.effect).to_string());
        if let Some(color) = first.primary_color {
            parts.push(color.to_hex());
        }
        if let Some(brightness) = first.brightness {
            parts.push(format!("{brightness}%"));
        }
        if let Some(speed) = first.speed {
            parts.push(format!("speed {speed}%"));
        }
    }
    let sleep_str = if lighting.sleep_on_idle_supported {
        match lighting.sleep_on_idle_enabled {
            Some(true) => "on",
            Some(false) => "off",
            None => "unknown",
        }
    } else {
        "unsupported"
    };
    parts.push(format!("sleep-on-idle: {sleep_str}"));
    parts.push(format!(
        "onboard: {}",
        if lighting.onboard_supported {
            "yes"
        } else {
            "no"
        }
    ));
    parts.join(", ")
}

/// Formats device lighting state and capabilities as aligned English text.
pub fn format_lighting_report(device_id: &str, lighting: &LightingTelemetry) -> String {
    let mut out = format!("Lighting for {device_id}:\n");
    push_kv_width(
        &mut out,
        "  ",
        15,
        "Enabled:",
        if lighting.enabled { "yes" } else { "no" },
    );
    let sleep_str = if lighting.sleep_on_idle_supported {
        match lighting.sleep_on_idle_enabled {
            Some(true) => "on",
            Some(false) => "off",
            None => "unknown",
        }
    } else {
        "unsupported"
    };
    push_kv_width(&mut out, "  ", 15, "Sleep on idle:", sleep_str);
    push_kv_width(
        &mut out,
        "  ",
        15,
        "Onboard:",
        if lighting.onboard_supported {
            "supported"
        } else {
            "unsupported"
        },
    );
    if !lighting.zones.is_empty() {
        out.push_str("  Zones:\n");
        for zone in &lighting.zones {
            let details = lighting
                .states
                .iter()
                .find(|s| s.index == zone.index)
                .map(format_lighting_zone_details)
                .unwrap_or_else(|| "unknown".to_string());
            out.push_str(&format!("    [{}] {} ({details})\n", zone.index, zone.name));
        }
    }
    out
}

/// Formats device lighting state and capabilities as a pretty-printed JSON object.
pub fn format_lighting_report_json(
    device_id: &str,
    lighting: &LightingTelemetry,
) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(&serde_json::json!({
        "device_id": device_id,
        "lighting": lighting,
    }))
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
        if let Some(stages) = &dpi.stages {
            telemetry_lines.push(("DPI Stages:", format_dpi_stages(stages)));
        }
    }
    if let Some(hz) = inspection.telemetry.polling_rate_hz {
        telemetry_lines.push(("Polling Rate:", format!("{hz} Hz")));
    }
    if let Some(profile) = &inspection.telemetry.profile
        && let Some(formatted) = format_profile_summary(profile)
    {
        telemetry_lines.push(("Profile:", formatted));
    }
    if let Some(lighting) = &inspection.telemetry.lighting {
        telemetry_lines.push(("Lighting:", format_lighting_summary(lighting)));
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

fn format_config_change(change: &ConfigChange) -> String {
    match change {
        ConfigChange::SetDpi { dpi } => format!("DPI -> {dpi}"),
        ConfigChange::SetPollingRate { hz } => format!("Polling Rate -> {hz} Hz"),
        ConfigChange::SwitchProfileSlot { slot } => format!("Profile Slot -> {slot}"),
        ConfigChange::SetProfileMode { mode } => {
            format!("Profile Mode -> {}", format_profile_mode(*mode))
        }
        ConfigChange::RemapButton {
            source_cid,
            target_cid,
        } => format!("Button 0x{source_cid:04x} -> 0x{target_cid:04x}"),
        ConfigChange::ResetButton { source_cid } => format!("Button 0x{source_cid:04x} -> default"),
        ConfigChange::SetLighting {
            zone_index,
            enabled,
            effect,
            primary_color,
            secondary_color,
            brightness,
            speed,
        } => {
            let target = match zone_index {
                Some(idx) => format!("Lighting [zone {idx}]"),
                None => "Lighting".to_string(),
            };
            if !enabled {
                return format!("{target} -> Off");
            }
            let mut parts = vec![format_lighting_effect(*effect).to_string()];
            if let Some(color) = primary_color {
                parts.push(color.to_hex());
            }
            if let Some(color) = secondary_color {
                parts.push(format!("secondary {}", color.to_hex()));
            }
            if let Some(b) = brightness {
                parts.push(format!("{b}%"));
            }
            if let Some(s) = speed {
                parts.push(format!("speed {s}%"));
            }
            format!("{target} -> {}", parts.join(" "))
        }
        ConfigChange::SetLightingSleepOnIdle { enabled } => {
            format!(
                "Lighting Sleep on Idle -> {}",
                if *enabled { "on" } else { "off" }
            )
        }
    }
}

/// Formats a configuration commit report as aligned English text.
pub fn format_commit_report(report: &CommitReport) -> String {
    let mut out = format!("Updated {}\n", report.device_id);
    for change in &report.applied_changes {
        push_kv_width(&mut out, "  ", 8, "Change:", &format_config_change(change));
    }
    let backup = report.backup_path.display().to_string();
    push_kv_width(&mut out, "  ", 8, "Backup:", &backup);
    for note in &report.notes {
        push_kv_width(&mut out, "  ", 8, "Note:", note);
    }
    out
}

/// Formats a configuration commit report as a pretty-printed JSON object.
pub fn format_commit_report_json(report: &CommitReport) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(report)
}

/// Formats a configuration restore report as aligned English text.
pub fn format_restore_report(report: &RestoreReport) -> String {
    let mut out = format!("Restored {}\n", report.device_id);
    let restored_from = report.restored_from.display().to_string();
    let safety_backup = report.safety_backup_path.display().to_string();
    push_kv_width(&mut out, "  ", 15, "From:", &restored_from);
    push_kv_width(&mut out, "  ", 15, "Safety Backup:", &safety_backup);
    for note in &report.notes {
        push_kv_width(&mut out, "  ", 15, "Note:", note);
    }
    out
}

/// Formats a configuration restore report as a pretty-printed JSON object.
pub fn format_restore_report_json(report: &RestoreReport) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(report)
}

/// Formats an onboard profile save outcome as aligned English text.
pub fn format_onboard_saved(outcome: &OnboardSavedOutcome) -> String {
    let mut out = format!(
        "Saved onboard Profile {} on {}\n",
        outcome.slot, outcome.device_id
    );
    for note in &outcome.notes {
        push_kv_width(&mut out, "  ", 8, "Note:", note);
    }
    out
}

/// Formats an onboard profile save outcome as a pretty-printed JSON object.
pub fn format_onboard_saved_json(
    outcome: &OnboardSavedOutcome,
) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(outcome)
}

fn format_remapped_target(remapped_to: Option<u16>, buttons: &[ButtonInfo]) -> String {
    let Some(target_cid) = remapped_to else {
        return "-".to_string();
    };
    let target_name = buttons
        .iter()
        .find(|b| b.cid == target_cid)
        .and_then(|b| b.name.as_deref());
    match target_name {
        Some(name) => format!("0x{target_cid:04x} ({name})"),
        None => format!("0x{target_cid:04x}"),
    }
}

/// Formats a device button listing as an aligned English text table.
pub fn format_button_list(report: &ButtonListReport) -> String {
    if report.buttons.is_empty() {
        return format!("No buttons reported for {}.\n", report.device_id);
    }

    let mut rows = Vec::with_capacity(report.buttons.len() + 1);
    rows.push(vec![
        "CID".to_string(),
        "NAME".to_string(),
        "REMAPPABLE".to_string(),
        "GROUP".to_string(),
        "MASK".to_string(),
        "REMAPPED TO".to_string(),
    ]);

    for button in &report.buttons {
        rows.push(vec![
            format!("0x{:04x}", button.cid),
            button.name.clone().unwrap_or_else(|| "-".to_string()),
            if button.remappable { "yes" } else { "no" }.to_string(),
            button.group.to_string(),
            format!("0x{:02x}", button.group_mask),
            format_remapped_target(button.remapped_to, &report.buttons),
        ]);
    }

    format!(
        "Buttons for {}:\n{}",
        report.device_id,
        render_aligned_rows(&rows)
    )
}

/// Formats a device button listing as a pretty-printed JSON object.
pub fn format_button_list_json(report: &ButtonListReport) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(report)
}

fn format_backup_kind(kind: BackupKind) -> &'static str {
    match kind {
        BackupKind::Latest => "latest",
        BackupKind::Baseline => "baseline",
        BackupKind::Custom => "custom",
    }
}

/// Formats a device backup listing as an aligned English text table.
pub fn format_backup_list(report: &BackupListReport) -> String {
    if report.backups.is_empty() {
        return format!("No backups found for {}.\n", report.device_id);
    }

    let mut rows = Vec::with_capacity(report.backups.len() + 1);
    rows.push(vec![
        "KIND".to_string(),
        "CAPTURED AT".to_string(),
        "PATH".to_string(),
    ]);

    for entry in &report.backups {
        rows.push(vec![
            format_backup_kind(entry.kind).to_string(),
            entry.captured_at.clone(),
            entry.path.display().to_string(),
        ]);
    }

    format!(
        "Backups for {}:\n{}",
        report.device_id,
        render_aligned_rows(&rows)
    )
}

/// Formats a device backup listing as a pretty-printed JSON object.
pub fn format_backup_list_json(report: &BackupListReport) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(report)
}

/// Formats a [`SessionError`] for CLI output, appending permission guidance when appropriate.
pub fn format_session_error(err: &SessionError) -> String {
    if matches!(
        err,
        SessionError::Transport(TransportError::PermissionDenied)
    ) {
        format!("{err}\n\n{PERMISSION_DENIED_HINT}")
    } else {
        err.to_string()
    }
}

/// Formats an [`IpcError`] for CLI output, appending permission guidance when appropriate.
pub fn format_ipc_error(err: &IpcError) -> String {
    if matches!(
        err,
        IpcError::Transport(msg) if msg.to_ascii_lowercase().contains("permission denied")
    ) {
        format!("{err}\n\n{PERMISSION_DENIED_HINT}")
    } else {
        err.to_string()
    }
}

#[cfg(test)]
mod tests;
