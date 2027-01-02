mod discovery;
mod inspect;
mod session;

#[cfg(test)]
mod tests;

use hidra_core::capabilities::{LightingEffect, ProfileMode};
use hidra_core::model::{DeviceProtocol, ProbeWarning};

#[cfg(test)]
use discovery::format_bcd_device;
pub use discovery::{format_json, format_table};
pub use inspect::{
    format_inspection, format_inspection_json, format_lighting_report, format_lighting_report_json,
};
pub use session::{
    format_backup_list, format_backup_list_json, format_button_list, format_button_list_json,
    format_commit_report, format_commit_report_json, format_ipc_error, format_onboard_saved,
    format_onboard_saved_json, format_restore_report, format_restore_report_json,
    format_session_error,
};

pub(super) const PERMISSION_DENIED_HINT: &str = "Note: Permission denied when querying one or more HID devices. Install and enable the hidrad daemon (`sudo make install-daemon`) or reload udev rules (`sudo udevadm trigger --subsystem-match=hidraw`) to enable full device queries.";

pub(super) fn format_protocol(protocol: &DeviceProtocol, verbose: bool) -> String {
    match protocol {
        DeviceProtocol::Vendor { name, version } => {
            if verbose {
                version.clone().unwrap_or_else(|| name.clone())
            } else {
                name.clone()
            }
        }
        DeviceProtocol::UsbHid => "USB/HID".to_string(),
        DeviceProtocol::XInput => "XInput".to_string(),
        DeviceProtocol::UsbVideo => "USB/Video".to_string(),
    }
}

pub(super) fn format_warning(warning: Option<&ProbeWarning>) -> String {
    match warning {
        None => "-".to_string(),
        Some(ProbeWarning::PermissionDenied) => "Permission denied".to_string(),
        Some(ProbeWarning::NoRespondingDevices) => "No responding devices".to_string(),
        Some(ProbeWarning::ProbeTimeout) => "Probe timed out".to_string(),
        Some(ProbeWarning::ProtocolError(msg)) => format!("Protocol error: {msg}"),
    }
}

pub(super) fn render_aligned_rows(rows: &[Vec<String>]) -> String {
    let col_count = rows.first().map_or(0, Vec::len);
    if col_count == 0 {
        return String::new();
    }

    let mut widths = vec![0usize; col_count];
    for row in rows {
        for (idx, cell) in row.iter().enumerate() {
            widths[idx] = widths[idx].max(cell.chars().count());
        }
    }

    let mut out = String::new();
    for row in rows {
        for (idx, cell) in row.iter().enumerate() {
            if idx + 1 < col_count {
                let pad = widths[idx].saturating_sub(cell.chars().count());
                out.push_str(cell);
                for _ in 0..pad {
                    out.push(' ');
                }
                out.push_str("  ");
            } else {
                out.push_str(cell);
            }
        }
        out.push('\n');
    }
    out
}

pub(super) fn push_kv_width(
    out: &mut String,
    indent: &str,
    width: usize,
    label: &str,
    value: &str,
) {
    out.push_str(&format!("{indent}{label:<width$}{value}\n"));
}

pub(super) fn push_kv(out: &mut String, indent: &str, label: &str, value: &str) {
    push_kv_width(out, indent, 14, label, value);
}

pub(super) fn format_profile_mode(mode: ProfileMode) -> String {
    match mode {
        ProfileMode::Onboard => "Onboard".to_string(),
        ProfileMode::Host => "Host".to_string(),
        ProfileMode::Unknown(code) => format!("Unknown ({code})"),
    }
}

pub(super) fn format_lighting_effect(effect: LightingEffect) -> &'static str {
    match effect {
        LightingEffect::Off => "Off",
        LightingEffect::Static => "Static",
        LightingEffect::Breathing => "Breathing",
        LightingEffect::Wave => "Wave",
        LightingEffect::Spectrum => "Spectrum",
        LightingEffect::Reactive => "Reactive",
    }
}
