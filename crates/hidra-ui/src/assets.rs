use iced::widget::{image, svg};
use iced::window::Icon;

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/brand/hidra-app-icon-256.png");

const BRAND_MARK_COLOR_DARK: &[u8] = include_bytes!("../assets/brand/hidra-mark-color-dark.svg");
const BRAND_MARK_COLOR_LIGHT: &[u8] = include_bytes!("../assets/brand/hidra-mark-color-light.svg");
const BRAND_MARK_MONO_DARK: &[u8] = include_bytes!("../assets/brand/hidra-mark-mono-dark.svg");
const BRAND_MARK_MONO_LIGHT: &[u8] = include_bytes!("../assets/brand/hidra-mark-mono-light.svg");

const HW_MOUSE_PNG: &[u8] = include_bytes!("../assets/hardware/hidra-hw-mouse.png");
const HW_KEYBOARD_PNG: &[u8] = include_bytes!("../assets/hardware/hidra-hw-keyboard-75.png");
const HW_GAMEPAD_PNG: &[u8] = include_bytes!("../assets/hardware/hidra-hw-gamepad.png");
const HW_MIC_PNG: &[u8] = include_bytes!("../assets/hardware/hidra-hw-mic.png");
const HW_WEBCAM_PNG: &[u8] = include_bytes!("../assets/hardware/hidra-hw-webcam.png");
const HW_HEADSET_PNG: &[u8] = include_bytes!("../assets/hardware/hidra-hw-headset.png");

pub const FONT_BYTES: &[&[u8]] = &[
    include_bytes!("../assets/fonts/BricolageGrotesque-Medium.ttf"),
    include_bytes!("../assets/fonts/BricolageGrotesque-SemiBold.ttf"),
    include_bytes!("../assets/fonts/BricolageGrotesque-Bold.ttf"),
    include_bytes!("../assets/fonts/PlusJakartaSans-Regular.ttf"),
    include_bytes!("../assets/fonts/PlusJakartaSans-Medium.ttf"),
    include_bytes!("../assets/fonts/PlusJakartaSans-SemiBold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Medium.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-SemiBold.ttf"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwarePhoto {
    Mouse,
    Keyboard,
    Gamepad,
    Mic,
    Webcam,
    Headset,
}

fn hardware_bytes(kind: HardwarePhoto) -> &'static [u8] {
    match kind {
        HardwarePhoto::Mouse => HW_MOUSE_PNG,
        HardwarePhoto::Keyboard => HW_KEYBOARD_PNG,
        HardwarePhoto::Gamepad => HW_GAMEPAD_PNG,
        HardwarePhoto::Mic => HW_MIC_PNG,
        HardwarePhoto::Webcam => HW_WEBCAM_PNG,
        HardwarePhoto::Headset => HW_HEADSET_PNG,
    }
}

pub fn brand_mark_color(dark: bool) -> svg::Handle {
    let bytes = if dark {
        BRAND_MARK_COLOR_DARK
    } else {
        BRAND_MARK_COLOR_LIGHT
    };
    svg::Handle::from_memory(bytes)
}

pub fn brand_mark_mono(dark: bool) -> svg::Handle {
    let bytes = if dark {
        BRAND_MARK_MONO_DARK
    } else {
        BRAND_MARK_MONO_LIGHT
    };
    svg::Handle::from_memory(bytes)
}

pub fn hardware_image(kind: HardwarePhoto) -> image::Handle {
    image::Handle::from_bytes(hardware_bytes(kind))
}

pub fn window_icon() -> Option<Icon> {
    iced::window::icon::from_file_data(APP_ICON_PNG, None).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

    #[test]
    fn test_all_fonts_embedded_and_non_empty() {
        assert_eq!(FONT_BYTES.len(), 9);
        for (idx, bytes) in FONT_BYTES.iter().enumerate() {
            assert!(bytes.len() > 4, "font {idx} is unexpectedly small");
            let magic = &bytes[..4];
            assert!(
                magic == [0x00, 0x01, 0x00, 0x00] || magic == b"OTTO",
                "font {idx} has unexpected header magic: {magic:?}"
            );
        }
    }

    #[test]
    fn test_brand_svgs_are_valid_utf8_svg() {
        for (name, bytes) in [
            ("color-dark", BRAND_MARK_COLOR_DARK),
            ("color-light", BRAND_MARK_COLOR_LIGHT),
            ("mono-dark", BRAND_MARK_MONO_DARK),
            ("mono-light", BRAND_MARK_MONO_LIGHT),
        ] {
            let text = std::str::from_utf8(bytes)
                .unwrap_or_else(|e| panic!("brand SVG {name} is not valid UTF-8: {e}"));
            assert!(text.contains("<svg"), "brand SVG {name} missing <svg tag");
        }
    }

    #[test]
    fn test_hardware_photos_are_800x600_png() {
        for kind in [
            HardwarePhoto::Mouse,
            HardwarePhoto::Keyboard,
            HardwarePhoto::Gamepad,
            HardwarePhoto::Mic,
            HardwarePhoto::Webcam,
            HardwarePhoto::Headset,
        ] {
            let bytes = hardware_bytes(kind);
            assert!(bytes.len() >= 24, "{kind:?} PNG too short");
            assert_eq!(&bytes[..8], PNG_SIGNATURE, "{kind:?} missing PNG signature");
            assert_eq!(&bytes[12..16], b"IHDR", "{kind:?} missing IHDR chunk");
            let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
            let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
            assert_eq!(width, 800, "{kind:?} width mismatch");
            assert_eq!(height, 600, "{kind:?} height mismatch");
        }
    }

    #[test]
    fn test_window_icon_decodes_successfully() {
        assert!(window_icon().is_some());
    }
}
