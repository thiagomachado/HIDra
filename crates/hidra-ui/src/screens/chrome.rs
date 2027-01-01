use iced::font::Weight;
use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, rule, scrollable, svg, text};
use iced::{Alignment, Color, Element, Length, Padding};

use crate::app::{AppState, Message};
use crate::assets::{brand_mark_color, icon_moon, icon_sun};
use crate::model::{DeviceCardModel, partition_cards};
use crate::screens::home::unsupported_chevron;
use crate::theme::{
    Palette, breadcrumb_button_style, font_display, font_mono, font_ui, header_container_style,
    rail_container_style, rail_item_style, secondary_button_style,
};

pub const HEADER_HEIGHT: f32 = 52.0;
pub const RAIL_WIDTH: f32 = 240.0;

/// Optional technical summary rendered at the bottom of [`device_rail`].
pub struct DeviceRailFooter {
    pub vid_pid: String,
    pub firmware: Option<String>,
}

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

/// Renders the shared 240 px left device navigation rail grouped into Editable, Read-only,
/// and collapsible Unsupported sections for any detail or inspect screen.
pub fn device_rail<'a>(
    state: &'a AppState,
    active_device_id: &'a str,
    active_battery: Option<String>,
    footer_info: Option<DeviceRailFooter>,
) -> Element<'a, Message> {
    let palette = state.theme.palette();
    let sections = partition_cards(state.discovered_devices());
    let mut device_list = column![].spacing(6).width(Length::Fill);

    if !sections.editable.is_empty() {
        device_list = device_list.push(rail_section_label("EDITABLE", palette));
        for device in &sections.editable {
            let is_active = device.id == active_device_id;
            let bat = is_active.then(|| active_battery.clone()).flatten();
            device_list = device_list.push(rail_device_item(device, is_active, bat, palette));
        }
    }

    if !sections.read_only.is_empty() {
        if !sections.editable.is_empty() {
            device_list = device_list.push(Space::new().height(8));
        }
        device_list = device_list.push(rail_section_label("READ-ONLY", palette));
        for device in &sections.read_only {
            let is_active = device.id == active_device_id;
            let bat = is_active.then(|| active_battery.clone()).flatten();
            device_list = device_list.push(rail_device_item(device, is_active, bat, palette));
        }
    }

    if !sections.unsupported.is_empty() {
        if !sections.editable.is_empty() || !sections.read_only.is_empty() {
            device_list = device_list.push(Space::new().height(8));
        }
        let header = row![
            text(unsupported_chevron(state.unsupported_expanded))
                .font(font_mono(Weight::Medium))
                .size(10)
                .color(palette.text_muted),
            text(format!("UNSUPPORTED ({})", sections.unsupported.len()))
                .font(font_ui(Weight::Semibold))
                .size(11)
                .color(palette.text_muted),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        device_list = device_list.push(
            button(header)
                .width(Length::Fill)
                .padding(Padding::from([4, 6]))
                .style(rail_item_style(palette, false))
                .on_press(Message::ToggleUnsupportedSection),
        );

        if state.unsupported_expanded {
            for device in &sections.unsupported {
                let is_active = device.id == active_device_id;
                let bat = is_active.then(|| active_battery.clone()).flatten();
                device_list = device_list.push(rail_device_item(device, is_active, bat, palette));
            }
        }
    }

    let list_scroll = scrollable(
        container(device_list)
            .width(Length::Fill)
            .padding(Padding::from([12, 12])),
    )
    .width(Length::Fill)
    .height(Length::Fill);

    let mut rail_col = column![list_scroll]
        .width(Length::Fill)
        .height(Length::Fill);

    if let Some(info) = footer_info {
        let mut id_row = row![
            text(format!("HID {}", info.vid_pid))
                .font(font_mono(Weight::Normal))
                .size(11)
                .color(palette.text_muted),
            Space::new().width(Length::Fill),
        ]
        .align_y(Alignment::Center);

        if let Some(fw) = info.firmware {
            id_row = id_row.push(
                text(format!("FW {fw}"))
                    .font(font_mono(Weight::Normal))
                    .size(11)
                    .color(palette.text_muted),
            );
        }

        let footer = container(id_row)
            .width(Length::Fill)
            .padding(Padding::from([12, 14]));
        rail_col = rail_col.push(horizontal_rule(palette.border)).push(footer);
    }

    container(rail_col)
        .width(Length::Fixed(RAIL_WIDTH))
        .height(Length::Fill)
        .style(rail_container_style(palette))
        .into()
}

fn rail_section_label<'a>(label: &'a str, palette: Palette) -> Element<'a, Message> {
    text(label)
        .font(font_ui(Weight::Semibold))
        .size(11)
        .color(palette.text_muted)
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
    } else if device.is_editable() {
        palette.text_secondary
    } else {
        palette.text_muted
    };

    let title_color = if is_active {
        palette.text_primary
    } else if device.is_editable() {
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

    button(item_body)
        .width(Length::Fill)
        .padding(Padding::from([8, 10]))
        .clip(true)
        .style(rail_item_style(palette, is_active))
        .on_press(Message::SelectDevice(device.id.clone()))
        .into()
}
