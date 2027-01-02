mod dpi;
mod inspector;
mod lighting;
mod mapping;
mod polling;

use iced::font::Weight;
use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, image, row, scrollable, text};
use iced::{Alignment, Border, ContentFit, Element, Length, Padding};

use crate::app::{ActionFeedbackKind, AppState, DetailEditState, InspectionState, Message};
use crate::assets::{HardwarePhoto, hardware_image};
use crate::components::banner::{feedback_banner, warnings_banner};
use crate::components::color::battery_color;
use crate::mouse_detail_model::{DetailTab, DpiSectionView, MouseDetailModel, PollingSectionView};
use crate::screens::chrome::{
    DeviceRailFooter, device_rail, header_bar, horizontal_rule, vertical_rule,
};
use crate::theme::{
    Palette, font_display, font_mono, font_ui, media_slot_style, primary_button_style,
    segmented_bar_style, segmented_tab_style,
};

use self::dpi::dpi_section;
use self::inspector::right_inspector;
use self::lighting::lighting_section;
use self::mapping::mapping_section;
use self::polling::polling_section;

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
        device_rail(
            state,
            device_id,
            model.battery.as_ref().map(|b| b.short_label.clone()),
            Some(DeviceRailFooter {
                vid_pid: model.device_info.vid_pid.clone(),
                firmware: model.firmware_footer.clone(),
            }),
        ),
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
                let (title, is_error) = match feedback.kind {
                    ActionFeedbackKind::Info => ("Notice", false),
                    ActionFeedbackKind::Error => ("Action failed", true),
                };
                stage_col = stage_col.push(feedback_banner(
                    title,
                    &feedback.messages,
                    is_error,
                    Message::CopyFeedback(feedback.messages.join("\n")),
                    Message::DismissFeedback,
                    palette,
                ));
            }

            if !model.warnings.is_empty() {
                stage_col =
                    stage_col.push(warnings_banner("Device Warnings", &model.warnings, palette));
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

#[cfg(test)]
mod tests;
