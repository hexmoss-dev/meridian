use super::{MAX_PNG_DIMENSION, Pixels, PngError};

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn png_with_ihdr(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::from(*b"\x89PNG\r\n\x1a\n");
    let mut chunk = Vec::with_capacity(17);
    chunk.extend_from_slice(b"IHDR");
    chunk.extend_from_slice(&width.to_be_bytes());
    chunk.extend_from_slice(&height.to_be_bytes());
    chunk.extend_from_slice(&[8, 6, 0, 0, 0]);
    out.extend_from_slice(&13_u32.to_be_bytes());
    out.extend_from_slice(&chunk);
    out.extend_from_slice(&crc32(&chunk).to_be_bytes());
    out.extend_from_slice(&0_u32.to_be_bytes());
    out.extend_from_slice(b"IDAT");
    out.extend_from_slice(&crc32(b"IDAT").to_be_bytes());
    out
}

#[test]
fn a_png_read_back_is_the_pixels_it_was_written_from() {
    // Half see-through red, and opaque blue, premultiplied.
    let argb = |pixel: [u8; 4]| u32::from_be_bytes(pixel).to_ne_bytes();
    let bytes = [argb([0x80, 0x80, 0, 0]), argb([0xFF, 0, 0, 0xFF])].concat();
    let pixels = Pixels {
        width: 2,
        height: 1,
        stride: 8,
        bytes,
    };
    let png = pixels.png(false).unwrap();
    assert_eq!(pixels.straight(), [0xFF, 0, 0, 0x80, 0, 0, 0xFF, 0xFF]);
    assert_eq!(Pixels::from_png(&png).unwrap(), pixels);
}

#[test]
fn straight_returns_empty_on_zero_stride_or_dimensions() {
    let zero_stride = Pixels {
        width: 4,
        height: 4,
        stride: 0,
        bytes: vec![0xFF; 64],
    };
    assert_eq!(zero_stride.straight(), [] as [u8; 0]);

    let huge_empty = Pixels {
        width: u32::MAX,
        height: u32::MAX,
        stride: 4,
        bytes: Vec::new(),
    };
    assert_eq!(huge_empty.straight(), [] as [u8; 0]);
}

#[test]
fn from_png_rejects_oversized_dimensions_and_byte_budget() {
    let too_wide = png_with_ihdr(MAX_PNG_DIMENSION + 1, 1);
    assert!(matches!(
        Pixels::from_png(&too_wide),
        Err(PngError::TooLarge {
            width,
            height: 1,
        }) if width == MAX_PNG_DIMENSION + 1
    ));

    let too_many_bytes = png_with_ihdr(MAX_PNG_DIMENSION, MAX_PNG_DIMENSION);
    assert!(matches!(
        Pixels::from_png(&too_many_bytes),
        Err(PngError::TooManyBytes)
    ));
}

#[test]
fn from_straight_rgba_round_trips_and_rejects_short_buffers() {
    let rgba = [0xFF, 0, 0, 0x80, 0, 0x80, 0xFF, 0xFF];
    let pixels = Pixels::from_straight_rgba(2, 1, &rgba).expect("valid RGBA");
    assert_eq!(pixels.stride, 8);
    assert_eq!(pixels.straight(), rgba);

    assert!(matches!(
        Pixels::from_straight_rgba(2, 1, &[0; 4]),
        Err(PngError::Decode(_))
    ));
}
