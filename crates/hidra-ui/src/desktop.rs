use iced::{Size, window};

use crate::{app, assets};

/// Application ID shared between the Wayland `xdg_toplevel` `app_id`, X11 `WM_CLASS`,
/// and the Linux `.desktop` entry so desktop environments (KDE Plasma, GNOME, etc.)
/// resolve the HIDra window and taskbar icon.
pub const APP_ID: &str = "hidra-ui";

/// Builds the main window settings, including the embedded window icon and Linux `application_id`.
pub fn window_settings() -> window::Settings {
    #[cfg(target_os = "linux")]
    let platform_specific = window::settings::PlatformSpecific {
        application_id: APP_ID.to_owned(),
        ..Default::default()
    };

    #[cfg(not(target_os = "linux"))]
    let platform_specific = Default::default();

    window::Settings {
        size: Size::new(app::INITIAL_WINDOW_WIDTH, app::INITIAL_WINDOW_HEIGHT),
        min_size: Some(Size::new(app::MIN_WINDOW_WIDTH, app::MIN_WINDOW_HEIGHT)),
        decorations: true,
        icon: assets::window_icon(),
        platform_specific,
        ..Default::default()
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::APP_ID;
    use crate::assets;

    const SYSTEM_APPLICATIONS_DIRS: &[&str] =
        &["/usr/share/applications", "/usr/local/share/applications"];

    /// Best-effort registration of the user-local XDG icon and `.desktop` file on Linux.
    ///
    /// On Wayland (e.g. KDE Plasma / KWin), `winit` does not transmit pixel-buffer window icons;
    /// compositors instead resolve the window and taskbar icon via `<app_id>.desktop`.
    pub fn ensure_desktop_integration() {
        let system_dirs: Vec<&Path> = SYSTEM_APPLICATIONS_DIRS.iter().map(Path::new).collect();
        if has_system_desktop_entry(&system_dirs) {
            return;
        }

        let Some(data_home) = resolve_xdg_data_home(
            std::env::var_os("XDG_DATA_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        ) else {
            return;
        };

        let Ok(exe_path) = std::env::current_exe() else {
            return;
        };

        if let Ok(changed) =
            install_user_desktop_entry(&data_home, &exe_path, assets::app_icon_png())
            && changed
        {
            refresh_kde_service_cache();
        }
    }

    pub(super) fn has_system_desktop_entry(system_dirs: &[&Path]) -> bool {
        let filename = format!("{APP_ID}.desktop");
        system_dirs.iter().any(|dir| dir.join(&filename).is_file())
    }

    pub(super) fn resolve_xdg_data_home(
        xdg_data_home: Option<&std::ffi::OsStr>,
        home: Option<&std::ffi::OsStr>,
    ) -> Option<PathBuf> {
        if let Some(dir) = xdg_data_home
            && !dir.is_empty()
        {
            return Some(PathBuf::from(dir));
        }

        home.filter(|dir| !dir.is_empty())
            .map(|dir| PathBuf::from(dir).join(".local").join("share"))
    }

    pub(super) fn format_exec_path(exe_path: &Path) -> String {
        let raw = exe_path.to_string_lossy();
        let needs_quoting = raw.is_empty()
            || raw.chars().any(|ch| {
                matches!(
                    ch,
                    ' ' | '\t'
                        | '\n'
                        | '"'
                        | '\''
                        | '\\'
                        | '>'
                        | '<'
                        | '~'
                        | '|'
                        | '&'
                        | ';'
                        | '$'
                        | '*'
                        | '?'
                        | '#'
                        | '('
                        | ')'
                        | '`'
                )
            });

        if !needs_quoting {
            return raw.into_owned();
        }

        let mut escaped = String::with_capacity(raw.len() + 2);
        escaped.push('"');
        for ch in raw.chars() {
            if matches!(ch, '"' | '`' | '$' | '\\') {
                escaped.push('\\');
            }
            escaped.push(ch);
        }
        escaped.push('"');
        escaped
    }

    pub(super) fn render_desktop_entry(exe_path: &Path, icon_path: &Path) -> String {
        format!(
            "[Desktop Entry]\n\
             Type=Application\n\
             Name=HIDra\n\
             Comment=Open-source HID peripheral configurator\n\
             Exec={exec}\n\
             Icon={icon}\n\
             Terminal=false\n\
             Categories=Utility;Settings;HardwareSettings;\n\
             StartupWMClass={app_id}\n\
             NoDisplay=true\n",
            exec = format_exec_path(exe_path),
            icon = icon_path.to_string_lossy(),
            app_id = APP_ID,
        )
    }

    /// Installs or updates the user-local icon PNG and `.desktop` entry under `data_home`.
    /// Returns `Ok(true)` if any file was created or updated, `Ok(false)` if already up to date.
    pub(super) fn install_user_desktop_entry(
        data_home: &Path,
        exe_path: &Path,
        icon_png: &[u8],
    ) -> io::Result<bool> {
        let icon_dir = data_home
            .join("icons")
            .join("hicolor")
            .join("256x256")
            .join("apps");
        let icon_path = icon_dir.join(format!("{APP_ID}.png"));
        let icon_changed = write_if_changed(&icon_path, icon_png)?;

        let apps_dir = data_home.join("applications");
        let desktop_path = apps_dir.join(format!("{APP_ID}.desktop"));
        let desktop_content = render_desktop_entry(exe_path, &icon_path);
        let desktop_changed = write_if_changed(&desktop_path, desktop_content.as_bytes())?;

        Ok(icon_changed || desktop_changed)
    }

    fn write_if_changed(path: &Path, expected: &[u8]) -> io::Result<bool> {
        if let Ok(existing) = fs::read(path)
            && existing == expected
        {
            return Ok(false);
        }

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, expected)?;
        Ok(true)
    }

    fn refresh_kde_service_cache() {
        let _ = Command::new("kbuildsycoca6").output();
    }
}

#[cfg(target_os = "linux")]
pub use linux::ensure_desktop_integration;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_window_settings_configures_icon_and_linux_app_id() {
        let settings = window_settings();
        assert!(settings.icon.is_some());
        #[cfg(target_os = "linux")]
        assert_eq!(settings.platform_specific.application_id, APP_ID);
    }

    #[cfg(target_os = "linux")]
    mod linux_tests {
        use std::ffi::OsStr;
        use std::fs;
        use std::path::{Path, PathBuf};
        use std::time::{SystemTime, UNIX_EPOCH};

        use super::super::APP_ID;
        use super::super::linux::{
            format_exec_path, has_system_desktop_entry, install_user_desktop_entry,
            render_desktop_entry, resolve_xdg_data_home,
        };

        struct TempDir(PathBuf);

        impl TempDir {
            fn new(label: &str) -> Self {
                let nanos = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos();
                let path = std::env::temp_dir().join(format!(
                    "hidra-ui-desktop-test-{label}-{}-{nanos}",
                    std::process::id()
                ));
                fs::create_dir_all(&path).unwrap();
                Self(path)
            }

            fn path(&self) -> &Path {
                &self.0
            }
        }

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        #[test]
        fn test_resolve_xdg_data_home_prefers_xdg_then_falls_back_to_home() {
            assert_eq!(
                resolve_xdg_data_home(
                    Some(OsStr::new("/custom/data")),
                    Some(OsStr::new("/home/user")),
                ),
                Some(PathBuf::from("/custom/data"))
            );
            assert_eq!(
                resolve_xdg_data_home(Some(OsStr::new("")), Some(OsStr::new("/home/user"))),
                Some(PathBuf::from("/home/user/.local/share"))
            );
            assert_eq!(
                resolve_xdg_data_home(None, Some(OsStr::new("/home/user"))),
                Some(PathBuf::from("/home/user/.local/share"))
            );
            assert_eq!(resolve_xdg_data_home(None, None), None);
        }

        #[test]
        fn test_format_exec_path_quotes_special_characters() {
            assert_eq!(
                format_exec_path(Path::new("/usr/bin/hidra-ui")),
                "/usr/bin/hidra-ui"
            );
            assert_eq!(
                format_exec_path(Path::new("/home/user/My Projects/hidra-ui")),
                "\"/home/user/My Projects/hidra-ui\""
            );
        }

        #[test]
        fn test_render_desktop_entry_binds_icon_and_wm_class() {
            let entry = render_desktop_entry(
                Path::new("/opt/hidra/hidra-ui"),
                Path::new("/home/user/.local/share/icons/hicolor/256x256/apps/hidra-ui.png"),
            );
            assert!(entry.contains("Name=HIDra\n"));
            assert!(entry.contains("Exec=/opt/hidra/hidra-ui\n"));
            assert!(entry.contains(
                "Icon=/home/user/.local/share/icons/hicolor/256x256/apps/hidra-ui.png\n"
            ));
            assert!(entry.contains(&format!("StartupWMClass={APP_ID}\n")));
            assert!(entry.contains("NoDisplay=true\n"));
        }

        #[test]
        fn test_install_user_desktop_entry_creates_files_and_is_idempotent() {
            let temp = TempDir::new("install");
            let exe_a = Path::new("/tmp/hidra-a/hidra-ui");
            let exe_b = Path::new("/tmp/hidra-b/hidra-ui");
            let fake_png = b"\x89PNG\r\n\x1a\nfake-icon-bytes";

            let changed_first = install_user_desktop_entry(temp.path(), exe_a, fake_png).unwrap();
            assert!(changed_first);

            let icon_path = temp
                .path()
                .join("icons/hicolor/256x256/apps")
                .join(format!("{APP_ID}.png"));
            let desktop_path = temp
                .path()
                .join("applications")
                .join(format!("{APP_ID}.desktop"));

            assert_eq!(fs::read(&icon_path).unwrap(), fake_png);
            let desktop_text = fs::read_to_string(&desktop_path).unwrap();
            assert!(desktop_text.contains(&format!("Icon={}\n", icon_path.to_string_lossy())));
            assert!(desktop_text.contains("Exec=/tmp/hidra-a/hidra-ui\n"));

            let changed_second = install_user_desktop_entry(temp.path(), exe_a, fake_png).unwrap();
            assert!(!changed_second);

            let changed_third = install_user_desktop_entry(temp.path(), exe_b, fake_png).unwrap();
            assert!(changed_third);
            let updated_text = fs::read_to_string(&desktop_path).unwrap();
            assert!(updated_text.contains("Exec=/tmp/hidra-b/hidra-ui\n"));
        }

        #[test]
        fn test_has_system_desktop_entry_detects_existing_system_file() {
            let temp = TempDir::new("system");
            assert!(!has_system_desktop_entry(&[temp.path()]));

            fs::write(
                temp.path().join(format!("{APP_ID}.desktop")),
                "[Desktop Entry]\nName=HIDra\n",
            )
            .unwrap();
            assert!(has_system_desktop_entry(&[temp.path()]));
        }
    }
}
