use hidra_core::capabilities::{LightingEffect, RgbColor};
use iced::font::Weight;
use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, slider, svg, text, text_input};
use iced::{Alignment, Border, Color, ContentFit, Element, Length, Padding};

use crate::app::{DetailEditState, Message};
use crate::components::color::{hex_to_rgb, hsv_to_rgb, rgb_to_hsv, rgb_to_iced_color};
use crate::components::svg::{hue_gradient_svg, saturation_gradient_svg};
use crate::components::tile::mixed_badge;
use crate::mouse_detail_model::{
    LightingPreset, LightingSectionView, LightingZoneView, MixedLightingFields, has_mixed_fields,
};
use crate::screens::chrome::horizontal_rule;
use crate::theme::{
    Palette, dpi_slider_style, dpi_track_style, font_display, font_mono, font_ui,
    lighting_preview_container_style, lighting_zone_badge_style, option_tile_button_style,
    secondary_button_style, section_card_style, segmented_bar_style, segmented_tab_style,
    swatch_button_style,
};

const CURATED_SWATCHES: [RgbColor; 8] = [
    RgbColor {
        r: 0x10,
        g: 0xB9,
        b: 0x81,
    },
    RgbColor {
        r: 0x38,
        g: 0xBD,
        b: 0xF8,
    },
    RgbColor {
        r: 0xF0,
        g: 0xF5,
        b: 0xF3,
    },
    RgbColor {
        r: 0x22,
        g: 0xC5,
        b: 0x5E,
    },
    RgbColor {
        r: 0xF5,
        g: 0x9E,
        b: 0x0B,
    },
    RgbColor {
        r: 0xEF,
        g: 0x44,
        b: 0x44,
    },
    RgbColor {
        r: 0xA8,
        g: 0x55,
        b: 0xF7,
    },
    RgbColor {
        r: 0xEC,
        g: 0x48,
        b: 0x99,
    },
];
pub(super) const LIGHTING_EFFECTS: [LightingEffect; 5] = [
    LightingEffect::Static,
    LightingEffect::Breathing,
    LightingEffect::Wave,
    LightingEffect::Spectrum,
    LightingEffect::Reactive,
];

pub(super) fn lighting_effect_label(effect: LightingEffect) -> &'static str {
    match effect {
        LightingEffect::Off => "Off",
        LightingEffect::Static => "Static",
        LightingEffect::Breathing => "Breathing",
        LightingEffect::Wave => "Wave",
        LightingEffect::Spectrum => "Spectrum",
        LightingEffect::Reactive => "Reactive",
    }
}

pub(super) fn target_lighting_zone(
    lighting: &LightingSectionView,
    selected_zone: Option<u8>,
) -> Option<&LightingZoneView> {
    match selected_zone {
        Some(idx) => lighting.zones.iter().find(|z| z.index == idx),
        None => lighting
            .zones
            .iter()
            .find(|z| z.enabled)
            .or_else(|| lighting.zones.first()),
    }
}

pub(super) fn lighting_section<'a>(
    lighting: &LightingSectionView,
    edit: &'a DetailEditState,
    is_busy: bool,
    palette: Palette,
) -> Element<'a, Message> {
    let selected_zone = edit
        .selected_lighting_zone
        .filter(|idx| lighting.zones.iter().any(|z| z.index == *idx));
    let active_zone = target_lighting_zone(lighting, selected_zone);
    let mixed = if selected_zone.is_none() && lighting.zones.len() > 1 {
        has_mixed_fields(&lighting.zones)
    } else {
        MixedLightingFields::default()
    };

    let controls_enabled = lighting.enabled && !is_busy && active_zone.is_some();
    let label_color = if lighting.enabled {
        palette.text_primary
    } else {
        palette.text_muted
    };
    let sub_color = if lighting.enabled {
        palette.text_secondary
    } else {
        palette.text_muted
    };

    // Master On/Off switch row
    let master_dot_color = if lighting.enabled {
        palette.accent
    } else {
        palette.text_muted
    };
    let master_state_text = if lighting.enabled { "On" } else { "Off" };

    let mut master_label_col = column![
        row![
            text("●")
                .font(font_ui(Weight::Normal))
                .size(10)
                .color(master_dot_color),
            text(format!("RGB Lighting · {master_state_text}"))
                .font(font_display(Weight::Semibold))
                .size(15)
                .color(palette.text_primary),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(3);

    if !lighting.enabled {
        master_label_col = master_label_col.push(
            text("Lighting off · Maximum battery saving")
                .font(font_ui(Weight::Normal))
                .size(12)
                .color(palette.text_secondary),
        );
    }

    let master_switch = master_switch_widget(lighting, is_busy, master_state_text, palette);

    let mut master_controls = row![].spacing(10).align_y(Alignment::Center);
    if lighting.sleep_on_idle_supported {
        let sleep_on = lighting.sleep_on_idle_enabled.unwrap_or(false);
        master_controls = master_controls.push(
            row![
                text("Sleep on idle (5m)")
                    .font(font_ui(Weight::Normal))
                    .size(12)
                    .color(palette.text_secondary),
                button(
                    text(if sleep_on { "On" } else { "Off" })
                        .font(font_mono(Weight::Medium))
                        .size(11)
                        .color(if sleep_on {
                            palette.accent
                        } else {
                            palette.text_secondary
                        }),
                )
                .padding(Padding::from([4, 10]))
                .style(option_tile_button_style(palette, sleep_on))
                .on_press_maybe((!is_busy).then_some(Message::ToggleLightingSleepOnIdle)),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    }
    master_controls = master_controls.push(master_switch);

    let master_row = row![
        master_label_col,
        Space::new().width(Length::Fill),
        master_controls
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    // Optional Zone selector (hidden when zones.len() <= 1)
    let header_el: Element<'a, Message> = if lighting.zones.len() > 1 {
        let mut zones_row = row![
            button(
                text("All Zones")
                    .font(font_ui(Weight::Medium))
                    .size(12)
                    .wrapping(Wrapping::None),
            )
            .padding(Padding::from([5, 10]))
            .style(segmented_tab_style(palette, selected_zone.is_none()))
            .on_press_maybe(
                (!is_busy && selected_zone.is_some()).then_some(Message::SelectLightingZone(None)),
            ),
        ]
        .spacing(4)
        .align_y(Alignment::Center);

        for zone in &lighting.zones {
            let is_selected = selected_zone == Some(zone.index);
            zones_row = zones_row.push(
                button(
                    text(zone.name.clone())
                        .font(font_ui(Weight::Medium))
                        .size(12)
                        .wrapping(Wrapping::None),
                )
                .padding(Padding::from([5, 10]))
                .style(segmented_tab_style(palette, is_selected))
                .on_press_maybe(
                    (!is_busy && !is_selected)
                        .then_some(Message::SelectLightingZone(Some(zone.index))),
                ),
            );
        }

        let zone_selector = container(zones_row)
            .padding(4)
            .style(segmented_bar_style(palette));

        let zones_bar = row![
            master_label_col_spacer(),
            Space::new().width(Length::Fill),
            zone_selector,
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .width(Length::Fill);

        column![master_row, zones_bar]
            .spacing(12)
            .width(Length::Fill)
            .into()
    } else {
        master_row.into()
    };

    lighting_body(LightingBodyProps {
        header: header_el,
        lighting,
        active_zone,
        mixed,
        edit,
        controls_enabled,
        label_color,
        sub_color,
        palette,
    })
}

fn master_label_col_spacer<'a>() -> Element<'a, Message> {
    text("Zones").font(font_ui(Weight::Medium)).size(12).into()
}

fn master_switch_widget<'a>(
    lighting: &LightingSectionView,
    is_busy: bool,
    master_state_text: &'static str,
    palette: Palette,
) -> Element<'a, Message> {
    let enabled = lighting.enabled;
    let switch_knob =
        container(Space::new().width(14).height(14)).style(move |_theme| container::Style {
            background: Some(
                if enabled {
                    palette.accent_fg
                } else {
                    palette.text_secondary
                }
                .into(),
            ),
            border: Border::default().rounded(7.0),
            ..container::Style::default()
        });
    let switch_track = container(
        row![
            if enabled {
                Space::new().width(14)
            } else {
                Space::new().width(0)
            },
            switch_knob,
            if enabled {
                Space::new().width(0)
            } else {
                Space::new().width(14)
            },
        ]
        .align_y(Alignment::Center),
    )
    .padding(3)
    .style(move |_theme| container::Style {
        background: Some(
            if enabled {
                palette.accent
            } else {
                palette.surface_2
            }
            .into(),
        ),
        border: Border {
            color: if enabled {
                palette.accent
            } else {
                palette.border
            },
            width: 1.0,
            radius: 11.0.into(),
        },
        ..container::Style::default()
    });

    button(
        row![
            switch_track,
            text(master_state_text)
                .font(font_ui(Weight::Medium))
                .size(12)
                .color(palette.text_primary),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([4, 8]))
    .style(secondary_button_style(palette))
    .on_press_maybe(
        (!is_busy && !lighting.zones.is_empty()).then_some(Message::ToggleLightingMaster),
    )
    .into()
}

struct LightingBodyProps<'a, 'b> {
    header: Element<'a, Message>,
    lighting: &'b LightingSectionView,
    active_zone: Option<&'b LightingZoneView>,
    mixed: MixedLightingFields,
    edit: &'a DetailEditState,
    controls_enabled: bool,
    label_color: Color,
    sub_color: Color,
    palette: Palette,
}

fn lighting_body<'a>(props: LightingBodyProps<'a, '_>) -> Element<'a, Message> {
    let LightingBodyProps {
        header,
        lighting,
        active_zone,
        mixed,
        edit,
        controls_enabled,
        label_color,
        sub_color,
        palette,
    } = props;
    let active_effect = active_zone.map(|z| z.effect).unwrap_or(LightingEffect::Off);
    let active_hex = active_zone
        .map(|z| z.primary_color_hex.as_str())
        .unwrap_or("#10B981");
    let active_rgb = hex_to_rgb(active_hex);
    let display_brightness = edit
        .lighting_brightness_draft
        .or_else(|| active_zone.map(|z| z.brightness))
        .unwrap_or(80)
        .clamp(5, 100);
    let display_speed = edit
        .lighting_speed_draft
        .or_else(|| active_zone.map(|z| z.speed))
        .unwrap_or(50)
        .clamp(10, 100);

    let preview = lighting_preview_card(
        lighting,
        active_effect,
        active_hex,
        display_brightness,
        palette,
    );

    // Color panel
    let is_spectrum = active_effect == LightingEffect::Spectrum;
    let color_enabled = controls_enabled && !is_spectrum;
    let hex_value = edit.lighting_hex_draft.as_deref().unwrap_or(active_hex);
    let draft_rgb = RgbColor::from_hex(hex_value.trim()).unwrap_or(active_rgb);
    let preview_swatch_color = if lighting.enabled && !is_spectrum {
        rgb_to_iced_color(draft_rgb, 100)
    } else {
        Color::from_rgb8(0x24, 0x30, 0x2C)
    };

    let color_indicator =
        container(Space::new().width(24).height(24)).style(lighting_zone_badge_style(
            palette,
            preview_swatch_color,
            lighting.enabled && !is_spectrum,
        ));

    let mut hex_input = text_input("#10B981", hex_value)
        .font(font_mono(Weight::Medium))
        .size(13)
        .padding(Padding::from([6, 10]))
        .width(Length::Fixed(110.0));
    if color_enabled {
        hex_input = hex_input
            .on_input(Message::LightingColorHexChanged)
            .on_submit(Message::LightingColorHexSubmitted);
    }

    let hex_row = row![color_indicator, hex_input]
        .spacing(8)
        .align_y(Alignment::Center);

    // Visual Hue & Saturation color picker bars (zero extra dependencies)
    let (hue, sat, val) = rgb_to_hsv(draft_rgb);
    let val_safe = val.max(20);
    let pure_hue_hex = hsv_to_rgb(hue, 100, val_safe).to_hex();
    let hue_bar = svg::Svg::new(svg::Handle::from_memory(hue_gradient_svg()))
        .width(Length::Fill)
        .height(Length::Fixed(10.0))
        .content_fit(ContentFit::Fill);
    let sat_bar = svg::Svg::new(svg::Handle::from_memory(saturation_gradient_svg(
        &pure_hue_hex,
    )))
    .width(Length::Fill)
    .height(Length::Fixed(10.0))
    .content_fit(ContentFit::Fill);

    let hue_control: Element<'a, Message> = if color_enabled {
        slider(0..=360u16, hue, move |h| {
            Message::LightingColorHexChanged(hsv_to_rgb(h, sat, val_safe).to_hex())
        })
        .step(1u16)
        .on_release(Message::LightingColorHexSubmitted)
        .width(Length::Fill)
        .style(dpi_slider_style(palette))
        .into()
    } else {
        dimmed_bar(f32::from(hue) / 360.0, palette)
    };

    let sat_control: Element<'a, Message> = if color_enabled {
        slider(0..=100u8, sat, move |s| {
            Message::LightingColorHexChanged(hsv_to_rgb(hue, s, val_safe).to_hex())
        })
        .step(1u8)
        .on_release(Message::LightingColorHexSubmitted)
        .width(Length::Fill)
        .style(dpi_slider_style(palette))
        .into()
    } else {
        dimmed_bar(f32::from(sat) / 100.0, palette)
    };

    let picker_controls = column![
        column![
            row![
                text("Hue")
                    .font(font_ui(Weight::Normal))
                    .size(11)
                    .color(sub_color),
                Space::new().width(Length::Fill),
                text(format!("{hue}°"))
                    .font(font_mono(Weight::Normal))
                    .size(11)
                    .color(sub_color),
            ],
            container(hue_bar).width(Length::Fill).clip(true),
            hue_control,
        ]
        .spacing(4),
        column![
            row![
                text("Saturation")
                    .font(font_ui(Weight::Normal))
                    .size(11)
                    .color(sub_color),
                Space::new().width(Length::Fill),
                text(format!("{sat}%"))
                    .font(font_mono(Weight::Normal))
                    .size(11)
                    .color(sub_color),
            ],
            container(sat_bar).width(Length::Fill).clip(true),
            sat_control,
        ]
        .spacing(4),
    ]
    .spacing(8)
    .width(Length::Fill);

    let mut primary_swatches = row![].spacing(6).align_y(Alignment::Center);
    for swatch in CURATED_SWATCHES {
        let is_selected = lighting.enabled && !is_spectrum && swatch == draft_rgb;
        let on_press = color_enabled.then_some(Message::SelectLightingSwatch(swatch));
        primary_swatches = primary_swatches.push(
            button(Space::new().width(22).height(22))
                .padding(0)
                .style(swatch_button_style(
                    palette,
                    Color::from_rgb8(swatch.r, swatch.g, swatch.b),
                    is_selected,
                ))
                .on_press_maybe(on_press),
        );
    }

    let mut color_col = column![
        row![
            text("LED Color")
                .font(font_ui(Weight::Medium))
                .size(13)
                .color(label_color),
            mixed_badge(mixed.primary_color, palette),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
        hex_row,
        picker_controls,
        primary_swatches,
    ]
    .spacing(10)
    .width(Length::Fill);

    if is_spectrum && lighting.enabled {
        color_col = color_col.push(
            text("Automatic color cycle")
                .font(font_ui(Weight::Normal))
                .size(11)
                .color(sub_color),
        );
    }

    if matches!(
        active_effect,
        LightingEffect::Breathing | LightingEffect::Wave
    ) {
        let sec_rgb = active_zone
            .and_then(|z| z.secondary_color_hex.as_deref())
            .and_then(|h| RgbColor::from_hex(h.trim()));
        let mut sec_swatches = row![].spacing(6).align_y(Alignment::Center);
        for swatch in CURATED_SWATCHES {
            let is_selected = lighting.enabled && sec_rgb == Some(swatch);
            let on_press =
                controls_enabled.then_some(Message::SelectLightingSecondarySwatch(swatch));
            sec_swatches = sec_swatches.push(
                button(Space::new().width(18).height(18))
                    .padding(0)
                    .style(swatch_button_style(
                        palette,
                        Color::from_rgb8(swatch.r, swatch.g, swatch.b),
                        is_selected,
                    ))
                    .on_press_maybe(on_press),
            );
        }
        color_col = color_col.push(
            column![
                text("Secondary Color")
                    .font(font_ui(Weight::Normal))
                    .size(11)
                    .color(sub_color),
                sec_swatches,
            ]
            .spacing(6),
        );
    }

    let preset_button = |label: &'static str, preset: LightingPreset, hex_color: u32| {
        let swatch =
            container(Space::new().width(10).height(10)).style(move |_theme| container::Style {
                background: Some(
                    Color::from_rgb8(
                        ((hex_color >> 16) & 0xFF) as u8,
                        ((hex_color >> 8) & 0xFF) as u8,
                        (hex_color & 0xFF) as u8,
                    )
                    .into(),
                ),
                border: Border {
                    color: palette.border,
                    width: 1.0,
                    radius: 5.0.into(),
                },
                ..container::Style::default()
            });
        button(
            row![
                swatch,
                text(label)
                    .font(font_ui(Weight::Medium))
                    .size(11)
                    .color(palette.text_primary)
                    .wrapping(Wrapping::None),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .width(Length::FillPortion(1))
        .padding(Padding::from([6, 8]))
        .style(secondary_button_style(palette))
        .on_press_maybe(
            (controls_enabled || (!lighting.enabled && !lighting.zones.is_empty()))
                .then_some(Message::ApplyLightingPreset(preset)),
        )
    };

    let presets_grid = column![
        text("Presets")
            .font(font_ui(Weight::Normal))
            .size(11)
            .color(sub_color),
        row![
            preset_button("Abyssal Jade", LightingPreset::AbyssalJade, 0x10B981),
            preset_button("Pelagic Current", LightingPreset::PelagicCurrent, 0x38BDF8),
        ]
        .spacing(6)
        .width(Length::Fill),
        row![
            preset_button("Neutral Studio", LightingPreset::NeutralStudio, 0xF0F5F3),
            preset_button("Stealth Mode", LightingPreset::StealthMode, 0x24302C),
        ]
        .spacing(6)
        .width(Length::Fill),
    ]
    .spacing(6)
    .width(Length::Fill);

    color_col = color_col.push(horizontal_rule(palette.border));
    color_col = color_col.push(presets_grid);

    let color_card = container(color_col)
        .width(Length::FillPortion(1))
        .padding(Padding::from([16, 18]))
        .style(section_card_style(palette, false));

    // Intensity panel (Brightness & Speed)
    let brightness_control: Element<'a, Message> = if controls_enabled {
        slider(
            5u8..=100u8,
            display_brightness,
            Message::LightingBrightnessChanged,
        )
        .step(5u8)
        .on_release(Message::LightingBrightnessReleased)
        .width(Length::Fill)
        .style(dpi_slider_style(palette))
        .into()
    } else {
        dimmed_bar((f32::from(display_brightness) - 5.0) / 95.0, palette)
    };

    let speed_is_fixed = active_effect == LightingEffect::Static;
    let speed_enabled = controls_enabled && !speed_is_fixed;
    let speed_label = if speed_is_fixed {
        "Fixed".to_owned()
    } else {
        format!("{display_speed}%")
    };

    let speed_control: Element<'a, Message> = if speed_enabled {
        slider(10u8..=100u8, display_speed, Message::LightingSpeedChanged)
            .step(5u8)
            .on_release(Message::LightingSpeedReleased)
            .width(Length::Fill)
            .style(dpi_slider_style(palette))
            .into()
    } else {
        dimmed_bar(
            if speed_is_fixed {
                0.0
            } else {
                (f32::from(display_speed) - 10.0) / 90.0
            },
            palette,
        )
    };

    let intensity_card = container(
        column![
            column![
                row![
                    text("Brightness")
                        .font(font_ui(Weight::Medium))
                        .size(13)
                        .color(label_color),
                    mixed_badge(mixed.brightness, palette),
                    Space::new().width(Length::Fill),
                    text(format!("{display_brightness}%"))
                        .font(font_mono(Weight::Semibold))
                        .size(13)
                        .color(label_color),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                brightness_control,
            ]
            .spacing(8),
            column![
                row![
                    text("Speed")
                        .font(font_ui(Weight::Medium))
                        .size(13)
                        .color(if speed_is_fixed {
                            palette.text_muted
                        } else {
                            label_color
                        }),
                    mixed_badge(mixed.speed && !speed_is_fixed, palette),
                    Space::new().width(Length::Fill),
                    text(speed_label)
                        .font(font_mono(Weight::Semibold))
                        .size(13)
                        .color(if speed_is_fixed {
                            palette.text_muted
                        } else {
                            label_color
                        }),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
                speed_control,
            ]
            .spacing(8),
        ]
        .spacing(16)
        .width(Length::Fill),
    )
    .width(Length::FillPortion(1))
    .padding(Padding::from([16, 18]))
    .style(section_card_style(palette, false));

    let controls_row = row![color_card, intensity_card]
        .spacing(16)
        .width(Length::Fill);

    column![header, preview, controls_row]
        .spacing(18)
        .width(Length::Fill)
        .into()
}

fn dimmed_bar<'a>(ratio: f32, palette: Palette) -> Element<'a, Message> {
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
                .style(move |_theme| container::Style {
                    background: Some(palette.text_muted.scale_alpha(0.45).into()),
                    border: Border::default().rounded(4.0),
                    ..container::Style::default()
                }),
        );
    }
    if remaining_units > 0 {
        bar_row = bar_row.push(
            Space::new()
                .width(Length::FillPortion(remaining_units))
                .height(Length::Fill),
        );
    }

    container(bar_row)
        .width(Length::Fill)
        .height(Length::Fixed(8.0))
        .clip(true)
        .style(dpi_track_style(palette))
        .into()
}

fn zone_svg_color_and_opacity(
    lighting: &LightingSectionView,
    zone_index: usize,
    display_brightness: u8,
) -> (String, f32) {
    const OFF_HEX: &str = "#24302C";
    let Some(zone) = lighting.zones.get(zone_index) else {
        return (OFF_HEX.to_owned(), 0.0);
    };
    if !lighting.enabled || !zone.enabled {
        return (OFF_HEX.to_owned(), 0.85);
    }
    let hex = if zone.primary_color_hex.starts_with('#') {
        zone.primary_color_hex.clone()
    } else {
        format!("#{}", zone.primary_color_hex)
    };
    let brightness = display_brightness.clamp(5, 100);
    let opacity = (0.30 + 0.70 * (f32::from(brightness) / 100.0)).clamp(0.30, 1.0);
    (hex, opacity)
}

fn build_mouse_preview_svg(
    lighting: &LightingSectionView,
    display_brightness: u8,
    is_dark: bool,
) -> Vec<u8> {
    let body_fill = if is_dark { "#141B19" } else { "#E6ECEA" };
    let body_stroke = if is_dark { "#354540" } else { "#9FB0AA" };
    let seam_stroke = if is_dark { "#25322E" } else { "#BCCBC6" };
    let wheel_fill = if is_dark { "#0D1211" } else { "#C9D6D2" };

    let zone_count = lighting.zones.len();
    let (z0_hex, z0_op) = zone_svg_color_and_opacity(lighting, 0, display_brightness);
    let (z1_hex, z1_op) = zone_svg_color_and_opacity(lighting, 1, display_brightness);
    let (z2_hex, z2_op) = zone_svg_color_and_opacity(lighting, 2, display_brightness);

    let ambient_active = lighting.enabled && lighting.zones.iter().any(|z| z.enabled);
    let ambient_hex = if ambient_active {
        z0_hex.as_str()
    } else {
        "#000000"
    };
    let ambient_opacity = if ambient_active {
        (0.06 + 0.16 * (f32::from(display_brightness.clamp(5, 100)) / 100.0)).clamp(0.0, 0.22)
    } else {
        0.0
    };

    let mut zones_svg = String::new();

    // Zone 1 (scroll wheel ring)
    if zone_count >= 1 {
        let glow_op = if lighting.enabled && lighting.zones[0].enabled {
            (z0_op * 0.42).clamp(0.0, 0.50)
        } else {
            0.0
        };
        if glow_op > 0.0 {
            zones_svg.push_str(&format!(
                r##"<rect x="148" y="45" width="24" height="44" rx="12" fill="none" stroke="{z0_hex}" stroke-width="7" stroke-opacity="{glow_op:.2}"/>"##
            ));
        }
        zones_svg.push_str(&format!(
            r##"<rect x="150" y="47" width="20" height="40" rx="10" fill="{wheel_fill}" stroke="{z0_hex}" stroke-width="3.2" stroke-opacity="{z0_op:.2}"/>"##
        ));
    } else {
        zones_svg.push_str(&format!(
            r##"<rect x="151" y="48" width="18" height="38" rx="9" fill="{wheel_fill}" stroke="{seam_stroke}" stroke-width="1.5"/>"##
        ));
    }

    // Zone 2 (curved palm emblem arc)
    if zone_count >= 2 {
        let glow_op = if lighting.enabled && lighting.zones[1].enabled {
            (z1_op * 0.36).clamp(0.0, 0.45)
        } else {
            0.0
        };
        if glow_op > 0.0 {
            zones_svg.push_str(&format!(
                r##"<path d="M 136 168 Q 160 154 184 168" fill="none" stroke="{z1_hex}" stroke-width="7" stroke-linecap="round" stroke-opacity="{glow_op:.2}"/>"##
            ));
        }
        zones_svg.push_str(&format!(
            r##"<path d="M 136 168 Q 160 154 184 168" fill="none" stroke="{z1_hex}" stroke-width="3.2" stroke-linecap="round" stroke-opacity="{z1_op:.2}"/>"##
        ));
    }

    // Zone 3 (rear underglow rim)
    if zone_count >= 3 {
        let glow_op = if lighting.enabled && lighting.zones[2].enabled {
            (z2_op * 0.38).clamp(0.0, 0.45)
        } else {
            0.0
        };
        if glow_op > 0.0 {
            zones_svg.push_str(&format!(
                r##"<path d="M 124 202 Q 160 220 196 202" fill="none" stroke="{z2_hex}" stroke-width="7" stroke-linecap="round" stroke-opacity="{glow_op:.2}"/>"##
            ));
        }
        zones_svg.push_str(&format!(
            r##"<path d="M 124 202 Q 160 220 196 202" fill="none" stroke="{z2_hex}" stroke-width="3" stroke-linecap="round" stroke-opacity="{z2_op:.2}"/>"##
        ));
    }

    // Extra zones (4+) shown as clean side accents along the lower shell
    if zone_count >= 4 {
        for idx in 3..zone_count.min(6) {
            let (hex, op) = zone_svg_color_and_opacity(lighting, idx, display_brightness);
            let y = 128 + ((idx - 3) * 18) as u32;
            zones_svg.push_str(&format!(
                r##"<line x1="100" y1="{y}" x2="100" y2="{}" stroke="{hex}" stroke-width="2.5" stroke-linecap="round" stroke-opacity="{op:.2}"/>"##,
                y + 10
            ));
            zones_svg.push_str(&format!(
                r##"<line x1="220" y1="{y}" x2="220" y2="{}" stroke="{hex}" stroke-width="2.5" stroke-linecap="round" stroke-opacity="{op:.2}"/>"##,
                y + 10
            ));
        }
    }

    let doc = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 240">
  <defs>
    <radialGradient id="ambient" cx="50%" cy="50%" r="48%">
      <stop offset="0%" stop-color="{ambient_hex}" stop-opacity="{ambient_opacity:.2}"/>
      <stop offset="100%" stop-color="{ambient_hex}" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <ellipse cx="160" cy="122" rx="145" ry="112" fill="url(#ambient)"/>
  <path d="M 160 26 C 118 26 96 60 96 112 C 96 174 118 214 160 214 C 202 214 224 174 224 112 C 224 60 202 26 160 26 Z" fill="{body_fill}" stroke="{body_stroke}" stroke-width="1.8"/>
  <path d="M 160 26 L 160 94" stroke="{seam_stroke}" stroke-width="1.4"/>
  <path d="M 97 95 Q 160 104 223 95" fill="none" stroke="{seam_stroke}" stroke-width="1.4"/>
  {zones_svg}
</svg>"##
    );
    doc.into_bytes()
}

fn lighting_preview_card<'a>(
    lighting: &LightingSectionView,
    active_effect: LightingEffect,
    active_hex: &str,
    display_brightness: u8,
    palette: Palette,
) -> Element<'a, Message> {
    let is_dark = palette.bg.r < 0.5;
    let svg_bytes = build_mouse_preview_svg(lighting, display_brightness, is_dark);
    let preview_svg = svg::Svg::new(svg::Handle::from_memory(svg_bytes))
        .width(Length::Fill)
        .height(Length::Fixed(184.0))
        .content_fit(ContentFit::Contain);

    let zone_count = lighting.zones.len();
    let zone_label = if zone_count == 1 {
        "1 zone".to_owned()
    } else {
        format!("{zone_count} zones")
    };

    let left_caption = if lighting.enabled {
        format!(
            "{} · {active_hex} · {zone_label}",
            lighting_effect_label(active_effect)
        )
    } else {
        format!("Lighting off · {zone_label}")
    };

    let right_caption = if lighting.enabled {
        format!("Brightness {display_brightness}%")
    } else {
        "LEDs disabled".to_owned()
    };

    let card = container(
        column![
            container(preview_svg)
                .width(Length::Fill)
                .padding(Padding::from([12, 24]))
                .center_x(Length::Fill),
            horizontal_rule(palette.border),
            row![
                text(left_caption)
                    .font(font_mono(Weight::Normal))
                    .size(12)
                    .color(if lighting.enabled {
                        palette.text_secondary
                    } else {
                        palette.text_muted
                    }),
                Space::new().width(Length::Fill),
                text(right_caption)
                    .font(font_mono(Weight::Normal))
                    .size(12)
                    .color(palette.text_muted),
            ]
            .padding(Padding::from([10, 16]))
            .align_y(Alignment::Center),
        ]
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .style(lighting_preview_container_style(palette));

    column![
        card,
        text("Schematic preview · Actual LED positions may vary by device.")
            .font(font_ui(Weight::Normal))
            .size(11)
            .color(palette.text_muted),
    ]
    .spacing(6)
    .width(Length::Fill)
    .into()
}
