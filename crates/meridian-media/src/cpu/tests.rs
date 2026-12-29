use super::*;
use crate::{
    container::VideoCodec,
    live::{LiveEncoderConfig, LiveVideoEncoder, supported_live_encoders},
};

#[test]
fn openh264_decode_planes_handles_resolution_change() {
    if !supported_live_encoders().contains(&VideoCodec::H264) {
        return;
    }
    let mut decoder = Openh264Decoder::new().expect("openh264 opens");
    for (width, height) in [(64u32, 48u32), (96, 64)] {
        let mut encoder = LiveVideoEncoder::open(LiveEncoderConfig {
            codec: VideoCodec::H264,
            width,
            height,
            fps: 30,
            bitrate_bps: 250_000,
        })
        .expect("encoder opens");
        let rgba = vec![140u8; (width as usize) * (height as usize) * 4];
        let packet = encoder
            .encode_rgba(&rgba, (width as usize) * 4, std::time::Duration::ZERO)
            .expect("encode");
        let dims = decoder
            .decode_planes(&packet.data, |planes| {
                Ok::<_, ()>((planes.luma.width, planes.luma.height, planes.depth))
            })
            .expect("decode_planes")
            .expect("frame produced")
            .expect("callback ok");
        assert_eq!(dims, (width, height, 8));
    }
}

#[test]
fn openh264_abi_and_soname_probe_validate_candidates() {
    assert!(!is_supported_openh264_version(1, 8));
    assert!(!is_supported_openh264_version(2, 3));
    assert!(!is_supported_openh264_version(2, 5));
    assert!(is_supported_openh264_version(2, 6));
    assert!(is_supported_openh264_version(2, 7));
    assert!(!is_supported_openh264_version(2, 8));
    assert!(!is_supported_openh264_version(3, 0));
    assert_eq!(
        LIBRARIES,
        ["libopenh264.so.8", "libopenh264.so.7", "libopenh264.so"]
    );
    assert!(load_api_from(&["libopenh264-does-not-exist.so.99"]).is_err());
    if available() {
        assert!(load_api_from(&["libopenh264-does-not-exist.so.99", "libopenh264.so.8"]).is_ok());
    }
}

#[test]
fn openh264_validation_returns_typed_load_errors() {
    assert!(matches!(
        validate_openh264_library("libopenh264-does-not-exist.so.99"),
        Err(Openh264LoadError::Library(_))
    ));
    assert!(matches!(
        validate_openh264_library("libc.so.6"),
        Err(Openh264LoadError::Library(_))
    ));

    for minor in [5, 8] {
        let unsupported = check_openh264_version(Openh264Version {
            major: 2,
            minor,
            revision: 0,
            reserved: 0,
        })
        .unwrap_err();
        assert!(matches!(
            unsupported,
            Openh264LoadError::UnsupportedVersion {
                major: 2,
                minor: actual,
            } if actual == minor
        ));
        assert_eq!(
            unsupported.to_string(),
            format!("unsupported OpenH264 ABI version 2.{minor}")
        );
    }

    for minor in [6, 7] {
        assert!(
            check_openh264_version(Openh264Version {
                major: 2,
                minor,
                revision: 0,
                reserved: 0,
            })
            .is_ok()
        );
    }
}

#[test]
fn vp9_software_fallback_encodes_and_emits_vpcc_config() {
    if !crate::vpx::available() {
        return;
    }
    let mut encoder = CpuEncoder::new_vp9((64, 48), Quality::Standard, 30).expect("vp9 encoder");
    assert_eq!(encoder.codec(), VideoCodec::Vp9);
    let config = encoder.config().expect("vpcC payload");
    assert_eq!(config.len(), 12);
    assert_eq!(&config[..5], &[1, 0, 0, 0, 0]);
    assert_eq!(config[6], 0x80);

    let nv12 = vec![128u8; 64 * 48 * 3 / 2];
    let frame = encoder
        .encode(&nv12, 64, 48, Duration::ZERO, true)
        .expect("vp9 encode");
    assert!(frame.key);
    assert_ne!(frame.sample, b"");

    let mut decoder = crate::vpx::VpxDecoder::new(VpxCodec::Vp9).expect("vp9 decoder");
    let mut saw_picture = false;
    decoder
        .decode_each(&frame.sample, |planes| {
            assert_eq!((planes.luma.width, planes.luma.height), (64, 48));
            saw_picture = true;
            Ok(())
        })
        .expect("vp9 decode");
    assert!(saw_picture);
}

#[test]
fn encode_annex_b_rejects_undersized_nv12_without_panicking() {
    if !available() {
        return;
    }
    let mut encoder = Openh264::new_bitrate((64, 48), 250_000, 30).expect("openh264 opens");
    let err = encoder
        .encode_annex_b(&[0u8; 16], 64, 48, Duration::ZERO, true)
        .expect_err("undersized NV12 buffer must return Err");
    assert!(matches!(err, CpuError::Encode(_)));
}
