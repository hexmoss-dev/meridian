use super::*;

#[test]
fn argb_is_read_byte_by_byte_as_bgra() {
    let format = format_of(fourcc(*b"AR24")).unwrap();
    assert_eq!(format.vk, vk::Format::B8G8R8A8_UNORM);
    assert!(format.alpha);
}

#[test]
fn padding_is_sampled_opaque() {
    let format = format_of(fourcc(*b"XR24")).unwrap();
    assert_eq!(format.components().a, vk::ComponentSwizzle::ONE);
}

#[test]
fn coverage_is_drawn_but_not_offered_to_clients() {
    assert_eq!(format_of(R8).unwrap().bytes_per_pixel(), 1);
    assert!(!FOURCCS.contains(&R8));
}

#[test]
fn planes_are_read_as_formats_of_their_own() {
    for (yuv, bytes) in [(NV12, (1, 2)), (P010, (2, 4))] {
        let (luma, chroma, _) = planes_of(yuv).unwrap();
        let (luma, chroma) = (format_of(luma).unwrap(), format_of(chroma).unwrap());
        assert_eq!((luma.bytes_per_pixel(), chroma.bytes_per_pixel()), bytes);
        assert!(!FOURCCS.contains(&luma.fourcc) && !FOURCCS.contains(&chroma.fourcc));
    }
}

fn drawn(block: [f32; 8], [y, cb, cr]: [f32; 3]) -> [f32; 3] {
    let y = y * block[0] + block[1];
    let (cb, cr) = (cb * block[2] + block[3], cr * block[2] + block[3]);
    [
        y + block[4] * cr,
        y - block[5] * cb - block[6] * cr,
        y + block[7] * cb,
    ]
}

#[test]
fn planes_come_back_as_the_colours_they_were_coded_from() {
    for matrix in [Matrix::Bt601, Matrix::Bt709, Matrix::Bt2020] {
        let (kr, kb) = match matrix {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt709 => (0.2126, 0.0722),
            Matrix::Bt2020 => (0.2627, 0.0593),
        };
        for full_range in [false, true] {
            for bits in [8, 10] {
                let block = Encoding { matrix, full_range }.planes_block(bits);
                for rgb in [[1.0, 0.0, 0.0], [0.2, 0.6, 0.9], [1.0; 3], [0.0; 3]] {
                    let [r, g, b] = rgb;
                    let y = kr * r + (1.0 - kr - kb) * g + kb * b;
                    let (cb, cr) = ((b - y) / (2.0 * (1.0 - kb)), (r - y) / (2.0 * (1.0 - kr)));
                    let codes = if full_range {
                        let most = 2f32.powi(bits) - 1.0;
                        let half = 2f32.powi(bits - 1);
                        [y * most, cb * most + half, cr * most + half]
                    } else {
                        let step = 2f32.powi(bits - 8);
                        [
                            (16.0 + 219.0 * y) * step,
                            (128.0 + 224.0 * cb) * step,
                            (128.0 + 224.0 * cr) * step,
                        ]
                    };
                    // As UNORM reads them: ten bits at the top of sixteen.
                    let read = codes.map(|code| {
                        if bits == 8 {
                            code / 255.0
                        } else {
                            code * 64.0 / 65535.0
                        }
                    });
                    let came = drawn(block, read);
                    for (came, was) in came.into_iter().zip(rgb) {
                        assert!(
                            (came - was).abs() < 1e-4,
                            "{matrix:?} full range {full_range}, {bits} bits: {rgb:?} came back as {came:?}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_format_meridian_does_not_draw_is_none() {
    assert_eq!(format_of(fourcc(*b"YU12")), None);
}

#[test]
fn yuv_is_read_opaque_through_a_conversion() {
    for fourcc in [NV12, P010] {
        let format = format_of(fourcc).unwrap();
        assert!(format.yuv && !format.alpha);
        assert!(FOURCCS.contains(&fourcc));
    }
}
