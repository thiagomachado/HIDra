use hidra_core::session::ButtonInfo;
use iced::font::Weight;
use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, stack, svg, text};
use iced::{Alignment, ContentFit, Element, Length, Padding};

use crate::app::{ButtonsLoadState, DetailEditState, Message};
use crate::components::color::color_to_hex;
use crate::mouse_detail_model::{
    MouseHotspot, ProfileView, button_display_label, button_target_summary, classify_buttons,
};
use crate::screens::chrome::horizontal_rule;
use crate::theme::{
    Palette, font_display, font_mono, font_ui, option_tile_button_style, secondary_button_style,
    section_card_style,
};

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

pub(super) fn mapping_section<'a>(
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
