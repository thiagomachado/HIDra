mod common;

use hidra_core::session::{ButtonInfo, SessionError, resolve_button_spec};
use rstest::{fixture, rstest};

#[fixture]
fn sample_buttons() -> Vec<ButtonInfo> {
    vec![
        ButtonInfo {
            cid: 0x0050,
            name: Some("left-click".to_string()),
            task_id: None,
            remappable: true,
            group: 1,
            group_mask: 1,
            reporting_flags: 0,
            remapped_to: None,
        },
        ButtonInfo {
            cid: 0x0053,
            name: Some("back".to_string()),
            task_id: None,
            remappable: true,
            group: 1,
            group_mask: 1,
            reporting_flags: 0,
            remapped_to: None,
        },
        ButtonInfo {
            cid: 0x0099,
            name: None,
            task_id: None,
            remappable: false,
            group: 0,
            group_mask: 0,
            reporting_flags: 0,
            remapped_to: None,
        },
    ]
}

#[rstest]
#[case::lowercase_hex("0x0053", Ok(0x0053))]
#[case::uppercase_hex_short("0X53", Ok(0x0053))]
#[case::decimal("83", Ok(0x0053))]
#[case::exact_slug("back", Ok(0x0053))]
#[case::uppercase_underscore_slug("LEFT_CLICK", Ok(0x0050))]
#[case::padded_space_slug(" left click ", Ok(0x0050))]
#[case::unnamed_button_hex("0x0099", Ok(0x0099))]
#[case::unknown_hex("0x9999", Err(SessionError::ButtonNotFound { spec: "0x9999".to_string() }))]
#[case::unknown_decimal("9999", Err(SessionError::ButtonNotFound { spec: "9999".to_string() }))]
#[case::unknown_slug("missing", Err(SessionError::ButtonNotFound { spec: "missing".to_string() }))]
#[case::empty_spec("", Err(SessionError::ButtonNotFound { spec: String::new() }))]
fn resolve_button_spec_accepts_hex_decimal_normalized_slug_and_rejects_missing(
    sample_buttons: Vec<ButtonInfo>,
    #[case] spec: &str,
    #[case] expected: Result<u16, SessionError>,
) {
    assert_eq!(resolve_button_spec(spec, &sample_buttons), expected);
}
