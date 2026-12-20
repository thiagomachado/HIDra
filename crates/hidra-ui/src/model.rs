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

/// Converts a discovery snapshot into ordered device card models:
/// categorized devices (with dedicated hardware photos) first, then generic/uncategorized
/// devices, preserving HID-before-non-HID relative order within each group.
pub fn cards_from_discovery(result: &DiscoveryResult) -> Vec<DeviceCardModel> {
    let hid_cards = result
        .hid
        .iter()
        .map(|dev| build_card(&dev.id, &dev.model, &dev.manufacturer, dev.device_type));
    let non_hid_cards = result
        .non_hid
        .iter()
        .map(|dev| build_card(&dev.id, &dev.model, &dev.manufacturer, dev.device_type));
    let mut cards: Vec<DeviceCardModel> = hid_cards.chain(non_hid_cards).collect();
    cards.sort_by_key(|card| matches!(card.media_kind, DeviceMediaKind::GenericMark));
    cards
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
            vendor_id: 0x1234,
            product_id: 0x0001,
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
            vendor_id: 0x1234,
            product_id: 0x0002,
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
    fn test_cards_from_discovery_orders_categorized_before_generic_preserving_relative_order() {
        let result = DiscoveryResult {
            hid: vec![
                sample_hid(
                    "hid-1",
                    "Acme",
                    "Wireless Receiver",
                    Some(DeviceType::Receiver),
                    None,
                ),
                sample_hid(
                    "hid-2",
                    "Acme",
                    "Wireless Mouse",
                    Some(DeviceType::Mouse),
                    None,
                ),
                sample_hid("hid-3", "Gamma", "Generic Interface", None, None),
            ],
            non_hid: vec![
                sample_non_hid("non-hid-1", "Beta", "Unknown Dongle", None),
                sample_non_hid(
                    "non-hid-2",
                    "Beta",
                    "USB Gamepad",
                    Some(DeviceType::Gamepad),
                ),
            ],
        };

        let cards = cards_from_discovery(&result);
        assert_eq!(
            cards,
            vec![
                DeviceCardModel {
                    id: "hid-2".to_owned(),
                    name: "Wireless Mouse".to_owned(),
                    media_kind: DeviceMediaKind::Photo(HardwarePhoto::Mouse),
                },
                DeviceCardModel {
                    id: "non-hid-2".to_owned(),
                    name: "USB Gamepad".to_owned(),
                    media_kind: DeviceMediaKind::Photo(HardwarePhoto::Gamepad),
                },
                DeviceCardModel {
                    id: "hid-1".to_owned(),
                    name: "Wireless Receiver".to_owned(),
                    media_kind: DeviceMediaKind::GenericMark,
                },
                DeviceCardModel {
                    id: "hid-3".to_owned(),
                    name: "Generic Interface".to_owned(),
                    media_kind: DeviceMediaKind::GenericMark,
                },
                DeviceCardModel {
                    id: "non-hid-1".to_owned(),
                    name: "Unknown Dongle".to_owned(),
                    media_kind: DeviceMediaKind::GenericMark,
                },
            ]
        );
    }

    #[test]
    fn test_cards_from_discovery_blank_model_falls_back_to_manufacturer_or_unknown() {
        let result = DiscoveryResult {
            hid: vec![
                sample_hid("h1", "  Gamma  ", "", Some(DeviceType::Keyboard), None),
                sample_hid("h2", "Acme", "   \t\n ", Some(DeviceType::Mouse), None),
                sample_hid("h3", "   ", "", None, None),
            ],
            non_hid: vec![
                sample_non_hid("n1", "  Beta ", "  ", Some(DeviceType::Gamepad)),
                sample_non_hid("n2", "", " ", None),
            ],
        };

        let cards = cards_from_discovery(&result);
        assert_eq!(
            cards.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            vec!["Gamma", "Acme", "Beta", "Unknown Device", "Unknown Device"]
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
                "Acme",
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
                    "Acme",
                    "Mouse",
                    Some(DeviceType::Mouse),
                    Some(ProbeWarning::ProbeTimeout),
                ),
                sample_hid(
                    "h2",
                    "Acme",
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
