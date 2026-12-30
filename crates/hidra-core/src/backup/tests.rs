use std::time::{Duration, UNIX_EPOCH};

use rstest::rstest;

use super::*;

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

#[test]
fn structured_snapshot_deserializes_legacy_json_without_lighting() {
    assert_eq!(SNAPSHOT_SCHEMA_VERSION, 1);
    let legacy_json = r#"{"dpi":1600,"polling_rate_hz":1000,"active_profile_slot":1,"profile_mode":"Onboard","buttons":[]}"#;
    let snapshot: StructuredSnapshot =
        serde_json::from_str(legacy_json).expect("deserialize legacy StructuredSnapshot");
    assert_eq!(snapshot.dpi, Some(1600));
    assert_eq!(snapshot.lighting, None);
}
