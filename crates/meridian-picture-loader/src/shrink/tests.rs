use super::{Picture, shrunk};

#[test]
fn a_clear_pixel_gives_its_neighbour_none_of_its_colour() {
    // Opaque red beside clear green, halved across.
    let picture = Picture {
        width: 2,
        height: 1,
        pixels: vec![255, 0, 0, 255, 0, 255, 0, 0],
    };
    let half = shrunk(&picture, (1, 1), 1);
    assert_eq!(half.pixels, [255, 0, 0, 128]);
}

#[test]
fn each_pixel_is_the_mean_of_those_it_covers() {
    let picture = Picture {
        width: 4,
        height: 2,
        pixels: [[0, 0, 0, 255], [200, 100, 50, 255]]
            .repeat(4)
            .into_iter()
            .flatten()
            .collect(),
    };
    let shrunk = shrunk(&picture, (2, 1), 1);
    assert_eq!(shrunk.pixels, [100, 50, 25, 255, 100, 50, 25, 255]);
}

#[test]
fn a_pixel_split_between_two_gives_each_its_share() {
    // Three across into two: the middle one is half in each.
    let picture = Picture {
        width: 3,
        height: 1,
        pixels: vec![0, 0, 0, 255, 90, 90, 90, 255, 180, 180, 180, 255],
    };
    let shrunk = shrunk(&picture, (2, 1), 1);
    assert_eq!(shrunk.pixels, [30, 30, 30, 255, 150, 150, 150, 255]);
}

#[test]
fn rows_shrunk_on_threads_are_those_shrunk_on_one() {
    let (width, height) = (37, 53);
    let pixels = (0..width * height * 4)
        .map(|at: u32| (at.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let picture = Picture {
        width,
        height,
        pixels,
    };
    let alone = shrunk(&picture, (11, 13), 1);
    for threads in [2, 5, 16] {
        assert_eq!(shrunk(&picture, (11, 13), threads).pixels, alone.pixels);
    }
}

fn reference_2d_box(picture: &Picture, (width, height): (u32, u32)) -> Vec<u8> {
    let shares = |from: u32, to: u32| -> Vec<Vec<(usize, f64)>> {
        let step = f64::from(from) / f64::from(to);
        (0..to)
            .map(|at| {
                let (start, end) = (f64::from(at) * step, f64::from(at + 1) * step);
                let (first, last) = (
                    start.floor() as usize,
                    (end.ceil() as usize).min(from as usize),
                );
                (first..last)
                    .map(|pixel| {
                        let pixel_start = pixel as f64;
                        let share = end.min(pixel_start + 1.0) - start.max(pixel_start);
                        (pixel, share)
                    })
                    .filter(|&(_, share)| share > 0.0)
                    .collect()
            })
            .collect()
    };
    let columns = shares(picture.width, width);
    let rows = shares(picture.height, height);
    let area =
        f64::from(picture.width) / f64::from(width) * f64::from(picture.height) / f64::from(height);
    let from_width = picture.width as usize;
    let mut out = vec![0_u8; width as usize * height as usize * 4];
    for (y, covered_rows) in rows.iter().enumerate() {
        for (x, covered_cols) in columns.iter().enumerate() {
            let mut sum = [0.0_f64; 4];
            for &(from_row, row_share) in covered_rows {
                for &(from_col, col_share) in covered_cols {
                    let at = (from_row * from_width + from_col) * 4;
                    let pixel = &picture.pixels[at..at + 4];
                    let weight = f64::from(pixel[3]) * col_share * row_share;
                    sum[0] += f64::from(pixel[0]) * weight;
                    sum[1] += f64::from(pixel[1]) * weight;
                    sum[2] += f64::from(pixel[2]) * weight;
                    sum[3] += weight;
                }
            }
            let dst = (y * width as usize + x) * 4;
            if sum[3] > 0.0 {
                for channel in 0..3 {
                    out[dst + channel] = (sum[channel] / sum[3]).round().clamp(0.0, 255.0) as u8;
                }
            }
            out[dst + 3] = (sum[3] / area).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn pattern_picture(width: u32, height: u32) -> Picture {
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in 0..width {
            let seed = x
                .wrapping_mul(374_761_393)
                .wrapping_add(y.wrapping_mul(668_265_263));
            let r = (seed >> 24) as u8;
            let g = (seed.wrapping_mul(2_246_822_519) >> 24) as u8;
            let b = (seed.wrapping_mul(3_266_489_917) >> 24) as u8;
            // Mix opaque, translucent, and fully transparent pixels.
            let a = match (x + y * 3) % 7 {
                0 => 0,
                1 => 255,
                _ => (seed >> 16) as u8,
            };
            pixels.extend_from_slice(&[r, g, b, a]);
        }
    }
    Picture {
        width,
        height,
        pixels,
    }
}

#[test]
fn separable_box_matches_2d_reference_within_one_lsb() {
    let cases = [
        // Integer factors
        ((16, 16), (8, 8)),
        ((24, 18), (4, 3)),
        // Fractional and odd dimensions
        ((37, 53), (11, 13)),
        ((101, 79), (33, 29)),
        ((63, 47), (25, 19)),
        // Tiny scales and 1px edges
        ((5, 5), (1, 1)),
        ((17, 1), (3, 1)),
        ((1, 19), (1, 4)),
        ((2, 2), (2, 2)),
        ((9, 7), (2, 3)),
    ];
    for (src, dst) in cases {
        let picture = pattern_picture(src.0, src.1);
        let expected = reference_2d_box(&picture, dst);
        let actual = shrunk(&picture, dst, 2);
        assert_eq!(actual.pixels.len(), expected.len());
        for (idx, (&got, &want)) in actual.pixels.iter().zip(&expected).enumerate() {
            assert!(
                got.abs_diff(want) <= 1,
                "src={src:?} dst={dst:?} byte={idx}: got {got}, expected {want}"
            );
        }
    }
}

#[test]
fn transparent_regions_stay_zero_rgb_and_zero_alpha() {
    let picture = Picture {
        width: 9,
        height: 7,
        pixels: [200, 150, 100, 0].repeat(63),
    };
    let out = shrunk(&picture, (4, 3), 2);
    assert!(out.pixels.iter().all(|&byte| byte == 0));
}
