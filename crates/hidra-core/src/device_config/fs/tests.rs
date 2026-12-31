use std::ffi::OsStr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use rstest::rstest;

use crate::device_config::{
    DEVICE_CONFIG_SCHEMA_VERSION, DeviceConfigEntry, DeviceConfigError, DeviceConfigFile,
    DeviceConfigStore, FsDeviceConfigStore, is_concrete_category,
};
use crate::model::DeviceType;

use super::resolve_config_path;

static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hidra-device-config-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

fn sample_entry() -> DeviceConfigEntry {
    DeviceConfigEntry {
        vendor_id: 0x046d,
        product_id: 0xc547,
        topology_key: "3-2.3".to_string(),
        slot: Some(1),
        detected_category: Some(DeviceType::Mouse),
        category_override: None,
        last_model: Some("PRO X SUPERLIGHT".to_string()),
        last_manufacturer: Some("Logitech".to_string()),
        last_lighting: None,
        last_buttons: None,
        last_seen_at: "2026-12-21T13:30:00.000Z".to_string(),
    }
}

#[rstest]
#[case::prefers_xdg_over_home(Some("/xdg"), Some("/home/u"), Ok("/xdg/hidra/devices.json"))]
#[case::empty_xdg_falls_back_to_home(
    Some(""),
    Some("/home/u"),
    Ok("/home/u/.local/state/hidra/devices.json")
)]
#[case::missing_xdg_falls_back_to_home(
    None,
    Some("/home/u"),
    Ok("/home/u/.local/state/hidra/devices.json")
)]
#[case::neither_set_returns_unavailable(None, None, Err(DeviceConfigError::UnavailableRoot))]
fn fs_device_config_store_default_path_prefers_xdg_then_home_then_errors(
    #[case] xdg: Option<&str>,
    #[case] home: Option<&str>,
    #[case] expected: Result<&str, DeviceConfigError>,
) {
    assert_eq!(
        resolve_config_path(xdg.map(OsStr::new), home.map(OsStr::new)),
        expected.map(PathBuf::from)
    );
}

#[test]
fn load_returns_none_when_file_does_not_exist() {
    let tmp = TempDir::new("missing");
    let store = FsDeviceConfigStore::new(tmp.path().join("devices.json"));

    assert_eq!(store.load(), Ok(None));
}

#[test]
fn save_creates_parent_dirs_and_round_trips_entries_with_overrides_and_unknown_type() {
    let tmp = TempDir::new("roundtrip");
    let target = tmp.path().join("nested").join("hidra").join("devices.json");
    let store = FsDeviceConfigStore::new(target.clone());

    let mut file = DeviceConfigFile::default();
    assert_eq!(file.schema_version, DEVICE_CONFIG_SCHEMA_VERSION);

    file.devices
        .insert("046d:c547@3-2.3:1".to_string(), sample_entry());
    file.devices.insert(
        "1234:5678@1-2".to_string(),
        DeviceConfigEntry {
            vendor_id: 0x1234,
            product_id: 0x5678,
            topology_key: "1-2".to_string(),
            slot: None,
            detected_category: Some(DeviceType::Unknown(0x99)),
            category_override: Some(DeviceType::Keyboard),
            last_model: Some("Custom Board".to_string()),
            last_manufacturer: Some("Acme".to_string()),
            last_lighting: None,
            last_buttons: None,
            last_seen_at: "2026-12-21T13:31:00.000Z".to_string(),
        },
    );

    let saved_path = store.save(&file).expect("save succeeds");
    assert_eq!(saved_path, target);
    assert_eq!(store.path(), target.as_path());
    assert_eq!(store.load(), Ok(Some(file)));
}

#[rstest]
#[case::corrupt_json("{not valid json")]
#[case::unsupported_schema_version(r#"{"schema_version":99,"devices":{}}"#)]
fn load_rejects_corrupt_json_and_unsupported_schema_version(#[case] raw: &str) {
    let tmp = TempDir::new("invalid");
    let target = tmp.path().join("devices.json");
    std::fs::write(&target, raw).expect("write invalid file");

    let store = FsDeviceConfigStore::new(target.clone());
    match store.load() {
        Err(DeviceConfigError::InvalidFormat { path, .. }) => assert_eq!(path, target),
        other => panic!("expected InvalidFormat, got {other:?}"),
    }
}

#[rstest]
#[case(None, false)]
#[case(Some(DeviceType::Receiver), false)]
#[case(Some(DeviceType::Unknown(0x01)), false)]
#[case(Some(DeviceType::Mouse), true)]
#[case(Some(DeviceType::Gamepad), true)]
#[case(Some(DeviceType::Keyboard), true)]
#[case(Some(DeviceType::Dock), true)]
fn concrete_category_filters_out_none_receiver_and_unknown(
    #[case] device_type: Option<DeviceType>,
    #[case] expected: bool,
) {
    assert_eq!(is_concrete_category(device_type), expected);
}

#[test]
fn effective_category_prefers_override_and_state_eq_ignores_last_seen_at() {
    let base = sample_entry();
    assert_eq!(base.effective_category(), Some(DeviceType::Mouse));

    let mut only_timestamp = base.clone();
    only_timestamp.last_seen_at = "2026-12-22T00:00:00.000Z".to_string();
    assert!(base.state_eq(&only_timestamp));

    let mut with_override = base.clone();
    with_override.category_override = Some(DeviceType::Trackball);
    assert_eq!(
        with_override.effective_category(),
        Some(DeviceType::Trackball)
    );
    assert!(!base.state_eq(&with_override));

    let mut changed_model = base.clone();
    changed_model.last_model = Some("PRO X SUPERLIGHT 2".to_string());
    assert!(!base.state_eq(&changed_model));
}

#[test]
fn device_config_entry_defaults_missing_last_buttons() {
    let raw = r#"{
        "vendor_id": 1133,
        "product_id": 50503,
        "topology_key": "3-2.3",
        "slot": 1,
        "detected_category": "Mouse",
        "category_override": null,
        "last_model": "PRO X SUPERLIGHT",
        "last_manufacturer": "Logitech",
        "last_seen_at": "2026-12-21T13:30:00.000Z"
    }"#;
    let entry: DeviceConfigEntry = serde_json::from_str(raw).expect("deserialize legacy entry");
    assert_eq!(entry.last_buttons, None);
}

#[test]
fn device_config_entry_roundtrips_last_buttons_and_state_eq() {
    use crate::backup::ButtonMappingState;

    let mut entry = sample_entry();
    let base = entry.clone();
    entry.last_buttons = Some(vec![ButtonMappingState {
        cid: 0x0053,
        reporting_flags: 0,
        remapped_to: Some(0x0056),
    }]);

    assert!(!base.state_eq(&entry));

    let json = serde_json::to_string(&entry).expect("serialize entry");
    let decoded: DeviceConfigEntry = serde_json::from_str(&json).expect("deserialize entry");
    assert_eq!(decoded, entry);
    assert!(decoded.state_eq(&entry));
}
