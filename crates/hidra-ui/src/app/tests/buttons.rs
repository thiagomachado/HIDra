use super::super::effects::compute_button_reapply_changes;
use super::*;
use hidra_core::capabilities::DeviceCapability;
use hidra_core::session::{ButtonInfo, ConfigChange};

fn sample_button(cid: u16, name: &str, remappable: bool, remapped_to: Option<u16>) -> ButtonInfo {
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
