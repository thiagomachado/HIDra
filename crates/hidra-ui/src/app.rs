use crate::model::{DeviceCardModel, cards_from_discovery, has_permission_denied};
use crate::mouse_detail_model::{DetailTab, LightingPreset, can_disable_dpi_slot};
use crate::preferences::{
    UI_PREFERENCES_SCHEMA_VERSION, UiPreferences, load_default_preferences,
    save_default_preferences,
};
use crate::theme::ThemeMode;
use hidra_core::backup::{BackupStore, ButtonMappingState, FsBackupStore};
use hidra_core::capabilities::{
    DeviceCapability, DeviceEvent, DeviceInspection, DpiStageConfig, LightingEffect,
    LightingTelemetry, LightingZoneInfo, LightingZoneState, ProfileMode, RgbColor,
};
use hidra_core::device_config::{DeviceConfigStore, FsDeviceConfigStore};
use hidra_core::model::DiscoveryResult;
use hidra_core::session::{ButtonInfo, ConfigChange, ONBOARD_BUTTON_NOTE, ONBOARD_RUNTIME_NOTE};
use hidra_ipc::{HidraService, OnboardSavedOutcome};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionFeedbackKind {
    Info,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionFeedback {
    pub kind: ActionFeedbackKind,
    pub messages: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyResult {
    pub inspection: Box<DeviceInspection>,
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApplyError {
    CommitFailed(String),
    RefreshFailed { message: String, notes: Vec<String> },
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
enum PendingTask {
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
pub enum Message {
    RefreshRequested,
    DiscoveryFinished(Result<DiscoveryResult, String>),
    ToggleTheme,
    ToggleUnsupportedSection,
    WindowResized(f32),
    SelectDevice(String),
    NavigateHome,
    InspectionFinished {
        device_id: String,
        request_id: u64,
        result: Result<Box<DeviceInspection>, String>,
    },
    DpiSliderChanged(u16),
    DpiSliderReleased,
    SelectDpiSlot(usize),
    ToggleDpiSlotEnabled(usize),
    SetDefaultDpiSlot(usize),
    SetSwitchedDpiSlot(usize),
    SetDpi(u16),
    SetPollingRate(u16),
    SetProfileMode(ProfileMode),
    SelectDetailTab(DetailTab),
    ToggleLightingMaster,
    SelectLightingZone(Option<u8>),
    SelectLightingEffect(LightingEffect),
    LightingColorHexChanged(String),
    LightingColorHexSubmitted,
    SelectLightingSwatch(RgbColor),
    SelectLightingSecondarySwatch(RgbColor),
    LightingBrightnessChanged(u8),
    LightingBrightnessReleased,
    LightingSpeedChanged(u8),
    LightingSpeedReleased,
    ToggleLightingSleepOnIdle,
    ApplyLightingPreset(LightingPreset),
    SelectButton(u16),
    RetryLoadButtons,
    RemapButton {
        source_cid: u16,
        target_cid: u16,
    },
    ResetButton {
        source_cid: u16,
    },
    ButtonsLoaded {
        device_id: String,
        request_id: u64,
        result: Result<Vec<ButtonInfo>, String>,
    },
    ApplyChangeFinished {
        device_id: String,
        request_id: u64,
        result: Result<ApplyResult, ApplyError>,
    },
    RequestSaveToOnboard,
    SelectOnboardSlot(u8),
    CancelSaveToOnboard,
    ConfirmSaveToOnboard,
    SaveToOnboardFinished {
        device_id: String,
        request_id: u64,
        result: Result<OnboardSavedOutcome, String>,
    },
    DeviceEventReceived {
        device_id: String,
        event: DeviceEvent,
    },
    CopyFeedback(String),
    DismissFeedback,
}

#[derive(Debug, Clone)]
pub struct AppState {
    pub theme: ThemeMode,
    pub window_width: f32,
    pub discovery: DiscoveryState,
    pub is_refreshing: bool,
    pub unsupported_expanded: bool,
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

    fn start_mouse_inspection(&mut self, device_id: String) -> u64 {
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

    fn start_device_inspection(&mut self, device_id: String) -> u64 {
        self.next_inspection_request_id = self.next_inspection_request_id.wrapping_add(1);
        let request_id = self.next_inspection_request_id;
        self.screen = ActiveScreen::DeviceInspect {
            device_id,
            request_id,
            inspection: InspectionState::Loading,
        };
        request_id
    }

    fn begin_apply_change(&mut self, change: ConfigChange) -> Option<PendingTask> {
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
        apply_optimistic_change(data, &change);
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
    #[cfg(test)]
    pub fn apply_message(&mut self, message: Message) -> bool {
        self.apply_message_inner(message).0
    }

    fn apply_message_inner(&mut self, message: Message) -> (bool, Option<PendingTask>) {
        match message {
            Message::RefreshRequested => match &self.screen {
                ActiveScreen::Home => {
                    if self.is_refreshing {
                        return (false, None);
                    }
                    self.is_refreshing = true;
                    (true, None)
                }
                ActiveScreen::MouseDetail {
                    device_id,
                    inspection,
                    edit,
                    ..
                } => {
                    if matches!(inspection, InspectionState::Loading)
                        || edit.is_applying
                        || edit.is_saving_onboard
                    {
                        return (false, None);
                    }
                    let id = device_id.clone();
                    self.start_mouse_inspection(id);
                    (true, None)
                }
                ActiveScreen::DeviceInspect {
                    device_id,
                    inspection,
                    ..
                } => {
                    if matches!(inspection, InspectionState::Loading) {
                        return (false, None);
                    }
                    let id = device_id.clone();
                    self.start_device_inspection(id);
                    (true, None)
                }
            },
            Message::DiscoveryFinished(Ok(result)) => {
                self.is_refreshing = false;
                self.discovery = DiscoveryState::Loaded {
                    devices: cards_from_discovery(&result),
                    has_permission_denied: has_permission_denied(&result),
                };
                (true, None)
            }
            Message::DiscoveryFinished(Err(err)) => {
                self.is_refreshing = false;
                self.discovery = DiscoveryState::Error(err);
                (true, None)
            }
            Message::ToggleTheme => {
                self.theme = self.theme.toggle();
                (true, None)
            }
            Message::ToggleUnsupportedSection => {
                self.unsupported_expanded = !self.unsupported_expanded;
                (true, None)
            }
            Message::WindowResized(width) => {
                if !width.is_finite() || width <= 0.0 {
                    return (false, None);
                }
                self.window_width = width;
                (true, None)
            }
            Message::SelectDevice(id) => {
                let Some(card) = self.find_device(&id) else {
                    return (false, None);
                };
                if card.is_editable() {
                    if let ActiveScreen::MouseDetail {
                        device_id,
                        inspection,
                        ..
                    } = &self.screen
                        && device_id == &id
                        && !matches!(inspection, InspectionState::Error(_))
                    {
                        return (false, None);
                    }
                    self.start_mouse_inspection(id);
                    (true, None)
                } else {
                    if let ActiveScreen::DeviceInspect {
                        device_id,
                        inspection,
                        ..
                    } = &self.screen
                        && device_id == &id
                        && !matches!(inspection, InspectionState::Error(_))
                    {
                        return (false, None);
                    }
                    self.start_device_inspection(id);
                    (true, None)
                }
            }
            Message::NavigateHome => {
                if matches!(self.screen, ActiveScreen::Home) {
                    return (false, None);
                }
                self.screen = ActiveScreen::Home;
                (true, None)
            }
            Message::InspectionFinished {
                device_id,
                request_id,
                result,
            } => {
                if let ActiveScreen::DeviceInspect {
                    device_id: active_id,
                    request_id: active_req_id,
                    inspection,
                } = &mut self.screen
                {
                    if *active_id != device_id || *active_req_id != request_id {
                        return (false, None);
                    }
                    *inspection = match result {
                        Ok(data) => InspectionState::Loaded(data),
                        Err(err) => InspectionState::Error(err),
                    };
                    return (true, None);
                }
                let ActiveScreen::MouseDetail {
                    device_id: active_id,
                    request_id: active_req_id,
                    inspection,
                    edit,
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if *active_id != device_id || *active_req_id != request_id {
                    return (false, None);
                }
                *inspection = match result {
                    Ok(data) => {
                        if !edit.dpi_stages_dirty {
                            let current_dpi = data.telemetry.dpi.as_ref().map(|d| d.current);
                            let stages = data.telemetry.dpi.as_ref().and_then(|d| d.stages.clone());
                            edit.selected_dpi_slot = stages
                                .as_ref()
                                .map(|s| resolve_selected_dpi_slot(s, current_dpi))
                                .unwrap_or(0);
                            edit.dpi_stages_draft = stages;
                        }
                        if edit.active_tab == DetailTab::Lighting && !has_lighting_capability(&data)
                        {
                            edit.active_tab = DetailTab::SensorAndDpi;
                        }
                        if edit.active_tab == DetailTab::Mapping
                            && !has_button_mapping_capability(&data)
                        {
                            edit.active_tab = DetailTab::SensorAndDpi;
                        }
                        let should_load_buttons = has_button_mapping_capability(&data);
                        if should_load_buttons {
                            edit.buttons_state = ButtonsLoadState::Loading;
                        } else {
                            edit.buttons_state = ButtonsLoadState::Idle;
                            edit.selected_button_cid = None;
                        }
                        let pending = should_load_buttons.then(|| PendingTask::LoadButtons {
                            device_id: active_id.clone(),
                            request_id: *active_req_id,
                        });
                        *inspection = InspectionState::Loaded(data);
                        edit.dpi_draft = None;
                        return (true, pending);
                    }
                    Err(err) => {
                        edit.dpi_stages_draft = None;
                        edit.dpi_stages_dirty = false;
                        edit.selected_dpi_slot = 0;
                        edit.buttons_state = ButtonsLoadState::Idle;
                        edit.selected_button_cid = None;
                        InspectionState::Error(err)
                    }
                };
                edit.dpi_draft = None;
                (true, None)
            }
            Message::DpiSliderChanged(dpi) => {
                let ActiveScreen::MouseDetail {
                    inspection: InspectionState::Loaded(_),
                    edit,
                    ..
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if edit.is_applying || edit.is_saving_onboard {
                    return (false, None);
                }
                edit.dpi_draft = Some(dpi);
                (true, None)
            }
            Message::DpiSliderReleased => {
                let (draft, current_dpi, stage_update) = match &mut self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying && !edit.is_saving_onboard => {
                        let draft = edit.dpi_draft.take();
                        let current_dpi = data.telemetry.dpi.as_ref().map(|d| d.current);
                        let stage_update = if let (Some(dpi), Some(stages)) =
                            (draft, edit.dpi_stages_draft.as_mut())
                        {
                            let idx = edit.selected_dpi_slot;
                            match stages.slots.get_mut(idx) {
                                Some(slot @ Some(_)) => {
                                    let changed = *slot != Some(dpi);
                                    if changed {
                                        *slot = Some(dpi);
                                        edit.dpi_stages_dirty = true;
                                        edit.has_unsaved_onboard_changes = true;
                                        edit.onboard_status = None;
                                    }
                                    Some((true, changed))
                                }
                                _ => Some((false, false)),
                            }
                        } else {
                            None
                        };
                        (draft, current_dpi, stage_update)
                    }
                    _ => return (false, None),
                };
                let Some(dpi) = draft else {
                    return (false, None);
                };
                if let Some((is_active, slot_changed)) = stage_update {
                    if !is_active {
                        return (false, None);
                    }
                    if !slot_changed && current_dpi == Some(dpi) {
                        return (true, None);
                    }
                    let pending = self.begin_apply_change(ConfigChange::SetDpi { dpi });
                    return (pending.is_some(), pending);
                }
                if current_dpi == Some(dpi) {
                    return (true, None);
                }
                let pending = self.begin_apply_change(ConfigChange::SetDpi { dpi });
                (pending.is_some(), pending)
            }
            Message::SelectDpiSlot(idx) => {
                let target_runtime_dpi = match &mut self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying && !edit.is_saving_onboard => {
                        let Some(stages) = &edit.dpi_stages_draft else {
                            return (false, None);
                        };
                        let Some(slot_value) = stages.slots.get(idx).copied() else {
                            return (false, None);
                        };
                        edit.selected_dpi_slot = idx;
                        edit.dpi_draft = None;
                        let current_dpi = data.telemetry.dpi.as_ref().map(|d| d.current);
                        slot_value.filter(|&dpi| current_dpi != Some(dpi))
                    }
                    _ => return (false, None),
                };
                if let Some(dpi) = target_runtime_dpi {
                    if let ActiveScreen::MouseDetail { edit, .. } = &mut self.screen {
                        edit.skip_unsaved_on_next_apply = true;
                    }
                    let pending = self.begin_apply_change(ConfigChange::SetDpi { dpi });
                    if pending.is_none()
                        && let ActiveScreen::MouseDetail { edit, .. } = &mut self.screen
                    {
                        edit.skip_unsaved_on_next_apply = false;
                    }
                    return (true, pending);
                }
                (true, None)
            }
            Message::ToggleDpiSlotEnabled(idx) => {
                let ActiveScreen::MouseDetail {
                    inspection: InspectionState::Loaded(data),
                    edit,
                    ..
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if edit.is_applying || edit.is_saving_onboard {
                    return (false, None);
                }
                let Some(stages) = edit.dpi_stages_draft.as_mut() else {
                    return (false, None);
                };
                let Some(current_slot) = stages.slots.get(idx).copied() else {
                    return (false, None);
                };
                if current_slot.is_some() {
                    if !can_disable_dpi_slot(
                        &stages.slots,
                        stages.default_index,
                        stages.switched_index,
                        idx,
                    ) {
                        return (false, None);
                    }
                    stages.slots[idx] = None;
                } else {
                    let initial_dpi = default_enabled_slot_dpi(data, stages);
                    stages.slots[idx] = Some(initial_dpi);
                }
                edit.dpi_stages_dirty = true;
                edit.has_unsaved_onboard_changes = true;
                edit.onboard_status = None;
                edit.dpi_draft = None;
                (true, None)
            }
            Message::SetDefaultDpiSlot(idx) => {
                let ActiveScreen::MouseDetail {
                    inspection: InspectionState::Loaded(_),
                    edit,
                    ..
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if edit.is_applying || edit.is_saving_onboard {
                    return (false, None);
                }
                let Some(stages) = edit.dpi_stages_draft.as_mut() else {
                    return (false, None);
                };
                if !matches!(stages.slots.get(idx), Some(Some(_))) {
                    return (false, None);
                }
                let Ok(slot_u8) = u8::try_from(idx) else {
                    return (false, None);
                };
                if stages.default_index == slot_u8 {
                    return (false, None);
                }
                stages.default_index = slot_u8;
                edit.dpi_stages_dirty = true;
                edit.has_unsaved_onboard_changes = true;
                edit.onboard_status = None;
                (true, None)
            }
            Message::SetSwitchedDpiSlot(idx) => {
                let ActiveScreen::MouseDetail {
                    inspection: InspectionState::Loaded(_),
                    edit,
                    ..
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if edit.is_applying || edit.is_saving_onboard {
                    return (false, None);
                }
                let Some(stages) = edit.dpi_stages_draft.as_mut() else {
                    return (false, None);
                };
                if !matches!(stages.slots.get(idx), Some(Some(_))) {
                    return (false, None);
                }
                let Ok(slot_u8) = u8::try_from(idx) else {
                    return (false, None);
                };
                if stages.switched_index == Some(slot_u8) {
                    return (false, None);
                }
                stages.switched_index = Some(slot_u8);
                edit.dpi_stages_dirty = true;
                edit.has_unsaved_onboard_changes = true;
                edit.onboard_status = None;
                (true, None)
            }
            Message::SetDpi(dpi) => {
                let (current_dpi, stage_update) = match &mut self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying && !edit.is_saving_onboard => {
                        let current_dpi = data.telemetry.dpi.as_ref().map(|d| d.current);
                        let stage_update = if let Some(stages) = edit.dpi_stages_draft.as_mut() {
                            let idx = edit.selected_dpi_slot;
                            match stages.slots.get_mut(idx) {
                                Some(slot @ Some(_)) => {
                                    let changed = *slot != Some(dpi);
                                    if changed {
                                        *slot = Some(dpi);
                                        edit.dpi_stages_dirty = true;
                                        edit.has_unsaved_onboard_changes = true;
                                        edit.onboard_status = None;
                                    }
                                    Some((true, changed))
                                }
                                _ => Some((false, false)),
                            }
                        } else {
                            None
                        };
                        (current_dpi, stage_update)
                    }
                    _ => return (false, None),
                };
                if let Some((is_active, slot_changed)) = stage_update {
                    if !is_active {
                        return (false, None);
                    }
                    if !slot_changed && current_dpi == Some(dpi) {
                        return (true, None);
                    }
                    let pending = self.begin_apply_change(ConfigChange::SetDpi { dpi });
                    return (pending.is_some(), pending);
                }
                if current_dpi == Some(dpi) {
                    return (false, None);
                }
                let pending = self.begin_apply_change(ConfigChange::SetDpi { dpi });
                (pending.is_some(), pending)
            }
            Message::SetPollingRate(hz) => {
                let current_hz = match &self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying && !edit.is_saving_onboard => {
                        data.telemetry.polling_rate_hz
                    }
                    _ => return (false, None),
                };
                if current_hz == Some(hz) {
                    return (false, None);
                }
                let pending = self.begin_apply_change(ConfigChange::SetPollingRate { hz });
                (pending.is_some(), pending)
            }
            Message::SetProfileMode(mode) => {
                if !matches!(mode, ProfileMode::Onboard | ProfileMode::Host) {
                    return (false, None);
                }
                let current_mode = match &self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying
                        && !edit.is_saving_onboard
                        && data
                            .capabilities
                            .iter()
                            .any(|cap| matches!(cap, DeviceCapability::OnboardProfiles { .. })) =>
                    {
                        data.telemetry.profile.as_ref().and_then(|p| p.mode)
                    }
                    _ => return (false, None),
                };
                if current_mode == Some(mode) {
                    return (false, None);
                }
                let pending = self.begin_apply_change(ConfigChange::SetProfileMode { mode });
                (pending.is_some(), pending)
            }
            Message::SelectDetailTab(tab) => {
                let ActiveScreen::MouseDetail {
                    device_id,
                    request_id,
                    inspection,
                    edit,
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if tab == DetailTab::Lighting {
                    let allowed = matches!(
                        inspection,
                        InspectionState::Loaded(data) if has_lighting_capability(data)
                    );
                    if !allowed {
                        return (false, None);
                    }
                }
                if tab == DetailTab::Mapping {
                    let allowed = matches!(
                        inspection,
                        InspectionState::Loaded(data) if has_button_mapping_capability(data)
                    );
                    if !allowed {
                        return (false, None);
                    }
                }
                let pending = if tab == DetailTab::Mapping
                    && matches!(edit.buttons_state, ButtonsLoadState::Idle)
                {
                    edit.buttons_state = ButtonsLoadState::Loading;
                    Some(PendingTask::LoadButtons {
                        device_id: device_id.clone(),
                        request_id: *request_id,
                    })
                } else {
                    None
                };
                if edit.active_tab == tab && pending.is_none() {
                    return (false, None);
                }
                edit.active_tab = tab;
                (true, pending)
            }
            Message::SelectButton(cid) => {
                let ActiveScreen::MouseDetail { edit, .. } = &mut self.screen else {
                    return (false, None);
                };
                if edit.selected_button_cid == Some(cid) {
                    return (false, None);
                }
                edit.selected_button_cid = Some(cid);
                (true, None)
            }
            Message::RetryLoadButtons => {
                let ActiveScreen::MouseDetail {
                    device_id,
                    request_id,
                    inspection: InspectionState::Loaded(data),
                    edit,
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if !has_button_mapping_capability(data)
                    || matches!(edit.buttons_state, ButtonsLoadState::Loading)
                {
                    return (false, None);
                }
                edit.buttons_state = ButtonsLoadState::Loading;
                (
                    true,
                    Some(PendingTask::LoadButtons {
                        device_id: device_id.clone(),
                        request_id: *request_id,
                    }),
                )
            }
            Message::RemapButton {
                source_cid,
                target_cid,
            } => {
                let pending = self.begin_apply_change(ConfigChange::RemapButton {
                    source_cid,
                    target_cid,
                });
                if pending.is_some()
                    && let ActiveScreen::MouseDetail { edit, .. } = &mut self.screen
                {
                    edit.pending_button_reload = true;
                }
                (pending.is_some(), pending)
            }
            Message::ResetButton { source_cid } => {
                let pending = self.begin_apply_change(ConfigChange::ResetButton { source_cid });
                if pending.is_some()
                    && let ActiveScreen::MouseDetail { edit, .. } = &mut self.screen
                {
                    edit.pending_button_reload = true;
                }
                (pending.is_some(), pending)
            }
            Message::ButtonsLoaded {
                device_id,
                request_id,
                result,
            } => {
                let ActiveScreen::MouseDetail {
                    device_id: active_id,
                    request_id: active_req_id,
                    edit,
                    ..
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if *active_id != device_id || *active_req_id != request_id {
                    return (false, None);
                }
                match result {
                    Ok(buttons) => {
                        let selection_valid = edit
                            .selected_button_cid
                            .is_some_and(|cid| buttons.iter().any(|b| b.cid == cid));
                        if !selection_valid {
                            edit.selected_button_cid = buttons
                                .iter()
                                .find(|b| b.remappable)
                                .or_else(|| buttons.first())
                                .map(|b| b.cid);
                        }
                        edit.buttons_state = ButtonsLoadState::Loaded(buttons);
                    }
                    Err(err) => {
                        edit.buttons_state = ButtonsLoadState::Failed(err);
                    }
                }
                (true, None)
            }
            Message::ToggleLightingMaster => {
                let change = match &mut self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying
                        && !edit.is_saving_onboard
                        && has_lighting_capability(data) =>
                    {
                        let Some(lighting) = data.telemetry.lighting.as_ref() else {
                            return (false, None);
                        };
                        if lighting.enabled {
                            if let Some(active) = lighting
                                .states
                                .iter()
                                .find(|s| s.enabled)
                                .or_else(|| lighting.states.first())
                            {
                                edit.last_active_lighting = Some(active.clone());
                            }
                            ConfigChange::SetLighting {
                                zone_index: None,
                                enabled: false,
                                effect: LightingEffect::Off,
                                primary_color: None,
                                secondary_color: None,
                                brightness: None,
                                speed: None,
                            }
                        } else {
                            let cached = edit.last_active_lighting.as_ref();
                            let effect = cached
                                .map(|s| s.effect)
                                .filter(|&e| e != LightingEffect::Off)
                                .unwrap_or(LightingEffect::Static);
                            let primary_color =
                                cached.and_then(|s| s.primary_color).or(Some(RgbColor {
                                    r: 0x10,
                                    g: 0xB9,
                                    b: 0x81,
                                }));
                            let secondary_color = cached.and_then(|s| s.secondary_color);
                            let brightness =
                                Some(cached.and_then(|s| s.brightness).unwrap_or(80).max(5));
                            let speed =
                                Some(cached.and_then(|s| s.speed).unwrap_or(50).clamp(10, 100));
                            ConfigChange::SetLighting {
                                zone_index: None,
                                enabled: true,
                                effect,
                                primary_color,
                                secondary_color,
                                brightness,
                                speed,
                            }
                        }
                    }
                    _ => return (false, None),
                };
                let pending = self.begin_apply_change(change);
                (pending.is_some(), pending)
            }
            Message::SelectLightingZone(zone_index) => {
                let ActiveScreen::MouseDetail {
                    inspection: InspectionState::Loaded(data),
                    edit,
                    ..
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if !has_lighting_capability(data) {
                    return (false, None);
                }
                if let Some(idx) = zone_index
                    && !data
                        .telemetry
                        .lighting
                        .as_ref()
                        .is_some_and(|l| l.zones.iter().any(|z| z.index == idx))
                {
                    return (false, None);
                }
                if edit.selected_lighting_zone == zone_index {
                    return (false, None);
                }
                edit.selected_lighting_zone = zone_index;
                edit.lighting_hex_draft = None;
                edit.lighting_brightness_draft = None;
                edit.lighting_speed_draft = None;
                (true, None)
            }
            Message::SelectLightingEffect(effect) => {
                let change = match &mut self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying
                        && !edit.is_saving_onboard
                        && has_lighting_capability(data) =>
                    {
                        let Some(lighting) = data.telemetry.lighting.as_ref() else {
                            return (false, None);
                        };
                        let Some(zone_info) =
                            target_lighting_zone_info(lighting, edit.selected_lighting_zone)
                        else {
                            return (false, None);
                        };
                        if !zone_info.supported_effects.contains(&effect) {
                            return (false, None);
                        }
                        let state =
                            target_lighting_zone_state(lighting, edit.selected_lighting_zone);
                        if effect == LightingEffect::Off {
                            if let Some(s) = state.filter(|s| s.enabled) {
                                edit.last_active_lighting = Some(s.clone());
                            }
                            ConfigChange::SetLighting {
                                zone_index: edit.selected_lighting_zone,
                                enabled: false,
                                effect: LightingEffect::Off,
                                primary_color: None,
                                secondary_color: None,
                                brightness: None,
                                speed: None,
                            }
                        } else {
                            build_active_lighting_change(
                                edit.selected_lighting_zone,
                                state,
                                Some(effect),
                                None,
                                None,
                                None,
                                None,
                            )
                        }
                    }
                    _ => return (false, None),
                };
                let pending = self.begin_apply_change(change);
                (pending.is_some(), pending)
            }
            Message::LightingColorHexChanged(raw) => {
                let ActiveScreen::MouseDetail {
                    inspection: InspectionState::Loaded(data),
                    edit,
                    ..
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if edit.is_applying || edit.is_saving_onboard || !has_lighting_capability(data) {
                    return (false, None);
                }
                edit.lighting_hex_draft = Some(raw);
                (true, None)
            }
            Message::LightingColorHexSubmitted => {
                let change = match &mut self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying
                        && !edit.is_saving_onboard
                        && has_lighting_capability(data) =>
                    {
                        let Some(raw) = edit.lighting_hex_draft.take() else {
                            return (false, None);
                        };
                        let Some(color) = RgbColor::from_hex(raw.trim()) else {
                            return (false, None);
                        };
                        let Some(lighting) = data.telemetry.lighting.as_ref() else {
                            return (false, None);
                        };
                        let state =
                            target_lighting_zone_state(lighting, edit.selected_lighting_zone);
                        build_active_lighting_change(
                            edit.selected_lighting_zone,
                            state,
                            None,
                            Some(color),
                            None,
                            None,
                            None,
                        )
                    }
                    _ => return (false, None),
                };
                let pending = self.begin_apply_change(change);
                (pending.is_some(), pending)
            }
            Message::SelectLightingSwatch(color) => {
                let change = match &mut self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying
                        && !edit.is_saving_onboard
                        && has_lighting_capability(data) =>
                    {
                        edit.lighting_hex_draft = None;
                        let Some(lighting) = data.telemetry.lighting.as_ref() else {
                            return (false, None);
                        };
                        let state =
                            target_lighting_zone_state(lighting, edit.selected_lighting_zone);
                        build_active_lighting_change(
                            edit.selected_lighting_zone,
                            state,
                            None,
                            Some(color),
                            None,
                            None,
                            None,
                        )
                    }
                    _ => return (false, None),
                };
                let pending = self.begin_apply_change(change);
                (pending.is_some(), pending)
            }
            Message::SelectLightingSecondarySwatch(color) => {
                let change = match &mut self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying
                        && !edit.is_saving_onboard
                        && has_lighting_capability(data) =>
                    {
                        let Some(lighting) = data.telemetry.lighting.as_ref() else {
                            return (false, None);
                        };
                        let state =
                            target_lighting_zone_state(lighting, edit.selected_lighting_zone);
                        build_active_lighting_change(
                            edit.selected_lighting_zone,
                            state,
                            None,
                            None,
                            Some(color),
                            None,
                            None,
                        )
                    }
                    _ => return (false, None),
                };
                let pending = self.begin_apply_change(change);
                (pending.is_some(), pending)
            }
            Message::LightingBrightnessChanged(val) => {
                let ActiveScreen::MouseDetail {
                    inspection: InspectionState::Loaded(data),
                    edit,
                    ..
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if edit.is_applying || edit.is_saving_onboard || !has_lighting_capability(data) {
                    return (false, None);
                }
                edit.lighting_brightness_draft = Some(val.clamp(5, 100));
                (true, None)
            }
            Message::LightingBrightnessReleased => {
                let change = match &mut self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying
                        && !edit.is_saving_onboard
                        && has_lighting_capability(data) =>
                    {
                        let Some(brightness) = edit.lighting_brightness_draft.take() else {
                            return (false, None);
                        };
                        let Some(lighting) = data.telemetry.lighting.as_ref() else {
                            return (false, None);
                        };
                        let state =
                            target_lighting_zone_state(lighting, edit.selected_lighting_zone);
                        build_active_lighting_change(
                            edit.selected_lighting_zone,
                            state,
                            None,
                            None,
                            None,
                            Some(brightness.clamp(5, 100)),
                            None,
                        )
                    }
                    _ => return (false, None),
                };
                let pending = self.begin_apply_change(change);
                (pending.is_some(), pending)
            }
            Message::LightingSpeedChanged(val) => {
                let ActiveScreen::MouseDetail {
                    inspection: InspectionState::Loaded(data),
                    edit,
                    ..
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if edit.is_applying || edit.is_saving_onboard || !has_lighting_capability(data) {
                    return (false, None);
                }
                edit.lighting_speed_draft = Some(val.clamp(10, 100));
                (true, None)
            }
            Message::LightingSpeedReleased => {
                let change = match &mut self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying
                        && !edit.is_saving_onboard
                        && has_lighting_capability(data) =>
                    {
                        let Some(speed) = edit.lighting_speed_draft.take() else {
                            return (false, None);
                        };
                        let Some(lighting) = data.telemetry.lighting.as_ref() else {
                            return (false, None);
                        };
                        let state =
                            target_lighting_zone_state(lighting, edit.selected_lighting_zone);
                        if state.is_some_and(|s| {
                            matches!(s.effect, LightingEffect::Static | LightingEffect::Off)
                        }) {
                            return (false, None);
                        }
                        build_active_lighting_change(
                            edit.selected_lighting_zone,
                            state,
                            None,
                            None,
                            None,
                            None,
                            Some(speed.clamp(10, 100)),
                        )
                    }
                    _ => return (false, None),
                };
                let pending = self.begin_apply_change(change);
                (pending.is_some(), pending)
            }
            Message::ToggleLightingSleepOnIdle => {
                let enabled = match &self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying
                        && !edit.is_saving_onboard
                        && has_lighting_capability(data) =>
                    {
                        let Some(lighting) = data.telemetry.lighting.as_ref() else {
                            return (false, None);
                        };
                        if !lighting.sleep_on_idle_supported {
                            return (false, None);
                        }
                        !lighting.sleep_on_idle_enabled.unwrap_or(false)
                    }
                    _ => return (false, None),
                };
                let pending =
                    self.begin_apply_change(ConfigChange::SetLightingSleepOnIdle { enabled });
                (pending.is_some(), pending)
            }
            Message::ApplyLightingPreset(preset) => {
                let change = match &mut self.screen {
                    ActiveScreen::MouseDetail {
                        inspection: InspectionState::Loaded(data),
                        edit,
                        ..
                    } if !edit.is_applying
                        && !edit.is_saving_onboard
                        && has_lighting_capability(data) =>
                    {
                        let Some(lighting) = data.telemetry.lighting.as_ref() else {
                            return (false, None);
                        };
                        let Some(zone_info) =
                            target_lighting_zone_info(lighting, edit.selected_lighting_zone)
                        else {
                            return (false, None);
                        };
                        let (enabled, preferred_effect, primary_color, brightness, speed) =
                            preset.spec();
                        if !enabled {
                            if let Some(active) = lighting
                                .states
                                .iter()
                                .find(|s| s.enabled)
                                .or_else(|| lighting.states.first())
                            {
                                edit.last_active_lighting = Some(active.clone());
                            }
                            ConfigChange::SetLighting {
                                zone_index: edit.selected_lighting_zone,
                                enabled: false,
                                effect: LightingEffect::Off,
                                primary_color: None,
                                secondary_color: None,
                                brightness: None,
                                speed: None,
                            }
                        } else {
                            let effect = if zone_info.supported_effects.contains(&preferred_effect)
                            {
                                preferred_effect
                            } else if zone_info
                                .supported_effects
                                .contains(&LightingEffect::Static)
                            {
                                LightingEffect::Static
                            } else {
                                zone_info
                                    .supported_effects
                                    .iter()
                                    .copied()
                                    .find(|&e| e != LightingEffect::Off)
                                    .unwrap_or(LightingEffect::Static)
                            };
                            ConfigChange::SetLighting {
                                zone_index: edit.selected_lighting_zone,
                                enabled: true,
                                effect,
                                primary_color,
                                secondary_color: None,
                                brightness: Some(brightness),
                                speed: Some(speed),
                            }
                        }
                    }
                    _ => return (false, None),
                };
                let pending = self.begin_apply_change(change);
                (pending.is_some(), pending)
            }
            Message::ApplyChangeFinished {
                device_id,
                request_id,
                result,
            } => {
                let ActiveScreen::MouseDetail {
                    device_id: active_id,
                    request_id: active_req_id,
                    inspection,
                    edit,
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if *active_id != device_id || *active_req_id != request_id {
                    return (false, None);
                }
                edit.is_applying = false;
                edit.dpi_draft = None;
                let skip_unsaved = std::mem::take(&mut edit.skip_unsaved_on_next_apply);
                let previous = edit.previous_inspection.take();
                match result {
                    Ok(apply_result) => {
                        let has_onboard_profiles = apply_result
                            .inspection
                            .capabilities
                            .iter()
                            .any(|cap| matches!(cap, DeviceCapability::OnboardProfiles { .. }));
                        let notes: Vec<String> = if has_onboard_profiles {
                            apply_result
                                .notes
                                .into_iter()
                                .filter(|note| {
                                    note != ONBOARD_RUNTIME_NOTE && note != ONBOARD_BUTTON_NOTE
                                })
                                .collect()
                        } else {
                            apply_result.notes
                        };
                        if edit.active_tab == DetailTab::Lighting
                            && !has_lighting_capability(&apply_result.inspection)
                        {
                            edit.active_tab = DetailTab::SensorAndDpi;
                        }
                        let optimistic_lighting = match &*inspection {
                            InspectionState::Loaded(current) => current.telemetry.lighting.clone(),
                            _ => None,
                        };
                        let mut next_inspection = apply_result.inspection;
                        // Write-only 0x8081 zones return empty readback fields (None) on
                        // refresh; preserve the applied optimistic lighting state for those
                        // zones so the UI does not snap back after a successful write.
                        if let (Some(optimistic), Some(refreshed)) = (
                            optimistic_lighting.as_ref(),
                            next_inspection.telemetry.lighting.as_mut(),
                        ) {
                            for refreshed_state in &mut refreshed.states {
                                let is_write_only_default = refreshed_state.primary_color.is_none()
                                    && refreshed_state.brightness.is_none()
                                    && refreshed_state.speed.is_none();
                                if is_write_only_default
                                    && let Some(opt_state) = optimistic
                                        .states
                                        .iter()
                                        .find(|s| s.index == refreshed_state.index)
                                {
                                    *refreshed_state = opt_state.clone();
                                }
                            }
                            refreshed.enabled = refreshed.states.iter().any(|s| s.enabled);
                        }
                        *inspection = InspectionState::Loaded(next_inspection);
                        if !skip_unsaved {
                            edit.has_unsaved_onboard_changes = true;
                        }
                        edit.feedback = if notes.is_empty() {
                            None
                        } else {
                            Some(ActionFeedback {
                                kind: ActionFeedbackKind::Info,
                                messages: notes,
                            })
                        };
                    }
                    Err(ApplyError::CommitFailed(err)) => {
                        if let Some(prev) = previous {
                            *inspection = InspectionState::Loaded(prev);
                        }
                        edit.feedback = Some(ActionFeedback {
                            kind: ActionFeedbackKind::Error,
                            messages: vec![err],
                        });
                    }
                    Err(ApplyError::RefreshFailed { message, notes }) => {
                        let has_onboard_profiles = matches!(
                            inspection,
                            InspectionState::Loaded(data)
                                if data.capabilities.iter().any(|cap| matches!(
                                    cap,
                                    DeviceCapability::OnboardProfiles { .. }
                                ))
                        );
                        edit.has_unsaved_onboard_changes = true;
                        let mut messages = vec![message];
                        messages.extend(notes.into_iter().filter(|note| {
                            !has_onboard_profiles
                                || (note != ONBOARD_RUNTIME_NOTE && note != ONBOARD_BUTTON_NOTE)
                        }));
                        edit.feedback = Some(ActionFeedback {
                            kind: ActionFeedbackKind::Info,
                            messages,
                        });
                    }
                }
                let pending_reload = if edit.pending_button_reload {
                    edit.pending_button_reload = false;
                    if let ActiveScreen::MouseDetail {
                        device_id: active_id,
                        request_id: active_req_id,
                        edit,
                        ..
                    } = &mut self.screen
                    {
                        edit.buttons_state = ButtonsLoadState::Loading;
                        Some(PendingTask::LoadButtons {
                            device_id: active_id.clone(),
                            request_id: *active_req_id,
                        })
                    } else {
                        None
                    }
                } else {
                    None
                };
                (true, pending_reload)
            }
            Message::RequestSaveToOnboard => {
                let ActiveScreen::MouseDetail {
                    inspection: InspectionState::Loaded(data),
                    edit,
                    ..
                } = &mut self.screen
                else {
                    return (false, None);
                };
                let supports_onboard = data
                    .capabilities
                    .iter()
                    .any(|cap| matches!(cap, DeviceCapability::OnboardProfiles { .. }))
                    && data.telemetry.profile.is_some();
                if !supports_onboard
                    || edit.is_applying
                    || edit.is_saving_onboard
                    || edit.confirming_onboard_save
                {
                    return (false, None);
                }
                let default_slot = data
                    .telemetry
                    .profile
                    .as_ref()
                    .and_then(|p| p.active_slot)
                    .filter(|&s| s > 0)
                    .unwrap_or(1);
                edit.selected_onboard_slot = Some(default_slot);
                edit.onboard_status = None;
                edit.confirming_onboard_save = true;
                (true, None)
            }
            Message::SelectOnboardSlot(slot) => {
                let ActiveScreen::MouseDetail {
                    inspection: InspectionState::Loaded(data),
                    edit,
                    ..
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if !edit.confirming_onboard_save || slot == 0 {
                    return (false, None);
                }
                let max_slots = data
                    .capabilities
                    .iter()
                    .find_map(|cap| match cap {
                        DeviceCapability::OnboardProfiles { slot_count } => *slot_count,
                        _ => None,
                    })
                    .unwrap_or(1);
                if slot > max_slots {
                    return (false, None);
                }
                edit.selected_onboard_slot = Some(slot);
                (true, None)
            }
            Message::CancelSaveToOnboard => {
                let ActiveScreen::MouseDetail { edit, .. } = &mut self.screen else {
                    return (false, None);
                };
                if !edit.confirming_onboard_save {
                    return (false, None);
                }
                edit.confirming_onboard_save = false;
                edit.selected_onboard_slot = None;
                (true, None)
            }
            Message::ConfirmSaveToOnboard => {
                let ActiveScreen::MouseDetail {
                    device_id,
                    request_id,
                    inspection: InspectionState::Loaded(data),
                    edit,
                } = &mut self.screen
                else {
                    return (false, None);
                };
                let supports_onboard = data
                    .capabilities
                    .iter()
                    .any(|cap| matches!(cap, DeviceCapability::OnboardProfiles { .. }))
                    && data.telemetry.profile.is_some();
                if !supports_onboard
                    || !edit.confirming_onboard_save
                    || edit.is_applying
                    || edit.is_saving_onboard
                {
                    return (false, None);
                }
                let target_slot = edit
                    .selected_onboard_slot
                    .filter(|&s| s > 0)
                    .or_else(|| {
                        data.telemetry
                            .profile
                            .as_ref()
                            .and_then(|p| p.active_slot)
                            .filter(|&s| s > 0)
                    })
                    .or(Some(1));
                let active_slot = data.telemetry.profile.as_ref().and_then(|p| p.active_slot);
                let dpi_stages = if target_slot.is_some()
                    && target_slot != active_slot
                    && !edit.dpi_stages_dirty
                {
                    None
                } else {
                    edit.dpi_stages_draft.clone()
                };
                self.next_inspection_request_id = self.next_inspection_request_id.wrapping_add(1);
                let next_req_id = self.next_inspection_request_id;
                *request_id = next_req_id;
                edit.confirming_onboard_save = false;
                edit.is_saving_onboard = true;
                edit.onboard_status = None;
                edit.feedback = None;
                (
                    true,
                    Some(PendingTask::SaveToOnboard {
                        device_id: device_id.clone(),
                        request_id: next_req_id,
                        slot: target_slot,
                        dpi_stages,
                    }),
                )
            }
            Message::SaveToOnboardFinished {
                device_id,
                request_id,
                result,
            } => {
                let ActiveScreen::MouseDetail {
                    device_id: active_id,
                    request_id: active_req_id,
                    edit,
                    ..
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if *active_id != device_id || *active_req_id != request_id {
                    return (false, None);
                }
                edit.is_saving_onboard = false;
                edit.selected_onboard_slot = None;
                match result {
                    Ok(outcome) => {
                        self.next_inspection_request_id =
                            self.next_inspection_request_id.wrapping_add(1);
                        *active_req_id = self.next_inspection_request_id;
                        edit.dpi_stages_dirty = false;
                        edit.has_unsaved_onboard_changes = false;
                        edit.onboard_status = Some(format!("Saved to Profile {}", outcome.slot));
                        edit.feedback = None;
                    }
                    Err(err) => {
                        edit.onboard_status = None;
                        edit.feedback = Some(ActionFeedback {
                            kind: ActionFeedbackKind::Error,
                            messages: vec![err],
                        });
                    }
                }
                (true, None)
            }
            Message::DeviceEventReceived { device_id, event } => {
                let ActiveScreen::MouseDetail {
                    device_id: active_id,
                    inspection: InspectionState::Loaded(data),
                    edit,
                    ..
                } = &mut self.screen
                else {
                    return (false, None);
                };
                if *active_id != device_id {
                    return (false, None);
                }
                match event {
                    DeviceEvent::DpiStageChanged { slot_index } => {
                        let idx = usize::from(slot_index);
                        let slot_dpi = {
                            let stages = edit.dpi_stages_draft.as_ref().or_else(|| {
                                data.telemetry.dpi.as_ref().and_then(|d| d.stages.as_ref())
                            });
                            let Some(stages) = stages else {
                                return (false, None);
                            };
                            if idx >= stages.slots.len() {
                                return (false, None);
                            }
                            stages.slots.get(idx).copied().flatten()
                        };
                        let mut changed = edit.selected_dpi_slot != idx;
                        edit.selected_dpi_slot = idx;
                        if edit.dpi_draft.is_none()
                            && let Some(new_dpi) = slot_dpi
                            && let Some(dpi) = data.telemetry.dpi.as_mut()
                            && dpi.current != new_dpi
                        {
                            dpi.current = new_dpi;
                            changed = true;
                        }
                        (changed, None)
                    }
                }
            }
            Message::CopyFeedback(_) => (false, None),
            Message::DismissFeedback => {
                let ActiveScreen::MouseDetail { edit, .. } = &mut self.screen else {
                    return (false, None);
                };
                if edit.feedback.is_none() {
                    return (false, None);
                }
                edit.feedback = None;
                (true, None)
            }
        }
    }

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

#[cfg(target_os = "linux")]
#[allow(clippy::ptr_arg)] // Required by `iced::Subscription::run_with::<String, _>`.
fn device_events_stream(device_id: &String) -> impl iced::futures::Stream<Item = Message> + use<> {
    let device_id = device_id.clone();
    iced::stream::channel(
        16,
        move |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
            let direct = std::env::var("HIDRA_DIRECT").ok().is_some_and(|raw| {
                matches!(
                    raw.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes"
                )
            });
            if direct {
                return;
            }
            let socket_path = std::env::var("HIDRA_SOCKET")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| hidra_ipc::DEFAULT_SOCKET_PATH.to_string());

            struct StopOnDrop(std::sync::Arc<std::sync::atomic::AtomicBool>);
            impl Drop for StopOnDrop {
                fn drop(&mut self) {
                    self.0.store(true, std::sync::atomic::Ordering::Release);
                }
            }

            let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
            let _stop_guard = StopOnDrop(std::sync::Arc::clone(&stop));
            let target = device_id.clone();

            // Use a detached OS thread instead of `tokio::task::spawn_blocking` so shutting down
            // the iced/tokio runtime on window close never hangs waiting for a blocking socket read.
            let _ = std::thread::Builder::new()
                .name("hidra-ui-events".to_string())
                .spawn(move || {
                    let client =
                        hidra_ipc::UnixSocketClient::new(std::path::PathBuf::from(socket_path));
                    let Ok(mut stream) = client.subscribe_events(&target) else {
                        return;
                    };
                    while !stop.load(std::sync::atomic::Ordering::Acquire) {
                        match stream.read_event_timeout(std::time::Duration::from_millis(250)) {
                            Ok(Some(event)) => {
                                if output
                                    .try_send(Message::DeviceEventReceived {
                                        device_id: target.clone(),
                                        event,
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                            Ok(None) => continue,
                            Err(_) => break,
                        }
                    }
                });

            // Stay alive until iced cancels the subscription; dropping `_stop_guard` stops the thread.
            std::future::pending::<()>().await;
        },
    )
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

fn has_lighting_capability(data: &DeviceInspection) -> bool {
    data.capabilities
        .iter()
        .any(|cap| matches!(cap, DeviceCapability::Lighting))
        && data.telemetry.lighting.is_some()
}

fn target_lighting_zone_info(
    lighting: &LightingTelemetry,
    selected_zone: Option<u8>,
) -> Option<&LightingZoneInfo> {
    match selected_zone {
        Some(idx) => lighting.zones.iter().find(|z| z.index == idx),
        None => lighting.zones.first(),
    }
}

fn target_lighting_zone_state(
    lighting: &LightingTelemetry,
    selected_zone: Option<u8>,
) -> Option<&LightingZoneState> {
    match selected_zone {
        Some(idx) => lighting.states.iter().find(|s| s.index == idx),
        None => lighting.states.first(),
    }
}

fn build_active_lighting_change(
    zone_index: Option<u8>,
    current: Option<&LightingZoneState>,
    effect_override: Option<LightingEffect>,
    primary_override: Option<RgbColor>,
    secondary_override: Option<RgbColor>,
    brightness_override: Option<u8>,
    speed_override: Option<u8>,
) -> ConfigChange {
    let effect = effect_override
        .or_else(|| current.map(|s| s.effect))
        .filter(|&e| e != LightingEffect::Off)
        .unwrap_or(LightingEffect::Static);
    let primary_color = primary_override
        .or_else(|| current.and_then(|s| s.primary_color))
        .or(Some(RgbColor {
            r: 0x10,
            g: 0xB9,
            b: 0x81,
        }));
    let secondary_color = secondary_override.or_else(|| current.and_then(|s| s.secondary_color));
    let brightness = Some(
        brightness_override
            .or_else(|| current.and_then(|s| s.brightness))
            .unwrap_or(80)
            .clamp(5, 100),
    );
    let speed = Some(
        speed_override
            .or_else(|| current.and_then(|s| s.speed))
            .unwrap_or(50)
            .clamp(10, 100),
    );
    ConfigChange::SetLighting {
        zone_index,
        enabled: true,
        effect,
        primary_color,
        secondary_color,
        brightness,
        speed,
    }
}

fn apply_optimistic_change(data: &mut DeviceInspection, change: &ConfigChange) {
    match change {
        ConfigChange::SetDpi { dpi } => {
            if let Some(telemetry) = &mut data.telemetry.dpi {
                telemetry.current = *dpi;
            }
        }
        ConfigChange::SetPollingRate { hz } => {
            data.telemetry.polling_rate_hz = Some(*hz);
        }
        ConfigChange::SetProfileMode { mode } => {
            if let Some(profile) = &mut data.telemetry.profile {
                profile.mode = Some(*mode);
            }
        }
        ConfigChange::SetLighting {
            zone_index,
            enabled,
            effect,
            primary_color,
            secondary_color,
            brightness,
            speed,
        } => {
            if let Some(lighting) = &mut data.telemetry.lighting {
                for state in &mut lighting.states {
                    if zone_index.is_none_or(|idx| state.index == idx) {
                        state.enabled = *enabled;
                        state.effect = *effect;
                        if primary_color.is_some() {
                            state.primary_color = *primary_color;
                        }
                        if secondary_color.is_some() {
                            state.secondary_color = *secondary_color;
                        }
                        if brightness.is_some() {
                            state.brightness = *brightness;
                        }
                        if speed.is_some() {
                            state.speed = *speed;
                        }
                    }
                }
                lighting.enabled = lighting.states.iter().any(|s| s.enabled);
            }
        }
        ConfigChange::SetLightingSleepOnIdle { enabled } => {
            if let Some(lighting) = &mut data.telemetry.lighting {
                lighting.sleep_on_idle_enabled = Some(*enabled);
            }
        }
        _ => {}
    }
}

fn apply_change_via_service(
    service: &dyn HidraService,
    backup_store: &dyn BackupStore,
    device_id: &str,
    change: &ConfigChange,
) -> Result<ApplyResult, ApplyError> {
    let report = hidra_ipc::commit_device_changes(
        service,
        backup_store,
        device_id,
        std::slice::from_ref(change),
    )
    .map_err(|err| ApplyError::CommitFailed(err.to_string()))?;
    let inspection =
        service
            .inspect(&report.device_id)
            .map_err(|err| ApplyError::RefreshFailed {
                message: format!("Change applied, but failed to refresh device telemetry: {err}"),
                notes: report.notes.clone(),
            })?;
    Ok(ApplyResult {
        inspection: Box::new(inspection),
        notes: report.notes,
    })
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

fn apply_set_lighting_to_telemetry(
    lighting: &mut hidra_core::capabilities::LightingTelemetry,
    change: &ConfigChange,
) {
    let ConfigChange::SetLighting {
        zone_index,
        enabled,
        effect,
        primary_color,
        secondary_color,
        brightness,
        speed,
    } = change
    else {
        return;
    };
    for state in &mut lighting.states {
        if let Some(target_idx) = *zone_index
            && state.index != target_idx
        {
            continue;
        }
        state.enabled = *enabled;
        state.effect = if *enabled {
            *effect
        } else {
            hidra_core::capabilities::LightingEffect::Off
        };
        if primary_color.is_some() {
            state.primary_color = *primary_color;
        }
        if secondary_color.is_some() {
            state.secondary_color = *secondary_color;
        }
        if brightness.is_some() {
            state.brightness = *brightness;
        }
        if speed.is_some() {
            state.speed = *speed;
        }
    }
    lighting.enabled = lighting.states.iter().any(|s| s.enabled);
}

fn persist_last_lighting(
    device_id: &str,
    change: &ConfigChange,
    base_lighting: Option<&hidra_core::capabilities::LightingTelemetry>,
) {
    let ConfigChange::SetLighting { enabled, .. } = change else {
        return;
    };
    let Ok(store) = FsDeviceConfigStore::open_default() else {
        return;
    };
    let Ok(Some(mut cfg)) = store.load() else {
        return;
    };
    let Some(entry) = cfg.devices.get_mut(device_id) else {
        return;
    };
    let mut lighting = entry
        .last_lighting
        .clone()
        .or_else(|| base_lighting.cloned())
        .unwrap_or(hidra_core::capabilities::LightingTelemetry {
            enabled: *enabled,
            zones: Vec::new(),
            states: Vec::new(),
            sleep_on_idle_supported: false,
            sleep_on_idle_enabled: None,
            onboard_supported: false,
        });
    if lighting.states.is_empty()
        && let Some(base) = base_lighting
    {
        lighting.zones = base.zones.clone();
        lighting.states = base.states.clone();
    }
    apply_set_lighting_to_telemetry(&mut lighting, change);
    entry.last_lighting = Some(lighting);
    let _ = store.save(&cfg);
}

fn restore_saved_lighting_once(
    service: &dyn HidraService,
    device_id: &str,
    inspection: &mut hidra_core::capabilities::DeviceInspection,
) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};

    static RESTORED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let restored = RESTORED.get_or_init(|| Mutex::new(HashSet::new()));
    let should_restore = restored
        .lock()
        .map(|mut set| set.insert(device_id.to_owned()))
        .unwrap_or(false);
    if !should_restore {
        return;
    }

    if !inspection
        .capabilities
        .contains(&DeviceCapability::Lighting)
    {
        return;
    }
    let Some(refreshed_lighting) = inspection.telemetry.lighting.as_mut() else {
        return;
    };
    let is_write_only = refreshed_lighting
        .states
        .iter()
        .all(|s| s.primary_color.is_none() && s.brightness.is_none() && s.speed.is_none());
    if !is_write_only {
        return;
    }

    let Ok(store) = FsDeviceConfigStore::open_default() else {
        return;
    };
    let Ok(Some(cfg)) = store.load() else {
        return;
    };
    let Some(saved) = cfg
        .devices
        .get(device_id)
        .and_then(|e| e.last_lighting.as_ref())
    else {
        return;
    };
    if saved.states.is_empty() {
        return;
    }

    let changes: Vec<ConfigChange> = saved
        .states
        .iter()
        .map(|s| ConfigChange::SetLighting {
            zone_index: Some(s.index),
            enabled: s.enabled,
            effect: s.effect,
            primary_color: s.primary_color,
            secondary_color: s.secondary_color,
            brightness: s.brightness,
            speed: s.speed,
        })
        .collect();

    if let Ok(backup_store) = FsBackupStore::open_default()
        && hidra_ipc::commit_device_changes(service, &backup_store, device_id, &changes).is_ok()
    {
        for refreshed_state in &mut refreshed_lighting.states {
            if let Some(saved_state) = saved
                .states
                .iter()
                .find(|s| s.index == refreshed_state.index)
            {
                *refreshed_state = saved_state.clone();
            }
        }
        refreshed_lighting.enabled = refreshed_lighting.states.iter().any(|s| s.enabled);
    }
}

async fn run_inspection(device_id: String, request_id: u64, restore_lighting: bool) -> Message {
    let target = device_id.clone();
    let result = match tokio::task::spawn_blocking(move || {
        let service = hidra_ipc::resolve_service(false).map_err(|err| err.to_string())?;
        let mut inspection = inspect_via_service(service.as_ref(), &target)?;
        if restore_lighting {
            restore_saved_lighting_once(service.as_ref(), &target, &mut inspection);
        }
        Ok(Box::new(inspection))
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

fn has_button_mapping_capability(inspection: &DeviceInspection) -> bool {
    inspection
        .capabilities
        .iter()
        .any(|cap| matches!(cap, DeviceCapability::ButtonMapping))
}

/// Computes `RemapButton` / `ResetButton` changes needed to bring `live` buttons in sync
/// with locally saved `last_buttons`, skipping unknown or non-remappable CIDs.
pub(crate) fn compute_button_reapply_changes(
    saved: &[ButtonMappingState],
    live: &[ButtonInfo],
) -> Vec<ConfigChange> {
    let mut changes = Vec::new();
    for entry in saved {
        let Some(current) = live.iter().find(|b| b.cid == entry.cid && b.remappable) else {
            continue;
        };
        if current.remapped_to == entry.remapped_to {
            continue;
        }
        match entry.remapped_to {
            Some(target_cid) => {
                if live.iter().any(|b| b.cid == target_cid) {
                    changes.push(ConfigChange::RemapButton {
                        source_cid: entry.cid,
                        target_cid,
                    });
                }
            }
            None => changes.push(ConfigChange::ResetButton {
                source_cid: entry.cid,
            }),
        }
    }
    changes
}

fn persist_last_buttons(device_id: &str, buttons: &[ButtonInfo]) {
    let Ok(store) = FsDeviceConfigStore::open_default() else {
        return;
    };
    let Ok(Some(mut cfg)) = store.load() else {
        return;
    };
    let Some(entry) = cfg.devices.get_mut(device_id) else {
        return;
    };
    entry.last_buttons = Some(
        buttons
            .iter()
            .filter(|b| b.remappable)
            .map(|b| ButtonMappingState {
                cid: b.cid,
                reporting_flags: b.reporting_flags,
                remapped_to: b.remapped_to,
            })
            .collect(),
    );
    let _ = store.save(&cfg);
}

fn restore_saved_buttons_once(
    service: &dyn HidraService,
    device_id: &str,
    live_buttons: &mut Vec<ButtonInfo>,
) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};

    static RESTORED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let restored = RESTORED.get_or_init(|| Mutex::new(HashSet::new()));
    let should_restore = restored
        .lock()
        .map(|mut set| set.insert(device_id.to_owned()))
        .unwrap_or(false);
    if !should_restore {
        return;
    }

    let Ok(store) = FsDeviceConfigStore::open_default() else {
        return;
    };
    let Ok(Some(cfg)) = store.load() else {
        return;
    };
    let Some(saved) = cfg
        .devices
        .get(device_id)
        .and_then(|e| e.last_buttons.as_deref())
    else {
        return;
    };

    let changes = compute_button_reapply_changes(saved, live_buttons);
    if changes.is_empty() {
        return;
    }

    if let Ok(backup_store) = FsBackupStore::open_default()
        && hidra_ipc::commit_device_changes(service, &backup_store, device_id, &changes).is_ok()
        && let Ok(refreshed) = service.list_buttons(device_id)
    {
        *live_buttons = refreshed.buttons;
    }
}

async fn run_load_buttons(device_id: String, request_id: u64) -> Message {
    let target = device_id.clone();
    let result = match tokio::task::spawn_blocking(move || {
        let service = hidra_ipc::resolve_service(false).map_err(|err| err.to_string())?;
        let mut buttons = service
            .list_buttons(&target)
            .map_err(|err| err.to_string())?
            .buttons;
        restore_saved_buttons_once(service.as_ref(), &target, &mut buttons);
        Ok(buttons)
    })
    .await
    {
        Ok(result) => result,
        Err(join_err) => Err(format!("Button list task failed: {join_err}")),
    };
    Message::ButtonsLoaded {
        device_id,
        request_id,
        result,
    }
}

async fn run_apply_change(device_id: String, request_id: u64, change: ConfigChange) -> Message {
    let target = device_id.clone();
    let result = match tokio::task::spawn_blocking(move || {
        let service = hidra_ipc::resolve_service(false)
            .map_err(|err| ApplyError::CommitFailed(err.to_string()))?;
        let backup_store = FsBackupStore::open_default()
            .map_err(|err| ApplyError::CommitFailed(err.to_string()))?;
        let res = apply_change_via_service(service.as_ref(), &backup_store, &target, &change)?;
        persist_last_lighting(&target, &change, res.inspection.telemetry.lighting.as_ref());
        if matches!(
            change,
            ConfigChange::RemapButton { .. } | ConfigChange::ResetButton { .. }
        ) && let Ok(report) = service.list_buttons(&target)
        {
            persist_last_buttons(&target, &report.buttons);
        }
        Ok(res)
    })
    .await
    {
        Ok(result) => result,
        Err(join_err) => Err(ApplyError::CommitFailed(format!(
            "Apply task failed: {join_err}"
        ))),
    };
    Message::ApplyChangeFinished {
        device_id,
        request_id,
        result,
    }
}

fn resolve_selected_dpi_slot(stages: &DpiStageConfig, current_dpi: Option<u16>) -> usize {
    let default_idx = usize::from(stages.default_index);
    let fallback = if default_idx < stages.slots.len() {
        default_idx
    } else {
        0
    };
    let Some(target) = current_dpi else {
        return fallback;
    };
    if stages.slots.get(fallback).copied().flatten() == Some(target) {
        return fallback;
    }
    if let Some(switched_idx) = stages.switched_index.map(usize::from)
        && stages.slots.get(switched_idx).copied().flatten() == Some(target)
    {
        return switched_idx;
    }
    stages
        .slots
        .iter()
        .position(|&slot| slot == Some(target))
        .unwrap_or(fallback)
}

fn default_enabled_slot_dpi(data: &DeviceInspection, stages: &DpiStageConfig) -> u16 {
    let base = data
        .telemetry
        .dpi
        .as_ref()
        .and_then(|d| d.default.or(Some(d.current)))
        .or_else(|| stages.slots.iter().flatten().copied().next())
        .unwrap_or(800);
    if let Some((min, max, step, presets)) = data.capabilities.iter().find_map(|cap| match cap {
        DeviceCapability::Dpi {
            min,
            max,
            step,
            presets,
        } => Some((*min, *max, *step, presets.as_slice())),
        _ => None,
    }) {
        if !presets.is_empty() {
            return presets
                .iter()
                .copied()
                .min_by_key(|&p| p.abs_diff(base))
                .unwrap_or(base);
        }
        let lo = min.unwrap_or(base);
        let hi = max.unwrap_or(base).max(lo);
        let clamped = base.clamp(lo, hi);
        if let Some(st) = step.filter(|&s| s > 0) {
            let offset = clamped.saturating_sub(lo);
            let aligned = lo.saturating_add((offset / st) * st);
            return aligned.clamp(lo, hi);
        }
        return clamped;
    }
    base
}

fn save_to_onboard_via_service(
    service: &dyn HidraService,
    device_id: &str,
    slot: Option<u8>,
    dpi_stages: Option<&DpiStageConfig>,
) -> Result<OnboardSavedOutcome, String> {
    service
        .save_to_onboard(device_id, slot, dpi_stages)
        .map_err(|err| err.to_string())
}

async fn run_save_to_onboard(
    device_id: String,
    request_id: u64,
    slot: Option<u8>,
    dpi_stages: Option<DpiStageConfig>,
) -> Message {
    let target = device_id.clone();
    let result = match tokio::task::spawn_blocking(move || {
        let service = hidra_ipc::resolve_service(false).map_err(|err| err.to_string())?;
        save_to_onboard_via_service(service.as_ref(), &target, slot, dpi_stages.as_ref())
    })
    .await
    {
        Ok(result) => result,
        Err(join_err) => Err(format!("Save to onboard task failed: {join_err}")),
    };
    Message::SaveToOnboardFinished {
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

    #[test]
    fn test_initial_state_starts_dark_loading_and_refreshing() {
        let state = AppState::initial_state();
        assert_eq!(state.theme, ThemeMode::Dark);
        assert_eq!(state.window_width, INITIAL_WINDOW_WIDTH);
        assert!(!state.unsupported_expanded);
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
    fn test_toggle_unsupported_section() {
        let mut state = AppState::initial_state();
        assert!(!state.unsupported_expanded);
        assert!(state.apply_message(Message::ToggleUnsupportedSection));
        assert!(state.unsupported_expanded);
        assert!(state.apply_message(Message::ToggleUnsupportedSection));
        assert!(!state.unsupported_expanded);
    }

    #[test]
    fn test_select_device_routes_editable_mouse_to_detail_and_others_to_inspect() {
        let mut mouse = sample_hid("m1", "Logi", "Mouse", Some(DeviceType::Mouse), None);
        mouse.configurable = true;
        let kb = sample_hid("k1", "Acme", "KB", Some(DeviceType::Keyboard), None);
        let recv = sample_hid("u1", "Acme", "Recv", Some(DeviceType::Receiver), None);
        let pad = sample_non_hid("p1", "Acme", "Pad", Some(DeviceType::Gamepad));

        let mut state = AppState::initial_state();
        state.apply_message(Message::DiscoveryFinished(Ok(DiscoveryResult {
            hid: vec![mouse, kb, recv],
            non_hid: vec![pad],
        })));

        assert!(state.apply_message(Message::SelectDevice("m1".to_owned())));
        assert!(matches!(
            &state.screen,
            ActiveScreen::MouseDetail { device_id, .. } if device_id == "m1"
        ));

        for id in ["k1", "p1", "u1"] {
            assert!(state.apply_message(Message::SelectDevice(id.to_owned())));
            assert!(matches!(
                &state.screen,
                ActiveScreen::DeviceInspect {
                    device_id,
                    inspection: InspectionState::Loading,
                    ..
                } if device_id == id
            ));
        }
    }

    #[test]
    fn test_device_inspect_ignores_stale_inspection_response() {
        let kb = sample_hid("k1", "Acme", "KB", Some(DeviceType::Keyboard), None);
        let mut state = AppState::initial_state();
        state.apply_message(Message::DiscoveryFinished(Ok(DiscoveryResult {
            hid: vec![kb.clone()],
            non_hid: vec![],
        })));

        assert!(state.apply_message(Message::SelectDevice("k1".to_owned())));
        assert!(state.is_inspecting());
        let ActiveScreen::DeviceInspect { request_id, .. } = state.screen else {
            panic!("expected DeviceInspect");
        };

        let sample_inspection = || {
            Box::new(DeviceInspection {
                device: hidra_core::capabilities::InspectedDevice::Hid(kb.clone()),
                capabilities: vec![],
                telemetry: hidra_core::capabilities::DeviceTelemetry::default(),
                warnings: vec![],
            })
        };

        assert!(!state.apply_message(Message::InspectionFinished {
            device_id: "other".to_owned(),
            request_id,
            result: Ok(sample_inspection()),
        }));
        assert!(!state.apply_message(Message::InspectionFinished {
            device_id: "k1".to_owned(),
            request_id: request_id + 1,
            result: Ok(sample_inspection()),
        }));
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "k1".to_owned(),
            request_id,
            result: Ok(sample_inspection()),
        }));
        assert!(matches!(
            &state.screen,
            ActiveScreen::DeviceInspect {
                inspection: InspectionState::Loaded(_),
                ..
            }
        ));
    }

    #[test]
    fn test_device_inspect_refresh_restarts_inspection() {
        let kb = sample_hid("k1", "Acme", "KB", Some(DeviceType::Keyboard), None);
        let mut state = AppState::initial_state();
        state.apply_message(Message::DiscoveryFinished(Ok(DiscoveryResult {
            hid: vec![kb.clone()],
            non_hid: vec![],
        })));
        assert!(state.apply_message(Message::SelectDevice("k1".to_owned())));
        assert!(state.is_inspecting());
        let ActiveScreen::DeviceInspect {
            request_id: req1, ..
        } = state.screen
        else {
            panic!("expected DeviceInspect");
        };
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "k1".to_owned(),
            request_id: req1,
            result: Ok(Box::new(DeviceInspection {
                device: hidra_core::capabilities::InspectedDevice::Hid(kb),
                capabilities: vec![],
                telemetry: hidra_core::capabilities::DeviceTelemetry::default(),
                warnings: vec![],
            })),
        }));

        assert!(state.apply_message(Message::RefreshRequested));
        assert!(matches!(
            &state.screen,
            ActiveScreen::DeviceInspect {
                device_id,
                request_id,
                inspection: InspectionState::Loading,
            } if device_id == "k1" && *request_id > req1
        ));
    }

    #[test]
    fn test_new_update_and_subscription_wire_cleanly() {
        let (mut state, _startup_task) = AppState::new();
        assert!(state.is_refreshing);

        let _ignored_refresh = state.update(Message::RefreshRequested);
        assert!(state.is_refreshing);

        let initial_theme = state.theme;
        assert!(state.apply_message(Message::ToggleTheme));
        assert_eq!(state.theme, initial_theme.toggle());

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
                        configurable: true,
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
                        configurable: false,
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
                edit: DetailEditState::default(),
            }
        );
        assert!(state.is_inspecting());
    }

    #[test]
    fn test_select_unknown_device_is_noop_and_non_mouse_opens_inspect() {
        let mut state = loaded_state_with_mice();

        assert!(!state.apply_message(Message::SelectDevice("unknown:99".into())));
        assert_eq!(state.screen, ActiveScreen::Home);

        for target in ["kbd:1", "pad:1", "raw:1"] {
            assert!(state.apply_message(Message::SelectDevice(target.into())));
            assert!(matches!(
                &state.screen,
                ActiveScreen::DeviceInspect {
                    device_id,
                    inspection: InspectionState::Loading,
                    ..
                } if device_id == target
            ));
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
                edit: DetailEditState::default(),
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
                edit: DetailEditState::default(),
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
                edit: DetailEditState::default(),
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
                last_lighting: None,
                last_buttons: None,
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
        inspection
            .capabilities
            .push(DeviceCapability::OnboardProfiles {
                slot_count: Some(2),
            });
        inspection.telemetry.profile = Some(hidra_core::capabilities::ProfileSummary {
            active_slot: Some(1),
            name: Some("Default".to_owned()),
            mode: Some(ProfileMode::Onboard),
        });
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 1,
            result: Ok(Box::new(inspection)),
        }));
        state
    }

    #[test]
    fn test_dpi_slider_changed_and_released_noop_when_unchanged() {
        let mut state = loaded_detail_state();

        // Releasing with no draft is a no-op
        let (released_none, pending_none) = state.apply_message_inner(Message::DpiSliderReleased);
        assert!(!released_none);
        assert!(pending_none.is_none());
        assert!(!state.is_applying());

        let (changed, pending) = state.apply_message_inner(Message::DpiSliderChanged(1600));
        assert!(changed);
        assert!(pending.is_none());

        let (released, pending) = state.apply_message_inner(Message::DpiSliderReleased);
        assert!(released);
        assert!(pending.is_none());
        assert!(!state.is_applying());
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert_eq!(edit.dpi_draft, None);
        } else {
            panic!("expected MouseDetail screen");
        }
    }

    #[test]
    fn test_dpi_slider_released_with_new_value_sets_applying_and_clears_draft() {
        let mut state = loaded_detail_state();
        assert!(state.apply_message(Message::DpiSliderChanged(2400)));

        let (released, pending) = state.apply_message_inner(Message::DpiSliderReleased);
        assert!(released);
        assert_eq!(
            pending,
            Some(PendingTask::ApplyChange {
                device_id: "mouse:1".to_owned(),
                request_id: 2,
                change: ConfigChange::SetDpi { dpi: 2400 },
            })
        );
        assert!(state.is_applying());
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert_eq!(edit.dpi_draft, None);
        } else {
            panic!("expected MouseDetail screen");
        }
    }

    #[test]
    fn test_set_dpi_polling_and_profile_mode_ignore_active_or_busy() {
        let mut state = loaded_detail_state();

        // Already active values are no-ops
        assert!(!state.apply_message(Message::SetDpi(1600)));
        assert!(!state.apply_message(Message::SetPollingRate(1000)));
        assert!(!state.apply_message(Message::SetProfileMode(ProfileMode::Onboard)));
        assert!(!state.apply_message(Message::SetProfileMode(ProfileMode::Unknown(9))));

        // Valid change starts applying
        let (applied, pending) = state.apply_message_inner(Message::SetPollingRate(500));
        assert!(applied);
        assert_eq!(
            pending,
            Some(PendingTask::ApplyChange {
                device_id: "mouse:1".to_owned(),
                request_id: 2,
                change: ConfigChange::SetPollingRate { hz: 500 },
            })
        );
        assert!(state.is_applying());

        // Everything else is blocked while applying
        assert!(!state.apply_message(Message::SetDpi(800)));
        assert!(!state.apply_message(Message::SetPollingRate(125)));
        assert!(!state.apply_message(Message::SetProfileMode(ProfileMode::Host)));
        assert!(!state.apply_message(Message::DpiSliderChanged(800)));
        assert!(!state.apply_message(Message::DpiSliderReleased));
        assert!(!state.apply_message(Message::RefreshRequested));

        // Without OnboardProfiles capability, SetProfileMode is ignored even when idle
        let mut no_cap_state = loaded_state_with_mice();
        assert!(no_cap_state.apply_message(Message::SelectDevice("mouse:1".into())));
        let mut no_cap_insp = sample_inspection("mouse:1");
        no_cap_insp.telemetry.profile = Some(hidra_core::capabilities::ProfileSummary {
            active_slot: Some(1),
            name: None,
            mode: Some(ProfileMode::Onboard),
        });
        assert!(no_cap_state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 1,
            result: Ok(Box::new(no_cap_insp)),
        }));
        assert!(!no_cap_state.apply_message(Message::SetProfileMode(ProfileMode::Host)));
    }

    #[test]
    fn test_apply_change_finished_updates_inspection_and_surfaces_notes() {
        let mut state = loaded_detail_state();
        assert!(state.apply_message(Message::SetDpi(800)));

        let mut updated = sample_inspection("mouse:1");
        updated
            .capabilities
            .push(DeviceCapability::OnboardProfiles {
                slot_count: Some(2),
            });
        updated.telemetry.dpi = Some(hidra_core::capabilities::DpiTelemetry {
            current: 800,
            default: Some(800),
            stages: None,
        });
        assert!(state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Ok(ApplyResult {
                inspection: Box::new(updated.clone()),
                notes: vec!["Onboard mode note".to_owned()],
            }),
        }));

        assert!(!state.is_applying());
        if let ActiveScreen::MouseDetail {
            inspection, edit, ..
        } = &state.screen
        {
            assert_eq!(inspection, &InspectionState::Loaded(Box::new(updated)));
            assert_eq!(
                edit.feedback,
                Some(ActionFeedback {
                    kind: ActionFeedbackKind::Info,
                    messages: vec!["Onboard mode note".to_owned()],
                })
            );
        } else {
            panic!("expected MouseDetail screen");
        }

        // Empty notes clears feedback
        assert!(state.apply_message(Message::SetProfileMode(ProfileMode::Host)));
        assert!(state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 3,
            result: Ok(ApplyResult {
                inspection: Box::new(sample_inspection("mouse:1")),
                notes: vec![],
            }),
        }));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert_eq!(edit.feedback, None);
        }
    }

    #[test]
    fn test_apply_change_finished_error_keeps_previous_inspection_and_shows_error() {
        let mut state = loaded_detail_state();
        let previous = match &state.screen {
            ActiveScreen::MouseDetail { inspection, .. } => inspection.clone(),
            _ => unreachable!(),
        };
        assert!(state.apply_message(Message::SetDpi(800)));

        assert!(state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Err(ApplyError::CommitFailed("write failed".to_owned())),
        }));

        assert!(!state.is_applying());
        if let ActiveScreen::MouseDetail {
            inspection, edit, ..
        } = &state.screen
        {
            assert_eq!(inspection, &previous);
            assert_eq!(
                edit.feedback,
                Some(ActionFeedback {
                    kind: ActionFeedbackKind::Error,
                    messages: vec!["write failed".to_owned()],
                })
            );
        } else {
            panic!("expected MouseDetail screen");
        }

        assert!(state.apply_message(Message::DismissFeedback));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert_eq!(edit.feedback, None);
        }
    }

    #[test]
    fn test_stale_apply_change_finished_ignored_after_device_switch_or_home() {
        let mut state = loaded_detail_state();
        assert!(state.apply_message(Message::SetDpi(800)));

        // Switch to mouse:2 while mouse:1 is applying
        assert!(state.apply_message(Message::SelectDevice("mouse:2".into())));
        assert!(!state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Ok(ApplyResult {
                inspection: Box::new(sample_inspection("mouse:1")),
                notes: vec!["stale".to_owned()],
            }),
        }));
        assert_eq!(
            state.screen,
            ActiveScreen::MouseDetail {
                device_id: "mouse:2".to_owned(),
                request_id: 3,
                inspection: InspectionState::Loading,
                edit: DetailEditState::default(),
            }
        );

        assert!(state.apply_message(Message::NavigateHome));
        assert!(!state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:2".to_owned(),
            request_id: 3,
            result: Err(ApplyError::CommitFailed("stale error".to_owned())),
        }));
        assert_eq!(state.screen, ActiveScreen::Home);
    }

    #[test]
    fn test_apply_via_service_commit_and_inspect_error_paths() {
        use hidra_core::backup::{
            DeviceSnapshot, MemoryBackupStore, SNAPSHOT_SCHEMA_VERSION, StructuredSnapshot,
        };
        use hidra_ipc::{ApplyChangesOutcome, DiscoverOutcome, HidraService, IpcError, PongInfo};

        struct ApplyMockService {
            inspect_result: Result<hidra_core::DeviceInspection, IpcError>,
        }

        impl HidraService for ApplyMockService {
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
                self.inspect_result.clone()
            }
            fn list_buttons(
                &self,
                _target: &str,
            ) -> Result<hidra_core::ButtonListReport, IpcError> {
                unimplemented!()
            }
            fn capture_snapshot(
                &self,
                target: &str,
                _validate_changes: Option<&[ConfigChange]>,
            ) -> Result<hidra_core::CapturedDeviceSnapshot, IpcError> {
                Ok(hidra_core::CapturedDeviceSnapshot {
                    device_id: target.to_owned(),
                    snapshot: DeviceSnapshot {
                        schema_version: SNAPSHOT_SCHEMA_VERSION,
                        device_id: target.to_owned(),
                        vendor_id: 0x046d,
                        product_id: 0xc547,
                        manufacturer: "Logitech".to_owned(),
                        model: "Test".to_owned(),
                        captured_at: "2026-12-28T17:00:00.000Z".to_owned(),
                        structured: StructuredSnapshot::default(),
                        vendor_blob: None,
                    },
                })
            }
            fn apply_changes(
                &self,
                target: &str,
                changes: &[ConfigChange],
            ) -> Result<ApplyChangesOutcome, IpcError> {
                Ok(ApplyChangesOutcome {
                    device_id: target.to_owned(),
                    applied_changes: changes.to_vec(),
                    notes: vec!["onboard note".to_owned()],
                })
            }
            fn restore_snapshot(
                &self,
                _target: &str,
                _snapshot: &DeviceSnapshot,
            ) -> Result<hidra_ipc::RestoreSnapshotOutcome, IpcError> {
                unimplemented!()
            }
        }

        let store = MemoryBackupStore::new();
        let expected = sample_inspection("mouse:1");
        let ok_service = ApplyMockService {
            inspect_result: Ok(expected.clone()),
        };
        let result = apply_change_via_service(
            &ok_service,
            &store,
            "mouse:1",
            &ConfigChange::SetDpi { dpi: 800 },
        )
        .expect("apply should succeed");
        assert_eq!(*result.inspection, expected);
        assert_eq!(result.notes, vec!["onboard note"]);
        assert_eq!(store.list("mouse:1").unwrap().len(), 1);

        let inspect_err_service = ApplyMockService {
            inspect_result: Err(IpcError::Protocol("inspect timeout".to_owned())),
        };
        let err = apply_change_via_service(
            &inspect_err_service,
            &store,
            "mouse:1",
            &ConfigChange::SetDpi { dpi: 800 },
        )
        .expect_err("follow-up inspect failure should return Err");
        match err {
            ApplyError::RefreshFailed { message, notes } => {
                assert!(
                    message.contains("Change applied, but failed to refresh device telemetry"),
                    "unexpected message: {message}"
                );
                assert!(
                    message.contains("inspect timeout"),
                    "unexpected message: {message}"
                );
                assert_eq!(notes, vec!["onboard note"]);
            }
            ApplyError::CommitFailed(msg) => panic!("expected RefreshFailed, got {msg}"),
        }
    }

    #[test]
    fn test_optimistic_update_applies_immediately_and_keeps_value_on_refresh_failure() {
        let mut state = loaded_detail_state();

        // DPI updates immediately on SetDpi
        assert!(state.apply_message(Message::SetDpi(800)));
        if let ActiveScreen::MouseDetail {
            inspection: InspectionState::Loaded(data),
            edit,
            ..
        } = &state.screen
        {
            assert_eq!(data.telemetry.dpi.as_ref().map(|d| d.current), Some(800));
            assert!(edit.previous_inspection.is_some());
        } else {
            panic!("expected loaded MouseDetail");
        }

        // RefreshFailed keeps the optimistic value and shows Info feedback
        assert!(state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Err(ApplyError::RefreshFailed {
                message:
                    "Change applied, but failed to refresh device telemetry: timeout".to_owned(),
                notes: vec!["onboard note".to_owned()],
            }),
        }));
        if let ActiveScreen::MouseDetail {
            inspection: InspectionState::Loaded(data),
            edit,
            ..
        } = &state.screen
        {
            assert_eq!(data.telemetry.dpi.as_ref().map(|d| d.current), Some(800));
            assert!(edit.previous_inspection.is_none());
            assert_eq!(
                edit.feedback.as_ref().map(|f| f.kind),
                Some(ActionFeedbackKind::Info)
            );
        } else {
            panic!("expected loaded MouseDetail");
        }

        // Polling rate and profile mode also update immediately
        assert!(state.apply_message(Message::SetPollingRate(500)));
        if let ActiveScreen::MouseDetail {
            inspection: InspectionState::Loaded(data),
            ..
        } = &state.screen
        {
            assert_eq!(data.telemetry.polling_rate_hz, Some(500));
        }
        assert!(state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 3,
            result: Err(ApplyError::CommitFailed("busy".to_owned())),
        }));
        if let ActiveScreen::MouseDetail {
            inspection: InspectionState::Loaded(data),
            ..
        } = &state.screen
        {
            // Rolled back to 1000 Hz on commit failure
            assert_eq!(data.telemetry.polling_rate_hz, Some(1000));
        }

        assert!(state.apply_message(Message::SetProfileMode(ProfileMode::Host)));
        if let ActiveScreen::MouseDetail {
            inspection: InspectionState::Loaded(data),
            ..
        } = &state.screen
        {
            assert_eq!(
                data.telemetry.profile.as_ref().and_then(|p| p.mode),
                Some(ProfileMode::Host)
            );
        }
    }

    #[test]
    fn test_apply_change_marks_unsaved_onboard_changes_true() {
        let mut state = loaded_detail_state();
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert!(!edit.has_unsaved_onboard_changes);
        }

        // Successful DPI change marks unsaved onboard changes
        assert!(state.apply_message(Message::SetDpi(800)));
        assert!(state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Ok(ApplyResult {
                inspection: Box::new(sample_inspection("mouse:1")),
                notes: vec![],
            }),
        }));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert!(edit.has_unsaved_onboard_changes);
        } else {
            panic!("expected MouseDetail screen");
        }

        // Successful polling rate change also marks unsaved onboard changes
        let mut state = loaded_detail_state();
        assert!(state.apply_message(Message::SetPollingRate(500)));
        assert!(state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Ok(ApplyResult {
                inspection: Box::new(sample_inspection("mouse:1")),
                notes: vec![],
            }),
        }));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert!(edit.has_unsaved_onboard_changes);
        } else {
            panic!("expected MouseDetail screen");
        }

        // Failed commit does not mark unsaved onboard changes
        let mut state = loaded_detail_state();
        assert!(state.apply_message(Message::SetDpi(800)));
        assert!(state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Err(ApplyError::CommitFailed("failed".to_owned())),
        }));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert!(!edit.has_unsaved_onboard_changes);
        } else {
            panic!("expected MouseDetail screen");
        }
    }

    #[test]
    fn test_request_and_cancel_save_to_onboard_toggle_confirmation() {
        let mut state = loaded_detail_state();

        // Cancel when not confirming is a no-op
        assert!(!state.apply_message(Message::CancelSaveToOnboard));

        // Request enters confirmation state
        assert!(state.apply_message(Message::RequestSaveToOnboard));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert!(edit.confirming_onboard_save);
            assert!(!edit.is_saving_onboard);
        } else {
            panic!("expected MouseDetail screen");
        }

        // Request while already confirming is a no-op
        assert!(!state.apply_message(Message::RequestSaveToOnboard));

        // Cancel exits confirmation state
        assert!(state.apply_message(Message::CancelSaveToOnboard));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert!(!edit.confirming_onboard_save);
            assert!(!edit.is_saving_onboard);
        } else {
            panic!("expected MouseDetail screen");
        }
    }

    #[test]
    fn test_confirm_save_to_onboard_transitions_to_saving_and_clears_unsaved_on_success() {
        let mut state = loaded_detail_state();
        assert!(state.apply_message(Message::SetDpi(800)));
        assert!(state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Ok(ApplyResult {
                inspection: Box::new({
                    let mut insp = sample_inspection("mouse:1");
                    insp.capabilities.push(DeviceCapability::OnboardProfiles {
                        slot_count: Some(2),
                    });
                    insp.telemetry.profile = Some(hidra_core::capabilities::ProfileSummary {
                        active_slot: Some(1),
                        name: Some("Default".to_owned()),
                        mode: Some(ProfileMode::Onboard),
                    });
                    insp
                }),
                notes: vec![],
            }),
        }));

        // Confirm without Request is a no-op
        assert!(!state.apply_message(Message::ConfirmSaveToOnboard));

        assert!(state.apply_message(Message::RequestSaveToOnboard));
        assert!(state.apply_message(Message::ConfirmSaveToOnboard));
        assert!(state.is_saving_onboard());
        if let ActiveScreen::MouseDetail {
            edit, request_id, ..
        } = &state.screen
        {
            assert!(!edit.confirming_onboard_save);
            assert!(edit.is_saving_onboard);
            assert_eq!(*request_id, 3);
        } else {
            panic!("expected MouseDetail screen");
        }

        // Edits and refresh are blocked while saving to onboard
        assert!(!state.apply_message(Message::SetDpi(1600)));
        assert!(!state.apply_message(Message::RefreshRequested));
        assert!(!state.apply_message(Message::RequestSaveToOnboard));

        assert!(state.apply_message(Message::SaveToOnboardFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 3,
            result: Ok(OnboardSavedOutcome {
                device_id: "mouse:1".to_owned(),
                slot: 1,
                notes: vec!["Backup created before write.".to_owned()],
            }),
        }));

        assert!(!state.is_saving_onboard());
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert!(!edit.has_unsaved_onboard_changes);
            assert!(!edit.is_saving_onboard);
            assert_eq!(edit.onboard_status.as_deref(), Some("Saved to Profile 1"));
            assert!(edit.feedback.is_none());
        } else {
            panic!("expected MouseDetail screen");
        }
    }

    #[test]
    fn test_save_to_onboard_failure_preserves_unsaved_flag_and_sets_error_feedback() {
        let mut state = loaded_detail_state();
        if let ActiveScreen::MouseDetail { edit, .. } = &mut state.screen {
            edit.has_unsaved_onboard_changes = true;
        }

        assert!(state.apply_message(Message::RequestSaveToOnboard));
        assert!(state.apply_message(Message::ConfirmSaveToOnboard));
        assert!(state.apply_message(Message::SaveToOnboardFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Err("CRC mismatch during flash write".to_owned()),
        }));

        assert!(!state.is_saving_onboard());
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert!(edit.has_unsaved_onboard_changes);
            assert_eq!(
                edit.feedback,
                Some(ActionFeedback {
                    kind: ActionFeedbackKind::Error,
                    messages: vec!["CRC mismatch during flash write".to_owned()],
                })
            );
        } else {
            panic!("expected MouseDetail screen");
        }
    }

    #[test]
    fn test_save_to_onboard_ignores_stale_request_id() {
        let mut state = loaded_detail_state();
        assert!(state.apply_message(Message::RequestSaveToOnboard));
        assert!(state.apply_message(Message::ConfirmSaveToOnboard));

        // Wrong request_id
        assert!(!state.apply_message(Message::SaveToOnboardFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 99,
            result: Ok(OnboardSavedOutcome {
                device_id: "mouse:1".to_owned(),
                slot: 1,
                notes: vec![],
            }),
        }));
        assert!(state.is_saving_onboard());

        // Switch device
        assert!(state.apply_message(Message::SelectDevice("mouse:2".into())));
        assert!(!state.apply_message(Message::SaveToOnboardFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Ok(OnboardSavedOutcome {
                device_id: "mouse:1".to_owned(),
                slot: 1,
                notes: vec![],
            }),
        }));
        assert!(!state.is_saving_onboard());
    }

    #[test]
    fn test_save_to_onboard_allowed_in_host_mode() {
        let mut state = loaded_state_with_mice();
        assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));
        let mut inspection = sample_inspection("mouse:1");
        inspection
            .capabilities
            .push(DeviceCapability::OnboardProfiles {
                slot_count: Some(2),
            });
        inspection.telemetry.profile = Some(hidra_core::capabilities::ProfileSummary {
            active_slot: Some(1),
            name: Some("Default".to_owned()),
            mode: Some(ProfileMode::Host),
        });
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 1,
            result: Ok(Box::new(inspection)),
        }));

        assert!(state.apply_message(Message::RequestSaveToOnboard));
        assert!(state.apply_message(Message::ConfirmSaveToOnboard));
        assert!(state.is_saving_onboard());
        assert!(state.apply_message(Message::SaveToOnboardFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Ok(OnboardSavedOutcome {
                device_id: "mouse:1".to_owned(),
                slot: 1,
                notes: vec!["Takes effect in Onboard mode.".to_owned()],
            }),
        }));
        assert!(!state.is_saving_onboard());
    }

    #[test]
    fn test_apply_change_suppresses_redundant_onboard_runtime_note_when_save_hint_shown() {
        let mut state = loaded_state_with_mice();
        assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));
        let mut inspection = sample_inspection("mouse:1");
        inspection
            .capabilities
            .push(DeviceCapability::OnboardProfiles {
                slot_count: Some(2),
            });
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 1,
            result: Ok(Box::new(inspection.clone())),
        }));

        assert!(state.apply_message(Message::SetDpi(1600)));
        assert!(state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Ok(ApplyResult {
                inspection: Box::new(inspection.clone()),
                notes: vec![ONBOARD_RUNTIME_NOTE.to_owned()],
            }),
        }));

        let ActiveScreen::MouseDetail { edit, .. } = &state.screen else {
            panic!("expected MouseDetail");
        };
        assert!(edit.has_unsaved_onboard_changes);
        assert!(edit.feedback.is_none());

        // Non-redundant notes are still preserved.
        assert!(state.apply_message(Message::SetDpi(1200)));
        assert!(state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 3,
            result: Ok(ApplyResult {
                inspection: Box::new(inspection),
                notes: vec![ONBOARD_RUNTIME_NOTE.to_owned(), "Other note.".to_owned()],
            }),
        }));

        let ActiveScreen::MouseDetail { edit, .. } = &state.screen else {
            panic!("expected MouseDetail");
        };
        assert_eq!(
            edit.feedback.as_ref().map(|f| f.messages.as_slice()),
            Some(&["Other note.".to_owned()][..])
        );
    }

    fn loaded_multi_slot_detail_state() -> AppState {
        let mut state = loaded_state_with_mice();
        assert!(state.apply_message(Message::SelectDevice("mouse:1".into())));
        let mut inspection = sample_inspection("mouse:1");
        inspection.capabilities.push(DeviceCapability::Dpi {
            min: Some(100),
            max: Some(25600),
            step: Some(50),
            presets: vec![],
        });
        inspection
            .capabilities
            .push(DeviceCapability::OnboardProfiles {
                slot_count: Some(2),
            });
        inspection.telemetry.dpi = Some(hidra_core::capabilities::DpiTelemetry {
            current: 800,
            default: Some(400),
            stages: Some(hidra_core::capabilities::DpiStageConfig {
                slots: vec![Some(400), Some(800), Some(1600), Some(3200), None],
                default_index: 0,
                switched_index: Some(2),
                has_cycle_control: true,
                has_shift_control: true,
            }),
        });
        inspection.telemetry.profile = Some(hidra_core::capabilities::ProfileSummary {
            active_slot: Some(1),
            name: Some("Default".to_owned()),
            mode: Some(ProfileMode::Onboard),
        });
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 1,
            result: Ok(Box::new(inspection)),
        }));
        state
    }

    #[test]
    fn test_select_and_edit_dpi_slot_updates_draft_and_marks_unsaved() {
        let mut state = loaded_multi_slot_detail_state();

        // Select slot 3 (0-based index 2, 1600 DPI != current 800) -> applies runtime DPI without marking unsaved.
        let (selected, switch_pending) = state.apply_message_inner(Message::SelectDpiSlot(2));
        assert!(selected);
        assert_eq!(
            switch_pending,
            Some(PendingTask::ApplyChange {
                device_id: "mouse:1".to_owned(),
                request_id: 2,
                change: ConfigChange::SetDpi { dpi: 1600 },
            })
        );
        let mut refreshed = match &state.screen {
            ActiveScreen::MouseDetail {
                inspection: InspectionState::Loaded(data),
                ..
            } => data.clone(),
            _ => panic!("expected MouseDetail loaded state"),
        };
        if let Some(dpi) = refreshed.telemetry.dpi.as_mut() {
            dpi.current = 1600;
        }
        assert!(state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Ok(ApplyResult {
                inspection: refreshed,
                notes: vec![],
            }),
        }));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert_eq!(edit.selected_dpi_slot, 2);
            assert!(!edit.has_unsaved_onboard_changes);
            assert!(!edit.dpi_stages_dirty);
        } else {
            panic!("expected MouseDetail screen");
        }

        // Drag slider to 1200 and release -> updates draft slot[2], marks unsaved, sends live SetDpi.
        assert!(state.apply_message(Message::DpiSliderChanged(1200)));
        let (released, pending) = state.apply_message_inner(Message::DpiSliderReleased);
        assert!(released);
        assert_eq!(
            pending,
            Some(PendingTask::ApplyChange {
                device_id: "mouse:1".to_owned(),
                request_id: 3,
                change: ConfigChange::SetDpi { dpi: 1200 },
            })
        );
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert!(edit.has_unsaved_onboard_changes);
            assert_eq!(
                edit.dpi_stages_draft.as_ref().and_then(|s| s.slots[2]),
                Some(1200)
            );
        } else {
            panic!("expected MouseDetail screen");
        }
    }

    #[test]
    fn test_inspection_finished_syncs_selected_dpi_slot_to_current_dpi() {
        let mut state = loaded_multi_slot_detail_state();
        let mut inspection = match &state.screen {
            ActiveScreen::MouseDetail {
                inspection: InspectionState::Loaded(data),
                ..
            } => data.clone(),
            _ => panic!("expected MouseDetail loaded state"),
        };
        // Simulate hardware DPI Shift button switched to slot index 2 (1600 DPI).
        if let Some(dpi) = inspection.telemetry.dpi.as_mut() {
            dpi.current = 1600;
        }
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 1,
            result: Ok(inspection),
        }));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert_eq!(edit.selected_dpi_slot, 2);
        } else {
            panic!("expected MouseDetail screen");
        }
    }

    #[test]
    fn test_device_event_received_updates_selected_slot_and_current_dpi_without_dirtying() {
        let mut state = loaded_multi_slot_detail_state();

        // Matching device event updates selected slot and current DPI without dirtying draft.
        assert!(state.apply_message(Message::DeviceEventReceived {
            device_id: "mouse:1".to_owned(),
            event: DeviceEvent::DpiStageChanged { slot_index: 2 },
        }));
        match &state.screen {
            ActiveScreen::MouseDetail {
                inspection: InspectionState::Loaded(data),
                edit,
                ..
            } => {
                assert_eq!(edit.selected_dpi_slot, 2);
                assert_eq!(data.telemetry.dpi.as_ref().map(|d| d.current), Some(1600));
                assert!(!edit.dpi_stages_dirty);
                assert!(!edit.has_unsaved_onboard_changes);
            }
            _ => panic!("expected MouseDetail loaded state"),
        }

        // Ignore mismatched device ID.
        assert!(!state.apply_message(Message::DeviceEventReceived {
            device_id: "mouse:other".to_owned(),
            event: DeviceEvent::DpiStageChanged { slot_index: 0 },
        }));

        // Ignore out-of-range slot index.
        assert!(!state.apply_message(Message::DeviceEventReceived {
            device_id: "mouse:1".to_owned(),
            event: DeviceEvent::DpiStageChanged { slot_index: 99 },
        }));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert_eq!(edit.selected_dpi_slot, 2);
        }
    }

    #[test]
    fn test_toggle_dpi_slot_enabled_guards_last_active_default_and_shift() {
        let mut state = loaded_multi_slot_detail_state();

        // Cannot disable default slot (0) or shift slot (2).
        assert!(!state.apply_message(Message::ToggleDpiSlotEnabled(0)));
        assert!(!state.apply_message(Message::ToggleDpiSlotEnabled(2)));

        // Can disable slot 1 and slot 3.
        assert!(state.apply_message(Message::ToggleDpiSlotEnabled(1)));
        assert!(state.apply_message(Message::ToggleDpiSlotEnabled(3)));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            let draft = edit.dpi_stages_draft.as_ref().expect("draft should exist");
            assert_eq!(draft.slots[1], None);
            assert_eq!(draft.slots[3], None);
            assert!(edit.has_unsaved_onboard_changes);
        } else {
            panic!("expected MouseDetail screen");
        }

        // Re-enable slot 5 (index 4).
        assert!(state.apply_message(Message::ToggleDpiSlotEnabled(4)));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            let draft = edit.dpi_stages_draft.as_ref().expect("draft should exist");
            assert!(draft.slots[4].is_some());
        } else {
            panic!("expected MouseDetail screen");
        }

        // Last active slot guard when only one slot is active.
        if let ActiveScreen::MouseDetail { edit, .. } = &mut state.screen {
            edit.dpi_stages_draft = Some(hidra_core::capabilities::DpiStageConfig {
                slots: vec![Some(800), None],
                default_index: 0,
                switched_index: None,
                has_cycle_control: false,
                has_shift_control: false,
            });
        }
        assert!(!state.apply_message(Message::ToggleDpiSlotEnabled(0)));
    }

    #[test]
    fn test_set_default_and_shift_slot_only_accept_active_slots() {
        let mut state = loaded_multi_slot_detail_state();

        // Disabled slot 5 (index 4) must be ignored.
        assert!(!state.apply_message(Message::SetDefaultDpiSlot(4)));
        assert!(!state.apply_message(Message::SetSwitchedDpiSlot(4)));

        // Out-of-bounds slot ignored.
        assert!(!state.apply_message(Message::SetDefaultDpiSlot(9)));
        assert!(!state.apply_message(Message::SetSwitchedDpiSlot(9)));

        // Active slots update draft and mark unsaved.
        assert!(state.apply_message(Message::SetDefaultDpiSlot(1)));
        assert!(state.apply_message(Message::SetSwitchedDpiSlot(3)));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            let draft = edit.dpi_stages_draft.as_ref().expect("draft should exist");
            assert_eq!(draft.default_index, 1);
            assert_eq!(draft.switched_index, Some(3));
            assert!(edit.has_unsaved_onboard_changes);
        } else {
            panic!("expected MouseDetail screen");
        }
    }

    #[test]
    fn test_save_to_onboard_failure_preserves_dpi_stages_draft() {
        let mut state = loaded_multi_slot_detail_state();
        assert!(state.apply_message(Message::SetDefaultDpiSlot(1)));
        assert!(state.apply_message(Message::RequestSaveToOnboard));
        assert!(state.apply_message(Message::ConfirmSaveToOnboard));
        assert!(state.apply_message(Message::SaveToOnboardFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Err("write failed".to_owned()),
        }));

        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert!(edit.has_unsaved_onboard_changes);
            assert_eq!(
                edit.dpi_stages_draft.as_ref().map(|s| s.default_index),
                Some(1)
            );
            assert_eq!(
                edit.feedback.as_ref().map(|f| f.kind),
                Some(ActionFeedbackKind::Error)
            );
        } else {
            panic!("expected MouseDetail screen");
        }
    }

    #[test]
    fn test_preset_click_updates_selected_multi_slot_and_marks_dirty() {
        let mut state = loaded_multi_slot_detail_state();
        assert!(state.apply_message(Message::SelectDpiSlot(1)));

        let (applied, pending) = state.apply_message_inner(Message::SetDpi(1600));
        assert!(applied);
        assert_eq!(
            pending,
            Some(PendingTask::ApplyChange {
                device_id: "mouse:1".to_owned(),
                request_id: 2,
                change: ConfigChange::SetDpi { dpi: 1600 },
            })
        );
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert_eq!(
                edit.dpi_stages_draft.as_ref().and_then(|s| s.slots[1]),
                Some(1600)
            );
            assert!(edit.dpi_stages_dirty);
            assert!(edit.has_unsaved_onboard_changes);
        } else {
            panic!("expected MouseDetail screen");
        }
    }

    #[test]
    fn test_confirm_save_to_onboard_sends_none_for_unmodified_non_active_slot() {
        // Unmodified stages -> non-active slot 2 gets dpi_stages: None
        let mut state = loaded_multi_slot_detail_state();
        assert!(state.apply_message(Message::RequestSaveToOnboard));
        assert!(state.apply_message(Message::SelectOnboardSlot(2)));
        let (confirmed, pending) = state.apply_message_inner(Message::ConfirmSaveToOnboard);
        assert!(confirmed);
        assert_eq!(
            pending,
            Some(PendingTask::SaveToOnboard {
                device_id: "mouse:1".to_owned(),
                request_id: 2,
                slot: Some(2),
                dpi_stages: None,
            })
        );

        // Unmodified stages -> active slot 1 gets dpi_stages: Some(...)
        let mut state = loaded_multi_slot_detail_state();
        assert!(state.apply_message(Message::RequestSaveToOnboard));
        let (confirmed, pending) = state.apply_message_inner(Message::ConfirmSaveToOnboard);
        assert!(confirmed);
        match pending {
            Some(PendingTask::SaveToOnboard {
                slot: Some(1),
                dpi_stages: Some(_),
                ..
            }) => {}
            other => panic!(
                "expected SaveToOnboard with Some(dpi_stages) for active slot, got {other:?}"
            ),
        }

        // Explicitly modified stages -> non-active slot 2 gets dpi_stages: Some(...)
        let mut state = loaded_multi_slot_detail_state();
        assert!(state.apply_message(Message::SetDefaultDpiSlot(1)));
        assert!(state.apply_message(Message::RequestSaveToOnboard));
        assert!(state.apply_message(Message::SelectOnboardSlot(2)));
        let (confirmed, pending) = state.apply_message_inner(Message::ConfirmSaveToOnboard);
        assert!(confirmed);
        match pending {
            Some(PendingTask::SaveToOnboard {
                slot: Some(2),
                dpi_stages: Some(stages),
                ..
            }) => assert_eq!(stages.default_index, 1),
            other => {
                panic!("expected SaveToOnboard with Some(dpi_stages) when dirty, got {other:?}")
            }
        }
    }

    #[test]
    fn test_inspection_finished_does_not_overwrite_dirty_dpi_stages_draft() {
        let mut state = loaded_multi_slot_detail_state();
        assert!(state.apply_message(Message::RequestSaveToOnboard));
        assert!(state.apply_message(Message::ConfirmSaveToOnboard));
        assert!(state.apply_message(Message::SaveToOnboardFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Ok(OnboardSavedOutcome {
                device_id: "mouse:1".to_owned(),
                slot: 1,
                notes: vec![],
            }),
        }));

        // User edits slot 1 while post-save inspection (request_id 3) is in flight
        assert!(state.apply_message(Message::SelectDpiSlot(1)));
        assert!(state.apply_message(Message::SetDefaultDpiSlot(1)));

        // Stale inspection with old request_id 2 must be ignored
        let mut stale_insp = sample_inspection("mouse:1");
        stale_insp.telemetry.dpi = Some(hidra_core::capabilities::DpiTelemetry {
            current: 400,
            default: Some(400),
            stages: Some(hidra_core::capabilities::DpiStageConfig {
                slots: vec![Some(400), Some(800), Some(1600), Some(3200), None],
                default_index: 0,
                switched_index: Some(2),
                has_cycle_control: true,
                has_shift_control: true,
            }),
        });
        assert!(!state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 2,
            result: Ok(Box::new(stale_insp.clone())),
        }));

        // Fresh post-save inspection (request_id 3) loads telemetry without clobbering dirty draft
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 3,
            result: Ok(Box::new(stale_insp)),
        }));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert!(edit.dpi_stages_dirty);
            assert_eq!(edit.selected_dpi_slot, 1);
            assert_eq!(
                edit.dpi_stages_draft.as_ref().map(|s| s.default_index),
                Some(1)
            );
        } else {
            panic!("expected MouseDetail screen");
        }
    }

    #[test]
    fn test_default_enabled_slot_dpi_aligns_to_presets_and_step() {
        let stages = hidra_core::capabilities::DpiStageConfig {
            slots: vec![Some(800), None],
            default_index: 0,
            switched_index: None,
            has_cycle_control: false,
            has_shift_control: false,
        };

        let mut preset_insp = sample_inspection("mouse:1");
        preset_insp.capabilities.push(DeviceCapability::Dpi {
            min: Some(400),
            max: Some(3200),
            step: None,
            presets: vec![400, 1000, 2000, 3200],
        });
        preset_insp.telemetry.dpi = Some(hidra_core::capabilities::DpiTelemetry {
            current: 900,
            default: None,
            stages: None,
        });
        assert_eq!(default_enabled_slot_dpi(&preset_insp, &stages), 1000);

        let mut step_insp = sample_inspection("mouse:1");
        step_insp.capabilities.push(DeviceCapability::Dpi {
            min: Some(100),
            max: Some(25600),
            step: Some(50),
            presets: vec![],
        });
        step_insp.telemetry.dpi = Some(hidra_core::capabilities::DpiTelemetry {
            current: 830,
            default: None,
            stages: None,
        });
        assert_eq!(default_enabled_slot_dpi(&step_insp, &stages), 800);
    }

    fn loaded_lighting_detail_state(
        supported_effects: Vec<hidra_core::capabilities::LightingEffect>,
    ) -> AppState {
        use hidra_core::capabilities::{
            LightingEffect, LightingTelemetry, LightingZoneInfo, LightingZoneState, RgbColor,
        };

        let mut state = loaded_state_with_mice();
        assert!(state.apply_message(Message::SelectDevice("mouse:1".to_owned())));
        let mut inspection = sample_inspection("mouse:1");
        inspection.capabilities.push(DeviceCapability::Lighting);
        inspection.telemetry.lighting = Some(LightingTelemetry {
            enabled: true,
            zones: vec![
                LightingZoneInfo {
                    index: 0,
                    name: "Zone 1".to_owned(),
                    supported_effects: supported_effects.clone(),
                    supports_per_zone_color: true,
                },
                LightingZoneInfo {
                    index: 1,
                    name: "Zone 2".to_owned(),
                    supported_effects,
                    supports_per_zone_color: true,
                },
            ],
            states: vec![
                LightingZoneState {
                    index: 0,
                    enabled: true,
                    effect: LightingEffect::Breathing,
                    primary_color: Some(RgbColor {
                        r: 0x10,
                        g: 0xB9,
                        b: 0x81,
                    }),
                    secondary_color: None,
                    brightness: Some(80),
                    speed: Some(60),
                },
                LightingZoneState {
                    index: 1,
                    enabled: true,
                    effect: LightingEffect::Breathing,
                    primary_color: Some(RgbColor {
                        r: 0x38,
                        g: 0xBD,
                        b: 0xF8,
                    }),
                    secondary_color: None,
                    brightness: Some(80),
                    speed: Some(60),
                },
            ],
            sleep_on_idle_supported: true,
            sleep_on_idle_enabled: Some(false),
            onboard_supported: false,
        });
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: 1,
            result: Ok(Box::new(inspection)),
        }));
        state
    }

    #[test]
    fn test_toggle_lighting_master_caches_and_restores_last_active_lighting() {
        use hidra_core::capabilities::{LightingEffect, RgbColor};

        let mut state = loaded_lighting_detail_state(vec![
            LightingEffect::Off,
            LightingEffect::Static,
            LightingEffect::Breathing,
        ]);

        // Toggle On -> Off caches active zone state and emits SetLighting { enabled: false }.
        let (applied, pending) = state.apply_message_inner(Message::ToggleLightingMaster);
        assert!(applied);
        match pending {
            Some(PendingTask::ApplyChange {
                change:
                    ConfigChange::SetLighting {
                        zone_index: None,
                        enabled: false,
                        effect: LightingEffect::Off,
                        ..
                    },
                ..
            }) => {}
            other => panic!("expected SetLighting off pending task, got {other:?}"),
        }
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            let cached = edit
                .last_active_lighting
                .as_ref()
                .expect("last_active_lighting should be cached on On -> Off");
            assert_eq!(cached.effect, LightingEffect::Breathing);
            assert_eq!(
                cached.primary_color,
                Some(RgbColor {
                    r: 0x10,
                    g: 0xB9,
                    b: 0x81,
                })
            );
            assert_eq!(cached.brightness, Some(80));
            assert_eq!(cached.speed, Some(60));
        } else {
            panic!("expected MouseDetail screen");
        }

        // Complete the off transition.
        let ActiveScreen::MouseDetail {
            request_id,
            inspection: InspectionState::Loaded(data),
            ..
        } = &state.screen
        else {
            panic!("expected loaded MouseDetail");
        };
        let off_req = *request_id;
        let off_insp = data.clone();
        assert!(state.apply_message(Message::ApplyChangeFinished {
            device_id: "mouse:1".to_owned(),
            request_id: off_req,
            result: Ok(ApplyResult {
                inspection: off_insp,
                notes: vec![],
            }),
        }));

        // Toggle Off -> On restores cached effect, color, brightness, and speed.
        let (applied, pending) = state.apply_message_inner(Message::ToggleLightingMaster);
        assert!(applied);
        match pending {
            Some(PendingTask::ApplyChange {
                change:
                    ConfigChange::SetLighting {
                        zone_index: None,
                        enabled: true,
                        effect: LightingEffect::Breathing,
                        primary_color:
                            Some(RgbColor {
                                r: 0x10,
                                g: 0xB9,
                                b: 0x81,
                            }),
                        brightness: Some(80),
                        speed: Some(60),
                        ..
                    },
                ..
            }) => {}
            other => panic!("expected restored SetLighting pending task, got {other:?}"),
        }
    }

    #[test]
    fn test_toggle_lighting_sleep_on_idle_emits_dedicated_change_without_mutating_colors() {
        use hidra_core::capabilities::{LightingEffect, RgbColor};

        let mut state = loaded_lighting_detail_state(vec![
            LightingEffect::Off,
            LightingEffect::Static,
            LightingEffect::Breathing,
        ]);

        let (applied, pending) = state.apply_message_inner(Message::ToggleLightingSleepOnIdle);
        assert!(applied);
        match pending {
            Some(PendingTask::ApplyChange {
                change: ConfigChange::SetLightingSleepOnIdle { enabled: true },
                ..
            }) => {}
            other => panic!("expected SetLightingSleepOnIdle pending task, got {other:?}"),
        }

        if let ActiveScreen::MouseDetail {
            inspection: InspectionState::Loaded(data),
            ..
        } = &state.screen
        {
            let lighting = data.telemetry.lighting.as_ref().unwrap();
            assert_eq!(lighting.sleep_on_idle_enabled, Some(true));
            assert_eq!(
                lighting.states[0].primary_color,
                Some(RgbColor {
                    r: 0x10,
                    g: 0xB9,
                    b: 0x81,
                })
            );
            assert_eq!(
                lighting.states[1].primary_color,
                Some(RgbColor {
                    r: 0x38,
                    g: 0xBD,
                    b: 0xF8,
                })
            );
        } else {
            panic!("expected loaded MouseDetail");
        }
    }

    #[test]
    fn test_apply_lighting_preset_falls_back_to_static_when_preferred_effect_unsupported() {
        use crate::mouse_detail_model::LightingPreset;
        use hidra_core::capabilities::{LightingEffect, RgbColor};

        // Only Off and Static are supported; PelagicCurrent prefers Wave.
        let mut state =
            loaded_lighting_detail_state(vec![LightingEffect::Off, LightingEffect::Static]);

        let (applied, pending) =
            state.apply_message_inner(Message::ApplyLightingPreset(LightingPreset::PelagicCurrent));
        assert!(applied);
        match pending {
            Some(PendingTask::ApplyChange {
                change:
                    ConfigChange::SetLighting {
                        zone_index: None,
                        enabled: true,
                        effect: LightingEffect::Static,
                        primary_color:
                            Some(RgbColor {
                                r: 0x38,
                                g: 0xBD,
                                b: 0xF8,
                            }),
                        ..
                    },
                ..
            }) => {}
            other => panic!("expected Static fallback preset pending task, got {other:?}"),
        }
    }

    #[test]
    fn test_active_tab_falls_back_to_sensor_and_dpi_when_inspection_lacks_lighting() {
        use crate::mouse_detail_model::DetailTab;
        use hidra_core::capabilities::LightingEffect;

        let mut state =
            loaded_lighting_detail_state(vec![LightingEffect::Off, LightingEffect::Static]);
        assert!(state.apply_message(Message::SelectDetailTab(DetailTab::Lighting)));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert_eq!(edit.active_tab, DetailTab::Lighting);
        }

        // Trigger a refresh and finish with an inspection without Lighting.
        assert!(state.apply_message(Message::RefreshRequested));
        let ActiveScreen::MouseDetail { request_id, .. } = &state.screen else {
            panic!("expected MouseDetail");
        };
        let req_id = *request_id;
        assert!(state.apply_message(Message::InspectionFinished {
            device_id: "mouse:1".to_owned(),
            request_id: req_id,
            result: Ok(Box::new(sample_inspection("mouse:1"))),
        }));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert_eq!(edit.active_tab, DetailTab::SensorAndDpi);
        }
    }

    fn sample_button(
        cid: u16,
        name: &str,
        remappable: bool,
        remapped_to: Option<u16>,
    ) -> ButtonInfo {
        ButtonInfo {
            cid,
            name: Some(name.to_owned()),
            task_id: None,
            remappable,
            group: 2,
            group_mask: 0x06,
            reporting_flags: 0,
            remapped_to,
        }
    }

    #[test]
    fn compute_button_reapply_changes_skips_missing_and_non_remappable() {
        use hidra_core::backup::ButtonMappingState;

        let live = vec![
            sample_button(0x0050, "left-click", false, None),
            sample_button(0x0053, "back", true, None),
            sample_button(0x0056, "forward", true, Some(0x0052)),
        ];
        let saved = vec![
            ButtonMappingState {
                cid: 0x0050,
                reporting_flags: 0,
                remapped_to: Some(0x0056),
            },
            ButtonMappingState {
                cid: 0x0099,
                reporting_flags: 0,
                remapped_to: Some(0x0056),
            },
            ButtonMappingState {
                cid: 0x0053,
                reporting_flags: 0,
                remapped_to: Some(0x0056),
            },
            ButtonMappingState {
                cid: 0x0056,
                reporting_flags: 0,
                remapped_to: None,
            },
        ];

        assert_eq!(
            compute_button_reapply_changes(&saved, &live),
            vec![
                ConfigChange::RemapButton {
                    source_cid: 0x0053,
                    target_cid: 0x0056,
                },
                ConfigChange::ResetButton { source_cid: 0x0056 },
            ]
        );
    }

    #[test]
    fn reapply_saved_buttons_diff_empty_when_in_sync() {
        use hidra_core::backup::ButtonMappingState;

        let live = vec![
            sample_button(0x0053, "back", true, Some(0x0056)),
            sample_button(0x0056, "forward", true, None),
        ];
        let saved = vec![
            ButtonMappingState {
                cid: 0x0053,
                reporting_flags: 0,
                remapped_to: Some(0x0056),
            },
            ButtonMappingState {
                cid: 0x0056,
                reporting_flags: 0,
                remapped_to: None,
            },
        ];

        assert!(compute_button_reapply_changes(&saved, &live).is_empty());
    }

    #[test]
    fn selecting_button_and_mapping_tab_updates_edit_state() {
        let mut state = loaded_detail_state();
        if let ActiveScreen::MouseDetail { inspection, .. } = &mut state.screen
            && let InspectionState::Loaded(data) = inspection
        {
            data.capabilities.push(DeviceCapability::ButtonMapping);
        }

        assert!(state.apply_message(Message::SelectDetailTab(DetailTab::Mapping)));
        assert!(state.apply_message(Message::SelectButton(0x0056)));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert_eq!(edit.active_tab, DetailTab::Mapping);
            assert_eq!(edit.selected_button_cid, Some(0x0056));
        }
    }

    #[test]
    fn buttons_loaded_selects_first_remappable_button_by_default() {
        let mut state = loaded_detail_state();
        let req_id = match &state.screen {
            ActiveScreen::MouseDetail { request_id, .. } => *request_id,
            _ => panic!("expected MouseDetail"),
        };

        let buttons = vec![
            sample_button(0x0050, "left-click", false, None),
            sample_button(0x0053, "back", true, None),
            sample_button(0x0056, "forward", true, None),
        ];

        assert!(state.apply_message(Message::ButtonsLoaded {
            device_id: "mouse:1".to_owned(),
            request_id: req_id,
            result: Ok(buttons.clone()),
        }));
        if let ActiveScreen::MouseDetail { edit, .. } = &state.screen {
            assert_eq!(edit.buttons_state, ButtonsLoadState::Loaded(buttons));
            assert_eq!(edit.selected_button_cid, Some(0x0053));
        }
    }

    #[test]
    fn remap_and_reset_messages_enqueue_apply_change() {
        let mut state = loaded_detail_state();

        let (applied_remap, pending_remap) = state.apply_message_inner(Message::RemapButton {
            source_cid: 0x0053,
            target_cid: 0x0056,
        });
        assert!(applied_remap);
        assert!(matches!(
            pending_remap,
            Some(PendingTask::ApplyChange {
                change: ConfigChange::RemapButton {
                    source_cid: 0x0053,
                    target_cid: 0x0056,
                },
                ..
            })
        ));

        // Ignored while busy.
        let (ignored, pending_ignored) =
            state.apply_message_inner(Message::ResetButton { source_cid: 0x0053 });
        assert!(!ignored);
        assert!(pending_ignored.is_none());

        if let ActiveScreen::MouseDetail { edit, .. } = &mut state.screen {
            edit.is_applying = false;
        }
        let (applied_reset, pending_reset) =
            state.apply_message_inner(Message::ResetButton { source_cid: 0x0053 });
        assert!(applied_reset);
        assert!(matches!(
            pending_reset,
            Some(PendingTask::ApplyChange {
                change: ConfigChange::ResetButton { source_cid: 0x0053 },
                ..
            })
        ));
    }
}
