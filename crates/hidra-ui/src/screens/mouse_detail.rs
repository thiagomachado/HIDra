use hidra_core::capabilities::ProfileMode;
use iced::font::Weight;
use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, image, row, scrollable, slider, text};
use iced::{Alignment, Border, Color, ContentFit, Element, Length, Padding};

use crate::app::{
    ActionFeedback, ActionFeedbackKind, AppState, DetailEditState, InspectionState, Message,
};
use crate::assets::{HardwarePhoto, hardware_image};
use crate::model::DeviceCardModel;
use crate::mouse_detail_model::{
    BatterySeverity, DpiSectionView, DpiStagesView, MouseDetailModel, PollingSectionView,
    ProfileView,
};
use crate::screens::chrome::{header_bar, horizontal_rule, vertical_rule};
use crate::theme::{
    Palette, dpi_fill_style, dpi_slider_style, dpi_track_style, error_banner_style, font_display,
    font_mono, font_ui, inspector_container_style, media_slot_style, option_tile_button_style,
    permission_banner_style, primary_button_style, rail_container_style, rail_item_style,
    read_only_tile_style, secondary_button_style, section_card_style, segmented_bar_style,
    segmented_tab_style,
};

const RAIL_WIDTH: f32 = 240.0;
const INSPECTOR_WIDTH: f32 = 300.0;
const THUMB_SIZE: f32 = 48.0;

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
    let mut device_list = column![
        text("CONNECTED DEVICES")
            .font(font_ui(Weight::Semibold))
            .size(11)
            .color(palette.text_muted),
    ]
    .spacing(6)
    .width(Length::Fill);

    for device in state.discovered_devices() {
        let is_active = device.id == active_device_id;
        let active_battery = if is_active {
            model.battery.as_ref().map(|b| b.short_label.clone())
        } else {
            None
        };
        device_list =
            device_list.push(rail_device_item(device, is_active, active_battery, palette));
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
    } else if device.is_mouse() {
        palette.text_secondary
    } else {
        palette.text_muted
    };

    let title_color = if is_active {
        palette.text_primary
    } else if device.is_mouse() {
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

    let on_press =
        (device.is_mouse() || is_active).then(|| Message::SelectDevice(device.id.clone()));

    button(item_body)
        .width(Length::Fill)
        .padding(Padding::from([8, 10]))
        .clip(true)
        .style(rail_item_style(palette, is_active))
        .on_press_maybe(on_press)
        .into()
}

fn center_stage<'a>(
    model: &MouseDetailModel,
    inspection: &'a InspectionState,
    edit: &'a DetailEditState,
    is_busy: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let header = stage_header(model, palette);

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

            stage_col = stage_col.push(dpi_section(&model.dpi, edit, is_busy, palette));
            stage_col = stage_col.push(polling_section(&model.polling, is_busy, palette));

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

fn stage_header<'a>(model: &MouseDetailModel, palette: Palette) -> Element<'a, Message> {
    let mapping_tab = button(
        text("Mapping")
            .font(font_ui(Weight::Medium))
            .size(13)
            .wrapping(Wrapping::None),
    )
    .padding(Padding::from([7, 14]))
    .style(segmented_tab_style(palette, false))
    .on_press_maybe(None);

    let sensor_tab = button(
        text("Sensor & DPI")
            .font(font_ui(Weight::Medium))
            .size(13)
            .wrapping(Wrapping::None),
    )
    .padding(Padding::from([7, 14]))
    .style(segmented_tab_style(palette, true));

    let sub_tabs = container(
        row![mapping_tab, sensor_tab]
            .spacing(4)
            .align_y(Alignment::Center),
    )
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

    let dismiss_btn = button(text("Dismiss").font(font_ui(Weight::Medium)).size(11))
        .padding(Padding::from([5, 10]))
        .style(secondary_button_style(palette))
        .on_press(Message::DismissFeedback);

    let body = row![msg_col, dismiss_btn]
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
}
