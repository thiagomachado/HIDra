use std::ffi::OsStr;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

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
#[case::unix_epoch(0, "1970-01-01T00:00:00.000Z")]
#[case::known_utc_date(1_797_687_612_481, "2026-12-19T13:40:12.481Z")]
fn formats_utc_iso_timestamp_for_epoch_and_known_date(
    #[case] millis_since_epoch: u64,
    #[case] expected: &str,
) {
    assert_eq!(
        format_utc_iso_timestamp(UNIX_EPOCH + Duration::from_millis(millis_since_epoch)),
        expected
    );
}

#[rstest]
#[case::canonical_id_replaces_colons_and_at("046d:c547@3-2.3:1", "046d_c547_3-2.3_1")]
#[case::current_dir_dot_normalizes_to_device(".", "device")]
#[case::parent_dir_dots_normalizes_to_device("..", "device")]
fn sanitizes_device_ids_for_filesystem_storage(#[case] raw: &str, #[case] expected: &str) {
    assert_eq!(sanitize_device_id(raw), expected);
}
