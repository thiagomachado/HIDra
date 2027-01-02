use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Write `payload` to a uniquely named temporary file in `parent_dir`, syncing before returning.
///
/// Removes the temporary file if creation, writing, or syncing fails.
pub(crate) fn write_temp_file(
    parent_dir: &Path,
    payload: &[u8],
    tmp_prefix: &str,
) -> std::io::Result<PathBuf> {
    let seq = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent_dir.join(format!(".tmp-{tmp_prefix}-{}-{seq}", std::process::id()));

    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(payload)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(tmp_path)
}

/// Atomically write `payload` to `path` using a synced temporary file and rename.
///
/// Creates missing parent directories and cleans up the temporary file on any error.
pub fn write_atomic(path: &Path, payload: &[u8], tmp_prefix: &str) -> std::io::Result<()> {
    let parent_dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));

    std::fs::create_dir_all(parent_dir)?;

    let tmp_path = write_temp_file(parent_dir, payload, tmp_prefix)?;
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
}

/// Resolve an XDG base directory, preferring non-empty `xdg` and falling back to
/// `home/<fallback_subdir>`.
pub fn resolve_xdg_dir(
    xdg: Option<&OsStr>,
    home: Option<&OsStr>,
    fallback_subdir: &str,
) -> Option<PathBuf> {
    if let Some(xdg) = xdg.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg));
    }
    home.filter(|v| !v.is_empty())
        .map(|home| PathBuf::from(home).join(fallback_subdir))
}

/// Resolve the HIDra state directory (`$XDG_STATE_HOME/hidra` or `$HOME/.local/state/hidra`).
pub fn resolve_state_dir(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    resolve_xdg_dir(xdg, home, ".local/state").map(|dir| dir.join("hidra"))
}

/// Resolve the HIDra config directory (`$XDG_CONFIG_HOME/hidra` or `$HOME/.config/hidra`).
pub fn resolve_config_dir(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    resolve_xdg_dir(xdg, home, ".config").map(|dir| dir.join("hidra"))
}

/// Resolve the XDG data home directory (`$XDG_DATA_HOME` or `$HOME/.local/share`).
pub fn resolve_data_home(xdg: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    resolve_xdg_dir(xdg, home, ".local/share")
}

#[cfg(test)]
mod tests;
