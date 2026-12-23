use super::{Field, Shift, shift_for_field};

fn active_field(before: &str, capitalized: bool) -> Field {
    Field {
        active: true,
        capitalized,
        before: before.to_owned(),
        ..Field::default()
    }
}

#[test]
fn shift_once_persists_across_same_field_events_and_resets_on_focus_change() {
    assert_eq!(
        shift_for_field(Shift::Once, &active_field("hello ", true), false),
        Shift::Once,
        "in-place surrounding_text mid-sentence must keep Shift::Once"
    );
    assert_eq!(
        shift_for_field(Shift::Once, &active_field("hello. ", true), false),
        Shift::Once,
        "in-place surrounding_text at sentence start must keep Shift::Once"
    );
    assert_eq!(
        shift_for_field(Shift::Once, &active_field("hello", false), false),
        Shift::Once,
        "in-place content_type update must keep Shift::Once"
    );

    assert_eq!(
        shift_for_field(Shift::Off, &active_field("hello. ", true), false),
        Shift::Capital,
        "in-place sentence boundary still auto-capitalizes from Shift::Off"
    );
    assert_eq!(
        shift_for_field(Shift::Capital, &active_field("hello", true), false),
        Shift::Off,
        "in-place mid-sentence cursor still drops Shift::Capital to Shift::Off"
    );

    assert_eq!(
        shift_for_field(Shift::Once, &active_field("", true), true),
        Shift::Capital,
        "switching to a capitalized field at start resets Shift::Once to Shift::Capital"
    );
    assert_eq!(
        shift_for_field(Shift::Once, &active_field("abc", false), true),
        Shift::Off,
        "switching to a non-capitalized field resets Shift::Once to Shift::Off"
    );
    assert_eq!(
        shift_for_field(Shift::Once, &Field::default(), true),
        Shift::Off,
        "deactivating the field resets Shift::Once to Shift::Off"
    );
    assert_eq!(
        shift_for_field(Shift::Locked, &Field::default(), true),
        Shift::Locked,
        "Shift::Locked persists across field switches and deactivation"
    );
}
