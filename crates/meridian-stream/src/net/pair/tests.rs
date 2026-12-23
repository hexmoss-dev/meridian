use super::*;

#[test]
fn a_code_is_as_long_as_it_says_and_all_digits() {
    for _ in 0..100 {
        let code = new_code().unwrap();
        assert_eq!(code.len(), DIGITS as usize);
        assert!(code.bytes().all(|byte| byte.is_ascii_digit()));
    }
}
