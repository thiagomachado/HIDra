use iced::font::Weight;
use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, slider, text};
use iced::{Alignment, Element, Length, Padding};

use crate::app::{DetailEditState, Message};
use crate::components::tile::option_tile;
use crate::mouse_detail_model::{DpiSectionView, DpiStagesView};
use crate::theme::{
    Palette, dpi_fill_style, dpi_slider_style, dpi_track_style, font_display, font_mono, font_ui,
    secondary_button_style, section_card_style,
};

pub(super) fn dpi_section<'a>(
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
