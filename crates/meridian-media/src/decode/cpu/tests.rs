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

fn annex_b(units: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for unit in units {
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(unit);
    }
    out
}

#[test]
fn reset_clears_de265_reordered_pictures_before_post_seek_keyframe() {
    const VPS: &[u8] = &[
        0x40, 0x01, 0x0c, 0x01, 0xff, 0xff, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00,
        0x03, 0x00, 0x00, 0x03, 0x00, 0x1e, 0x95, 0x90, 0x09,
    ];
    const SPS: &[u8] = &[
        0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0x90, 0x00, 0x00, 0x03, 0x00, 0x00,
        0x03, 0x00, 0x1e, 0xa0, 0x20, 0x81, 0x05, 0x96, 0x56, 0x49, 0x24, 0xca, 0xf0, 0x16, 0x80,
        0x80, 0x00, 0x00, 0x03, 0x00, 0x80, 0x00, 0x00, 0x0f, 0x04,
    ];
    const PPS: &[u8] = &[0x44, 0x01, 0xc1, 0x72, 0xb4, 0x22, 0x40];
    const IDR: &[u8] = &[
        0x28, 0x01, 0xaf, 0x08, 0x60, 0xf9, 0x2a, 0x5c, 0xf3, 0x65, 0x62, 0xe8,
    ];
    const B_30: &[u8] = &[
        0x02, 0x01, 0xd0, 0x19, 0x5f, 0x84, 0x31, 0x84, 0x10, 0xfb, 0x8c,
    ];
    if !crate::de265::available() {
        return;
    }

    let mut decoder = CpuDecoder::open(VideoCodec::H265, (64, 64)).expect("H.265 CPU decoder");
    let key_au = annex_b(&[VPS, SPS, PPS, IDR]);
    let b_au = annex_b(&[B_30]);
    decoder.feed(10, &key_au).expect("feed keyframe");
    decoder.feed(30, &b_au).expect("feed b-frame");
    decoder.reset();

    decoder.feed(999, &key_au).expect("feed post-seek keyframe");
    decoder.flush().expect("flush");
    let mut pts_list = Vec::new();
    while let Some((slot, pts)) = decoder.take().expect("take") {
        pts_list.push(pts);
        decoder.give_back(slot).expect("give_back");
    }
    assert_eq!(
        pts_list,
        vec![999],
        "stale pre-reset H.265 pictures leaked after reset(): {pts_list:?}"
    );
}

#[test]
fn reset_clears_vpx_reference_state_before_post_seek_keyframe() {
    if !crate::vpx::available() {
        return;
    }
    let mut encoder = crate::vpx::VpxEncoder::new(VpxCodec::Vp9, 64, 48, 30, 300_000).expect("enc");
    let y = vec![128u8; 64 * 48];
    let u = vec![100u8; 32 * 24];
    let v = vec![150u8; 32 * 24];
    let (key_pkt, is_key) = encoder
        .encode_i420(&y, &u, &v, 64, 32, 0, true)
        .expect("kf");
    assert!(is_key);
    let (inter_pkt, is_key2) = encoder
        .encode_i420(&y, &u, &v, 64, 32, 1, false)
        .expect("inter");
    assert!(!is_key2);

    let mut decoder = CpuDecoder::open(VideoCodec::Vp9, (64, 48)).expect("VP9 CPU decoder");
    decoder.feed(100, &key_pkt).expect("feed kf");
    while let Some((slot, _)) = decoder.take().expect("take") {
        decoder.give_back(slot).expect("give_back");
    }
    decoder.reset();

    // After reset(), a P-frame without a preceding keyframe must not decode from stale references.
    let after_reset = decoder.feed(200, &inter_pkt);
    let leaked_inter = after_reset.is_ok() && decoder.take().expect("take").is_some();
    assert!(
        !leaked_inter,
        "VP9 P-frame decoded from stale pre-reset reference frame after reset()"
    );

    // A fresh keyframe after reset() decodes cleanly.
    decoder.feed(777, &key_pkt).expect("feed post-reset kf");
    let (slot, pts) = decoder
        .take()
        .expect("take")
        .expect("post-reset keyframe must decode");
    assert_eq!(pts, 777);
    decoder.give_back(slot).expect("give_back");
}

#[test]
fn auto_resize_does_not_alias_caller_held_slot_on_resolution_change() {
    if !crate::vpx::available() {
        return;
    }
    let mut enc_small =
        crate::vpx::VpxEncoder::new(VpxCodec::Vp8, 64, 48, 30, 300_000).expect("enc small");
    let mut enc_big =
        crate::vpx::VpxEncoder::new(VpxCodec::Vp8, 128, 96, 30, 600_000).expect("enc big");
    let (pkt_small, _) = enc_small
        .encode_i420(
            &vec![120; 64 * 48],
            &vec![128; 32 * 24],
            &vec![128; 32 * 24],
            64,
            32,
            0,
            true,
        )
        .expect("small kf");
    let (pkt_big, _) = enc_big
        .encode_i420(
            &vec![200; 128 * 96],
            &vec![128; 64 * 48],
            &vec![128; 64 * 48],
            128,
            64,
            1,
            true,
        )
        .expect("big kf");

    let mut decoder = CpuDecoder::open(VideoCodec::Vp8, (64, 48))
        .expect("VP8 CPU decoder")
        .with_auto_resize(true);
    assert_eq!(
        decoder.feed(1, &pkt_small).expect("feed small"),
        Fed::Accepted
    );
    let (held_slot, pts) = decoder.take().expect("take").expect("small frame");
    assert_eq!(pts, 1);

    // While caller still holds `held_slot`, feeding a new resolution must not reallocate or alias.
    let fed = decoder.feed(2, &pkt_big).expect("feed big while slot held");
    assert_eq!(
        fed,
        Fed::Full,
        "auto_resize must not reallocate pool while caller holds slot {held_slot}"
    );

    decoder.give_back(held_slot).expect("return held slot");
    assert_eq!(
        decoder.feed(2, &pkt_big).expect("feed big after return"),
        Fed::Accepted
    );
    let (new_slot, new_pts) = decoder.take().expect("take").expect("big frame");
    assert_eq!(new_pts, 2);
    decoder.give_back(new_slot).expect("return new slot");
}

#[test]
fn slot_pool_preserves_queued_frame_on_mid_packet_resize() {
    let mut pool = SlotPool::new((2, 2), "test").expect("pool");
    pool.auto_resize = true;
    let y2 = [128u8; 4];
    let p2 = Planes {
        luma: Plane {
            samples: &y2,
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
    let y4 = [128u8; 16];
    let p4 = Planes {
        luma: Plane {
            samples: &y4,
            stride: 4,
            width: 4,
            height: 4,
        },
        chroma: None,
        layout: Chroma::Mono,
        depth: 8,
        siting: crate::planes::Siting::Left,
        colour: Colour::default(),
    };

    assert!(pool.write_planes(&p2, 100).expect("write first frame"));
    // A second frame at a different size inside the same packet must not wipe `done`.
    let second = pool.write_planes(&p4, 200).expect("second frame handled");
    assert!(!second, "resize while done is non-empty must defer");
    assert_eq!(
        pool.done.front().map(|&(_, pts)| pts),
        Some(100),
        "already-queued frame 100 must not be dropped by mid-packet resize"
    );
}

#[test]
fn reset_and_flush_work_on_av1_and_openh264_backends() {
    if crate::dav1d::load().is_ok() {
        let mut av1 = CpuDecoder::open(VideoCodec::Av1, (64, 64)).expect("AV1 CPU decoder");
        av1.reset();
        av1.flush().expect("AV1 flush succeeds");
        assert!(av1.take().expect("AV1 take").is_none());
    }
    if crate::cpu::available() {
        let mut openh264 = CpuDecoder {
            backend: Backend::H264Openh264(Box::new(
                Openh264Decoder::new().expect("OpenH264 decoder"),
            )),
            slots: SlotPool::new((64, 48), "openh264").expect("slots"),
        };
        openh264.reset();
        openh264.flush().expect("OpenH264 flush succeeds");
    }
}

#[test]
fn bt2020_yuv_conversion_matches_bt2020_matrix() {
    let bt2020_limited = Colour {
        primaries: 9,
        transfer: 16,
        matrix: 9,
        full_range: false,
    };
    let convert = |y: u8, u: u8, v: u8, colour: Colour| -> [u8; 4] {
        let y_buf = [y; 4];
        let u_buf = [u];
        let v_buf = [v];
        let planes = Planes {
            luma: Plane {
                samples: &y_buf,
                stride: 2,
                width: 2,
                height: 2,
            },
            chroma: Some([
                Plane {
                    samples: &u_buf,
                    stride: 1,
                    width: 1,
                    height: 1,
                },
                Plane {
                    samples: &v_buf,
                    stride: 1,
                    width: 1,
                    height: 1,
                },
            ]),
            layout: Chroma::Half,
            depth: 8,
            siting: crate::planes::Siting::Left,
            colour,
        };
        let mut dst = [0u8; 16];
        yuv_planes_to_bgrx(&planes, &mut dst, (2, 2)).expect("converts");
        [dst[0], dst[1], dst[2], dst[3]]
    };

    // Pure limited-range BT.2020 green (R=0, G=255, B=0): Y=164, Cb=47, Cr=25.
    let green = convert(164, 47, 25, bt2020_limited);
    assert!(
        green[2] <= 2 && green[1] >= 253 && green[0] <= 2,
        "BT.2020 green must decode near (R=0,G=255,B=0), got BGRX={green:?}"
    );

    // Pure limited-range BT.2020 red (R=255, G=0, B=0): Y=74, Cb=97, Cr=240.
    let red = convert(74, 97, 240, bt2020_limited);
    assert!(
        red[2] >= 253 && red[1] <= 2 && red[0] <= 2,
        "BT.2020 red must decode near (R=255,G=0,B=0), got BGRX={red:?}"
    );
}
