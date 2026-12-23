use super::*;

fn form(kind: Kind, first: &str, new: &str, again: &str) -> Form {
    Form {
        kind,
        first: Secret::from(first),
        new: Secret::from(new),
        again: Secret::from(again),
    }
}

#[test]
fn a_pin_is_four_to_eight_digits() {
    let pin = |pin: &str| is_pin(&Secret::from(pin));
    assert!(pin("1234") && pin("12345678"));
    assert!(!pin("123") && !pin("123456789") && !pin("12a4") && !pin(""));
}

#[test]
fn a_new_pin_is_taken_once_it_is_typed_the_same_twice() {
    assert!(form(Kind::Change, "1234", "4321", "4321").ready());
    assert!(!form(Kind::Change, "1234", "4321", "4322").ready());
    assert!(!form(Kind::Change, "", "4321", "4321").ready());
    assert!(!form(Kind::Change, "1234", "43", "43").ready());
    // A PUK is longer than a PIN.
    assert!(form(Kind::Puk, "12345678", "4321", "4321").ready());
    assert!(!form(Kind::Puk, "", "4321", "4321").ready());
}
