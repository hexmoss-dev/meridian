use super::*;

#[test]
fn the_hours_can_run_past_midnight() {
    let (ten_pm, seven_am) = (22 * 60, 7 * 60);
    assert!(within(23 * 60, ten_pm, seven_am));
    assert!(within(3 * 60, ten_pm, seven_am));
    assert!(!within(seven_am, ten_pm, seven_am));
    assert!(!within(12 * 60, ten_pm, seven_am));
    assert!(within(13 * 60, 12 * 60, 14 * 60));
    assert!(!within(15 * 60, 12 * 60, 14 * 60));
    assert!(!within(12 * 60, 12 * 60, 12 * 60));
}
