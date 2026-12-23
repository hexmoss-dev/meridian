use super::Locked;

#[test]
fn truncating_keeps_the_start() {
    let mut locked = Locked::from_slice(b"secret!");
    locked.truncate(6);
    assert_eq!(&*locked, b"secret");
    locked.truncate(9);
    assert_eq!(&*locked, b"secret");
}

#[test]
fn an_empty_one_is_mapped_all_the_same() {
    assert!(Locked::new(0).is_empty());
}

#[test]
fn try_new_rejects_overflowing_length() {
    let error = Locked::try_new(usize::MAX).expect_err("usize::MAX overflows page rounding");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
}
