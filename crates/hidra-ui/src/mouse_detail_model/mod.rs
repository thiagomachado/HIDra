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
mod tests;
