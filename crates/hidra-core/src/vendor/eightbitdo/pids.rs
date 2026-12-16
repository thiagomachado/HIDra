use crate::model::DeviceType;

/// USB Product ID reported by 8BitDo wireless receivers when idle (no active controller).
pub const PID_IDLE: u16 = 0x3109;

/// Static catalog entry describing a known 8BitDo Product ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EightBitDoModelInfo {
    pub name: &'static str,
    pub device_type: DeviceType,
}

/// Looks up model metadata for a known 8BitDo Product ID.
pub fn lookup_pid(pid: u16) -> Option<EightBitDoModelInfo> {
    let (name, device_type) = match pid {
        // Receivers, adapters, and docks
        PID_IDLE => ("Receiver (Idle)", DeviceType::Receiver),
        0x3107 => ("USB Wireless Adapter 2 (Idle)", DeviceType::Receiver),
        0x3100 => ("USB Wireless Adapter", DeviceType::Receiver),
        0x3104 => ("USB Wireless Adapter (Classic)", DeviceType::Receiver),
        0x3105 => ("USB Wireless Adapter 2", DeviceType::Receiver),
        0x3106 => ("Ultimate Wireless Receiver", DeviceType::Receiver),
        0x310b => ("XInput Wireless Receiver", DeviceType::Receiver),
        0x3016 => ("Ultimate C Receiver", DeviceType::Receiver),
        0x9028 => ("N64 Retro Receiver", DeviceType::Receiver),
        0x902a => ("NGC Retro Receiver", DeviceType::Receiver),
        0x902b => ("Saturn Retro Receiver", DeviceType::Receiver),
        0x20a8 => ("Arcade Controller Receiver", DeviceType::Receiver),
        0x600d => ("Pro 3 Charging Dock", DeviceType::Dock),

        // Gamepads, arcade sticks, and modkits
        0x3012 | 0x3013 | 0x6008 => ("Ultimate 2.4G", DeviceType::Gamepad),
        0x3011 => ("Ultimate Wired (PC)", DeviceType::Gamepad),
        0x6007 => ("Ultimate Bluetooth", DeviceType::Gamepad),
        0x6012 | 0x6013 => ("Ultimate 2", DeviceType::Gamepad),
        0x600f | 0x6011 => ("Ultimate 2 Bluetooth", DeviceType::Gamepad),
        0x301a => ("Ultimate 2C Bluetooth", DeviceType::Gamepad),
        0x310a | 0x301c => ("Ultimate 2C Wireless", DeviceType::Gamepad),
        0x209e | 0x209c => ("Ultimate 3", DeviceType::Gamepad),
        0x208c | 0x208f => ("Ultimate 3C", DeviceType::Gamepad),
        0x2066 | 0x207d => ("Ultimate 3C Plus", DeviceType::Gamepad),
        0x2088 | 0x2089 => ("Ultimate 3C Bluetooth", DeviceType::Gamepad),
        0x6003 | 0x6006 => ("Pro 2", DeviceType::Gamepad),
        0x3010 => ("Pro 2 Wired", DeviceType::Gamepad),
        0x6009 | 0x600a => ("Pro 3", DeviceType::Gamepad),
        0x6002 => ("SN30 Pro+", DeviceType::Gamepad),
        0x207c | 0x207a => ("SN30 Pro", DeviceType::Gamepad),
        0x2100 | 0x2101 => ("SN30 Pro for Android", DeviceType::Gamepad),
        0x5112 => ("Lite 2", DeviceType::Gamepad),
        0x5111 => ("Lite SE", DeviceType::Gamepad),
        0x301e => ("Ultimate Mobile Gaming Controller", DeviceType::Gamepad),
        0x200b => (
            "Ultimate Mobile Gaming Controller (Xbox)",
            DeviceType::Gamepad,
        ),
        0x3026 | 0x3027 => ("Ultimate 3-mode Controller for Xbox", DeviceType::Gamepad),
        0x901a => ("Arcade Stick", DeviceType::Joystick),
        0x20aa | 0x20a7 => ("Arcade Controller", DeviceType::Joystick),
        0x600b | 0x600c => ("Arcade Controller (Leverless)", DeviceType::Gamepad),
        0x2062 | 0x2085 => ("Arcade Controller 2 (Leverless)", DeviceType::Gamepad),
        0x3004 | 0x3019 => ("64 Controller", DeviceType::Gamepad),
        0x3021 => ("N64 Modkit", DeviceType::Gamepad),
        0x5750 => ("NGC Modkit", DeviceType::Gamepad),
        0x2084 | 0x206e => ("NGC Wireless Controller", DeviceType::Gamepad),
        0x2039 | 0x2056 => ("Cube 2", DeviceType::Gamepad),
        0x203e => ("Dual Super Buttons", DeviceType::ProgrammableController),

        // Keyboards and numpads
        0x5200 | 0x5201 => ("Retro Mechanical Keyboard", DeviceType::Keyboard),
        0x5209 | 0x520a => ("Retro 108 Mechanical Keyboard", DeviceType::Keyboard),
        0x2028 | 0x202e => ("Retro Mechanical Keyboard (Xbox)", DeviceType::Keyboard),
        0x203a | 0x2049 => ("Retro 68 Mechanical Keyboard", DeviceType::Keyboard),
        0x205a => ("ASLG Mechanical Keyboard", DeviceType::Keyboard),
        0xa002 | 0xa000 => ("Ultimate Mechanical Keyboard", DeviceType::Keyboard),
        0x5203 | 0x5204 => ("Retro 18 Mechanical Numpad", DeviceType::Numpad),

        // Mice
        0x5205 | 0x5206 => ("Retro R8 Mouse", DeviceType::Mouse),
        0x205d | 0x2060 => ("ASLG Mouse", DeviceType::Mouse),
        0x2076 | 0x2075 => ("SN30 Mouse", DeviceType::Mouse),

        _ => return None,
    };
    Some(EightBitDoModelInfo { name, device_type })
}

/// Looks up model metadata for a known 8BitDo XInput Product ID.
pub fn lookup_xinput_pid(pid: u16) -> Option<EightBitDoModelInfo> {
    let (name, device_type) = match pid {
        0x3106 => ("Ultimate 2.4G", DeviceType::Gamepad),
        0x310b => ("XInput Wireless Receiver", DeviceType::Receiver),
        _ => return None,
    };
    Some(EightBitDoModelInfo { name, device_type })
}

/// Returns `true` if channel `0x04` frames for `pid` carry a CRC-16/MODBUS payload checksum.
pub fn uses_payload_crc(pid: u16) -> bool {
    matches!(
        pid,
        0x6006 | 0x3010 | 0x3011 | 0x6007 | PID_IDLE | 0x6009 | 0x6012 | 0x600f | 0x600b | 0x2062
    )
}

/// Returns `true` if channel `0x04` TX frames for `pid` omit the legacy length byte after `0x81`.
pub fn omits_tx_length_byte(pid: u16) -> bool {
    matches!(pid, 0x6009 | 0x2028 | 0x6012 | 0x600f | 0x600b | 0x2062)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_known_pids_across_all_categories_and_returns_none_for_unknown() {
        let cases = [
            // Receivers, adapters, and dock
            (PID_IDLE, "Receiver (Idle)", DeviceType::Receiver),
            (0x3105, "USB Wireless Adapter 2", DeviceType::Receiver),
            (0x9028, "N64 Retro Receiver", DeviceType::Receiver),
            (0x600d, "Pro 3 Charging Dock", DeviceType::Dock),
            // Gamepads, joysticks, and programmable controller
            (0x3012, "Ultimate 2.4G", DeviceType::Gamepad),
            (0x3013, "Ultimate 2.4G", DeviceType::Gamepad),
            (0x6008, "Ultimate 2.4G", DeviceType::Gamepad),
            (0x3010, "Pro 2 Wired", DeviceType::Gamepad),
            (0x3011, "Ultimate Wired (PC)", DeviceType::Gamepad),
            (0x6007, "Ultimate Bluetooth", DeviceType::Gamepad),
            (0x6009, "Pro 3", DeviceType::Gamepad),
            (0x600b, "Arcade Controller (Leverless)", DeviceType::Gamepad),
            (0x901a, "Arcade Stick", DeviceType::Joystick),
            (0x20aa, "Arcade Controller", DeviceType::Joystick),
            (
                0x203e,
                "Dual Super Buttons",
                DeviceType::ProgrammableController,
            ),
            // Keyboards and numpad
            (0x5200, "Retro Mechanical Keyboard", DeviceType::Keyboard),
            (0xa002, "Ultimate Mechanical Keyboard", DeviceType::Keyboard),
            (0x5203, "Retro 18 Mechanical Numpad", DeviceType::Numpad),
            // Mice
            (0x5205, "Retro R8 Mouse", DeviceType::Mouse),
            (0x205d, "ASLG Mouse", DeviceType::Mouse),
            (0x2076, "SN30 Mouse", DeviceType::Mouse),
        ];

        for (pid, expected_name, expected_type) in cases {
            assert_eq!(
                lookup_pid(pid),
                Some(EightBitDoModelInfo {
                    name: expected_name,
                    device_type: expected_type,
                }),
                "unexpected lookup result for PID 0x{pid:04x}"
            );
        }

        let all_known_pids: [u16; 84] = [
            PID_IDLE, 0x3107, 0x3100, 0x3104, 0x3105, 0x3106, 0x310b, 0x3016, 0x9028, 0x902a,
            0x902b, 0x20a8, 0x600d, 0x3012, 0x3013, 0x6008, 0x3011, 0x6007, 0x6012, 0x6013, 0x600f,
            0x6011, 0x301a, 0x310a, 0x301c, 0x209e, 0x209c, 0x208c, 0x208f, 0x2066, 0x207d, 0x2088,
            0x2089, 0x6003, 0x6006, 0x3010, 0x6009, 0x600a, 0x6002, 0x207c, 0x207a, 0x2100, 0x2101,
            0x5112, 0x5111, 0x301e, 0x200b, 0x3026, 0x3027, 0x901a, 0x20aa, 0x20a7, 0x600b, 0x600c,
            0x2062, 0x2085, 0x3004, 0x3019, 0x3021, 0x5750, 0x2084, 0x206e, 0x2039, 0x2056, 0x203e,
            0x5200, 0x5201, 0x5209, 0x520a, 0x2028, 0x202e, 0x203a, 0x2049, 0x205a, 0xa002, 0xa000,
            0x5203, 0x5204, 0x5205, 0x5206, 0x205d, 0x2060, 0x2076, 0x2075,
        ];
        for pid in all_known_pids {
            assert!(
                lookup_pid(pid).is_some(),
                "expected catalog entry for PID 0x{pid:04x}"
            );
        }

        assert_eq!(lookup_pid(0x0000), None);
        assert_eq!(lookup_pid(0x9999), None);
    }

    #[test]
    fn classifies_crc_and_length_byte_framing_flags() {
        for pid in [
            0x6006, 0x3010, 0x3011, 0x6007, 0x3109, 0x6009, 0x6012, 0x600f, 0x600b, 0x2062,
        ] {
            assert!(uses_payload_crc(pid), "expected CRC for 0x{pid:04x}");
        }
        assert!(!uses_payload_crc(0x3012));
        assert!(!uses_payload_crc(0x3013));

        for pid in [0x6009, 0x2028, 0x6012, 0x600f, 0x600b, 0x2062] {
            assert!(
                omits_tx_length_byte(pid),
                "expected no length byte for 0x{pid:04x}"
            );
        }
        assert!(!omits_tx_length_byte(0x3109));
        assert!(!omits_tx_length_byte(0x3012));
    }

    #[test]
    fn resolves_known_xinput_pids_and_returns_none_for_unknown() {
        assert_eq!(
            lookup_xinput_pid(0x3106),
            Some(EightBitDoModelInfo {
                name: "Ultimate 2.4G",
                device_type: DeviceType::Gamepad,
            })
        );
        assert_eq!(
            lookup_xinput_pid(0x310b),
            Some(EightBitDoModelInfo {
                name: "XInput Wireless Receiver",
                device_type: DeviceType::Receiver,
            })
        );
        assert_eq!(lookup_xinput_pid(0x9999), None);
    }
}
