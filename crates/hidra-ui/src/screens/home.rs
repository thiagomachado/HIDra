use iced::border::Radius;
use iced::font::Weight;
use iced::widget::text::Wrapping;
use iced::widget::{
    Space, button, column, container, image, rich_text, row, rule, scrollable, span, svg, text,
};
use iced::{Alignment, Border, Color, ContentFit, Element, Length, Padding};

use crate::app::{AppState, DiscoveryState, Message};
use crate::assets::{brand_mark_color, brand_mark_mono, hardware_image};
use crate::model::{DeviceCardModel, DeviceMediaKind, columns_for_width, connected_devices_label};
use crate::theme::{
    Palette, card_button_style, font_display, font_mono, font_ui, header_container_style,
    media_slot_style, permission_banner_style, primary_button_style, secondary_button_style,
};

const HEADER_HEIGHT: f32 = 52.0;
const CONTENT_MAX_WIDTH: f32 = 1040.0;
const GRID_SPACING: f32 = 20.0;
const CARD_MEDIA_HEIGHT: f32 = 220.0;
const CARD_INNER_RADIUS: f32 = 11.0;

/// Returns the number of empty spacer slots needed to pad a partial grid row.
pub(crate) fn trailing_spacers(row_len: usize, cols: usize) -> usize {
    cols.saturating_sub(row_len)
}

/// Renders Screen 01 (Home Dashboard).
pub fn view(state: &AppState) -> Element<'_, Message> {
    let palette = state.theme.palette();
    let dark = state.theme.is_dark();

    let mut body = column![brand_hero(state, palette)]
        .spacing(32)
        .width(Length::Fill)
        .align_x(Alignment::Center);

    match &state.discovery {
        DiscoveryState::Loading => {}
        DiscoveryState::Loaded {
            devices,
            has_permission_denied,
        } => {
            if *has_permission_denied {
                body = body.push(permission_banner(palette));
            }

            if devices.is_empty() {
                body = body.push(centered_status_block(
                    "No HID devices detected",
                    "Connect a USB, 2.4 GHz, or Bluetooth peripheral and scan again.",
                    "Scan Connections",
                    state.is_refreshing,
                    palette,
                ));
            } else {
                body = body.push(device_grid(devices, state.window_width, dark, palette));
            }
        }
        DiscoveryState::Error(msg) => {
            body = body.push(centered_status_block(
                "Unable to scan devices",
                msg,
                "Retry",
                state.is_refreshing,
                palette,
            ));
        }
    }

    let content = container(body)
        .max_width(CONTENT_MAX_WIDTH)
        .width(Length::Fill)
        .padding(Padding::from([40, 48]));

    let scroll = scrollable(
        container(content)
            .width(Length::Fill)
            .center_x(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill);

    column![header_bar(state, palette), scroll]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn horizontal_rule<'a>(color: Color) -> Element<'a, Message> {
    rule::horizontal(1)
        .style(move |_theme| rule::Style {
            color,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
            snap: true,
        })
        .into()
}

fn header_bar(state: &AppState, palette: Palette) -> Element<'_, Message> {
    let dark = state.theme.is_dark();

    let breadcrumb = row![
        svg(brand_mark_color(dark)).width(16).height(16),
        text("HIDra")
            .font(font_display(Weight::Bold))
            .size(15)
            .color(palette.text_primary),
        text("/")
            .font(font_ui(Weight::Normal))
            .size(13)
            .color(palette.text_muted),
        text("Home")
            .font(font_ui(Weight::Medium))
            .size(13)
            .color(palette.text_secondary),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    let (refresh_label, refresh_msg) = if state.is_refreshing {
        ("Scanning…", None)
    } else {
        ("Refresh", Some(Message::RefreshRequested))
    };

    let refresh_btn = button(text(refresh_label).font(font_ui(Weight::Medium)).size(13))
        .padding(Padding::from([7, 14]))
        .style(secondary_button_style(palette))
        .on_press_maybe(refresh_msg);

    let theme_btn = button(
        text(state.theme.toggle_label())
            .font(font_ui(Weight::Medium))
            .size(13),
    )
    .padding(Padding::from([7, 14]))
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

fn brand_hero(state: &AppState, palette: Palette) -> Element<'_, Message> {
    let dark = state.theme.is_dark();

    let status_line: Element<'_, Message> = match &state.discovery {
        DiscoveryState::Loading => text("Scanning connected devices…")
            .font(font_ui(Weight::Normal))
            .size(14)
            .color(palette.text_secondary)
            .into(),
        DiscoveryState::Loaded { devices, .. } => {
            let label = connected_devices_label(devices.len());
            let (count_text, rest_text) = match label.split_once(' ') {
                Some((count, rest)) => (count.to_owned(), format!(" {rest}")),
                None => (label, String::new()),
            };

            rich_text![
                span(count_text)
                    .font(font_mono(Weight::Medium))
                    .color(palette.text_primary),
                span(rest_text)
                    .font(font_ui(Weight::Normal))
                    .color(palette.text_secondary),
            ]
            .on_link_click(iced::never)
            .size(14)
            .into()
        }
        DiscoveryState::Error(_) => text("Unable to scan devices")
            .font(font_ui(Weight::Normal))
            .size(14)
            .color(palette.text_secondary)
            .into(),
    };

    let wordmark = rich_text![
        span("HID")
            .font(font_display(Weight::Bold))
            .color(palette.text_primary),
        span("ra")
            .font(font_display(Weight::Medium))
            .color(palette.accent),
    ]
    .on_link_click(iced::never)
    .size(34);

    column![
        svg(brand_mark_color(dark)).width(60).height(60),
        wordmark,
        status_line,
    ]
    .spacing(8)
    .align_x(Alignment::Center)
    .into()
}

fn permission_banner<'a>(palette: Palette) -> Element<'a, Message> {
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

fn device_grid<'a>(
    devices: &'a [DeviceCardModel],
    window_width: f32,
    dark: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let cols = columns_for_width(window_width).max(1);
    let mut grid = column![].spacing(GRID_SPACING).width(Length::Fill);

    for chunk in devices.chunks(cols) {
        let mut grid_row = row![].spacing(GRID_SPACING).width(Length::Fill);
        for card in chunk {
            grid_row = grid_row.push(device_card(card, dark, palette));
        }
        for _ in 0..trailing_spacers(chunk.len(), cols) {
            grid_row = grid_row.push(Space::new().width(Length::FillPortion(1)));
        }
        grid = grid.push(grid_row);
    }

    grid.into()
}

fn device_card(card: &DeviceCardModel, dark: bool, palette: Palette) -> Element<'_, Message> {
    let top_radius = Radius {
        top_left: CARD_INNER_RADIUS,
        top_right: CARD_INNER_RADIUS,
        bottom_right: 0.0,
        bottom_left: 0.0,
    };

    let media_content: Element<'_, Message> = match card.media_kind {
        DeviceMediaKind::Photo(photo) => image(hardware_image(photo))
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(ContentFit::Cover)
            .border_radius(top_radius)
            .into(),
        DeviceMediaKind::GenericMark => container(svg(brand_mark_mono(dark)).width(52).height(52))
            .width(Length::Fill)
            .height(Length::Fill)
            .center(Length::Fill)
            .into(),
    };

    let media_slot = container(media_content)
        .width(Length::Fill)
        .height(Length::Fixed(CARD_MEDIA_HEIGHT))
        .clip(true)
        .style(move |theme| {
            let base = media_slot_style(palette)(theme);
            container::Style {
                border: Border {
                    radius: top_radius,
                    ..base.border
                },
                ..base
            }
        });

    let footer = container(
        row![
            text(&card.name)
                .font(font_display(Weight::Semibold))
                .size(14)
                .wrapping(Wrapping::None)
                .width(Length::Fill),
            text("→")
                .font(font_ui(Weight::Medium))
                .size(14)
                .color(palette.text_secondary),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding(Padding::from([14, 16]))
    .clip(true);

    let card_body =
        column![media_slot, horizontal_rule(palette.border), footer].width(Length::Fill);

    button(card_body)
        .width(Length::FillPortion(1))
        .padding(1)
        .clip(true)
        .style(card_button_style(palette))
        .on_press(Message::SelectDevice(card.id.clone()))
        .into()
}

fn centered_status_block<'a>(
    title: &'a str,
    body: &'a str,
    action_label: &'a str,
    is_refreshing: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let action_msg = if is_refreshing {
        None
    } else {
        Some(Message::RefreshRequested)
    };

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
            .on_press_maybe(action_msg),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::HardwarePhoto;
    use crate::theme::ThemeMode;
    use rstest::rstest;

    #[rstest]
    #[case(1, 3, 2)]
    #[case(2, 3, 1)]
    #[case(3, 3, 0)]
    #[case(1, 2, 1)]
    #[case(1, 1, 0)]
    fn test_grid_row_padding_count(
        #[case] row_len: usize,
        #[case] cols: usize,
        #[case] expected: usize,
    ) {
        assert_eq!(trailing_spacers(row_len, cols), expected);
    }

    fn sample_devices() -> Vec<DeviceCardModel> {
        use hidra_core::model::{DeviceProtocol, DeviceType};

        vec![
            DeviceCardModel {
                id: "dev:1".to_owned(),
                name: "Wireless Mouse".to_owned(),
                manufacturer: "Acme".to_owned(),
                vendor_id: 0x1234,
                product_id: 0x0001,
                protocol: DeviceProtocol::UsbHid,
                device_type: Some(DeviceType::Mouse),
                slot: None,
                path: "/dev/hidraw0".to_owned(),
                media_kind: DeviceMediaKind::Photo(HardwarePhoto::Mouse),
            },
            DeviceCardModel {
                id: "dev:2".to_owned(),
                name: "Mechanical Keyboard".to_owned(),
                manufacturer: "Acme".to_owned(),
                vendor_id: 0x1234,
                product_id: 0x0002,
                protocol: DeviceProtocol::UsbHid,
                device_type: Some(DeviceType::Keyboard),
                slot: None,
                path: "/dev/hidraw1".to_owned(),
                media_kind: DeviceMediaKind::Photo(HardwarePhoto::Keyboard),
            },
            DeviceCardModel {
                id: "dev:3".to_owned(),
                name: "Studio Microphone".to_owned(),
                manufacturer: "Acme".to_owned(),
                vendor_id: 0x1234,
                product_id: 0x0003,
                protocol: DeviceProtocol::UsbHid,
                device_type: Some(DeviceType::Microphone),
                slot: None,
                path: "/dev/hidraw2".to_owned(),
                media_kind: DeviceMediaKind::Photo(HardwarePhoto::Mic),
            },
            DeviceCardModel {
                id: "dev:4".to_owned(),
                name: "Wireless Receiver".to_owned(),
                manufacturer: "Acme".to_owned(),
                vendor_id: 0x1234,
                product_id: 0x0004,
                protocol: DeviceProtocol::UsbHid,
                device_type: Some(DeviceType::Receiver),
                slot: None,
                path: "/dev/hidraw3".to_owned(),
                media_kind: DeviceMediaKind::GenericMark,
            },
        ]
    }

    #[rstest]
    #[case(ThemeMode::Dark)]
    #[case(ThemeMode::Light)]
    fn test_view_renders_all_states_in_dark_and_light(#[case] theme: ThemeMode) {
        let states = [
            AppState {
                theme,
                window_width: 1280.0,
                discovery: DiscoveryState::Loading,
                is_refreshing: true,
            },
            AppState {
                theme,
                window_width: 1280.0,
                discovery: DiscoveryState::Loaded {
                    devices: vec![],
                    has_permission_denied: false,
                },
                is_refreshing: false,
            },
            AppState {
                theme,
                window_width: 1280.0,
                discovery: DiscoveryState::Loaded {
                    devices: sample_devices(),
                    has_permission_denied: true,
                },
                is_refreshing: false,
            },
            AppState {
                theme,
                window_width: 1280.0,
                discovery: DiscoveryState::Error("USB error".to_owned()),
                is_refreshing: false,
            },
        ];

        for state in &states {
            let _element = view(state);
        }
    }
}
