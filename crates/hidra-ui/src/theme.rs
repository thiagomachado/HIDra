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
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

impl ThemeMode {
    /// Alternates between [`ThemeMode::Dark`] (Fossa Abissal) and [`ThemeMode::Light`] (Névoa Mineral).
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
            "Fossa Abissal"
        } else {
            "Névoa Mineral"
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

    /// Névoa Mineral (light) palette.
    pub const LIGHT: Self = Self {
        bg: hex(0xB4C2BD),
        header_bg: hex(0xA7B6B1),
        surface_1: hex(0xC1CECA),
        surface_2: hex(0x9CAEA8),
        media_slot_bg: hex(0x9CAEA8),
        border: hex(0x7B9089),
        text_primary: hex(0x08100E),
        text_secondary: hex(0x1A2B26),
        text_muted: hex(0x2C403A),
        accent: hex(0x065246),
        accent_button: hex(0x065246),
        accent_fg: hex(0xF0F5F3),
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
mod tests;
