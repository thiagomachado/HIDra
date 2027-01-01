use iced::font::Weight;
use iced::widget::{Space, button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length, Padding};

use hidra_core::capabilities::{
    BatteryChargeState, BatteryLevel, DeviceCapability, DeviceInspection, FirmwareEntityType,
    InspectedDevice, ProfileMode,
};
use hidra_core::model::{DeviceProtocol, DeviceType, ProbeWarning};

use crate::app::{AppState, InspectionState, Message};
use crate::screens::chrome::{DeviceRailFooter, device_rail, header_bar, vertical_rule};
use crate::theme::{
    Palette, font_display, font_mono, font_ui, permission_banner_style, primary_button_style,
    section_card_style,
};

const CONTENT_MAX_WIDTH: f32 = 880.0;

/// Renders the read-only inspection view for non-editable devices.
pub fn view<'a>(
    state: &'a AppState,
    device_id: &'a str,
    inspection: &'a InspectionState,
) -> Element<'a, Message> {
    let palette = state.theme.palette();
    let is_loading = matches!(inspection, InspectionState::Loading);

    let title = match inspection {
        InspectionState::Loaded(data) => device_display_name(&data.device),
        _ => state
            .find_device(device_id)
            .map(|c| c.name.as_str())
            .unwrap_or(device_id)
            .to_owned(),
    };

    let body: Element<'a, Message> = match inspection {
        InspectionState::Loading => container(
            text("Inspecting device…")
                .font(font_ui(Weight::Normal))
                .size(14)
                .color(palette.text_secondary),
        )
        .width(Length::Fill)
        .padding(Padding::from([48, 0]))
        .center_x(Length::Fill)
        .into(),
        InspectionState::Error(msg) => container(
            column![
                text("Unable to inspect device")
                    .font(font_display(Weight::Semibold))
                    .size(18)
                    .color(palette.text_primary),
                text(msg)
                    .font(font_ui(Weight::Normal))
                    .size(14)
                    .color(palette.text_secondary),
                Space::new().height(8),
                button(text("Retry").font(font_ui(Weight::Medium)).size(13))
                    .padding(Padding::from([10, 20]))
                    .style(primary_button_style(palette))
                    .on_press(Message::RefreshRequested),
            ]
            .spacing(8)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(Padding::from([48, 0]))
        .center_x(Length::Fill)
        .into(),
        InspectionState::Loaded(data) => loaded_body(data, palette),
    };

    let content = container(body)
        .max_width(CONTENT_MAX_WIDTH)
        .width(Length::Fill)
        .padding(Padding::from([32, 40]));

    let scroll = scrollable(
        container(content)
            .width(Length::Fill)
            .center_x(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill);

    let (active_battery, footer_info) = match inspection {
        InspectionState::Loaded(data) => {
            let bat = data
                .telemetry
                .battery
                .as_ref()
                .and_then(|b| b.percentage.map(|p| format!("{p}%")));
            let (vid, pid) = match &data.device {
                InspectedDevice::Hid(dev) => (dev.vendor_id, dev.product_id),
                InspectedDevice::NonHid(dev) => (dev.vendor_id, dev.product_id),
            };
            let firmware = data
                .telemetry
                .firmware
                .as_ref()
                .and_then(|fw| fw.components.first())
                .map(|c| c.version.clone());
            (
                bat,
                Some(DeviceRailFooter {
                    vid_pid: format!("0x{vid:04x}:0x{pid:04x}"),
                    firmware,
                }),
            )
        }
        _ => (
            None,
            state.find_device(device_id).map(|card| DeviceRailFooter {
                vid_pid: card.vid_pid_label(),
                firmware: None,
            }),
        ),
    };

    let rail = device_rail(state, device_id, active_battery, footer_info);

    let main_row = row![rail, vertical_rule(palette.border), scroll]
        .width(Length::Fill)
        .height(Length::Fill);

    column![
        header_bar(state, title, is_loading, "Inspecting…", true),
        main_row
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn loaded_body<'a>(data: &'a DeviceInspection, palette: Palette) -> Element<'a, Message> {
    let mut stack = column![identification_card(&data.device, palette)]
        .spacing(16)
        .width(Length::Fill);

    stack = stack.push(capabilities_card(&data.capabilities, palette));

    if has_any_telemetry(data) {
        stack = stack.push(telemetry_card(data, palette));
    }

    if !data.warnings.is_empty() {
        stack = stack.push(warnings_card(&data.warnings, palette));
    }

    stack.into()
}

fn identification_card<'a>(device: &'a InspectedDevice, palette: Palette) -> Element<'a, Message> {
    let (manufacturer, model, vid, pid, protocol, device_type, slot, path) = match device {
        InspectedDevice::Hid(dev) => (
            dev.manufacturer.as_str(),
            dev.model.as_str(),
            dev.vendor_id,
            dev.product_id,
            &dev.protocol,
            dev.device_type,
            dev.slot,
            dev.path.as_str(),
        ),
        InspectedDevice::NonHid(dev) => (
            dev.manufacturer.as_str(),
            dev.model.as_str(),
            dev.vendor_id,
            dev.product_id,
            &dev.protocol,
            dev.device_type,
            None,
            dev.path.as_str(),
        ),
    };

    let mut rows = column![
        row![
            text("Identification")
                .font(font_display(Weight::Semibold))
                .size(16)
                .color(palette.text_primary)
                .width(Length::Fill),
            text("Read-only")
                .font(font_ui(Weight::Medium))
                .size(11)
                .color(palette.text_secondary),
        ]
        .align_y(Alignment::Center),
        detail_row("Model", model.to_owned(), false, palette),
        detail_row("Manufacturer", manufacturer.to_owned(), false, palette),
        detail_row("Category", format_device_type(device_type), false, palette),
        detail_row("VID:PID", format!("0x{vid:04x}:0x{pid:04x}"), true, palette),
        detail_row("Protocol", format_protocol(protocol), false, palette),
    ]
    .spacing(10)
    .width(Length::Fill);

    if let Some(slot) = slot.filter(|&s| s != 0xFF) {
        rows = rows.push(detail_row("Slot", slot.to_string(), true, palette));
    }

    rows = rows.push(detail_row("Path", path.to_owned(), true, palette));

    container(rows)
        .width(Length::Fill)
        .padding(Padding::from([20, 20]))
        .style(section_card_style(palette, false))
        .into()
}

fn capabilities_card<'a>(
    capabilities: &'a [DeviceCapability],
    palette: Palette,
) -> Element<'a, Message> {
    let mut rows = column![
        text("Capabilities")
            .font(font_display(Weight::Semibold))
            .size(16)
            .color(palette.text_primary),
    ]
    .spacing(10)
    .width(Length::Fill);

    if capabilities.is_empty() {
        rows = rows.push(
            text("No capabilities reported")
                .font(font_ui(Weight::Normal))
                .size(13)
                .color(palette.text_secondary),
        );
    } else {
        for cap in capabilities {
            rows = rows.push(
                text(format_capability(cap))
                    .font(font_ui(Weight::Normal))
                    .size(13)
                    .color(palette.text_primary),
            );
        }
    }

    container(rows)
        .width(Length::Fill)
        .padding(Padding::from([20, 20]))
        .style(section_card_style(palette, false))
        .into()
}

fn has_any_telemetry(data: &DeviceInspection) -> bool {
    let t = &data.telemetry;
    t.battery.is_some()
        || t.firmware
            .as_ref()
            .is_some_and(|fw| !fw.components.is_empty())
        || t.dpi.is_some()
        || t.polling_rate_hz.is_some()
        || t.profile.is_some()
}

fn telemetry_card<'a>(data: &'a DeviceInspection, palette: Palette) -> Element<'a, Message> {
    let t = &data.telemetry;
    let mut rows = column![
        text("Telemetry")
            .font(font_display(Weight::Semibold))
            .size(16)
            .color(palette.text_primary),
    ]
    .spacing(10)
    .width(Length::Fill);

    if let Some(battery) = &t.battery {
        let mut parts = Vec::new();
        if let Some(pct) = battery.percentage {
            parts.push(format!("{pct}%"));
        }
        if let Some(level) = battery.level {
            parts.push(format_battery_level(level).to_owned());
        }
        let charge = format_charge_state(battery.charging_state);
        let value = if parts.is_empty() {
            charge.to_owned()
        } else {
            format!("{} ({charge})", parts.join(" · "))
        };
        rows = rows.push(detail_row("Battery", value, false, palette));
    }

    if let Some(fw) = &t.firmware
        && !fw.components.is_empty()
    {
        let summary = fw
            .components
            .iter()
            .map(|c| {
                let entity = format_firmware_entity(c.entity_type);
                match &c.prefix {
                    Some(prefix) => format!("{entity}: {prefix} {}", c.version),
                    None => format!("{entity}: {}", c.version),
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        rows = rows.push(detail_row("Firmware", summary, true, palette));
    }

    if let Some(dpi) = &t.dpi {
        let value = match dpi.default {
            Some(default) => format!("{} DPI (default: {default})", dpi.current),
            None => format!("{} DPI", dpi.current),
        };
        rows = rows.push(detail_row("DPI", value, false, palette));
    }

    if let Some(hz) = t.polling_rate_hz {
        rows = rows.push(detail_row(
            "Polling Rate",
            format!("{hz} Hz"),
            true,
            palette,
        ));
    }

    if let Some(profile) = &t.profile {
        let mode = match profile.mode {
            Some(ProfileMode::Onboard) => "Onboard",
            Some(ProfileMode::Host) => "Host",
            Some(ProfileMode::Unknown(_)) | None => "Unknown",
        };
        let slot = profile
            .active_slot
            .map(|s| format!("slot {s}"))
            .unwrap_or_else(|| "no slot".to_owned());
        let value = match profile
            .name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
        {
            Some(name) => format!("{name} — {mode} ({slot})"),
            None => format!("{mode} ({slot})"),
        };
        rows = rows.push(detail_row("Profile", value, false, palette));
    }

    container(rows)
        .width(Length::Fill)
        .padding(Padding::from([20, 20]))
        .style(section_card_style(palette, false))
        .into()
}

fn warnings_card<'a>(warnings: &'a [ProbeWarning], palette: Palette) -> Element<'a, Message> {
    let mut rows = column![
        text("Warnings")
            .font(font_display(Weight::Semibold))
            .size(16)
            .color(palette.status_warn),
    ]
    .spacing(8)
    .width(Length::Fill);

    for warning in warnings {
        rows = rows.push(
            text(format_warning(warning))
                .font(font_ui(Weight::Normal))
                .size(13)
                .color(palette.text_primary),
        );
    }

    container(rows)
        .width(Length::Fill)
        .padding(Padding::from([16, 20]))
        .style(permission_banner_style(palette))
        .into()
}

fn detail_row<'a>(
    label: &'a str,
    value: String,
    mono: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let value_font = if mono {
        font_mono(Weight::Normal)
    } else {
        font_ui(Weight::Normal)
    };
    row![
        text(label)
            .font(font_ui(Weight::Medium))
            .size(13)
            .color(palette.text_secondary)
            .width(Length::Fixed(140.0)),
        text(value)
            .font(value_font)
            .size(13)
            .color(palette.text_primary)
            .width(Length::Fill),
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .into()
}

fn device_display_name(device: &InspectedDevice) -> String {
    let (model, manufacturer) = match device {
        InspectedDevice::Hid(dev) => (&dev.model, &dev.manufacturer),
        InspectedDevice::NonHid(dev) => (&dev.model, &dev.manufacturer),
    };
    let trimmed = model.trim();
    if !trimmed.is_empty() {
        return trimmed.to_owned();
    }
    let mfr = manufacturer.trim();
    if !mfr.is_empty() {
        return mfr.to_owned();
    }
    "Unknown Device".to_owned()
}

fn format_device_type(device_type: Option<DeviceType>) -> String {
    match device_type {
        Some(DeviceType::Keyboard) => "Keyboard".to_owned(),
        Some(DeviceType::RemoteControl) => "Remote Control".to_owned(),
        Some(DeviceType::Numpad) => "Numpad".to_owned(),
        Some(DeviceType::Mouse) => "Mouse".to_owned(),
        Some(DeviceType::Touchpad) => "Touchpad".to_owned(),
        Some(DeviceType::Trackball) => "Trackball".to_owned(),
        Some(DeviceType::Presenter) => "Presenter".to_owned(),
        Some(DeviceType::Receiver) => "Receiver".to_owned(),
        Some(DeviceType::Headset) => "Headset".to_owned(),
        Some(DeviceType::Webcam) => "Webcam".to_owned(),
        Some(DeviceType::SteeringWheel) => "Steering Wheel".to_owned(),
        Some(DeviceType::Joystick) => "Joystick".to_owned(),
        Some(DeviceType::Gamepad) => "Gamepad".to_owned(),
        Some(DeviceType::Dock) => "Dock".to_owned(),
        Some(DeviceType::Speaker) => "Speaker".to_owned(),
        Some(DeviceType::Microphone) => "Microphone".to_owned(),
        Some(DeviceType::IlluminationLight) => "Illumination Light".to_owned(),
        Some(DeviceType::ProgrammableController) => "Programmable Controller".to_owned(),
        Some(DeviceType::CarSimPedals) => "Car Sim Pedals".to_owned(),
        Some(DeviceType::Adapter) => "Adapter".to_owned(),
        Some(DeviceType::Unknown(code)) => format!("Unknown (0x{code:02X})"),
        None => "Uncategorized".to_owned(),
    }
}

fn format_protocol(protocol: &DeviceProtocol) -> String {
    match protocol {
        DeviceProtocol::Vendor {
            name,
            version: Some(version),
        } => format!("{name} ({version})"),
        DeviceProtocol::Vendor {
            name,
            version: None,
        } => name.clone(),
        DeviceProtocol::UsbHid => "USB/HID".to_owned(),
        DeviceProtocol::XInput => "XInput".to_owned(),
        DeviceProtocol::UsbVideo => "USB/Video".to_owned(),
    }
}

fn format_capability(cap: &DeviceCapability) -> String {
    match cap {
        DeviceCapability::Battery => "Battery".to_owned(),
        DeviceCapability::Firmware => "Firmware".to_owned(),
        DeviceCapability::Dpi { min, max, step, .. } => match (min, max, step) {
            (Some(lo), Some(hi), Some(st)) => format!("DPI ({lo}–{hi}, step {st})"),
            (Some(lo), Some(hi), None) => format!("DPI ({lo}–{hi})"),
            _ => "DPI".to_owned(),
        },
        DeviceCapability::PollingRate { supported_hz } => {
            let hz = supported_hz
                .iter()
                .map(|h| format!("{h} Hz"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("Polling Rate ({hz})")
        }
        DeviceCapability::OnboardProfiles {
            slot_count: Some(count),
        } => format!("Onboard Profiles ({count} slots)"),
        DeviceCapability::OnboardProfiles { slot_count: None } => "Onboard Profiles".to_owned(),
        DeviceCapability::ButtonMapping => "Button Mapping".to_owned(),
        DeviceCapability::Lighting => "Lighting".to_owned(),
        DeviceCapability::StickConfig => "Stick Configuration".to_owned(),
        DeviceCapability::TriggerConfig => "Trigger Configuration".to_owned(),
        DeviceCapability::RumbleConfig => "Rumble Configuration".to_owned(),
        DeviceCapability::GyroConfig => "Gyro Configuration".to_owned(),
        DeviceCapability::Macros => "Macros".to_owned(),
    }
}

fn format_battery_level(level: BatteryLevel) -> &'static str {
    match level {
        BatteryLevel::Critical => "critical",
        BatteryLevel::Low => "low",
        BatteryLevel::Good => "good",
        BatteryLevel::Full => "full",
    }
}

fn format_charge_state(state: BatteryChargeState) -> &'static str {
    match state {
        BatteryChargeState::Discharging => "discharging",
        BatteryChargeState::Charging => "charging",
        BatteryChargeState::SlowCharging => "slow charging",
        BatteryChargeState::Full => "full",
        BatteryChargeState::AlmostFull => "almost full",
        BatteryChargeState::Error => "error",
        BatteryChargeState::Unknown(_) => "unknown",
    }
}

fn format_firmware_entity(entity: FirmwareEntityType) -> &'static str {
    match entity {
        FirmwareEntityType::Main => "Main",
        FirmwareEntityType::Bootloader => "Bootloader",
        FirmwareEntityType::Hardware => "Hardware",
        FirmwareEntityType::Touchpad => "Touchpad",
        FirmwareEntityType::OpticalSensor => "Optical Sensor",
        FirmwareEntityType::SoftDevice => "SoftDevice",
        FirmwareEntityType::RfCompanion => "RF Companion",
        FirmwareEntityType::Other(_) => "Other",
    }
}

fn format_warning(warning: &ProbeWarning) -> String {
    match warning {
        ProbeWarning::PermissionDenied => "Permission denied accessing the device.".to_owned(),
        ProbeWarning::NoRespondingDevices => "No responding devices during probe.".to_owned(),
        ProbeWarning::ProbeTimeout => "Timed out during probe.".to_owned(),
        ProbeWarning::ProtocolError(msg) => format!("Protocol error: {msg}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ActiveScreen, AppState, DiscoveryState, InspectionState};
    use crate::assets::HardwarePhoto;
    use crate::model::{DeviceCardModel, DeviceMediaKind};
    use crate::theme::ThemeMode;
    use hidra_core::capabilities::{
        BatteryChargeState, BatteryLevel, BatteryStatus, DeviceCapability, DeviceInspection,
        DeviceTelemetry, DpiTelemetry, FirmwareComponent, FirmwareEntityType, FirmwareInfo,
        InspectedDevice, ProfileMode, ProfileSummary,
    };
    use hidra_core::model::{
        DeviceProtocol, DeviceType, GENERIC_NON_HID_STATUS, HidDevice, NonHidDevice, ProbeWarning,
    };
    use rstest::rstest;

    #[rstest]
    #[case(ThemeMode::Dark)]
    #[case(ThemeMode::Light)]
    fn test_device_inspect_renders_loading_error_and_loaded_in_both_themes(
        #[case] theme: ThemeMode,
    ) {
        let mut base = AppState::initial_state();
        base.theme = theme;
        base.discovery = DiscoveryState::Loaded {
            devices: vec![DeviceCardModel {
                id: "dev:1".to_owned(),
                name: "Test Device".to_owned(),
                manufacturer: "Acme".to_owned(),
                vendor_id: 0x1234,
                product_id: 0x5678,
                protocol: DeviceProtocol::UsbHid,
                device_type: Some(DeviceType::Keyboard),
                slot: None,
                path: "/dev/hidraw0".to_owned(),
                media_kind: DeviceMediaKind::Photo(HardwarePhoto::Keyboard),
                configurable: false,
            }],
            has_permission_denied: false,
        };

        // Loading
        let mut loading = base.clone();
        loading.screen = ActiveScreen::DeviceInspect {
            device_id: "dev:1".to_owned(),
            request_id: 1,
            inspection: InspectionState::Loading,
        };
        let _ = view(&loading, "dev:1", &InspectionState::Loading);

        // Error
        let err_state = InspectionState::Error("permission denied".to_owned());
        let mut errored = base.clone();
        errored.screen = ActiveScreen::DeviceInspect {
            device_id: "dev:1".to_owned(),
            request_id: 1,
            inspection: err_state.clone(),
        };
        let _ = view(&errored, "dev:1", &err_state);

        // Loaded minimal (non-HID, no telemetry/warnings/capabilities)
        let minimal = InspectionState::Loaded(Box::new(DeviceInspection {
            device: InspectedDevice::NonHid(NonHidDevice {
                id: "usb:1".to_owned(),
                manufacturer: "Acme".to_owned(),
                model: "Generic Pad".to_owned(),
                vendor_id: 0x2dc8,
                product_id: 0x3106,
                bcd_device: None,
                serial_number: None,
                protocol: DeviceProtocol::XInput,
                device_type: Some(DeviceType::Gamepad),
                path: "/dev/usb0".to_owned(),
                status: GENERIC_NON_HID_STATUS.to_owned(),
            }),
            capabilities: vec![],
            telemetry: DeviceTelemetry::default(),
            warnings: vec![],
        }));
        let _ = view(&base, "usb:1", &minimal);

        // Loaded full (HID with telemetry, capabilities, warnings)
        let full = InspectionState::Loaded(Box::new(DeviceInspection {
            device: InspectedDevice::Hid(HidDevice {
                id: "dev:1".to_owned(),
                manufacturer: "Acme".to_owned(),
                model: "Test Device".to_owned(),
                vendor_id: 0x1234,
                product_id: 0x5678,
                protocol: DeviceProtocol::Vendor {
                    name: "VendorProto".to_owned(),
                    version: Some("1.2".to_owned()),
                },
                device_type: Some(DeviceType::Keyboard),
                slot: Some(1),
                path: "/dev/hidraw0".to_owned(),
                warning: Some(ProbeWarning::ProbeTimeout),
                configurable: false,
            }),
            capabilities: vec![
                DeviceCapability::Battery,
                DeviceCapability::Firmware,
                DeviceCapability::PollingRate {
                    supported_hz: vec![500, 1000],
                },
            ],
            telemetry: DeviceTelemetry {
                battery: Some(BatteryStatus {
                    percentage: Some(85),
                    level: Some(BatteryLevel::Good),
                    charging_state: BatteryChargeState::Discharging,
                }),
                firmware: Some(FirmwareInfo {
                    components: vec![FirmwareComponent {
                        entity_type: FirmwareEntityType::Main,
                        prefix: Some("MPM".to_owned()),
                        version: "12.01".to_owned(),
                    }],
                }),
                dpi: Some(DpiTelemetry {
                    current: 1600,
                    default: Some(800),
                    stages: None,
                }),
                polling_rate_hz: Some(1000),
                profile: Some(ProfileSummary {
                    active_slot: Some(1),
                    name: Some("Default".to_owned()),
                    mode: Some(ProfileMode::Onboard),
                }),
                lighting: None,
            },
            warnings: vec![ProbeWarning::PermissionDenied],
        }));
        let _ = view(&base, "dev:1", &full);
    }
}
