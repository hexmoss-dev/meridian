use super::checked_shm_layout;

#[test]
fn checked_shm_layout_rejects_non_positive_and_overflow() {
    assert_eq!(checked_shm_layout(0, 100), None);
    assert_eq!(checked_shm_layout(100, -1), None);
    assert_eq!(checked_shm_layout(i32::MAX, 1), None);
    assert_eq!(checked_shm_layout(65536, 65536), None);
    assert_eq!(checked_shm_layout(1920, 1080), Some((7680, 8_294_400)));
}
