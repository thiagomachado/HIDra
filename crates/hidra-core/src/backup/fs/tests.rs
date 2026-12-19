use std::ffi::OsStr;
use std::path::PathBuf;

use rstest::rstest;

use super::*;

#[rstest]
#[case::prefers_xdg_over_home(Some("/xdg"), Some("/home/u"), Ok("/xdg/hidra/backups"))]
#[case::empty_xdg_falls_back_to_home(
    Some(""),
    Some("/home/u"),
    Ok("/home/u/.local/state/hidra/backups")
)]
#[case::missing_xdg_falls_back_to_home(
    None,
    Some("/home/u"),
    Ok("/home/u/.local/state/hidra/backups")
)]
#[case::neither_set_returns_unavailable(None, None, Err(BackupError::UnavailableRoot))]
fn fs_backup_store_default_root_prefers_xdg_then_home_then_errors(
    #[case] xdg: Option<&str>,
    #[case] home: Option<&str>,
    #[case] expected: Result<&str, BackupError>,
) {
    assert_eq!(
        resolve_backup_root(xdg.map(OsStr::new), home.map(OsStr::new)),
        expected.map(PathBuf::from)
    );
}

#[rstest]
#[case::canonical_id_replaces_colons_and_at("046d:c547@3-2.3:1", "046d_c547_3-2.3_1")]
#[case::current_dir_dot_normalizes_to_device(".", "device")]
#[case::parent_dir_dots_normalizes_to_device("..", "device")]
fn sanitizes_device_ids_for_filesystem_storage(#[case] raw: &str, #[case] expected: &str) {
    assert_eq!(sanitize_device_id(raw), expected);
}
