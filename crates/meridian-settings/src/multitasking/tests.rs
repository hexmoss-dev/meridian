use super::show_touch_gestures;

#[test]
fn touch_gestures_section_is_gated_on_touchscreen_handheld_or_enabled() {
    assert!(!show_touch_gestures(false, false, false));
    assert!(show_touch_gestures(true, false, false));
    assert!(show_touch_gestures(false, true, false));
    assert!(show_touch_gestures(false, false, true));
    assert!(show_touch_gestures(true, true, true));
}
