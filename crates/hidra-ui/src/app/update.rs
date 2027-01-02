use super::effects::has_button_mapping_capability;
use super::messages::{ActionFeedback, ActionFeedbackKind, ApplyError, Message};
use super::{
    ActiveScreen, AppState, ButtonsLoadState, DiscoveryState, InspectionState, PendingTask,
};
use crate::model::{cards_from_discovery, has_permission_denied};
use crate::mouse_detail_model::{DetailTab, can_disable_dpi_slot};
use hidra_core::capabilities::{
    DeviceCapability, DeviceEvent, DeviceInspection, DpiStageConfig, LightingEffect,
    LightingTelemetry, LightingZoneInfo, LightingZoneState, ProfileMode, RgbColor,
};
use hidra_core::session::{ConfigChange, ONBOARD_BUTTON_NOTE, ONBOARD_RUNTIME_NOTE};

impl AppState {
    /// Applies a pure state transition for `message`, returning `true` if accepted/applied.
    #[cfg(test)]
    pub fn apply_message(&mut self, message: Message) -> bool {
        self.apply_message_inner(message).0
    }

    pub(super) fn apply_message_inner(&mut self, message: Message) -> (bool, Option<PendingTask>) {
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
}

pub(super) fn has_lighting_capability(data: &DeviceInspection) -> bool {
    data.capabilities
        .iter()
        .any(|cap| matches!(cap, DeviceCapability::Lighting))
        && data.telemetry.lighting.is_some()
}

pub(super) fn target_lighting_zone_info(
    lighting: &LightingTelemetry,
    selected_zone: Option<u8>,
) -> Option<&LightingZoneInfo> {
    match selected_zone {
        Some(idx) => lighting.zones.iter().find(|z| z.index == idx),
        None => lighting.zones.first(),
    }
}

pub(super) fn target_lighting_zone_state(
    lighting: &LightingTelemetry,
    selected_zone: Option<u8>,
) -> Option<&LightingZoneState> {
    match selected_zone {
        Some(idx) => lighting.states.iter().find(|s| s.index == idx),
        None => lighting.states.first(),
    }
}

pub(super) fn build_active_lighting_change(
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

pub(super) fn apply_optimistic_change(data: &mut DeviceInspection, change: &ConfigChange) {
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

pub(super) fn resolve_selected_dpi_slot(
    stages: &DpiStageConfig,
    current_dpi: Option<u16>,
) -> usize {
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

pub(super) fn default_enabled_slot_dpi(data: &DeviceInspection, stages: &DpiStageConfig) -> u16 {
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
