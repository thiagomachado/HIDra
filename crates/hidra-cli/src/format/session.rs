use hidra_core::backend::TransportError;
use hidra_core::backup::BackupKind;
use hidra_core::session::{
    BackupListReport, ButtonInfo, ButtonListReport, CommitReport, ConfigChange, RestoreReport,
    SessionError,
};
use hidra_ipc::{IpcError, OnboardSavedOutcome};

use super::{
    PERMISSION_DENIED_HINT, format_lighting_effect, format_profile_mode, push_kv_width,
    render_aligned_rows,
};

fn format_config_change(change: &ConfigChange) -> String {
    match change {
        ConfigChange::SetDpi { dpi } => format!("DPI -> {dpi}"),
        ConfigChange::SetPollingRate { hz } => format!("Polling Rate -> {hz} Hz"),
        ConfigChange::SwitchProfileSlot { slot } => format!("Profile Slot -> {slot}"),
        ConfigChange::SetProfileMode { mode } => {
            format!("Profile Mode -> {}", format_profile_mode(*mode))
        }
        ConfigChange::RemapButton {
            source_cid,
            target_cid,
        } => format!("Button 0x{source_cid:04x} -> 0x{target_cid:04x}"),
        ConfigChange::ResetButton { source_cid } => format!("Button 0x{source_cid:04x} -> default"),
        ConfigChange::SetLighting {
            zone_index,
            enabled,
            effect,
            primary_color,
            secondary_color,
            brightness,
            speed,
        } => {
            let target = match zone_index {
                Some(idx) => format!("Lighting [zone {idx}]"),
                None => "Lighting".to_string(),
            };
            if !enabled {
                return format!("{target} -> Off");
            }
            let mut parts = vec![format_lighting_effect(*effect).to_string()];
            if let Some(color) = primary_color {
                parts.push(color.to_hex());
            }
            if let Some(color) = secondary_color {
                parts.push(format!("secondary {}", color.to_hex()));
            }
            if let Some(b) = brightness {
                parts.push(format!("{b}%"));
            }
            if let Some(s) = speed {
                parts.push(format!("speed {s}%"));
            }
            format!("{target} -> {}", parts.join(" "))
        }
        ConfigChange::SetLightingSleepOnIdle { enabled } => {
            format!(
                "Lighting Sleep on Idle -> {}",
                if *enabled { "on" } else { "off" }
            )
        }
    }
}

/// Formats a configuration commit report as aligned English text.
pub fn format_commit_report(report: &CommitReport) -> String {
    let mut out = format!("Updated {}\n", report.device_id);
    for change in &report.applied_changes {
        push_kv_width(&mut out, "  ", 8, "Change:", &format_config_change(change));
    }
    let backup = report.backup_path.display().to_string();
    push_kv_width(&mut out, "  ", 8, "Backup:", &backup);
    for note in &report.notes {
        push_kv_width(&mut out, "  ", 8, "Note:", note);
    }
    out
}

/// Formats a configuration commit report as a pretty-printed JSON object.
pub fn format_commit_report_json(report: &CommitReport) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(report)
}

/// Formats a configuration restore report as aligned English text.
pub fn format_restore_report(report: &RestoreReport) -> String {
    let mut out = format!("Restored {}\n", report.device_id);
    let restored_from = report.restored_from.display().to_string();
    let safety_backup = report.safety_backup_path.display().to_string();
    push_kv_width(&mut out, "  ", 15, "From:", &restored_from);
    push_kv_width(&mut out, "  ", 15, "Safety Backup:", &safety_backup);
    for note in &report.notes {
        push_kv_width(&mut out, "  ", 15, "Note:", note);
    }
    out
}

/// Formats a configuration restore report as a pretty-printed JSON object.
pub fn format_restore_report_json(report: &RestoreReport) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(report)
}

/// Formats an onboard profile save outcome as aligned English text.
pub fn format_onboard_saved(outcome: &OnboardSavedOutcome) -> String {
    let mut out = format!(
        "Saved onboard Profile {} on {}\n",
        outcome.slot, outcome.device_id
    );
    for note in &outcome.notes {
        push_kv_width(&mut out, "  ", 8, "Note:", note);
    }
    out
}

/// Formats an onboard profile save outcome as a pretty-printed JSON object.
pub fn format_onboard_saved_json(
    outcome: &OnboardSavedOutcome,
) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(outcome)
}

fn format_remapped_target(remapped_to: Option<u16>, buttons: &[ButtonInfo]) -> String {
    let Some(target_cid) = remapped_to else {
        return "-".to_string();
    };
    let target_name = buttons
        .iter()
        .find(|b| b.cid == target_cid)
        .and_then(|b| b.name.as_deref());
    match target_name {
        Some(name) => format!("0x{target_cid:04x} ({name})"),
        None => format!("0x{target_cid:04x}"),
    }
}

/// Formats a device button listing as an aligned English text table.
pub fn format_button_list(report: &ButtonListReport) -> String {
    if report.buttons.is_empty() {
        return format!("No buttons reported for {}.\n", report.device_id);
    }

    let mut rows = Vec::with_capacity(report.buttons.len() + 1);
    rows.push(vec![
        "CID".to_string(),
        "NAME".to_string(),
        "REMAPPABLE".to_string(),
        "GROUP".to_string(),
        "MASK".to_string(),
        "REMAPPED TO".to_string(),
    ]);

    for button in &report.buttons {
        rows.push(vec![
            format!("0x{:04x}", button.cid),
            button.name.clone().unwrap_or_else(|| "-".to_string()),
            if button.remappable { "yes" } else { "no" }.to_string(),
            button.group.to_string(),
            format!("0x{:02x}", button.group_mask),
            format_remapped_target(button.remapped_to, &report.buttons),
        ]);
    }

    format!(
        "Buttons for {}:\n{}",
        report.device_id,
        render_aligned_rows(&rows)
    )
}

/// Formats a device button listing as a pretty-printed JSON object.
pub fn format_button_list_json(report: &ButtonListReport) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(report)
}

fn format_backup_kind(kind: BackupKind) -> &'static str {
    match kind {
        BackupKind::Latest => "latest",
        BackupKind::Baseline => "baseline",
        BackupKind::Custom => "custom",
    }
}

/// Formats a device backup listing as an aligned English text table.
pub fn format_backup_list(report: &BackupListReport) -> String {
    if report.backups.is_empty() {
        return format!("No backups found for {}.\n", report.device_id);
    }

    let mut rows = Vec::with_capacity(report.backups.len() + 1);
    rows.push(vec![
        "KIND".to_string(),
        "CAPTURED AT".to_string(),
        "PATH".to_string(),
    ]);

    for entry in &report.backups {
        rows.push(vec![
            format_backup_kind(entry.kind).to_string(),
            entry.captured_at.clone(),
            entry.path.display().to_string(),
        ]);
    }

    format!(
        "Backups for {}:\n{}",
        report.device_id,
        render_aligned_rows(&rows)
    )
}

/// Formats a device backup listing as a pretty-printed JSON object.
pub fn format_backup_list_json(report: &BackupListReport) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(report)
}

/// Formats a [`SessionError`] for CLI output, appending permission guidance when appropriate.
pub fn format_session_error(err: &SessionError) -> String {
    if matches!(
        err,
        SessionError::Transport(TransportError::PermissionDenied)
    ) {
        format!("{err}\n\n{PERMISSION_DENIED_HINT}")
    } else {
        err.to_string()
    }
}

/// Formats an [`IpcError`] for CLI output, appending permission guidance when appropriate.
pub fn format_ipc_error(err: &IpcError) -> String {
    if matches!(
        err,
        IpcError::Transport(msg) if msg.to_ascii_lowercase().contains("permission denied")
    ) {
        format!("{err}\n\n{PERMISSION_DENIED_HINT}")
    } else {
        err.to_string()
    }
}
