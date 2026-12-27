use super::*;

#[test]
fn a_lit_display_keeps_the_crtc_driving_it() {
    assert_eq!(pair(&[0b11], &[Some(1)], 0), [(0, 1)]);
}

#[test]
fn a_connector_with_one_possible_crtc_gets_it_from_one_with_more() {
    // The first could take either; greedily it would take CRTC 0 and
    // leave the second, which can only have 0, without one.
    assert_eq!(pair(&[0b11, 0b01], &[None, None], 0), [(0, 1), (1, 0)]);
}

#[test]
fn a_lit_display_is_moved_only_when_another_has_no_other_way() {
    assert_eq!(pair(&[0b11, 0b01], &[Some(0), None], 0), [(0, 1), (1, 0)]);
    assert_eq!(pair(&[0b11, 0b11], &[Some(0), None], 0), [(0, 0), (1, 1)]);
}

#[test]
fn taken_crtcs_are_left_out_and_more_connectors_than_crtcs_leave_some_unpaired() {
    assert_eq!(pair(&[0b11, 0b11], &[None, None], 0b01), [(0, 1)]);
    assert_eq!(pair(&[0b1, 0b1, 0b1], &[None, None, None], 0).len(), 1);
}

#[test]
fn pair_handles_shorter_current_slice_without_panicking() {
    assert_eq!(pair(&[0b01, 0b10], &[Some(0)], 0), [(0, 0), (1, 1)]);
    assert_eq!(pair(&[0b11, 0b01], &[], 0), [(0, 1), (1, 0)]);
}
