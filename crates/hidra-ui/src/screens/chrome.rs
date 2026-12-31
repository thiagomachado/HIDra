use iced::font::Weight;
use iced::widget::{Space, button, column, container, row, rule, svg, text};
use iced::{Alignment, Color, Element, Length, Padding};

use crate::app::{AppState, Message};
use crate::assets::{brand_mark_color, icon_moon, icon_sun};
use crate::theme::{
    Palette, breadcrumb_button_style, font_display, font_ui, header_container_style,
    secondary_button_style,
};

pub const HEADER_HEIGHT: f32 = 52.0;

/// Renders a 1 px horizontal hairline divider.
pub fn horizontal_rule<'a>(color: Color) -> Element<'a, Message> {
    rule::horizontal(1)
        .style(move |_theme| rule::Style {
            color,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

/// Renders a 1 px vertical hairline divider.
pub fn vertical_rule<'a>(color: Color) -> Element<'a, Message> {
    rule::vertical(1)
        .style(move |_theme| rule::Style {
            color,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

/// Renders the shared 52 px application header bar with breadcrumb, Refresh, and Theme toggle.
pub fn header_bar<'a>(
    state: &'a AppState,
    context_label: impl Into<String>,
    is_busy: bool,
    busy_label: &'a str,
    home_clickable: bool,
) -> Element<'a, Message> {
    let palette: Palette = state.theme.palette();
    let dark = state.theme.is_dark();

    let brand_text = if home_clickable {
        text("HIDra").font(font_display(Weight::Bold)).size(15)
    } else {
        text("HIDra")
            .font(font_display(Weight::Bold))
            .size(15)
            .color(palette.text_primary)
    };

    let brand_content = row![svg(brand_mark_color(dark)).width(16).height(16), brand_text]
        .spacing(8)
        .align_y(Alignment::Center);

    let brand_node: Element<'a, Message> = if home_clickable {
        button(brand_content)
            .padding(Padding::from([4, 6]))
            .style(breadcrumb_button_style(palette))
            .on_press(Message::NavigateHome)
            .into()
    } else {
        brand_content.into()
    };

    let mut breadcrumb = row![].spacing(8).align_y(Alignment::Center);

    if home_clickable {
        let back_btn = button(text("←").font(font_ui(Weight::Medium)).size(14))
            .padding(Padding::from([5, 10]))
            .style(secondary_button_style(palette))
            .on_press(Message::NavigateHome);
        breadcrumb = breadcrumb.push(back_btn);
    }

    breadcrumb = breadcrumb
        .push(brand_node)
        .push(
            text("/")
                .font(font_ui(Weight::Normal))
                .size(13)
                .color(palette.text_muted),
        )
        .push(
            text(context_label.into())
                .font(font_ui(Weight::Medium))
                .size(13)
                .color(palette.text_secondary),
        );

    let (refresh_label, refresh_msg) = if is_busy {
        (busy_label, None)
    } else {
        ("Refresh", Some(Message::RefreshRequested))
    };

    let refresh_btn = button(text(refresh_label).font(font_ui(Weight::Medium)).size(13))
        .padding(Padding::from([7, 14]))
        .style(secondary_button_style(palette))
        .on_press_maybe(refresh_msg);

    let theme_icon = if dark { icon_sun() } else { icon_moon() };
    let theme_btn = button(
        svg(theme_icon)
            .width(16)
            .height(16)
            .style(move |_theme, _status| svg::Style {
                color: Some(palette.text_primary),
            }),
    )
    .padding(Padding::from([7, 9]))
    .style(secondary_button_style(palette))
    .on_press(Message::ToggleTheme);

    let bar_row = row![
        breadcrumb,
        Space::new().width(Length::Fill),
        row![refresh_btn, theme_btn]
            .spacing(8)
            .align_y(Alignment::Center),
    ]
    .width(Length::Fill)
    .align_y(Alignment::Center);

    let bar = container(bar_row)
        .width(Length::Fill)
        .height(Length::Fixed(HEADER_HEIGHT - 1.0))
        .padding(Padding::from([0, 24]))
        .align_y(Alignment::Center)
        .style(header_container_style(palette));

    column![bar, horizontal_rule(palette.border)]
        .width(Length::Fill)
        .into()
}
