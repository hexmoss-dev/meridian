use super::*;

#[test]
fn bitstream_buffer_size_enforces_256_kib_floor_for_small_extents() {
    assert!(bitstream_buffer_size((16, 16), Depth::Eight, 4096) >= 256 * 1024);
    assert!(bitstream_buffer_size((64, 64), Depth::Eight, 4096) >= 256 * 1024);
    assert_eq!(
        bitstream_buffer_size((1920, 1088), Depth::Eight, 4096),
        3_133_440
    );
}
