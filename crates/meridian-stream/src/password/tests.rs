use super::*;

const DEVICE: &[u8] = b"a device";

#[test]
fn a_device_waits_after_three_wrong_and_twice_as_long_the_next_time() {
    let mut guesses = Guesses::default();
    let now = Instant::now();
    assert_eq!(guesses.wrong(DEVICE, now), 2);
    assert_eq!(guesses.wrong(DEVICE, now), 1);
    assert!(guesses.may_try(DEVICE, now));
    assert_eq!(guesses.wrong(DEVICE, now), 0);
    assert!(!guesses.may_try(DEVICE, now));
    let later = now + FIRST_WAIT;
    assert!(guesses.may_try(DEVICE, later));
    assert!(guesses.may_try(b"another device", now));
    assert_eq!(guesses.wrong(DEVICE, later), 0);
    assert!(!guesses.may_try(DEVICE, later + FIRST_WAIT));
    assert!(guesses.may_try(DEVICE, later + FIRST_WAIT * 2));
}

#[test]
fn the_right_password_clears_a_device() {
    let mut guesses = Guesses::default();
    let now = Instant::now();
    for _ in 0..3 {
        guesses.wrong(DEVICE, now);
    }
    guesses.right(DEVICE);
    assert!(guesses.may_try(DEVICE, now));
    assert_eq!(guesses.wrong(DEVICE, now), 2);
}
