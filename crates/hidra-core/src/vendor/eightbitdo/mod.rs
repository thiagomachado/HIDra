pub mod pids;
pub mod protocol;

use crate::backend::{HidBackend, TransportError};
use crate::capabilities::InspectionDetails;
use crate::model::{
    DeviceProtocol, DeviceType, GENERIC_NON_HID_STATUS, HidDevice, HidInterfaceInfo, NonHidDevice,
    PhysicalDeviceGroup, ProbeWarning, UsbNonHidInfo,
};
use crate::vendor::VendorDriver;
use pids::{PID_IDLE, lookup_pid, lookup_xinput_pid};
use protocol::{inspect_eightbitdo_device, probe_eightbitdo_device, seed_inspection_details};

/// USB Vendor ID for 8BitDo devices.
pub const EIGHTBITDO_VENDOR_ID: u16 = 0x2dc8;

/// Selects the best 8BitDo HID interface for vendor protocol probing.
///
/// Prioritizes dedicated vendor interfaces on usage page `0xFFA0` (`0x0001` first,
/// then any other `0xFFA0` usage), falling back to Generic Desktop Game Pad (`0x0001/0x0005`).
pub fn select_eightbitdo_interface(
    vendor_id: u16,
    interfaces: &[HidInterfaceInfo],
) -> Option<&HidInterfaceInfo> {
    if vendor_id != EIGHTBITDO_VENDOR_ID {
        return None;
    }

    let mut best: Option<(&HidInterfaceInfo, u8)> = None;
    for iface in interfaces {
        let rank = match (iface.usage_page, iface.usage) {
            (0xFFA0, 0x0001) => 0,
            (0xFFA0, _) => 1,
            (0x0001, 0x0005) => 2,
            _ => continue,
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

pub(crate) fn warning_from_transport_error(err: TransportError) -> ProbeWarning {
    match err {
        TransportError::PermissionDenied => ProbeWarning::PermissionDenied,
        TransportError::Timeout => ProbeWarning::ProbeTimeout,
        TransportError::Io(msg) => ProbeWarning::ProtocolError(msg),
    }
}

fn fallback_device(
    group: &PhysicalDeviceGroup,
    manufacturer: String,
    path: String,
    warning: ProbeWarning,
) -> HidDevice {
    let model = group
        .product
        .clone()
        .unwrap_or_else(|| "Unknown Device".to_string());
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
        configurable: false,
    }
}

/// Vendor driver for 8BitDo controllers and wireless receivers.
pub struct EightBitDoDriver;

impl VendorDriver for EightBitDoDriver {
    fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
        select_eightbitdo_interface(group.vendor_id, &group.interfaces).is_some()
    }

    fn vendor_name(&self, vendor_id: u16) -> Option<&'static str> {
        if vendor_id == EIGHTBITDO_VENDOR_ID {
            Some("8BitDo")
        } else {
            None
        }
    }

    fn probe(
        &self,
        group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Option<Vec<HidDevice>> {
        let iface = select_eightbitdo_interface(group.vendor_id, &group.interfaces)?;
        let manufacturer = group
            .manufacturer
            .clone()
            .or_else(|| self.vendor_name(group.vendor_id).map(str::to_string))
            .unwrap_or_else(|| "Unknown".to_string());
        let path = iface.path.clone();

        let probe_result = backend.open(&path).and_then(|mut transport| {
            probe_eightbitdo_device(transport.as_mut(), group.product_id)
        });

        match probe_result {
            Ok(Some(info)) => {
                let (model, device_type) = if group.product_id == PID_IDLE {
                    let model = match info.resolved_pid.and_then(lookup_pid) {
                        Some(entry) => format!("{} Receiver (Idle)", entry.name),
                        None => group
                            .product
                            .clone()
                            .unwrap_or_else(|| "Receiver (Idle)".to_string()),
                    };
                    (model, DeviceType::Receiver)
                } else {
                    match info
                        .resolved_pid
                        .and_then(lookup_pid)
                        .or_else(|| lookup_pid(group.product_id))
                    {
                        Some(entry) => (entry.name.to_string(), entry.device_type),
                        None => (
                            group
                                .product
                                .clone()
                                .unwrap_or_else(|| "Unknown Device".to_string()),
                            DeviceType::Gamepad,
                        ),
                    }
                };

                Some(vec![HidDevice {
                    id: String::new(),
                    manufacturer,
                    model,
                    vendor_id: group.vendor_id,
                    product_id: group.product_id,
                    protocol: DeviceProtocol::Vendor {
                        name: "8BitDo".to_string(),
                        version: info.firmware_version,
                    },
                    device_type: Some(device_type),
                    slot: None,
                    path,
                    warning: None,
                    configurable: false,
                }])
            }
            Ok(None) => Some(vec![fallback_device(
                group,
                manufacturer,
                path,
                ProbeWarning::NoRespondingDevices,
            )]),
            Err(err) => Some(vec![fallback_device(
                group,
                manufacturer,
                path,
                warning_from_transport_error(err),
            )]),
        }
    }

    fn inspect(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Option<InspectionDetails> {
        let seed_firmware = match &device.protocol {
            DeviceProtocol::Vendor { version, .. } => version.as_deref(),
            _ => None,
        };
        match backend.open(&device.path) {
            Ok(mut transport) => Some(inspect_eightbitdo_device(
                transport.as_mut(),
                device.product_id,
                seed_firmware,
            )),
            Err(err) => {
                let mut details = seed_inspection_details(seed_firmware);
                details.warnings.push(warning_from_transport_error(err));
                Some(details)
            }
        }
    }

    fn resolve_non_hid(&self, info: &UsbNonHidInfo) -> Option<NonHidDevice> {
        if info.vendor_id != EIGHTBITDO_VENDOR_ID || info.protocol != DeviceProtocol::XInput {
            return None;
        }

        let (model, device_type) =
            match lookup_xinput_pid(info.product_id).or_else(|| lookup_pid(info.product_id)) {
                Some(entry) => (entry.name.to_string(), entry.device_type),
                None => (
                    info.product
                        .clone()
                        .unwrap_or_else(|| "Unknown Device".to_string()),
                    DeviceType::Gamepad,
                ),
            };

        Some(NonHidDevice {
            id: String::new(),
            manufacturer: "8BitDo".to_string(),
            model,
            vendor_id: info.vendor_id,
            product_id: info.product_id,
            bcd_device: info.bcd_device.clone(),
            serial_number: info.serial_number.clone(),
            protocol: info.protocol.clone(),
            device_type: Some(device_type),
            path: info.path.clone(),
            status: GENERIC_NON_HID_STATUS.to_string(),
        })
    }
}
