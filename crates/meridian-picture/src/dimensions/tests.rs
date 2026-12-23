use super::dimensions;

#[test]
fn parses_png_gif_and_webp_headers() {
    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    png.extend_from_slice(&13u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&1920u32.to_be_bytes());
    png.extend_from_slice(&1080u32.to_be_bytes());
    assert_eq!(dimensions(&png), Some((1920, 1080)));

    let mut gif = Vec::from(*b"GIF89a");
    gif.extend_from_slice(&320u16.to_le_bytes());
    gif.extend_from_slice(&240u16.to_le_bytes());
    assert_eq!(dimensions(&gif), Some((320, 240)));

    let mut webp_ext = Vec::from(*b"RIFF\0\0\0\0WEBPVP8X");
    webp_ext.extend_from_slice(&10u32.to_le_bytes());
    webp_ext.extend_from_slice(&[0; 4]);
    webp_ext.extend_from_slice(&[99, 0, 0, 199, 0, 0]);
    assert_eq!(dimensions(&webp_ext), Some((100, 200)));

    let mut webp_lossless = Vec::from(*b"RIFF\0\0\0\0WEBPVP8L");
    webp_lossless.extend_from_slice(&5u32.to_le_bytes());
    webp_lossless.push(0x2F);
    let bits = (640u32 - 1) | ((480u32 - 1) << 14);
    webp_lossless.extend_from_slice(&bits.to_le_bytes());
    assert_eq!(dimensions(&webp_lossless), Some((640, 480)));

    let mut webp_lossy = Vec::from(*b"RIFF\0\0\0\0WEBPVP8 ");
    webp_lossy.extend_from_slice(&10u32.to_le_bytes());
    webp_lossy.extend_from_slice(&[0, 0, 0, 0x9D, 0x01, 0x2A]);
    webp_lossy.extend_from_slice(&800u16.to_le_bytes());
    webp_lossy.extend_from_slice(&600u16.to_le_bytes());
    assert_eq!(dimensions(&webp_lossy), Some((800, 600)));
}

#[test]
fn parses_jpeg_and_applies_exif_orientation() {
    let make_jpeg = |orientation: Option<(bool, u16)>| {
        let mut out = vec![0xFF, 0xD8];
        if let Some((little, orient)) = orientation {
            let mut app1 = Vec::from(*b"Exif\0\0");
            if little {
                app1.extend_from_slice(b"II");
                app1.extend_from_slice(&42u16.to_le_bytes());
                app1.extend_from_slice(&8u32.to_le_bytes());
                app1.extend_from_slice(&1u16.to_le_bytes());
                app1.extend_from_slice(&0x0112u16.to_le_bytes());
                app1.extend_from_slice(&3u16.to_le_bytes());
                app1.extend_from_slice(&1u32.to_le_bytes());
                app1.extend_from_slice(&orient.to_le_bytes());
                app1.extend_from_slice(&0u16.to_le_bytes());
            } else {
                app1.extend_from_slice(b"MM");
                app1.extend_from_slice(&42u16.to_be_bytes());
                app1.extend_from_slice(&8u32.to_be_bytes());
                app1.extend_from_slice(&1u16.to_be_bytes());
                app1.extend_from_slice(&0x0112u16.to_be_bytes());
                app1.extend_from_slice(&3u16.to_be_bytes());
                app1.extend_from_slice(&1u32.to_be_bytes());
                app1.extend_from_slice(&orient.to_be_bytes());
                app1.extend_from_slice(&0u16.to_be_bytes());
            }
            let len = u16::try_from(app1.len() + 2).expect("len");
            out.extend_from_slice(&[0xFF, 0xE1]);
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(&app1);
        }
        out.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]);
        out.extend_from_slice(&1200u16.to_be_bytes()); // height
        out.extend_from_slice(&1600u16.to_be_bytes()); // width
        out.extend_from_slice(&[0x03, 0x01, 0x11, 0x00]);
        out
    };

    assert_eq!(dimensions(&make_jpeg(None)), Some((1600, 1200)));
    assert_eq!(dimensions(&make_jpeg(Some((true, 1)))), Some((1600, 1200)));
    assert_eq!(dimensions(&make_jpeg(Some((true, 6)))), Some((1200, 1600)));
    assert_eq!(dimensions(&make_jpeg(Some((false, 8)))), Some((1200, 1600)));
}

#[test]
fn rejects_corrupt_or_truncated_headers() {
    assert_eq!(dimensions(b""), None);
    assert_eq!(dimensions(b"\x89PNG\r\n\x1a\n"), None);
    assert_eq!(dimensions(b"RIFF\0\0\0\0WEBPVP8X"), None);
    assert_eq!(dimensions(&[0xFF, 0xD8, 0xFF, 0xD9]), None);
    // Missing 0xFF prefix before SOF marker is rejected.
    assert_eq!(
        dimensions(&[
            0xFF, 0xD8, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x10, 0x00, 0x20, 0x03, 0x01, 0x11, 0x00
        ]),
        None
    );
    // Byte-stuffed 0xFF 0x00 is not a marker.
    assert_eq!(
        dimensions(&[
            0xFF, 0xD8, 0xFF, 0x00, 0x00, 0x02, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x10, 0x00,
            0x20, 0x03, 0x01, 0x11, 0x00
        ]),
        None
    );
    // Excessive 0xFF fill padding is bounded and rejected.
    let mut padded = vec![0xFF, 0xD8];
    padded.resize(2 + super::MAX_JPEG_FILL + 2, 0xFF);
    padded.extend_from_slice(&[
        0xC0, 0x00, 0x0B, 0x08, 0x00, 0x10, 0x00, 0x20, 0x03, 0x01, 0x11, 0x00,
    ]);
    assert_eq!(dimensions(&padded), None);
    // Valid repeated 0xFF fill bytes before SOF still parse.
    let valid_fill = [
        0xFF, 0xD8, 0xFF, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x10, 0x00, 0x20, 0x03, 0x01, 0x11,
        0x00,
    ];
    assert_eq!(dimensions(&valid_fill), Some((32, 16)));
}
