use super::messages::{ApplyError, ApplyResult, Message};
use hidra_core::backup::{BackupStore, ButtonMappingState, FsBackupStore};
use hidra_core::capabilities::{DeviceCapability, DeviceInspection, DpiStageConfig};
use hidra_core::device_config::{DeviceConfigStore, FsDeviceConfigStore};
use hidra_core::model::DiscoveryResult;
use hidra_core::session::{ButtonInfo, ConfigChange};
use hidra_ipc::{HidraService, OnboardSavedOutcome};

#[cfg(target_os = "linux")]
#[allow(clippy::ptr_arg)] // Required by `iced::Subscription::run_with::<String, _>`.
pub(super) fn device_events_stream(
    device_id: &String,
) -> impl iced::futures::Stream<Item = Message> + use<> {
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

pub(super) fn discover_via_service(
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

pub(super) fn inspect_via_service(
    service: &dyn HidraService,
    device_id: &str,
) -> Result<DeviceInspection, String> {
    service.inspect(device_id).map_err(|err| err.to_string())
}

pub(super) fn apply_change_via_service(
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

pub(super) async fn run_discovery() -> Result<DiscoveryResult, String> {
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

pub(super) fn apply_set_lighting_to_telemetry(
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

pub(super) fn persist_last_lighting(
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

pub(super) fn restore_saved_lighting_once(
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

pub(super) async fn run_inspection(
    device_id: String,
    request_id: u64,
    restore_lighting: bool,
) -> Message {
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

pub(super) fn has_button_mapping_capability(inspection: &DeviceInspection) -> bool {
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

pub(super) fn persist_last_buttons(device_id: &str, buttons: &[ButtonInfo]) {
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

pub(super) fn restore_saved_buttons_once(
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

pub(super) async fn run_load_buttons(device_id: String, request_id: u64) -> Message {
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

pub(super) async fn run_apply_change(
    device_id: String,
    request_id: u64,
    change: ConfigChange,
) -> Message {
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

pub(super) fn save_to_onboard_via_service(
    service: &dyn HidraService,
    device_id: &str,
    slot: Option<u8>,
    dpi_stages: Option<&DpiStageConfig>,
) -> Result<OnboardSavedOutcome, String> {
    service
        .save_to_onboard(device_id, slot, dpi_stages)
        .map_err(|err| err.to_string())
}

pub(super) async fn run_save_to_onboard(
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
