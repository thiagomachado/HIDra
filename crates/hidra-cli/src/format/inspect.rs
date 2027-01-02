use hidra_core::capabilities::{
    BatteryChargeState, BatteryLevel, BatteryStatus, DeviceCapability, DeviceInspection,
    DpiStageConfig, FirmwareComponent, FirmwareEntityType, InspectedDevice, LightingTelemetry,
    LightingZoneState, ProfileSummary,
};
use hidra_core::model::{DeviceType, ProbeWarning};

use super::{
    PERMISSION_DENIED_HINT, format_lighting_effect, format_profile_mode, format_protocol,
    format_warning, push_kv, push_kv_width,
};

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
