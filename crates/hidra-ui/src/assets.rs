use std::sync::LazyLock;

use iced::widget::{image, svg};
use iced::window::Icon;

const APP_ICON_PNG: &[u8] = include_bytes!("../assets/brand/hidra-app-icon-256.png");
const BRAND_EMBLEM_DARK_PNG: &[u8] = include_bytes!("../assets/brand/hidra-emblem-abyssal-256.png");
const BRAND_EMBLEM_LIGHT_PNG: &[u8] = include_bytes!("../assets/brand/hidra-emblem-light-256.png");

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

static BRAND_EMBLEM_DARK_HANDLE: LazyLock<image::Handle> =
    LazyLock::new(|| image::Handle::from_bytes(BRAND_EMBLEM_DARK_PNG));
static BRAND_EMBLEM_LIGHT_HANDLE: LazyLock<image::Handle> =
    LazyLock::new(|| image::Handle::from_bytes(BRAND_EMBLEM_LIGHT_PNG));

static HW_MOUSE_HANDLE: LazyLock<image::Handle> =
    LazyLock::new(|| image::Handle::from_bytes(hardware_bytes(HardwarePhoto::Mouse)));
static HW_KEYBOARD_HANDLE: LazyLock<image::Handle> =
    LazyLock::new(|| image::Handle::from_bytes(hardware_bytes(HardwarePhoto::Keyboard)));
static HW_GAMEPAD_HANDLE: LazyLock<image::Handle> =
    LazyLock::new(|| image::Handle::from_bytes(hardware_bytes(HardwarePhoto::Gamepad)));
static HW_MIC_HANDLE: LazyLock<image::Handle> =
    LazyLock::new(|| image::Handle::from_bytes(hardware_bytes(HardwarePhoto::Mic)));
static HW_WEBCAM_HANDLE: LazyLock<image::Handle> =
    LazyLock::new(|| image::Handle::from_bytes(hardware_bytes(HardwarePhoto::Webcam)));
static HW_HEADSET_HANDLE: LazyLock<image::Handle> =
    LazyLock::new(|| image::Handle::from_bytes(hardware_bytes(HardwarePhoto::Headset)));

pub fn brand_emblem(dark: bool) -> image::Handle {
    if dark {
        BRAND_EMBLEM_DARK_HANDLE.clone()
    } else {
        BRAND_EMBLEM_LIGHT_HANDLE.clone()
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

fn brand_mark_mono_bytes(dark: bool) -> &'static [u8] {
    if dark {
        BRAND_MARK_MONO_LIGHT
    } else {
        BRAND_MARK_MONO_DARK
    }
}

pub fn brand_mark_mono(dark: bool) -> svg::Handle {
    svg::Handle::from_memory(brand_mark_mono_bytes(dark))
}

pub fn hardware_image(kind: HardwarePhoto) -> image::Handle {
    match kind {
        HardwarePhoto::Mouse => HW_MOUSE_HANDLE.clone(),
        HardwarePhoto::Keyboard => HW_KEYBOARD_HANDLE.clone(),
        HardwarePhoto::Gamepad => HW_GAMEPAD_HANDLE.clone(),
        HardwarePhoto::Mic => HW_MIC_HANDLE.clone(),
        HardwarePhoto::Webcam => HW_WEBCAM_HANDLE.clone(),
        HardwarePhoto::Headset => HW_HEADSET_HANDLE.clone(),
    }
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
    fn test_brand_emblems_are_256x256_png() {
        for (name, bytes) in [
            ("abyssal", BRAND_EMBLEM_DARK_PNG),
            ("light", BRAND_EMBLEM_LIGHT_PNG),
        ] {
            assert!(bytes.len() >= 24, "emblem {name} PNG too short");
            assert_eq!(
                &bytes[..8],
                PNG_SIGNATURE,
                "emblem {name} missing PNG signature"
            );
            assert_eq!(&bytes[12..16], b"IHDR", "emblem {name} missing IHDR chunk");
            let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
            let height = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
            assert_eq!(width, 256, "emblem {name} width mismatch");
            assert_eq!(height, 256, "emblem {name} height mismatch");
        }
    }

    #[test]
    fn test_brand_emblem_returns_stable_handle_ids() {
        assert_eq!(brand_emblem(true), brand_emblem(true));
        assert_eq!(brand_emblem(false), brand_emblem(false));
        assert_ne!(brand_emblem(true), brand_emblem(false));
    }

    #[test]
    fn test_window_icon_decodes_successfully() {
        assert!(window_icon().is_some());
    }

    #[test]
    fn test_brand_mark_mono_selects_ink_for_background() {
        let on_dark = std::str::from_utf8(brand_mark_mono_bytes(true)).unwrap();
        let on_light = std::str::from_utf8(brand_mark_mono_bytes(false)).unwrap();
        assert!(
            on_dark.contains("#F0F5F3"),
            "dark theme mono mark should use light ink #F0F5F3"
        );
        assert!(
            on_light.contains("#0E1413"),
            "light theme mono mark should use dark ink #0E1413"
        );
    }

    #[test]
    fn test_hardware_image_returns_stable_handle_ids() {
        for kind in [
            HardwarePhoto::Mouse,
            HardwarePhoto::Keyboard,
            HardwarePhoto::Gamepad,
            HardwarePhoto::Mic,
            HardwarePhoto::Webcam,
            HardwarePhoto::Headset,
        ] {
            assert_eq!(
                hardware_image(kind),
                hardware_image(kind),
                "{kind:?} handle ID should remain stable across calls"
            );
        }
    }
}
