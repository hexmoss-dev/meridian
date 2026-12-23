use super::{EntrySwitch, FingerprintTries, switch_pin_target};
use crate::fingerprint::TRIES;

#[test]
fn exhausted_pin_cannot_be_switched_back_to() {
    assert_eq!(switch_pin_target(None, Some((6, 0))), EntrySwitch::Stay);
    assert_eq!(switch_pin_target(None, None), EntrySwitch::Stay);
    assert_eq!(switch_pin_target(None, Some((6, 2))), EntrySwitch::Pin(6));
    assert_eq!(
        switch_pin_target(Some(6), Some((6, 2))),
        EntrySwitch::Password
    );
}

#[test]
fn fingerprint_tries_lock_out_at_limit_and_reset() {
    let mut tries = FingerprintTries::default();
    assert!(!tries.exhausted());

    for expected in 1..TRIES {
        tries.record_miss();
        assert_eq!(tries.misses, expected);
        assert!(!tries.exhausted());
    }

    tries.record_miss();
    assert_eq!(tries.misses, TRIES);
    assert!(tries.exhausted());

    tries.record_miss();
    assert_eq!(tries.misses, TRIES);

    tries.reset();
    assert_eq!(tries.misses, 0);
    assert!(!tries.exhausted());
}
