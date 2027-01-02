mod effects;
mod messages;
mod update;

pub use messages::{ActionFeedback, ActionFeedbackKind, Message};

#[cfg(test)]
mod tests;

use crate::model::DeviceCardModel;
use crate::mouse_detail_model::DetailTab;
use crate::preferences::{
    UI_PREFERENCES_SCHEMA_VERSION, UiPreferences, load_default_preferences,
    save_default_preferences,
};
use crate::theme::ThemeMode;
use hidra_core::capabilities::{DeviceInspection, DpiStageConfig, LightingZoneState};
use hidra_core::session::{ButtonInfo, ConfigChange};

#[cfg(target_os = "linux")]
use effects::device_events_stream;
use effects::{
    run_apply_change, run_discovery, run_inspection, run_load_buttons, run_save_to_onboard,
};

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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ButtonsLoadState {
    #[default]
    Idle,
    Loading,
    Loaded(Vec<ButtonInfo>),
    Failed(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetailEditState {
    pub active_tab: DetailTab,
    pub selected_lighting_zone: Option<u8>,
    pub lighting_hex_draft: Option<String>,
    pub lighting_brightness_draft: Option<u8>,
    pub lighting_speed_draft: Option<u8>,
    pub last_active_lighting: Option<LightingZoneState>,
    pub buttons_state: ButtonsLoadState,
    pub selected_button_cid: Option<u16>,
    pub pending_button_reload: bool,
    pub is_applying: bool,
    pub is_saving_onboard: bool,
    pub confirming_onboard_save: bool,
    pub selected_onboard_slot: Option<u8>,
    pub has_unsaved_onboard_changes: bool,
    pub onboard_status: Option<String>,
    pub dpi_draft: Option<u16>,
    pub dpi_stages_draft: Option<DpiStageConfig>,
    pub dpi_stages_dirty: bool,
    pub selected_dpi_slot: usize,
    pub skip_unsaved_on_next_apply: bool,
    pub feedback: Option<ActionFeedback>,
    pub previous_inspection: Option<Box<DeviceInspection>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PendingTask {
    ApplyChange {
        device_id: String,
        request_id: u64,
        change: ConfigChange,
    },
    SaveToOnboard {
        device_id: String,
        request_id: u64,
        slot: Option<u8>,
        dpi_stages: Option<DpiStageConfig>,
    },
    LoadButtons {
        device_id: String,
        request_id: u64,
    },
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveScreen {
    Home,
    MouseDetail {
        device_id: String,
        request_id: u64,
        inspection: InspectionState,
        edit: DetailEditState,
    },
    DeviceInspect {
        device_id: String,
        request_id: u64,
        inspection: InspectionState,
    },
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub theme: ThemeMode,
    pub window_width: f32,
    pub discovery: DiscoveryState,
    pub is_refreshing: bool,
    pub unsupported_expanded: bool,
    pub screen: ActiveScreen,
    pub(super) next_inspection_request_id: u64,
}

impl AppState {
    /// Creates the initial application state before async discovery completes.
    pub fn initial_state() -> Self {
        Self {
            theme: ThemeMode::default(),
            window_width: INITIAL_WINDOW_WIDTH,
            discovery: DiscoveryState::Loading,
            is_refreshing: true,
            unsupported_expanded: false,
            screen: ActiveScreen::Home,
            next_inspection_request_id: 0,
        }
    }

    /// Initializes the application state alongside the startup device discovery task.
    pub fn new() -> (Self, iced::Task<Message>) {
        let mut state = Self::initial_state();
        state.theme = load_default_preferences().theme;
        (
            state,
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
            } | ActiveScreen::DeviceInspect {
                inspection: InspectionState::Loading,
                ..
            }
        )
    }

    /// Returns `true` when the active screen is currently committing a device configuration change.
    #[cfg(test)]
    pub fn is_applying(&self) -> bool {
        matches!(
            &self.screen,
            ActiveScreen::MouseDetail { edit, .. } if edit.is_applying
        )
    }

    /// Returns `true` when the active screen is currently saving the active profile to onboard memory.
    #[cfg(test)]
    pub fn is_saving_onboard(&self) -> bool {
        matches!(
            &self.screen,
            ActiveScreen::MouseDetail { edit, .. } if edit.is_saving_onboard
        )
    }

    pub(super) fn start_mouse_inspection(&mut self, device_id: String) -> u64 {
        self.next_inspection_request_id = self.next_inspection_request_id.wrapping_add(1);
        let request_id = self.next_inspection_request_id;
        self.screen = ActiveScreen::MouseDetail {
            device_id,
            request_id,
            inspection: InspectionState::Loading,
            edit: DetailEditState::default(),
        };
        request_id
    }

    pub(super) fn start_device_inspection(&mut self, device_id: String) -> u64 {
        self.next_inspection_request_id = self.next_inspection_request_id.wrapping_add(1);
        let request_id = self.next_inspection_request_id;
        self.screen = ActiveScreen::DeviceInspect {
            device_id,
            request_id,
            inspection: InspectionState::Loading,
        };
        request_id
    }

    pub(super) fn begin_apply_change(&mut self, change: ConfigChange) -> Option<PendingTask> {
        let ActiveScreen::MouseDetail {
            device_id,
            request_id,
            inspection: InspectionState::Loaded(data),
            edit,
        } = &mut self.screen
        else {
            return None;
        };
        if edit.is_applying || edit.is_saving_onboard {
            return None;
        }
        self.next_inspection_request_id = self.next_inspection_request_id.wrapping_add(1);
        let next_req_id = self.next_inspection_request_id;
        *request_id = next_req_id;
        edit.previous_inspection = Some(data.clone());
        update::apply_optimistic_change(data, &change);
        edit.is_applying = true;
        edit.confirming_onboard_save = false;
        edit.onboard_status = None;
        edit.dpi_draft = None;
        edit.feedback = None;
        Some(PendingTask::ApplyChange {
            device_id: device_id.clone(),
            request_id: next_req_id,
            change,
        })
    }

    /// Applies a pure state transition for `message`, returning `true` if accepted/applied.
    /// Updates application state and returns any asynchronous task to execute.
    pub fn update(&mut self, message: Message) -> iced::Task<Message> {
        if let Message::CopyFeedback(text) = message {
            return iced::clipboard::write(text);
        }
        let is_home_refresh = matches!(message, Message::RefreshRequested)
            && matches!(self.screen, ActiveScreen::Home);
        let may_start_inspect = matches!(
            message,
            Message::SelectDevice(_) | Message::RefreshRequested
        );
        let saved_ok_refresh = matches!(
            &message,
            Message::SaveToOnboardFinished { result: Ok(_), .. }
        );
        let is_theme_toggle = matches!(message, Message::ToggleTheme);
        let (applied, pending_task) = self.apply_message_inner(message);
        if !applied {
            return iced::Task::none();
        }
        if is_theme_toggle {
            let _ = save_default_preferences(&UiPreferences {
                schema_version: UI_PREFERENCES_SCHEMA_VERSION,
                theme: self.theme,
            });
        }
        if let Some(task) = pending_task {
            return match task {
                PendingTask::ApplyChange {
                    device_id,
                    request_id,
                    change,
                } => iced::Task::perform(
                    run_apply_change(device_id, request_id, change),
                    std::convert::identity,
                ),
                PendingTask::SaveToOnboard {
                    device_id,
                    request_id,
                    slot,
                    dpi_stages,
                } => iced::Task::perform(
                    run_save_to_onboard(device_id, request_id, slot, dpi_stages),
                    std::convert::identity,
                ),
                PendingTask::LoadButtons {
                    device_id,
                    request_id,
                } => iced::Task::perform(
                    run_load_buttons(device_id, request_id),
                    std::convert::identity,
                ),
            };
        }
        if saved_ok_refresh
            && let ActiveScreen::MouseDetail {
                device_id,
                request_id,
                ..
            } = &self.screen
        {
            return iced::Task::perform(
                run_inspection(device_id.clone(), *request_id, true),
                std::convert::identity,
            );
        }
        if is_home_refresh {
            return iced::Task::perform(run_discovery(), Message::DiscoveryFinished);
        }
        if may_start_inspect {
            match &self.screen {
                ActiveScreen::MouseDetail {
                    device_id,
                    request_id,
                    inspection: InspectionState::Loading,
                    ..
                } => {
                    return iced::Task::perform(
                        run_inspection(device_id.clone(), *request_id, true),
                        std::convert::identity,
                    );
                }
                ActiveScreen::DeviceInspect {
                    device_id,
                    request_id,
                    inspection: InspectionState::Loading,
                } => {
                    return iced::Task::perform(
                        run_inspection(device_id.clone(), *request_id, false),
                        std::convert::identity,
                    );
                }
                _ => {}
            }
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
                edit,
                ..
            } => crate::screens::mouse_detail::view(self, device_id, inspection, edit),
            ActiveScreen::DeviceInspect {
                device_id,
                inspection,
                ..
            } => crate::screens::device_inspect::view(self, device_id, inspection),
        }
    }

    /// Subscribes to window resize events and live device events when viewing a multi-slot mouse.
    pub fn subscription(&self) -> iced::Subscription<Message> {
        let resize =
            iced::window::resize_events().map(|(_id, size)| Message::WindowResized(size.width));
        #[cfg(target_os = "linux")]
        if let ActiveScreen::MouseDetail {
            device_id,
            inspection: InspectionState::Loaded(data),
            ..
        } = &self.screen
            && data
                .telemetry
                .dpi
                .as_ref()
                .and_then(|d| d.stages.as_ref())
                .is_some()
        {
            let events = iced::Subscription::run_with(device_id.clone(), device_events_stream);
            return iced::Subscription::batch([resize, events]);
        }
        resize
    }
}
