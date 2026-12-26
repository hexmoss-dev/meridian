use super::*;

fn roundtrip_codec(codec: VpxCodec) {
    if !available() {
        return;
    }
    let (width, height) = (64usize, 48usize);
    let mut encoder = VpxEncoder::new(codec, width as u32, height as u32, 30, 300_000).unwrap();
    let mut decoder = VpxDecoder::new(codec).unwrap();
    let luma = vec![128u8; width * height];
    let cb = vec![100u8; (width / 2) * (height / 2)];
    let cr = vec![150u8; (width / 2) * (height / 2)];

    let (pkt0, key0) = encoder
        .encode_i420(&luma, &cb, &cr, width, width / 2, 0, true)
        .unwrap();
    assert!(key0, "first forced frame must be keyframe");
    assert_ne!(pkt0, [] as [u8; 0]);

    encoder.set_bitrate(500_000).unwrap();
    let (pkt1, _) = encoder
        .encode_i420(&luma, &cb, &cr, width, width / 2, 1, false)
        .unwrap();
    assert_ne!(pkt1, [] as [u8; 0]);

    let (pkt2, key2) = encoder
        .encode_i420(&luma, &cb, &cr, width, width / 2, 2, true)
        .unwrap();
    assert!(key2, "PLI forced frame must be keyframe");

    let mut frame_count = 0usize;
    for pkt in [&pkt0, &pkt1, &pkt2] {
        decoder
            .decode_each(pkt, |planes| {
                assert_eq!((planes.luma.width, planes.luma.height), (64, 48));
                frame_count += 1;
                Ok(())
            })
            .unwrap();
    }
    assert_eq!(frame_count, 3);
}

#[test]
fn vp8_encode_and_decode_roundtrip() {
    roundtrip_codec(VpxCodec::Vp8);
}

#[test]
fn vp9_encode_and_decode_roundtrip() {
    roundtrip_codec(VpxCodec::Vp9);
}

#[test]
fn encoder_rejects_odd_dimensions() {
    assert!(matches!(
        VpxEncoder::new(VpxCodec::Vp8, 63, 48, 30, 300_000),
        Err(VpxError::Dimensions(63, 48))
    ));
    assert!(matches!(
        VpxEncoder::new(VpxCodec::Vp9, 64, 47, 30, 300_000),
        Err(VpxError::Dimensions(64, 47))
    ));
}

#[test]
#[cfg(target_pointer_width = "64")]
fn enc_cfg_prefix_matches_64bit_linux_abi() {
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, g_threads), 4);
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, g_w), 12);
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, g_h), 16);
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, g_timebase), 28);
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, g_error_resilient), 36);
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, g_lag_in_frames), 44);
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, rc_end_usage), 72);
    assert_eq!(
        std::mem::offset_of!(VpxEncCfgPrefix, rc_target_bitrate),
        112
    );
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, kf_mode), 160);
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, kf_max_dist), 168);
}

unsafe extern "C" fn stub_iface() -> *const c_void {
    ptr::null()
}

unsafe extern "C" fn stub_destroy(_ctx: *mut c_void) -> c_int {
    VPX_CODEC_OK
}

unsafe extern "C" fn stub_config_default(
    _iface: *const c_void,
    _cfg: *mut c_void,
    _usage: c_uint,
) -> c_int {
    VPX_CODEC_OK
}

unsafe extern "C" fn accept_only_abi<const TARGET: c_int>(
    _ctx: *mut c_void,
    _iface: *const c_void,
    _cfg: *const c_void,
    _flags: c_long,
    ver: c_int,
) -> c_int {
    if ver == TARGET {
        VPX_CODEC_OK
    } else {
        VPX_CODEC_ABI_MISMATCH
    }
}

fn stub_api_for_abi<const DEC: c_int, const ENC: c_int>(base: &Api) -> Api {
    Api {
        dec_abi: 0,
        enc_abi: 0,
        vp8_dx: stub_iface,
        vp9_dx: base.vp9_dx,
        vp8_cx: stub_iface,
        vp9_cx: base.vp9_cx,
        dec_init: accept_only_abi::<DEC>,
        decode: base.decode,
        get_frame: base.get_frame,
        enc_config_default: stub_config_default,
        enc_config_set: base.enc_config_set,
        enc_init: accept_only_abi::<ENC>,
        encode: base.encode,
        get_cx_data: base.get_cx_data,
        control: base.control,
        destroy: stub_destroy,
        error: base.error,
        _library: libloading::os::unix::Library::this().into(),
    }
}

#[test]
fn abi_probe_rejects_unverified_decoder_and_encoder_versions() {
    let Ok(base) = api() else {
        return;
    };
    assert_eq!(
        probe_decoder_abi(&stub_api_for_abi::<12, 39>(base)).expect("dec 12"),
        12
    );
    assert!(probe_decoder_abi(&stub_api_for_abi::<11, 39>(base)).is_err());
    assert!(probe_decoder_abi(&stub_api_for_abi::<13, 39>(base)).is_err());

    assert_eq!(
        probe_encoder_abi(&stub_api_for_abi::<12, 25>(base)).expect("enc 25"),
        25
    );
    assert_eq!(
        probe_encoder_abi(&stub_api_for_abi::<12, 39>(base)).expect("enc 39"),
        39
    );
    assert!(probe_encoder_abi(&stub_api_for_abi::<12, 24>(base)).is_err());
    assert!(probe_encoder_abi(&stub_api_for_abi::<12, 40>(base)).is_err());
}

#[test]
fn soname_list_pins_explicit_major_versions() {
    assert_ne!(LIBRARIES.as_slice(), [""; 0]);
    for name in LIBRARIES {
        let major = name
            .strip_prefix("libvpx.so.")
            .and_then(|suffix| suffix.parse::<u32>().ok());
        assert!(
            major.is_some_and(|ver| (7..=12).contains(&ver)),
            "unexpected libvpx SONAME: {name}"
        );
    }
}

#[test]
#[cfg(target_pointer_width = "64")]
fn vpx_image_and_cx_packet_match_64bit_linux_abi() {
    assert_eq!(size_of::<VpxImage>(), 136);
    assert_eq!(std::mem::offset_of!(VpxImage, fmt), 0);
    assert_eq!(std::mem::offset_of!(VpxImage, cs), 4);
    assert_eq!(std::mem::offset_of!(VpxImage, range), 8);
    assert_eq!(std::mem::offset_of!(VpxImage, w), 12);
    assert_eq!(std::mem::offset_of!(VpxImage, h), 16);
    assert_eq!(std::mem::offset_of!(VpxImage, bit_depth), 20);
    assert_eq!(std::mem::offset_of!(VpxImage, d_w), 24);
    assert_eq!(std::mem::offset_of!(VpxImage, d_h), 28);
    assert_eq!(std::mem::offset_of!(VpxImage, r_w), 32);
    assert_eq!(std::mem::offset_of!(VpxImage, r_h), 36);
    assert_eq!(std::mem::offset_of!(VpxImage, x_chroma_shift), 40);
    assert_eq!(std::mem::offset_of!(VpxImage, y_chroma_shift), 44);
    assert_eq!(std::mem::offset_of!(VpxImage, planes), 48);
    assert_eq!(std::mem::offset_of!(VpxImage, stride), 80);
    assert_eq!(std::mem::offset_of!(VpxImage, bps), 96);
    assert_eq!(std::mem::offset_of!(VpxImage, user_priv), 104);
    assert_eq!(std::mem::offset_of!(VpxImage, img_data), 112);
    assert_eq!(std::mem::offset_of!(VpxImage, img_data_owner), 120);
    assert_eq!(std::mem::offset_of!(VpxImage, self_allocd), 124);
    assert_eq!(std::mem::offset_of!(VpxImage, fb_priv), 128);

    assert_eq!(std::mem::offset_of!(CxFramePacket, kind), 0);
    assert_eq!(std::mem::offset_of!(CxFramePacket, buf), 8);
    assert_eq!(std::mem::offset_of!(CxFramePacket, sz), 16);
    assert_eq!(std::mem::offset_of!(CxFramePacket, pts), 24);
    assert_eq!(std::mem::offset_of!(CxFramePacket, duration), 32);
    assert_eq!(std::mem::offset_of!(CxFramePacket, flags), 40);

    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, g_usage), 0);
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, g_profile), 8);
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, g_bit_depth), 20);
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, g_input_bit_depth), 24);
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, g_pass), 40);
    assert_eq!(
        std::mem::offset_of!(VpxEncCfgPrefix, rc_twopass_stats_in),
        80
    );
    assert_eq!(
        std::mem::offset_of!(VpxEncCfgPrefix, rc_firstpass_mb_stats_in),
        96
    );
    assert_eq!(std::mem::offset_of!(VpxEncCfgPrefix, kf_min_dist), 164);
}

fn synthetic_vpx_image(
    fmt: c_uint,
    bit_depth: c_uint,
    allocated: (c_uint, c_uint),
    display: (c_uint, c_uint),
    chroma_shift: (c_uint, c_uint),
    planes: [*mut u8; 4],
    stride: [c_int; 4],
) -> VpxImage {
    VpxImage {
        fmt,
        cs: VPX_CS_BT_709,
        range: 0,
        w: allocated.0,
        h: allocated.1,
        bit_depth,
        d_w: display.0,
        d_h: display.1,
        r_w: display.0,
        r_h: display.1,
        x_chroma_shift: chroma_shift.0,
        y_chroma_shift: chroma_shift.1,
        planes,
        stride,
        bps: 12,
        user_priv: ptr::null_mut(),
        img_data: ptr::null_mut(),
        img_data_owner: 0,
        self_allocd: 0,
        fb_priv: ptr::null_mut(),
    }
}

#[test]
fn planes_from_vpx_image_rejects_out_of_bounds_display_and_short_stride() {
    let mut y = vec![0u8; 64 * 64 * 2];
    let mut u = vec![0u8; 64 * 64 * 2];
    let mut v = vec![0u8; 64 * 64 * 2];
    let ptrs = [
        y.as_mut_ptr(),
        u.as_mut_ptr(),
        v.as_mut_ptr(),
        ptr::null_mut(),
    ];

    let oob_w = synthetic_vpx_image(
        VPX_IMG_FMT_I420,
        8,
        (8, 16),
        (16, 16),
        (1, 1),
        ptrs,
        [16, 8, 8, 0],
    );
    assert!(
        planes_from_vpx_image(&oob_w).is_err(),
        "d_w > w must be rejected"
    );

    let oob_h = synthetic_vpx_image(
        VPX_IMG_FMT_I420,
        8,
        (16, 8),
        (16, 16),
        (1, 1),
        ptrs,
        [16, 8, 8, 0],
    );
    assert!(
        planes_from_vpx_image(&oob_h).is_err(),
        "d_h > h must be rejected"
    );

    let short_stride_16 = synthetic_vpx_image(
        VPX_IMG_FMT_I42016,
        10,
        (16, 16),
        (16, 16),
        (1, 1),
        ptrs,
        [16, 8, 8, 0],
    );
    assert!(
        planes_from_vpx_image(&short_stride_16).is_err(),
        "I42016 with stride < width * 2 must be rejected"
    );

    let short_stride_8 = synthetic_vpx_image(
        VPX_IMG_FMT_I420,
        8,
        (16, 16),
        (16, 16),
        (1, 1),
        ptrs,
        [8, 8, 8, 0],
    );
    assert!(
        planes_from_vpx_image(&short_stride_8).is_err(),
        "I420 with stride < width must be rejected"
    );
}

#[test]
fn planes_from_vpx_image_validates_depth_and_chroma_shift() {
    let mut y = vec![0u8; 64 * 64 * 2];
    let mut u = vec![0u8; 64 * 64 * 2];
    let mut v = vec![0u8; 64 * 64 * 2];
    let ptrs = [
        y.as_mut_ptr(),
        u.as_mut_ptr(),
        v.as_mut_ptr(),
        ptr::null_mut(),
    ];

    for bad_depth in [0, 1, 8, 16, 255] {
        let bad = synthetic_vpx_image(
            VPX_IMG_FMT_I42016,
            bad_depth,
            (16, 16),
            (16, 16),
            (1, 1),
            ptrs,
            [32, 16, 16, 0],
        );
        assert!(
            planes_from_vpx_image(&bad).is_err(),
            "I42016 bit_depth {bad_depth} must be rejected"
        );
    }

    let bad_shift = synthetic_vpx_image(
        VPX_IMG_FMT_I420,
        8,
        (16, 16),
        (16, 16),
        (2, 2),
        ptrs,
        [16, 8, 8, 0],
    );
    assert!(
        planes_from_vpx_image(&bad_shift).is_err(),
        "unsupported chroma shift (2, 2) must be rejected"
    );

    let full_chroma = synthetic_vpx_image(
        VPX_IMG_FMT_I420,
        8,
        (16, 16),
        (16, 16),
        (0, 0),
        ptrs,
        [16, 16, 16, 0],
    );
    let planes = planes_from_vpx_image(&full_chroma).expect("4:4:4 shift");
    assert_eq!(planes.layout, Chroma::Full);

    let valid_10 = synthetic_vpx_image(
        VPX_IMG_FMT_I42016,
        10,
        (16, 16),
        (16, 16),
        (1, 1),
        ptrs,
        [32, 16, 16, 0],
    );
    let planes_10 = planes_from_vpx_image(&valid_10).expect("valid 10-bit I42016");
    assert_eq!(planes_10.depth, 10);
    assert_eq!(planes_10.layout, Chroma::Half);
}
