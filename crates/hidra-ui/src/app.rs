use crate::model::{DeviceCardModel, cards_from_discovery, has_permission_denied};
use crate::theme::ThemeMode;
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

#[derive(Debug, Clone)]
pub enum Message {
    RefreshRequested,
    DiscoveryFinished(Result<DiscoveryResult, String>),
    ToggleTheme,
    WindowResized(f32),
    SelectDevice(String),
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub theme: ThemeMode,
    pub window_width: f32,
    pub discovery: DiscoveryState,
    pub is_refreshing: bool,
}

impl AppState {
    /// Creates the initial application state before async discovery completes.
    pub fn initial_state() -> Self {
        Self {
            theme: ThemeMode::default(),
            window_width: INITIAL_WINDOW_WIDTH,
            discovery: DiscoveryState::Loading,
            is_refreshing: true,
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

    /// Applies a pure state transition for `message`, returning `true` if accepted/applied.
    pub fn apply_message(&mut self, message: Message) -> bool {
        match message {
            Message::RefreshRequested => {
                if self.is_refreshing {
                    return false;
                }
                self.is_refreshing = true;
                true
            }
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
            Message::SelectDevice(_id) => false,
        }
    }

    /// Updates application state and returns any asynchronous task to execute.
    pub fn update(&mut self, message: Message) -> iced::Task<Message> {
        let should_discover = matches!(message, Message::RefreshRequested);
        let applied = self.apply_message(message);
        if should_discover && applied {
            iced::Task::perform(run_discovery(), Message::DiscoveryFinished)
        } else {
            iced::Task::none()
        }
    }

    /// Renders the active application view.
    pub fn view(&self) -> iced::Element<'_, Message> {
        crate::screens::home::view(self)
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

    #[test]
    fn test_select_device_is_safe_noop() {
        let mut state = AppState::initial_state();
        let before_theme = state.theme;
        let before_width = state.window_width;
        let before_discovery = state.discovery.clone();
        let before_refreshing = state.is_refreshing;

        let changed = state.apply_message(Message::SelectDevice("hid:1".into()));
        assert!(!changed);
        assert_eq!(state.theme, before_theme);
        assert_eq!(state.window_width, before_width);
        assert_eq!(state.discovery, before_discovery);
        assert_eq!(state.is_refreshing, before_refreshing);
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
