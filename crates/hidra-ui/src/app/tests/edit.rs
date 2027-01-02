use super::super::effects::apply_change_via_service;
use super::super::update::default_enabled_slot_dpi;
use super::*;
use hidra_core::backup::BackupStore;
use hidra_core::capabilities::{DeviceCapability, DeviceEvent, ProfileMode};
use hidra_core::session::{ConfigChange, ONBOARD_RUNTIME_NOTE};
use hidra_ipc::OnboardSavedOutcome;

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
    use hidra_ipc::test_support::FakeHidraService;
    use hidra_ipc::{ApplyChangesOutcome, IpcError};

    fn make_apply_mock_service(
        inspect_result: Result<hidra_core::DeviceInspection, IpcError>,
    ) -> FakeHidraService {
        FakeHidraService::default()
            .with_inspect(move |_| inspect_result.clone())
            .with_capture_snapshot(|target, _| {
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
            })
            .with_apply_changes(|target, changes| {
                Ok(ApplyChangesOutcome {
                    device_id: target.to_owned(),
                    applied_changes: changes.to_vec(),
                    notes: vec!["onboard note".to_owned()],
                })
            })
    }

    let store = MemoryBackupStore::new();
    let expected = sample_inspection("mouse:1");
    let ok_service = make_apply_mock_service(Ok(expected.clone()));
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

    let inspect_err_service =
        make_apply_mock_service(Err(IpcError::Protocol("inspect timeout".to_owned())));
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
            message: "Change applied, but failed to refresh device telemetry: timeout".to_owned(),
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
        other => {
            panic!("expected SaveToOnboard with Some(dpi_stages) for active slot, got {other:?}")
        }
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
