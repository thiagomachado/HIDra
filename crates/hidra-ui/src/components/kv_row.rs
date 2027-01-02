use iced::font::Weight;
use iced::widget::{Space, row, text};
use iced::{Alignment, Element, Length};

use crate::theme::{Palette, font_mono, font_ui};

pub fn detail_row<'a, M: 'a>(
    label: &'a str,
    value: String,
    mono: bool,
    palette: Palette,
) -> Element<'a, M> {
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

pub fn inspector_kv<'a, M: 'a>(
    label: &str,
    value: String,
    palette: Palette,
    mono: bool,
) -> Element<'a, M> {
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
