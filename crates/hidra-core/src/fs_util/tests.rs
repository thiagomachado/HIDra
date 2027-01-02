use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rstest::rstest;

use super::{
    resolve_config_dir, resolve_data_home, resolve_state_dir, resolve_xdg_dir, write_atomic,
};

static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "hidra-core-fs-util-test-{label}-{}-{seq}",
        std::process::id()
    ))
}

#[test]
fn test_write_atomic_creates_parent_and_leaves_no_tmp_files() {
    let dir = temp_dir("creates-parent");
    let nested = dir.join("deep").join("nested");
    let target = nested.join("payload.bin");
    let payload = b"hello atomic world";

    write_atomic(&target, payload, "test").expect("write_atomic should succeed");

    assert_eq!(std::fs::read(&target).expect("read target"), payload);

    let entries: Vec<String> = std::fs::read_dir(&nested)
        .expect("read nested dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(!entries.iter().any(|name| name.starts_with(".tmp-")));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn test_write_atomic_cleans_up_tmp_on_rename_error() {
    let dir = temp_dir("rename-error");
    let target = dir.join("existing-dir");
    std::fs::create_dir_all(&target).expect("create target dir");

    let err = write_atomic(&target, b"data", "rename-fail")
        .expect_err("renaming temp file onto an existing directory must fail");
    assert!(
        err.kind() == std::io::ErrorKind::IsADirectory
            || err.kind() == std::io::ErrorKind::DirectoryNotEmpty
            || err.kind() == std::io::ErrorKind::PermissionDenied
            || err.kind() == std::io::ErrorKind::AlreadyExists
            || err.raw_os_error().is_some(),
        "unexpected error: {err:?}"
    );

    let entries: Vec<String> = std::fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        !entries.iter().any(|name| name.starts_with(".tmp-")),
        "leftover tmp files found: {entries:?}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[rstest]
#[case(Some("/xdg"), Some("/home"), Some("/xdg"))]
#[case(Some("/xdg"), Some(""), Some("/xdg"))]
#[case(Some("/xdg"), None, Some("/xdg"))]
#[case(Some(""), Some("/home"), Some("/home/.fallback"))]
#[case(None, Some("/home"), Some("/home/.fallback"))]
#[case(Some(""), Some(""), None)]
#[case(None, Some(""), None)]
#[case(Some(""), None, None)]
#[case(None, None, None)]
fn test_resolve_xdg_dir_prefers_non_empty_xdg_then_home_then_none(
    #[case] xdg: Option<&str>,
    #[case] home: Option<&str>,
    #[case] expected: Option<&str>,
) {
    let actual = resolve_xdg_dir(xdg.map(OsStr::new), home.map(OsStr::new), ".fallback");
    assert_eq!(actual, expected.map(PathBuf::from));
}

#[test]
fn test_resolve_state_config_and_data_dirs() {
    let xdg = Some(OsStr::new("/custom/xdg"));
    let home = Some(OsStr::new("/home/alice"));

    assert_eq!(
        resolve_state_dir(xdg, home),
        Some(PathBuf::from("/custom/xdg/hidra"))
    );
    assert_eq!(
        resolve_state_dir(None, home),
        Some(PathBuf::from("/home/alice/.local/state/hidra"))
    );
    assert_eq!(resolve_state_dir(None, None), None);

    assert_eq!(
        resolve_config_dir(xdg, home),
        Some(PathBuf::from("/custom/xdg/hidra"))
    );
    assert_eq!(
        resolve_config_dir(None, home),
        Some(PathBuf::from("/home/alice/.config/hidra"))
    );
    assert_eq!(resolve_config_dir(None, None), None);

    assert_eq!(
        resolve_data_home(xdg, home),
        Some(PathBuf::from("/custom/xdg"))
    );
    assert_eq!(
        resolve_data_home(None, home),
        Some(PathBuf::from("/home/alice/.local/share"))
    );
    assert_eq!(resolve_data_home(None, None), None);
}
