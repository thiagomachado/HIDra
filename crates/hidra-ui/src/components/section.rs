use iced::font::Weight;
use iced::widget::{Space, button, column, container, row, text};
use iced::{Alignment, Element, Length, Padding};

use crate::theme::{
    Palette, font_display, font_mono, font_ui, primary_button_style, section_card_style,
};

pub fn section_header<'a, M: 'a>(title: &'a str, count: usize, palette: Palette) -> Element<'a, M> {
    row![
        text(title)
            .font(font_display(Weight::Semibold))
            .size(16)
            .color(palette.text_primary),
        text(format!("({count})"))
            .font(font_mono(Weight::Medium))
            .size(13)
            .color(palette.text_secondary),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}

pub fn section_empty_state<'a, M: 'a>(message: &'a str, palette: Palette) -> Element<'a, M> {
    container(
        text(message)
            .font(font_ui(Weight::Normal))
            .size(13)
            .color(palette.text_secondary),
    )
    .width(Length::Fill)
    .padding(Padding::from([20, 20]))
    .center_x(Length::Fill)
    .style(section_card_style(palette, false))
    .into()
}

pub fn centered_status_block<'a, M: Clone + 'a>(
    title: &'a str,
    body: &'a str,
    action_label: &'a str,
    on_action: Option<M>,
    palette: Palette,
) -> Element<'a, M> {
    let block = column![
        text(title)
            .font(font_display(Weight::Semibold))
            .size(18)
            .color(palette.text_primary)
            .align_x(Alignment::Center),
        text(body)
            .font(font_ui(Weight::Normal))
            .size(14)
            .color(palette.text_secondary)
            .align_x(Alignment::Center),
        Space::new().height(8),
        button(text(action_label).font(font_ui(Weight::Medium)).size(13))
            .padding(Padding::from([10, 20]))
            .style(primary_button_style(palette))
            .on_press_maybe(on_action),
    ]
    .spacing(8)
    .align_x(Alignment::Center);

    container(block)
        .max_width(420)
        .width(Length::Fill)
        .padding(Padding::from([24, 0]))
        .center_x(Length::Fill)
        .into()
}

pub fn inspector_section_title<'a, M: 'a>(title: &'a str, palette: Palette) -> Element<'a, M> {
    text(title)
        .font(font_ui(Weight::Semibold))
        .size(11)
        .color(palette.text_muted)
        .into()
}
