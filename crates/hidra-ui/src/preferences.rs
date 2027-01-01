use std::ffi::OsStr;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::theme::ThemeMode;

/// Schema version written into `ui-preferences.json`.
pub const UI_PREFERENCES_SCHEMA_VERSION: u32 = 1;

const PREFERENCES_FILENAME: &str = "ui-preferences.json";
static TMP_FILE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Persisted UI preferences for `hidra-ui`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UiPreferences {
    pub schema_version: u32,
    pub theme: ThemeMode,
}

impl Default for UiPreferences {
    fn default() -> Self {
        Self {
            schema_version: UI_PREFERENCES_SCHEMA_VERSION,
            theme: ThemeMode::default(),
        }
    }
}

/// Resolves the `ui-preferences.json` path from `$XDG_CONFIG_HOME` or `$HOME`.
pub fn resolve_preferences_path(
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Option<PathBuf> {
    if let Some(xdg) = xdg_config_home.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("hidra").join(PREFERENCES_FILENAME));
    }
    home.filter(|v| !v.is_empty()).map(|home| {
        PathBuf::from(home)
            .join(".config")
            .join("hidra")
            .join(PREFERENCES_FILENAME)
    })
}

/// Resolves the default `ui-preferences.json` path using current environment variables.
pub fn default_preferences_path() -> Option<PathBuf> {
    resolve_preferences_path(
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// Loads UI preferences from `path`, falling back to [`UiPreferences::default`] on any error.
pub fn load_preferences(path: &Path) -> UiPreferences {
    let Ok(bytes) = std::fs::read(path) else {
        return UiPreferences::default();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

/// Writes UI preferences atomically to `path`, creating missing parent directories.
pub fn save_preferences(path: &Path, prefs: &UiPreferences) -> std::io::Result<()> {
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => {
            std::fs::create_dir_all(p)?;
            p
        }
        _ => Path::new("."),
    };

    let payload = serde_json::to_vec_pretty(prefs).map_err(std::io::Error::other)?;
    let seq = TMP_FILE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".tmp-ui-prefs-{}-{seq}", std::process::id()));

    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(&payload)?;
        file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(())
}

/// Loads preferences from [`default_preferences_path`], falling back to [`UiPreferences::default`].
pub fn load_default_preferences() -> UiPreferences {
    default_preferences_path()
        .map(|path| load_preferences(&path))
        .unwrap_or_default()
}

/// Saves preferences to [`default_preferences_path`] when available.
pub fn save_default_preferences(prefs: &UiPreferences) -> std::io::Result<()> {
    let Some(path) = default_preferences_path() else {
        return Ok(());
    };
    save_preferences(&path, prefs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::ThemeMode;
    use std::ffi::OsStr;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let seq = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "hidra-ui-prefs-test-{label}-{}-{seq}",
            std::process::id()
        ))
    }

    #[test]
    fn test_preferences_round_trip_dark_and_light() {
        let dir = temp_dir("round-trip");
        let path = dir.join("ui-preferences.json");

        let dark = UiPreferences {
            schema_version: UI_PREFERENCES_SCHEMA_VERSION,
            theme: ThemeMode::Dark,
        };
        save_preferences(&path, &dark).expect("save dark");
        let raw_dark = std::fs::read_to_string(&path).expect("read dark raw");
        assert!(raw_dark.contains("\"theme\": \"dark\""));
        assert_eq!(load_preferences(&path), dark);

        let light = UiPreferences {
            schema_version: UI_PREFERENCES_SCHEMA_VERSION,
            theme: ThemeMode::Light,
        };
        save_preferences(&path, &light).expect("save light");
        let raw_light = std::fs::read_to_string(&path).expect("read light raw");
        assert!(raw_light.contains("\"theme\": \"light\""));
        assert_eq!(load_preferences(&path), light);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_preferences_missing_or_invalid_falls_back_to_dark() {
        let dir = temp_dir("fallback");
        let missing = dir.join("missing.json");
        assert_eq!(load_preferences(&missing), UiPreferences::default());
        assert_eq!(load_preferences(&missing).theme, ThemeMode::Dark);

        std::fs::create_dir_all(&dir).expect("create dir");
        let corrupt = dir.join("corrupt.json");
        std::fs::write(&corrupt, "{not json").expect("write corrupt");
        assert_eq!(load_preferences(&corrupt), UiPreferences::default());
        assert_eq!(load_preferences(&corrupt).theme, ThemeMode::Dark);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_resolve_preferences_path_prefers_xdg_over_home() {
        assert_eq!(
            resolve_preferences_path(
                Some(OsStr::new("/tmp/xdg-cfg")),
                Some(OsStr::new("/home/user"))
            ),
            Some(PathBuf::from("/tmp/xdg-cfg/hidra/ui-preferences.json"))
        );
        assert_eq!(
            resolve_preferences_path(Some(OsStr::new("")), Some(OsStr::new("/home/user"))),
            Some(PathBuf::from(
                "/home/user/.config/hidra/ui-preferences.json"
            ))
        );
        assert_eq!(
            resolve_preferences_path(None, Some(OsStr::new("/home/user"))),
            Some(PathBuf::from(
                "/home/user/.config/hidra/ui-preferences.json"
            ))
        );
        assert_eq!(resolve_preferences_path(None, None), None);
    }

    #[test]
    fn test_save_preferences_creates_parent_dirs_atomically() {
        let dir = temp_dir("atomic");
        let nested = dir.join("deep").join("nested");
        let path = nested.join("ui-preferences.json");

        let prefs = UiPreferences {
            schema_version: UI_PREFERENCES_SCHEMA_VERSION,
            theme: ThemeMode::Light,
        };
        save_preferences(&path, &prefs).expect("save nested");
        assert!(path.exists());
        assert_eq!(load_preferences(&path), prefs);

        let entries: Vec<String> = std::fs::read_dir(&nested)
            .expect("read nested dir")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(!entries.iter().any(|name| name.starts_with(".tmp-")));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_save_preferences_handles_bare_filename_parent() {
        let dir = temp_dir("bare-filename");
        std::fs::create_dir_all(&dir).expect("create dir");
        let original_cwd = std::env::current_dir().expect("get cwd");
        let result = std::panic::catch_unwind(|| {
            std::env::set_current_dir(&dir).expect("set cwd");
            save_preferences(
                Path::new("ui-preferences.json"),
                &UiPreferences {
                    schema_version: UI_PREFERENCES_SCHEMA_VERSION,
                    theme: ThemeMode::Light,
                },
            )
            .expect("save bare filename");
            assert_eq!(
                load_preferences(Path::new("ui-preferences.json")).theme,
                ThemeMode::Light
            );
        });
        let _ = std::env::set_current_dir(original_cwd);
        let _ = std::fs::remove_dir_all(&dir);
        result.expect("bare filename test panicked");
    }
}
