pub mod hidpp;

use crate::backend::{HidBackend, TransportError};
use crate::model::{
    DeviceProtocol, HidDevice, HidInterfaceInfo, PhysicalDeviceGroup, ProbeWarning,
};
use crate::vendor::VendorDriver;

/// USB Vendor ID for Logitech devices.
pub const LOGITECH_VENDOR_ID: u16 = 0x046d;

/// Selects the best HID++ vendor interface (`usage_page == 0xFF00`) for Logitech devices.
///
/// Prefers `usage == 0x0002` (long reports) over `usage == 0x0001` (short reports),
/// falling back to any other interface on usage page `0xFF00`.
pub fn select_hidpp_interface(
    vendor_id: u16,
    interfaces: &[HidInterfaceInfo],
) -> Option<&HidInterfaceInfo> {
    if vendor_id != LOGITECH_VENDOR_ID {
        return None;
    }

    let mut best: Option<(&HidInterfaceInfo, u8)> = None;
    for iface in interfaces.iter().filter(|i| i.usage_page == 0xFF00) {
        let rank = match iface.usage {
            0x0002 => 0,
            0x0001 => 1,
            _ => 2,
        };
        if best.is_none_or(|(_, best_rank)| rank < best_rank) {
            best = Some((iface, rank));
            if rank == 0 {
                break;
            }
        }
    }

    best.map(|(iface, _)| iface)
}

fn warning_from_transport_error(err: TransportError) -> ProbeWarning {
    match err {
        TransportError::PermissionDenied => ProbeWarning::PermissionDenied,
        TransportError::Timeout => ProbeWarning::ProbeTimeout,
        TransportError::Io(msg) => ProbeWarning::ProtocolError(msg),
    }
}

fn fallback_device(
    group: &PhysicalDeviceGroup,
    manufacturer: String,
    model: String,
    path: String,
    warning: ProbeWarning,
) -> HidDevice {
    HidDevice {
        id: String::new(),
        manufacturer,
        model,
        vendor_id: group.vendor_id,
        product_id: group.product_id,
        protocol: DeviceProtocol::UsbHid,
        device_type: None,
        slot: None,
        path,
        warning: Some(warning),
    }
}

/// Vendor driver for Logitech HID++ 2.0 devices and wireless receivers.
pub struct LogitechDriver;

impl VendorDriver for LogitechDriver {
    fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
        select_hidpp_interface(group.vendor_id, &group.interfaces).is_some()
    }

    fn vendor_name(&self, vendor_id: u16) -> Option<&'static str> {
        if vendor_id == LOGITECH_VENDOR_ID {
            Some("Logitech")
        } else {
            None
        }
    }

    fn probe(
        &self,
        group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Option<Vec<HidDevice>> {
        let hidpp_iface = select_hidpp_interface(group.vendor_id, &group.interfaces)?;

        let manufacturer = group
            .manufacturer
            .clone()
            .or_else(|| self.vendor_name(group.vendor_id).map(str::to_string))
            .unwrap_or_else(|| "Unknown".to_string());
        let model = group
            .product
            .clone()
            .unwrap_or_else(|| "Unknown Device".to_string());

        let hidpp_path = hidpp_iface.path.clone();
        let is_receiver = hidpp::is_known_receiver_pid(group.product_id);
        let probe_result = backend
            .open(&hidpp_path)
            .and_then(|mut transport| hidpp::probe_hidpp_devices(transport.as_mut(), is_receiver));

        match probe_result {
            Ok(hidpp_devices) if !hidpp_devices.is_empty() => {
                let resolved = hidpp_devices
                    .into_iter()
                    .map(|info| {
                        let resolved_model = if info.name.trim().is_empty() {
                            model.clone()
                        } else {
                            info.name
                        };
                        HidDevice {
                            id: String::new(),
                            manufacturer: manufacturer.clone(),
                            model: resolved_model,
                            vendor_id: group.vendor_id,
                            product_id: group.product_id,
                            protocol: DeviceProtocol::Vendor {
                                name: "HID++ 2.0".to_string(),
                                version: Some(format!(
                                    "HID++ {}.{}",
                                    info.protocol_major, info.protocol_minor
                                )),
                            },
                            device_type: info.device_type,
                            slot: Some(info.slot),
                            path: hidpp_path.clone(),
                            warning: None,
                        }
                    })
                    .collect();
                Some(resolved)
            }
            Ok(_) => Some(vec![fallback_device(
                group,
                manufacturer,
                model,
                hidpp_path,
                ProbeWarning::NoRespondingDevices,
            )]),
            Err(err) => Some(vec![fallback_device(
                group,
                manufacturer,
                model,
                hidpp_path,
                warning_from_transport_error(err),
            )]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn make_iface(
        path: &str,
        vid: u16,
        pid: u16,
        serial: Option<&str>,
        mfg: Option<&str>,
        prod: Option<&str>,
        usage_page: u16,
        usage: u16,
        interface_number: i32,
    ) -> HidInterfaceInfo {
        HidInterfaceInfo {
            path: path.to_string(),
            vendor_id: vid,
            product_id: pid,
            serial_number: serial.map(str::to_string),
            manufacturer: mfg.map(str::to_string),
            product: prod.map(str::to_string),
            usage_page,
            usage,
            interface_number,
        }
    }

    #[test]
    fn selects_long_hidpp_interface_over_short_on_vendor_page_ff00() {
        let ifaces = vec![
            make_iface(
                "/dev/hidraw2",
                0x046d,
                0xc547,
                None,
                None,
                None,
                0x0001,
                0x0002,
                0,
            ),
            make_iface(
                "/dev/hidraw3",
                0x046d,
                0xc547,
                None,
                None,
                None,
                0xff00,
                0x0001,
                2,
            ),
            make_iface(
                "/dev/hidraw4",
                0x046d,
                0xc547,
                None,
                None,
                None,
                0xff00,
                0x0002,
                2,
            ),
        ];
        let selected = select_hidpp_interface(0x046d, &ifaces).expect("expected HID++ interface");
        assert_eq!(selected.path, "/dev/hidraw4");
        assert_eq!(selected.usage, 0x0002);
    }

    #[test]
    fn returns_none_for_non_logitech_vendor_hidpp_selection() {
        let ifaces = vec![make_iface(
            "/dev/hidraw1",
            0x9886,
            0x004f,
            None,
            Some("ASTRO Gaming"),
            Some("ASTRO A30"),
            0xff00,
            0x0002,
            0,
        )];
        assert!(select_hidpp_interface(0x9886, &ifaces).is_none());
    }

    #[test]
    fn select_hidpp_interface_falls_back_from_short_to_other_ff00() {
        let short_only = vec![
            make_iface(
                "/dev/hidraw2",
                0x046d,
                0xc547,
                None,
                None,
                None,
                0x0001,
                0x0002,
                0,
            ),
            make_iface(
                "/dev/hidraw3",
                0x046d,
                0xc547,
                None,
                None,
                None,
                0xff00,
                0x0001,
                2,
            ),
            make_iface(
                "/dev/hidraw4",
                0x046d,
                0xc547,
                None,
                None,
                None,
                0xff00,
                0x0004,
                2,
            ),
        ];
        assert_eq!(
            select_hidpp_interface(0x046d, &short_only).unwrap().path,
            "/dev/hidraw3"
        );

        let other_only = vec![make_iface(
            "/dev/hidraw4",
            0x046d,
            0xc547,
            None,
            None,
            None,
            0xff00,
            0x0004,
            2,
        )];
        assert_eq!(
            select_hidpp_interface(0x046d, &other_only).unwrap().path,
            "/dev/hidraw4"
        );

        let none_ff00 = vec![make_iface(
            "/dev/hidraw2",
            0x046d,
            0xc547,
            None,
            None,
            None,
            0x0001,
            0x0002,
            0,
        )];
        assert!(select_hidpp_interface(0x046d, &none_ff00).is_none());
    }

    #[test]
    fn resolves_logitech_vendor_name_only_for_logitech_vid() {
        let driver = LogitechDriver;
        assert_eq!(driver.vendor_name(LOGITECH_VENDOR_ID), Some("Logitech"));
        assert_eq!(driver.vendor_name(0x9886), None);
        assert_eq!(driver.vendor_name(0x1234), None);
    }
}
