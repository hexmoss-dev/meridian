use super::*;

#[test]
fn pointer_output_failure_only_emits_record_failed_for_recordings() {
    assert!(PointerAction::Keep(Keep::Both).failure_message().is_none());
    assert!(PointerAction::Keep(Keep::Copy).failure_message().is_none());
    assert!(PointerAction::Keep(Keep::Save).failure_message().is_none());
    assert!(matches!(
        PointerAction::RecordDisplay.failure_message(),
        Some(Message::RecordFailed)
    ));
    assert!(matches!(
        PointerAction::RecordDisplay.into_then("DP-1".to_owned()),
        Then::Record(Source::Display {
            connector,
            area: None,
        }) if connector == "DP-1"
    ));
    assert!(matches!(
        PointerAction::Keep(Keep::Both).into_then("DP-1".to_owned()),
        Then::Keep(Keep::Both)
    ));
}
