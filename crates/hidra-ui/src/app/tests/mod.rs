mod buttons;
mod discovery;
mod edit;
mod inspect;
mod lighting;

use super::messages::{ApplyError, ApplyResult};
use super::*;
use hidra_core::model::{
    DeviceProtocol, DeviceType, DiscoveryResult, GENERIC_NON_HID_STATUS, HidDevice, NonHidDevice,
    ProbeWarning,
};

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
        configurable: device_type == Some(DeviceType::Mouse),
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

fn sample_inspection(id: &str) -> hidra_core::DeviceInspection {
    hidra_core::DeviceInspection {
        device: hidra_core::capabilities::InspectedDevice::Hid(sample_hid(
            id,
            "Acme",
            "Wireless Mouse",
            Some(DeviceType::Mouse),
            None,
        )),
        capabilities: vec![],
        telemetry: hidra_core::capabilities::DeviceTelemetry::default(),
        warnings: vec![],
    }
}

fn loaded_state_with_mice() -> AppState {
    let mut state = AppState::initial_state();
    let result = DiscoveryResult {
        hid: vec![
            sample_hid("mouse:1", "Acme", "Mouse A", Some(DeviceType::Mouse), None),
            sample_hid("mouse:2", "Acme", "Mouse B", Some(DeviceType::Mouse), None),
            sample_hid(
                "kbd:1",
                "Acme",
                "Keyboard",
                Some(DeviceType::Keyboard),
                None,
            ),
            sample_hid("raw:1", "Acme", "Generic", None, None),
        ],
        non_hid: vec![sample_non_hid(
            "pad:1",
            "Acme",
            "Gamepad",
            Some(DeviceType::Gamepad),
        )],
    };
    assert!(state.apply_message(Message::DiscoveryFinished(Ok(result))));
    state
}

fn loaded_detail_state() -> AppState {
    let mut state = loaded_state_with_mice();
    assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));
    let mut inspection = sample_inspection("mouse:1");
    inspection.telemetry.dpi = Some(hidra_core::capabilities::DpiTelemetry {
        current: 1600,
        default: Some(800),
        stages: None,
    });
    inspection.telemetry.polling_rate_hz = Some(1000);
    inspection.capabilities.push(
        hidra_core::capabilities::DeviceCapability::OnboardProfiles {
            slot_count: Some(2),
        },
    );
    inspection.telemetry.profile = Some(hidra_core::capabilities::ProfileSummary {
        active_slot: Some(1),
        name: Some("Default".to_owned()),
        mode: Some(hidra_core::capabilities::ProfileMode::Onboard),
    });
    assert!(state.apply_message(Message::InspectionFinished {
        device_id: "mouse:1".to_owned(),
        request_id: 1,
        result: Ok(Box::new(inspection)),
    }));
    state
}
