use std::{
    io::Cursor,
    os::fd::OwnedFd,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use rustix::fs::{MemfdFlags, fstat, memfd_create};

use crate::{
    avcodec::{
        AvcodecError,
        vaapi::{
            AV_DRM_MAX_PLANES, AvDrmFrameDescriptor, AvDrmLayerDescriptor, AvDrmObjectDescriptor,
            AvDrmPlaneDescriptor, DRM_FORMAT_MOD_INVALID, compute_hw_context_offsets,
            parse_va_surface_id, probe_live_hw_context_offsets, select_vld_profile,
            va_profiles_for_codec_name, validate_drm_descriptor,
        },
    },
    avformat::AvformatDemuxer,
    gpu::{ColorEncoding, YuvMatrix},
    live::{LiveEncoderConfig, LiveVideoEncoder, supported_live_encoders},
};

use super::*;

const NV12: u32 = u32::from_le_bytes(*b"NV12");
const P010: u32 = u32::from_le_bytes(*b"P010");
const R8: u32 = u32::from_le_bytes(*b"R8  ");
const GR88: u32 = u32::from_le_bytes(*b"GR88");
const R16: u32 = u32::from_le_bytes(*b"R16 ");
const GR32: u32 = u32::from_le_bytes(*b"GR32");

fn zero_drm_desc() -> AvDrmFrameDescriptor {
    AvDrmFrameDescriptor {
        nb_objects: 0,
        objects: [AvDrmObjectDescriptor {
            fd: -1,
            size: 0,
            format_modifier: 0,
        }; AV_DRM_MAX_PLANES],
        nb_layers: 0,
        layers: [AvDrmLayerDescriptor {
            format: 0,
            nb_planes: 0,
            planes: [AvDrmPlaneDescriptor {
                object_index: 0,
                offset: 0,
                pitch: 0,
            }; AV_DRM_MAX_PLANES],
        }; AV_DRM_MAX_PLANES],
    }
}

fn valid_nv12_desc() -> AvDrmFrameDescriptor {
    let mut desc = zero_drm_desc();
    desc.nb_objects = 1;
    desc.objects[0] = AvDrmObjectDescriptor {
        fd: 5,
        size: 64 * 96,
        format_modifier: 0,
    };
    desc.nb_layers = 1;
    desc.layers[0].format = NV12;
    desc.layers[0].nb_planes = 2;
    desc.layers[0].planes[0] = AvDrmPlaneDescriptor {
        object_index: 0,
        offset: 0,
        pitch: 64,
    };
    desc.layers[0].planes[1] = AvDrmPlaneDescriptor {
        object_index: 0,
        offset: 64 * 48,
        pitch: 64,
    };
    desc
}

fn make_memfd_planes(width: u32, height: u32, encoding: ColorEncoding) -> Planes {
    let fd: OwnedFd = memfd_create("vaapi-cache-test", MemfdFlags::CLOEXEC).expect("memfd");
    let fd2 = fd.try_clone().expect("clone memfd");
    Planes {
        fourcc: NV12,
        modifier: 0,
        width,
        height,
        planes: vec![(fd, 0, width), (fd2, width * height, width)],
        encoding,
    }
}

struct DropCounter(Arc<AtomicUsize>);

impl Drop for DropCounter {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

fn generate_ffmpeg_bitstream(args: &[&str], out: &std::path::Path) -> Option<Vec<u8>> {
    let status = std::process::Command::new("ffmpeg")
        .args(["-y", "-hide_banner", "-loglevel", "error"])
        .args(args)
        .arg(out)
        .status()
        .ok()?;
    if !status.success() {
        return None;
    }
    std::fs::read(out).ok()
}

fn assert_valid_dmabuf_slot(
    decoder: &VaapiDecoder,
    slot: usize,
    expected_size: (u32, u32),
    seen_inodes: &mut HashMap<usize, (u64, u64)>,
) -> (u32, ColorEncoding) {
    let DecodeBuffers::Dmabuf(buffers) = decoder.buffers() else {
        panic!("VA-API decoder must expose DecodeBuffers::Dmabuf");
    };
    let planes = &buffers[slot];
    assert_eq!((planes.width, planes.height), expected_size);
    assert_ne!(planes.modifier, DRM_FORMAT_MOD_INVALID);
    assert!(!planes.planes.is_empty() && planes.planes.len() <= AV_DRM_MAX_PLANES);
    for (fd, _off, stride) in &planes.planes {
        assert!(*stride > 0);
        let st = fstat(fd).expect("valid exported dmabuf fd");
        assert!(st.st_ino != 0 || st.st_dev != 0);
    }
    let st0 = fstat(&planes.planes[0].0).expect("fstat plane 0");
    if let Some(&prev) = seen_inodes.get(&slot) {
        assert_eq!(prev, (st0.st_dev, st0.st_ino), "slot {slot} inode drifted");
    }
    seen_inodes.insert(slot, (st0.st_dev, st0.st_ino));
    (planes.fourcc, planes.encoding)
}

#[test]
#[cfg(target_pointer_width = "64")]
fn drm_frame_descriptor_matches_64bit_linux_abi() {
    assert_eq!(std::mem::size_of::<AvDrmObjectDescriptor>(), 24);
    assert_eq!(std::mem::offset_of!(AvDrmObjectDescriptor, fd), 0);
    assert_eq!(std::mem::offset_of!(AvDrmObjectDescriptor, size), 8);
    assert_eq!(
        std::mem::offset_of!(AvDrmObjectDescriptor, format_modifier),
        16
    );

    assert_eq!(std::mem::size_of::<AvDrmPlaneDescriptor>(), 24);
    assert_eq!(std::mem::offset_of!(AvDrmPlaneDescriptor, object_index), 0);
    assert_eq!(std::mem::offset_of!(AvDrmPlaneDescriptor, offset), 8);
    assert_eq!(std::mem::offset_of!(AvDrmPlaneDescriptor, pitch), 16);

    assert_eq!(std::mem::size_of::<AvDrmLayerDescriptor>(), 104);
    assert_eq!(std::mem::offset_of!(AvDrmLayerDescriptor, format), 0);
    assert_eq!(std::mem::offset_of!(AvDrmLayerDescriptor, nb_planes), 4);
    assert_eq!(std::mem::offset_of!(AvDrmLayerDescriptor, planes), 8);

    assert_eq!(std::mem::size_of::<AvDrmFrameDescriptor>(), 528);
    assert_eq!(std::mem::offset_of!(AvDrmFrameDescriptor, nb_objects), 0);
    assert_eq!(std::mem::offset_of!(AvDrmFrameDescriptor, objects), 8);
    assert_eq!(std::mem::offset_of!(AvDrmFrameDescriptor, nb_layers), 104);
    assert_eq!(std::mem::offset_of!(AvDrmFrameDescriptor, layers), 112);
}

#[test]
fn drm_descriptor_parses_composed_and_separate_nv12_and_p010() {
    let mut composed = valid_nv12_desc();
    composed.objects[0].format_modifier = 0x0100_0000_0000_0002;
    let parsed = validate_drm_descriptor(&composed, 64, 48).expect("composed NV12");
    assert_eq!(parsed.fourcc, NV12);
    assert_eq!(parsed.modifier, 0x0100_0000_0000_0002);
    assert_eq!(parsed.planes, vec![(5, 0, 64), (5, 64 * 48, 64)]);

    let mut separate_nv12 = zero_drm_desc();
    separate_nv12.nb_objects = 1;
    separate_nv12.objects[0] = AvDrmObjectDescriptor {
        fd: 9,
        size: 640 * 720,
        format_modifier: 0,
    };
    separate_nv12.nb_layers = 2;
    separate_nv12.layers[0].format = R8;
    separate_nv12.layers[0].nb_planes = 1;
    separate_nv12.layers[0].planes[0] = AvDrmPlaneDescriptor {
        object_index: 0,
        offset: 0,
        pitch: 640,
    };
    separate_nv12.layers[1].format = GR88;
    separate_nv12.layers[1].nb_planes = 1;
    separate_nv12.layers[1].planes[0] = AvDrmPlaneDescriptor {
        object_index: 0,
        offset: 640 * 480,
        pitch: 640,
    };
    let parsed_sep = validate_drm_descriptor(&separate_nv12, 640, 480).expect("R8+GR88 -> NV12");
    assert_eq!(parsed_sep.fourcc, NV12);
    assert_eq!(parsed_sep.planes, vec![(9, 0, 640), (9, 640 * 480, 640)]);

    let mut separate_p010 = zero_drm_desc();
    separate_p010.nb_objects = 2;
    separate_p010.objects[0] = AvDrmObjectDescriptor {
        fd: 10,
        size: 1280 * 2 * 720,
        format_modifier: 42,
    };
    separate_p010.objects[1] = AvDrmObjectDescriptor {
        fd: 11,
        size: 1280 * 2 * 360,
        format_modifier: 42,
    };
    separate_p010.nb_layers = 2;
    separate_p010.layers[0].format = R16;
    separate_p010.layers[0].nb_planes = 1;
    separate_p010.layers[0].planes[0] = AvDrmPlaneDescriptor {
        object_index: 0,
        offset: 0,
        pitch: 2560,
    };
    separate_p010.layers[1].format = GR32;
    separate_p010.layers[1].nb_planes = 1;
    separate_p010.layers[1].planes[0] = AvDrmPlaneDescriptor {
        object_index: 1,
        offset: 0,
        pitch: 2560,
    };
    let parsed_p010 = validate_drm_descriptor(&separate_p010, 1280, 720).expect("R16+GR32 -> P010");
    assert_eq!(parsed_p010.fourcc, P010);
    assert_eq!(parsed_p010.modifier, 42);
    assert_eq!(parsed_p010.planes, vec![(10, 0, 2560), (11, 0, 2560)]);
}

#[test]
fn drm_descriptor_rejects_invalid_modifier_strides_planes_and_objects() {
    let mut bad_mod = valid_nv12_desc();
    bad_mod.objects[0].format_modifier = DRM_FORMAT_MOD_INVALID;
    assert!(validate_drm_descriptor(&bad_mod, 64, 48).is_err());

    let mut zero_stride = valid_nv12_desc();
    zero_stride.layers[0].planes[0].pitch = 0;
    assert!(validate_drm_descriptor(&zero_stride, 64, 48).is_err());

    let mut undersized_stride = valid_nv12_desc();
    undersized_stride.layers[0].planes[0].pitch = 32;
    assert!(validate_drm_descriptor(&undersized_stride, 64, 48).is_err());

    let mut negative_offset = valid_nv12_desc();
    negative_offset.layers[0].planes[1].offset = -1;
    assert!(validate_drm_descriptor(&negative_offset, 64, 48).is_err());

    let mut too_many_planes = valid_nv12_desc();
    too_many_planes.layers[0].nb_planes = 5;
    assert!(validate_drm_descriptor(&too_many_planes, 64, 48).is_err());

    let mut bad_obj = valid_nv12_desc();
    bad_obj.layers[0].planes[1].object_index = 1;
    assert!(validate_drm_descriptor(&bad_obj, 64, 48).is_err());

    let mut neg_fd = valid_nv12_desc();
    neg_fd.objects[0].fd = -1;
    assert!(validate_drm_descriptor(&neg_fd, 64, 48).is_err());

    let mut mismatched_mod = valid_nv12_desc();
    mismatched_mod.nb_objects = 2;
    mismatched_mod.objects[1] = AvDrmObjectDescriptor {
        fd: 6,
        size: 64 * 48,
        format_modifier: 1,
    };
    mismatched_mod.layers[0].planes[1].object_index = 1;
    assert!(validate_drm_descriptor(&mismatched_mod, 64, 48).is_err());
}

#[test]
fn hw_context_offset_discovery_validates_adjacency_and_live_libavcodec() {
    let offsets = compute_hw_context_offsets(568, 572, 8).expect("valid 64-bit offsets");
    assert_eq!(offsets.hw_frames_ctx, 552);
    assert_eq!(offsets.hw_device_ctx, 560);
    assert_eq!(offsets.hwaccel_flags, 568);
    assert_eq!(offsets.extra_hw_frames, 572);

    assert!(compute_hw_context_offsets(568, 576, 8).is_err());
    assert!(compute_hw_context_offsets(564, 568, 8).is_err());
    assert!(compute_hw_context_offsets(-4, 0, 8).is_err());
    assert!(compute_hw_context_offsets(8, 12, 8).is_err());

    assert_eq!(
        parse_va_surface_id(std::ptr::without_provenance_mut(0)),
        Some(0)
    );
    assert_eq!(
        parse_va_surface_id(std::ptr::without_provenance_mut(42)),
        Some(42)
    );
    assert_eq!(
        parse_va_surface_id(std::ptr::without_provenance_mut(u32::MAX as usize)),
        None
    );

    match probe_live_hw_context_offsets() {
        Ok(live) => {
            assert_eq!(live.extra_hw_frames, live.hwaccel_flags + 4);
            assert_eq!(
                live.hw_device_ctx + std::mem::size_of::<*mut c_void>(),
                live.hwaccel_flags
            );
            assert_eq!(
                live.hw_frames_ctx + 2 * std::mem::size_of::<*mut c_void>(),
                live.hwaccel_flags
            );
        }
        Err(AvcodecError::Unavailable(_)) => {}
        Err(other) => panic!("unexpected live AVCodecContext offset error: {other}"),
    }
}

#[test]
fn surface_slot_cache_reuses_fds_holds_refs_until_give_back_and_resets_on_pool_change() {
    let drops = Arc::new(AtomicUsize::new(0));
    let mut cache = SurfaceSlotCache::<DropCounter>::new();
    let mut exports = 0usize;

    let meta_s1 = SurfaceMeta {
        surface_id: 101,
        frames_ctx_id: 0x1000,
        width: 128,
        height: 64,
        pts: 10,
        encoding: ColorEncoding::LIMITED_BT709,
    };
    cache
        .push(meta_s1, DropCounter(Arc::clone(&drops)), |_| {
            exports += 1;
            Ok(make_memfd_planes(128, 64, ColorEncoding::LIMITED_BT709))
        })
        .expect("push surface 101");
    let (slot0, pts0) = cache.take().expect("take first frame");
    assert_eq!((slot0, pts0), (0, 10));
    let stat0 = fstat(&cache.buffers()[0].planes[0].0).expect("fstat slot 0");
    assert_eq!(drops.load(Ordering::Relaxed), 0);

    cache.give_back(slot0);
    assert_eq!(drops.load(Ordering::Relaxed), 1);

    let meta_s1_again = SurfaceMeta {
        pts: 20,
        encoding: ColorEncoding::FULL_BT2020,
        ..meta_s1
    };
    cache
        .push(meta_s1_again, DropCounter(Arc::clone(&drops)), |_| {
            exports += 1;
            Ok(make_memfd_planes(128, 64, ColorEncoding::FULL_BT2020))
        })
        .expect("cache hit for surface 101");
    assert_eq!(exports, 1, "cached VASurfaceID must not re-export dmabuf");
    let stat0_after = fstat(&cache.buffers()[0].planes[0].0).expect("fstat slot 0 again");
    assert_eq!(
        (stat0.st_dev, stat0.st_ino),
        (stat0_after.st_dev, stat0_after.st_ino)
    );
    assert_eq!(cache.buffers()[0].encoding, ColorEncoding::FULL_BT2020);

    let meta_new_pool = SurfaceMeta {
        surface_id: 201,
        frames_ctx_id: 0x2000,
        width: 256,
        height: 128,
        pts: 30,
        encoding: ColorEncoding::LIMITED_BT601,
    };
    cache
        .push(meta_new_pool, DropCounter(Arc::clone(&drops)), |_| {
            exports += 1;
            Ok(make_memfd_planes(256, 128, ColorEncoding::LIMITED_BT601))
        })
        .expect("park new-pool frame");
    assert!(!cache.can_accept());
    assert_eq!(cache.take(), Some((0, 20)));
    assert_eq!(
        (cache.buffers()[0].width, cache.buffers()[0].height),
        (128, 64)
    );
    assert_eq!(cache.take(), Some((0, 30)));
    assert_eq!(
        (cache.buffers()[0].width, cache.buffers()[0].height),
        (256, 128)
    );
    assert_eq!(cache.buffers()[0].encoding, ColorEncoding::LIMITED_BT601);
    cache.reset_frames();
    assert_eq!(drops.load(Ordering::Relaxed), 3);
    assert_eq!(cache.buffers().len(), 1);
}

#[test]
fn surface_slot_cache_enforces_max_slot_bound() {
    let mut cache = SurfaceSlotCache::<()>::new();
    for id in 0..MAX_VAAPI_SLOTS {
        let meta = SurfaceMeta {
            surface_id: id as u32,
            frames_ctx_id: 0x3000,
            width: 64,
            height: 64,
            pts: id as u64,
            encoding: ColorEncoding::LIMITED_BT709,
        };
        cache
            .push(meta, (), |()| {
                Ok(make_memfd_planes(64, 64, ColorEncoding::LIMITED_BT709))
            })
            .expect("slot within cap");
        let (slot, _) = cache.take().expect("drain slot");
        cache.give_back(slot);
    }
    let overflow = SurfaceMeta {
        surface_id: MAX_VAAPI_SLOTS as u32,
        frames_ctx_id: 0x3000,
        width: 64,
        height: 64,
        pts: 999,
        encoding: ColorEncoding::LIMITED_BT709,
    };
    assert!(matches!(
        cache.push(overflow, (), |()| {
            Ok(make_memfd_planes(64, 64, ColorEncoding::LIMITED_BT709))
        }),
        Err(DecodeError::TooLarge(_, MAX_VAAPI_SLOTS))
    ));
}

#[test]
fn take_with_drain_returns_last_old_pool_slot_before_switching_pools() {
    let mut cache = SurfaceSlotCache::<()>::new();
    for (surface_id, pts) in [(10u32, 1u64), (11, 2), (12, 3)] {
        let meta = SurfaceMeta {
            surface_id,
            frames_ctx_id: 0x1000,
            width: 128,
            height: 64,
            pts,
            encoding: ColorEncoding::LIMITED_BT709,
        };
        cache
            .push(meta, (), |()| {
                Ok(make_memfd_planes(128, 64, ColorEncoding::LIMITED_BT709))
            })
            .expect("push old-pool surface");
    }
    assert_eq!(cache.take(), Some((0, 1)));
    assert_eq!(cache.take(), Some((1, 2)));
    // Only slot 2 (> 0) remains in pool 0x1000 while draining.
    let drain_calls = std::cell::Cell::new(0usize);
    let drain_pool_b = |cache: &mut SurfaceSlotCache<()>| -> Result<(), DecodeError> {
        drain_calls.set(drain_calls.get() + 1);
        let meta = SurfaceMeta {
            surface_id: 99,
            frames_ctx_id: 0x2000,
            width: 256,
            height: 128,
            pts: 4,
            encoding: ColorEncoding::LIMITED_BT601,
        };
        cache.push(meta, (), |()| {
            Ok(make_memfd_planes(256, 128, ColorEncoding::LIMITED_BT601))
        })
    };

    let last_old = take_with_drain(&mut cache, true, drain_pool_b).expect("take last old");
    assert_eq!(last_old, Some((2, 3)));
    assert_eq!(
        drain_calls.get(),
        0,
        "must not drain next pool before caller reads buffers()[2]"
    );
    assert_eq!(cache.buffers().len(), 3);
    assert_eq!(
        (cache.buffers()[2].width, cache.buffers()[2].height),
        (128, 64)
    );

    let first_new = take_with_drain(&mut cache, true, drain_pool_b).expect("take new pool");
    assert_eq!(first_new, Some((0, 4)));
    assert_eq!(drain_calls.get(), 1);
    assert_eq!(cache.buffers().len(), 1);
    assert_eq!(
        (cache.buffers()[0].width, cache.buffers()[0].height),
        (256, 128)
    );
}

#[test]
fn vaapi_hardware_h264_reuses_cached_slots_and_recovers_after_reset() {
    if !VaapiDecoder::supports(VideoCodec::H264)
        || !supported_live_encoders().contains(&VideoCodec::H264)
    {
        return;
    }
    let mut live_enc = LiveVideoEncoder::open(LiveEncoderConfig {
        codec: VideoCodec::H264,
        width: 128,
        height: 64,
        fps: 30,
        bitrate_bps: 300_000,
    })
    .expect("H.264 encoder opens");
    let Ok(mut decoder) = VaapiDecoder::open(VideoCodec::H264) else {
        return;
    };

    let rgba = vec![120u8; 128 * 64 * 4];
    let mut seen_inodes = HashMap::new();
    let mut decoded_count = 0usize;
    for i in 0u64..16 {
        if i % 4 == 0 {
            live_enc.request_keyframe();
        }
        let pkt = live_enc
            .encode_rgba(&rgba, 128 * 4, Duration::from_millis(i * 33))
            .expect("encode H.264");
        if decoder.feed(i, &pkt.data).is_err() {
            return;
        }
        while let Some((slot, _)) = decoder.take().expect("take") {
            let (fourcc, _) = assert_valid_dmabuf_slot(&decoder, slot, (128, 64), &mut seen_inodes);
            assert_eq!(fourcc, NV12);
            decoder.give_back(slot).expect("give_back");
            decoded_count += 1;
        }
    }
    decoder.flush().expect("flush");
    while let Some((slot, _)) = decoder.take().expect("drain") {
        decoder.give_back(slot).expect("give_back");
        decoded_count += 1;
    }
    assert!(decoded_count >= 12, "decoded {decoded_count} frames");

    decoder.reset();
    live_enc.request_keyframe();
    let post_seek = live_enc
        .encode_rgba(&rgba, 128 * 4, Duration::from_millis(999))
        .expect("encode post-seek IDR");
    decoder.feed(999, &post_seek.data).expect("feed post-seek");
    decoder.flush().expect("flush post-seek");
    let mut post_seek_frames = 0usize;
    while let Some((slot, _)) = decoder.take().expect("take post-seek") {
        decoder.give_back(slot).expect("give_back post-seek");
        post_seek_frames += 1;
    }
    assert_eq!(post_seek_frames, 1);
}

#[test]
fn vaapi_hardware_mkv_preserves_bt2020_full_range_and_rejects_hi10p() {
    if !VaapiDecoder::supports(VideoCodec::H264) {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let mkv_path = dir.path().join("bt2020_full.mkv");
    if let Some(mkv_bytes) = generate_ffmpeg_bitstream(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=green:s=128x64:d=0.12:r=25",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-color_range",
            "pc",
            "-x264-params",
            "colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc",
            "-frames:v",
            "2",
            "-f",
            "matroska",
        ],
        &mkv_path,
    ) && let Ok(mut demuxer) = AvformatDemuxer::open(Cursor::new(mkv_bytes))
        && let Ok(mut mkv_dec) = demuxer.open_vaapi_video_decoder()
    {
        let video_idx = demuxer.video().expect("video track").stream_index;
        let mut got_encoding = None;
        let mut idx = 0u64;
        while let Some(pkt) = demuxer.read_packet().expect("read_packet") {
            if pkt.stream_index != video_idx {
                continue;
            }
            if mkv_dec.feed(idx, &pkt.data).is_err() {
                break;
            }
            idx += 1;
            while let Some((slot, _)) = mkv_dec.take().expect("take mkv") {
                if let DecodeBuffers::Dmabuf(bufs) = mkv_dec.buffers() {
                    got_encoding = Some(bufs[slot].encoding);
                }
                mkv_dec.give_back(slot).expect("give_back mkv");
            }
        }
        let _ = mkv_dec.flush();
        while let Ok(Some((slot, _))) = mkv_dec.take() {
            if let DecodeBuffers::Dmabuf(bufs) = mkv_dec.buffers() {
                got_encoding = Some(bufs[slot].encoding);
            }
            let _ = mkv_dec.give_back(slot);
        }
        if let Some(enc) = got_encoding {
            assert_eq!(enc.matrix, YuvMatrix::Bt2020);
            assert!(enc.full_range);
        }
    }

    let hi10_path = dir.path().join("hi10.h264");
    if let Some(hi10_bytes) = generate_ffmpeg_bitstream(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:s=64x64:d=0.04:r=25",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p10le",
            "-frames:v",
            "1",
            "-f",
            "h264",
        ],
        &hi10_path,
    ) && let Ok(mut hi10_dec) = VaapiDecoder::open(VideoCodec::H264)
    {
        let res = hi10_dec.feed(0, &hi10_bytes).and_then(|_| hi10_dec.flush());
        assert!(
            res.is_err(),
            "H.264 Hi10P must reject SW fallback so callers fall back to CpuDecoder"
        );
    }
}

#[test]
fn vaapi_hardware_hevc_main10_exports_p010_and_bt2020() {
    if !VaapiDecoder::supports(VideoCodec::H265) {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let hevc_path = dir.path().join("main10.hevc");
    let Some(bytes) = generate_ffmpeg_bitstream(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=128x64:d=0.08:r=25",
            "-c:v",
            "libx265",
            "-pix_fmt",
            "yuv420p10le",
            "-x265-params",
            "log-level=error:colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc",
            "-frames:v",
            "2",
            "-f",
            "hevc",
        ],
        &hevc_path,
    ) else {
        return;
    };
    let Ok(mut decoder) = VaapiDecoder::open(VideoCodec::H265) else {
        return;
    };
    let pictures = crate::nal::h265_pictures(&bytes);
    assert!(!pictures.is_empty(), "ffmpeg emitted HEVC access units");
    let mut seen_inodes = HashMap::new();
    let mut got = None;
    for (idx, picture) in pictures.iter().enumerate() {
        if decoder.feed(idx as u64, picture).is_err() {
            return;
        }
        while let Some((slot, _)) = decoder.take().expect("take hevc") {
            got = Some(assert_valid_dmabuf_slot(
                &decoder,
                slot,
                (128, 64),
                &mut seen_inodes,
            ));
            decoder.give_back(slot).expect("give_back hevc");
        }
    }
    if decoder.flush().is_err() {
        return;
    }
    while let Some((slot, _)) = decoder.take().expect("drain hevc") {
        got = Some(assert_valid_dmabuf_slot(
            &decoder,
            slot,
            (128, 64),
            &mut seen_inodes,
        ));
        decoder.give_back(slot).expect("give_back hevc");
    }
    let (fourcc, encoding) = got.expect("HEVC Main10 VA-API decoded frame");
    assert_eq!(fourcc, P010);
    assert_eq!(encoding.matrix, YuvMatrix::Bt2020);
    assert!(!encoding.full_range);
}

#[test]
fn vaapi_hardware_vp9_decodes_via_avformat_webm() {
    if !VaapiDecoder::supports(VideoCodec::Vp9) {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let webm_path = dir.path().join("vp9.webm");
    let Some(bytes) = generate_ffmpeg_bitstream(
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=yellow:s=128x64:d=0.08:r=25",
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            "yuv420p",
            "-frames:v",
            "2",
            "-f",
            "webm",
        ],
        &webm_path,
    ) else {
        return;
    };
    let Ok(mut demuxer) = AvformatDemuxer::open(Cursor::new(bytes)) else {
        return;
    };
    let Ok(mut decoder) = demuxer.open_vaapi_video_decoder() else {
        return;
    };
    let video_idx = demuxer.video().expect("video track").stream_index;
    let mut seen_inodes = HashMap::new();
    let mut frame_count = 0usize;
    let mut idx = 0u64;
    while let Some(pkt) = demuxer.read_packet().expect("read webm packet") {
        if pkt.stream_index != video_idx {
            continue;
        }
        if decoder.feed(idx, &pkt.data).is_err() {
            return;
        }
        idx += 1;
        while let Some((slot, _)) = decoder.take().expect("take vp9") {
            let (fourcc, _) = assert_valid_dmabuf_slot(&decoder, slot, (128, 64), &mut seen_inodes);
            assert_eq!(fourcc, NV12);
            decoder.give_back(slot).expect("give_back vp9");
            frame_count += 1;
        }
    }
    let _ = decoder.flush();
    while let Ok(Some((slot, _))) = decoder.take() {
        let (fourcc, _) = assert_valid_dmabuf_slot(&decoder, slot, (128, 64), &mut seen_inodes);
        assert_eq!(fourcc, NV12);
        let _ = decoder.give_back(slot);
        frame_count += 1;
    }
    assert!(
        frame_count >= 1,
        "VP9 WebM VA-API must decode at least 1 frame"
    );
}

#[test]
fn va_profile_mapping_and_vld_selection_filter_unsupported_codecs() {
    let vp8 = va_profiles_for_codec_name("vp8").expect("vp8 profiles");
    assert_eq!(vp8, &[14]);
    assert!(va_profiles_for_codec_name("h264").is_some_and(|p| p.contains(&7)));
    assert!(va_profiles_for_codec_name("hevc").is_some_and(|p| p.contains(&17)));
    assert!(va_profiles_for_codec_name("vp9").is_some_and(|p| p.contains(&19)));
    assert!(va_profiles_for_codec_name("av1").is_some_and(|p| p.contains(&32)));
    assert!(va_profiles_for_codec_name("unknown_codec").is_none());

    // Driver advertising H.264/HEVC/VP9 but not VP8 rejects VP8 decode.
    let driver_profiles = [6, 7, 17, 18, 19];
    assert!(!select_vld_profile(&driver_profiles, vp8, |_| true));

    // Driver advertising a matching profile only for encode (no VLD) rejects decode.
    assert!(!select_vld_profile(&[14], vp8, |_| false));

    // Matching profile with VLD entrypoint succeeds.
    assert!(select_vld_profile(&[6, 14, 19], vp8, |p| p == 14));
}

#[test]
fn vaapi_open_and_supports_reject_codecs_without_driver_vld_profile() {
    // On hosts with libva + a GPU driver lacking VP8 VLD (e.g. radeonsi Navi10),
    // supports() and open() must agree and fail cleanly before decoding frame 0.
    let supports_vp8 = VaapiDecoder::supports(VideoCodec::Vp8);
    let opened = VaapiDecoder::open(VideoCodec::Vp8);
    assert_eq!(supports_vp8, opened.is_ok());
}
