use crate::model::{DeviceCardModel, cards_from_discovery, has_permission_denied};
use crate::theme::ThemeMode;
use hidra_core::capabilities::DeviceInspection;
use hidra_core::device_config::{DeviceConfigStore, FsDeviceConfigStore};
use hidra_core::model::DiscoveryResult;
use hidra_ipc::HidraService;

pub const INITIAL_WINDOW_WIDTH: f32 = 1280.0;
pub const INITIAL_WINDOW_HEIGHT: f32 = 760.0;
pub const MIN_WINDOW_WIDTH: f32 = 1080.0;
pub const MIN_WINDOW_HEIGHT: f32 = 680.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoveryState {
    Loading,
    Loaded {
        devices: Vec<DeviceCardModel>,
        has_permission_denied: bool,
    },
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InspectionState {
    Loading,
    Loaded(Box<DeviceInspection>),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveScreen {
    Home,
    MouseDetail {
        device_id: String,
        request_id: u64,
        inspection: InspectionState,
    },
}

#[derive(Debug, Clone)]
pub enum Message {
    RefreshRequested,
    DiscoveryFinished(Result<DiscoveryResult, String>),
    ToggleTheme,
    WindowResized(f32),
    SelectDevice(String),
    NavigateHome,
    InspectionFinished {
        device_id: String,
        request_id: u64,
        result: Result<Box<DeviceInspection>, String>,
    },
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub theme: ThemeMode,
    pub window_width: f32,
    pub discovery: DiscoveryState,
    pub is_refreshing: bool,
    pub screen: ActiveScreen,
    next_inspection_request_id: u64,
}

impl AppState {
    /// Creates the initial application state before async discovery completes.
    pub fn initial_state() -> Self {
        Self {
            theme: ThemeMode::default(),
            window_width: INITIAL_WINDOW_WIDTH,
            discovery: DiscoveryState::Loading,
            is_refreshing: true,
            screen: ActiveScreen::Home,
            next_inspection_request_id: 0,
        }
    }

    /// Initializes the application state alongside the startup device discovery task.
    pub fn new() -> (Self, iced::Task<Message>) {
        (
            Self::initial_state(),
            iced::Task::perform(run_discovery(), Message::DiscoveryFinished),
        )
    }

    /// Returns the window title.
    pub fn title(&self) -> String {
        "HIDra".to_owned()
    }

    /// Returns the active Iced theme derived from [`Self::theme`].
    pub fn iced_theme(&self) -> iced::Theme {
        self.theme.iced_theme()
    }

    /// Returns the currently discovered devices, or an empty slice if not yet loaded.
    pub fn discovered_devices(&self) -> &[DeviceCardModel] {
        match &self.discovery {
            DiscoveryState::Loaded { devices, .. } => devices,
            DiscoveryState::Loading | DiscoveryState::Error(_) => &[],
        }
    }

    /// Looks up a discovered device by ID.
    pub fn find_device(&self, id: &str) -> Option<&DeviceCardModel> {
        self.discovered_devices().iter().find(|dev| dev.id == id)
    }

    /// Returns `true` when the active screen is currently awaiting a device inspection.
    pub fn is_inspecting(&self) -> bool {
        matches!(
            self.screen,
            ActiveScreen::MouseDetail {
                inspection: InspectionState::Loading,
                ..
            }
        )
    }

    fn start_mouse_inspection(&mut self, device_id: String) -> u64 {
        self.next_inspection_request_id = self.next_inspection_request_id.wrapping_add(1);
        let request_id = self.next_inspection_request_id;
        self.screen = ActiveScreen::MouseDetail {
            device_id,
            request_id,
            inspection: InspectionState::Loading,
        };
        request_id
    }

    /// Applies a pure state transition for `message`, returning `true` if accepted/applied.
    pub fn apply_message(&mut self, message: Message) -> bool {
        match message {
            Message::RefreshRequested => match &self.screen {
                ActiveScreen::Home => {
                    if self.is_refreshing {
                        return false;
                    }
                    self.is_refreshing = true;
                    true
                }
                ActiveScreen::MouseDetail {
                    device_id,
                    inspection,
                    ..
                } => {
                    if matches!(inspection, InspectionState::Loading) {
                        return false;
                    }
                    let id = device_id.clone();
                    self.start_mouse_inspection(id);
                    true
                }
            },
            Message::DiscoveryFinished(Ok(result)) => {
                self.is_refreshing = false;
                self.discovery = DiscoveryState::Loaded {
                    devices: cards_from_discovery(&result),
                    has_permission_denied: has_permission_denied(&result),
                };
                true
            }
            Message::DiscoveryFinished(Err(err)) => {
                self.is_refreshing = false;
                self.discovery = DiscoveryState::Error(err);
                true
            }
            Message::ToggleTheme => {
                self.theme = self.theme.toggle();
                true
            }
            Message::WindowResized(width) => {
                if !width.is_finite() || width <= 0.0 {
                    return false;
                }
                self.window_width = width;
                true
            }
            Message::SelectDevice(id) => {
                if !self.find_device(&id).is_some_and(DeviceCardModel::is_mouse) {
                    return false;
                }
                if let ActiveScreen::MouseDetail {
                    device_id,
                    inspection,
                    ..
                } = &self.screen
                    && device_id == &id
                    && !matches!(inspection, InspectionState::Error(_))
                {
                    return false;
                }
                self.start_mouse_inspection(id);
                true
            }
            Message::NavigateHome => {
                if matches!(self.screen, ActiveScreen::Home) {
                    return false;
                }
                self.screen = ActiveScreen::Home;
                true
            }
            Message::InspectionFinished {
                device_id,
                request_id,
                result,
            } => {
                let ActiveScreen::MouseDetail {
                    device_id: active_id,
                    request_id: active_req_id,
                    inspection,
                } = &mut self.screen
                else {
                    return false;
                };
                if *active_id != device_id || *active_req_id != request_id {
                    return false;
                }
                *inspection = match result {
                    Ok(data) => InspectionState::Loaded(data),
                    Err(err) => InspectionState::Error(err),
                };
                true
            }
        }
    }

    /// Updates application state and returns any asynchronous task to execute.
    pub fn update(&mut self, message: Message) -> iced::Task<Message> {
        let is_home_refresh = matches!(message, Message::RefreshRequested)
            && matches!(self.screen, ActiveScreen::Home);
        let may_start_inspect = matches!(
            message,
            Message::SelectDevice(_) | Message::RefreshRequested
        );
        let applied = self.apply_message(message);
        if !applied {
            return iced::Task::none();
        }
        if is_home_refresh {
            return iced::Task::perform(run_discovery(), Message::DiscoveryFinished);
        }
        if may_start_inspect
            && let ActiveScreen::MouseDetail {
                device_id,
                request_id,
                inspection: InspectionState::Loading,
            } = &self.screen
        {
            return iced::Task::perform(
                run_inspection(device_id.clone(), *request_id),
                std::convert::identity,
            );
        }
        iced::Task::none()
    }

    /// Renders the active application view.
    pub fn view(&self) -> iced::Element<'_, Message> {
        match &self.screen {
            ActiveScreen::Home => crate::screens::home::view(self),
            ActiveScreen::MouseDetail {
                device_id,
                inspection,
                ..
            } => crate::screens::mouse_detail::view(self, device_id, inspection),
        }
    }

    /// Subscribes to window resize events for responsive grid column updates.
    pub fn subscription(&self) -> iced::Subscription<Message> {
        iced::window::resize_events().map(|(_id, size)| Message::WindowResized(size.width))
    }
}

fn discover_via_service(
    service: &dyn HidraService,
    config_store: Option<&dyn DeviceConfigStore>,
) -> Result<DiscoveryResult, String> {
    let initial_config = config_store.and_then(|store| store.load().ok().flatten());
    let outcome = service
        .discover(initial_config)
        .map_err(|err| err.to_string())?;
    if let (Some(store), Some(updated)) = (config_store, outcome.updated_config) {
        let _ = store.save(&updated);
    }
    Ok(outcome.result)
}

fn inspect_via_service(
    service: &dyn HidraService,
    device_id: &str,
) -> Result<DeviceInspection, String> {
    service.inspect(device_id).map_err(|err| err.to_string())
}

async fn run_discovery() -> Result<DiscoveryResult, String> {
    match tokio::task::spawn_blocking(|| {
        let service = hidra_ipc::resolve_service(false).map_err(|err| err.to_string())?;
        let config_store = FsDeviceConfigStore::open_default().ok();
        discover_via_service(
            service.as_ref(),
            config_store
                .as_ref()
                .map(|store| store as &dyn DeviceConfigStore),
        )
    })
    .await
    {
        Ok(result) => result,
        Err(join_err) => Err(format!("Discovery task failed: {join_err}")),
    }
}

async fn run_inspection(device_id: String, request_id: u64) -> Message {
    let target = device_id.clone();
    let result = match tokio::task::spawn_blocking(move || {
        let service = hidra_ipc::resolve_service(false).map_err(|err| err.to_string())?;
        inspect_via_service(service.as_ref(), &target).map(Box::new)
    })
    .await
    {
        Ok(result) => result,
        Err(join_err) => Err(format!("Inspection task failed: {join_err}")),
    };
    Message::InspectionFinished {
        device_id,
        request_id,
        result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::HardwarePhoto;
    use crate::model::DeviceMediaKind;
    use hidra_core::model::{
        DeviceProtocol, DeviceType, GENERIC_NON_HID_STATUS, HidDevice, NonHidDevice, ProbeWarning,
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

    #[test]
    fn test_initial_state_starts_dark_loading_and_refreshing() {
        let state = AppState::initial_state();
        assert_eq!(state.theme, ThemeMode::Dark);
        assert_eq!(state.window_width, INITIAL_WINDOW_WIDTH);
        assert_eq!(state.window_width, 1280.0);
        assert_eq!(INITIAL_WINDOW_HEIGHT, 760.0);
        assert_eq!(MIN_WINDOW_WIDTH, 1080.0);
        assert_eq!(MIN_WINDOW_HEIGHT, 680.0);
        assert_eq!(state.discovery, DiscoveryState::Loading);
        assert!(state.is_refreshing);
        assert_eq!(state.title(), "HIDra");
        assert_eq!(
            state.iced_theme().palette().background,
            ThemeMode::Dark.palette().bg
        );
    }

    #[test]
    fn test_new_update_and_subscription_wire_cleanly() {
        let (mut state, _startup_task) = AppState::new();
        assert!(state.is_refreshing);

        let _ignored_refresh = state.update(Message::RefreshRequested);
        assert!(state.is_refreshing);

        let _toggle_task = state.update(Message::ToggleTheme);
        assert_eq!(state.theme, ThemeMode::Light);

        let _finish_task = state.update(Message::DiscoveryFinished(Ok(DiscoveryResult {
            hid: vec![],
            non_hid: vec![],
        })));
        assert!(!state.is_refreshing);

        let _manual_refresh = state.update(Message::RefreshRequested);
        assert!(state.is_refreshing);

        let _sub = state.subscription();
    }

    #[test]
    fn test_refresh_ignored_while_already_scanning() {
        let mut state = AppState::initial_state();
        assert!(state.is_refreshing);

        let changed = state.apply_message(Message::RefreshRequested);
        assert!(!changed);
        assert!(state.is_refreshing);
        assert_eq!(state.discovery, DiscoveryState::Loading);
    }

    #[test]
    fn test_discovery_finished_ok_populates_devices_and_clears_refreshing() {
        let mut state = AppState::initial_state();
        let result = DiscoveryResult {
            hid: vec![sample_hid(
                "hid:1",
                "Acme",
                "Generic Mouse",
                Some(DeviceType::Mouse),
                Some(ProbeWarning::PermissionDenied),
            )],
            non_hid: vec![sample_non_hid(
                "usb:1",
                "Acme",
                "Generic Gamepad",
                Some(DeviceType::Gamepad),
            )],
        };

        let changed = state.apply_message(Message::DiscoveryFinished(Ok(result)));
        assert!(changed);
        assert!(!state.is_refreshing);
        assert_eq!(
            state.discovery,
            DiscoveryState::Loaded {
                devices: vec![
                    DeviceCardModel {
                        id: "hid:1".to_owned(),
                        name: "Generic Mouse".to_owned(),
                        manufacturer: "Acme".to_owned(),
                        vendor_id: 0x1234,
                        product_id: 0x0001,
                        protocol: DeviceProtocol::UsbHid,
                        device_type: Some(DeviceType::Mouse),
                        slot: None,
                        path: "/dev/hidraw-hid:1".to_owned(),
                        media_kind: DeviceMediaKind::Photo(HardwarePhoto::Mouse),
                    },
                    DeviceCardModel {
                        id: "usb:1".to_owned(),
                        name: "Generic Gamepad".to_owned(),
                        manufacturer: "Acme".to_owned(),
                        vendor_id: 0x1234,
                        product_id: 0x0002,
                        protocol: DeviceProtocol::XInput,
                        device_type: Some(DeviceType::Gamepad),
                        slot: None,
                        path: "/dev/usb-usb:1".to_owned(),
                        media_kind: DeviceMediaKind::Photo(HardwarePhoto::Gamepad),
                    },
                ],
                has_permission_denied: true,
            }
        );
    }

    #[test]
    fn test_manual_refresh_keeps_existing_devices_visible_until_finished() {
        let mut state = AppState::initial_state();
        let initial_result = DiscoveryResult {
            hid: vec![sample_hid(
                "hid:1",
                "Acme",
                "Generic Keyboard",
                Some(DeviceType::Keyboard),
                None,
            )],
            non_hid: vec![],
        };
        assert!(state.apply_message(Message::DiscoveryFinished(Ok(initial_result))));

        let expected_loaded = state.discovery.clone();
        let changed = state.apply_message(Message::RefreshRequested);
        assert!(changed);
        assert!(state.is_refreshing);
        assert_eq!(state.discovery, expected_loaded);
    }

    #[test]
    fn test_discovery_finished_err_sets_error_and_allows_retry() {
        let mut state = AppState::initial_state();

        let err_changed = state.apply_message(Message::DiscoveryFinished(Err("boom".into())));
        assert!(err_changed);
        assert!(!state.is_refreshing);
        assert_eq!(state.discovery, DiscoveryState::Error("boom".to_owned()));

        let retry_changed = state.apply_message(Message::RefreshRequested);
        assert!(retry_changed);
        assert!(state.is_refreshing);
    }

    #[test]
    fn test_toggle_theme_switches_between_dark_and_light() {
        let mut state = AppState::initial_state();
        assert_eq!(state.theme, ThemeMode::Dark);

        assert!(state.apply_message(Message::ToggleTheme));
        assert_eq!(state.theme, ThemeMode::Light);

        assert!(state.apply_message(Message::ToggleTheme));
        assert_eq!(state.theme, ThemeMode::Dark);
    }

    #[test]
    fn test_window_resized_updates_valid_width_and_ignores_invalid() {
        let mut state = AppState::initial_state();

        assert!(state.apply_message(Message::WindowResized(900.0)));
        assert_eq!(state.window_width, 900.0);

        for invalid in [0.0, -50.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(!state.apply_message(Message::WindowResized(invalid)));
            assert_eq!(state.window_width, 900.0);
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

    #[test]
    fn test_select_mouse_navigates_to_mouse_detail_and_starts_loading() {
        let mut state = loaded_state_with_mice();
        assert_eq!(state.screen, ActiveScreen::Home);

        assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));
        assert_eq!(
            state.screen,
            ActiveScreen::MouseDetail {
                device_id: "mouse:1".to_owned(),
                request_id: 1,
                inspection: InspectionState::Loading,
            }
        );
        assert!(state.is_inspecting());
    }

    #[test]
    fn test_select_non_mouse_or_unknown_device_is_noop() {
        let mut state = loaded_state_with_mice();

        for target in ["kbd:1", "pad:1", "raw:1", "unknown:99"] {
            assert!(!state.apply_message(Message::SelectDevice(target.into())));
            assert_eq!(state.screen, ActiveScreen::Home);
        }
    }

    #[test]
    fn test_select_same_mouse_noop_unless_error() {
        let mut state = loaded_state_with_mice();
        assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));

        // While Loading -> no-op
        assert!(!state.apply_message(Message::SelectDevice("mouse:1".into())));

        // While Loaded -> no-op
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 1,
            result: Ok(Box::new(sample_inspection("mouse:1"))),
        }));
        assert!(!state.apply_message(Message::SelectDevice("mouse:1".into())));

        // While Error -> retries with incremented request_id
        assert!(state.apply_message(Message::RefreshRequested));
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Err("disconnected".to_owned()),
        }));
        assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));
        assert_eq!(
            state.screen,
            ActiveScreen::MouseDetail {
                device_id: "mouse:1".to_owned(),
                request_id: 3,
                inspection: InspectionState::Loading,
            }
        );
    }

    #[test]
    fn test_navigate_home_returns_to_home_screen() {
        let mut state = loaded_state_with_mice();
        assert!(!state.apply_message(Message::NavigateHome));

        assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));
        assert!(state.apply_message(Message::NavigateHome));
        assert_eq!(state.screen, ActiveScreen::Home);
    }

    #[test]
    fn test_stale_inspection_finished_is_ignored() {
        let mut state = loaded_state_with_mice();
        assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));

        // Switch quickly to mouse:2 (request_id = 2)
        assert!(state.apply_message(Message::SelectDevice("mouse:2".into())));

        // Delayed response for mouse:1 (wrong device_id & request_id)
        assert!(!state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 1,
            result: Ok(Box::new(sample_inspection("mouse:1"))),
        }));

        // Wrong request_id for mouse:2
        assert!(!state.apply_message(Message::InspectionFinished {
            device_id: "mouse:2".to_owned(),
            request_id: 99,
            result: Ok(Box::new(sample_inspection("mouse:2"))),
        }));

        // Navigate back Home, then delayed response for mouse:2 arrives
        assert!(state.apply_message(Message::NavigateHome));
        assert!(!state.apply_message(Message::InspectionFinished {
            device_id: "mouse:2".to_owned(),
            request_id: 2,
            result: Ok(Box::new(sample_inspection("mouse:2"))),
        }));
        assert_eq!(state.screen, ActiveScreen::Home);
    }

    #[test]
    fn test_refresh_on_mouse_detail_retriggers_inspect_only_when_not_loading() {
        let mut state = loaded_state_with_mice();
        assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));

        // Already Loading -> ignored
        assert!(!state.apply_message(Message::RefreshRequested));

        // After Loaded -> retriggers with request_id 2
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 1,
            result: Ok(Box::new(sample_inspection("mouse:1"))),
        }));
        assert!(state.apply_message(Message::RefreshRequested));
        assert_eq!(
            state.screen,
            ActiveScreen::MouseDetail {
                device_id: "mouse:1".to_owned(),
                request_id: 2,
                inspection: InspectionState::Loading,
            }
        );

        // After Error -> retriggers with request_id 3
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Err("timeout".to_owned()),
        }));
        assert!(state.apply_message(Message::RefreshRequested));
        assert_eq!(
            state.screen,
            ActiveScreen::MouseDetail {
                device_id: "mouse:1".to_owned(),
                request_id: 3,
                inspection: InspectionState::Loading,
            }
        );
    }

    #[test]
    fn test_inspect_via_service_returns_inspection_or_formatted_error() {
        use hidra_ipc::{DiscoverOutcome, HidraService, IpcError, PongInfo};

        struct InspectMockService {
            result: Result<hidra_core::DeviceInspection, IpcError>,
        }

        impl HidraService for InspectMockService {
            fn ping(&self) -> Result<PongInfo, IpcError> {
                unimplemented!()
            }
            fn discover(
                &self,
                _device_config: Option<hidra_core::DeviceConfigFile>,
            ) -> Result<DiscoverOutcome, IpcError> {
                unimplemented!()
            }
            fn inspect(&self, _target: &str) -> Result<hidra_core::DeviceInspection, IpcError> {
                self.result.clone()
            }
            fn list_buttons(
                &self,
                _target: &str,
            ) -> Result<hidra_core::ButtonListReport, IpcError> {
                unimplemented!()
            }
            fn capture_snapshot(
                &self,
                _target: &str,
                _validate_changes: Option<&[hidra_core::ConfigChange]>,
            ) -> Result<hidra_core::CapturedDeviceSnapshot, IpcError> {
                unimplemented!()
            }
            fn apply_changes(
                &self,
                _target: &str,
                _changes: &[hidra_core::ConfigChange],
            ) -> Result<hidra_ipc::ApplyChangesOutcome, IpcError> {
                unimplemented!()
            }
            fn restore_snapshot(
                &self,
                _target: &str,
                _snapshot: &hidra_core::DeviceSnapshot,
            ) -> Result<hidra_ipc::RestoreSnapshotOutcome, IpcError> {
                unimplemented!()
            }
        }

        let expected = sample_inspection("mouse:1");
        let ok_service = InspectMockService {
            result: Ok(expected.clone()),
        };
        assert_eq!(
            inspect_via_service(&ok_service, "mouse:1").unwrap(),
            expected
        );

        let err_service = InspectMockService {
            result: Err(IpcError::NotFound {
                target: "mouse:1".to_owned(),
            }),
        };
        let err = inspect_via_service(&err_service, "mouse:1").unwrap_err();
        assert!(err.contains("mouse:1"), "unexpected error: {err}");
    }

    #[test]
    fn test_run_discovery_with_service_persists_updated_config() {
        use hidra_core::device_config::{
            DEVICE_CONFIG_SCHEMA_VERSION, DeviceConfigEntry, DeviceConfigFile, DeviceConfigStore,
            MemoryDeviceConfigStore,
        };
        use hidra_ipc::{DiscoverOutcome, HidraService, IpcError, PongInfo};
        use std::collections::BTreeMap;

        struct MockUiService {
            outcome: Result<DiscoverOutcome, IpcError>,
        }

        impl HidraService for MockUiService {
            fn ping(&self) -> Result<PongInfo, IpcError> {
                unimplemented!()
            }

            fn discover(
                &self,
                _device_config: Option<DeviceConfigFile>,
            ) -> Result<DiscoverOutcome, IpcError> {
                self.outcome.clone()
            }

            fn inspect(&self, _target: &str) -> Result<hidra_core::DeviceInspection, IpcError> {
                unimplemented!()
            }

            fn list_buttons(
                &self,
                _target: &str,
            ) -> Result<hidra_core::ButtonListReport, IpcError> {
                unimplemented!()
            }

            fn capture_snapshot(
                &self,
                _target: &str,
                _validate_changes: Option<&[hidra_core::ConfigChange]>,
            ) -> Result<hidra_core::CapturedDeviceSnapshot, IpcError> {
                unimplemented!()
            }

            fn apply_changes(
                &self,
                _target: &str,
                _changes: &[hidra_core::ConfigChange],
            ) -> Result<hidra_ipc::ApplyChangesOutcome, IpcError> {
                unimplemented!()
            }

            fn restore_snapshot(
                &self,
                _target: &str,
                _snapshot: &hidra_core::DeviceSnapshot,
            ) -> Result<hidra_ipc::RestoreSnapshotOutcome, IpcError> {
                unimplemented!()
            }
        }

        let mut devices = BTreeMap::new();
        devices.insert(
            "046d:c547@3-2.3:1".to_string(),
            DeviceConfigEntry {
                vendor_id: 0x046d,
                product_id: 0xc547,
                topology_key: "3-2.3".to_string(),
                slot: Some(1),
                detected_category: Some(DeviceType::Mouse),
                category_override: None,
                last_model: Some("PRO X SUPERLIGHT".to_string()),
                last_manufacturer: Some("Logitech".to_string()),
                last_seen_at: "2026-01-01T00:00:00.000Z".to_string(),
            },
        );
        let updated_cfg = DeviceConfigFile {
            schema_version: DEVICE_CONFIG_SCHEMA_VERSION,
            devices,
        };
        let expected_result = DiscoveryResult {
            hid: vec![sample_hid(
                "046d:c547@3-2.3:1",
                "Logitech",
                "PRO X SUPERLIGHT",
                Some(DeviceType::Mouse),
                None,
            )],
            non_hid: vec![],
        };

        let ok_service = MockUiService {
            outcome: Ok(DiscoverOutcome {
                result: expected_result.clone(),
                updated_config: Some(updated_cfg.clone()),
            }),
        };
        let config_store = MemoryDeviceConfigStore::new(None);
        let actual = discover_via_service(&ok_service, Some(&config_store)).unwrap();
        assert_eq!(actual, expected_result);
        assert_eq!(config_store.load().unwrap(), Some(updated_cfg));

        let err_service = MockUiService {
            outcome: Err(IpcError::ConnectionFailed {
                socket_path: "/run/hidrad/hidrad.sock".to_string(),
                message: "No such file or directory".to_string(),
            }),
        };
        let err = discover_via_service(&err_service, None).unwrap_err();
        assert!(err.contains("hidrad.socket"), "unexpected error: {err}");
        assert!(err.contains("--direct"), "unexpected error: {err}");
    }
}
