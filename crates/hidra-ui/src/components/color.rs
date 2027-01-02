use hidra_core::capabilities::RgbColor;
use iced::Color;

use crate::mouse_detail_model::BatterySeverity;
use crate::theme::Palette;

pub fn rgb_to_iced_color(rgb: RgbColor, brightness_pct: u8) -> Color {
    let scale = (f32::from(brightness_pct.clamp(5, 100)) / 100.0).clamp(0.25, 1.0);
    Color::from_rgb(
        (f32::from(rgb.r) / 255.0) * scale,
        (f32::from(rgb.g) / 255.0) * scale,
        (f32::from(rgb.b) / 255.0) * scale,
    )
}

pub fn hex_to_rgb(hex: &str) -> RgbColor {
    RgbColor::from_hex(hex.trim()).unwrap_or(RgbColor {
        r: 0x10,
        g: 0xB9,
        b: 0x81,
    })
}

pub fn rgb_to_hsv(rgb: RgbColor) -> (u16, u8, u8) {
    let r = f32::from(rgb.r) / 255.0;
    let g = f32::from(rgb.g) / 255.0;
    let b = f32::from(rgb.b) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;

    let h = if delta <= f32::EPSILON {
        0.0
    } else if (max - r).abs() <= f32::EPSILON {
        60.0 * (((g - b) / delta).rem_euclid(6.0))
    } else if (max - g).abs() <= f32::EPSILON {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    let s = if max <= f32::EPSILON {
        0.0
    } else {
        (delta / max) * 100.0
    };
    let v = max * 100.0;
    (h.round() as u16 % 360, s.round() as u8, v.round() as u8)
}

pub fn hsv_to_rgb(h: u16, s: u8, v: u8) -> RgbColor {
    let h = f32::from(h % 360);
    let s = f32::from(s.min(100)) / 100.0;
    let v = f32::from(v.min(100)) / 100.0;
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = match (h / 60.0).floor() as u8 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    RgbColor {
        r: ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        g: ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        b: ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    }
}

pub fn color_to_hex(color: Color) -> String {
    let r = (color.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (color.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (color.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub fn battery_color(severity: BatterySeverity, palette: Palette) -> Color {
    match severity {
        BatterySeverity::Ok => palette.status_ok,
        BatterySeverity::Warn => palette.status_warn,
        BatterySeverity::Err => palette.status_err,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;
    use rstest::rstest;

    #[rstest]
    #[case("#FF0000", RgbColor { r: 255, g: 0, b: 0 })]
    #[case("#00FF00", RgbColor { r: 0, g: 255, b: 0 })]
    #[case("#0000FF", RgbColor { r: 0, g: 0, b: 255 })]
    #[case("#10B981", RgbColor { r: 0x10, g: 0xB9, b: 0x81 })]
    #[case(" #F0F5F3 ", RgbColor { r: 0xF0, g: 0xF5, b: 0xF3 })]
    fn test_hex_to_rgb_and_color_to_hex_round_trip(#[case] hex: &str, #[case] expected: RgbColor) {
        let rgb = hex_to_rgb(hex);
        assert_eq!(rgb, expected);

        let iced_color = Color::from_rgb8(rgb.r, rgb.g, rgb.b);
        assert_eq!(color_to_hex(iced_color), hex.trim().to_ascii_uppercase());
    }

    #[test]
    fn test_hex_to_rgb_falls_back_to_accent_on_invalid_input() {
        assert_eq!(
            hex_to_rgb("not-a-hex"),
            RgbColor {
                r: 0x10,
                g: 0xB9,
                b: 0x81
            }
        );
    }

    #[rstest]
    #[case(RgbColor { r: 255, g: 0, b: 0 }, (0, 100, 100))]
    #[case(RgbColor { r: 0, g: 255, b: 0 }, (120, 100, 100))]
    #[case(RgbColor { r: 0, g: 0, b: 255 }, (240, 100, 100))]
    #[case(RgbColor { r: 255, g: 255, b: 0 }, (60, 100, 100))]
    #[case(RgbColor { r: 0, g: 255, b: 255 }, (180, 100, 100))]
    #[case(RgbColor { r: 255, g: 0, b: 255 }, (300, 100, 100))]
    #[case(RgbColor { r: 0, g: 0, b: 0 }, (0, 0, 0))]
    #[case(RgbColor { r: 255, g: 255, b: 255 }, (0, 0, 100))]
    fn test_rgb_hsv_round_trip(#[case] rgb: RgbColor, #[case] expected_hsv: (u16, u8, u8)) {
        let hsv = rgb_to_hsv(rgb);
        assert_eq!(hsv, expected_hsv);
        assert_eq!(hsv_to_rgb(hsv.0, hsv.1, hsv.2), rgb);
    }

    #[test]
    fn test_rgb_to_iced_color_scales_and_clamps_brightness() {
        let white = RgbColor {
            r: 255,
            g: 255,
            b: 255,
        };
        let full = rgb_to_iced_color(white, 100);
        assert_eq!(full, Color::from_rgb(1.0, 1.0, 1.0));

        let min_clamped = rgb_to_iced_color(white, 0);
        assert!((min_clamped.r - 0.25).abs() < f32::EPSILON);
        assert!((min_clamped.g - 0.25).abs() < f32::EPSILON);
        assert!((min_clamped.b - 0.25).abs() < f32::EPSILON);

        let half = rgb_to_iced_color(white, 50);
        assert!((half.r - 0.5).abs() < f32::EPSILON);
    }

    #[rstest]
    #[case(ThemeMode::Dark)]
    #[case(ThemeMode::Light)]
    fn test_battery_color_maps_severity(#[case] mode: ThemeMode) {
        let palette = mode.palette();
        assert_eq!(
            battery_color(BatterySeverity::Ok, palette),
            palette.status_ok
        );
        assert_eq!(
            battery_color(BatterySeverity::Warn, palette),
            palette.status_warn
        );
        assert_eq!(
            battery_color(BatterySeverity::Err, palette),
            palette.status_err
        );
    }
}
