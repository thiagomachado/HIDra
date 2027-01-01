use hidra_core::capabilities::{
    BatteryChargeState, BatteryLevel, BatteryStatus, DeviceCapability, DeviceInspection,
    DpiStageConfig, FirmwareComponent, FirmwareEntityType, InspectedDevice, LightingEffect,
    LightingTelemetry, ProfileMode, ProfileSummary, RgbColor,
};
use hidra_core::model::{DeviceProtocol, ProbeWarning};
use hidra_core::session::ButtonInfo;

use crate::model::{DeviceCardModel, resolve_display_name, short_protocol_label};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatterySeverity {
    Ok,
    Warn,
    Err,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatteryView {
    pub short_label: String,
    pub detail_label: String,
    pub level_label: Option<String>,
    pub severity: BatterySeverity,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DpiRangeView {
    pub min: u16,
    pub max: u16,
    pub step: Option<u16>,
    pub fill_ratio: f32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpiPresetItem {
    pub dpi: u16,
    pub is_active: bool,
}

/// Returns `true` when the slot at `idx` can be disabled without leaving zero active slots
/// or disabling the default or switched (shift) slot.
pub fn can_disable_dpi_slot(
    slots: &[Option<u16>],
    default_index: u8,
    switched_index: Option<u8>,
    idx: usize,
) -> bool {
    let Some(slot) = slots.get(idx) else {
        return false;
    };
    if slot.is_none() {
        return false;
    }
    if idx == usize::from(default_index) {
        return false;
    }
    if switched_index.map(usize::from) == Some(idx) {
        return false;
    }
    slots.iter().filter(|s| s.is_some()).count() > 1
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpiStageChipView {
    pub index: usize,
    pub slot_number: usize,
    pub dpi: Option<u16>,
    pub is_default: bool,
    pub is_switched: bool,
    pub can_disable: bool,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DpiStagesView {
    pub slots: Vec<DpiStageChipView>,
    pub default_index: u8,
    pub switched_index: Option<u8>,
    pub has_cycle_control: bool,
    pub has_shift_control: bool,
}

impl DpiStagesView {
    /// Builds a [`DpiStagesView`] with 1-based labels from a [`DpiStageConfig`].
    pub fn from_config(config: &DpiStageConfig) -> Self {
        let slots = config
            .slots
            .iter()
            .enumerate()
            .map(|(index, &dpi)| {
                let slot_number = index + 1;
                let is_default = index == usize::from(config.default_index);
                let is_switched = config.switched_index.map(usize::from) == Some(index);
                let can_disable = can_disable_dpi_slot(
                    &config.slots,
                    config.default_index,
                    config.switched_index,
                    index,
                );
                let label = format_stage_chip_label(slot_number, dpi, is_default, is_switched);
                DpiStageChipView {
                    index,
                    slot_number,
                    dpi,
                    is_default,
                    is_switched,
                    can_disable,
                    label,
                }
            })
            .collect();

        Self {
            slots,
            default_index: config.default_index,
            switched_index: config.switched_index,
            has_cycle_control: config.has_cycle_control,
            has_shift_control: config.has_shift_control,
        }
    }

    /// Returns `true` when the slot at `idx` can be disabled without violating safety invariants.
    #[cfg(test)]
    pub fn can_disable_slot(&self, idx: usize) -> bool {
        self.slots.get(idx).is_some_and(|s| s.can_disable)
    }

    /// Returns `true` when the UI should expose the "Set as Shift ◆" action.
    pub fn show_shift_control(&self) -> bool {
        self.has_shift_control
            || self
                .switched_index
                .is_some_and(|idx| idx != self.default_index)
    }
}

fn format_stage_chip_label(
    slot_number: usize,
    dpi: Option<u16>,
    is_default: bool,
    is_switched: bool,
) -> String {
    match dpi {
        Some(value) => {
            let mut label = format!("{slot_number}: {value}");
            if is_default {
                label.push('★');
            }
            if is_switched {
                label.push('◆');
            }
            label
        }
        None => format!("{slot_number}: Off"),
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DpiSectionView {
    pub current: Option<u16>,
    pub default: Option<u16>,
    pub range: Option<DpiRangeView>,
    pub presets: Vec<DpiPresetItem>,
    pub subtitle: Option<String>,
    pub editable: bool,
    pub stages: Option<DpiStagesView>,
}

impl DpiSectionView {
    /// Returns `true` when the device exposes a continuous DPI range that accepts slider writes.
    pub fn supports_slider(&self) -> bool {
        self.editable
            && self.presets.is_empty()
            && self
                .range
                .as_ref()
                .is_some_and(|range| range.max > range.min)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PollingRateItem {
    pub hz: u16,
    pub is_active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PollingSectionView {
    pub current_hz: Option<u16>,
    pub supported: Vec<PollingRateItem>,
    pub editable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileView {
    pub active_slot: Option<u8>,
    pub slot_count: Option<u8>,
    pub slot_label: Option<String>,
    pub name: Option<String>,
    pub mode_label: Option<String>,
    pub current_mode: Option<ProfileMode>,
    pub supports_profile_mode: bool,
    pub supports_onboard_save: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DetailTab {
    Mapping,
    #[default]
    SensorAndDpi,
    Lighting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseHotspot {
    Left,
    Right,
    Middle,
    Back,
    Forward,
    DpiCycle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonSlotLayout<'a> {
    pub hotspots: Vec<(MouseHotspot, &'a ButtonInfo)>,
    pub extras: Vec<&'a ButtonInfo>,
}

/// Classifies hardware buttons into standard top-down mouse hotspots and extra list entries.
/// Each hotspot slot can be claimed at most once; collisions and unrecognized buttons go to `extras`.
pub fn classify_buttons(buttons: &[ButtonInfo]) -> ButtonSlotLayout<'_> {
    let mut hotspots = Vec::new();
    let mut extras = Vec::new();
    let mut claimed = [false; 6];

    for button in buttons {
        let candidate = match button.name.as_deref() {
            Some("left-click") => Some((0, MouseHotspot::Left)),
            Some("right-click") => Some((1, MouseHotspot::Right)),
            Some("middle-click") => Some((2, MouseHotspot::Middle)),
            Some("back") => Some((3, MouseHotspot::Back)),
            Some("forward") => Some((4, MouseHotspot::Forward)),
            Some("dpi-switch" | "dpi-cycle") => Some((5, MouseHotspot::DpiCycle)),
            Some(_) => None,
            None => match button.cid {
                0x0050 => Some((0, MouseHotspot::Left)),
                0x0051 => Some((1, MouseHotspot::Right)),
                0x0052 => Some((2, MouseHotspot::Middle)),
                0x0053 => Some((3, MouseHotspot::Back)),
                0x0056 => Some((4, MouseHotspot::Forward)),
                0x00FD => Some((5, MouseHotspot::DpiCycle)),
                _ => None,
            },
        };

        if let Some((slot_idx, hotspot)) = candidate
            && !claimed[slot_idx]
        {
            claimed[slot_idx] = true;
            hotspots.push((hotspot, button));
        } else {
            extras.push(button);
        }
    }

    ButtonSlotLayout { hotspots, extras }
}

/// Returns all buttons that `source` may legally be remapped to, mirroring `hidra-core` validation.
pub fn compatible_remap_targets<'a>(
    source: &ButtonInfo,
    all: &'a [ButtonInfo],
) -> Vec<&'a ButtonInfo> {
    all.iter()
        .filter(|target| {
            if target.cid == source.cid {
                return false;
            }
            if source.group_mask != 0 && target.group != 0 {
                return target.group <= 8 && (source.group_mask & (1u8 << (target.group - 1))) != 0;
            }
            true
        })
        .collect()
}

/// Formats a readable label for a button, falling back to `0xXXXX` when no slug is reported.
pub fn button_display_label(button: &ButtonInfo) -> String {
    match button
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(slug) => slug
            .split(['-', '_'])
            .filter(|part| !part.is_empty())
            .map(|part| {
                if part.eq_ignore_ascii_case("dpi") {
                    "DPI".to_owned()
                } else {
                    let mut chars = part.chars();
                    match chars.next() {
                        Some(first) => {
                            let mut word = first.to_uppercase().to_string();
                            word.push_str(chars.as_str());
                            word
                        }
                        None => String::new(),
                    }
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
        None => format!("0x{:04X}", button.cid),
    }
}

/// Formats the current action assigned to `button` using `all` to resolve target labels.
pub fn button_target_summary(button: &ButtonInfo, all: &[ButtonInfo]) -> String {
    let Some(target_cid) = button.remapped_to else {
        return "Default".to_owned();
    };
    if let Some(target) = all.iter().find(|b| b.cid == target_cid) {
        format!("{} (0x{:04X})", button_display_label(target), target_cid)
    } else {
        format!("0x{target_cid:04X}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightingPreset {
    AbyssalJade,
    PelagicCurrent,
    NeutralStudio,
    StealthMode,
}

impl LightingPreset {
    /// Returns the preset specification: `(enabled, preferred_effect, primary_color, brightness, speed)`.
    pub fn spec(self) -> (bool, LightingEffect, Option<RgbColor>, u8, u8) {
        match self {
            Self::AbyssalJade => (
                true,
                LightingEffect::Breathing,
                Some(RgbColor {
                    r: 0x10,
                    g: 0xB9,
                    b: 0x81,
                }),
                80,
                50,
            ),
            Self::PelagicCurrent => (
                true,
                LightingEffect::Wave,
                Some(RgbColor {
                    r: 0x38,
                    g: 0xBD,
                    b: 0xF8,
                }),
                80,
                50,
            ),
            Self::NeutralStudio => (
                true,
                LightingEffect::Static,
                Some(RgbColor {
                    r: 0xF0,
                    g: 0xF5,
                    b: 0xF3,
                }),
                80,
                50,
            ),
            Self::StealthMode => (false, LightingEffect::Off, None, 0, 0),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MixedLightingFields {
    pub effect: bool,
    pub primary_color: bool,
    pub brightness: bool,
    pub speed: bool,
}

impl MixedLightingFields {
    /// Returns `true` if any zone field diverges from zone `0`.
    #[cfg(test)]
    pub fn any(self) -> bool {
        self.effect || self.primary_color || self.brightness || self.speed
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LightingZoneView {
    pub index: u8,
    pub name: String,
    pub enabled: bool,
    pub effect: LightingEffect,
    pub supported_effects: Vec<LightingEffect>,
    pub primary_color_hex: String,
    pub secondary_color_hex: Option<String>,
    pub brightness: u8,
    pub speed: u8,
    pub supports_per_zone_color: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LightingSectionView {
    pub has_lighting: bool,
    pub enabled: bool,
    pub zones: Vec<LightingZoneView>,
    pub sleep_on_idle_supported: bool,
    pub sleep_on_idle_enabled: Option<bool>,
    pub onboard_supported: bool,
    pub footer_summary: String,
}

/// Compares all zones against zone `0` and flags fields that differ in `All Zones` mode.
pub fn has_mixed_fields(zones: &[LightingZoneView]) -> MixedLightingFields {
    let Some(anchor) = zones.first() else {
        return MixedLightingFields::default();
    };
    let mut mixed = MixedLightingFields::default();
    for zone in &zones[1..] {
        if zone.effect != anchor.effect {
            mixed.effect = true;
        }
        if zone.primary_color_hex != anchor.primary_color_hex {
            mixed.primary_color = true;
        }
        if zone.brightness != anchor.brightness {
            mixed.brightness = true;
        }
        if zone.speed != anchor.speed {
            mixed.speed = true;
        }
    }
    mixed
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirmwareRow {
    pub entity_label: String,
    pub version_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfoView {
    pub manufacturer: Option<String>,
    pub protocol_short: String,
    pub protocol_detailed: String,
    pub vid_pid: String,
    pub path: String,
    pub slot_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MouseDetailModel {
    pub id: String,
    pub name: String,
    pub header_meta: Vec<String>,
    pub battery: Option<BatteryView>,
    pub dpi: DpiSectionView,
    pub polling: PollingSectionView,
    pub lighting: LightingSectionView,
    pub has_button_mapping: bool,
    pub profile: Option<ProfileView>,
    pub onboard_slot_footer: Option<String>,
    pub firmware_footer: Option<String>,
    pub firmware_rows: Vec<FirmwareRow>,
    pub device_info: DeviceInfoView,
    pub capabilities: Vec<String>,
    pub warnings: Vec<String>,
    pub stage_footer_items: Vec<String>,
}

impl MouseDetailModel {
    /// Builds a fallback view-model from discovery metadata while `inspect` is loading or failed.
    pub fn from_summary(card: &DeviceCardModel) -> Self {
        let protocol_short = card.short_protocol_label();
        let protocol_detailed = detailed_protocol_label(&card.protocol);
        let manufacturer = non_empty_trimmed(&card.manufacturer);
        let slot_label = format_device_slot(card.slot);

        Self {
            id: card.id.clone(),
            name: card.name.clone(),
            header_meta: vec!["Mouse".to_owned(), protocol_short.clone()],
            battery: None,
            dpi: DpiSectionView::default(),
            polling: PollingSectionView::default(),
            lighting: LightingSectionView::default(),
            has_button_mapping: false,
            profile: None,
            onboard_slot_footer: None,
            firmware_footer: None,
            firmware_rows: vec![],
            device_info: DeviceInfoView {
                manufacturer,
                protocol_short: protocol_short.clone(),
                protocol_detailed,
                vid_pid: card.vid_pid_label(),
                path: card.path.clone(),
                slot_label,
            },
            capabilities: vec![],
            warnings: vec![],
            stage_footer_items: vec![format!("Protocol: {protocol_short}")],
        }
    }

    /// Builds a complete view-model from a [`DeviceInspection`].
    pub fn from_inspection(inspection: &DeviceInspection) -> Self {
        let (id, manufacturer_raw, model_raw, vendor_id, product_id, protocol, path, slot) =
            match &inspection.device {
                InspectedDevice::Hid(dev) => (
                    &dev.id,
                    &dev.manufacturer,
                    &dev.model,
                    dev.vendor_id,
                    dev.product_id,
                    &dev.protocol,
                    &dev.path,
                    dev.slot,
                ),
                InspectedDevice::NonHid(dev) => (
                    &dev.id,
                    &dev.manufacturer,
                    &dev.model,
                    dev.vendor_id,
                    dev.product_id,
                    &dev.protocol,
                    &dev.path,
                    None,
                ),
            };

        let name = resolve_display_name(model_raw, manufacturer_raw);
        let protocol_short = short_protocol_label(protocol);
        let protocol_detailed = detailed_protocol_label(protocol);
        let battery = inspection.telemetry.battery.as_ref().map(build_battery);
        let dpi = build_dpi_section(inspection.telemetry.dpi.as_ref(), &inspection.capabilities);
        let polling = build_polling_section(
            inspection.telemetry.polling_rate_hz,
            &inspection.capabilities,
        );
        let lighting = build_lighting_section(
            inspection.telemetry.lighting.as_ref(),
            &inspection.capabilities,
        );
        let has_onboard_profiles = inspection
            .capabilities
            .iter()
            .any(|cap| matches!(cap, DeviceCapability::OnboardProfiles { .. }));
        let slot_count = inspection.capabilities.iter().find_map(|cap| match cap {
            DeviceCapability::OnboardProfiles { slot_count } => *slot_count,
            _ => None,
        });
        let profile = inspection
            .telemetry
            .profile
            .as_ref()
            .and_then(|summary| build_profile(summary, slot_count, has_onboard_profiles));
        let onboard_slot_footer = inspection
            .telemetry
            .profile
            .as_ref()
            .and_then(|summary| summary.active_slot)
            .map(|active| match slot_count {
                Some(total) => format!("Profile {active}/{total}"),
                None => format!("Profile {active}"),
            });

        let (firmware_footer, firmware_rows) = inspection
            .telemetry
            .firmware
            .as_ref()
            .map(|fw| build_firmware(&fw.components))
            .unwrap_or_else(|| (None, vec![]));

        let capabilities = inspection
            .capabilities
            .iter()
            .map(format_capability)
            .collect();
        let has_button_mapping = inspection
            .capabilities
            .iter()
            .any(|cap| matches!(cap, DeviceCapability::ButtonMapping));
        let warnings = inspection.warnings.iter().map(format_warning).collect();

        let stage_footer_items = build_stage_footer(
            dpi.current,
            polling.current_hz,
            inspection.telemetry.profile.as_ref(),
            profile.as_ref().and_then(|p| p.slot_count),
            &lighting,
            &protocol_short,
        );

        Self {
            id: id.clone(),
            name,
            header_meta: vec!["Mouse".to_owned(), protocol_short.clone()],
            battery,
            dpi,
            polling,
            lighting,
            has_button_mapping,
            profile,
            onboard_slot_footer,
            firmware_footer,
            firmware_rows,
            device_info: DeviceInfoView {
                manufacturer: non_empty_trimmed(manufacturer_raw),
                protocol_short,
                protocol_detailed,
                vid_pid: format!("0x{vendor_id:04x}:0x{product_id:04x}"),
                path: path.clone(),
                slot_label: format_device_slot(slot),
            },
            capabilities,
            warnings,
            stage_footer_items,
        }
    }
}

fn non_empty_trimmed(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn format_device_slot(slot: Option<u8>) -> Option<String> {
    match slot {
        Some(s) if s != 0xFF => Some(format!("Slot {s}")),
        _ => None,
    }
}

fn detailed_protocol_label(protocol: &DeviceProtocol) -> String {
    match protocol {
        DeviceProtocol::Vendor { name, version } => version.clone().unwrap_or_else(|| name.clone()),
        _ => short_protocol_label(protocol),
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
        BatteryChargeState::Discharging => "Discharging".to_owned(),
        BatteryChargeState::Charging => "Charging".to_owned(),
        BatteryChargeState::SlowCharging => "Slow charging".to_owned(),
        BatteryChargeState::Full => "Full".to_owned(),
        BatteryChargeState::AlmostFull => "Almost full".to_owned(),
        BatteryChargeState::Error => "Error".to_owned(),
        BatteryChargeState::Unknown(code) => format!("Unknown ({code})"),
    }
}

fn battery_severity(status: &BatteryStatus) -> BatterySeverity {
    if matches!(status.charging_state, BatteryChargeState::Error) {
        return BatterySeverity::Err;
    }
    if matches!(
        status.charging_state,
        BatteryChargeState::Charging | BatteryChargeState::SlowCharging | BatteryChargeState::Full
    ) {
        return BatterySeverity::Ok;
    }
    if matches!(status.level, Some(BatteryLevel::Critical)) {
        return BatterySeverity::Err;
    }
    if matches!(status.level, Some(BatteryLevel::Low))
        || status.percentage.is_some_and(|pct| pct <= 20)
    {
        return BatterySeverity::Warn;
    }
    BatterySeverity::Ok
}

fn build_battery(status: &BatteryStatus) -> BatteryView {
    let charge = format_charging_state(status.charging_state);
    let short_label = match (status.percentage, status.level) {
        (Some(pct), _) => format!("{pct}%"),
        (None, Some(level)) => format_battery_level(level).to_owned(),
        (None, None) => charge.clone(),
    };
    let detail_label = match (status.percentage, status.level) {
        (Some(pct), _) => format!("{pct}% · {charge}"),
        (None, Some(level)) => format!("{} · {charge}", format_battery_level(level)),
        (None, None) => charge,
    };

    BatteryView {
        short_label,
        detail_label,
        level_label: status.level.map(|lvl| format_battery_level(lvl).to_owned()),
        severity: battery_severity(status),
    }
}

fn build_dpi_section(
    telemetry: Option<&hidra_core::capabilities::DpiTelemetry>,
    capabilities: &[DeviceCapability],
) -> DpiSectionView {
    let current = telemetry.map(|d| d.current);
    let default = telemetry.and_then(|d| d.default);
    let stages = telemetry
        .and_then(|d| d.stages.as_ref())
        .map(DpiStagesView::from_config);

    let dpi_cap = capabilities.iter().find_map(|cap| match cap {
        DeviceCapability::Dpi {
            min,
            max,
            step,
            presets,
        } => Some((*min, *max, *step, presets.as_slice())),
        _ => None,
    });

    let Some((min, max, step, presets_slice)) = dpi_cap else {
        return DpiSectionView {
            current,
            default,
            range: None,
            presets: vec![],
            subtitle: None,
            editable: false,
            stages,
        };
    };

    let range = match (min, max) {
        (Some(lo), Some(hi)) => {
            let fill_ratio = match current {
                Some(cur) if hi > lo => ((f32::from(cur) - f32::from(lo))
                    / (f32::from(hi) - f32::from(lo)))
                .clamp(0.0, 1.0),
                _ => 0.0,
            };
            Some(DpiRangeView {
                min: lo,
                max: hi,
                step,
                fill_ratio,
            })
        }
        _ => None,
    };

    let presets: Vec<DpiPresetItem> = presets_slice
        .iter()
        .map(|&dpi| DpiPresetItem {
            dpi,
            is_active: current == Some(dpi),
        })
        .collect();

    let subtitle = match (min, max, step, presets.is_empty()) {
        (Some(lo), Some(hi), Some(st), _) => Some(format!("Range {lo}–{hi} DPI · Step {st}")),
        (Some(lo), Some(hi), None, _) => Some(format!("Range {lo}–{hi} DPI")),
        (_, _, _, false) => Some("Supported hardware presets".to_owned()),
        _ => None,
    };

    DpiSectionView {
        current,
        default,
        range,
        presets,
        subtitle,
        editable: true,
        stages,
    }
}

fn build_polling_section(
    current_hz: Option<u16>,
    capabilities: &[DeviceCapability],
) -> PollingSectionView {
    let supported: Vec<PollingRateItem> = capabilities
        .iter()
        .find_map(|cap| match cap {
            DeviceCapability::PollingRate { supported_hz } => Some(supported_hz.as_slice()),
            _ => None,
        })
        .unwrap_or(&[])
        .iter()
        .map(|&hz| PollingRateItem {
            hz,
            is_active: current_hz == Some(hz),
        })
        .collect();

    let editable = !supported.is_empty();
    PollingSectionView {
        current_hz,
        supported,
        editable,
    }
}

fn build_lighting_section(
    telemetry: Option<&LightingTelemetry>,
    capabilities: &[DeviceCapability],
) -> LightingSectionView {
    let has_cap = capabilities
        .iter()
        .any(|cap| matches!(cap, DeviceCapability::Lighting));
    if !has_cap {
        return LightingSectionView::default();
    }
    let Some(lighting) = telemetry else {
        return LightingSectionView {
            has_lighting: true,
            footer_summary: "RGB: Off".to_owned(),
            ..LightingSectionView::default()
        };
    };

    let zones: Vec<LightingZoneView> = lighting
        .zones
        .iter()
        .map(|info| {
            let state = lighting.states.iter().find(|s| s.index == info.index);
            let enabled = state.is_some_and(|s| s.enabled);
            let effect = state.map(|s| s.effect).unwrap_or(LightingEffect::Off);
            let primary_color_hex = state
                .and_then(|s| s.primary_color)
                .map(RgbColor::to_hex)
                .unwrap_or_else(|| "#10B981".to_owned());
            let secondary_color_hex = state.and_then(|s| s.secondary_color).map(RgbColor::to_hex);
            let brightness = state.and_then(|s| s.brightness).unwrap_or(80);
            let speed = state.and_then(|s| s.speed).unwrap_or(50);

            LightingZoneView {
                index: info.index,
                name: info.name.clone(),
                enabled,
                effect,
                supported_effects: info.supported_effects.clone(),
                primary_color_hex,
                secondary_color_hex,
                brightness,
                speed,
                supports_per_zone_color: info.supports_per_zone_color,
            }
        })
        .collect();

    let footer_summary = if lighting.enabled {
        if let Some(anchor) = zones.iter().find(|z| z.enabled).or_else(|| zones.first()) {
            format!("RGB: {} ({}%)", anchor.primary_color_hex, anchor.brightness)
        } else {
            "RGB: On".to_owned()
        }
    } else {
        "RGB: Off".to_owned()
    };

    LightingSectionView {
        has_lighting: true,
        enabled: lighting.enabled,
        zones,
        sleep_on_idle_supported: lighting.sleep_on_idle_supported,
        sleep_on_idle_enabled: lighting.sleep_on_idle_enabled,
        onboard_supported: lighting.onboard_supported,
        footer_summary,
    }
}

fn format_profile_mode(mode: ProfileMode) -> String {
    match mode {
        ProfileMode::Onboard => "Onboard".to_owned(),
        ProfileMode::Host => "Host".to_owned(),
        ProfileMode::Unknown(code) => format!("Unknown ({code})"),
    }
}

fn build_profile(
    summary: &ProfileSummary,
    slot_count: Option<u8>,
    has_onboard_profiles: bool,
) -> Option<ProfileView> {
    let slot_label = summary.active_slot.map(|active| match slot_count {
        Some(total) => format!("Profile {active} / {total}"),
        None => format!("Profile {active}"),
    });
    let name = summary.name.as_deref().and_then(non_empty_trimmed);
    let mode_label = summary.mode.map(format_profile_mode);

    if slot_label.is_none() && name.is_none() && mode_label.is_none() {
        return None;
    }

    let supports_profile_mode = has_onboard_profiles
        && matches!(summary.mode, Some(ProfileMode::Onboard | ProfileMode::Host));

    Some(ProfileView {
        active_slot: summary.active_slot,
        slot_count,
        slot_label,
        name,
        mode_label,
        current_mode: summary.mode,
        supports_profile_mode,
        supports_onboard_save: has_onboard_profiles,
    })
}

fn format_firmware_entity(entity_type: FirmwareEntityType) -> String {
    match entity_type {
        FirmwareEntityType::Main => "Main".to_owned(),
        FirmwareEntityType::Bootloader => "Bootloader".to_owned(),
        FirmwareEntityType::Hardware => "Hardware".to_owned(),
        FirmwareEntityType::Touchpad => "Touchpad".to_owned(),
        FirmwareEntityType::OpticalSensor => "Optical Sensor".to_owned(),
        FirmwareEntityType::SoftDevice => "SoftDevice".to_owned(),
        FirmwareEntityType::RfCompanion => "RF Companion".to_owned(),
        FirmwareEntityType::Other(code) => format!("Other ({code})"),
    }
}

fn build_firmware(components: &[FirmwareComponent]) -> (Option<String>, Vec<FirmwareRow>) {
    let primary_version = components
        .iter()
        .find(|c| c.entity_type == FirmwareEntityType::Main)
        .or_else(|| components.first())
        .map(|c| c.version.clone());

    let rows = components
        .iter()
        .map(|c| {
            let version_label = match c.prefix.as_deref().and_then(non_empty_trimmed) {
                Some(prefix) => format!("{prefix} {}", c.version),
                None => c.version.clone(),
            };
            FirmwareRow {
                entity_label: format_firmware_entity(c.entity_type),
                version_label,
            }
        })
        .collect();

    (primary_version, rows)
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
        DeviceCapability::Battery => "Battery".to_owned(),
        DeviceCapability::Firmware => "Firmware".to_owned(),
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
                    format!("DPI ({lo}–{hi}, step {step})")
                } else {
                    format!("DPI ({lo}–{hi})")
                }
            } else if let Some(lo) = min {
                format!("DPI (min {lo})")
            } else if let Some(hi) = max {
                format!("DPI (max {hi})")
            } else {
                "DPI".to_owned()
            }
        }
        DeviceCapability::PollingRate { supported_hz } => {
            if supported_hz.is_empty() {
                "Polling Rate".to_owned()
            } else {
                format!("Polling Rate ({} Hz)", format_u16_list(supported_hz))
            }
        }
        DeviceCapability::OnboardProfiles { slot_count } => match slot_count {
            Some(count) => format!("Onboard Profiles ({count})"),
            None => "Onboard Profiles".to_owned(),
        },
        DeviceCapability::ButtonMapping => "Button Mapping".to_owned(),
        DeviceCapability::Lighting => "Lighting".to_owned(),
        DeviceCapability::StickConfig => "Stick Configuration".to_owned(),
        DeviceCapability::TriggerConfig => "Trigger Configuration".to_owned(),
        DeviceCapability::RumbleConfig => "Rumble Configuration".to_owned(),
        DeviceCapability::GyroConfig => "Gyro Configuration".to_owned(),
        DeviceCapability::Macros => "Macros".to_owned(),
    }
}

fn format_warning(warning: &ProbeWarning) -> String {
    match warning {
        ProbeWarning::PermissionDenied => "Permission denied when querying device".to_owned(),
        ProbeWarning::NoRespondingDevices => "No responding device".to_owned(),
        ProbeWarning::ProbeTimeout => "Device probe timed out".to_owned(),
        ProbeWarning::ProtocolError(msg) => format!("Protocol error: {msg}"),
    }
}

fn build_stage_footer(
    dpi_current: Option<u16>,
    polling_hz: Option<u16>,
    profile: Option<&ProfileSummary>,
    slot_count: Option<u8>,
    lighting: &LightingSectionView,
    protocol_short: &str,
) -> Vec<String> {
    let mut items = Vec::new();
    if let Some(dpi) = dpi_current {
        items.push(format!("Active DPI: {dpi}"));
    }
    if let Some(hz) = polling_hz {
        items.push(format!("Polling: {hz} Hz"));
    }
    if let Some(summary) = profile {
        if let Some(slot) = summary.active_slot {
            let label = match slot_count {
                Some(total) => format!("Profile: {slot}/{total}"),
                None => format!("Profile: {slot}"),
            };
            items.push(label);
        } else if let Some(mode) = summary.mode {
            items.push(format!("Profile: {}", format_profile_mode(mode)));
        }
    }
    if lighting.has_lighting && !lighting.footer_summary.is_empty() {
        items.push(lighting.footer_summary.clone());
    }
    if items.is_empty() {
        items.push(format!("Protocol: {protocol_short}"));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::HardwarePhoto;
    use crate::model::{DeviceCardModel, DeviceMediaKind};
    use hidra_core::capabilities::{
        BatteryChargeState, BatteryLevel, BatteryStatus, DeviceCapability, DeviceInspection,
        DeviceTelemetry, DpiTelemetry, FirmwareComponent, FirmwareEntityType, FirmwareInfo,
        InspectedDevice, ProfileMode, ProfileSummary,
    };
    use hidra_core::model::{DeviceProtocol, DeviceType, HidDevice, ProbeWarning};
    use rstest::rstest;

    fn sample_hid_mouse(slot: Option<u8>, protocol: DeviceProtocol) -> HidDevice {
        HidDevice {
            id: "dev:mouse-1".to_owned(),
            manufacturer: "Acme".to_owned(),
            model: "Aero Pro Wireless".to_owned(),
            vendor_id: 0x1234,
            product_id: 0x5678,
            protocol,
            device_type: Some(DeviceType::Mouse),
            slot,
            path: "/dev/hidraw2".to_owned(),
            warning: None,
            configurable: false,
        }
    }

    #[test]
    fn test_from_inspection_full_mouse_populates_all_sections() {
        let inspection = DeviceInspection {
            device: InspectedDevice::Hid(sample_hid_mouse(
                Some(1),
                DeviceProtocol::Vendor {
                    name: "VendorProto".to_owned(),
                    version: Some("VendorProto 4.5".to_owned()),
                },
            )),
            capabilities: vec![
                DeviceCapability::Battery,
                DeviceCapability::Firmware,
                DeviceCapability::Dpi {
                    min: Some(100),
                    max: Some(25600),
                    step: Some(50),
                    presets: vec![400, 800, 1600, 3200],
                },
                DeviceCapability::PollingRate {
                    supported_hz: vec![125, 250, 500, 1000],
                },
                DeviceCapability::OnboardProfiles {
                    slot_count: Some(4),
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
                    components: vec![
                        FirmwareComponent {
                            entity_type: FirmwareEntityType::Bootloader,
                            prefix: Some("BOT".to_owned()),
                            version: "1.0.0".to_owned(),
                        },
                        FirmwareComponent {
                            entity_type: FirmwareEntityType::Main,
                            prefix: Some("MPK".to_owned()),
                            version: "24.1.15".to_owned(),
                        },
                        FirmwareComponent {
                            entity_type: FirmwareEntityType::OpticalSensor,
                            prefix: None,
                            version: "1.0.2".to_owned(),
                        },
                    ],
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
            warnings: vec![],
        };

        let model = MouseDetailModel::from_inspection(&inspection);

        assert_eq!(model.id, "dev:mouse-1");
        assert_eq!(model.name, "Aero Pro Wireless");
        assert_eq!(model.header_meta, vec!["Mouse", "VendorProto"]);

        let battery = model.battery.expect("battery should be populated");
        assert_eq!(battery.short_label, "84%");
        assert_eq!(battery.detail_label, "84% · Discharging");
        assert_eq!(battery.level_label.as_deref(), Some("Good"));
        assert_eq!(battery.severity, BatterySeverity::Ok);

        assert!(model.dpi.editable);
        assert_eq!(model.dpi.current, Some(1600));
        assert!(!model.dpi.supports_slider());
        assert_eq!(model.dpi.default, Some(800));
        let range = model.dpi.range.expect("DPI range should be populated");
        assert_eq!(range.min, 100);
        assert_eq!(range.max, 25600);
        assert_eq!(range.step, Some(50));
        let expected_ratio = (1600.0 - 100.0) / (25600.0 - 100.0);
        assert!((range.fill_ratio - expected_ratio).abs() < 1e-5);
        assert_eq!(
            model.dpi.presets,
            vec![
                DpiPresetItem {
                    dpi: 400,
                    is_active: false
                },
                DpiPresetItem {
                    dpi: 800,
                    is_active: false
                },
                DpiPresetItem {
                    dpi: 1600,
                    is_active: true
                },
                DpiPresetItem {
                    dpi: 3200,
                    is_active: false
                },
            ]
        );

        assert!(model.polling.editable);
        assert_eq!(model.polling.current_hz, Some(1000));
        assert_eq!(
            model.polling.supported,
            vec![
                PollingRateItem {
                    hz: 125,
                    is_active: false
                },
                PollingRateItem {
                    hz: 250,
                    is_active: false
                },
                PollingRateItem {
                    hz: 500,
                    is_active: false
                },
                PollingRateItem {
                    hz: 1000,
                    is_active: true
                },
            ]
        );

        let profile = model.profile.expect("profile should be populated");
        assert_eq!(profile.slot_label.as_deref(), Some("Profile 1 / 4"));
        assert_eq!(profile.name.as_deref(), Some("Default"));
        assert_eq!(profile.mode_label.as_deref(), Some("Onboard"));
        assert_eq!(profile.current_mode, Some(ProfileMode::Onboard));
        assert!(profile.supports_profile_mode);
        assert!(profile.supports_onboard_save);
        assert_eq!(profile.active_slot, Some(1));
        assert_eq!(model.onboard_slot_footer.as_deref(), Some("Profile 1/4"));

        assert_eq!(model.firmware_footer.as_deref(), Some("24.1.15"));
        assert_eq!(model.firmware_rows.len(), 3);
        assert_eq!(model.firmware_rows[1].entity_label, "Main");
        assert_eq!(model.firmware_rows[1].version_label, "MPK 24.1.15");

        assert_eq!(model.device_info.manufacturer.as_deref(), Some("Acme"));
        assert_eq!(model.device_info.protocol_short, "VendorProto");
        assert_eq!(model.device_info.protocol_detailed, "VendorProto 4.5");
        assert_eq!(model.device_info.vid_pid, "0x1234:0x5678");
        assert_eq!(model.device_info.path, "/dev/hidraw2");
        assert_eq!(model.device_info.slot_label.as_deref(), Some("Slot 1"));

        assert_eq!(model.capabilities.len(), 6);
        assert!(model.warnings.is_empty());
        assert_eq!(
            model.stage_footer_items,
            vec!["Active DPI: 1600", "Polling: 1000 Hz", "Profile: 1/4",]
        );
    }

    #[test]
    fn test_from_inspection_generic_mouse_handles_missing_telemetry() {
        let inspection = DeviceInspection {
            device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
            capabilities: vec![],
            telemetry: DeviceTelemetry::default(),
            warnings: vec![ProbeWarning::PermissionDenied],
        };

        let model = MouseDetailModel::from_inspection(&inspection);

        assert!(model.battery.is_none());
        assert!(!model.dpi.editable);
        assert_eq!(model.dpi.current, None);
        assert_eq!(model.dpi.default, None);
        assert!(model.dpi.range.is_none());
        assert!(model.dpi.presets.is_empty());
        assert!(!model.polling.editable);
        assert_eq!(model.polling.current_hz, None);
        assert!(model.polling.supported.is_empty());
        assert!(model.profile.is_none());
        assert!(model.onboard_slot_footer.is_none());
        assert!(model.firmware_footer.is_none());
        assert!(model.firmware_rows.is_empty());
        assert!(model.capabilities.is_empty());
        assert_eq!(model.warnings.len(), 1);
        assert_eq!(model.stage_footer_items, vec!["Protocol: USB/HID"]);
    }

    #[rstest]
    #[case(50, 100, 25600, 0.0)]
    #[case(30000, 100, 25600, 1.0)]
    #[case(800, 800, 800, 0.0)]
    #[case(800, 1600, 800, 0.0)]
    fn test_dpi_range_clamps_out_of_bounds_and_handles_degenerate_bounds(
        #[case] current: u16,
        #[case] min: u16,
        #[case] max: u16,
        #[case] expected_ratio: f32,
    ) {
        let inspection = DeviceInspection {
            device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
            capabilities: vec![DeviceCapability::Dpi {
                min: Some(min),
                max: Some(max),
                step: None,
                presets: vec![],
            }],
            telemetry: DeviceTelemetry {
                dpi: Some(DpiTelemetry {
                    current,
                    default: None,
                    stages: None,
                }),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        };

        let model = MouseDetailModel::from_inspection(&inspection);
        let range = model.dpi.range.as_ref().expect("range should exist");
        assert!(!range.fill_ratio.is_nan());
        assert!((range.fill_ratio - expected_ratio).abs() < 1e-5);
        assert_eq!(model.dpi.supports_slider(), max > min);
    }

    #[test]
    fn test_slot_ff_omitted_and_firmware_falls_back_to_first_component() {
        let inspection = DeviceInspection {
            device: InspectedDevice::Hid(sample_hid_mouse(Some(0xFF), DeviceProtocol::UsbHid)),
            capabilities: vec![DeviceCapability::Firmware],
            telemetry: DeviceTelemetry {
                firmware: Some(FirmwareInfo {
                    components: vec![FirmwareComponent {
                        entity_type: FirmwareEntityType::OpticalSensor,
                        prefix: None,
                        version: "2.3.4".to_owned(),
                    }],
                }),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        };

        let model = MouseDetailModel::from_inspection(&inspection);
        assert_eq!(model.device_info.slot_label, None);
        assert_eq!(model.firmware_footer.as_deref(), Some("2.3.4"));
    }

    #[rstest]
    #[case(
        Some(84),
        Some(BatteryLevel::Good),
        BatteryChargeState::Discharging,
        BatterySeverity::Ok
    )]
    #[case(Some(20), None, BatteryChargeState::Discharging, BatterySeverity::Warn)]
    #[case(
        Some(50),
        Some(BatteryLevel::Low),
        BatteryChargeState::Discharging,
        BatterySeverity::Warn
    )]
    #[case(
        Some(10),
        Some(BatteryLevel::Critical),
        BatteryChargeState::Discharging,
        BatterySeverity::Err
    )]
    #[case(
        Some(80),
        Some(BatteryLevel::Good),
        BatteryChargeState::Error,
        BatterySeverity::Err
    )]
    #[case(
        Some(15),
        Some(BatteryLevel::Low),
        BatteryChargeState::Charging,
        BatterySeverity::Ok
    )]
    fn test_battery_severity_mapping(
        #[case] percentage: Option<u8>,
        #[case] level: Option<BatteryLevel>,
        #[case] charging_state: BatteryChargeState,
        #[case] expected: BatterySeverity,
    ) {
        let inspection = DeviceInspection {
            device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
            capabilities: vec![DeviceCapability::Battery],
            telemetry: DeviceTelemetry {
                battery: Some(BatteryStatus {
                    percentage,
                    level,
                    charging_state,
                }),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        };

        let model = MouseDetailModel::from_inspection(&inspection);
        assert_eq!(model.battery.unwrap().severity, expected);
    }

    #[test]
    fn test_from_summary_populates_fallback_metadata() {
        let card = DeviceCardModel {
            id: "dev:1".to_owned(),
            name: "Aero Mouse".to_owned(),
            manufacturer: "Acme".to_owned(),
            vendor_id: 0x1234,
            product_id: 0x0001,
            protocol: DeviceProtocol::UsbHid,
            device_type: Some(DeviceType::Mouse),
            slot: None,
            path: "/dev/hidraw0".to_owned(),
            media_kind: DeviceMediaKind::Photo(HardwarePhoto::Mouse),
            configurable: false,
        };

        let model = MouseDetailModel::from_summary(&card);
        assert_eq!(model.id, "dev:1");
        assert_eq!(model.name, "Aero Mouse");
        assert_eq!(model.header_meta, vec!["Mouse", "USB/HID"]);
        assert_eq!(model.device_info.vid_pid, "0x1234:0x0001");
        assert_eq!(model.device_info.path, "/dev/hidraw0");
        assert!(model.battery.is_none());
        assert!(!model.dpi.editable);
        assert_eq!(model.dpi.current, None);
        assert!(model.firmware_rows.is_empty());
    }

    #[test]
    fn test_profile_mode_not_editable_when_unknown_or_missing() {
        let unknown_mode = DeviceInspection {
            device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
            capabilities: vec![DeviceCapability::OnboardProfiles {
                slot_count: Some(2),
            }],
            telemetry: DeviceTelemetry {
                profile: Some(ProfileSummary {
                    active_slot: Some(1),
                    name: None,
                    mode: Some(ProfileMode::Unknown(9)),
                }),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        };
        let model = MouseDetailModel::from_inspection(&unknown_mode);
        let profile = model.profile.expect("profile should exist");
        assert_eq!(profile.current_mode, Some(ProfileMode::Unknown(9)));
        assert!(!profile.supports_profile_mode);

        let missing_mode = DeviceInspection {
            device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
            capabilities: vec![DeviceCapability::OnboardProfiles {
                slot_count: Some(2),
            }],
            telemetry: DeviceTelemetry {
                profile: Some(ProfileSummary {
                    active_slot: Some(1),
                    name: None,
                    mode: None,
                }),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        };
        let model = MouseDetailModel::from_inspection(&missing_mode);
        let profile = model.profile.expect("profile should exist");
        assert_eq!(profile.current_mode, None);
        assert!(!profile.supports_profile_mode);

        let no_capability = DeviceInspection {
            device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
            capabilities: vec![],
            telemetry: DeviceTelemetry {
                profile: Some(ProfileSummary {
                    active_slot: Some(1),
                    name: None,
                    mode: Some(ProfileMode::Onboard),
                }),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        };
        let model = MouseDetailModel::from_inspection(&no_capability);
        let profile = model.profile.expect("profile should exist");
        assert_eq!(profile.current_mode, Some(ProfileMode::Onboard));
        assert!(!profile.supports_profile_mode);
    }

    #[test]
    fn test_from_inspection_populates_dpi_stages_and_fallback_when_none() {
        use hidra_core::capabilities::DpiStageConfig;

        let stages_cfg = DpiStageConfig {
            slots: vec![Some(400), Some(800), Some(1600), Some(3200), None],
            default_index: 0,
            switched_index: Some(2),
            has_cycle_control: true,
            has_shift_control: true,
        };

        let with_stages = DeviceInspection {
            device: InspectedDevice::Hid(sample_hid_mouse(Some(1), DeviceProtocol::UsbHid)),
            capabilities: vec![DeviceCapability::Dpi {
                min: Some(100),
                max: Some(25600),
                step: Some(50),
                presets: vec![],
            }],
            telemetry: DeviceTelemetry {
                dpi: Some(DpiTelemetry {
                    current: 800,
                    default: Some(400),
                    stages: Some(stages_cfg),
                }),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        };

        let model = MouseDetailModel::from_inspection(&with_stages);
        let stages = model
            .dpi
            .stages
            .as_ref()
            .expect("stages view should be populated");
        assert_eq!(stages.default_index, 0);
        assert_eq!(stages.switched_index, Some(2));
        assert!(stages.has_cycle_control);
        assert!(stages.has_shift_control);
        assert!(stages.show_shift_control());
        assert_eq!(stages.slots.len(), 5);
        assert_eq!(stages.slots[0].label, "1: 400★");
        assert_eq!(stages.slots[1].label, "2: 800");
        assert_eq!(stages.slots[2].label, "3: 1600◆");
        assert_eq!(stages.slots[3].label, "4: 3200");
        assert_eq!(stages.slots[4].label, "5: Off");

        // Guard checks: cannot disable default (0), shift (2), or disabled (4).
        assert!(!stages.can_disable_slot(0));
        assert!(!stages.slots[0].can_disable);
        assert!(stages.can_disable_slot(1));
        assert!(stages.slots[1].can_disable);
        assert!(!stages.can_disable_slot(2));
        assert!(!stages.slots[2].can_disable);
        assert!(stages.can_disable_slot(3));
        assert!(stages.slots[3].can_disable);
        assert!(!stages.can_disable_slot(4));
        assert!(!stages.slots[4].can_disable);

        // Single active slot cannot be disabled either.
        let single_active = DpiStagesView::from_config(&DpiStageConfig {
            slots: vec![Some(800), None],
            default_index: 0,
            switched_index: None,
            has_cycle_control: false,
            has_shift_control: false,
        });
        assert!(!single_active.can_disable_slot(0));
        assert!(!single_active.show_shift_control());

        // Fallback when stages is None.
        let without_stages = DeviceInspection {
            device: InspectedDevice::Hid(sample_hid_mouse(Some(1), DeviceProtocol::UsbHid)),
            capabilities: vec![DeviceCapability::Dpi {
                min: Some(100),
                max: Some(25600),
                step: Some(50),
                presets: vec![],
            }],
            telemetry: DeviceTelemetry {
                dpi: Some(DpiTelemetry {
                    current: 800,
                    default: Some(400),
                    stages: None,
                }),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        };
        let fallback_model = MouseDetailModel::from_inspection(&without_stages);
        assert!(fallback_model.dpi.stages.is_none());
    }

    #[test]
    fn test_from_inspection_lighting_absent_and_present() {
        use hidra_core::capabilities::{
            LightingEffect, LightingTelemetry, LightingZoneInfo, LightingZoneState, RgbColor,
        };

        let without_lighting = DeviceInspection {
            device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
            capabilities: vec![],
            telemetry: DeviceTelemetry::default(),
            warnings: vec![],
        };
        let model_without = MouseDetailModel::from_inspection(&without_lighting);
        assert!(!model_without.lighting.has_lighting);
        assert!(!model_without.lighting.enabled);
        assert!(model_without.lighting.zones.is_empty());

        let with_lighting = DeviceInspection {
            device: InspectedDevice::Hid(sample_hid_mouse(None, DeviceProtocol::UsbHid)),
            capabilities: vec![DeviceCapability::Lighting],
            telemetry: DeviceTelemetry {
                lighting: Some(LightingTelemetry {
                    enabled: true,
                    zones: vec![LightingZoneInfo {
                        index: 0,
                        name: "Zone 1".to_owned(),
                        supported_effects: vec![
                            LightingEffect::Off,
                            LightingEffect::Static,
                            LightingEffect::Breathing,
                        ],
                        supports_per_zone_color: true,
                    }],
                    states: vec![LightingZoneState {
                        index: 0,
                        enabled: true,
                        effect: LightingEffect::Static,
                        primary_color: Some(RgbColor {
                            r: 0x10,
                            g: 0xB9,
                            b: 0x81,
                        }),
                        secondary_color: None,
                        brightness: Some(80),
                        speed: Some(50),
                    }],
                    sleep_on_idle_supported: true,
                    sleep_on_idle_enabled: Some(true),
                    onboard_supported: false,
                }),
                ..DeviceTelemetry::default()
            },
            warnings: vec![],
        };

        let model_with = MouseDetailModel::from_inspection(&with_lighting);
        assert!(model_with.lighting.has_lighting);
        assert!(model_with.lighting.enabled);
        assert!(model_with.lighting.sleep_on_idle_supported);
        assert_eq!(model_with.lighting.sleep_on_idle_enabled, Some(true));
        assert!(!model_with.lighting.onboard_supported);
        assert_eq!(model_with.lighting.zones.len(), 1);
        assert_eq!(model_with.lighting.zones[0].primary_color_hex, "#10B981");
        assert_eq!(model_with.lighting.zones[0].brightness, 80);
        assert_eq!(model_with.lighting.zones[0].speed, 50);
        assert_eq!(model_with.lighting.footer_summary, "RGB: #10B981 (80%)");
        assert!(
            model_with
                .stage_footer_items
                .contains(&"RGB: #10B981 (80%)".to_owned())
        );

        let mut off_lighting = with_lighting;
        let telemetry = off_lighting.telemetry.lighting.as_mut().unwrap();
        telemetry.enabled = false;
        telemetry.states[0].enabled = false;
        telemetry.states[0].effect = LightingEffect::Off;

        let model_off = MouseDetailModel::from_inspection(&off_lighting);
        assert!(model_off.lighting.has_lighting);
        assert!(!model_off.lighting.enabled);
        assert_eq!(model_off.lighting.footer_summary, "RGB: Off");
        assert!(
            model_off
                .stage_footer_items
                .contains(&"RGB: Off".to_owned())
        );
    }

    #[test]
    fn test_has_mixed_fields_detects_differences_anchored_on_zone_zero() {
        use hidra_core::capabilities::LightingEffect;

        let zone0 = LightingZoneView {
            index: 0,
            name: "Zone 1".to_owned(),
            enabled: true,
            effect: LightingEffect::Static,
            supported_effects: vec![LightingEffect::Off, LightingEffect::Static],
            primary_color_hex: "#10B981".to_owned(),
            secondary_color_hex: None,
            brightness: 80,
            speed: 50,
            supports_per_zone_color: true,
        };

        // Single zone or identical zones -> nothing mixed.
        assert_eq!(
            has_mixed_fields(std::slice::from_ref(&zone0)),
            MixedLightingFields::default()
        );
        let mut zone1_same = zone0.clone();
        zone1_same.index = 1;
        zone1_same.name = "Zone 2".to_owned();
        assert_eq!(
            has_mixed_fields(&[zone0.clone(), zone1_same]),
            MixedLightingFields::default()
        );

        // Differing effect, color, brightness, and speed.
        let mut zone1_diff = zone0.clone();
        zone1_diff.index = 1;
        zone1_diff.name = "Zone 2".to_owned();
        zone1_diff.effect = LightingEffect::Breathing;
        zone1_diff.primary_color_hex = "#38BDF8".to_owned();
        zone1_diff.brightness = 40;
        zone1_diff.speed = 75;

        let mixed = has_mixed_fields(&[zone0, zone1_diff]);
        assert!(mixed.effect);
        assert!(mixed.primary_color);
        assert!(mixed.brightness);
        assert!(mixed.speed);
        assert!(mixed.any());
    }

    fn make_button(
        cid: u16,
        name: Option<&str>,
        remappable: bool,
        group: u8,
        group_mask: u8,
        remapped_to: Option<u16>,
    ) -> ButtonInfo {
        ButtonInfo {
            cid,
            name: name.map(str::to_owned),
            task_id: None,
            remappable,
            group,
            group_mask,
            reporting_flags: 0,
            remapped_to,
        }
    }

    #[test]
    fn classify_buttons_splits_hotspots_and_extras_without_collisions() {
        let buttons = vec![
            make_button(0x0050, Some("left-click"), false, 1, 0x01, None),
            make_button(0x0051, Some("right-click"), false, 1, 0x01, None),
            make_button(0x0052, Some("middle-click"), true, 2, 0x06, None),
            make_button(0x0053, Some("back"), true, 2, 0x06, None),
            make_button(0x0056, Some("forward"), true, 2, 0x06, None),
            make_button(0x00FD, Some("dpi-switch"), true, 2, 0x06, None),
            make_button(0x00D7, Some("tilt-left"), true, 3, 0x06, None),
            make_button(0x00D8, Some("sniper"), true, 3, 0x06, None),
            make_button(0x0099, Some("back"), true, 2, 0x06, None),
            make_button(0x00C4, None, true, 0, 0, None),
        ];

        let layout = classify_buttons(&buttons);
        let hotspot_pairs: Vec<(MouseHotspot, u16)> =
            layout.hotspots.iter().map(|(h, b)| (*h, b.cid)).collect();
        assert_eq!(
            hotspot_pairs,
            vec![
                (MouseHotspot::Left, 0x0050),
                (MouseHotspot::Right, 0x0051),
                (MouseHotspot::Middle, 0x0052),
                (MouseHotspot::Back, 0x0053),
                (MouseHotspot::Forward, 0x0056),
                (MouseHotspot::DpiCycle, 0x00FD),
            ]
        );
        let extra_cids: Vec<u16> = layout.extras.iter().map(|b| b.cid).collect();
        assert_eq!(extra_cids, vec![0x00D7, 0x00D8, 0x0099, 0x00C4]);
    }

    #[test]
    fn compatible_remap_targets_respects_group_mask_and_excludes_self() {
        let g1 = make_button(0x0050, Some("left-click"), false, 1, 0x01, None);
        let src_masked = make_button(0x0053, Some("back"), true, 2, 0x06, None);
        let g2 = make_button(0x0056, Some("forward"), true, 2, 0x06, None);
        let g3 = make_button(0x0052, Some("middle-click"), true, 3, 0x06, None);
        let g0 = make_button(0x00C4, None, true, 0, 0, None);
        let g9 = make_button(0x00C5, Some("invalid-group"), true, 9, 0, None);
        let src_open = make_button(0x00FE, Some("dpi-up"), true, 2, 0, None);

        let all = vec![
            g1.clone(),
            src_masked.clone(),
            g2.clone(),
            g3.clone(),
            g0.clone(),
            g9.clone(),
            src_open.clone(),
        ];

        let masked_cids: Vec<u16> = compatible_remap_targets(&src_masked, &all)
            .into_iter()
            .map(|b| b.cid)
            .collect();
        assert_eq!(masked_cids, vec![0x0056, 0x0052, 0x00C4, 0x00FE]);

        let open_cids: Vec<u16> = compatible_remap_targets(&src_open, &all)
            .into_iter()
            .map(|b| b.cid)
            .collect();
        assert_eq!(
            open_cids,
            vec![0x0050, 0x0053, 0x0056, 0x0052, 0x00C4, 0x00C5]
        );
    }

    #[test]
    fn button_display_label_formats_slugs_and_fallback_cid() {
        assert_eq!(
            button_display_label(&make_button(0x0053, Some("back"), true, 2, 0x06, None)),
            "Back"
        );
        assert_eq!(
            button_display_label(&make_button(
                0x00FD,
                Some("dpi-switch"),
                true,
                2,
                0x06,
                None
            )),
            "DPI Switch"
        );
        assert_eq!(
            button_display_label(&make_button(0x00D7, Some("tilt-left"), true, 3, 0x06, None)),
            "Tilt Left"
        );
        assert_eq!(
            button_display_label(&make_button(0x00C4, None, true, 0, 0, None)),
            "0x00C4"
        );
    }

    #[test]
    fn button_target_summary_shows_default_or_resolved_target() {
        let back = make_button(0x0053, Some("back"), true, 2, 0x06, None);
        let back_to_fwd = make_button(0x0053, Some("back"), true, 2, 0x06, Some(0x0056));
        let back_to_unknown = make_button(0x0053, Some("back"), true, 2, 0x06, Some(0x0099));
        let forward = make_button(0x0056, Some("forward"), true, 2, 0x06, None);
        let all = vec![back.clone(), forward];

        assert_eq!(button_target_summary(&back, &all), "Default");
        assert_eq!(
            button_target_summary(&back_to_fwd, &all),
            "Forward (0x0056)"
        );
        assert_eq!(button_target_summary(&back_to_unknown, &all), "0x0099");
    }
}
