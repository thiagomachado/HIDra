use iced::font::{Family, Font, Stretch, Style, Weight};
use iced::widget::{button, container, slider};
use iced::{Border, Color};

const fn hex(rgb: u32) -> Color {
    Color::from_rgb8(
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
}

const fn make_font(name: &'static str, weight: Weight) -> Font {
    Font {
        family: Family::Name(name),
        weight,
        stretch: Stretch::Normal,
        style: Style::Normal,
    }
}

/// Active theme variant for the Minimalismo Abissal visual system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

impl ThemeMode {
    /// Alternates between [`ThemeMode::Dark`] (Abyssal Trench) and [`ThemeMode::Light`] (Clear Tide).
    pub fn toggle(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }

    /// Returns `true` when the active theme is [`ThemeMode::Dark`].
    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }

    /// Label shown on the header theme-switch button (the target mode).
    pub fn toggle_label(self) -> &'static str {
        match self {
            Self::Dark => "Light",
            Self::Light => "Dark",
        }
    }

    /// Returns the color tokens for this theme mode.
    pub fn palette(self) -> Palette {
        match self {
            Self::Dark => Palette::DARK,
            Self::Light => Palette::LIGHT,
        }
    }

    /// Builds an [`iced::Theme`] backed by this mode's palette tokens.
    pub fn iced_theme(self) -> iced::Theme {
        let p = self.palette();
        let name = if self.is_dark() {
            "Abyssal Trench"
        } else {
            "Clear Tide"
        };
        iced::Theme::custom(
            name,
            iced::theme::Palette {
                background: p.bg,
                text: p.text_primary,
                primary: p.accent,
                success: p.status_ok,
                warning: p.status_warn,
                danger: p.status_err,
            },
        )
    }
}

/// Semantic color tokens for Minimalismo Abissal themes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub bg: Color,
    pub header_bg: Color,
    pub surface_1: Color,
    pub surface_2: Color,
    pub media_slot_bg: Color,
    pub border: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub accent: Color,
    pub accent_button: Color,
    pub accent_fg: Color,
    pub status_ok: Color,
    pub status_warn: Color,
    pub status_err: Color,
}

impl Palette {
    /// Abyssal Trench (dark) palette.
    pub const DARK: Self = Self {
        bg: hex(0x080C0B),
        header_bg: hex(0x0B1110),
        surface_1: hex(0x0E1513),
        surface_2: hex(0x151F1C),
        media_slot_bg: hex(0x0A100E),
        border: hex(0x1F2E2A),
        text_primary: hex(0xF0F5F3),
        text_secondary: hex(0x8FA39C),
        text_muted: hex(0x5C726B),
        accent: hex(0x10B981),
        accent_button: hex(0x10B981),
        accent_fg: hex(0x06130E),
        status_ok: hex(0x22C55E),
        status_warn: hex(0xF59E0B),
        status_err: hex(0xEF4444),
    };

    /// Clear Tide (light) palette.
    pub const LIGHT: Self = Self {
        bg: hex(0xF4F7F6),
        header_bg: hex(0xF4F7F6),
        surface_1: hex(0xFFFFFF),
        surface_2: hex(0xE9EFEF),
        media_slot_bg: hex(0xE9EFEF),
        border: hex(0xD4DFDC),
        text_primary: hex(0x0E1413),
        text_secondary: hex(0x4B5E58),
        text_muted: hex(0x70857E),
        accent: hex(0x0D9488),
        accent_button: hex(0x0F766E),
        accent_fg: hex(0xFFFFFF),
        status_ok: hex(0x15803D),
        status_warn: hex(0xB45309),
        status_err: hex(0xB91C1C),
    };
}

/// Display font (`Bricolage Grotesque`) for titles, hero wordmark, and card names.
pub fn font_display(weight: Weight) -> Font {
    make_font("Bricolage Grotesque", weight)
}

/// UI font (`Plus Jakarta Sans`) for body copy, buttons, and labels.
pub fn font_ui(weight: Weight) -> Font {
    make_font("Plus Jakarta Sans", weight)
}

/// Monospace font (`JetBrains Mono`) for device counts and technical values.
pub fn font_mono(weight: Weight) -> Font {
    make_font("JetBrains Mono", weight)
}

fn bordered(color: Color, radius: f32) -> Border {
    Border {
        color,
        width: 1.0,
        radius: radius.into(),
    }
}

fn disabled_button_style(base: button::Style) -> button::Style {
    button::Style {
        background: base
            .background
            .map(|background| background.scale_alpha(0.5)),
        text_color: base.text_color.scale_alpha(0.5),
        border: Border {
            color: base.border.color.scale_alpha(0.5),
            ..base.border
        },
        ..base
    }
}

/// Container style for the top 52 px app header bar.
pub fn header_container_style(palette: Palette) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(palette.header_bg.into()),
        text_color: Some(palette.text_primary),
        ..container::Style::default()
    }
}

/// Container style for the 4:3 device card media slot.
pub fn media_slot_style(palette: Palette) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(palette.media_slot_bg.into()),
        text_color: Some(palette.text_muted),
        ..container::Style::default()
    }
}

/// Container style for the non-blocking permission-denied warning banner.
pub fn permission_banner_style(palette: Palette) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(palette.surface_1.into()),
        text_color: Some(palette.text_primary),
        border: bordered(palette.status_warn, 8.0),
        ..container::Style::default()
    }
}

/// Container style for non-blocking error feedback banners.
pub fn error_banner_style(palette: Palette) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(palette.surface_1.into()),
        text_color: Some(palette.text_primary),
        border: bordered(palette.status_err, 8.0),
        ..container::Style::default()
    }
}

/// Button style for interactive DPI preset and polling rate option tiles.
pub fn option_tile_button_style(
    palette: Palette,
    active: bool,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let base = if active {
            button::Style {
                background: Some(palette.surface_2.into()),
                text_color: palette.accent,
                border: bordered(palette.accent, 8.0),
                ..button::Style::default()
            }
        } else {
            button::Style {
                background: Some(palette.surface_1.into()),
                text_color: palette.text_secondary,
                border: bordered(palette.border, 8.0),
                ..button::Style::default()
            }
        };

        match status {
            button::Status::Active => base,
            button::Status::Hovered => button::Style {
                background: Some(palette.surface_2.into()),
                border: bordered(palette.accent, 8.0),
                text_color: if active {
                    palette.accent
                } else {
                    palette.text_primary
                },
                ..base
            },
            button::Status::Pressed => button::Style {
                background: Some(palette.surface_2.into()),
                border: bordered(palette.accent, 8.0),
                text_color: palette.accent,
                ..base
            },
            button::Status::Disabled if active => base,
            button::Status::Disabled => disabled_button_style(base),
        }
    }
}

/// Slider style for the Minimalismo Abissal DPI range control.
pub fn dpi_slider_style(
    palette: Palette,
) -> impl Fn(&iced::Theme, slider::Status) -> slider::Style {
    move |_theme, status| {
        let handle_color = match status {
            slider::Status::Active => palette.accent,
            slider::Status::Hovered | slider::Status::Dragged => palette.text_primary,
        };
        slider::Style {
            rail: slider::Rail {
                backgrounds: (palette.accent.into(), palette.surface_2.into()),
                width: 8.0,
                border: Border::default().rounded(4.0),
            },
            handle: slider::Handle {
                shape: slider::HandleShape::Circle { radius: 8.0 },
                background: handle_color.into(),
                border_width: 2.0,
                border_color: palette.bg,
            },
        }
    }
}

/// Button style for device grid cards (1 px border, 12 px radius, accent hover).
pub fn card_button_style(
    palette: Palette,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let base = button::Style {
            background: Some(palette.surface_1.into()),
            text_color: palette.text_primary,
            border: bordered(palette.border, 12.0),
            ..button::Style::default()
        };

        match status {
            button::Status::Active => base,
            button::Status::Hovered => button::Style {
                border: bordered(palette.accent, 12.0),
                text_color: palette.accent,
                ..base
            },
            button::Status::Pressed => button::Style {
                background: Some(palette.surface_2.into()),
                border: bordered(palette.accent, 12.0),
                text_color: palette.accent,
                ..base
            },
            button::Status::Disabled => disabled_button_style(base),
        }
    }
}

/// Button style for primary CTAs (`Scan Connections`, `Retry`).
pub fn primary_button_style(
    palette: Palette,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let base = button::Style {
            background: Some(palette.accent_button.into()),
            text_color: palette.accent_fg,
            border: Border::default().rounded(8.0),
            ..button::Style::default()
        };

        match status {
            button::Status::Active => base,
            button::Status::Hovered => button::Style {
                background: Some(palette.accent_button.scale_alpha(0.9).into()),
                ..base
            },
            button::Status::Pressed => button::Style {
                background: Some(palette.accent_button.scale_alpha(0.8).into()),
                ..base
            },
            button::Status::Disabled => disabled_button_style(base),
        }
    }
}

/// Button style for secondary header actions (`Refresh`, theme toggle).
pub fn secondary_button_style(
    palette: Palette,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let base = button::Style {
            background: Some(palette.surface_1.into()),
            text_color: palette.text_primary,
            border: bordered(palette.border, 8.0),
            ..button::Style::default()
        };

        match status {
            button::Status::Active => base,
            button::Status::Hovered => button::Style {
                background: Some(palette.surface_2.into()),
                border: bordered(palette.accent, 8.0),
                ..base
            },
            button::Status::Pressed => button::Style {
                background: Some(palette.surface_2.into()),
                border: bordered(palette.accent, 8.0),
                ..base
            },
            button::Status::Disabled => disabled_button_style(base),
        }
    }
}

/// Container style for the 240 px left navigation rail.
pub fn rail_container_style(palette: Palette) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(palette.surface_1.into()),
        text_color: Some(palette.text_primary),
        ..container::Style::default()
    }
}

/// Container style for the 300 px right hardware inspector panel.
pub fn inspector_container_style(palette: Palette) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(palette.surface_1.into()),
        text_color: Some(palette.text_primary),
        ..container::Style::default()
    }
}

/// Button style for items inside the left navigation rail (`Home (Hub)` and peripherals).
pub fn rail_item_style(
    palette: Palette,
    active: bool,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let base = if active {
            button::Style {
                background: Some(palette.surface_2.into()),
                text_color: palette.text_primary,
                border: bordered(palette.border, 8.0),
                ..button::Style::default()
            }
        } else {
            button::Style {
                background: None,
                text_color: palette.text_secondary,
                border: Border::default().rounded(8.0),
                ..button::Style::default()
            }
        };

        match status {
            button::Status::Active => base,
            button::Status::Hovered | button::Status::Pressed => button::Style {
                background: Some(palette.surface_2.into()),
                text_color: palette.text_primary,
                border: bordered(palette.border, 8.0),
                ..base
            },
            button::Status::Disabled => button::Style {
                background: None,
                text_color: palette.text_muted,
                border: Border::default().rounded(8.0),
                ..base
            },
        }
    }
}

/// Transparent button style for clickable header breadcrumbs (`HIDra`).
pub fn breadcrumb_button_style(
    palette: Palette,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let base = button::Style {
            background: None,
            text_color: palette.text_primary,
            border: Border::default().rounded(6.0),
            ..button::Style::default()
        };

        match status {
            button::Status::Active | button::Status::Disabled => base,
            button::Status::Hovered | button::Status::Pressed => button::Style {
                text_color: palette.accent,
                ..base
            },
        }
    }
}

/// Container style for the segmented sub-tab wrapper (`Mapping | Sensor & DPI`).
pub fn segmented_bar_style(palette: Palette) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(palette.surface_1.into()),
        border: bordered(palette.border, 8.0),
        ..container::Style::default()
    }
}

/// Button style for a single tab inside the segmented sub-tab control.
pub fn segmented_tab_style(
    palette: Palette,
    active: bool,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let base = if active {
            button::Style {
                background: Some(palette.surface_2.into()),
                text_color: palette.text_primary,
                border: Border::default().rounded(6.0),
                ..button::Style::default()
            }
        } else {
            button::Style {
                background: None,
                text_color: palette.text_secondary,
                border: Border::default().rounded(6.0),
                ..button::Style::default()
            }
        };

        match status {
            button::Status::Active => base,
            button::Status::Hovered | button::Status::Pressed if !active => button::Style {
                text_color: palette.text_primary,
                ..base
            },
            button::Status::Hovered | button::Status::Pressed => base,
            button::Status::Disabled if active => base,
            button::Status::Disabled => disabled_button_style(base),
        }
    }
}

/// Container style for primary read-only sections (DPI card, Polling Rate wrapper).
pub fn section_card_style(
    palette: Palette,
    highlighted: bool,
) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(palette.surface_1.into()),
        text_color: Some(palette.text_primary),
        border: bordered(
            if highlighted {
                palette.accent
            } else {
                palette.border
            },
            10.0,
        ),
        ..container::Style::default()
    }
}

/// Container style for read-only selectable-look tiles (Polling Rate Hz, DPI presets).
pub fn read_only_tile_style(
    palette: Palette,
    active: bool,
) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme| {
        if active {
            container::Style {
                background: Some(palette.surface_2.into()),
                text_color: Some(palette.accent),
                border: bordered(palette.accent, 8.0),
                ..container::Style::default()
            }
        } else {
            container::Style {
                background: Some(palette.surface_1.into()),
                text_color: Some(palette.text_secondary),
                border: bordered(palette.border, 8.0),
                ..container::Style::default()
            }
        }
    }
}

/// Container style for the read-only DPI progress bar track.
pub fn dpi_track_style(palette: Palette) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(palette.surface_2.into()),
        border: Border::default().rounded(4.0),
        ..container::Style::default()
    }
}

/// Container style for the read-only DPI progress bar filled portion.
pub fn dpi_fill_style(palette: Palette) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(palette.accent.into()),
        border: Border::default().rounded(4.0),
        ..container::Style::default()
    }
}

/// Button style for curated RGB lighting color swatches.
pub fn swatch_button_style(
    palette: Palette,
    color: Color,
    selected: bool,
) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_theme, status| {
        let base_border = if selected {
            Border {
                color: palette.text_primary,
                width: 2.0,
                radius: 6.0.into(),
            }
        } else {
            bordered(palette.border, 6.0)
        };
        let base = button::Style {
            background: Some(color.into()),
            text_color: palette.text_primary,
            border: base_border,
            ..button::Style::default()
        };

        match status {
            button::Status::Active => base,
            button::Status::Hovered | button::Status::Pressed => button::Style {
                border: Border {
                    color: palette.accent,
                    width: 2.0,
                    radius: 6.0.into(),
                },
                ..base
            },
            button::Status::Disabled => disabled_button_style(base),
        }
    }
}

/// Container style for the matte hardware lighting live preview well.
pub fn lighting_preview_container_style(
    palette: Palette,
) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme| container::Style {
        background: Some(palette.media_slot_bg.into()),
        text_color: Some(palette.text_primary),
        border: bordered(palette.border, 10.0),
        ..container::Style::default()
    }
}

/// Container style for an LED zone indicator inside the lighting preview silhouette.
pub fn lighting_zone_badge_style(
    palette: Palette,
    color: Color,
    enabled: bool,
) -> impl Fn(&iced::Theme) -> container::Style {
    move |_theme| {
        let (bg, border_color) = if enabled {
            (color, color.scale_alpha(0.6))
        } else {
            (hex(0x24302C), palette.border)
        };
        container::Style {
            background: Some(bg.into()),
            border: bordered(border_color, 6.0),
            ..container::Style::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::Color;
    use iced::font::{Family, Weight};
    use iced::widget::button;
    use rstest::rstest;

    fn assert_rgb_hex(color: Color, expected_rgb: u32) {
        let [r, g, b, a] = color.into_rgba8();
        let actual_rgb = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
        assert_eq!(
            actual_rgb, expected_rgb,
            "expected #{expected_rgb:06X}, got #{actual_rgb:06X}"
        );
        assert_eq!(a, 255);
    }

    #[rstest]
    fn test_theme_mode_defaults_to_dark_and_toggles() {
        let mode = ThemeMode::default();
        assert_eq!(mode, ThemeMode::Dark);
        assert!(mode.is_dark());
        assert_eq!(mode.toggle_label(), "Light");

        let toggled = mode.toggle();
        assert_eq!(toggled, ThemeMode::Light);
        assert!(!toggled.is_dark());
        assert_eq!(toggled.toggle_label(), "Dark");

        assert_eq!(toggled.toggle(), ThemeMode::Dark);
    }

    #[rstest]
    fn test_dark_palette_matches_brand_tokens() {
        let p = ThemeMode::Dark.palette();
        assert_rgb_hex(p.bg, 0x080C0B);
        assert_rgb_hex(p.header_bg, 0x0B1110);
        assert_rgb_hex(p.surface_1, 0x0E1513);
        assert_rgb_hex(p.surface_2, 0x151F1C);
        assert_rgb_hex(p.media_slot_bg, 0x0A100E);
        assert_rgb_hex(p.border, 0x1F2E2A);
        assert_rgb_hex(p.text_primary, 0xF0F5F3);
        assert_rgb_hex(p.text_secondary, 0x8FA39C);
        assert_rgb_hex(p.text_muted, 0x5C726B);
        assert_rgb_hex(p.accent, 0x10B981);
        assert_rgb_hex(p.accent_button, 0x10B981);
        assert_rgb_hex(p.accent_fg, 0x06130E);
        assert_rgb_hex(p.status_ok, 0x22C55E);
        assert_rgb_hex(p.status_warn, 0xF59E0B);
        assert_rgb_hex(p.status_err, 0xEF4444);
    }

    #[rstest]
    fn test_light_palette_matches_brand_tokens() {
        let p = ThemeMode::Light.palette();
        assert_rgb_hex(p.bg, 0xF4F7F6);
        assert_rgb_hex(p.header_bg, 0xF4F7F6);
        assert_rgb_hex(p.surface_1, 0xFFFFFF);
        assert_rgb_hex(p.surface_2, 0xE9EFEF);
        assert_rgb_hex(p.media_slot_bg, 0xE9EFEF);
        assert_rgb_hex(p.border, 0xD4DFDC);
        assert_rgb_hex(p.text_primary, 0x0E1413);
        assert_rgb_hex(p.text_secondary, 0x4B5E58);
        assert_rgb_hex(p.text_muted, 0x70857E);
        assert_rgb_hex(p.accent, 0x0D9488);
        assert_rgb_hex(p.accent_button, 0x0F766E);
        assert_rgb_hex(p.accent_fg, 0xFFFFFF);
        assert_rgb_hex(p.status_ok, 0x15803D);
        assert_rgb_hex(p.status_warn, 0xB45309);
        assert_rgb_hex(p.status_err, 0xB91C1C);
    }

    #[rstest]
    fn test_font_helpers_bind_brand_families() {
        let display = font_display(Weight::Bold);
        assert_eq!(display.family, Family::Name("Bricolage Grotesque"));
        assert_eq!(display.weight, Weight::Bold);

        let ui = font_ui(Weight::Medium);
        assert_eq!(ui.family, Family::Name("Plus Jakarta Sans"));
        assert_eq!(ui.weight, Weight::Medium);

        let mono = font_mono(Weight::Semibold);
        assert_eq!(mono.family, Family::Name("JetBrains Mono"));
        assert_eq!(mono.weight, Weight::Semibold);
    }

    #[rstest]
    #[case(ThemeMode::Dark)]
    #[case(ThemeMode::Light)]
    fn test_iced_theme_and_style_builders(#[case] mode: ThemeMode) {
        let palette = mode.palette();
        let theme = mode.iced_theme();
        assert_eq!(theme.palette().background, palette.bg);
        assert_eq!(theme.palette().text, palette.text_primary);
        assert_eq!(theme.palette().primary, palette.accent);

        let header = header_container_style(palette)(&theme);
        assert_eq!(header.background, Some(palette.header_bg.into()));
        assert_eq!(header.text_color, Some(palette.text_primary));

        let slot = media_slot_style(palette)(&theme);
        assert_eq!(slot.background, Some(palette.media_slot_bg.into()));

        let banner = permission_banner_style(palette)(&theme);
        assert_eq!(banner.background, Some(palette.surface_1.into()));
        assert_eq!(banner.border.color, palette.status_warn);
        assert_eq!(banner.border.width, 1.0);

        let card_active = card_button_style(palette)(&theme, button::Status::Active);
        assert_eq!(card_active.background, Some(palette.surface_1.into()));
        assert_eq!(card_active.border.color, palette.border);
        assert_eq!(card_active.border.width, 1.0);
        assert_eq!(card_active.border.radius, 12.0.into());

        let card_hover = card_button_style(palette)(&theme, button::Status::Hovered);
        assert_eq!(card_hover.border.color, palette.accent);
        assert_eq!(card_hover.text_color, palette.accent);

        let card_pressed = card_button_style(palette)(&theme, button::Status::Pressed);
        assert_eq!(card_pressed.background, Some(palette.surface_2.into()));
        assert_eq!(card_pressed.border.color, palette.accent);

        let primary_active = primary_button_style(palette)(&theme, button::Status::Active);
        assert_eq!(
            primary_active.background,
            Some(palette.accent_button.into())
        );
        assert_eq!(primary_active.text_color, palette.accent_fg);
        assert_eq!(primary_active.border.radius, 8.0.into());

        let primary_disabled = primary_button_style(palette)(&theme, button::Status::Disabled);
        assert!(primary_disabled.text_color.a < 1.0);

        let secondary_active = secondary_button_style(palette)(&theme, button::Status::Active);
        assert_eq!(secondary_active.background, Some(palette.surface_1.into()));
        assert_eq!(secondary_active.border.color, palette.border);
        assert_eq!(secondary_active.border.width, 1.0);
        assert_eq!(secondary_active.border.radius, 8.0.into());

        let secondary_hover = secondary_button_style(palette)(&theme, button::Status::Hovered);
        assert_eq!(secondary_hover.background, Some(palette.surface_2.into()));
        assert_eq!(secondary_hover.border.color, palette.accent);

        let secondary_disabled = secondary_button_style(palette)(&theme, button::Status::Disabled);
        assert!(secondary_disabled.text_color.a < 1.0);
    }

    #[rstest]
    #[case(ThemeMode::Dark)]
    #[case(ThemeMode::Light)]
    fn test_detail_screen_style_builders(#[case] mode: ThemeMode) {
        let palette = mode.palette();
        let theme = mode.iced_theme();

        let rail = rail_container_style(palette)(&theme);
        assert_eq!(rail.background, Some(palette.surface_1.into()));

        let inspector = inspector_container_style(palette)(&theme);
        assert_eq!(inspector.background, Some(palette.surface_1.into()));

        let rail_active = rail_item_style(palette, true)(&theme, button::Status::Active);
        assert_eq!(rail_active.background, Some(palette.surface_2.into()));
        assert_eq!(rail_active.border.color, palette.border);
        assert_eq!(rail_active.text_color, palette.text_primary);

        let rail_inactive = rail_item_style(palette, false)(&theme, button::Status::Active);
        assert_eq!(rail_inactive.background, None);
        assert_eq!(rail_inactive.text_color, palette.text_secondary);

        let rail_disabled = rail_item_style(palette, false)(&theme, button::Status::Disabled);
        assert_eq!(rail_disabled.text_color, palette.text_muted);

        let crumb = breadcrumb_button_style(palette)(&theme, button::Status::Active);
        assert_eq!(crumb.background, None);
        assert_eq!(crumb.text_color, palette.text_primary);

        let seg_bar = segmented_bar_style(palette)(&theme);
        assert_eq!(seg_bar.background, Some(palette.surface_1.into()));
        assert_eq!(seg_bar.border.color, palette.border);

        let seg_active = segmented_tab_style(palette, true)(&theme, button::Status::Active);
        assert_eq!(seg_active.background, Some(palette.surface_2.into()));
        assert_eq!(seg_active.text_color, palette.text_primary);

        let seg_active_static =
            segmented_tab_style(palette, true)(&theme, button::Status::Disabled);
        assert_eq!(seg_active_static.background, Some(palette.surface_2.into()));
        assert_eq!(seg_active_static.text_color, palette.text_primary);
        assert_eq!(seg_active_static.text_color.a, 1.0);

        let seg_disabled = segmented_tab_style(palette, false)(&theme, button::Status::Disabled);
        assert!(seg_disabled.text_color.a < 1.0);

        let section_normal = section_card_style(palette, false)(&theme);
        assert_eq!(section_normal.background, Some(palette.surface_1.into()));
        assert_eq!(section_normal.border.color, palette.border);

        let section_hi = section_card_style(palette, true)(&theme);
        assert_eq!(section_hi.border.color, palette.accent);

        let tile_active = read_only_tile_style(palette, true)(&theme);
        assert_eq!(tile_active.background, Some(palette.surface_2.into()));
        assert_eq!(tile_active.border.color, palette.accent);
        assert_eq!(tile_active.text_color, Some(palette.accent));

        let tile_inactive = read_only_tile_style(palette, false)(&theme);
        assert_eq!(tile_inactive.background, Some(palette.surface_1.into()));
        assert_eq!(tile_inactive.border.color, palette.border);
        assert_eq!(tile_inactive.text_color, Some(palette.text_secondary));

        let track = dpi_track_style(palette)(&theme);
        assert_eq!(track.background, Some(palette.surface_2.into()));

        let fill = dpi_fill_style(palette)(&theme);
        assert_eq!(fill.background, Some(palette.accent.into()));

        let err_banner = error_banner_style(palette)(&theme);
        assert_eq!(err_banner.background, Some(palette.surface_1.into()));
        assert_eq!(err_banner.border.color, palette.status_err);
        assert_eq!(err_banner.border.width, 1.0);

        let opt_active = option_tile_button_style(palette, true)(&theme, button::Status::Active);
        assert_eq!(opt_active.background, Some(palette.surface_2.into()));
        assert_eq!(opt_active.border.color, palette.accent);
        assert_eq!(opt_active.text_color, palette.accent);

        let opt_active_disabled =
            option_tile_button_style(palette, true)(&theme, button::Status::Disabled);
        assert_eq!(opt_active_disabled.text_color.a, 1.0);

        let opt_inactive = option_tile_button_style(palette, false)(&theme, button::Status::Active);
        assert_eq!(opt_inactive.background, Some(palette.surface_1.into()));
        assert_eq!(opt_inactive.border.color, palette.border);

        let opt_hover = option_tile_button_style(palette, false)(&theme, button::Status::Hovered);
        assert_eq!(opt_hover.border.color, palette.accent);
        assert_eq!(opt_hover.text_color, palette.text_primary);

        let opt_disabled =
            option_tile_button_style(palette, false)(&theme, button::Status::Disabled);
        assert!(opt_disabled.text_color.a < 1.0);

        let slider_active = dpi_slider_style(palette)(&theme, slider::Status::Active);
        assert_eq!(slider_active.rail.backgrounds.0, palette.accent.into());
        assert_eq!(slider_active.rail.backgrounds.1, palette.surface_2.into());
        assert_eq!(slider_active.handle.background, palette.accent.into());

        let slider_hovered = dpi_slider_style(palette)(&theme, slider::Status::Hovered);
        assert_eq!(
            slider_hovered.handle.background,
            palette.text_primary.into()
        );
    }

    #[rstest]
    #[case(ThemeMode::Dark)]
    #[case(ThemeMode::Light)]
    fn test_lighting_style_builders(#[case] mode: ThemeMode) {
        let palette = mode.palette();
        let theme = mode.iced_theme();
        let jade = hex(0x10B981);

        let swatch_selected =
            swatch_button_style(palette, jade, true)(&theme, button::Status::Active);
        assert_eq!(swatch_selected.background, Some(jade.into()));
        assert_eq!(swatch_selected.border.color, palette.text_primary);
        assert_eq!(swatch_selected.border.width, 2.0);

        let swatch_idle = swatch_button_style(palette, jade, false)(&theme, button::Status::Active);
        assert_eq!(swatch_idle.background, Some(jade.into()));
        assert_eq!(swatch_idle.border.color, palette.border);
        assert_eq!(swatch_idle.border.width, 1.0);

        let swatch_hover =
            swatch_button_style(palette, jade, false)(&theme, button::Status::Hovered);
        assert_eq!(swatch_hover.border.color, palette.accent);

        let swatch_disabled =
            swatch_button_style(palette, jade, false)(&theme, button::Status::Disabled);
        assert!(swatch_disabled.border.color.a < 1.0);

        let preview = lighting_preview_container_style(palette)(&theme);
        assert_eq!(preview.background, Some(palette.media_slot_bg.into()));
        assert_eq!(preview.border.color, palette.border);

        let badge_on = lighting_zone_badge_style(palette, jade, true)(&theme);
        assert_eq!(badge_on.background, Some(jade.into()));

        let badge_off = lighting_zone_badge_style(palette, jade, false)(&theme);
        assert_eq!(badge_off.background, Some(hex(0x24302C).into()));
        assert_eq!(badge_off.border.color, palette.border);
    }
}
