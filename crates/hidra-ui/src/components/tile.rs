use iced::font::Weight;
use iced::widget::text::Wrapping;
use iced::widget::{Space, button, container, text};
use iced::{Element, Length, Padding};

use crate::theme::{Palette, font_mono, font_ui, option_tile_button_style, read_only_tile_style};

pub fn option_tile<'a, M: Clone + 'a>(
    label: String,
    active: bool,
    on_press: Option<M>,
    palette: Palette,
) -> Element<'a, M> {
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

pub fn read_only_tile<'a, M: 'a>(label: String, active: bool, palette: Palette) -> Element<'a, M> {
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

pub fn mixed_badge<'a, M: 'a>(show: bool, palette: Palette) -> Element<'a, M> {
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
