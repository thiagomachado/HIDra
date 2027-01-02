use hidra_core::capabilities::{LightingEffect, ProfileMode};
use iced::font::Weight;
use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length, Padding};

use crate::app::{ButtonsLoadState, DetailEditState, InspectionState, Message};
use crate::components::color::battery_color;
use crate::components::kv_row::inspector_kv;
use crate::components::section::inspector_section_title;
use crate::components::tile::mixed_badge;
use crate::mouse_detail_model::{
    DetailTab, LightingSectionView, MixedLightingFields, MouseDetailModel, ProfileView,
    button_display_label, button_target_summary, compatible_remap_targets, has_mixed_fields,
};
use crate::screens::chrome::horizontal_rule;
use crate::theme::{
    Palette, font_display, font_mono, font_ui, inspector_container_style, option_tile_button_style,
    permission_banner_style, primary_button_style, read_only_tile_style, secondary_button_style,
    segmented_bar_style, segmented_tab_style,
};

use super::lighting::{LIGHTING_EFFECTS, lighting_effect_label, target_lighting_zone};

const INSPECTOR_WIDTH: f32 = 300.0;

pub(super) fn right_inspector<'a>(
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
