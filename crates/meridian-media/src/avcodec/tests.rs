use super::*;

#[cfg(feature = "video")]
fn sample_pix_fmts() -> PixFmts {
    let lookup = |name: &CStr| -> c_int {
        match name.to_bytes() {
            b"yuv420p" => 0,
            b"yuv422p10le" => 64,
            b"yuv444p10le" => 68,
            b"yuv420p12le" => 123,
            b"nv12" => 23,
            b"p010le" => 158,
            b"gbrp" => 71,
            b"rgb24" => 2,
            _ => -1,
        }
    };
    PixFmts(
        PIX_SPECS
            .iter()
            .filter_map(|&(name, spec)| {
                let id = lookup(name);
                (id >= 0).then_some((id, spec))
            })
            .collect(),
    )
}

#[test]
#[cfg(feature = "video")]
fn frame_validation_rejects_bad_dimensions_formats_and_planes() {
    let pix = sample_pix_fmts();
    assert_eq!(
        resolve_pix_spec(&pix, 64).expect("yuv422p10le"),
        PixSpec::PlanarYuv {
            layout: Chroma::HalfWidth,
            depth: 10,
            full_range: false,
        }
    );
    assert_eq!(
        resolve_pix_spec(&pix, 68).expect("yuv444p10le"),
        PixSpec::PlanarYuv {
            layout: Chroma::Full,
            depth: 10,
            full_range: false,
        }
    );
    assert_eq!(
        resolve_pix_spec(&pix, 123).expect("yuv420p12le"),
        PixSpec::PlanarYuv {
            layout: Chroma::Half,
            depth: 12,
            full_range: false,
        }
    );
    assert_eq!(
        resolve_pix_spec(&pix, 23).expect("nv12"),
        PixSpec::SemiPlanar {
            swap_uv: false,
            msb_u16: false,
        }
    );
    assert_eq!(
        resolve_pix_spec(&pix, 158).expect("p010le"),
        PixSpec::SemiPlanar {
            swap_uv: false,
            msb_u16: true,
        }
    );
    assert_eq!(
        resolve_pix_spec(&pix, 71).expect("gbrp"),
        PixSpec::PlanarGbr { depth: 8 }
    );
    assert_eq!(
        resolve_pix_spec(&pix, 2).expect("rgb24"),
        PixSpec::PackedRgb(PackedRgbLayout::Rgb24)
    );
    assert!(matches!(
        resolve_pix_spec(&pix, 999),
        Err(AvcodecError::UnsupportedFrame(999))
    ));
    assert!(matches!(
        resolve_pix_spec(&pix, -1),
        Err(AvcodecError::UnsupportedFrame(-1))
    ));
    assert!(matches!(
        validated_dimensions(0, 16, 0),
        Err(AvcodecError::UnsupportedFrame(0))
    ));
    assert!(matches!(
        validated_dimensions(-4, 16, 0),
        Err(AvcodecError::UnsupportedFrame(0))
    ));
    assert!(matches!(
        validated_dimensions(MAX_DIMENSION.cast_signed() + 1, 16, 0),
        Err(AvcodecError::UnsupportedFrame(0))
    ));

    let mut buf = [0u8; 32];
    let buf_ref = Some((buf.as_ptr(), buf.len()));
    assert!(matches!(
        slice_plane(ptr::null_mut(), 8, 8, 4, 1, 0, buf_ref),
        Err(AvcodecError::UnsupportedFrame(0))
    ));
    assert!(matches!(
        slice_plane(buf.as_mut_ptr(), 0, 8, 4, 1, 0, buf_ref),
        Err(AvcodecError::UnsupportedFrame(0))
    ));
    assert!(matches!(
        slice_plane(buf.as_mut_ptr(), 4, 8, 4, 1, 0, buf_ref),
        Err(AvcodecError::UnsupportedFrame(0))
    ));
    assert!(slice_plane(buf.as_mut_ptr(), 8, 8, 4, 1, 0, buf_ref).is_ok());
}

#[test]
#[cfg(feature = "video")]
fn slice_plane_validates_avbuffer_bounds_and_tight_last_row() {
    let mut buf = [0u8; 32];
    assert!(matches!(
        slice_plane(buf.as_mut_ptr(), 8, 8, 4, 1, 0, None),
        Err(AvcodecError::UnsupportedFrame(0))
    ));
    assert!(matches!(
        slice_plane(buf.as_mut_ptr(), 8, 8, 4, 1, 0, Some((buf.as_ptr(), 31))),
        Err(AvcodecError::UnsupportedFrame(0))
    ));

    // Tightly allocated plane without trailing stride padding after the last row:
    // (2 - 1) * 8 + 3 = 11 bytes.
    let mut tight = [0u8; 11];
    let plane = slice_plane(
        tight.as_mut_ptr(),
        8,
        3,
        2,
        1,
        0,
        Some((tight.as_ptr(), tight.len())),
    )
    .expect("tight plane without trailing padding succeeds");
    assert_eq!(plane.samples.len(), 11);
    assert!(matches!(
        slice_plane(
            tight.as_mut_ptr(),
            8,
            3,
            2,
            1,
            0,
            Some((tight.as_ptr(), 10)),
        ),
        Err(AvcodecError::UnsupportedFrame(0))
    ));
}

#[test]
#[cfg(feature = "video")]
fn packed_rgb_validates_bottom_up_negative_linesize_against_buffer_bounds() {
    let mut rgb = [0u8; 12]; // 2x2 BGR24, 6 bytes per row
    // SAFETY: `rgb` has 2 rows of 6 bytes; row 1 starts at offset 6.
    let bottom_row = unsafe { rgb.as_mut_ptr().add(6) };
    let (plane, flipped) = slice_packed_rgb_plane(
        bottom_row,
        -6,
        (2, 2),
        3,
        3,
        Some((rgb.as_ptr(), rgb.len())),
    )
    .expect("validated negative linesize succeeds");
    assert!(flipped);
    assert_eq!(plane.stride, 6);
    assert_eq!(plane.samples.len(), 12);
    assert!(slice_packed_rgb_plane(bottom_row, -6, (2, 2), 3, 3, None).is_err());
    assert!(
        slice_packed_rgb_plane(
            bottom_row,
            -6,
            (2, 2),
            3,
            3,
            Some((bottom_row.cast_const(), 6))
        )
        .is_err()
    );
}

#[test]
fn soname_list_pins_explicit_major_versions() {
    assert_ne!(LIBRARIES.as_slice(), [""; 0]);
    for name in LIBRARIES {
        let major = name
            .strip_prefix("libavcodec.so.")
            .and_then(|suffix| suffix.parse::<u32>().ok());
        assert!(
            major.is_some_and(|ver| (58..=63).contains(&ver)),
            "unexpected unpinned libavcodec SONAME: {name}"
        );
    }
}

#[test]
fn abi_version_gate_accepts_verified_majors_and_rejects_unknown() {
    for avcodec_major in 58..=63 {
        for avutil_major in 56..=59 {
            assert_eq!(
                frame_layout_for_abi(avcodec_major, avutil_major).expect("verified v59 ABI"),
                FrameLayout::V59
            );
        }
        for avutil_major in 60..=61 {
            assert_eq!(
                frame_layout_for_abi(avcodec_major, avutil_major).expect("verified v60 ABI"),
                FrameLayout::V60
            );
        }
    }
    for bad_avcodec in [0, 57, 64, 99] {
        assert!(matches!(
            frame_layout_for_abi(bad_avcodec, 60),
            Err(AvcodecError::Unavailable(_))
        ));
    }
    for bad_avutil in [0, 55, 62, 99] {
        assert!(matches!(
            frame_layout_for_abi(63, bad_avutil),
            Err(AvcodecError::Unavailable(_))
        ));
    }
}

#[test]
#[cfg(target_pointer_width = "64")]
fn packet_and_frame_heads_match_64bit_linux_abi() {
    assert_eq!(std::mem::offset_of!(AvPacketHead, buf), 0);
    assert_eq!(std::mem::offset_of!(AvPacketHead, pts), 8);
    assert_eq!(std::mem::offset_of!(AvPacketHead, dts), 16);
    assert_eq!(std::mem::offset_of!(AvPacketHead, data), 24);
    assert_eq!(std::mem::offset_of!(AvPacketHead, size), 32);

    assert_eq!(std::mem::offset_of!(AvFrameHeadV59, data), 0);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV59, linesize), 64);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV59, extended_data), 96);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV59, width), 104);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV59, height), 108);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV59, nb_samples), 112);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV59, format), 116);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV59, key_frame), 120);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV59, pict_type), 124);
    assert_eq!(
        std::mem::offset_of!(AvFrameHeadV59, sample_aspect_ratio),
        128
    );
    assert_eq!(std::mem::offset_of!(AvFrameHeadV59, pts), 136);

    assert_eq!(std::mem::offset_of!(AvFrameHeadV60, data), 0);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV60, linesize), 64);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV60, extended_data), 96);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV60, width), 104);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV60, height), 108);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV60, nb_samples), 112);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV60, format), 116);
    assert_eq!(std::mem::offset_of!(AvFrameHeadV60, pict_type), 120);
    assert_eq!(
        std::mem::offset_of!(AvFrameHeadV60, sample_aspect_ratio),
        124
    );
    assert_eq!(std::mem::offset_of!(AvFrameHeadV60, pts), 136);
}

#[test]
#[cfg(feature = "video")]
fn avcodec_video_preserves_bt2020_and_full_range_colour_metadata() {
    let Ok(mut decoder) = AvcodecVideo::open_by_name(c"h264") else {
        return;
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let clip = dir.path().join("bt2020_pq_full.h264");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=64x64:d=0.04:r=25",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-color_range",
            "pc",
            "-x264-params",
            "colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc",
            "-frames:v",
            "1",
            "-f",
            "h264",
        ])
        .arg(&clip)
        .status();
    if !status.is_ok_and(|s| s.success()) {
        return;
    }
    let bytes = std::fs::read(&clip).expect("read h264");
    let mut got_colour = None;
    decoder
        .send_packet(0, &bytes)
        .expect("send packet succeeds");
    decoder.send_eof().expect("send_eof succeeds");
    while decoder
        .receive_picture(0, |pic, _| {
            if let AvcodecPicture::Yuv(planes) = pic {
                got_colour = Some(planes.colour);
            }
            Ok::<_, ()>(())
        })
        .expect("receive succeeds")
        .is_some()
    {}
    let colour = got_colour.expect("decoded YUV picture");
    assert_eq!(
        colour.primaries, 9,
        "BT.2020 primaries expected: {colour:?}"
    );
    assert_eq!(colour.transfer, 16, "PQ transfer expected: {colour:?}");
    assert_eq!(colour.matrix, 9, "BT.2020nc matrix expected: {colour:?}");
    assert!(colour.full_range, "full range expected: {colour:?}");
}
