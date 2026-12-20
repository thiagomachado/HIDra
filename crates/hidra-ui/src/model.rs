use crate::assets::HardwarePhoto;
use hidra_core::model::{DeviceType, DiscoveryResult, ProbeWarning};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceMediaKind {
    Photo(HardwarePhoto),
    GenericMark,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceCardModel {
    pub id: String,
    pub name: String,
    pub media_kind: DeviceMediaKind,
}

/// Maps a logical device type to its home-screen card media representation.
pub fn media_kind_for(device_type: Option<DeviceType>) -> DeviceMediaKind {
    match device_type {
        Some(DeviceType::Mouse | DeviceType::Trackball | DeviceType::Touchpad) => {
            DeviceMediaKind::Photo(HardwarePhoto::Mouse)
        }
        Some(DeviceType::Keyboard | DeviceType::Numpad) => {
            DeviceMediaKind::Photo(HardwarePhoto::Keyboard)
        }
        Some(
            DeviceType::Gamepad
            | DeviceType::Joystick
            | DeviceType::SteeringWheel
            | DeviceType::CarSimPedals
            | DeviceType::ProgrammableController,
        ) => DeviceMediaKind::Photo(HardwarePhoto::Gamepad),
        Some(DeviceType::Microphone) => DeviceMediaKind::Photo(HardwarePhoto::Mic),
        Some(DeviceType::Webcam) => DeviceMediaKind::Photo(HardwarePhoto::Webcam),
        Some(DeviceType::Headset | DeviceType::Speaker) => {
            DeviceMediaKind::Photo(HardwarePhoto::Headset)
        }
        Some(
            DeviceType::Receiver
            | DeviceType::Adapter
            | DeviceType::Dock
            | DeviceType::RemoteControl
            | DeviceType::Presenter
            | DeviceType::IlluminationLight
            | DeviceType::Unknown(_),
        )
        | None => DeviceMediaKind::GenericMark,
    }
}

fn resolve_display_name(model: &str, manufacturer: &str) -> String {
    let model = model.trim();
    if !model.is_empty() {
        return model.to_owned();
    }

    let manufacturer = manufacturer.trim();
    if !manufacturer.is_empty() {
        return manufacturer.to_owned();
    }

    "Unknown Device".to_owned()
}

fn build_card(
    id: &str,
    model: &str,
    manufacturer: &str,
    device_type: Option<DeviceType>,
) -> DeviceCardModel {
    DeviceCardModel {
        id: id.to_owned(),
        name: resolve_display_name(model, manufacturer),
        media_kind: media_kind_for(device_type),
    }
}

/// Converts a discovery snapshot into ordered device card models (HID first, then non-HID).
pub fn cards_from_discovery(result: &DiscoveryResult) -> Vec<DeviceCardModel> {
    let hid_cards = result
        .hid
        .iter()
        .map(|dev| build_card(&dev.id, &dev.model, &dev.manufacturer, dev.device_type));
    let non_hid_cards = result
        .non_hid
        .iter()
        .map(|dev| build_card(&dev.id, &dev.model, &dev.manufacturer, dev.device_type));
    hid_cards.chain(non_hid_cards).collect()
}

/// Returns `true` when any discovered HID device failed probing due to permission errors.
pub fn has_permission_denied(result: &DiscoveryResult) -> bool {
    result
        .hid
        .iter()
        .any(|dev| matches!(dev.warning, Some(ProbeWarning::PermissionDenied)))
}

/// Formats the header summary count for connected devices.
pub fn connected_devices_label(count: usize) -> String {
    if count == 1 {
        "1 connected device".to_owned()
    } else {
        format!("{count} connected devices")
    }
}

/// Computes the responsive grid column count for a given window width in logical pixels.
pub fn columns_for_width(window_width: f32) -> usize {
    if window_width.is_nan() || window_width < 640.0 {
        1
    } else if window_width < 1024.0 {
        2
    } else {
        3
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hidra_core::model::{DeviceProtocol, GENERIC_NON_HID_STATUS, HidDevice, NonHidDevice};
    use rstest::rstest;

    fn sample_hid(
        id: &str,
        manufacturer: &str,
        model: &str,
        device_type: Option<DeviceType>,
        warning: Option<ProbeWarning>,
    ) -> HidDevice {
        HidDevice {
            id: id.to_owned(),
            manufacturer: manufacturer.to_owned(),
            model: model.to_owned(),
            vendor_id: 0x046d,
            product_id: 0xc547,
            protocol: DeviceProtocol::UsbHid,
            device_type,
            slot: None,
            path: format!("/dev/hidraw-{id}"),
            warning,
        }
    }

    fn sample_non_hid(
        id: &str,
        manufacturer: &str,
        model: &str,
        device_type: Option<DeviceType>,
    ) -> NonHidDevice {
        NonHidDevice {
            id: id.to_owned(),
            manufacturer: manufacturer.to_owned(),
            model: model.to_owned(),
            vendor_id: 0x045e,
            product_id: 0x028e,
            bcd_device: None,
            serial_number: None,
            protocol: DeviceProtocol::XInput,
            device_type,
            path: format!("/dev/usb-{id}"),
            status: GENERIC_NON_HID_STATUS.to_owned(),
        }
    }

    #[rstest]
    #[case(Some(DeviceType::Mouse), DeviceMediaKind::Photo(HardwarePhoto::Mouse))]
    #[case(
        Some(DeviceType::Trackball),
        DeviceMediaKind::Photo(HardwarePhoto::Mouse)
    )]
    #[case(
        Some(DeviceType::Touchpad),
        DeviceMediaKind::Photo(HardwarePhoto::Mouse)
    )]
    #[case(
        Some(DeviceType::Keyboard),
        DeviceMediaKind::Photo(HardwarePhoto::Keyboard)
    )]
    #[case(
        Some(DeviceType::Numpad),
        DeviceMediaKind::Photo(HardwarePhoto::Keyboard)
    )]
    #[case(
        Some(DeviceType::Gamepad),
        DeviceMediaKind::Photo(HardwarePhoto::Gamepad)
    )]
    #[case(
        Some(DeviceType::Joystick),
        DeviceMediaKind::Photo(HardwarePhoto::Gamepad)
    )]
    #[case(
        Some(DeviceType::SteeringWheel),
        DeviceMediaKind::Photo(HardwarePhoto::Gamepad)
    )]
    #[case(
        Some(DeviceType::CarSimPedals),
        DeviceMediaKind::Photo(HardwarePhoto::Gamepad)
    )]
    #[case(
        Some(DeviceType::ProgrammableController),
        DeviceMediaKind::Photo(HardwarePhoto::Gamepad)
    )]
    #[case(
        Some(DeviceType::Microphone),
        DeviceMediaKind::Photo(HardwarePhoto::Mic)
    )]
    #[case(
        Some(DeviceType::Webcam),
        DeviceMediaKind::Photo(HardwarePhoto::Webcam)
    )]
    #[case(
        Some(DeviceType::Headset),
        DeviceMediaKind::Photo(HardwarePhoto::Headset)
    )]
    #[case(
        Some(DeviceType::Speaker),
        DeviceMediaKind::Photo(HardwarePhoto::Headset)
    )]
    #[case(Some(DeviceType::Receiver), DeviceMediaKind::GenericMark)]
    #[case(Some(DeviceType::Adapter), DeviceMediaKind::GenericMark)]
    #[case(Some(DeviceType::Dock), DeviceMediaKind::GenericMark)]
    #[case(Some(DeviceType::RemoteControl), DeviceMediaKind::GenericMark)]
    #[case(Some(DeviceType::Presenter), DeviceMediaKind::GenericMark)]
    #[case(Some(DeviceType::IlluminationLight), DeviceMediaKind::GenericMark)]
    #[case(Some(DeviceType::Unknown(0x99)), DeviceMediaKind::GenericMark)]
    #[case(None, DeviceMediaKind::GenericMark)]
    fn test_media_kind_for_device_types(
        #[case] device_type: Option<DeviceType>,
        #[case] expected: DeviceMediaKind,
    ) {
        assert_eq!(media_kind_for(device_type), expected);
    }

    #[test]
    fn test_cards_from_discovery_orders_hid_then_non_hid_with_names_only() {
        let result = DiscoveryResult {
            hid: vec![
                sample_hid(
                    "hid-1",
                    "Logitech",
                    "PRO X Superlight 2",
                    Some(DeviceType::Mouse),
                    None,
                ),
                sample_hid(
                    "hid-2",
                    "Logitech",
                    "Lightspeed Receiver",
                    Some(DeviceType::Receiver),
                    None,
                ),
            ],
            non_hid: vec![sample_non_hid(
                "non-hid-1",
                "Microsoft",
                "Xbox 360 Controller",
                Some(DeviceType::Gamepad),
            )],
        };

        let cards = cards_from_discovery(&result);
        assert_eq!(
            cards,
            vec![
                DeviceCardModel {
                    id: "hid-1".to_owned(),
                    name: "PRO X Superlight 2".to_owned(),
                    media_kind: DeviceMediaKind::Photo(HardwarePhoto::Mouse),
                },
                DeviceCardModel {
                    id: "hid-2".to_owned(),
                    name: "Lightspeed Receiver".to_owned(),
                    media_kind: DeviceMediaKind::GenericMark,
                },
                DeviceCardModel {
                    id: "non-hid-1".to_owned(),
                    name: "Xbox 360 Controller".to_owned(),
                    media_kind: DeviceMediaKind::Photo(HardwarePhoto::Gamepad),
                },
            ]
        );
    }

    #[test]
    fn test_cards_from_discovery_blank_model_falls_back_to_manufacturer_or_unknown() {
        let result = DiscoveryResult {
            hid: vec![
                sample_hid("h1", "  Keychron  ", "", Some(DeviceType::Keyboard), None),
                sample_hid("h2", "Logitech", "   \t\n ", Some(DeviceType::Mouse), None),
                sample_hid("h3", "   ", "", None, None),
            ],
            non_hid: vec![
                sample_non_hid("n1", "  8BitDo ", "  ", Some(DeviceType::Gamepad)),
                sample_non_hid("n2", "", " ", None),
            ],
        };

        let cards = cards_from_discovery(&result);
        assert_eq!(
            cards.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            vec![
                "Keychron",
                "Logitech",
                "Unknown Device",
                "8BitDo",
                "Unknown Device",
            ]
        );
    }

    #[test]
    fn test_has_permission_denied_detects_probe_warning() {
        let empty = DiscoveryResult {
            hid: vec![],
            non_hid: vec![],
        };
        assert!(!has_permission_denied(&empty));

        let timeout_only = DiscoveryResult {
            hid: vec![sample_hid(
                "h1",
                "Logitech",
                "Mouse",
                Some(DeviceType::Mouse),
                Some(ProbeWarning::ProbeTimeout),
            )],
            non_hid: vec![],
        };
        assert!(!has_permission_denied(&timeout_only));

        let with_denied = DiscoveryResult {
            hid: vec![
                sample_hid(
                    "h1",
                    "Logitech",
                    "Mouse",
                    Some(DeviceType::Mouse),
                    Some(ProbeWarning::ProbeTimeout),
                ),
                sample_hid(
                    "h2",
                    "Logitech",
                    "Keyboard",
                    Some(DeviceType::Keyboard),
                    Some(ProbeWarning::PermissionDenied),
                ),
            ],
            non_hid: vec![],
        };
        assert!(has_permission_denied(&with_denied));
    }

    #[rstest]
    #[case(0, "0 connected devices")]
    #[case(1, "1 connected device")]
    #[case(2, "2 connected devices")]
    fn test_connected_devices_label_singular_and_plural(
        #[case] count: usize,
        #[case] expected: &str,
    ) {
        assert_eq!(connected_devices_label(count), expected);
    }

    #[rstest]
    #[case(f32::NAN, 1)]
    #[case(-100.0, 1)]
    #[case(0.0, 1)]
    #[case(639.9, 1)]
    #[case(640.0, 2)]
    #[case(1023.9, 2)]
    #[case(1024.0, 3)]
    #[case(1280.0, 3)]
    fn test_columns_for_width_breakpoints_and_edge_cases(
        #[case] width: f32,
        #[case] expected: usize,
    ) {
        assert_eq!(columns_for_width(width), expected);
    }
}
