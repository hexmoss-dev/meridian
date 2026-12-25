use super::*;

#[test]
fn png_of_rejects_dimensions_above_max_picture_side() {
    let wide = (4097_i32, 1_i32, 4097 * 4, true, 8, 4, vec![0_u8; 4097 * 4]);
    assert!(
        png_of(wide).is_none(),
        "width over 4096 must be rejected before downscaling"
    );

    let tall = (1_i32, 4097_i32, 4, true, 8, 4, vec![0_u8; 4097 * 4]);
    assert!(
        png_of(tall).is_none(),
        "height over 4096 must be rejected before downscaling"
    );

    let at_limit = (4096_i32, 1_i32, 4096 * 4, true, 8, 4, vec![0_u8; 4096 * 4]);
    assert!(
        png_of(at_limit).is_some(),
        "side exactly at 4096 within byte cap should still encode"
    );
}

#[test]
fn png_of_rejects_pixel_buffers_above_max_picture_bytes() {
    let oversized_dimensions = (
        2048_i32,
        2049_i32,
        2048 * 4,
        true,
        8,
        4,
        vec![0_u8; 2048 * 2049 * 4],
    );
    assert!(
        png_of(oversized_dimensions).is_none(),
        "raw image above 16 MiB must be rejected before downscaling"
    );

    let oversized_buffer = (
        2_i32,
        2_i32,
        8,
        true,
        8,
        4,
        vec![0_u8; 16 * 1024 * 1024 + 1],
    );
    assert!(
        png_of(oversized_buffer).is_none(),
        "pixel buffer above 16 MiB must be rejected"
    );
}
