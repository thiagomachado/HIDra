use crate::assets::HardwarePhoto;
use hidra_core::device_config::is_concrete_category;
use hidra_core::model::{DeviceProtocol, DeviceType, DiscoveryResult, ProbeWarning};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceSection {
    Editable,
    ReadOnly,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeSections<'a> {
    pub editable: Vec<&'a DeviceCardModel>,
    pub read_only: Vec<&'a DeviceCardModel>,
    pub unsupported: Vec<&'a DeviceCardModel>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceMediaKind {
    Photo(HardwarePhoto),
    GenericMark,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceCardModel {
    pub id: String,
    pub name: String,
    pub manufacturer: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub protocol: DeviceProtocol,
    pub device_type: Option<DeviceType>,
    pub slot: Option<u8>,
    pub path: String,
    pub media_kind: DeviceMediaKind,
    pub configurable: bool,
}

impl DeviceCardModel {
    /// Returns `true` when this device is categorized as a mouse.
    pub fn is_mouse(&self) -> bool {
        self.device_type == Some(DeviceType::Mouse)
    }

    /// Returns `true` when this device has an interactive configuration view in the current UI.
    pub fn is_editable(&self) -> bool {
        self.configurable && self.is_mouse()
    }

    /// Classifies this device card into one of the three Home Dashboard sections.
    pub fn section(&self) -> DeviceSection {
        if self.is_editable() {
            DeviceSection::Editable
        } else if is_concrete_category(self.device_type) {
            DeviceSection::ReadOnly
        } else {
            DeviceSection::Unsupported
        }
    }

    /// Formats the device protocol as a concise UI label.
    pub fn short_protocol_label(&self) -> String {
        short_protocol_label(&self.protocol)
    }

    /// Formats the USB vendor and product IDs as `0xVVVV:0xPPPP`.
    pub fn vid_pid_label(&self) -> String {
        format!("0x{:04x}:0x{:04x}", self.vendor_id, self.product_id)
    }
}

/// Formats a [`DeviceProtocol`] as a concise UI label (without protocol version).
pub fn short_protocol_label(protocol: &DeviceProtocol) -> String {
    match protocol {
        DeviceProtocol::Vendor { name, .. } => name.clone(),
        DeviceProtocol::UsbHid => "USB/HID".to_owned(),
        DeviceProtocol::XInput => "XInput".to_owned(),
        DeviceProtocol::UsbVideo => "USB/Video".to_owned(),
    }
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

pub(crate) fn resolve_display_name(model: &str, manufacturer: &str) -> String {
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

/// Converts a discovery snapshot into ordered device card models:
/// categorized devices (with dedicated hardware photos) first, then generic/uncategorized
/// devices, preserving HID-before-non-HID relative order within each group.
pub fn cards_from_discovery(result: &DiscoveryResult) -> Vec<DeviceCardModel> {
    let hid_cards = result.hid.iter().map(|dev| DeviceCardModel {
        id: dev.id.clone(),
        name: resolve_display_name(&dev.model, &dev.manufacturer),
        manufacturer: dev.manufacturer.clone(),
        vendor_id: dev.vendor_id,
        product_id: dev.product_id,
        protocol: dev.protocol.clone(),
        device_type: dev.device_type,
        slot: dev.slot,
        path: dev.path.clone(),
        media_kind: media_kind_for(dev.device_type),
        configurable: dev.configurable,
    });
    let non_hid_cards = result.non_hid.iter().map(|dev| DeviceCardModel {
        id: dev.id.clone(),
        name: resolve_display_name(&dev.model, &dev.manufacturer),
        manufacturer: dev.manufacturer.clone(),
        vendor_id: dev.vendor_id,
        product_id: dev.product_id,
        protocol: dev.protocol.clone(),
        device_type: dev.device_type,
        slot: None,
        path: dev.path.clone(),
        media_kind: media_kind_for(dev.device_type),
        configurable: false,
    });
    let mut cards: Vec<DeviceCardModel> = hid_cards.chain(non_hid_cards).collect();
    cards.sort_by_key(|card| matches!(card.media_kind, DeviceMediaKind::GenericMark));
    cards
}

/// Partitions discovered device cards into the three Home Dashboard sections while preserving
/// their relative order inside each section.
pub fn partition_cards(devices: &[DeviceCardModel]) -> HomeSections<'_> {
    let mut editable = Vec::new();
    let mut read_only = Vec::new();
    let mut unsupported = Vec::new();

    for card in devices {
        match card.section() {
            DeviceSection::Editable => editable.push(card),
            DeviceSection::ReadOnly => read_only.push(card),
            DeviceSection::Unsupported => unsupported.push(card),
        }
    }

    HomeSections {
        editable,
        read_only,
        unsupported,
    }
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
            configurable: false,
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
            cards
                .iter()
                .map(|c| (c.id.as_str(), c.name.as_str(), c.media_kind))
                .collect::<Vec<_>>(),
            vec![
                (
                    "hid-2",
                    "Wireless Mouse",
                    DeviceMediaKind::Photo(HardwarePhoto::Mouse)
                ),
                (
                    "non-hid-2",
                    "USB Gamepad",
                    DeviceMediaKind::Photo(HardwarePhoto::Gamepad)
                ),
                ("hid-1", "Wireless Receiver", DeviceMediaKind::GenericMark),
                ("hid-3", "Generic Interface", DeviceMediaKind::GenericMark),
                ("non-hid-1", "Unknown Dongle", DeviceMediaKind::GenericMark),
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

    #[rstest]
    #[case(Some(DeviceType::Mouse), true)]
    #[case(Some(DeviceType::Trackball), false)]
    #[case(Some(DeviceType::Touchpad), false)]
    #[case(Some(DeviceType::Keyboard), false)]
    #[case(None, false)]
    fn test_device_card_is_mouse(#[case] device_type: Option<DeviceType>, #[case] expected: bool) {
        let result = DiscoveryResult {
            hid: vec![sample_hid("h1", "Acme", "Device", device_type, None)],
            non_hid: vec![],
        };
        let card = &cards_from_discovery(&result)[0];
        assert_eq!(card.is_mouse(), expected);
    }

    #[test]
    fn test_device_card_vid_pid_and_short_protocol_labels() {
        let mut vendor_dev = sample_hid("h1", "Acme", "Mouse", Some(DeviceType::Mouse), None);
        vendor_dev.vendor_id = 0x046d;
        vendor_dev.product_id = 0xc547;
        vendor_dev.protocol = DeviceProtocol::Vendor {
            name: "HID++".to_owned(),
            version: Some("HID++ 4.5".to_owned()),
        };

        let usb_dev = sample_hid("h2", "Acme", "USB Mouse", Some(DeviceType::Mouse), None);
        let xinput_dev = sample_non_hid("n1", "Acme", "Pad", Some(DeviceType::Gamepad));
        let mut video_dev = sample_non_hid("n2", "Acme", "Cam", Some(DeviceType::Webcam));
        video_dev.protocol = DeviceProtocol::UsbVideo;

        let result = DiscoveryResult {
            hid: vec![vendor_dev, usb_dev],
            non_hid: vec![xinput_dev, video_dev],
        };
        let cards = cards_from_discovery(&result);

        assert_eq!(cards[0].vid_pid_label(), "0x046d:0xc547");
        assert_eq!(cards[0].short_protocol_label(), "HID++");
        assert_eq!(cards[1].short_protocol_label(), "USB/HID");
        assert_eq!(cards[2].short_protocol_label(), "XInput");
        assert_eq!(cards[3].short_protocol_label(), "USB/Video");
    }

    #[rstest]
    #[case(true, Some(DeviceType::Mouse), DeviceSection::Editable)]
    #[case(true, Some(DeviceType::Keyboard), DeviceSection::ReadOnly)]
    #[case(false, Some(DeviceType::Mouse), DeviceSection::ReadOnly)]
    #[case(false, Some(DeviceType::Keyboard), DeviceSection::ReadOnly)]
    #[case(false, Some(DeviceType::Gamepad), DeviceSection::ReadOnly)]
    #[case(false, Some(DeviceType::Webcam), DeviceSection::ReadOnly)]
    #[case(false, Some(DeviceType::Receiver), DeviceSection::Unsupported)]
    #[case(false, Some(DeviceType::Unknown(0x99)), DeviceSection::Unsupported)]
    #[case(false, None, DeviceSection::Unsupported)]
    fn test_device_card_section_classification(
        #[case] configurable: bool,
        #[case] device_type: Option<DeviceType>,
        #[case] expected: DeviceSection,
    ) {
        let mut dev = sample_hid("h1", "Acme", "Device", device_type, None);
        dev.configurable = configurable;
        let result = DiscoveryResult {
            hid: vec![dev],
            non_hid: vec![],
        };
        let card = &cards_from_discovery(&result)[0];
        assert_eq!(card.section(), expected);
    }

    #[test]
    fn test_partition_cards_groups_and_preserves_relative_order() {
        let mut editable_1 = sample_hid("e1", "Acme", "Mouse 1", Some(DeviceType::Mouse), None);
        editable_1.configurable = true;
        let mut editable_2 = sample_hid("e2", "Acme", "Mouse 2", Some(DeviceType::Mouse), None);
        editable_2.configurable = true;
        let ro_kb = sample_hid("r1", "Acme", "KB", Some(DeviceType::Keyboard), None);
        let ro_pad = sample_non_hid("r2", "Acme", "Pad", Some(DeviceType::Gamepad));
        let u_recv = sample_hid("u1", "Acme", "Recv", Some(DeviceType::Receiver), None);
        let u_none = sample_hid("u2", "Acme", "Unknown", None, None);

        let result = DiscoveryResult {
            hid: vec![editable_1, ro_kb, u_recv, editable_2, u_none],
            non_hid: vec![ro_pad],
        };
        let cards = cards_from_discovery(&result);
        let sections = partition_cards(&cards);

        assert_eq!(
            sections
                .editable
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            vec!["e1", "e2"]
        );
        assert_eq!(
            sections
                .read_only
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            vec!["r1", "r2"]
        );
        assert_eq!(
            sections
                .unsupported
                .iter()
                .map(|c| c.id.as_str())
                .collect::<Vec<_>>(),
            vec!["u1", "u2"]
        );
    }
}
