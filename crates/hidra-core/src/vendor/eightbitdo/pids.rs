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
        0x3012 | 0x3013 => ("Ultimate 2.4G", DeviceType::Gamepad),
        0x3010 | 0x3011 => ("Ultimate Bluetooth", DeviceType::Gamepad),
        0x6003 | 0x6006 => ("Pro 2", DeviceType::Gamepad),
        0x6007 | 0x6008 => ("Ultimate C / 2.4G", DeviceType::Gamepad),
        0x6009 => ("Pro 3", DeviceType::Gamepad),
        0x600b => ("Pro 2 (Wired/Edition)", DeviceType::Gamepad),
        0x6012 | 0x6013 => ("Ultimate 2", DeviceType::Gamepad),
        0x600f | 0x6011 => ("Ultimate BT 2", DeviceType::Gamepad),
        0x209c | 0x209e => ("Ultimate 3", DeviceType::Gamepad),
        0x2062 => ("HitBox 2", DeviceType::Gamepad),
        0xa002 => ("Ultimate (JP)", DeviceType::Gamepad),
        0x205d => ("ASLG Mouse", DeviceType::Mouse),
        0x3105 => ("Ultimate Wireless Receiver", DeviceType::Receiver),
        PID_IDLE => ("Receiver (Idle)", DeviceType::Receiver),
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
    fn resolves_known_pids_and_returns_none_for_unknown() {
        assert_eq!(
            lookup_pid(0x3012),
            Some(EightBitDoModelInfo {
                name: "Ultimate 2.4G",
                device_type: DeviceType::Gamepad,
            })
        );
        assert_eq!(
            lookup_pid(0x3013),
            Some(EightBitDoModelInfo {
                name: "Ultimate 2.4G",
                device_type: DeviceType::Gamepad,
            })
        );
        assert_eq!(
            lookup_pid(PID_IDLE),
            Some(EightBitDoModelInfo {
                name: "Receiver (Idle)",
                device_type: DeviceType::Receiver,
            })
        );
        assert_eq!(
            lookup_pid(0x6009),
            Some(EightBitDoModelInfo {
                name: "Pro 3",
                device_type: DeviceType::Gamepad,
            })
        );
        assert_eq!(
            lookup_pid(0x205d),
            Some(EightBitDoModelInfo {
                name: "ASLG Mouse",
                device_type: DeviceType::Mouse,
            })
        );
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
}
