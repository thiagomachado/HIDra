use crate::mouse_detail_model::{DetailTab, LightingPreset};
use hidra_core::capabilities::{
    DeviceEvent, DeviceInspection, LightingEffect, ProfileMode, RgbColor,
};
use hidra_core::model::DiscoveryResult;
use hidra_core::session::ButtonInfo;
use hidra_ipc::OnboardSavedOutcome;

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
