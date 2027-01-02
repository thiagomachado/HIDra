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

    let toggled = mode.toggle();
    assert_eq!(toggled, ThemeMode::Light);
    assert!(!toggled.is_dark());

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
    assert_rgb_hex(p.bg, 0xB4C2BD);
    assert_rgb_hex(p.header_bg, 0xA7B6B1);
    assert_rgb_hex(p.surface_1, 0xC1CECA);
    assert_rgb_hex(p.surface_2, 0x9CAEA8);
    assert_rgb_hex(p.media_slot_bg, 0x9CAEA8);
    assert_rgb_hex(p.border, 0x7B9089);
    assert_rgb_hex(p.text_primary, 0x08100E);
    assert_rgb_hex(p.text_secondary, 0x1A2B26);
    assert_rgb_hex(p.text_muted, 0x2C403A);
    assert_rgb_hex(p.accent, 0x065246);
    assert_rgb_hex(p.accent_button, 0x065246);
    assert_rgb_hex(p.accent_fg, 0xF0F5F3);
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

    let seg_active_static = segmented_tab_style(palette, true)(&theme, button::Status::Disabled);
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

    let opt_disabled = option_tile_button_style(palette, false)(&theme, button::Status::Disabled);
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

    let swatch_selected = swatch_button_style(palette, jade, true)(&theme, button::Status::Active);
    assert_eq!(swatch_selected.background, Some(jade.into()));
    assert_eq!(swatch_selected.border.color, palette.text_primary);
    assert_eq!(swatch_selected.border.width, 2.0);

    let swatch_idle = swatch_button_style(palette, jade, false)(&theme, button::Status::Active);
    assert_eq!(swatch_idle.background, Some(jade.into()));
    assert_eq!(swatch_idle.border.color, palette.border);
    assert_eq!(swatch_idle.border.width, 1.0);

    let swatch_hover = swatch_button_style(palette, jade, false)(&theme, button::Status::Hovered);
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
