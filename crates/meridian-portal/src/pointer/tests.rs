use super::checked_cursor_layout;

#[test]
fn checked_cursor_layout_rejects_zero_overflow_and_oversized() {
    assert_eq!(checked_cursor_layout(0, 32), None);
    assert_eq!(checked_cursor_layout(u32::MAX, 1), None);
    assert_eq!(checked_cursor_layout(65536, 65536), None);
    assert_eq!(checked_cursor_layout(4096, 4096), None);
    assert_eq!(checked_cursor_layout(64, 64), Some((256, 16_384)));
}
