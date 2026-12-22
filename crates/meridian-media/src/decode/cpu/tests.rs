use super::*;

#[test]
fn yuv_planes_convert_neutral_grey_to_opaque_bgrx() {
    let y = [128u8; 4];
    let u = [128u8; 1];
    let v = [128u8; 1];
    let planes = Planes {
        luma: Plane {
            samples: &y,
            stride: 2,
            width: 2,
            height: 2,
        },
        chroma: Some([
            Plane {
                samples: &u,
                stride: 1,
                width: 1,
                height: 1,
            },
            Plane {
                samples: &v,
                stride: 1,
                width: 1,
                height: 1,
            },
        ]),
        layout: Chroma::Half,
        depth: 8,
        siting: crate::planes::Siting::Left,
        colour: Colour::default(),
    };
    let mut target = vec![0u8; 2 * 2 * 4];
    yuv_planes_to_bgrx(&planes, &mut target, (2, 2)).expect("matching size converts");
    for pixel in target.as_chunks::<4>().0 {
        assert_eq!(pixel[3], 0xff);
        assert_eq!(pixel[0], pixel[1]);
        assert_eq!(pixel[1], pixel[2]);
        assert!((126..=134).contains(&pixel[0]), "got {pixel:?}");
    }
}

#[test]
fn yuv_planes_reject_size_mismatch() {
    let y = [128u8; 4];
    let planes = Planes {
        luma: Plane {
            samples: &y,
            stride: 2,
            width: 2,
            height: 2,
        },
        chroma: None,
        layout: Chroma::Mono,
        depth: 8,
        siting: crate::planes::Siting::Left,
        colour: Colour::default(),
    };
    let mut target = vec![0u8; 4 * 4 * 4];
    let err = yuv_planes_to_bgrx(&planes, &mut target, (4, 4));
    assert!(matches!(err, Err(DecodeError::SizeChanged)));
}

#[test]
fn cpu_decoder_rejects_oversized_dimensions_and_invalid_plane_bounds() {
    assert!(matches!(
        allocate_shm_buffers((0, 100), "test"),
        Err(DecodeError::TooLarge(..))
    ));
    assert!(matches!(
        allocate_shm_buffers((MAX_FRAME_DIM + 1, 100), "test"),
        Err(DecodeError::TooLarge(..))
    ));

    let short_y = [128u8; 2];
    let planes = Planes {
        luma: Plane {
            samples: &short_y,
            stride: 2,
            width: 2,
            height: 2,
        },
        chroma: None,
        layout: Chroma::Mono,
        depth: 8,
        siting: crate::planes::Siting::Left,
        colour: Colour::default(),
    };
    let mut target = vec![0u8; 2 * 2 * 4];
    assert!(matches!(
        yuv_planes_to_bgrx(&planes, &mut target, (2, 2)),
        Err(DecodeError::SizeChanged)
    ));

    let mut high_depth = planes;
    high_depth.depth = 24;
    assert!(matches!(
        yuv_planes_to_bgrx(&high_depth, &mut target, (2, 2)),
        Err(DecodeError::SizeChanged)
    ));
}

#[test]
fn yuv420_8bit_fast_path_matches_scalar_reference() {
    let sizes = [(1u32, 1u32), (2, 2), (3, 3), (5, 4), (17, 13), (32, 18)];
    let colours = [
        Colour {
            matrix: 1,
            full_range: false,
            ..Colour::default()
        },
        Colour {
            matrix: 1,
            full_range: true,
            ..Colour::default()
        },
        Colour {
            matrix: 6,
            full_range: false,
            ..Colour::default()
        },
        Colour {
            matrix: 6,
            full_range: true,
            ..Colour::default()
        },
    ];

    for (width, height) in sizes {
        let luma_w = width as usize;
        let luma_h = height as usize;
        let y_stride = luma_w + 7;
        let chroma_w = luma_w.div_ceil(2);
        let chroma_h = luma_h.div_ceil(2);
        let c_stride = chroma_w + 5;

        let mut luma_buf = vec![0xaa; y_stride * luma_h];
        let mut chroma_blue = vec![0x55; c_stride * chroma_h];
        let mut chroma_red = vec![0x33; c_stride * chroma_h];
        for row in 0..luma_h {
            for col in 0..luma_w {
                luma_buf[row * y_stride + col] = ((row * 37 + col * 53) & 0xff) as u8;
            }
        }
        for row in 0..chroma_h {
            for col in 0..chroma_w {
                chroma_blue[row * c_stride + col] = ((row * 71 + col * 97 + 19) & 0xff) as u8;
                chroma_red[row * c_stride + col] = ((row * 131 + col * 29 + 211) & 0xff) as u8;
            }
        }

        for colour in colours {
            let planes = Planes {
                luma: Plane {
                    samples: &luma_buf,
                    stride: y_stride,
                    width,
                    height,
                },
                chroma: Some([
                    Plane {
                        samples: &chroma_blue,
                        stride: c_stride,
                        width: chroma_w as u32,
                        height: chroma_h as u32,
                    },
                    Plane {
                        samples: &chroma_red,
                        stride: c_stride,
                        width: chroma_w as u32,
                        height: chroma_h as u32,
                    },
                ]),
                layout: Chroma::Half,
                depth: 8,
                siting: crate::planes::Siting::Left,
                colour,
            };
            let coeff = yuv_coefficients(colour);
            let mut fast = vec![0u8; luma_w * luma_h * 4];
            let mut scalar = vec![0u8; luma_w * luma_h * 4];
            yuv_planes_to_bgrx(&planes, &mut fast, (width, height)).expect("fast path converts");
            yuv_planes_to_bgrx_generic(&planes, &mut scalar, (luma_w, luma_h), 0, (1, 1), &coeff);
            assert_eq!(
                fast, scalar,
                "mismatch for {width}x{height} matrix={} full_range={}",
                colour.matrix, colour.full_range
            );
            assert!(
                fast.as_chunks::<4>().0.iter().all(|px| px[3] == 0xff),
                "alpha must be 0xff on every pixel for {width}x{height}"
            );
        }
    }
}

#[test]
fn semi_planar_nv12_nv21_and_p010le_convert_to_opaque_bgrx() {
    let y8 = [128u8; 4];
    let uv8 = [128u8, 128u8];
    let luma8 = Plane {
        samples: &y8,
        stride: 2,
        width: 2,
        height: 2,
    };
    let uv_plane8 = Plane {
        samples: &uv8,
        stride: 2,
        width: 1,
        height: 1,
    };
    for swap_uv in [false, true] {
        let mut dst = vec![0u8; 16];
        semi_planar_to_bgrx(
            &luma8,
            &uv_plane8,
            swap_uv,
            false,
            Colour::default(),
            &mut dst,
            (2, 2),
        )
        .expect("nv12/nv21 converts");
        for px in dst.as_chunks::<4>().0 {
            assert_eq!(px[3], 0xff);
            assert!((124..=136).contains(&px[0]) && px[0] == px[1] && px[1] == px[2]);
        }
    }

    let y16: Vec<u8> = [0x8000u16; 4]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let uv16: Vec<u8> = [0x8000u16, 0x8000u16]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let luma16 = Plane {
        samples: &y16,
        stride: 4,
        width: 2,
        height: 2,
    };
    let uv_plane16 = Plane {
        samples: &uv16,
        stride: 4,
        width: 1,
        height: 1,
    };
    let mut dst = vec![0u8; 16];
    semi_planar_to_bgrx(
        &luma16,
        &uv_plane16,
        false,
        true,
        Colour::default(),
        &mut dst,
        (2, 2),
    )
    .expect("p010le converts");
    for px in dst.as_chunks::<4>().0 {
        assert_eq!(px[3], 0xff);
        assert!((124..=136).contains(&px[0]) && px[0] == px[1] && px[1] == px[2]);
    }
}

#[test]
fn planar_gbr_and_packed_rgb_preserve_channel_order() {
    fn mk_plane(samples: &[u8], stride: usize) -> Plane<'_> {
        Plane {
            samples,
            stride,
            width: 2,
            height: 2,
        }
    }
    let g = [0x22u8; 4];
    let b = [0x33u8; 4];
    let r = [0x11u8; 4];
    let mut dst = vec![0u8; 16];
    planar_gbr_to_bgrx(
        &mk_plane(&g, 2),
        &mk_plane(&b, 2),
        &mk_plane(&r, 2),
        8,
        &mut dst,
        (2, 2),
    )
    .expect("gbrp converts");
    assert_eq!(&dst[..4], &[0x33, 0x22, 0x11, 0xff]);

    let g10: Vec<u8> = [(0x22u16 << 2); 4]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let b10: Vec<u8> = [(0x33u16 << 2); 4]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let r10: Vec<u8> = [(0x11u16 << 2); 4]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    planar_gbr_to_bgrx(
        &mk_plane(&g10, 4),
        &mk_plane(&b10, 4),
        &mk_plane(&r10, 4),
        10,
        &mut dst,
        (2, 2),
    )
    .expect("gbrp10le converts");
    assert_eq!(&dst[..4], &[0x33, 0x22, 0x11, 0xff]);

    for (layout, sample) in [
        (PackedRgbLayout::Rgb24, &[0x11u8, 0x22, 0x33][..]),
        (PackedRgbLayout::Bgr24, &[0x33u8, 0x22, 0x11][..]),
        (PackedRgbLayout::Rgba, &[0x11u8, 0x22, 0x33, 0x00][..]),
        (PackedRgbLayout::Bgra, &[0x33u8, 0x22, 0x11, 0x00][..]),
        (PackedRgbLayout::Argb, &[0x00u8, 0x11, 0x22, 0x33][..]),
        (PackedRgbLayout::Abgr, &[0x00u8, 0x33, 0x22, 0x11][..]),
    ] {
        let src = Plane {
            samples: sample,
            stride: sample.len(),
            width: 1,
            height: 1,
        };
        let mut px = [0u8; 4];
        packed_rgb_to_bgrx(&src, layout, false, &mut px, (1, 1)).expect("packed rgb converts");
        assert_eq!(px, [0x33, 0x22, 0x11, 0xff], "layout {layout:?}");
    }

    // Bottom-up packed RGB flips rows vertically.
    let two_rows = [0x11u8, 0x22, 0x33, 0xaa, 0xbb, 0xcc];
    let flipped_plane = Plane {
        samples: &two_rows,
        stride: 3,
        width: 1,
        height: 2,
    };
    let mut flipped_dst = [0u8; 8];
    packed_rgb_to_bgrx(
        &flipped_plane,
        PackedRgbLayout::Rgb24,
        true,
        &mut flipped_dst,
        (1, 2),
    )
    .expect("bottom-up rgb24 converts");
    assert_eq!(
        flipped_dst,
        [0xcc, 0xbb, 0xaa, 0xff, 0x33, 0x22, 0x11, 0xff]
    );
}
