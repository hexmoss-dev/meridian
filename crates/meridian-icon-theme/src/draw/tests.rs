use super::*;

#[test]
fn numbers_read_as_the_drawings_wrote_them() {
    assert_eq!(f2(0.125), "0.12");
    assert_eq!(f2(12.345), "12.35");
    assert_eq!(f2(4.0), "4");
    assert_eq!(f2(-0.001), "-0");
    assert_eq!(g(0.783_201_4 * 5.5), "4.30761");
    assert_eq!(g(14.5), "14.5");
    assert_eq!(num(27.5), "27.5");
    assert_eq!(num(-7.0), "-7");
}

#[test]
fn a_rounded_rectangle_starts_at_its_top_right_corner() {
    assert!(rr(4.0, 9.0, 24.0, 13.0, 4.5).starts_with("M23.5 9L24.9 9.05L25.7 9.18"));
    assert_eq!(
        circ(32.0, 38.0, 2.0),
        "M30 38a2 2 0 1 0 4 0a2 2 0 1 0 -4 0Z"
    );
}
