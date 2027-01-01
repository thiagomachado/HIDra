pub mod hidpp;
pub mod inspect;
pub(crate) mod lighting;
pub mod onboard;
pub mod write;

use crate::backend::{HidBackend, TransportError};
use crate::backup::DeviceSnapshot;
use crate::capabilities::{DpiStageConfig, InspectionDetails};
use crate::model::{
    DeviceProtocol, HidDevice, HidInterfaceInfo, PhysicalDeviceGroup, ProbeWarning,
};
use crate::session::{ButtonInfo, ConfigChange, SessionError};
use crate::vendor::{DeviceEventStream, VendorDriver, VendorOnboardSave, VendorSessionSnapshot};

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
        configurable: false,
    }
}

/// Vendor driver for Logitech HID++ 2.0 devices and wireless receivers.
pub struct LogitechDriver;

impl VendorDriver for LogitechDriver {
    fn supports(&self, group: &PhysicalDeviceGroup) -> bool {
        select_hidpp_interface(group.vendor_id, &group.interfaces).is_some()
    }

    fn supports_configuration(&self, device: &HidDevice) -> bool {
        matches!(device.protocol, DeviceProtocol::Vendor { .. })
            && device.device_type == Some(crate::model::DeviceType::Mouse)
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
                            configurable: false,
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

    fn inspect(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Option<InspectionDetails> {
        let device_index = device.slot.unwrap_or(hidpp::DIRECT_DEVICE_INDEX);
        match backend.open(&device.path) {
            Ok(mut transport) => Some(inspect::inspect_hidpp_device(
                transport.as_mut(),
                device_index,
            )),
            Err(err) => Some(InspectionDetails {
                warnings: vec![warning_from_transport_error(err)],
                ..Default::default()
            }),
        }
    }

    fn list_buttons(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Result<Vec<ButtonInfo>, SessionError> {
        let device_index = device.slot.unwrap_or(hidpp::DIRECT_DEVICE_INDEX);
        let mut transport = backend.open(&device.path)?;
        write::list_hidpp_buttons(transport.as_mut(), device_index)
    }

    fn capture_snapshot(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Result<VendorSessionSnapshot, SessionError> {
        let device_index = device.slot.unwrap_or(hidpp::DIRECT_DEVICE_INDEX);
        let mut transport = backend.open(&device.path)?;
        write::capture_hidpp_snapshot(transport.as_mut(), device, device_index)
    }

    fn apply_changes(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        changes: &[ConfigChange],
        backend: &dyn HidBackend,
    ) -> Result<Vec<String>, SessionError> {
        let device_index = device.slot.unwrap_or(hidpp::DIRECT_DEVICE_INDEX);
        let mut transport = backend.open(&device.path)?;
        write::apply_hidpp_changes(transport.as_mut(), device_index, changes)
    }

    fn restore_snapshot(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        snapshot: &DeviceSnapshot,
        backend: &dyn HidBackend,
    ) -> Result<Vec<String>, SessionError> {
        let device_index = device.slot.unwrap_or(hidpp::DIRECT_DEVICE_INDEX);
        let mut transport = backend.open(&device.path)?;
        write::restore_hidpp_snapshot(transport.as_mut(), device_index, snapshot)
    }

    fn save_onboard_profile(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        slot: Option<u8>,
        dpi_stages: Option<&DpiStageConfig>,
        backend: &dyn HidBackend,
    ) -> Result<VendorOnboardSave, SessionError> {
        let device_index = device.slot.unwrap_or(hidpp::DIRECT_DEVICE_INDEX);
        let mut transport = backend.open(&device.path)?;
        let saved = onboard::save_hidpp_onboard_profile(
            transport.as_mut(),
            device_index,
            slot,
            dpi_stages,
        )?;
        Ok(VendorOnboardSave {
            slot: saved.slot,
            notes: saved.notes,
        })
    }

    fn open_event_stream(
        &self,
        device: &HidDevice,
        _group: &PhysicalDeviceGroup,
        backend: &dyn HidBackend,
    ) -> Result<Box<dyn DeviceEventStream>, SessionError> {
        let device_index = device.slot.unwrap_or(hidpp::DIRECT_DEVICE_INDEX);
        let transport = backend.open(&device.path)?;
        Ok(Box::new(onboard::HidppEventStream::open(
            transport,
            device_index,
            &device.id,
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DeviceType;
    use rstest::rstest;

    #[rstest]
    #[case(
        DeviceProtocol::Vendor {
            name: "HID++".to_owned(),
            version: Some("HID++ 4.5".to_owned()),
        },
        Some(DeviceType::Mouse),
        true
    )]
    #[case(
        DeviceProtocol::Vendor {
            name: "HID++".to_owned(),
            version: Some("HID++ 4.5".to_owned()),
        },
        Some(DeviceType::Keyboard),
        false
    )]
    #[case(
        DeviceProtocol::Vendor {
            name: "HID++".to_owned(),
            version: None,
        },
        Some(DeviceType::Receiver),
        false
    )]
    #[case(
        DeviceProtocol::Vendor {
            name: "HID++".to_owned(),
            version: None,
        },
        None,
        false
    )]
    #[case(DeviceProtocol::UsbHid, Some(DeviceType::Mouse), false)]
    fn test_logitech_supports_configuration(
        #[case] protocol: DeviceProtocol,
        #[case] device_type: Option<DeviceType>,
        #[case] expected: bool,
    ) {
        let device = HidDevice {
            id: "046d:c547@3-2:1".to_owned(),
            manufacturer: "Logitech".to_owned(),
            model: "Test Device".to_owned(),
            vendor_id: LOGITECH_VENDOR_ID,
            product_id: 0xc547,
            protocol,
            device_type,
            slot: Some(1),
            path: "/dev/hidraw0".to_owned(),
            warning: None,
            configurable: false,
        };
        assert_eq!(LogitechDriver.supports_configuration(&device), expected);
    }
}
