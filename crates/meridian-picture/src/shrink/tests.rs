use super::{shrunk, shrunk_to};

#[test]
fn packs_padded_rows_without_scaling_when_already_within_bounds() {
    // 2x2 RGBA image with 4 padding bytes per row.
    let pixels = vec![
        1, 2, 3, 255, 4, 5, 6, 255, 99, 99, 99, 99, //
        7, 8, 9, 255, 10, 11, 12, 255, 88, 88, 88, 88,
    ];
    let (width, height, packed) = shrunk(2, 2, 12, 4, &pixels, 4);
    assert_eq!((width, height), (2, 2));
    assert_eq!(
        packed,
        [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255]
    );
}

#[test]
fn weighs_rgba_color_by_alpha_during_downscale() {
    // 4x2 alternating opaque red and fully transparent green.
    let row = [255, 0, 0, 255, 0, 255, 0, 0].repeat(2);
    let pixels = [row.as_slice(), row.as_slice()].concat();
    let (width, height, packed) = shrunk(4, 2, 16, 4, &pixels, 2);
    assert_eq!((width, height), (2, 1));
    assert_eq!(packed, [255, 0, 0, 128, 255, 0, 0, 128]);
}

#[test]
fn downscales_rgb_without_alpha_channel() {
    let pixels = [
        0, 100, 200, 100, 200, 0, //
        100, 200, 0, 0, 100, 200,
    ];
    let (width, height, packed) = shrunk_to(2, 2, 6, 3, &pixels, 1, 1);
    assert_eq!((width, height), (1, 1));
    assert_eq!(packed, [50, 150, 100]);
}

#[test]
fn preserves_aspect_ratio_and_handles_invalid_inputs() {
    let pixels = vec![255_u8; 400 * 200 * 4];
    let (width, height, packed) = shrunk(400, 200, 400 * 4, 4, &pixels, 100);
    assert_eq!((width, height), (100, 50));
    assert_eq!(packed.len(), 100 * 50 * 4);

    assert_eq!(shrunk(0, 10, 0, 4, &[], 10), (0, 0, Vec::new()));
    assert_eq!(shrunk(10, 0, 40, 4, &[], 10), (0, 0, Vec::new()));
    assert_eq!(shrunk(10, 10, 40, 4, &pixels, 0), (0, 0, Vec::new()));
    assert_eq!(shrunk_to(2, 2, 4, 4, &pixels, 1, 1), (0, 0, Vec::new()));
    assert_eq!(shrunk_to(2, 2, 8, 2, &pixels, 1, 1), (0, 0, Vec::new()));
    assert_eq!(shrunk_to(2, 2, 8, 4, &[0; 10], 1, 1), (0, 0, Vec::new()));
}
