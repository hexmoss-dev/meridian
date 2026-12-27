use super::*;

#[test]
fn converts_nv12_rgba_and_yuy2_camera_pixels_to_opaque_argb8888() {
    // 2x2 neutral gray NV12
    let nv12 = [128u8, 128, 128, 128, 128, 128];
    let (stride, bgrx) = pixels_to_argb8888(CameraPixelFormat::Nv12, 2, 2, 2, &nv12).expect("nv12");
    assert_eq!(stride, 8);
    assert_eq!(bgrx.len(), 16);
    assert_eq!(&bgrx[0..4], &[128, 128, 128, 255]);

    // 2x1 RGBA -> BGRA opaque
    let rgba = [10u8, 20, 30, 0, 40, 50, 60, 128];
    let (stride, bgrx) = pixels_to_argb8888(CameraPixelFormat::Rgba, 2, 1, 8, &rgba).expect("rgba");
    assert_eq!(stride, 8);
    assert_eq!(bgrx, vec![30, 20, 10, 255, 60, 50, 40, 255]);

    // 2x1 YUY2 neutral gray
    let yuy2 = [128u8, 128, 128, 128];
    let (_, bgrx) = pixels_to_argb8888(CameraPixelFormat::Yuy2, 2, 1, 4, &yuy2).expect("yuy2");
    assert_eq!(&bgrx[0..8], &[128, 128, 128, 255, 128, 128, 128, 255]);

    // Odd-width 3x2 NV12 (stride 4) preserves chroma on the 3rd column.
    let nv12_odd = [
        128u8, 128, 128, 0, // row 0
        128, 128, 128, 0, // row 1
        128, 200, 128, 200, // uv row 0: high Cr on both columns
    ];
    let (stride, bgrx) = pixels_to_argb8888_with_color(
        CameraPixelFormat::Nv12,
        3,
        2,
        4,
        CameraColorMatrix::Bt601,
        true,
        &nv12_odd,
    )
    .expect("odd nv12");
    assert_eq!(stride, 12);
    // 3rd pixel (col 2) must receive Cr=200 (high red), not neutral gray 128.
    assert!(bgrx[8 + 2] > 180, "expected reddish pixel on odd column");
    assert_eq!(bgrx[8 + 3], 0xff);

    // Odd-width 3x1 YUY2 leaves trailing column opaque.
    let yuy2_odd = [128u8, 128, 128, 128, 200, 128, 0, 128];
    let (_, bgrx) =
        pixels_to_argb8888(CameraPixelFormat::Yuy2, 3, 1, 8, &yuy2_odd).expect("odd yuy2");
    assert_eq!(bgrx.len(), 12);
    assert_eq!(&bgrx[8..12], &[200, 200, 200, 255]);
}

#[test]
fn respects_limited_vs_full_range_and_color_matrix() {
    // Y=16, U=128, V=128 is pure black in limited range, dark gray in full range.
    let nv12 = [16u8, 16, 16, 16, 128, 128];
    let (_, limited) = pixels_to_argb8888_with_color(
        CameraPixelFormat::Nv12,
        2,
        2,
        2,
        CameraColorMatrix::Bt709,
        false,
        &nv12,
    )
    .expect("limited");
    let (_, full) = pixels_to_argb8888_with_color(
        CameraPixelFormat::Nv12,
        2,
        2,
        2,
        CameraColorMatrix::Bt709,
        true,
        &nv12,
    )
    .expect("full");
    assert_eq!(&limited[0..4], &[0, 0, 0, 255]);
    assert_eq!(&full[0..4], &[16, 16, 16, 255]);
}

#[test]
fn encodes_camera_pixels_and_linear_dmabuf_frames() {
    use meridian_media::live::{LiveEncoderConfig, supported_live_encoders};
    use rustix::fs::{MemfdFlags, memfd_create};
    use std::io::Write;

    let Some(&codec) = supported_live_encoders().first() else {
        return;
    };
    let mut encoder = LiveVideoEncoder::open(LiveEncoderConfig {
        codec,
        width: 64,
        height: 48,
        fps: 30,
        bitrate_bps: 250_000,
    })
    .expect("encoder opens");

    // CPU YUY2 frame
    let yuy2_frame = CameraFrame {
        width: 64,
        height: 48,
        pts_ns: 0,
        data: CameraFrameData::Pixels {
            format: CameraPixelFormat::Yuy2,
            stride: 128,
            color_matrix: CameraColorMatrix::Bt601,
            full_range: true,
            bytes: vec![128u8; 128 * 48],
        },
        release: None,
    };
    let encoded_yuy2 = encode_frame(&mut encoder, &yuy2_frame).expect("encode yuy2");
    assert_ne!(encoded_yuy2.data, [] as [u8; 0]);

    // Linear NV12 DMABUF frame (memfd-backed)
    let mut nv12 = vec![120u8; 64 * 48];
    nv12.extend(std::iter::repeat_n(128u8, 64 * 24));
    let fd = memfd_create("cam-dmabuf-test", MemfdFlags::CLOEXEC).expect("memfd");
    let mut file = std::fs::File::from(fd);
    file.write_all(&nv12).expect("write");
    let dmabuf_frame = CameraFrame {
        width: 64,
        height: 48,
        pts_ns: 33_333_333,
        data: CameraFrameData::Dmabuf {
            fourcc: CameraPixelFormat::Nv12.drm_fourcc(),
            modifier: 0,
            planes: vec![CameraPlane {
                fd: OwnedFd::from(file),
                offset: 0,
                stride: 64,
            }],
            color_matrix: CameraColorMatrix::Bt709,
            full_range: false,
        },
        release: None,
    };
    let encoded_dmabuf = encode_frame(&mut encoder, &dmabuf_frame).expect("encode linear dmabuf");
    assert_ne!(encoded_dmabuf.data, [] as [u8; 0]);

    // Dimension mismatch returns InvalidDimensions.
    let wrong_size = CameraFrame {
        width: 32,
        height: 24,
        pts_ns: 66_000_000,
        data: CameraFrameData::Pixels {
            format: CameraPixelFormat::Rgba,
            stride: 128,
            color_matrix: CameraColorMatrix::Bt601,
            full_range: true,
            bytes: vec![0u8; 128 * 24],
        },
        release: None,
    };
    assert!(matches!(
        encode_frame(&mut encoder, &wrong_size),
        Err(LiveCodecError::InvalidDimensions(32, 24))
    ));
}

#[test]
fn encodes_i420_rgb_and_rejects_short_or_tiled_frames() {
    use meridian_media::live::{LiveEncoderConfig, supported_live_encoders};
    use rustix::fs::{MemfdFlags, memfd_create};
    use std::io::Write;

    let Some(&codec) = supported_live_encoders().first() else {
        return;
    };
    let mut encoder = LiveVideoEncoder::open(LiveEncoderConfig {
        codec,
        width: 64,
        height: 48,
        fps: 30,
        bitrate_bps: 250_000,
    })
    .expect("encoder opens");

    let pixel_frame = |format, stride, bytes, pts_ns| CameraFrame {
        width: 64,
        height: 48,
        pts_ns,
        data: CameraFrameData::Pixels {
            format,
            stride,
            color_matrix: CameraColorMatrix::Bt601,
            full_range: true,
            bytes,
        },
        release: None,
    };

    // I420, RGBA, and BGRA pixel paths all encode cleanly.
    let i420_frame = pixel_frame(
        CameraPixelFormat::I420,
        64,
        vec![128u8; 64 * 48 * 3 / 2],
        100_000_000,
    );
    assert_ne!(
        encode_frame(&mut encoder, &i420_frame).expect("i420").data,
        [] as [u8; 0]
    );
    let rgba_frame = pixel_frame(
        CameraPixelFormat::Rgba,
        64 * 4,
        vec![100u8; 64 * 48 * 4],
        133_000_000,
    );
    assert_ne!(
        encode_frame(&mut encoder, &rgba_frame).expect("rgba").data,
        [] as [u8; 0]
    );
    let bgra_frame = pixel_frame(
        CameraPixelFormat::Bgra,
        64 * 4,
        vec![100u8; 64 * 48 * 4],
        166_000_000,
    );
    assert_ne!(
        encode_frame(&mut encoder, &bgra_frame).expect("bgra").data,
        [] as [u8; 0]
    );

    // Short YUY2 input returns ShortInput.
    let short_yuy2 = pixel_frame(CameraPixelFormat::Yuy2, 128, vec![0u8; 16], 200_000_000);
    assert!(matches!(
        encode_frame(&mut encoder, &short_yuy2),
        Err(LiveCodecError::ShortInput(64, 48))
    ));

    // Tiled DMABUF returns Io(Unsupported).
    let tiled_fd = memfd_create("cam-tiled-test", MemfdFlags::CLOEXEC).expect("memfd");
    let mut tiled_file = std::fs::File::from(tiled_fd);
    tiled_file.write_all(&[0u8; 64 * 48 * 4]).expect("write");
    let tiled_dmabuf = CameraFrame {
        width: 64,
        height: 48,
        pts_ns: 233_000_000,
        data: CameraFrameData::Dmabuf {
            fourcc: CameraPixelFormat::Rgba.drm_fourcc(),
            modifier: 0x0100_0000_0000_0001,
            planes: vec![CameraPlane {
                fd: OwnedFd::from(tiled_file),
                offset: 0,
                stride: 64 * 4,
            }],
            color_matrix: CameraColorMatrix::Bt601,
            full_range: true,
        },
        release: None,
    };
    assert!(matches!(
        encode_frame(&mut encoder, &tiled_dmabuf),
        Err(LiveCodecError::Io(ref e)) if e.kind() == io::ErrorKind::Unsupported
    ));
}

#[test]
fn rejects_i420_stride_narrower_than_width() {
    use meridian_media::live::{LiveEncoderConfig, supported_live_encoders};

    let Some(&codec) = supported_live_encoders().first() else {
        return;
    };
    let mut encoder = LiveVideoEncoder::open(LiveEncoderConfig {
        codec,
        width: 64,
        height: 48,
        fps: 30,
        bitrate_bps: 250_000,
    })
    .expect("encoder opens");

    for bad_stride in [0u32, 32, 63] {
        let short_i420 = CameraFrame {
            width: 64,
            height: 48,
            pts_ns: 210_000_000,
            data: CameraFrameData::Pixels {
                format: CameraPixelFormat::I420,
                stride: bad_stride,
                bytes: vec![128u8; 64 * 48 * 3 / 2],
                color_matrix: CameraColorMatrix::Bt601,
                full_range: true,
            },
            release: None,
        };
        assert!(
            matches!(
                encode_frame(&mut encoder, &short_i420),
                Err(LiveCodecError::ShortInput(64, 48))
            ),
            "I420 stride {bad_stride} < width 64 must return ShortInput"
        );
    }
}

#[test]
fn push_camera_frame_holds_dmabuf_release_until_frame_pusher_releases() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    struct Preview {
        sink: crate::image::FrameSink,
    }
    impl crate::App for Preview {
        type Message = ();
        fn update(&mut self, (): ()) {}
        fn body(&self, _: &crate::Context) -> crate::Body<()> {
            crate::Body::page(crate::Page::new(crate::frame_sink_contain(&self.sink)))
        }
    }

    let mut driver = crate::testing::AppDriver::new(|sender| Preview {
        sink: sender.frame_sink(),
    });
    let pusher = driver.with(|app| app.sink.pusher());
    let released = Arc::new(AtomicBool::new(false));
    let mark_released = Arc::clone(&released);
    let fd = rustix::fs::memfd_create("cam-release-test", rustix::fs::MemfdFlags::CLOEXEC)
        .expect("memfd");
    let frame = CameraFrame {
        width: 320,
        height: 240,
        pts_ns: 0,
        data: CameraFrameData::Dmabuf {
            fourcc: CameraPixelFormat::Rgba.drm_fourcc(),
            modifier: 0,
            planes: vec![CameraPlane {
                fd,
                offset: 0,
                stride: 320 * 4,
            }],
            color_matrix: CameraColorMatrix::Bt709,
            full_range: true,
        },
        release: Some(CameraFrameRelease::new(move || {
            mark_released.store(true, Ordering::Release);
        })),
    };

    assert!(push_frame(&pusher, frame));
    assert!(
        !released.load(Ordering::Acquire),
        "DMABUF release must stay held while FramePusher still owns the frame"
    );

    driver.run_until("pushed camera dmabuf reaches sink", |d| {
        d.with(|app| app.sink.size()) == Some((320, 240))
    });
    drop(driver);
    drop(pusher);
    assert!(
        released.load(Ordering::Acquire),
        "DMABUF release must run once FramePusher releases the frame"
    );
}

#[test]
fn yuy2_to_nv12_preserves_odd_columns_and_rows() {
    // 3x3 YUY2 (min stride = ceil(3/2)*4 = 8 bytes/row).
    // Row 0: col0 Y=10, col1 Y=20, UV=(100,140) | col2 Y=30, UV=(110,150)
    // Row 1: col0 Y=40, col1 Y=50, UV=(100,140) | col2 Y=60, UV=(110,150)
    // Row 2: col0 Y=70, col1 Y=80, UV=(120,160) | col2 Y=90, UV=(130,170)
    let yuy2 = [
        10u8, 100, 20, 140, 30, 110, 0, 150, // row 0
        40, 100, 50, 140, 60, 110, 0, 150, // row 1
        70, 120, 80, 160, 90, 130, 0, 170, // row 2
    ];
    let (nv12_stride, nv12) = convert_yuy2_to_nv12(&yuy2, 3, 3, 8).expect("odd 3x3 yuy2");
    assert_eq!(nv12_stride, 4);
    assert_eq!(
        nv12.len(),
        nv12_stride * 3 + nv12_stride * 2,
        "NV12 must include odd UV row and stride"
    );
    assert_eq!(nv12[2], 30, "odd column Y must be copied");
    assert_eq!(nv12[nv12_stride * 2 + 2], 90, "odd corner Y must be copied");
    let uv = &nv12[nv12_stride * 3..];
    assert_eq!(&uv[0..4], &[100, 140, 110, 150], "row 0-1 UV pairs");
    assert_eq!(&uv[4..8], &[120, 160, 130, 170], "odd bottom row UV pairs");

    // Round-trips cleanly through NV12 -> BGRX decoder.
    let (bgrx_stride, bgrx) =
        pixels_to_argb8888(CameraPixelFormat::Nv12, 3, 3, nv12_stride as u32, &nv12)
            .expect("decode odd nv12");
    assert_eq!(bgrx_stride, 12);
    assert_eq!(bgrx.len(), 36);

    // Short stride (w * 2 = 6 < ceil(w/2) * 4 = 8) on odd width must be rejected.
    assert!(convert_yuy2_to_nv12(&[0u8; 12], 3, 2, 6).is_none());
    assert!(convert_yuy2_to_nv12(&yuy2, 0, 3, 8).is_none());
    assert!(convert_yuy2_to_nv12(&yuy2, 3, 0, 8).is_none());
}
