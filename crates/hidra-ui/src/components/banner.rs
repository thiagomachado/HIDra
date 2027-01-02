use iced::font::Weight;
use iced::widget::{button, column, container, rich_text, row, span, text};
use iced::{Alignment, Element, Length, Padding};

use crate::theme::{
    Palette, error_banner_style, font_display, font_mono, font_ui, permission_banner_style,
    secondary_button_style,
};

pub fn permission_banner<'a, M: 'a>(palette: Palette) -> Element<'a, M> {
    let content = rich_text![
        span("Limited device access: ")
            .font(font_ui(Weight::Semibold))
            .color(palette.status_warn),
        span("some HID devices could not be probed. Install and enable the ")
            .font(font_ui(Weight::Normal))
            .color(palette.text_secondary),
        span("hidrad")
            .font(font_mono(Weight::Normal))
            .color(palette.text_primary),
        span(" daemon with ")
            .font(font_ui(Weight::Normal))
            .color(palette.text_secondary),
        span("sudo make install-daemon")
            .font(font_mono(Weight::Normal))
            .color(palette.text_primary),
        span(" and reload udev rules with ")
            .font(font_ui(Weight::Normal))
            .color(palette.text_secondary),
        span("sudo udevadm trigger --subsystem-match=hidraw")
            .font(font_mono(Weight::Normal))
            .color(palette.text_primary),
        span(".")
            .font(font_ui(Weight::Normal))
            .color(palette.text_secondary),
    ]
    .on_link_click(iced::never)
    .size(13);

    container(content)
        .width(Length::Fill)
        .padding(Padding::from([12, 16]))
        .style(permission_banner_style(palette))
        .into()
}

pub fn warnings_card<'a, M: 'a>(
    title: &'a str,
    warnings: impl IntoIterator<Item = String>,
    palette: Palette,
) -> Element<'a, M> {
    let mut rows = column![
        text(title)
            .font(font_display(Weight::Semibold))
            .size(16)
            .color(palette.status_warn),
    ]
    .spacing(8)
    .width(Length::Fill);

    for warning in warnings {
        rows = rows.push(
            text(warning)
                .font(font_ui(Weight::Normal))
                .size(13)
                .color(palette.text_primary),
        );
    }

    container(rows)
        .width(Length::Fill)
        .padding(Padding::from([16, 20]))
        .style(permission_banner_style(palette))
        .into()
}

pub fn warnings_banner<'a, M: 'a>(
    title: &'a str,
    warnings: &[String],
    palette: Palette,
) -> Element<'a, M> {
    let mut col = column![
        text(title)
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

pub fn feedback_banner<'a, M: Clone + 'a>(
    title: &'a str,
    messages: &[String],
    is_error: bool,
    on_copy: M,
    on_dismiss: M,
    palette: Palette,
) -> Element<'a, M> {
    let title_color = if is_error {
        palette.status_err
    } else {
        palette.status_warn
    };

    let mut msg_col = column![
        text(title)
            .font(font_ui(Weight::Semibold))
            .size(12)
            .color(title_color),
    ]
    .spacing(4)
    .width(Length::Fill);

    for message in messages {
        msg_col = msg_col.push(
            text(message.clone())
                .font(font_ui(Weight::Normal))
                .size(12)
                .color(palette.text_secondary),
        );
    }

    let copy_btn = button(text("Copy").font(font_ui(Weight::Medium)).size(11))
        .padding(Padding::from([5, 10]))
        .style(secondary_button_style(palette))
        .on_press(on_copy);

    let dismiss_btn = button(text("Dismiss").font(font_ui(Weight::Medium)).size(11))
        .padding(Padding::from([5, 10]))
        .style(secondary_button_style(palette))
        .on_press(on_dismiss);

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
