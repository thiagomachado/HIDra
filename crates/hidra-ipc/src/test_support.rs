//! Test helpers for exercising [`HidraService`] consumers without hardware or daemon stubs.

use hidra_core::{
    ButtonListReport, CapturedDeviceSnapshot, ConfigChange, DeviceConfigFile, DeviceInspection,
    DeviceSnapshot, DpiStageConfig,
};

use crate::protocol::{ApplyChangesOutcome, IpcError, OnboardSavedOutcome, RestoreSnapshotOutcome};
use crate::service::{DiscoverOutcome, HidraService, PongInfo};

type PingFn = Box<dyn Fn() -> Result<PongInfo, IpcError> + Send + Sync>;
type DiscoverFn =
    Box<dyn Fn(Option<DeviceConfigFile>) -> Result<DiscoverOutcome, IpcError> + Send + Sync>;
type InspectFn = Box<dyn Fn(&str) -> Result<DeviceInspection, IpcError> + Send + Sync>;
type ListButtonsFn = Box<dyn Fn(&str) -> Result<ButtonListReport, IpcError> + Send + Sync>;
type CaptureSnapshotFn = Box<
    dyn Fn(&str, Option<&[ConfigChange]>) -> Result<CapturedDeviceSnapshot, IpcError> + Send + Sync,
>;
type ApplyChangesFn =
    Box<dyn Fn(&str, &[ConfigChange]) -> Result<ApplyChangesOutcome, IpcError> + Send + Sync>;
type RestoreSnapshotFn =
    Box<dyn Fn(&str, &DeviceSnapshot) -> Result<RestoreSnapshotOutcome, IpcError> + Send + Sync>;
type SaveToOnboardFn = Box<
    dyn Fn(&str, Option<u8>, Option<&DpiStageConfig>) -> Result<OnboardSavedOutcome, IpcError>
        + Send
        + Sync,
>;

/// Configurable fake [`HidraService`] for unit tests.
///
/// Any unconfigured method returns `Err(IpcError::Internal(_))` naming the method instead of
/// panicking.
#[derive(Default)]
pub struct FakeHidraService {
    ping: Option<PingFn>,
    discover: Option<DiscoverFn>,
    inspect: Option<InspectFn>,
    list_buttons: Option<ListButtonsFn>,
    capture_snapshot: Option<CaptureSnapshotFn>,
    apply_changes: Option<ApplyChangesFn>,
    restore_snapshot: Option<RestoreSnapshotFn>,
    save_to_onboard: Option<SaveToOnboardFn>,
}

impl FakeHidraService {
    /// Configures the handler for [`HidraService::ping`].
    pub fn with_ping(
        mut self,
        handler: impl Fn() -> Result<PongInfo, IpcError> + Send + Sync + 'static,
    ) -> Self {
        self.ping = Some(Box::new(handler));
        self
    }

    /// Configures the handler for [`HidraService::discover`].
    pub fn with_discover(
        mut self,
        handler: impl Fn(Option<DeviceConfigFile>) -> Result<DiscoverOutcome, IpcError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.discover = Some(Box::new(handler));
        self
    }

    /// Configures the handler for [`HidraService::inspect`].
    pub fn with_inspect(
        mut self,
        handler: impl Fn(&str) -> Result<DeviceInspection, IpcError> + Send + Sync + 'static,
    ) -> Self {
        self.inspect = Some(Box::new(handler));
        self
    }

    /// Configures the handler for [`HidraService::list_buttons`].
    pub fn with_list_buttons(
        mut self,
        handler: impl Fn(&str) -> Result<ButtonListReport, IpcError> + Send + Sync + 'static,
    ) -> Self {
        self.list_buttons = Some(Box::new(handler));
        self
    }

    /// Configures the handler for [`HidraService::capture_snapshot`].
    pub fn with_capture_snapshot(
        mut self,
        handler: impl Fn(&str, Option<&[ConfigChange]>) -> Result<CapturedDeviceSnapshot, IpcError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.capture_snapshot = Some(Box::new(handler));
        self
    }

    /// Configures the handler for [`HidraService::apply_changes`].
    pub fn with_apply_changes(
        mut self,
        handler: impl Fn(&str, &[ConfigChange]) -> Result<ApplyChangesOutcome, IpcError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.apply_changes = Some(Box::new(handler));
        self
    }

    /// Configures the handler for [`HidraService::restore_snapshot`].
    pub fn with_restore_snapshot(
        mut self,
        handler: impl Fn(&str, &DeviceSnapshot) -> Result<RestoreSnapshotOutcome, IpcError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.restore_snapshot = Some(Box::new(handler));
        self
    }

    /// Configures the handler for [`HidraService::save_to_onboard`].
    pub fn with_save_to_onboard(
        mut self,
        handler: impl Fn(
            &str,
            Option<u8>,
            Option<&DpiStageConfig>,
        ) -> Result<OnboardSavedOutcome, IpcError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.save_to_onboard = Some(Box::new(handler));
        self
    }
}

fn unconfigured(method: &str) -> IpcError {
    IpcError::Internal(format!("FakeHidraService: unconfigured call to {method}"))
}

impl HidraService for FakeHidraService {
    fn ping(&self) -> Result<PongInfo, IpcError> {
        match &self.ping {
            Some(f) => f(),
            None => Err(unconfigured("ping")),
        }
    }

    fn discover(
        &self,
        device_config: Option<DeviceConfigFile>,
    ) -> Result<DiscoverOutcome, IpcError> {
        match &self.discover {
            Some(f) => f(device_config),
            None => Err(unconfigured("discover")),
        }
    }

    fn inspect(&self, target: &str) -> Result<DeviceInspection, IpcError> {
        match &self.inspect {
            Some(f) => f(target),
            None => Err(unconfigured("inspect")),
        }
    }

    fn list_buttons(&self, target: &str) -> Result<ButtonListReport, IpcError> {
        match &self.list_buttons {
            Some(f) => f(target),
            None => Err(unconfigured("list_buttons")),
        }
    }

    fn capture_snapshot(
        &self,
        target: &str,
        validate_changes: Option<&[ConfigChange]>,
    ) -> Result<CapturedDeviceSnapshot, IpcError> {
        match &self.capture_snapshot {
            Some(f) => f(target, validate_changes),
            None => Err(unconfigured("capture_snapshot")),
        }
    }

    fn apply_changes(
        &self,
        target: &str,
        changes: &[ConfigChange],
    ) -> Result<ApplyChangesOutcome, IpcError> {
        match &self.apply_changes {
            Some(f) => f(target, changes),
            None => Err(unconfigured("apply_changes")),
        }
    }

    fn restore_snapshot(
        &self,
        target: &str,
        snapshot: &DeviceSnapshot,
    ) -> Result<RestoreSnapshotOutcome, IpcError> {
        match &self.restore_snapshot {
            Some(f) => f(target, snapshot),
            None => Err(unconfigured("restore_snapshot")),
        }
    }

    fn save_to_onboard(
        &self,
        target: &str,
        slot: Option<u8>,
        dpi_stages: Option<&DpiStageConfig>,
    ) -> Result<OnboardSavedOutcome, IpcError> {
        match &self.save_to_onboard {
            Some(f) => f(target, slot, dpi_stages),
            None => Err(unconfigured("save_to_onboard")),
        }
    }
}

#[cfg(test)]
mod tests {
    use hidra_core::backup::{SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot};
    use hidra_core::capabilities::{DeviceTelemetry, InspectedDevice};
    use hidra_core::model::{DeviceProtocol, DeviceType, HidDevice};

    use super::*;

    fn assert_unconfigured(result: Result<impl std::fmt::Debug, IpcError>, method: &str) {
        let err = result.expect_err("unconfigured method should return Err");
        match err {
            IpcError::Internal(msg) => {
                assert!(
                    msg.contains(method),
                    "expected error message to mention {method}, got: {msg}"
                );
            }
            other => panic!("expected IpcError::Internal for {method}, got: {other:?}"),
        }
    }

    fn sample_snapshot() -> DeviceSnapshot {
        DeviceSnapshot {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            device_id: "mouse:1".to_owned(),
            vendor_id: 0x046d,
            product_id: 0xc547,
            manufacturer: "Logitech".to_owned(),
            model: "Test".to_owned(),
            captured_at: "2027-01-01T00:00:00.000Z".to_owned(),
            structured: StructuredSnapshot::default(),
            vendor_blob: None,
        }
    }

    #[test]
    fn test_fake_service_returns_internal_error_for_unconfigured_methods() {
        let service = FakeHidraService::default();
        let snapshot = sample_snapshot();

        assert_unconfigured(service.ping(), "ping");
        assert_unconfigured(service.discover(None), "discover");
        assert_unconfigured(service.inspect("mouse:1"), "inspect");
        assert_unconfigured(service.list_buttons("mouse:1"), "list_buttons");
        assert_unconfigured(
            service.capture_snapshot("mouse:1", None),
            "capture_snapshot",
        );
        assert_unconfigured(service.apply_changes("mouse:1", &[]), "apply_changes");
        assert_unconfigured(
            service.restore_snapshot("mouse:1", &snapshot),
            "restore_snapshot",
        );
        assert_unconfigured(
            service.save_to_onboard("mouse:1", Some(1), None),
            "save_to_onboard",
        );
    }

    #[test]
    fn test_fake_service_dispatches_configured_handlers() {
        let expected_pong = PongInfo {
            daemon_version: "1.2.3".to_owned(),
            protocol_version: 7,
        };
        let expected_inspection = DeviceInspection {
            device: InspectedDevice::Hid(HidDevice {
                id: "mouse:1".to_owned(),
                vendor_id: 0x046d,
                product_id: 0xc547,
                manufacturer: "Logitech".to_owned(),
                model: "PRO X SUPERLIGHT".to_owned(),
                protocol: DeviceProtocol::UsbHid,
                device_type: Some(DeviceType::Mouse),
                path: "/dev/hidraw0".to_owned(),
                slot: Some(1),
                warning: None,
                configurable: true,
            }),
            capabilities: vec![],
            telemetry: DeviceTelemetry::default(),
            warnings: vec![],
        };

        let pong_clone = expected_pong.clone();
        let inspection_clone = expected_inspection.clone();
        let service = FakeHidraService::default()
            .with_ping(move || Ok(pong_clone.clone()))
            .with_inspect(move |target| {
                assert_eq!(target, "mouse:1");
                Ok(inspection_clone.clone())
            });

        assert_eq!(service.ping().unwrap(), expected_pong);
        assert_eq!(service.inspect("mouse:1").unwrap(), expected_inspection);
    }
}
