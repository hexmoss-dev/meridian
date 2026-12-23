use super::*;

#[test]
fn decimal_sizes_format_with_si_units() {
    assert_eq!(decimal(0), "0 bytes");
    assert_eq!(decimal(1), "1 byte");
    assert_eq!(decimal(999), "999 bytes");
    assert_eq!(decimal(1_000), "1.0\u{a0}kB");
    assert_eq!(decimal(1_200_000), "1.2\u{a0}MB");
    assert_eq!(decimal((495_042_560 + 32_768) * 512), "253.5\u{a0}GB");
    assert_eq!(decimal(2_500_000_000_000), "2.5\u{a0}TB");
}

#[test]
fn iec_sizes_format_with_binary_units() {
    assert_eq!(iec(0), "0 bytes");
    assert_eq!(iec(1), "1 byte");
    assert_eq!(iec(1023), "1023 bytes");
    assert_eq!(iec(1024), "1.0\u{a0}KiB");
    assert_eq!(iec(1024 * 1024 * 3 / 2), "1.5\u{a0}MiB");
    assert_eq!(iec(7_706_400 * 1024), "7.3\u{a0}GiB");
}
