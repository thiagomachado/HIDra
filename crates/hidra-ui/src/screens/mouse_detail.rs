use hidra_core::capabilities::{LightingEffect, ProfileMode, RgbColor};
use hidra_core::session::ButtonInfo;
use iced::font::Weight;
use iced::widget::text::Wrapping;
use iced::widget::{
    Space, button, column, container, image, row, scrollable, slider, stack, svg, text, text_input,
};
use iced::{Alignment, Border, Color, ContentFit, Element, Length, Padding};

use crate::app::{
    ActionFeedback, ActionFeedbackKind, AppState, ButtonsLoadState, DetailEditState,
    InspectionState, Message,
};
use crate::assets::{HardwarePhoto, hardware_image};
use crate::model::{DeviceCardModel, partition_cards};
use crate::mouse_detail_model::{
    BatterySeverity, DetailTab, DpiSectionView, DpiStagesView, LightingPreset, LightingSectionView,
    LightingZoneView, MixedLightingFields, MouseDetailModel, MouseHotspot, PollingSectionView,
    ProfileView, button_display_label, button_target_summary, classify_buttons,
    compatible_remap_targets, has_mixed_fields,
};
use crate::screens::chrome::{header_bar, horizontal_rule, vertical_rule};
use crate::screens::home::unsupported_chevron;
use crate::theme::{
    Palette, dpi_fill_style, dpi_slider_style, dpi_track_style, error_banner_style, font_display,
    font_mono, font_ui, inspector_container_style, lighting_preview_container_style,
    lighting_zone_badge_style, media_slot_style, option_tile_button_style, permission_banner_style,
    primary_button_style, rail_container_style, rail_item_style, read_only_tile_style,
    secondary_button_style, section_card_style, segmented_bar_style, segmented_tab_style,
    swatch_button_style,
};

const RAIL_WIDTH: f32 = 240.0;
const INSPECTOR_WIDTH: f32 = 300.0;
const THUMB_SIZE: f32 = 48.0;
const CURATED_SWATCHES: [RgbColor; 8] = [
    RgbColor {
        r: 0x10,
        g: 0xB9,
        b: 0x81,
    },
    RgbColor {
        r: 0x38,
        g: 0xBD,
        b: 0xF8,
    },
    RgbColor {
        r: 0xF0,
        g: 0xF5,
        b: 0xF3,
    },
    RgbColor {
        r: 0x22,
        g: 0xC5,
        b: 0x5E,
    },
    RgbColor {
        r: 0xF5,
        g: 0x9E,
        b: 0x0B,
    },
    RgbColor {
        r: 0xEF,
        g: 0x44,
        b: 0x44,
    },
    RgbColor {
        r: 0xA8,
        g: 0x55,
        b: 0xF7,
    },
    RgbColor {
        r: 0xEC,
        g: 0x48,
        b: 0x99,
    },
];
const LIGHTING_EFFECTS: [LightingEffect; 5] = [
    LightingEffect::Static,
    LightingEffect::Breathing,
    LightingEffect::Wave,
    LightingEffect::Spectrum,
    LightingEffect::Reactive,
];

/// Renders Screen 02 (Mouse Detail Studio in 3 panels with immediate editing controls).
pub fn view<'a>(
    state: &'a AppState,
    device_id: &'a str,
    inspection: &'a InspectionState,
    edit: &'a DetailEditState,
) -> Element<'a, Message> {
    let palette = state.theme.palette();
    let model = resolve_model(state, device_id, inspection);
    let is_loading = state.is_inspecting() || matches!(inspection, InspectionState::Loading);
    let is_busy = is_loading || edit.is_applying || edit.is_saving_onboard;
    let status_label = if edit.is_saving_onboard {
        "Saving to onboard…"
    } else if edit.is_applying {
        "Applying…"
    } else {
        "Inspecting…"
    };

    let top_bar = header_bar(state, model.name.clone(), is_busy, status_label, true);

    let body = row![
        left_rail(state, device_id, &model, palette),
        vertical_rule(palette.border),
        center_stage(&model, inspection, edit, is_busy, palette),
        vertical_rule(palette.border),
        right_inspector(&model, inspection, edit, is_busy, palette),
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    column![top_bar, body]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn resolve_model(
    state: &AppState,
    device_id: &str,
    inspection: &InspectionState,
) -> MouseDetailModel {
    match inspection {
        InspectionState::Loaded(data) => MouseDetailModel::from_inspection(data),
        InspectionState::Loading | InspectionState::Error(_) => state
            .find_device(device_id)
            .map(MouseDetailModel::from_summary)
            .unwrap_or_else(|| fallback_unknown_model(device_id)),
    }
}

fn fallback_unknown_model(device_id: &str) -> MouseDetailModel {
    use crate::mouse_detail_model::{DeviceInfoView, LightingSectionView};

    MouseDetailModel {
        id: device_id.to_owned(),
        name: "Mouse".to_owned(),
        header_meta: vec!["Mouse".to_owned()],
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
            manufacturer: None,
            protocol_short: "HID".to_owned(),
            protocol_detailed: "HID".to_owned(),
            vid_pid: "—".to_owned(),
            path: "—".to_owned(),
            slot_label: None,
        },
        capabilities: vec![],
        warnings: vec![],
        stage_footer_items: vec![],
    }
}

fn battery_color(severity: BatterySeverity, palette: Palette) -> Color {
    match severity {
        BatterySeverity::Ok => palette.status_ok,
        BatterySeverity::Warn => palette.status_warn,
        BatterySeverity::Err => palette.status_err,
    }
}

fn left_rail<'a>(
    state: &'a AppState,
    active_device_id: &'a str,
    model: &MouseDetailModel,
    palette: Palette,
) -> Element<'a, Message> {
    let sections = partition_cards(state.discovered_devices());
    let mut device_list = column![].spacing(6).width(Length::Fill);

    if !sections.editable.is_empty() {
        device_list = device_list.push(rail_section_label("EDITABLE", palette));
        for device in &sections.editable {
            let is_active = device.id == active_device_id;
            let active_battery = is_active
                .then(|| model.battery.as_ref().map(|b| b.short_label.clone()))
                .flatten();
            device_list =
                device_list.push(rail_device_item(device, is_active, active_battery, palette));
        }
    }

    if !sections.read_only.is_empty() {
        if !sections.editable.is_empty() {
            device_list = device_list.push(Space::new().height(8));
        }
        device_list = device_list.push(rail_section_label("READ-ONLY", palette));
        for device in &sections.read_only {
            let is_active = device.id == active_device_id;
            let active_battery = is_active
                .then(|| model.battery.as_ref().map(|b| b.short_label.clone()))
                .flatten();
            device_list =
                device_list.push(rail_device_item(device, is_active, active_battery, palette));
        }
    }

    if !sections.unsupported.is_empty() {
        if !sections.editable.is_empty() || !sections.read_only.is_empty() {
            device_list = device_list.push(Space::new().height(8));
        }
        let header = row![
            text(unsupported_chevron(state.unsupported_expanded))
                .font(font_mono(Weight::Medium))
                .size(10)
                .color(palette.text_muted),
            text(format!("UNSUPPORTED ({})", sections.unsupported.len()))
                .font(font_ui(Weight::Semibold))
                .size(11)
                .color(palette.text_muted),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        device_list = device_list.push(
            button(header)
                .width(Length::Fill)
                .padding(Padding::from([4, 6]))
                .style(rail_item_style(palette, false))
                .on_press(Message::ToggleUnsupportedSection),
        );

        if state.unsupported_expanded {
            for device in sections.unsupported {
                let is_active = device.id == active_device_id;
                let active_battery = is_active
                    .then(|| model.battery.as_ref().map(|b| b.short_label.clone()))
                    .flatten();
                device_list = device_list.push(rail_device_item(
                    device,
                    is_active,
                    active_battery,
                    palette,
                ));
            }
        }
    }

    let list_scroll = scrollable(
        container(device_list)
            .width(Length::Fill)
            .padding(Padding::from([12, 12])),
    )
    .width(Length::Fill)
    .height(Length::Fill);

    let mut footer_col = column![].spacing(6).width(Length::Fill);

    let mut id_row = row![
        text(format!("HID {}", model.device_info.vid_pid))
            .font(font_mono(Weight::Normal))
            .size(11)
            .color(palette.text_muted),
        Space::new().width(Length::Fill),
    ]
    .align_y(Alignment::Center);

    if let Some(fw) = &model.firmware_footer {
        id_row = id_row.push(
            text(format!("FW {fw}"))
                .font(font_mono(Weight::Normal))
                .size(11)
                .color(palette.text_muted),
        );
    }
    footer_col = footer_col.push(id_row);

    let footer = container(footer_col)
        .width(Length::Fill)
        .padding(Padding::from([12, 14]));

    container(
        column![list_scroll, horizontal_rule(palette.border), footer]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fixed(RAIL_WIDTH))
    .height(Length::Fill)
    .style(rail_container_style(palette))
    .into()
}

fn rail_section_label<'a>(label: &'a str, palette: Palette) -> Element<'a, Message> {
    text(label)
        .font(font_ui(Weight::Semibold))
        .size(11)
        .color(palette.text_muted)
        .into()
}

fn rail_device_item<'a>(
    device: &'a DeviceCardModel,
    is_active: bool,
    active_battery: Option<String>,
    palette: Palette,
) -> Element<'a, Message> {
    let meta = match active_battery {
        Some(bat) => format!("{} · {bat}", device.short_protocol_label()),
        None => device.short_protocol_label(),
    };

    let dot_color = if is_active {
        palette.accent
    } else if device.is_editable() {
        palette.text_secondary
    } else {
        palette.text_muted
    };

    let title_color = if is_active {
        palette.text_primary
    } else if device.is_editable() {
        palette.text_secondary
    } else {
        palette.text_muted
    };

    let item_body = row![
        text("●")
            .font(font_ui(Weight::Normal))
            .size(8)
            .color(dot_color),
        column![
            text(device.name.clone())
                .font(font_ui(Weight::Medium))
                .size(13)
                .color(title_color)
                .wrapping(Wrapping::None),
            text(meta)
                .font(font_mono(Weight::Normal))
                .size(11)
                .color(palette.text_muted)
                .wrapping(Wrapping::None),
        ]
        .spacing(2)
        .width(Length::Fill),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    button(item_body)
        .width(Length::Fill)
        .padding(Padding::from([8, 10]))
        .clip(true)
        .style(rail_item_style(palette, is_active))
        .on_press(Message::SelectDevice(device.id.clone()))
        .into()
}

fn center_stage<'a>(
    model: &MouseDetailModel,
    inspection: &'a InspectionState,
    edit: &'a DetailEditState,
    is_busy: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let header = stage_header(model, edit, palette);

    let content: Element<'a, Message> = match inspection {
        InspectionState::Loading => container(
            column![
                text("Inspecting device…")
                    .font(font_display(Weight::Semibold))
                    .size(16)
                    .color(palette.text_primary),
                text("Querying read-only sensor, polling rate, and hardware telemetry.")
                    .font(font_ui(Weight::Normal))
                    .size(13)
                    .color(palette.text_secondary),
            ]
            .spacing(6)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center(Length::Fill)
        .into(),
        InspectionState::Error(err) => container(
            column![
                text("Unable to inspect device")
                    .font(font_display(Weight::Semibold))
                    .size(17)
                    .color(palette.text_primary)
                    .align_x(Alignment::Center),
                text(err.clone())
                    .font(font_ui(Weight::Normal))
                    .size(13)
                    .color(palette.text_secondary)
                    .align_x(Alignment::Center),
                Space::new().height(8),
                button(text("Retry").font(font_ui(Weight::Medium)).size(13))
                    .padding(Padding::from([9, 18]))
                    .style(primary_button_style(palette))
                    .on_press(Message::RefreshRequested),
            ]
            .spacing(8)
            .max_width(420)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center(Length::Fill)
        .into(),
        InspectionState::Loaded(_) => {
            let mut stage_col = column![].spacing(24).width(Length::Fill);

            if let Some(feedback) = &edit.feedback {
                stage_col = stage_col.push(feedback_banner(feedback, palette));
            }

            if !model.warnings.is_empty() {
                stage_col = stage_col.push(warnings_banner(&model.warnings, palette));
            }

            if edit.active_tab == DetailTab::Mapping && model.has_button_mapping {
                stage_col = stage_col.push(mapping_section(edit, model.profile.as_ref(), palette));
            } else if edit.active_tab == DetailTab::Lighting && model.lighting.has_lighting {
                stage_col =
                    stage_col.push(lighting_section(&model.lighting, edit, is_busy, palette));
            } else {
                stage_col = stage_col.push(dpi_section(&model.dpi, edit, is_busy, palette));
                stage_col = stage_col.push(polling_section(&model.polling, is_busy, palette));
            }

            scrollable(
                container(stage_col)
                    .width(Length::Fill)
                    .padding(Padding::from([24, 28])),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        }
    };

    let footer_text = if model.stage_footer_items.is_empty() {
        "Hardware telemetry & controls".to_owned()
    } else {
        model.stage_footer_items.join("  ·  ")
    };

    let stage_footer = container(
        row![
            text(footer_text)
                .font(font_mono(Weight::Normal))
                .size(12)
                .color(palette.text_secondary),
            Space::new().width(Length::Fill),
            text(if edit.is_saving_onboard {
                "Saving to onboard…"
            } else if edit.is_applying {
                "Applying…"
            } else if let Some(status) = &edit.onboard_status {
                status.as_str()
            } else {
                "Live controls"
            })
            .font(font_mono(Weight::Normal))
            .size(11)
            .color(if edit.is_saving_onboard || edit.is_applying {
                palette.accent
            } else if edit.onboard_status.is_some() {
                palette.status_ok
            } else {
                palette.text_muted
            }),
        ]
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([12, 28]));

    column![
        header,
        horizontal_rule(palette.border),
        content,
        horizontal_rule(palette.border),
        stage_footer,
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn stage_header_identity<'a>(model: &MouseDetailModel, palette: Palette) -> Element<'a, Message> {
    let thumb = container(
        image(hardware_image(HardwarePhoto::Mouse))
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(ContentFit::Cover)
            .border_radius(7.0),
    )
    .width(Length::Fixed(THUMB_SIZE))
    .height(Length::Fixed(THUMB_SIZE))
    .clip(true)
    .style(move |theme| {
        let base = media_slot_style(palette)(theme);
        container::Style {
            border: Border {
                color: palette.border,
                width: 1.0,
                radius: 8.0.into(),
            },
            ..base
        }
    });

    let mut meta_row = row![
        text(model.header_meta.join("  ·  "))
            .font(font_ui(Weight::Normal))
            .size(12)
            .color(palette.text_secondary)
            .wrapping(Wrapping::None),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if let Some(bat) = &model.battery {
        meta_row = meta_row.push(
            text("·")
                .font(font_ui(Weight::Normal))
                .size(12)
                .color(palette.text_muted),
        );
        meta_row = meta_row.push(
            text(bat.short_label.clone())
                .font(font_mono(Weight::Medium))
                .size(12)
                .color(battery_color(bat.severity, palette)),
        );
    }

    let title_block = container(
        column![
            text(model.name.clone())
                .font(font_display(Weight::Semibold))
                .size(18)
                .color(palette.text_primary)
                .wrapping(Wrapping::None),
            meta_row,
        ]
        .spacing(4)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .clip(true);

    row![thumb, title_block]
        .spacing(14)
        .width(Length::Fill)
        .align_y(Alignment::Center)
        .into()
}

fn stage_header<'a>(
    model: &MouseDetailModel,
    edit: &'a DetailEditState,
    palette: Palette,
) -> Element<'a, Message> {
    let is_mapping = edit.active_tab == DetailTab::Mapping && model.has_button_mapping;
    let is_lighting = edit.active_tab == DetailTab::Lighting && model.lighting.has_lighting;
    let is_sensor = !is_mapping && !is_lighting;

    let mapping_tab = button(
        text("Mapping")
            .font(font_ui(Weight::Medium))
            .size(13)
            .wrapping(Wrapping::None),
    )
    .padding(Padding::from([7, 14]))
    .style(segmented_tab_style(palette, is_mapping))
    .on_press_maybe(
        (model.has_button_mapping && !is_mapping)
            .then_some(Message::SelectDetailTab(DetailTab::Mapping)),
    );

    let sensor_tab = button(
        text("Sensor & DPI")
            .font(font_ui(Weight::Medium))
            .size(13)
            .wrapping(Wrapping::None),
    )
    .padding(Padding::from([7, 14]))
    .style(segmented_tab_style(palette, is_sensor))
    .on_press_maybe((!is_sensor).then_some(Message::SelectDetailTab(DetailTab::SensorAndDpi)));

    let lighting_tab = button(
        text("Lighting")
            .font(font_ui(Weight::Medium))
            .size(13)
            .wrapping(Wrapping::None),
    )
    .padding(Padding::from([7, 14]))
    .style(segmented_tab_style(palette, is_lighting))
    .on_press_maybe(
        (model.lighting.has_lighting && !is_lighting)
            .then_some(Message::SelectDetailTab(DetailTab::Lighting)),
    );

    let tabs_row = row![mapping_tab, sensor_tab, lighting_tab]
        .spacing(4)
        .align_y(Alignment::Center);

    let sub_tabs = container(tabs_row)
        .padding(4)
        .style(segmented_bar_style(palette));

    container(
        row![stage_header_identity(model, palette), sub_tabs]
            .spacing(16)
            .width(Length::Fill)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([18, 28]))
    .into()
}

fn feedback_banner<'a>(feedback: &ActionFeedback, palette: Palette) -> Element<'a, Message> {
    let (title, title_color, is_error) = match feedback.kind {
        ActionFeedbackKind::Info => ("Notice", palette.status_warn, false),
        ActionFeedbackKind::Error => ("Action failed", palette.status_err, true),
    };

    let mut msg_col = column![
        text(title)
            .font(font_ui(Weight::Semibold))
            .size(12)
            .color(title_color),
    ]
    .spacing(4)
    .width(Length::Fill);

    for message in &feedback.messages {
        msg_col = msg_col.push(
            text(message.clone())
                .font(font_ui(Weight::Normal))
                .size(12)
                .color(palette.text_secondary),
        );
    }

    let copy_text = feedback.messages.join("\n");
    let copy_btn = button(text("Copy").font(font_ui(Weight::Medium)).size(11))
        .padding(Padding::from([5, 10]))
        .style(secondary_button_style(palette))
        .on_press(Message::CopyFeedback(copy_text));

    let dismiss_btn = button(text("Dismiss").font(font_ui(Weight::Medium)).size(11))
        .padding(Padding::from([5, 10]))
        .style(secondary_button_style(palette))
        .on_press(Message::DismissFeedback);

    let actions = row![copy_btn, dismiss_btn]
        .spacing(6)
        .align_y(Alignment::Center);

    let body = row![msg_col, actions]
        .spacing(12)
        .align_y(Alignment::Center)
        .width(Length::Fill);

    let banner = container(body)
        .width(Length::Fill)
        .padding(Padding::from([10, 14]));

    if is_error {
        banner.style(error_banner_style(palette)).into()
    } else {
        banner.style(permission_banner_style(palette)).into()
    }
}

fn warnings_banner<'a>(warnings: &[String], palette: Palette) -> Element<'a, Message> {
    let mut col = column![
        text("Device Warnings")
            .font(font_ui(Weight::Semibold))
            .size(12)
            .color(palette.status_warn),
    ]
    .spacing(4);

    for warning in warnings {
        col = col.push(
            text(warning.clone())
                .font(font_ui(Weight::Normal))
                .size(12)
                .color(palette.text_secondary),
        );
    }

    container(col)
        .width(Length::Fill)
        .padding(Padding::from([10, 14]))
        .style(permission_banner_style(palette))
        .into()
}

fn dpi_section<'a>(
    dpi: &DpiSectionView,
    edit: &'a DetailEditState,
    is_busy: bool,
    palette: Palette,
) -> Element<'a, Message> {
    if let Some(inspected_stages) = &dpi.stages {
        let draft_view = edit
            .dpi_stages_draft
            .as_ref()
            .map(DpiStagesView::from_config);
        let stages = draft_view.as_ref().unwrap_or(inspected_stages);
        return multi_slot_dpi_section(dpi, stages, edit, is_busy, palette);
    }

    let dpi_draft = edit.dpi_draft;
    let mut header = column![
        text("DPI")
            .font(font_display(Weight::Semibold))
            .size(15)
            .color(palette.text_primary),
    ]
    .spacing(3);

    if let Some(subtitle) = &dpi.subtitle {
        header = header.push(
            text(subtitle.clone())
                .font(font_ui(Weight::Normal))
                .size(12)
                .color(palette.text_secondary),
        );
    }

    let card_body: Element<'a, Message> = if let Some(current) = dpi.current {
        let display_dpi = dpi_draft.unwrap_or(current);
        let mut inner = column![].spacing(14).width(Length::Fill);

        let mut top_row = row![
            text("Active DPI")
                .font(font_ui(Weight::Medium))
                .size(13)
                .color(palette.text_primary),
            text(if dpi_draft.is_some() {
                "Preview"
            } else {
                "Active"
            })
            .font(font_ui(Weight::Medium))
            .size(11)
            .color(palette.accent),
            Space::new().width(Length::Fill),
            text(format!("{display_dpi} DPI"))
                .font(font_mono(Weight::Semibold))
                .size(20)
                .color(palette.text_primary),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        if let Some(default_dpi) = dpi.default {
            top_row = top_row.push(
                text(format!("· Default: {default_dpi} DPI"))
                    .font(font_mono(Weight::Normal))
                    .size(12)
                    .color(palette.text_muted),
            );
        }
        inner = inner.push(top_row);

        if let Some(range) = &dpi.range {
            if dpi.supports_slider() && !is_busy {
                let step = range.step.filter(|&s| s > 0).unwrap_or(1);
                let aligned_max = range.min + ((range.max - range.min) / step) * step;
                let clamped = display_dpi.clamp(range.min, aligned_max);
                let dpi_slider =
                    slider(range.min..=aligned_max, clamped, Message::DpiSliderChanged)
                        .step(step)
                        .on_release(Message::DpiSliderReleased)
                        .width(Length::Fill)
                        .style(dpi_slider_style(palette));

                let bounds = row![
                    text(format!("{} DPI", range.min))
                        .font(font_mono(Weight::Normal))
                        .size(11)
                        .color(palette.text_muted),
                    Space::new().width(Length::Fill),
                    text(format!("{aligned_max} DPI"))
                        .font(font_mono(Weight::Normal))
                        .size(11)
                        .color(palette.text_muted),
                ];

                inner = inner.push(column![dpi_slider, bounds].spacing(6).width(Length::Fill));
            } else {
                let ratio = if range.max > range.min {
                    ((f32::from(display_dpi) - f32::from(range.min))
                        / (f32::from(range.max) - f32::from(range.min)))
                    .clamp(0.0, 1.0)
                } else {
                    range.fill_ratio
                };
                inner = inner.push(dpi_progress_bar(range.min, range.max, ratio, palette));
            }
        }

        container(inner)
            .width(Length::Fill)
            .padding(Padding::from([16, 18]))
            .style(section_card_style(palette, true))
            .into()
    } else {
        container(
            text("DPI telemetry is not reported by this device.")
                .font(font_ui(Weight::Normal))
                .size(13)
                .color(palette.text_secondary),
        )
        .width(Length::Fill)
        .padding(Padding::from([16, 18]))
        .style(section_card_style(palette, false))
        .into()
    };

    let mut section = column![header, card_body].spacing(12).width(Length::Fill);

    if !dpi.presets.is_empty() {
        let mut grid = column![].spacing(8).width(Length::Fill);
        for chunk in dpi.presets.chunks(4) {
            let mut tile_row = row![].spacing(8).width(Length::Fill);
            for preset in chunk {
                let on_press = (dpi.editable && !is_busy && !preset.is_active)
                    .then_some(Message::SetDpi(preset.dpi));
                tile_row = tile_row.push(option_tile(
                    format!("{} DPI", preset.dpi),
                    preset.is_active,
                    on_press,
                    palette,
                ));
            }
            for _ in 0..4usize.saturating_sub(chunk.len()) {
                tile_row = tile_row.push(Space::new().width(Length::FillPortion(1)));
            }
            grid = grid.push(tile_row);
        }
        section = section.push(grid);
    }

    section.into()
}

fn multi_slot_dpi_section<'a>(
    dpi: &DpiSectionView,
    stages: &DpiStagesView,
    edit: &'a DetailEditState,
    is_busy: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let mut header = column![
        text("DPI Stages")
            .font(font_display(Weight::Semibold))
            .size(15)
            .color(palette.text_primary),
    ]
    .spacing(3);

    if let Some(subtitle) = &dpi.subtitle {
        header = header.push(
            text(subtitle.clone())
                .font(font_ui(Weight::Normal))
                .size(12)
                .color(palette.text_secondary),
        );
    }

    let selected_idx = edit
        .selected_dpi_slot
        .min(stages.slots.len().saturating_sub(1));

    let mut chips_row = row![].spacing(8).width(Length::Fill);
    for chip in &stages.slots {
        let is_selected = chip.index == selected_idx;
        let on_press = (!is_busy).then_some(Message::SelectDpiSlot(chip.index));
        chips_row = chips_row.push(option_tile(
            chip.label.clone(),
            is_selected,
            on_press,
            palette,
        ));
    }

    let mut inner = column![chips_row].spacing(14).width(Length::Fill);

    if let Some(selected) = stages.slots.get(selected_idx) {
        let mut status_badges = row![
            text(format!("Slot {}", selected.slot_number))
                .font(font_ui(Weight::Medium))
                .size(13)
                .color(palette.text_primary),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if selected.is_default {
            status_badges = status_badges.push(
                text("Default ★")
                    .font(font_ui(Weight::Medium))
                    .size(11)
                    .color(palette.accent),
            );
        }
        if selected.is_switched {
            status_badges = status_badges.push(
                text("Shift ◆")
                    .font(font_ui(Weight::Medium))
                    .size(11)
                    .color(palette.accent),
            );
        }

        if let Some(slot_dpi) = selected.dpi {
            let display_dpi = edit.dpi_draft.unwrap_or(slot_dpi);
            status_badges = status_badges.push(Space::new().width(Length::Fill));
            status_badges = status_badges.push(
                text(format!("{display_dpi} DPI"))
                    .font(font_mono(Weight::Semibold))
                    .size(20)
                    .color(palette.text_primary),
            );
            inner = inner.push(status_badges);

            if let Some(range) = &dpi.range {
                if dpi.supports_slider() && !is_busy {
                    let step = range.step.filter(|&s| s > 0).unwrap_or(1);
                    let aligned_max = range.min + ((range.max - range.min) / step) * step;
                    let clamped = display_dpi.clamp(range.min, aligned_max);
                    let dpi_slider =
                        slider(range.min..=aligned_max, clamped, Message::DpiSliderChanged)
                            .step(step)
                            .on_release(Message::DpiSliderReleased)
                            .width(Length::Fill)
                            .style(dpi_slider_style(palette));

                    let bounds = row![
                        text(format!("{} DPI", range.min))
                            .font(font_mono(Weight::Normal))
                            .size(11)
                            .color(palette.text_muted),
                        Space::new().width(Length::Fill),
                        text(format!("{aligned_max} DPI"))
                            .font(font_mono(Weight::Normal))
                            .size(11)
                            .color(palette.text_muted),
                    ];

                    inner = inner.push(column![dpi_slider, bounds].spacing(6).width(Length::Fill));
                } else {
                    let ratio = if range.max > range.min {
                        ((f32::from(display_dpi) - f32::from(range.min))
                            / (f32::from(range.max) - f32::from(range.min)))
                        .clamp(0.0, 1.0)
                    } else {
                        range.fill_ratio
                    };
                    inner = inner.push(dpi_progress_bar(range.min, range.max, ratio, palette));
                }
            }

            if !dpi.presets.is_empty() {
                let mut grid = column![].spacing(8).width(Length::Fill);
                for chunk in dpi.presets.chunks(4) {
                    let mut tile_row = row![].spacing(8).width(Length::Fill);
                    for preset in chunk {
                        let is_active = preset.dpi == display_dpi;
                        let on_press = (dpi.editable && !is_busy && !is_active)
                            .then_some(Message::SetDpi(preset.dpi));
                        tile_row = tile_row.push(option_tile(
                            format!("{} DPI", preset.dpi),
                            is_active,
                            on_press,
                            palette,
                        ));
                    }
                    for _ in 0..4usize.saturating_sub(chunk.len()) {
                        tile_row = tile_row.push(Space::new().width(Length::FillPortion(1)));
                    }
                    grid = grid.push(tile_row);
                }
                inner = inner.push(grid);
            }
        } else {
            status_badges = status_badges.push(Space::new().width(Length::Fill));
            status_badges = status_badges.push(
                text("Off")
                    .font(font_mono(Weight::Semibold))
                    .size(16)
                    .color(palette.text_muted),
            );
            inner = inner.push(status_badges);
            inner = inner.push(
                text("This DPI slot is disabled. Enable it to edit its DPI value.")
                    .font(font_ui(Weight::Normal))
                    .size(12)
                    .color(palette.text_secondary),
            );
        }

        let toggle_label = if selected.dpi.is_some() {
            "Disable Slot"
        } else {
            "Enable Slot"
        };
        let can_toggle = !is_busy && (selected.dpi.is_none() || selected.can_disable);
        let toggle_btn = button(
            text(toggle_label)
                .font(font_ui(Weight::Medium))
                .size(12)
                .wrapping(Wrapping::None),
        )
        .padding(Padding::from([7, 12]))
        .style(secondary_button_style(palette))
        .on_press_maybe(can_toggle.then_some(Message::ToggleDpiSlotEnabled(selected.index)));

        let default_btn = button(
            text("Set as Default ★")
                .font(font_ui(Weight::Medium))
                .size(12)
                .wrapping(Wrapping::None),
        )
        .padding(Padding::from([7, 12]))
        .style(secondary_button_style(palette))
        .on_press_maybe(
            (!is_busy && selected.dpi.is_some() && !selected.is_default)
                .then_some(Message::SetDefaultDpiSlot(selected.index)),
        );

        let mut actions = row![toggle_btn, default_btn]
            .spacing(8)
            .align_y(Alignment::Center);

        if stages.show_shift_control() {
            let shift_btn = button(
                text("Set as Shift ◆")
                    .font(font_ui(Weight::Medium))
                    .size(12)
                    .wrapping(Wrapping::None),
            )
            .padding(Padding::from([7, 12]))
            .style(secondary_button_style(palette))
            .on_press_maybe(
                (!is_busy && selected.dpi.is_some() && !selected.is_switched)
                    .then_some(Message::SetSwitchedDpiSlot(selected.index)),
            );
            actions = actions.push(shift_btn);
        }

        inner = inner.push(actions);
    }

    let card = container(inner)
        .width(Length::Fill)
        .padding(Padding::from([16, 18]))
        .style(section_card_style(palette, true));

    column![header, card].spacing(12).width(Length::Fill).into()
}

fn dpi_progress_bar<'a>(min: u16, max: u16, ratio: f32, palette: Palette) -> Element<'a, Message> {
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled_units = (clamped * 1000.0).round() as u16;
    let remaining_units = 1000u16.saturating_sub(filled_units);

    let mut bar_row = row![].width(Length::Fill).height(Length::Fixed(8.0));
    if filled_units > 0 {
        bar_row = bar_row.push(
            container(Space::new())
                .width(Length::FillPortion(filled_units))
                .height(Length::Fill)
                .style(dpi_fill_style(palette)),
        );
    }
    if remaining_units > 0 {
        bar_row = bar_row.push(
            Space::new()
                .width(Length::FillPortion(remaining_units))
                .height(Length::Fill),
        );
    }

    let track = container(bar_row)
        .width(Length::Fill)
        .height(Length::Fixed(8.0))
        .clip(true)
        .style(dpi_track_style(palette));

    let bounds = row![
        text(format!("{min} DPI"))
            .font(font_mono(Weight::Normal))
            .size(11)
            .color(palette.text_muted),
        Space::new().width(Length::Fill),
        text(format!("{max} DPI"))
            .font(font_mono(Weight::Normal))
            .size(11)
            .color(palette.text_muted),
    ];

    column![track, bounds].spacing(6).width(Length::Fill).into()
}

fn lighting_effect_label(effect: LightingEffect) -> &'static str {
    match effect {
        LightingEffect::Off => "Off",
        LightingEffect::Static => "Static",
        LightingEffect::Breathing => "Breathing",
        LightingEffect::Wave => "Wave",
        LightingEffect::Spectrum => "Spectrum",
        LightingEffect::Reactive => "Reactive",
    }
}

fn rgb_to_iced_color(rgb: RgbColor, brightness_pct: u8) -> Color {
    let scale = (f32::from(brightness_pct.clamp(5, 100)) / 100.0).clamp(0.25, 1.0);
    Color::from_rgb(
        (f32::from(rgb.r) / 255.0) * scale,
        (f32::from(rgb.g) / 255.0) * scale,
        (f32::from(rgb.b) / 255.0) * scale,
    )
}

fn hex_to_rgb(hex: &str) -> RgbColor {
    RgbColor::from_hex(hex.trim()).unwrap_or(RgbColor {
        r: 0x10,
        g: 0xB9,
        b: 0x81,
    })
}

fn target_lighting_zone(
    lighting: &LightingSectionView,
    selected_zone: Option<u8>,
) -> Option<&LightingZoneView> {
    match selected_zone {
        Some(idx) => lighting.zones.iter().find(|z| z.index == idx),
        None => lighting
            .zones
            .iter()
            .find(|z| z.enabled)
            .or_else(|| lighting.zones.first()),
    }
}

fn mixed_badge<'a>(show: bool, palette: Palette) -> Element<'a, Message> {
    if show {
        text("Mixed")
            .font(font_ui(Weight::Medium))
            .size(11)
            .color(palette.status_warn)
            .into()
    } else {
        Space::new().width(0).height(0).into()
    }
}

fn lighting_section<'a>(
    lighting: &LightingSectionView,
    edit: &'a DetailEditState,
    is_busy: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let selected_zone = edit
        .selected_lighting_zone
        .filter(|idx| lighting.zones.iter().any(|z| z.index == *idx));
    let active_zone = target_lighting_zone(lighting, selected_zone);
    let mixed = if selected_zone.is_none() && lighting.zones.len() > 1 {
        has_mixed_fields(&lighting.zones)
    } else {
        MixedLightingFields::default()
    };

    let controls_enabled = lighting.enabled && !is_busy && active_zone.is_some();
    let label_color = if lighting.enabled {
        palette.text_primary
    } else {
        palette.text_muted
    };
    let sub_color = if lighting.enabled {
        palette.text_secondary
    } else {
        palette.text_muted
    };

    // Master On/Off switch row
    let master_dot_color = if lighting.enabled {
        palette.accent
    } else {
        palette.text_muted
    };
    let master_state_text = if lighting.enabled { "On" } else { "Off" };

    let mut master_label_col = column![
        row![
            text("●")
                .font(font_ui(Weight::Normal))
                .size(10)
                .color(master_dot_color),
            text(format!("RGB Lighting · {master_state_text}"))
                .font(font_display(Weight::Semibold))
                .size(15)
                .color(palette.text_primary),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(3);

    if !lighting.enabled {
        master_label_col = master_label_col.push(
            text("Lighting off · Maximum battery saving")
                .font(font_ui(Weight::Normal))
                .size(12)
                .color(palette.text_secondary),
        );
    }

    let master_switch = master_switch_widget(lighting, is_busy, master_state_text, palette);

    let mut master_controls = row![].spacing(10).align_y(Alignment::Center);
    if lighting.sleep_on_idle_supported {
        let sleep_on = lighting.sleep_on_idle_enabled.unwrap_or(false);
        master_controls = master_controls.push(
            row![
                text("Sleep on idle (5m)")
                    .font(font_ui(Weight::Normal))
                    .size(12)
                    .color(palette.text_secondary),
                button(
                    text(if sleep_on { "On" } else { "Off" })
                        .font(font_mono(Weight::Medium))
                        .size(11)
                        .color(if sleep_on {
                            palette.accent
                        } else {
                            palette.text_secondary
                        }),
                )
                .padding(Padding::from([4, 10]))
                .style(option_tile_button_style(palette, sleep_on))
                .on_press_maybe((!is_busy).then_some(Message::ToggleLightingSleepOnIdle)),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }
    master_controls = master_controls.push(master_switch);

    let master_row = row![
        master_label_col,
        Space::new().width(Length::Fill),
        master_controls
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    // Optional Zone selector (hidden when zones.len() <= 1)
    let header_el: Element<'a, Message> = if lighting.zones.len() > 1 {
        let mut zones_row = row![
            button(
                text("All Zones")
                    .font(font_ui(Weight::Medium))
                    .size(12)
                    .wrapping(Wrapping::None),
            )
            .padding(Padding::from([5, 10]))
            .style(segmented_tab_style(palette, selected_zone.is_none()))
            .on_press_maybe(
                (!is_busy && selected_zone.is_some()).then_some(Message::SelectLightingZone(None)),
            ),
        ]
        .spacing(4)
        .align_y(Alignment::Center);

        for zone in &lighting.zones {
            let is_selected = selected_zone == Some(zone.index);
            zones_row = zones_row.push(
                button(
                    text(zone.name.clone())
                        .font(font_ui(Weight::Medium))
                        .size(12)
                        .wrapping(Wrapping::None),
                )
                .padding(Padding::from([5, 10]))
                .style(segmented_tab_style(palette, is_selected))
                .on_press_maybe(
                    (!is_busy && !is_selected)
                        .then_some(Message::SelectLightingZone(Some(zone.index))),
                ),
            );
        }

        let zone_selector = container(zones_row)
            .padding(4)
            .style(segmented_bar_style(palette));

        let zones_bar = row![
            master_label_col_spacer(),
            Space::new().width(Length::Fill),
            zone_selector,
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .width(Length::Fill);

        column![master_row, zones_bar]
            .spacing(12)
            .width(Length::Fill)
            .into()
    } else {
        master_row.into()
    };

    lighting_body(
        header_el,
        lighting,
        active_zone,
        mixed,
        edit,
        controls_enabled,
        label_color,
        sub_color,
        palette,
    )
}

fn master_label_col_spacer<'a>() -> Element<'a, Message> {
    text("Zones").font(font_ui(Weight::Medium)).size(12).into()
}

fn master_switch_widget<'a>(
    lighting: &LightingSectionView,
    is_busy: bool,
    master_state_text: &'static str,
    palette: Palette,
) -> Element<'a, Message> {
    let enabled = lighting.enabled;
    let switch_knob =
        container(Space::new().width(14).height(14)).style(move |_theme| container::Style {
            background: Some(
                if enabled {
                    palette.accent_fg
                } else {
                    palette.text_secondary
                }
                .into(),
            ),
            border: Border::default().rounded(7.0),
            ..container::Style::default()
        });
    let switch_track = container(
        row![
            if enabled {
                Space::new().width(14)
            } else {
                Space::new().width(0)
            },
            switch_knob,
            if enabled {
                Space::new().width(0)
            } else {
                Space::new().width(14)
            },
        ]
        .align_y(Alignment::Center),
    )
    .padding(3)
    .style(move |_theme| container::Style {
        background: Some(
            if enabled {
                palette.accent
            } else {
                palette.surface_2
            }
            .into(),
        ),
        border: Border {
            color: if enabled {
                palette.accent
            } else {
                palette.border
            },
            width: 1.0,
            radius: 11.0.into(),
        },
        ..container::Style::default()
    });

    button(
        row![
            switch_track,
            text(master_state_text)
                .font(font_ui(Weight::Medium))
                .size(12)
                .color(palette.text_primary),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([4, 8]))
    .style(secondary_button_style(palette))
    .on_press_maybe(
        (!is_busy && !lighting.zones.is_empty()).then_some(Message::ToggleLightingMaster),
    )
    .into()
}

#[allow(clippy::too_many_arguments)]
fn lighting_body<'a>(
    header: Element<'a, Message>,
    lighting: &LightingSectionView,
    active_zone: Option<&LightingZoneView>,
    mixed: MixedLightingFields,
    edit: &'a DetailEditState,
    controls_enabled: bool,
    label_color: Color,
    sub_color: Color,
    palette: Palette,
) -> Element<'a, Message> {
    let active_effect = active_zone.map(|z| z.effect).unwrap_or(LightingEffect::Off);
    let active_hex = active_zone
        .map(|z| z.primary_color_hex.as_str())
        .unwrap_or("#10B981");
    let active_rgb = hex_to_rgb(active_hex);
    let display_brightness = edit
        .lighting_brightness_draft
        .or_else(|| active_zone.map(|z| z.brightness))
        .unwrap_or(80)
        .clamp(5, 100);
    let display_speed = edit
        .lighting_speed_draft
        .or_else(|| active_zone.map(|z| z.speed))
        .unwrap_or(50)
        .clamp(10, 100);

    let preview = lighting_preview_card(
        lighting,
        active_effect,
        active_hex,
        display_brightness,
        palette,
    );

    // Color panel
    let is_spectrum = active_effect == LightingEffect::Spectrum;
    let color_enabled = controls_enabled && !is_spectrum;
    let hex_value = edit.lighting_hex_draft.as_deref().unwrap_or(active_hex);
    let draft_rgb = RgbColor::from_hex(hex_value.trim()).unwrap_or(active_rgb);
    let preview_swatch_color = if lighting.enabled && !is_spectrum {
        rgb_to_iced_color(draft_rgb, 100)
    } else {
        Color::from_rgb8(0x24, 0x30, 0x2C)
    };

    let color_indicator =
        container(Space::new().width(24).height(24)).style(lighting_zone_badge_style(
            palette,
            preview_swatch_color,
            lighting.enabled && !is_spectrum,
        ));

    let mut hex_input = text_input("#10B981", hex_value)
        .font(font_mono(Weight::Medium))
        .size(13)
        .padding(Padding::from([6, 10]))
        .width(Length::Fixed(110.0));
    if color_enabled {
        hex_input = hex_input
            .on_input(Message::LightingColorHexChanged)
            .on_submit(Message::LightingColorHexSubmitted);
    }

    let hex_row = row![color_indicator, hex_input]
        .spacing(8)
        .align_y(Alignment::Center);

    // Visual Hue & Saturation color picker bars (zero extra dependencies)
    let (hue, sat, val) = rgb_to_hsv(draft_rgb);
    let val_safe = val.max(20);
    let pure_hue_hex = hsv_to_rgb(hue, 100, val_safe).to_hex();
    let hue_bar = svg::Svg::new(svg::Handle::from_memory(hue_gradient_svg()))
        .width(Length::Fill)
        .height(Length::Fixed(10.0))
        .content_fit(ContentFit::Fill);
    let sat_bar = svg::Svg::new(svg::Handle::from_memory(saturation_gradient_svg(
        &pure_hue_hex,
    )))
    .width(Length::Fill)
    .height(Length::Fixed(10.0))
    .content_fit(ContentFit::Fill);

    let hue_control: Element<'a, Message> = if color_enabled {
        slider(0..=360u16, hue, move |h| {
            Message::LightingColorHexChanged(hsv_to_rgb(h, sat, val_safe).to_hex())
        })
        .step(1u16)
        .on_release(Message::LightingColorHexSubmitted)
        .width(Length::Fill)
        .style(dpi_slider_style(palette))
        .into()
    } else {
        dimmed_bar(f32::from(hue) / 360.0, palette)
    };

    let sat_control: Element<'a, Message> = if color_enabled {
        slider(0..=100u8, sat, move |s| {
            Message::LightingColorHexChanged(hsv_to_rgb(hue, s, val_safe).to_hex())
        })
        .step(1u8)
        .on_release(Message::LightingColorHexSubmitted)
        .width(Length::Fill)
        .style(dpi_slider_style(palette))
        .into()
    } else {
        dimmed_bar(f32::from(sat) / 100.0, palette)
    };

    let picker_controls = column![
        column![
            row![
                text("Hue")
                    .font(font_ui(Weight::Normal))
                    .size(11)
                    .color(sub_color),
                Space::new().width(Length::Fill),
                text(format!("{hue}°"))
                    .font(font_mono(Weight::Normal))
                    .size(11)
                    .color(sub_color),
            ],
            container(hue_bar).width(Length::Fill).clip(true),
            hue_control,
        ]
        .spacing(4),
        column![
            row![
                text("Saturation")
                    .font(font_ui(Weight::Normal))
                    .size(11)
                    .color(sub_color),
                Space::new().width(Length::Fill),
                text(format!("{sat}%"))
                    .font(font_mono(Weight::Normal))
                    .size(11)
                    .color(sub_color),
            ],
            container(sat_bar).width(Length::Fill).clip(true),
            sat_control,
        ]
        .spacing(4),
    ]
    .spacing(8)
    .width(Length::Fill);

    let mut primary_swatches = row![].spacing(6).align_y(Alignment::Center);
    for swatch in CURATED_SWATCHES {
        let is_selected = lighting.enabled && !is_spectrum && swatch == draft_rgb;
        let on_press = color_enabled.then_some(Message::SelectLightingSwatch(swatch));
        primary_swatches = primary_swatches.push(
            button(Space::new().width(22).height(22))
                .padding(0)
                .style(swatch_button_style(
                    palette,
                    Color::from_rgb8(swatch.r, swatch.g, swatch.b),
                    is_selected,
                ))
                .on_press_maybe(on_press),
        );
    }

    let mut color_col = column![
        row![
            text("LED Color")
                .font(font_ui(Weight::Medium))
                .size(13)
                .color(label_color),
            mixed_badge(mixed.primary_color, palette),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        hex_row,
        picker_controls,
        primary_swatches,
    ]
    .spacing(10)
    .width(Length::Fill);

    if is_spectrum && lighting.enabled {
        color_col = color_col.push(
            text("Automatic color cycle")
                .font(font_ui(Weight::Normal))
                .size(11)
                .color(sub_color),
        );
    }

    if matches!(
        active_effect,
        LightingEffect::Breathing | LightingEffect::Wave
    ) {
        let sec_rgb = active_zone
            .and_then(|z| z.secondary_color_hex.as_deref())
            .and_then(|h| RgbColor::from_hex(h.trim()));
        let mut sec_swatches = row![].spacing(6).align_y(Alignment::Center);
        for swatch in CURATED_SWATCHES {
            let is_selected = lighting.enabled && sec_rgb == Some(swatch);
            let on_press =
                controls_enabled.then_some(Message::SelectLightingSecondarySwatch(swatch));
            sec_swatches = sec_swatches.push(
                button(Space::new().width(18).height(18))
                    .padding(0)
                    .style(swatch_button_style(
                        palette,
                        Color::from_rgb8(swatch.r, swatch.g, swatch.b),
                        is_selected,
                    ))
                    .on_press_maybe(on_press),
            );
        }
        color_col = color_col.push(
            column![
                text("Secondary Color")
                    .font(font_ui(Weight::Normal))
                    .size(11)
                    .color(sub_color),
                sec_swatches,
            ]
            .spacing(6),
        );
    }

    let preset_button = |label: &'static str, preset: LightingPreset, hex_color: u32| {
        let swatch =
            container(Space::new().width(10).height(10)).style(move |_theme| container::Style {
                background: Some(
                    Color::from_rgb8(
                        ((hex_color >> 16) & 0xFF) as u8,
                        ((hex_color >> 8) & 0xFF) as u8,
                        (hex_color & 0xFF) as u8,
                    )
                    .into(),
                ),
                border: Border {
                    color: palette.border,
                    width: 1.0,
                    radius: 5.0.into(),
                },
                ..container::Style::default()
            });
        button(
            row![
                swatch,
                text(label)
                    .font(font_ui(Weight::Medium))
                    .size(11)
                    .color(palette.text_primary)
                    .wrapping(Wrapping::None),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .width(Length::FillPortion(1))
        .padding(Padding::from([6, 8]))
        .style(secondary_button_style(palette))
        .on_press_maybe(
            (controls_enabled || (!lighting.enabled && !lighting.zones.is_empty()))
                .then_some(Message::ApplyLightingPreset(preset)),
        )
    };

    let presets_grid = column![
        text("Presets")
            .font(font_ui(Weight::Normal))
            .size(11)
            .color(sub_color),
        row![
            preset_button("Abyssal Jade", LightingPreset::AbyssalJade, 0x10B981),
            preset_button("Pelagic Current", LightingPreset::PelagicCurrent, 0x38BDF8),
        ]
        .spacing(6)
        .width(Length::Fill),
        row![
            preset_button("Neutral Studio", LightingPreset::NeutralStudio, 0xF0F5F3),
            preset_button("Stealth Mode", LightingPreset::StealthMode, 0x24302C),
        ]
        .spacing(6)
        .width(Length::Fill),
    ]
    .spacing(6)
    .width(Length::Fill);

    color_col = color_col.push(horizontal_rule(palette.border));
    color_col = color_col.push(presets_grid);

    let color_card = container(color_col)
        .width(Length::FillPortion(1))
        .padding(Padding::from([16, 18]))
        .style(section_card_style(palette, false));

    // Intensity panel (Brightness & Speed)
    let brightness_control: Element<'a, Message> = if controls_enabled {
        slider(
            5u8..=100u8,
            display_brightness,
            Message::LightingBrightnessChanged,
        )
        .step(5u8)
        .on_release(Message::LightingBrightnessReleased)
        .width(Length::Fill)
        .style(dpi_slider_style(palette))
        .into()
    } else {
        dimmed_bar((f32::from(display_brightness) - 5.0) / 95.0, palette)
    };

    let speed_is_fixed = active_effect == LightingEffect::Static;
    let speed_enabled = controls_enabled && !speed_is_fixed;
    let speed_label = if speed_is_fixed {
        "Fixed".to_owned()
    } else {
        format!("{display_speed}%")
    };

    let speed_control: Element<'a, Message> = if speed_enabled {
        slider(10u8..=100u8, display_speed, Message::LightingSpeedChanged)
            .step(5u8)
            .on_release(Message::LightingSpeedReleased)
            .width(Length::Fill)
            .style(dpi_slider_style(palette))
            .into()
    } else {
        dimmed_bar(
            if speed_is_fixed {
                0.0
            } else {
                (f32::from(display_speed) - 10.0) / 90.0
            },
            palette,
        )
    };

    let intensity_card = container(
        column![
            column![
                row![
                    text("Brightness")
                        .font(font_ui(Weight::Medium))
                        .size(13)
                        .color(label_color),
                    mixed_badge(mixed.brightness, palette),
                    Space::new().width(Length::Fill),
                    text(format!("{display_brightness}%"))
                        .font(font_mono(Weight::Semibold))
                        .size(13)
                        .color(label_color),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                brightness_control,
            ]
            .spacing(8),
            column![
                row![
                    text("Speed")
                        .font(font_ui(Weight::Medium))
                        .size(13)
                        .color(if speed_is_fixed {
                            palette.text_muted
                        } else {
                            label_color
                        }),
                    mixed_badge(mixed.speed && !speed_is_fixed, palette),
                    Space::new().width(Length::Fill),
                    text(speed_label)
                        .font(font_mono(Weight::Semibold))
                        .size(13)
                        .color(if speed_is_fixed {
                            palette.text_muted
                        } else {
                            label_color
                        }),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                speed_control,
            ]
            .spacing(8),
        ]
        .spacing(16)
        .width(Length::Fill),
    )
    .width(Length::FillPortion(1))
    .padding(Padding::from([16, 18]))
    .style(section_card_style(palette, false));

    let controls_row = row![color_card, intensity_card]
        .spacing(16)
        .width(Length::Fill);

    column![header, preview, controls_row]
        .spacing(18)
        .width(Length::Fill)
        .into()
}

fn dimmed_bar<'a>(ratio: f32, palette: Palette) -> Element<'a, Message> {
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled_units = (clamped * 1000.0).round() as u16;
    let remaining_units = 1000u16.saturating_sub(filled_units);

    let mut bar_row = row![].width(Length::Fill).height(Length::Fixed(8.0));
    if filled_units > 0 {
        bar_row = bar_row.push(
            container(Space::new())
                .width(Length::FillPortion(filled_units))
                .height(Length::Fill)
                .style(move |_theme| container::Style {
                    background: Some(palette.text_muted.scale_alpha(0.45).into()),
                    border: Border::default().rounded(4.0),
                    ..container::Style::default()
                }),
        );
    }
    if remaining_units > 0 {
        bar_row = bar_row.push(
            Space::new()
                .width(Length::FillPortion(remaining_units))
                .height(Length::Fill),
        );
    }

    container(bar_row)
        .width(Length::Fill)
        .height(Length::Fixed(8.0))
        .clip(true)
        .style(dpi_track_style(palette))
        .into()
}

fn rgb_to_hsv(rgb: RgbColor) -> (u16, u8, u8) {
    let r = f32::from(rgb.r) / 255.0;
    let g = f32::from(rgb.g) / 255.0;
    let b = f32::from(rgb.b) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta <= f32::EPSILON {
        0.0
    } else if (max - r).abs() <= f32::EPSILON {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= f32::EPSILON {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    let s = if max <= f32::EPSILON {
        0.0
    } else {
        (delta / max) * 100.0
    };
    let v = max * 100.0;
    (h.round() as u16 % 360, s.round() as u8, v.round() as u8)
}

fn hsv_to_rgb(h: u16, s: u8, v: u8) -> RgbColor {
    let h = f32::from(h % 360);
    let s = f32::from(s.min(100)) / 100.0;
    let v = f32::from(v.min(100)) / 100.0;
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = match (h / 60.0).floor() as u8 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    RgbColor {
        r: ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        g: ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        b: ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    }
}

fn hue_gradient_svg() -> Vec<u8> {
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 360 12" preserveAspectRatio="none">
  <defs>
    <linearGradient id="hue" x1="0%" y1="0%" x2="100%" y2="0%">
      <stop offset="0%" stop-color="#FF0000"/>
      <stop offset="16.6%" stop-color="#FFFF00"/>
      <stop offset="33.3%" stop-color="#00FF00"/>
      <stop offset="50%" stop-color="#00FFFF"/>
      <stop offset="66.6%" stop-color="#0000FF"/>
      <stop offset="83.3%" stop-color="#FF00FF"/>
      <stop offset="100%" stop-color="#FF0000"/>
    </linearGradient>
  </defs>
  <rect width="360" height="12" rx="6" fill="url(#hue)"/>
</svg>"##
        .to_vec()
}

fn saturation_gradient_svg(pure_hue_hex: &str) -> Vec<u8> {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 12" preserveAspectRatio="none">
  <defs>
    <linearGradient id="sat" x1="0%" y1="0%" x2="100%" y2="0%">
      <stop offset="0%" stop-color="#F0F5F3"/>
      <stop offset="100%" stop-color="{pure_hue_hex}"/>
    </linearGradient>
  </defs>
  <rect width="200" height="12" rx="6" fill="url(#sat)"/>
</svg>"##
    )
    .into_bytes()
}

fn zone_svg_color_and_opacity(
    lighting: &LightingSectionView,
    zone_index: usize,
    display_brightness: u8,
) -> (String, f32) {
    const OFF_HEX: &str = "#24302C";
    let Some(zone) = lighting.zones.get(zone_index) else {
        return (OFF_HEX.to_owned(), 0.0);
    };
    if !lighting.enabled || !zone.enabled {
        return (OFF_HEX.to_owned(), 0.85);
    }
    let hex = if zone.primary_color_hex.starts_with('#') {
        zone.primary_color_hex.clone()
    } else {
        format!("#{}", zone.primary_color_hex)
    };
    let brightness = display_brightness.clamp(5, 100);
    let opacity = (0.30 + 0.70 * (f32::from(brightness) / 100.0)).clamp(0.30, 1.0);
    (hex, opacity)
}

fn build_mouse_preview_svg(
    lighting: &LightingSectionView,
    display_brightness: u8,
    is_dark: bool,
) -> Vec<u8> {
    let body_fill = if is_dark { "#141B19" } else { "#E6ECEA" };
    let body_stroke = if is_dark { "#354540" } else { "#9FB0AA" };
    let seam_stroke = if is_dark { "#25322E" } else { "#BCCBC6" };
    let wheel_fill = if is_dark { "#0D1211" } else { "#C9D6D2" };

    let zone_count = lighting.zones.len();
    let (z0_hex, z0_op) = zone_svg_color_and_opacity(lighting, 0, display_brightness);
    let (z1_hex, z1_op) = zone_svg_color_and_opacity(lighting, 1, display_brightness);
    let (z2_hex, z2_op) = zone_svg_color_and_opacity(lighting, 2, display_brightness);

    let ambient_active = lighting.enabled && lighting.zones.iter().any(|z| z.enabled);
    let ambient_hex = if ambient_active {
        z0_hex.as_str()
    } else {
        "#000000"
    };
    let ambient_opacity = if ambient_active {
        (0.06 + 0.16 * (f32::from(display_brightness.clamp(5, 100)) / 100.0)).clamp(0.0, 0.22)
    } else {
        0.0
    };

    let mut zones_svg = String::new();

    // Zone 1 (scroll wheel ring)
    if zone_count >= 1 {
        let glow_op = if lighting.enabled && lighting.zones[0].enabled {
            (z0_op * 0.42).clamp(0.0, 0.50)
        } else {
            0.0
        };
        if glow_op > 0.0 {
            zones_svg.push_str(&format!(
                r##"<rect x="148" y="45" width="24" height="44" rx="12" fill="none" stroke="{z0_hex}" stroke-width="7" stroke-opacity="{glow_op:.2}"/>"##
            ));
        }
        zones_svg.push_str(&format!(
            r##"<rect x="150" y="47" width="20" height="40" rx="10" fill="{wheel_fill}" stroke="{z0_hex}" stroke-width="3.2" stroke-opacity="{z0_op:.2}"/>"##
        ));
    } else {
        zones_svg.push_str(&format!(
            r##"<rect x="151" y="48" width="18" height="38" rx="9" fill="{wheel_fill}" stroke="{seam_stroke}" stroke-width="1.5"/>"##
        ));
    }

    // Zone 2 (curved palm emblem arc)
    if zone_count >= 2 {
        let glow_op = if lighting.enabled && lighting.zones[1].enabled {
            (z1_op * 0.36).clamp(0.0, 0.45)
        } else {
            0.0
        };
        if glow_op > 0.0 {
            zones_svg.push_str(&format!(
                r##"<path d="M 136 168 Q 160 154 184 168" fill="none" stroke="{z1_hex}" stroke-width="7" stroke-linecap="round" stroke-opacity="{glow_op:.2}"/>"##
            ));
        }
        zones_svg.push_str(&format!(
            r##"<path d="M 136 168 Q 160 154 184 168" fill="none" stroke="{z1_hex}" stroke-width="3.2" stroke-linecap="round" stroke-opacity="{z1_op:.2}"/>"##
        ));
    }

    // Zone 3 (rear underglow rim)
    if zone_count >= 3 {
        let glow_op = if lighting.enabled && lighting.zones[2].enabled {
            (z2_op * 0.38).clamp(0.0, 0.45)
        } else {
            0.0
        };
        if glow_op > 0.0 {
            zones_svg.push_str(&format!(
                r##"<path d="M 124 202 Q 160 220 196 202" fill="none" stroke="{z2_hex}" stroke-width="7" stroke-linecap="round" stroke-opacity="{glow_op:.2}"/>"##
            ));
        }
        zones_svg.push_str(&format!(
            r##"<path d="M 124 202 Q 160 220 196 202" fill="none" stroke="{z2_hex}" stroke-width="3" stroke-linecap="round" stroke-opacity="{z2_op:.2}"/>"##
        ));
    }

    // Extra zones (4+) shown as clean side accents along the lower shell
    if zone_count >= 4 {
        for idx in 3..zone_count.min(6) {
            let (hex, op) = zone_svg_color_and_opacity(lighting, idx, display_brightness);
            let y = 128 + ((idx - 3) * 18) as u32;
            zones_svg.push_str(&format!(
                r##"<line x1="100" y1="{y}" x2="100" y2="{}" stroke="{hex}" stroke-width="2.5" stroke-linecap="round" stroke-opacity="{op:.2}"/>"##,
                y + 10
            ));
            zones_svg.push_str(&format!(
                r##"<line x1="220" y1="{y}" x2="220" y2="{}" stroke="{hex}" stroke-width="2.5" stroke-linecap="round" stroke-opacity="{op:.2}"/>"##,
                y + 10
            ));
        }
    }

    let doc = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 240">
  <defs>
    <radialGradient id="ambient" cx="50%" cy="50%" r="48%">
      <stop offset="0%" stop-color="{ambient_hex}" stop-opacity="{ambient_opacity:.2}"/>
      <stop offset="100%" stop-color="{ambient_hex}" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <ellipse cx="160" cy="122" rx="145" ry="112" fill="url(#ambient)"/>
  <path d="M 160 26 C 118 26 96 60 96 112 C 96 174 118 214 160 214 C 202 214 224 174 224 112 C 224 60 202 26 160 26 Z" fill="{body_fill}" stroke="{body_stroke}" stroke-width="1.8"/>
  <path d="M 160 26 L 160 94" stroke="{seam_stroke}" stroke-width="1.4"/>
  <path d="M 97 95 Q 160 104 223 95" fill="none" stroke="{seam_stroke}" stroke-width="1.4"/>
  {zones_svg}
</svg>"##
    );
    doc.into_bytes()
}

fn lighting_preview_card<'a>(
    lighting: &LightingSectionView,
    active_effect: LightingEffect,
    active_hex: &str,
    display_brightness: u8,
    palette: Palette,
) -> Element<'a, Message> {
    let is_dark = palette.bg.r < 0.5;
    let svg_bytes = build_mouse_preview_svg(lighting, display_brightness, is_dark);
    let preview_svg = svg::Svg::new(svg::Handle::from_memory(svg_bytes))
        .width(Length::Fill)
        .height(Length::Fixed(184.0))
        .content_fit(ContentFit::Contain);

    let zone_count = lighting.zones.len();
    let zone_label = if zone_count == 1 {
        "1 zone".to_owned()
    } else {
        format!("{zone_count} zones")
    };

    let left_caption = if lighting.enabled {
        format!(
            "{} · {active_hex} · {zone_label}",
            lighting_effect_label(active_effect)
        )
    } else {
        format!("Lighting off · {zone_label}")
    };

    let right_caption = if lighting.enabled {
        format!("Brightness {display_brightness}%")
    } else {
        "LEDs disabled".to_owned()
    };

    let card = container(
        column![
            container(preview_svg)
                .width(Length::Fill)
                .padding(Padding::from([12, 24]))
                .center_x(Length::Fill),
            horizontal_rule(palette.border),
            row![
                text(left_caption)
                    .font(font_mono(Weight::Normal))
                    .size(12)
                    .color(if lighting.enabled {
                        palette.text_secondary
                    } else {
                        palette.text_muted
                    }),
                Space::new().width(Length::Fill),
                text(right_caption)
                    .font(font_mono(Weight::Normal))
                    .size(12)
                    .color(palette.text_muted),
            ]
            .padding(Padding::from([10, 16]))
            .align_y(Alignment::Center),
        ]
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .style(lighting_preview_container_style(palette));

    column![
        card,
        text("Schematic preview · Actual LED positions may vary by device.")
            .font(font_ui(Weight::Normal))
            .size(11)
            .color(palette.text_muted),
    ]
    .spacing(6)
    .width(Length::Fill)
    .into()
}

fn polling_section<'a>(
    polling: &PollingSectionView,
    is_busy: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let header = text("Polling Rate")
        .font(font_display(Weight::Semibold))
        .size(15)
        .color(palette.text_primary);

    let body: Element<'a, Message> = if !polling.supported.is_empty() {
        let cols = if polling.supported.len() <= 4 { 2 } else { 4 };
        let mut grid = column![].spacing(8).width(Length::Fill);
        for chunk in polling.supported.chunks(cols) {
            let mut tile_row = row![].spacing(8).width(Length::Fill);
            for item in chunk {
                let on_press = (polling.editable && !is_busy && !item.is_active)
                    .then_some(Message::SetPollingRate(item.hz));
                tile_row = tile_row.push(option_tile(
                    format!("{} Hz", item.hz),
                    item.is_active,
                    on_press,
                    palette,
                ));
            }
            for _ in 0..cols.saturating_sub(chunk.len()) {
                tile_row = tile_row.push(Space::new().width(Length::FillPortion(1)));
            }
            grid = grid.push(tile_row);
        }
        container(grid).max_width(420).width(Length::Fill).into()
    } else if let Some(hz) = polling.current_hz {
        container(read_only_tile(format!("{hz} Hz"), true, palette))
            .max_width(200)
            .width(Length::Fill)
            .into()
    } else {
        container(
            text("Polling rate is not reported by this device.")
                .font(font_ui(Weight::Normal))
                .size(13)
                .color(palette.text_secondary),
        )
        .width(Length::Fill)
        .padding(Padding::from([16, 18]))
        .style(section_card_style(palette, false))
        .into()
    };

    column![header, body].spacing(12).width(Length::Fill).into()
}

fn option_tile<'a>(
    label: String,
    active: bool,
    on_press: Option<Message>,
    palette: Palette,
) -> Element<'a, Message> {
    button(
        container(
            text(label)
                .font(font_mono(if active {
                    Weight::Semibold
                } else {
                    Weight::Normal
                }))
                .size(13)
                .wrapping(Wrapping::None),
        )
        .width(Length::Fill)
        .center_x(Length::Fill),
    )
    .width(Length::FillPortion(1))
    .padding(Padding::from([10, 12]))
    .style(option_tile_button_style(palette, active))
    .on_press_maybe(on_press)
    .into()
}

fn read_only_tile<'a>(label: String, active: bool, palette: Palette) -> Element<'a, Message> {
    container(
        text(label)
            .font(font_mono(if active {
                Weight::Semibold
            } else {
                Weight::Normal
            }))
            .size(13)
            .wrapping(Wrapping::None),
    )
    .width(Length::FillPortion(1))
    .padding(Padding::from([10, 12]))
    .center_x(Length::FillPortion(1))
    .style(read_only_tile_style(palette, active))
    .into()
}

fn right_inspector<'a>(
    model: &MouseDetailModel,
    inspection: &'a InspectionState,
    edit: &'a DetailEditState,
    is_busy: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let mut col = column![
        column![
            text("Hardware Inspector")
                .font(font_display(Weight::Semibold))
                .size(14)
                .color(palette.text_primary),
            text("Hardware telemetry & controls")
                .font(font_ui(Weight::Normal))
                .size(12)
                .color(palette.text_muted),
        ]
        .spacing(2),
    ]
    .spacing(16)
    .width(Length::Fill);

    match inspection {
        InspectionState::Loading => {
            col = col.push(horizontal_rule(palette.border));
            col = col.push(
                text("Waiting for telemetry…")
                    .font(font_ui(Weight::Normal))
                    .size(12)
                    .color(palette.text_secondary),
            );
            col = col.push(horizontal_rule(palette.border));
            col = col.push(inspector_device_info(model, palette));
        }
        InspectionState::Error(_) => {
            col = col.push(horizontal_rule(palette.border));
            col = col.push(
                text("Inspection unavailable")
                    .font(font_ui(Weight::Normal))
                    .size(12)
                    .color(palette.text_secondary),
            );
            col = col.push(horizontal_rule(palette.border));
            col = col.push(inspector_device_info(model, palette));
        }
        InspectionState::Loaded(_)
            if edit.active_tab == DetailTab::Mapping && model.has_button_mapping =>
        {
            col = col.push(horizontal_rule(palette.border));
            col = col.push(mapping_inspector_section(
                model.profile.as_ref(),
                edit,
                is_busy,
                palette,
            ));
            col = col.push(horizontal_rule(palette.border));
            col = col.push(inspector_device_info(model, palette));
        }
        InspectionState::Loaded(_)
            if edit.active_tab == DetailTab::Lighting && model.lighting.has_lighting =>
        {
            col = col.push(horizontal_rule(palette.border));
            col = col.push(lighting_inspector_section(
                &model.lighting,
                model.profile.as_ref(),
                edit,
                is_busy,
                palette,
            ));
            col = col.push(horizontal_rule(palette.border));
            col = col.push(inspector_device_info(model, palette));
        }
        InspectionState::Loaded(_) => {
            if let Some(bat) = &model.battery {
                col = col.push(horizontal_rule(palette.border));
                let mut bat_col = column![
                    inspector_section_title("BATTERY", palette),
                    text(bat.detail_label.clone())
                        .font(font_mono(Weight::Medium))
                        .size(13)
                        .color(battery_color(bat.severity, palette)),
                ]
                .spacing(6);
                if let Some(level) = &bat.level_label {
                    bat_col = bat_col.push(inspector_kv("Level", level.clone(), palette, false));
                }
                col = col.push(bat_col);
            }

            if let Some(profile) = &model.profile {
                col = col.push(horizontal_rule(palette.border));
                let mut prof_col =
                    column![inspector_section_title("ON-BOARD PROFILE", palette)].spacing(6);
                if let Some(slot) = &profile.slot_label {
                    prof_col =
                        prof_col.push(inspector_kv("Active Profile", slot.clone(), palette, true));
                }
                if let Some(name) = &profile.name {
                    prof_col = prof_col.push(inspector_kv("Name", name.clone(), palette, false));
                }
                if profile.supports_profile_mode {
                    prof_col = prof_col.push(profile_mode_toggle(profile, is_busy, palette));
                } else if let Some(mode) = &profile.mode_label {
                    prof_col = prof_col.push(inspector_kv("Mode", mode.clone(), palette, false));
                }
                if profile.supports_onboard_save {
                    if edit.has_unsaved_onboard_changes {
                        prof_col = prof_col.push(
                            text("Runtime changes are temporary until saved to device memory.")
                                .font(font_ui(Weight::Normal))
                                .size(11)
                                .color(palette.status_warn),
                        );
                    } else {
                        prof_col = prof_col.push(
                            text("Changes are temporary until saved to onboard memory.")
                                .font(font_ui(Weight::Normal))
                                .size(11)
                                .color(palette.text_muted),
                        );
                    }
                    prof_col = prof_col.push(onboard_save_control(profile, edit, is_busy, palette));
                }
                col = col.push(prof_col);
            }

            if !model.firmware_rows.is_empty() {
                col = col.push(horizontal_rule(palette.border));
                let mut fw_col = column![inspector_section_title("FIRMWARE", palette)].spacing(6);
                for row_item in &model.firmware_rows {
                    fw_col = fw_col.push(inspector_kv(
                        &row_item.entity_label,
                        row_item.version_label.clone(),
                        palette,
                        true,
                    ));
                }
                col = col.push(fw_col);
            }

            col = col.push(horizontal_rule(palette.border));
            col = col.push(inspector_device_info(model, palette));

            col = col.push(horizontal_rule(palette.border));
            let mut cap_col = column![inspector_section_title("CAPABILITIES", palette)].spacing(5);
            if model.capabilities.is_empty() {
                cap_col = cap_col.push(
                    text("None reported")
                        .font(font_ui(Weight::Normal))
                        .size(12)
                        .color(palette.text_muted),
                );
            } else {
                for cap in &model.capabilities {
                    cap_col = cap_col.push(
                        text(cap.clone())
                            .font(font_ui(Weight::Normal))
                            .size(12)
                            .color(palette.text_secondary),
                    );
                }
            }
            col = col.push(cap_col);

            if !model.warnings.is_empty() {
                col = col.push(horizontal_rule(palette.border));
                let mut warn_col = column![inspector_section_title("WARNINGS", palette)].spacing(5);
                for warning in &model.warnings {
                    warn_col = warn_col.push(
                        text(warning.clone())
                            .font(font_ui(Weight::Normal))
                            .size(12)
                            .color(palette.status_warn),
                    );
                }
                col = col.push(warn_col);
            }
        }
    }

    let content = scrollable(
        container(col)
            .width(Length::Fill)
            .padding(Padding::from([18, 18])),
    )
    .width(Length::Fill)
    .height(Length::Fill);

    container(content)
        .width(Length::Fixed(INSPECTOR_WIDTH))
        .height(Length::Fill)
        .style(inspector_container_style(palette))
        .into()
}

fn profile_mode_toggle<'a>(
    profile: &ProfileView,
    is_busy: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let is_onboard = profile.current_mode == Some(ProfileMode::Onboard);
    let is_host = profile.current_mode == Some(ProfileMode::Host);

    let onboard_btn = button(
        text("Onboard")
            .font(font_ui(Weight::Medium))
            .size(11)
            .wrapping(Wrapping::None),
    )
    .padding(Padding::from([5, 10]))
    .style(segmented_tab_style(palette, is_onboard))
    .on_press_maybe(
        (!is_busy && !is_onboard).then_some(Message::SetProfileMode(ProfileMode::Onboard)),
    );

    let host_btn = button(
        text("Host")
            .font(font_ui(Weight::Medium))
            .size(11)
            .wrapping(Wrapping::None),
    )
    .padding(Padding::from([5, 10]))
    .style(segmented_tab_style(palette, is_host))
    .on_press_maybe((!is_busy && !is_host).then_some(Message::SetProfileMode(ProfileMode::Host)));

    let toggle = container(
        row![onboard_btn, host_btn]
            .spacing(3)
            .align_y(Alignment::Center),
    )
    .padding(3)
    .style(segmented_bar_style(palette));

    row![
        text("Mode")
            .font(font_ui(Weight::Normal))
            .size(12)
            .color(palette.text_secondary),
        Space::new().width(Length::Fill),
        toggle,
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

fn onboard_save_control<'a>(
    profile: &ProfileView,
    edit: &'a DetailEditState,
    is_busy: bool,
    palette: Palette,
) -> Element<'a, Message> {
    if edit.confirming_onboard_save {
        let selected_slot = edit
            .selected_onboard_slot
            .filter(|&s| s > 0)
            .or_else(|| profile.active_slot.filter(|&s| s > 0))
            .unwrap_or(1);
        let slot_count = profile.slot_count.unwrap_or(1).max(selected_slot);
        let prompt = format!("Overwrite Profile {selected_slot}?");
        let confirm_label = format!("Overwrite Profile {selected_slot}");

        let mut confirm_col = column![
            text(prompt)
                .font(font_ui(Weight::Semibold))
                .size(12)
                .color(palette.text_primary),
        ]
        .spacing(8)
        .width(Length::Fill);

        if slot_count > 1 {
            let mut slot_row = row![].spacing(6).align_y(Alignment::Center);
            for slot in 1..=slot_count {
                let is_selected = slot == selected_slot;
                slot_row = slot_row.push(
                    button(
                        text(format!("Profile {slot}"))
                            .font(font_mono(if is_selected {
                                Weight::Semibold
                            } else {
                                Weight::Normal
                            }))
                            .size(11)
                            .wrapping(Wrapping::None),
                    )
                    .padding(Padding::from([5, 8]))
                    .style(segmented_tab_style(palette, is_selected))
                    .on_press_maybe((!is_busy).then_some(Message::SelectOnboardSlot(slot))),
                );
            }
            confirm_col = confirm_col.push(
                column![
                    text("Target profile")
                        .font(font_ui(Weight::Normal))
                        .size(11)
                        .color(palette.text_muted),
                    slot_row,
                ]
                .spacing(4)
                .width(Length::Fill),
            );
        }

        if profile.current_mode == Some(ProfileMode::Host) {
            confirm_col = confirm_col.push(
                text("Host mode is active. Saved settings write to onboard memory and take effect when you switch to Onboard mode.")
                    .font(font_ui(Weight::Normal))
                    .size(11)
                    .color(palette.text_secondary),
            );
        }

        let cancel_btn = button(
            text("Cancel")
                .font(font_ui(Weight::Medium))
                .size(11)
                .wrapping(Wrapping::None),
        )
        .padding(Padding::from([6, 10]))
        .style(secondary_button_style(palette))
        .on_press_maybe((!is_busy).then_some(Message::CancelSaveToOnboard));

        let overwrite_btn = button(
            text(confirm_label)
                .font(font_ui(Weight::Medium))
                .size(11)
                .wrapping(Wrapping::None),
        )
        .padding(Padding::from([6, 10]))
        .style(primary_button_style(palette))
        .on_press_maybe((!is_busy).then_some(Message::ConfirmSaveToOnboard));

        confirm_col = confirm_col.push(
            row![cancel_btn, Space::new().width(Length::Fill), overwrite_btn]
                .spacing(8)
                .align_y(Alignment::Center)
                .width(Length::Fill),
        );

        container(confirm_col)
            .width(Length::Fill)
            .padding(Padding::from([10, 12]))
            .style(permission_banner_style(palette))
            .into()
    } else {
        button(
            container(
                text("Save to Onboard Memory")
                    .font(font_ui(Weight::Medium))
                    .size(12)
                    .wrapping(Wrapping::None),
            )
            .width(Length::Fill)
            .center_x(Length::Fill),
        )
        .width(Length::Fill)
        .padding(Padding::from([8, 12]))
        .style(primary_button_style(palette))
        .on_press_maybe((!is_busy).then_some(Message::RequestSaveToOnboard))
        .into()
    }
}

fn lighting_inspector_section<'a>(
    lighting: &LightingSectionView,
    profile: Option<&ProfileView>,
    edit: &'a DetailEditState,
    is_busy: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let selected_zone = edit
        .selected_lighting_zone
        .filter(|idx| lighting.zones.iter().any(|z| z.index == *idx));
    let active_zone = target_lighting_zone(lighting, selected_zone);
    let active_effect = active_zone.map(|z| z.effect).unwrap_or(LightingEffect::Off);
    let mixed = if selected_zone.is_none() && lighting.zones.len() > 1 {
        has_mixed_fields(&lighting.zones)
    } else {
        MixedLightingFields::default()
    };
    let controls_enabled = lighting.enabled && !is_busy && active_zone.is_some();

    let mut section = column![
        row![
            inspector_section_title("EFFECTS", palette),
            mixed_badge(mixed.effect, palette),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(8)
    .width(Length::Fill);

    for effect in LIGHTING_EFFECTS {
        let supported = active_zone.is_some_and(|z| z.supported_effects.contains(&effect));
        let is_active = lighting.enabled && active_effect == effect;
        let on_press = (controls_enabled && supported && !is_active)
            .then_some(Message::SelectLightingEffect(effect));
        section = section.push(
            button(
                row![
                    text(lighting_effect_label(effect))
                        .font(font_ui(Weight::Medium))
                        .size(12)
                        .color(if is_active {
                            palette.accent
                        } else if supported && lighting.enabled {
                            palette.text_primary
                        } else {
                            palette.text_muted
                        }),
                    Space::new().width(Length::Fill),
                    if is_active {
                        text("Active")
                            .font(font_mono(Weight::Medium))
                            .size(10)
                            .color(palette.accent)
                    } else if !supported {
                        text("Unsupported")
                            .font(font_ui(Weight::Normal))
                            .size(10)
                            .color(palette.text_muted)
                    } else {
                        text("")
                    },
                ]
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([7, 10]))
            .style(option_tile_button_style(palette, is_active))
            .on_press_maybe(on_press),
        );
    }

    section = section.push(horizontal_rule(palette.border));
    section = section.push(inspector_section_title("ON-BOARD MEMORY", palette));
    if lighting.onboard_supported
        && let Some(profile) = profile
        && profile.supports_onboard_save
    {
        section = section.push(onboard_save_control(profile, edit, is_busy, palette));
    } else {
        section = section.push(
            button(
                container(
                    text("Save to Onboard Memory")
                        .font(font_ui(Weight::Medium))
                        .size(12)
                        .wrapping(Wrapping::None),
                )
                .width(Length::Fill)
                .center_x(Length::Fill),
            )
            .width(Length::Fill)
            .padding(Padding::from([8, 12]))
            .style(secondary_button_style(palette))
            .on_press_maybe(None),
        );
        if !lighting.onboard_supported {
            section = section.push(
                text("Onboard lighting save is not supported on this device.")
                    .font(font_ui(Weight::Normal))
                    .size(11)
                    .color(palette.text_muted),
            );
        }
    }

    section.into()
}

fn inspector_section_title<'a>(title: &'a str, palette: Palette) -> Element<'a, Message> {
    text(title)
        .font(font_ui(Weight::Semibold))
        .size(11)
        .color(palette.text_muted)
        .into()
}

fn inspector_kv<'a>(
    label: &str,
    value: String,
    palette: Palette,
    mono: bool,
) -> Element<'a, Message> {
    row![
        text(label.to_owned())
            .font(font_ui(Weight::Normal))
            .size(12)
            .color(palette.text_secondary),
        Space::new().width(Length::Fill),
        text(value)
            .font(if mono {
                font_mono(Weight::Normal)
            } else {
                font_ui(Weight::Medium)
            })
            .size(12)
            .color(palette.text_primary),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

fn color_to_hex(color: Color) -> String {
    let r = (color.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (color.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (color.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn build_mouse_mapping_svg(palette: Palette) -> Vec<u8> {
    let fill = color_to_hex(palette.surface_1);
    let body = color_to_hex(palette.surface_2);
    let stroke = color_to_hex(palette.text_muted);
    let seam = color_to_hex(palette.border);
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 280 340">
  <rect x="0" y="0" width="280" height="340" rx="14" fill="{fill}" />
  <rect x="64" y="24" width="152" height="292" rx="76" fill="{body}" stroke="{stroke}" stroke-width="2" />
  <line x1="140" y1="24" x2="140" y2="128" stroke="{seam}" stroke-width="1.5" />
  <path d="M64 128 Q140 144 216 128" fill="none" stroke="{seam}" stroke-width="1.5" />
  <rect x="129" y="54" width="22" height="44" rx="11" fill="{fill}" stroke="{stroke}" stroke-width="1.5" />
  <rect x="52" y="112" width="14" height="50" rx="7" fill="{body}" stroke="{stroke}" stroke-width="1.5" />
  <rect x="52" y="170" width="14" height="50" rx="7" fill="{body}" stroke="{stroke}" stroke-width="1.5" />
  <rect x="131" y="144" width="18" height="24" rx="6" fill="{fill}" stroke="{seam}" stroke-width="1.5" />
</svg>"##
    )
    .into_bytes()
}

fn hotspot_button_widget<'a>(
    hotspot: MouseHotspot,
    btn: &ButtonInfo,
    is_selected: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let (short_label, width, height, pad_top, pad_left) = match hotspot {
        MouseHotspot::Left => ("LMB", 52.0, 28.0, 62.0, 74.0),
        MouseHotspot::Right => ("RMB", 52.0, 28.0, 62.0, 154.0),
        MouseHotspot::Middle => ("MMB", 44.0, 24.0, 64.0, 118.0),
        MouseHotspot::DpiCycle => ("DPI", 44.0, 22.0, 145.0, 118.0),
        MouseHotspot::Forward => ("FWD", 46.0, 26.0, 124.0, 6.0),
        MouseHotspot::Back => ("BACK", 46.0, 26.0, 182.0, 6.0),
    };

    let marker = if btn.remapped_to.is_some() {
        format!("{short_label}*")
    } else {
        short_label.to_owned()
    };

    let chip = button(
        container(
            text(marker)
                .font(font_mono(Weight::Semibold))
                .size(11)
                .wrapping(Wrapping::None),
        )
        .center_x(Length::Fill)
        .center_y(Length::Fill),
    )
    .width(width)
    .height(height)
    .padding(0)
    .style(option_tile_button_style(palette, is_selected))
    .on_press(Message::SelectButton(btn.cid));

    container(chip)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top: pad_top,
            right: 0.0,
            bottom: 0.0,
            left: pad_left,
        })
        .into()
}

fn mapping_section<'a>(
    edit: &'a DetailEditState,
    profile: Option<&ProfileView>,
    palette: Palette,
) -> Element<'a, Message> {
    let header = column![
        text("Button Mapping")
            .font(font_display(Weight::Semibold))
            .size(15)
            .color(palette.text_primary),
        text(
            "Select a control on the diagram or from the extra buttons list to inspect or remap it."
        )
        .font(font_ui(Weight::Normal))
        .size(12)
        .color(palette.text_secondary),
    ]
    .spacing(3);

    let body: Element<'a, Message> = match &edit.buttons_state {
        ButtonsLoadState::Idle | ButtonsLoadState::Loading => container(
            text("Loading device buttons…")
                .font(font_ui(Weight::Normal))
                .size(13)
                .color(palette.text_secondary),
        )
        .width(Length::Fill)
        .padding(Padding::from([36, 16]))
        .center_x(Length::Fill)
        .into(),
        ButtonsLoadState::Failed(err) => container(
            column![
                text("Could not load buttons")
                    .font(font_display(Weight::Semibold))
                    .size(14)
                    .color(palette.text_primary),
                text(err.clone())
                    .font(font_ui(Weight::Normal))
                    .size(12)
                    .color(palette.text_secondary),
                button(text("Retry").font(font_ui(Weight::Medium)).size(12))
                    .padding(Padding::from([7, 14]))
                    .style(secondary_button_style(palette))
                    .on_press(Message::RetryLoadButtons),
            ]
            .spacing(10)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding(Padding::from([28, 16]))
        .center_x(Length::Fill)
        .into(),
        ButtonsLoadState::Loaded(buttons) if buttons.is_empty() => container(
            text("No configurable buttons reported by this device.")
                .font(font_ui(Weight::Normal))
                .size(13)
                .color(palette.text_secondary),
        )
        .width(Length::Fill)
        .padding(Padding::from([36, 16]))
        .center_x(Length::Fill)
        .into(),
        ButtonsLoadState::Loaded(buttons) => {
            let layout = classify_buttons(buttons);
            let svg_handle = svg::Handle::from_memory(build_mouse_mapping_svg(palette));
            let base_svg: Element<'a, Message> = svg(svg_handle)
                .width(280)
                .height(340)
                .content_fit(ContentFit::Contain)
                .into();

            let mut layers: Vec<Element<'a, Message>> = vec![base_svg];
            for (hotspot, btn) in &layout.hotspots {
                let is_selected = edit.selected_button_cid == Some(btn.cid);
                layers.push(hotspot_button_widget(*hotspot, btn, is_selected, palette));
            }

            let diagram = container(stack(layers).width(280).height(340))
                .width(Length::Fill)
                .center_x(Length::Fill)
                .padding(Padding::from([12, 0]));

            let mut content = column![diagram].spacing(18).width(Length::Fill);

            if !layout.extras.is_empty() {
                content = content.push(horizontal_rule(palette.border));
                content = content.push(
                    text("Extra buttons")
                        .font(font_display(Weight::Semibold))
                        .size(13)
                        .color(palette.text_primary),
                );
                let mut rows_col = column![].spacing(8).width(Length::Fill);
                for pair in layout.extras.chunks(2) {
                    let mut grid_row = row![].spacing(8).width(Length::Fill);
                    for btn in pair {
                        let is_selected = edit.selected_button_cid == Some(btn.cid);
                        let tile = button(
                            column![
                                row![
                                    text(button_display_label(btn))
                                        .font(font_ui(Weight::Medium))
                                        .size(12)
                                        .wrapping(Wrapping::None),
                                    Space::new().width(Length::Fill),
                                    text(format!("0x{:04X}", btn.cid))
                                        .font(font_mono(Weight::Normal))
                                        .size(11)
                                        .color(palette.text_muted),
                                ]
                                .align_y(Alignment::Center)
                                .width(Length::Fill),
                                text(button_target_summary(btn, buttons))
                                    .font(font_mono(Weight::Normal))
                                    .size(11)
                                    .color(if btn.remapped_to.is_some() {
                                        palette.accent
                                    } else {
                                        palette.text_secondary
                                    }),
                            ]
                            .spacing(3)
                            .width(Length::Fill),
                        )
                        .width(Length::FillPortion(1))
                        .padding(Padding::from([10, 12]))
                        .style(option_tile_button_style(palette, is_selected))
                        .on_press(Message::SelectButton(btn.cid));
                        grid_row = grid_row.push(tile);
                    }
                    if pair.len() == 1 {
                        grid_row = grid_row.push(Space::new().width(Length::FillPortion(1)));
                    }
                    rows_col = rows_col.push(grid_row);
                }
                content = content.push(rows_col);
            }

            let persistence_note = if profile.is_some_and(|p| p.supports_onboard_save) {
                "Remaps are saved locally (devices.json) and can be persisted to onboard memory from the right panel."
            } else {
                "Remaps are saved locally (devices.json) and re-applied automatically when HIDra opens."
            };
            content = content.push(
                text(persistence_note)
                    .font(font_ui(Weight::Normal))
                    .size(11)
                    .color(palette.text_muted),
            );

            content.into()
        }
    };

    container(column![header, body].spacing(16).width(Length::Fill))
        .width(Length::Fill)
        .padding(Padding::from([18, 20]))
        .style(section_card_style(palette, false))
        .into()
}

fn mapping_inspector_section<'a>(
    profile: Option<&ProfileView>,
    edit: &'a DetailEditState,
    is_busy: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let mut col = column![inspector_section_title("BUTTON INSPECTOR", palette)]
        .spacing(12)
        .width(Length::Fill);

    let ButtonsLoadState::Loaded(buttons) = &edit.buttons_state else {
        return col
            .push(
                text("Select a button once loaded.")
                    .font(font_ui(Weight::Normal))
                    .size(12)
                    .color(palette.text_secondary),
            )
            .into();
    };

    let Some(selected) = edit
        .selected_button_cid
        .and_then(|cid| buttons.iter().find(|b| b.cid == cid))
    else {
        return col
            .push(
                text("No button selected.")
                    .font(font_ui(Weight::Normal))
                    .size(12)
                    .color(palette.text_secondary),
            )
            .into();
    };

    col = col.push(
        column![
            row![
                text(button_display_label(selected))
                    .font(font_display(Weight::Semibold))
                    .size(14)
                    .color(palette.text_primary),
                Space::new().width(Length::Fill),
                text(format!("0x{:04X}", selected.cid))
                    .font(font_mono(Weight::Normal))
                    .size(11)
                    .color(palette.text_muted),
            ]
            .align_y(Alignment::Center)
            .width(Length::Fill),
            text(format!(
                "Current: {}",
                button_target_summary(selected, buttons)
            ))
            .font(font_mono(Weight::Normal))
            .size(11)
            .color(if selected.remapped_to.is_some() {
                palette.accent
            } else {
                palette.text_secondary
            }),
        ]
        .spacing(3),
    );

    if !selected.remappable {
        col = col.push(
            container(
                text("This button cannot be remapped by the device firmware.")
                    .font(font_ui(Weight::Normal))
                    .size(12)
                    .color(palette.text_secondary),
            )
            .width(Length::Fill)
            .padding(Padding::from([10, 12]))
            .style(read_only_tile_style(palette, false)),
        );
        return col.into();
    }

    let targets = compatible_remap_targets(selected, buttons);
    col = col.push(
        text("REMAP TO")
            .font(font_ui(Weight::Semibold))
            .size(10)
            .color(palette.text_muted),
    );

    if targets.is_empty() {
        col = col.push(
            text("No compatible target buttons reported.")
                .font(font_ui(Weight::Normal))
                .size(12)
                .color(palette.text_secondary),
        );
    } else {
        let mut target_list = column![].spacing(6).width(Length::Fill);
        for target in targets {
            let is_active = selected.remapped_to == Some(target.cid);
            let source_cid = selected.cid;
            let target_cid = target.cid;
            let btn = button(
                row![
                    text(button_display_label(target))
                        .font(font_ui(Weight::Medium))
                        .size(12)
                        .wrapping(Wrapping::None),
                    Space::new().width(Length::Fill),
                    text(format!("0x{:04X}", target.cid))
                        .font(font_mono(Weight::Normal))
                        .size(11)
                        .color(palette.text_muted),
                ]
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding(Padding::from([8, 10]))
            .style(option_tile_button_style(palette, is_active))
            .on_press_maybe((!is_busy && !is_active).then_some(Message::RemapButton {
                source_cid,
                target_cid,
            }));
            target_list = target_list.push(btn);
        }
        col = col.push(target_list);
    }

    let can_reset = selected.remapped_to.is_some() && !is_busy;
    col = col.push(
        button(
            container(
                text("Reset to default")
                    .font(font_ui(Weight::Medium))
                    .size(12)
                    .wrapping(Wrapping::None),
            )
            .width(Length::Fill)
            .center_x(Length::Fill),
        )
        .width(Length::Fill)
        .padding(Padding::from([8, 12]))
        .style(secondary_button_style(palette))
        .on_press_maybe(can_reset.then_some(Message::ResetButton {
            source_cid: selected.cid,
        })),
    );

    if let Some(prof) = profile
        && prof.supports_onboard_save
    {
        col = col.push(horizontal_rule(palette.border));
        let mut onboard_col = column![inspector_section_title("ONBOARD MEMORY", palette)]
            .spacing(8)
            .width(Length::Fill);

        let mode_note = match prof.current_mode {
            Some(ProfileMode::Host) => {
                "Host mode is active. Save to onboard memory so remaps persist when HIDra is closed."
            }
            _ => {
                "Button remaps are saved locally and applied on launch. Save to onboard memory to persist directly on the mouse."
            }
        };
        onboard_col = onboard_col.push(
            text(mode_note)
                .font(font_ui(Weight::Normal))
                .size(11)
                .color(palette.text_secondary),
        );
        onboard_col = onboard_col.push(onboard_save_control(prof, edit, is_busy, palette));
        col = col.push(onboard_col);
    }

    col = col.push(
        text("Macros and Shift layer are planned for a future release.")
            .font(font_ui(Weight::Normal))
            .size(11)
            .color(palette.text_muted),
    );

    col.into()
}

fn inspector_device_info<'a>(model: &MouseDetailModel, palette: Palette) -> Element<'a, Message> {
    let mut info_col = column![inspector_section_title("DEVICE INFO", palette)].spacing(6);
    if let Some(vendor) = &model.device_info.manufacturer {
        info_col = info_col.push(inspector_kv("Vendor", vendor.clone(), palette, false));
    }
    info_col = info_col.push(inspector_kv(
        "Protocol",
        model.device_info.protocol_detailed.clone(),
        palette,
        false,
    ));
    info_col = info_col.push(inspector_kv(
        "VID:PID",
        model.device_info.vid_pid.clone(),
        palette,
        true,
    ));
    if let Some(slot) = &model.device_info.slot_label {
        info_col = info_col.push(inspector_kv("Receiver", slot.clone(), palette, true));
    }
    info_col = info_col.push(inspector_kv(
        "Path",
        model.device_info.path.clone(),
        palette,
        true,
    ));
    info_col.into()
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
    use hidra_core::model::{DeviceProtocol, DeviceType, HidDevice, ProbeWarning};
    use rstest::rstest;

    fn sample_cards() -> Vec<DeviceCardModel> {
        vec![
            DeviceCardModel {
                id: "mouse:1".to_owned(),
                name: "Aero Pro Wireless".to_owned(),
                manufacturer: "Acme".to_owned(),
                vendor_id: 0x1234,
                product_id: 0x5678,
                protocol: DeviceProtocol::Vendor {
                    name: "VendorProto".to_owned(),
                    version: Some("VendorProto 4.5".to_owned()),
                },
                device_type: Some(DeviceType::Mouse),
                slot: Some(1),
                path: "/dev/hidraw0".to_owned(),
                media_kind: DeviceMediaKind::Photo(HardwarePhoto::Mouse),
                configurable: true,
            },
            DeviceCardModel {
                id: "mouse:2".to_owned(),
                name: "Travel Mouse".to_owned(),
                manufacturer: "Acme".to_owned(),
                vendor_id: 0x1234,
                product_id: 0x5679,
                protocol: DeviceProtocol::UsbHid,
                device_type: Some(DeviceType::Mouse),
                slot: None,
                path: "/dev/hidraw1".to_owned(),
                media_kind: DeviceMediaKind::Photo(HardwarePhoto::Mouse),
                configurable: false,
            },
            DeviceCardModel {
                id: "kbd:1".to_owned(),
                name: "Mechanical Keyboard".to_owned(),
                manufacturer: "Acme".to_owned(),
                vendor_id: 0x1234,
                product_id: 0x5680,
                protocol: DeviceProtocol::UsbHid,
                device_type: Some(DeviceType::Keyboard),
                slot: None,
                path: "/dev/hidraw2".to_owned(),
                media_kind: DeviceMediaKind::Photo(HardwarePhoto::Keyboard),
                configurable: false,
            },
        ]
    }

    fn full_inspection() -> DeviceInspection {
        DeviceInspection {
            device: InspectedDevice::Hid(HidDevice {
                id: "mouse:1".to_owned(),
                manufacturer: "Acme".to_owned(),
                model: "Aero Pro Wireless".to_owned(),
                vendor_id: 0x1234,
                product_id: 0x5678,
                protocol: DeviceProtocol::Vendor {
                    name: "VendorProto".to_owned(),
                    version: Some("VendorProto 4.5".to_owned()),
                },
                device_type: Some(DeviceType::Mouse),
                slot: Some(1),
                path: "/dev/hidraw0".to_owned(),
                warning: None,
                configurable: false,
            }),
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
            warnings: vec![ProbeWarning::ProbeTimeout],
        }
    }

    fn generic_inspection() -> DeviceInspection {
        DeviceInspection {
            device: InspectedDevice::Hid(HidDevice {
                id: "mouse:2".to_owned(),
                manufacturer: "Acme".to_owned(),
                model: "Travel Mouse".to_owned(),
                vendor_id: 0x1234,
                product_id: 0x5679,
                protocol: DeviceProtocol::UsbHid,
                device_type: Some(DeviceType::Mouse),
                slot: None,
                path: "/dev/hidraw1".to_owned(),
                warning: None,
                configurable: false,
            }),
            capabilities: vec![],
            telemetry: DeviceTelemetry::default(),
            warnings: vec![],
        }
    }

    #[rstest]
    #[case(ThemeMode::Dark)]
    #[case(ThemeMode::Light)]
    fn test_view_renders_all_inspection_states_in_dark_and_light(#[case] theme: ThemeMode) {
        let mut state = AppState::initial_state();
        state.theme = theme;
        state.is_refreshing = false;
        state.discovery = DiscoveryState::Loaded {
            devices: sample_cards(),
            has_permission_denied: false,
        };

        let states = [
            ("mouse:1", InspectionState::Loading),
            (
                "mouse:1",
                InspectionState::Loaded(Box::new(full_inspection())),
            ),
            (
                "mouse:2",
                InspectionState::Loaded(Box::new(generic_inspection())),
            ),
            (
                "mouse:1",
                InspectionState::Error("Device disconnected".to_owned()),
            ),
        ];

        let edit = DetailEditState::default();
        for (device_id, inspection) in &states {
            let _el = view(&state, device_id, inspection, &edit);
        }
    }

    #[rstest]
    #[case(ThemeMode::Dark)]
    #[case(ThemeMode::Light)]
    fn test_view_renders_editing_states_in_dark_and_light(#[case] theme: ThemeMode) {
        let mut state = AppState::initial_state();
        state.theme = theme;
        state.is_refreshing = false;
        state.discovery = DiscoveryState::Loaded {
            devices: sample_cards(),
            has_permission_denied: false,
        };
        let loaded = InspectionState::Loaded(Box::new(full_inspection()));

        let edits = [
            DetailEditState {
                is_applying: true,
                ..DetailEditState::default()
            },
            DetailEditState {
                is_saving_onboard: true,
                has_unsaved_onboard_changes: true,
                ..DetailEditState::default()
            },
            DetailEditState {
                confirming_onboard_save: true,
                has_unsaved_onboard_changes: true,
                ..DetailEditState::default()
            },
            DetailEditState {
                dpi_draft: Some(2400),
                feedback: Some(ActionFeedback {
                    kind: ActionFeedbackKind::Info,
                    messages: vec!["Volatile in onboard mode".to_owned()],
                }),
                ..DetailEditState::default()
            },
            DetailEditState {
                feedback: Some(ActionFeedback {
                    kind: ActionFeedbackKind::Error,
                    messages: vec!["Device disconnected".to_owned()],
                }),
                ..DetailEditState::default()
            },
        ];

        for edit in &edits {
            let _el = view(&state, "mouse:1", &loaded, edit);
        }
    }

    #[test]
    fn test_view_renders_degenerate_dpi_range_and_unknown_profile_mode_safely() {
        let mut state = AppState::initial_state();
        state.is_refreshing = false;
        state.discovery = DiscoveryState::Loaded {
            devices: sample_cards(),
            has_permission_denied: false,
        };
        let mut insp = full_inspection();
        insp.capabilities = vec![
            DeviceCapability::Dpi {
                min: Some(800),
                max: Some(800),
                step: Some(50),
                presets: vec![800],
            },
            DeviceCapability::OnboardProfiles {
                slot_count: Some(2),
            },
        ];
        insp.telemetry.dpi = Some(DpiTelemetry {
            current: 800,
            default: None,
            stages: None,
        });
        insp.telemetry.profile = Some(ProfileSummary {
            active_slot: Some(1),
            name: None,
            mode: Some(ProfileMode::Unknown(9)),
        });

        let loaded = InspectionState::Loaded(Box::new(insp));
        let edit = DetailEditState::default();
        let _el = view(&state, "mouse:1", &loaded, &edit);
    }

    #[test]
    fn test_app_view_dispatches_to_mouse_detail() {
        let mut state = AppState::initial_state();
        state.is_refreshing = false;
        state.discovery = DiscoveryState::Loaded {
            devices: sample_cards(),
            has_permission_denied: false,
        };
        state.screen = ActiveScreen::MouseDetail {
            device_id: "mouse:1".to_owned(),
            request_id: 1,
            inspection: InspectionState::Loaded(Box::new(full_inspection())),
            edit: crate::app::DetailEditState::default(),
        };

        let _el = state.view();
    }

    #[test]
    fn test_stage_header_left_slot_fills_available_width_without_squeezing_tabs() {
        let mut long_insp = full_inspection();
        if let InspectedDevice::Hid(ref mut dev) = long_insp.device {
            dev.model = "Ultra Long Wireless Gaming Mouse Pro Max Edition v2".to_owned();
        }
        let model = MouseDetailModel::from_inspection(&long_insp);
        let left = stage_header_identity(&model, ThemeMode::Dark.palette());
        assert_eq!(left.as_widget().size().width, Length::Fill);
    }

    #[rstest]
    #[case(ThemeMode::Dark)]
    #[case(ThemeMode::Light)]
    fn test_view_renders_multi_slot_dpi_editor_in_dark_and_light(#[case] theme: ThemeMode) {
        use hidra_core::capabilities::DpiStageConfig;

        let mut state = AppState::initial_state();
        state.theme = theme;
        state.is_refreshing = false;
        state.discovery = DiscoveryState::Loaded {
            devices: sample_cards(),
            has_permission_denied: false,
        };
        let mut insp = full_inspection();
        let stage_cfg = DpiStageConfig {
            slots: vec![Some(400), Some(800), Some(1600), Some(3200), None],
            default_index: 0,
            switched_index: Some(2),
            has_cycle_control: true,
            has_shift_control: true,
        };
        insp.telemetry.dpi = Some(DpiTelemetry {
            current: 800,
            default: Some(400),
            stages: Some(stage_cfg.clone()),
        });
        let loaded = InspectionState::Loaded(Box::new(insp));

        let edit_active = DetailEditState {
            dpi_stages_draft: Some(stage_cfg.clone()),
            selected_dpi_slot: 1,
            ..DetailEditState::default()
        };
        let _el = view(&state, "mouse:1", &loaded, &edit_active);

        let edit_off = DetailEditState {
            dpi_stages_draft: Some(stage_cfg),
            selected_dpi_slot: 4,
            ..DetailEditState::default()
        };
        let _el = view(&state, "mouse:1", &loaded, &edit_off);
    }

    #[test]
    fn test_preset_only_multi_slot_mouse_disables_slider_and_renders_presets() {
        use hidra_core::capabilities::DpiStageConfig;

        let mut state = AppState::initial_state();
        state.is_refreshing = false;
        state.discovery = DiscoveryState::Loaded {
            devices: sample_cards(),
            has_permission_denied: false,
        };
        let mut insp = full_inspection();
        insp.capabilities = vec![
            DeviceCapability::Dpi {
                min: Some(400),
                max: Some(3200),
                step: None,
                presets: vec![400, 800, 1600, 3200],
            },
            DeviceCapability::OnboardProfiles {
                slot_count: Some(2),
            },
        ];
        let stage_cfg = DpiStageConfig {
            slots: vec![Some(400), Some(800), None, None, None],
            default_index: 0,
            switched_index: None,
            has_cycle_control: true,
            has_shift_control: false,
        };
        insp.telemetry.dpi = Some(DpiTelemetry {
            current: 800,
            default: Some(400),
            stages: Some(stage_cfg.clone()),
        });

        let model = MouseDetailModel::from_inspection(&insp);
        assert!(
            !model.dpi.supports_slider(),
            "preset-only multi-slot mouse must not expose continuous slider"
        );
        assert_eq!(model.dpi.presets.len(), 4);

        let loaded = InspectionState::Loaded(Box::new(insp));
        let edit = DetailEditState {
            dpi_stages_draft: Some(stage_cfg),
            selected_dpi_slot: 1,
            ..DetailEditState::default()
        };
        let _el = view(&state, "mouse:1", &loaded, &edit);
    }

    fn lighting_inspection(
        enabled: bool,
        multi_zone: bool,
        effect: LightingEffect,
    ) -> DeviceInspection {
        use hidra_core::capabilities::{LightingTelemetry, LightingZoneInfo, LightingZoneState};

        let mut insp = full_inspection();
        insp.capabilities.push(DeviceCapability::Lighting);
        let supported = vec![
            LightingEffect::Off,
            LightingEffect::Static,
            LightingEffect::Breathing,
            LightingEffect::Wave,
            LightingEffect::Spectrum,
            LightingEffect::Reactive,
        ];
        let mut zones = vec![LightingZoneInfo {
            index: 0,
            name: "Scroll Wheel".to_owned(),
            supported_effects: supported.clone(),
            supports_per_zone_color: true,
        }];
        let mut states = vec![LightingZoneState {
            index: 0,
            enabled,
            effect,
            primary_color: Some(RgbColor {
                r: 0x10,
                g: 0xB9,
                b: 0x81,
            }),
            secondary_color: Some(RgbColor {
                r: 0x38,
                g: 0xBD,
                b: 0xF8,
            }),
            brightness: Some(80),
            speed: Some(50),
        }];
        if multi_zone {
            zones.push(LightingZoneInfo {
                index: 1,
                name: "Rear Emblem".to_owned(),
                supported_effects: supported,
                supports_per_zone_color: true,
            });
            states.push(LightingZoneState {
                index: 1,
                enabled,
                effect: LightingEffect::Static,
                primary_color: Some(RgbColor {
                    r: 0x38,
                    g: 0xBD,
                    b: 0xF8,
                }),
                secondary_color: None,
                brightness: Some(60),
                speed: Some(40),
            });
        }
        insp.telemetry.lighting = Some(LightingTelemetry {
            enabled,
            zones,
            states,
            sleep_on_idle_supported: true,
            sleep_on_idle_enabled: Some(true),
            onboard_supported: false,
        });
        insp
    }

    #[rstest]
    #[case(ThemeMode::Dark)]
    #[case(ThemeMode::Light)]
    fn test_view_renders_lighting_tab_states_in_dark_and_light(#[case] theme: ThemeMode) {
        let mut state = AppState::initial_state();
        state.theme = theme;
        state.is_refreshing = false;
        state.discovery = DiscoveryState::Loaded {
            devices: sample_cards(),
            has_permission_denied: false,
        };

        let cases = [
            (
                lighting_inspection(true, true, LightingEffect::Breathing),
                DetailEditState {
                    active_tab: DetailTab::Lighting,
                    selected_lighting_zone: None,
                    lighting_hex_draft: Some("#10B981".to_owned()),
                    lighting_brightness_draft: Some(75),
                    lighting_speed_draft: Some(55),
                    ..DetailEditState::default()
                },
            ),
            (
                lighting_inspection(true, false, LightingEffect::Static),
                DetailEditState {
                    active_tab: DetailTab::Lighting,
                    ..DetailEditState::default()
                },
            ),
            (
                lighting_inspection(true, true, LightingEffect::Spectrum),
                DetailEditState {
                    active_tab: DetailTab::Lighting,
                    selected_lighting_zone: Some(0),
                    ..DetailEditState::default()
                },
            ),
            (
                lighting_inspection(false, true, LightingEffect::Off),
                DetailEditState {
                    active_tab: DetailTab::Lighting,
                    ..DetailEditState::default()
                },
            ),
        ];

        for (insp, edit) in &cases {
            let model = MouseDetailModel::from_inspection(insp);
            assert!(model.lighting.has_lighting);
            assert!(
                model
                    .stage_footer_items
                    .contains(&model.lighting.footer_summary),
                "stage footer must include lighting summary"
            );
            let loaded = InspectionState::Loaded(Box::new(insp.clone()));
            let _el = view(&state, "mouse:1", &loaded, edit);
        }
    }

    #[test]
    fn test_lighting_tab_hidden_when_device_has_no_lighting_capability() {
        let insp = full_inspection();
        let model = MouseDetailModel::from_inspection(&insp);
        assert!(!model.lighting.has_lighting);
        assert!(
            model
                .stage_footer_items
                .iter()
                .all(|item| !item.starts_with("RGB:"))
        );
    }
}
