use super::pairing_answer;

#[test]
fn empty_pin_and_out_of_range_passkey_are_rejected() {
    assert!(pairing_answer("", false).is_err());
    assert!(pairing_answer("   ", false).is_err());
    assert!(pairing_answer("1000000", true).is_err());
    assert!(pairing_answer("abc", true).is_err());
    assert!(pairing_answer("042918", true).is_ok());
    assert!(pairing_answer("1234", false).is_ok());
}
