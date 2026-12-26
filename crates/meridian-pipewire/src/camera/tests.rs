use super::*;
use crate::object_of;

#[test]
fn video_enum_format_serializes_valid_pod() {
    let bytes = video_enum_format_pod(1280, 720, 30);
    let obj = object_of(Pod::from_bytes(&bytes)).expect("valid video format pod");
    assert_eq!(obj.type_, spa_sys::SPA_TYPE_OBJECT_Format);
    assert_eq!(obj.id, spa_sys::SPA_PARAM_EnumFormat);
    assert_eq!(obj.properties.len(), 5);

    let dmabuf_bytes = video_enum_format_dmabuf_pod(1280, 720, 30);
    let dmabuf_obj = object_of(Pod::from_bytes(&dmabuf_bytes)).expect("valid dmabuf format");
    assert_eq!(dmabuf_obj.properties.len(), 6);
    assert!(
        dmabuf_obj
            .properties
            .iter()
            .any(|p| p.key == spa_sys::SPA_FORMAT_VIDEO_modifier)
    );
}

#[test]
fn dmabuf_enum_format_omits_dont_fixate_for_single_linear_modifier() {
    let dmabuf_bytes = video_enum_format_dmabuf_pod(1280, 720, 30);
    let pod = Pod::from_bytes(&dmabuf_bytes).expect("valid dmabuf format pod");
    let obj = object_of(Some(pod)).expect("valid format object");
    let modifier_prop = obj
        .properties
        .iter()
        .find(|p| p.key == spa_sys::SPA_FORMAT_VIDEO_modifier)
        .expect("modifier property present");
    let mandatory = PropertyFlags::from_bits_truncate(spa_sys::SPA_POD_PROP_FLAG_MANDATORY);
    let dont_fixate = PropertyFlags::from_bits_truncate(spa_sys::SPA_POD_PROP_FLAG_DONT_FIXATE);
    assert!(modifier_prop.flags.contains(mandatory));
    assert!(
        !modifier_prop.flags.contains(dont_fixate),
        "single linear modifier must not suppress SPA fixation"
    );
    assert_eq!(modifier_prop.value, Value::Long(0));

    let mut parsed = VideoInfoRaw::new();
    let _ = parsed.parse(pod);
    assert!(parsed.flags().contains(VideoFlags::MODIFIER));
    assert!(
        !parsed
            .flags()
            .contains(VideoFlags::MODIFIER_FIXATION_REQUIRED)
    );
}

#[test]
fn fixated_dmabuf_format_preserves_video_info_without_dont_fixate() {
    let mut info = VideoInfoRaw::new();
    info.set_format(VideoFormat::NV12);
    info.set_size(Rectangle {
        width: 1280,
        height: 720,
    });
    info.set_framerate(Fraction { num: 30, denom: 1 });
    info.set_flags(VideoFlags::MODIFIER | VideoFlags::MODIFIER_FIXATION_REQUIRED);

    let bytes = fixated_dmabuf_format_pod(&info);
    let pod = Pod::from_bytes(&bytes).expect("valid fixated format pod");
    let mut parsed = VideoInfoRaw::new();
    parsed
        .parse(pod)
        .expect("fixated pod parses as VideoInfoRaw");
    assert_eq!(parsed.format(), VideoFormat::NV12);
    assert_eq!(
        parsed.size(),
        Rectangle {
            width: 1280,
            height: 720
        }
    );
    assert_eq!(parsed.framerate(), Fraction { num: 30, denom: 1 });
    assert_eq!(parsed.modifier(), DRM_MOD_LINEAR);
    assert!(parsed.flags().contains(VideoFlags::MODIFIER));
    assert!(
        !parsed
            .flags()
            .contains(VideoFlags::MODIFIER_FIXATION_REQUIRED)
    );
}

#[test]
fn format_offer_order_respects_prefer_cpu_for_initial_and_fixated_pods() {
    assert!(!CameraConfig::default().prefer_cpu);

    let shm = video_enum_format_pod(1280, 720, 30);
    let dmabuf = video_enum_format_dmabuf_pod(1280, 720, 30);
    let has_modifier = |bytes: &[u8]| {
        object_of(Pod::from_bytes(bytes)).is_some_and(|obj| {
            obj.properties
                .iter()
                .any(|p| p.key == spa_sys::SPA_FORMAT_VIDEO_modifier)
        })
    };

    let dmabuf_first = format_offer_order(false, shm.as_slice(), dmabuf.as_slice());
    assert!(has_modifier(dmabuf_first[0]));
    assert!(!has_modifier(dmabuf_first[1]));

    let cpu_first = format_offer_order(true, shm.as_slice(), dmabuf.as_slice());
    assert!(!has_modifier(cpu_first[0]));
    assert!(has_modifier(cpu_first[1]));

    let mut info = VideoInfoRaw::new();
    info.set_format(VideoFormat::NV12);
    info.set_size(Rectangle {
        width: 1280,
        height: 720,
    });
    info.set_framerate(Fraction { num: 30, denom: 1 });
    let fixated = fixated_dmabuf_format_pod(&info);
    let fixated_cpu_first = format_offer_order(true, shm.as_slice(), fixated.as_slice());
    assert!(!has_modifier(fixated_cpu_first[0]));
    assert!(has_modifier(fixated_cpu_first[1]));
}

#[test]
fn buffer_params_serializes_dmabuf_and_shm() {
    let with_dmabuf = buffer_params_pod(true);
    let obj = object_of(Pod::from_bytes(&with_dmabuf)).expect("valid buffer params pod");
    assert_eq!(obj.type_, spa_sys::SPA_TYPE_OBJECT_ParamBuffers);
    let Value::Int(mask_dmabuf) = obj.properties[0].value else {
        panic!("expected Int dataType");
    };
    assert_ne!(mask_dmabuf & (1 << spa_sys::SPA_DATA_DmaBuf), 0);

    let shm_only = buffer_params_pod(false);
    let obj_shm = object_of(Pod::from_bytes(&shm_only)).expect("valid shm buffer params pod");
    let Value::Int(mask_shm) = obj_shm.properties[0].value else {
        panic!("expected Int dataType");
    };
    assert_eq!(mask_shm & (1 << spa_sys::SPA_DATA_DmaBuf), 0);
    assert_ne!(mask_shm & (1 << spa_sys::SPA_DATA_MemFd), 0);
}

#[test]
fn pack_cpu_planes_handles_zero_stride_and_multiplane_nv12_and_i420() {
    // Single plane with stride == 0 falls back to default_stride.
    let single = [10u8; 4 * 2 * 4];
    let (stride, bytes) =
        pack_cpu_planes(CameraPixelFormat::Rgba, 4, 2, &[(&single, 0)]).expect("single");
    assert_eq!(stride, 16);
    assert_eq!(bytes.len(), single.len());

    // Multi-plane NV12 with padded strides packs tightly into contiguous Y + UV.
    let y = [1u8, 2, 0, 0, 3, 4, 0, 0]; // 2x2 with stride 4
    let uv = [100u8, 200, 0, 0]; // 1 UV row with stride 4
    let (stride, packed) =
        pack_cpu_planes(CameraPixelFormat::Nv12, 2, 2, &[(&y, 4), (&uv, 4)]).expect("nv12");
    assert_eq!(stride, 2);
    assert_eq!(packed, vec![1, 2, 3, 4, 100, 200]);

    // Multi-plane I420 with 3 separate planes.
    let y = [10u8, 20, 30, 40];
    let u = [110u8];
    let v = [220u8];
    let (stride, packed) =
        pack_cpu_planes(CameraPixelFormat::I420, 2, 2, &[(&y, 2), (&u, 1), (&v, 1)]).expect("i420");
    assert_eq!(stride, 2);
    assert_eq!(packed, vec![10, 20, 30, 40, 110, 220]);
}

#[test]
fn read_linear_pixels_reads_multiplane_dmabuf_and_rejects_tiled() {
    use rustix::fs::{MemfdFlags, memfd_create};
    use std::io::Write;

    let make_fd = |bytes: &[u8]| -> OwnedFd {
        let fd = memfd_create("cam-test", MemfdFlags::CLOEXEC).expect("memfd");
        let mut file = std::fs::File::from(fd);
        file.write_all(bytes).expect("write");
        OwnedFd::from(file)
    };

    // 2x2 NV12 split across two planes with 4-byte padded strides and non-zero offset.
    let y_fd = make_fd(&[0, 0, 10, 20, 0, 0, 30, 40, 0, 0]);
    let uv_fd = make_fd(&[99, 120, 140, 0, 0]);
    let frame = CameraFrame {
        width: 2,
        height: 2,
        pts_ns: 1_000,
        data: CameraFrameData::Dmabuf {
            fourcc: CameraPixelFormat::Nv12.drm_fourcc(),
            modifier: DRM_MOD_LINEAR,
            planes: vec![
                CameraPlane {
                    fd: y_fd,
                    offset: 2,
                    stride: 4,
                },
                CameraPlane {
                    fd: uv_fd,
                    offset: 1,
                    stride: 4,
                },
            ],
            color_matrix: CameraColorMatrix::Bt709,
            full_range: false,
        },
        release: None,
    };
    let pixels = frame
        .read_linear_pixels()
        .expect("linear read")
        .expect("some pixels");
    assert_eq!(pixels.format, CameraPixelFormat::Nv12);
    assert_eq!(pixels.stride, 2);
    assert_eq!(pixels.color_matrix, CameraColorMatrix::Bt709);
    assert!(!pixels.full_range);
    assert_eq!(pixels.bytes, vec![10, 20, 30, 40, 120, 140]);

    // Tiled modifier returns Ok(None) instead of misinterpreting swizzled bytes.
    let tiled_fd = make_fd(&[0u8; 16]);
    let tiled = CameraFrame {
        width: 2,
        height: 2,
        pts_ns: 2_000,
        data: CameraFrameData::Dmabuf {
            fourcc: CameraPixelFormat::Rgba.drm_fourcc(),
            modifier: 0x0100_0000_0000_0001,
            planes: vec![CameraPlane {
                fd: tiled_fd,
                offset: 0,
                stride: 8,
            }],
            color_matrix: CameraColorMatrix::Bt601,
            full_range: true,
        },
        release: None,
    };
    assert!(tiled.read_linear_pixels().expect("tiled ok").is_none());

    // Implicit/invalid DRM modifier (DRM_FORMAT_MOD_INVALID) is not guaranteed linear.
    let invalid_mod_fd = make_fd(&[0u8; 16]);
    let invalid_mod = CameraFrame {
        width: 2,
        height: 2,
        pts_ns: 3_000,
        data: CameraFrameData::Dmabuf {
            fourcc: CameraPixelFormat::Rgba.drm_fourcc(),
            modifier: 0x00ff_ffff_ffff_ffff,
            planes: vec![CameraPlane {
                fd: invalid_mod_fd,
                offset: 0,
                stride: 8,
            }],
            color_matrix: CameraColorMatrix::Bt601,
            full_range: true,
        },
        release: None,
    };
    assert!(
        invalid_mod
            .read_linear_pixels()
            .expect("invalid modifier ok")
            .is_none()
    );
}

#[test]
fn held_buffers_defer_release_and_ignore_removed_entries() {
    let mut held = HeldBuffers::new();
    let token_a = held.insert(101usize);
    let token_b = held.insert(202usize);

    let (tx, rx) = mpsc::channel();
    let guard_a = CameraFrameRelease::new(move || {
        let _ = tx.send(token_a);
    });
    assert!(rx.try_recv().is_err());

    drop(guard_a);
    let released_token = rx.try_recv().expect("drop sends release token");
    assert_eq!(held.take(released_token), Some(101usize));
    assert_eq!(held.take(released_token), None);

    held.remove_matching(&202usize);
    assert_eq!(held.take(token_b), None);
}

#[test]
fn pread_plane_bytes_handles_short_reads_and_volatile_copy_matches_unaligned_slices() {
    use rustix::fs::{MemfdFlags, memfd_create};
    use std::io::Write;

    let fd = memfd_create("cam-pread", MemfdFlags::CLOEXEC).expect("memfd");
    let mut file = std::fs::File::from(fd);
    let payload: Vec<u8> = (0..37u8).map(|i| i.wrapping_mul(7)).collect();
    file.write_all(&payload).expect("write");
    let fd = OwnedFd::from(file);

    // Asking past EOF truncates cleanly via pread without SIGBUS.
    let read = pread_plane_bytes(fd.as_fd(), 5, 64).expect("pread");
    assert_eq!(read, payload[5..]);

    for start in 0..9 {
        for len in [0, 1, 7, 8, 9, 15, 16, 23] {
            if start + len > payload.len() {
                continue;
            }
            #[expect(unsafe_code, reason = "tests volatile copy over in-bounds slice")]
            // SAFETY: `start + len <= payload.len()`.
            let copied = unsafe { copy_from_volatile(payload.as_ptr().add(start), len) };
            assert_eq!(copied, payload[start..start + len]);
        }
    }
}

#[test]
fn extract_frame_rejects_mixed_plane_dmabuf_and_excess_planes() {
    use rustix::fs::{MemfdFlags, memfd_create};
    use std::os::fd::AsRawFd as _;

    let fd = memfd_create("cam-dmabuf-test", MemfdFlags::CLOEXEC).expect("memfd");
    let info = NegotiatedVideo {
        format: CameraPixelFormat::Nv12,
        width: 64,
        height: 64,
        modifier: DRM_MOD_LINEAR,
        has_modifier: true,
        color_matrix: CameraColorMatrix::Bt709,
        full_range: false,
    };

    let mut chunks = [
        spa_sys::spa_chunk {
            offset: 0,
            size: 64 * 64,
            stride: 64,
            flags: 0,
        },
        spa_sys::spa_chunk {
            offset: 0,
            size: 64 * 32,
            stride: 64,
            flags: 0,
        },
    ];
    // Plane 0 is a valid DmaBuf, plane 1 is MemPtr with fd = 0 (stdin).
    let mut raw_mixed = [
        spa_sys::spa_data {
            type_: spa_sys::SPA_DATA_DmaBuf,
            flags: 0,
            fd: i64::from(fd.as_raw_fd()),
            mapoffset: 0,
            maxsize: 64 * 64,
            data: std::ptr::null_mut(),
            chunk: &raw mut chunks[0],
        },
        spa_sys::spa_data {
            type_: spa_sys::SPA_DATA_MemPtr,
            flags: 0,
            fd: 0,
            mapoffset: 0,
            maxsize: 64 * 32,
            data: std::ptr::null_mut(),
            chunk: &raw mut chunks[1],
        },
    ];
    #[expect(unsafe_code, reason = "constructs spa::buffer::Data slice for test")]
    // SAFETY: `pipewire::spa::buffer::Data` is repr(transparent) over `spa_sys::spa_data`.
    let mixed = unsafe {
        std::slice::from_raw_parts_mut(
            raw_mixed.as_mut_ptr().cast::<pipewire::spa::buffer::Data>(),
            raw_mixed.len(),
        )
    };
    assert!(
        extract_frame(mixed, info, 1000).is_none(),
        "mixed DmaBuf + MemPtr planes must be rejected instead of duping fd 0"
    );

    // More than 4 DRM planes must also be rejected.
    let mut chunk = spa_sys::spa_chunk {
        offset: 0,
        size: 64 * 64,
        stride: 64,
        flags: 0,
    };
    let mut raw_five = [spa_sys::spa_data {
        type_: spa_sys::SPA_DATA_DmaBuf,
        flags: 0,
        fd: i64::from(fd.as_raw_fd()),
        mapoffset: 0,
        maxsize: 64 * 64,
        data: std::ptr::null_mut(),
        chunk: &raw mut chunk,
    }; 5];
    #[expect(unsafe_code, reason = "constructs spa::buffer::Data slice for test")]
    // SAFETY: `pipewire::spa::buffer::Data` is repr(transparent) over `spa_sys::spa_data`.
    let five = unsafe {
        std::slice::from_raw_parts_mut(
            raw_five.as_mut_ptr().cast::<pipewire::spa::buffer::Data>(),
            raw_five.len(),
        )
    };
    assert!(
        extract_frame(five, info, 1000).is_none(),
        "DMABUF frames with > 4 planes must be rejected"
    );
}

#[test]
fn parse_camera_format_param_clears_stale_negotiated_on_reset_or_invalid() {
    let negotiated = Cell::new(None);
    let mut valid_info = VideoInfoRaw::new();
    valid_info.set_format(VideoFormat::NV12);
    valid_info.set_size(Rectangle {
        width: 1280,
        height: 720,
    });
    valid_info.set_framerate(Fraction { num: 30, denom: 1 });
    let valid_bytes = fixated_dmabuf_format_pod(&valid_info);
    let valid_pod = Pod::from_bytes(&valid_bytes).expect("valid pod");

    assert!(matches!(
        parse_camera_format_param(Some(valid_pod), &negotiated),
        Some(FormatAction::Ready(true))
    ));
    assert!(negotiated.get().is_some());

    // Format reset (`param = None`) must clear stale negotiated state.
    assert!(parse_camera_format_param(None, &negotiated).is_none());
    assert!(
        negotiated.get().is_none(),
        "param == None must clear stale NegotiatedVideo"
    );

    // Re-negotiate valid, then feed unsupported format -> must clear stale state.
    assert!(parse_camera_format_param(Some(valid_pod), &negotiated).is_some());
    assert!(negotiated.get().is_some());
    let bad_bytes = buffer_params_pod(false);
    let bad_pod = Pod::from_bytes(&bad_bytes).expect("non-video pod");
    assert!(parse_camera_format_param(Some(bad_pod), &negotiated).is_none());
    assert!(
        negotiated.get().is_none(),
        "unparseable format pod must clear stale NegotiatedVideo"
    );
}
