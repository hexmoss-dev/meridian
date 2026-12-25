use super::clamp_i16;

#[test]
fn clamp_i16_keeps_in_range_and_saturates_overflow() {
    assert_eq!(clamp_i16(0), 0);
    assert_eq!(clamp_i16(-120), -120);
    assert_eq!(clamp_i16(1920), 1920);
    assert_eq!(clamp_i16(i32::from(i16::MIN)), i16::MIN);
    assert_eq!(clamp_i16(i32::from(i16::MAX)), i16::MAX);
    assert_eq!(clamp_i16(i32::from(i16::MAX) + 1), i16::MAX);
    assert_eq!(clamp_i16(100_000), i16::MAX);
    assert_eq!(clamp_i16(i32::MAX), i16::MAX);
    assert_eq!(clamp_i16(i32::from(i16::MIN) - 1), i16::MIN);
    assert_eq!(clamp_i16(-100_000), i16::MIN);
    assert_eq!(clamp_i16(i32::MIN), i16::MIN);
}
