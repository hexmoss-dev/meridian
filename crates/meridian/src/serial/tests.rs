use super::*;

#[test]
fn later_serials_are_no_older_across_the_wrap() {
    let (first, last) = (Serial(u32::MAX - 1), Serial(3));
    assert!(last.is_no_older_than(first));
    assert!(!first.is_no_older_than(last));
    assert!(first.is_no_older_than(first));
    assert!(!Serial(0).is_no_older_than(Serial(1 << 31)));
    assert!(Serial(0).is_no_older_than(Serial((1 << 31) + 1)));
}

#[test]
fn serials_handed_out_are_new_and_never_zero() {
    let next = AtomicU32::new(u32::MAX);
    let serials = [taken(&next), taken(&next), taken(&next)];
    assert_eq!(serials.map(u32::from), [u32::MAX, 1, 2]);
}
