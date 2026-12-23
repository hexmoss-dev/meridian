use super::*;

#[test]
fn a_plane_larger_than_memory_can_be_is_empty() {
    let bytes = [0u8; 4];
    for (stride, height) in [(usize::MAX / 2 + 1, 2), (isize::MAX as usize, 2)] {
        // SAFETY: a size past `isize::MAX` reads none of `bytes`.
        let plane = unsafe { Plane::of(bytes.as_ptr(), stride, 1, height) };
        assert!(plane.samples.is_empty(), "{stride} by {height}");
    }
    // SAFETY: `bytes` holds the 2 by 2 bytes.
    let plane = unsafe { Plane::of(bytes.as_ptr(), 2, 2, 2) };
    assert_eq!(plane.samples.len(), 4);
}
