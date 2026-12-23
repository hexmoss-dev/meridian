use super::*;

#[test]
fn serials_in_a_run_are_all_known() {
    let serials = Serials::default();
    for serial in 10..=14 {
        serials.note(Serial::from(serial));
    }
    serials.note(Serial::from(20));
    assert!((10..=14).all(|serial| serials.sent(Serial::from(serial))));
    assert!(serials.sent(Serial::from(20)));
    assert!(!serials.sent(Serial::from(15)));
    assert!(!serials.sent(Serial::from(9)));
}

#[test]
fn a_run_carries_on_past_the_wrap() {
    let serials = Serials::default();
    serials.note(Serial::from(u32::MAX));
    serials.note(Serial::from(0));
    assert!(serials.sent(Serial::from(u32::MAX)));
    assert!(serials.sent(Serial::from(0)));
    assert!(!serials.sent(Serial::from(1)));
}

#[test]
fn the_oldest_runs_are_forgotten() {
    let serials = Serials::default();
    for run in 0..=KEPT as u32 {
        serials.note(Serial::from(run * 2));
    }
    assert!(!serials.sent(Serial::from(0)));
    assert!(serials.sent(Serial::from(2)));
}
