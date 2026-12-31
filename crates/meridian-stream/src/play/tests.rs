use super::*;

#[test]
fn available_codecs_advertises_vulkan_h264_and_software_h265() {
    let vk_h264_only = DecodeCapabilities {
        vulkan_h264: true,
        ..DecodeCapabilities::default()
    };
    assert_eq!(
        codecs_from_capabilities(vk_h264_only),
        wire::CODEC_H264,
        "Vulkan H.264 must be advertised without falling back to unbacked H.265"
    );

    let cpu_h265_only = DecodeCapabilities {
        cpu_h265: true,
        ..DecodeCapabilities::default()
    };
    assert_eq!(
        codecs_from_capabilities(cpu_h265_only),
        wire::CODEC_H265,
        "software H.265 must be advertised"
    );

    let vaapi_h265_only = DecodeCapabilities {
        vaapi_h265: true,
        ..DecodeCapabilities::default()
    };
    assert_eq!(
        codecs_from_capabilities(vaapi_h265_only),
        wire::CODEC_H265,
        "VA-API H.265 must be advertised"
    );

    let cpu_both = DecodeCapabilities {
        cpu_h265: true,
        cpu_h264: true,
        ..DecodeCapabilities::default()
    };
    assert_eq!(
        codecs_from_capabilities(cpu_both),
        wire::CODEC_H265 | wire::CODEC_H264,
        "software H.265 must be advertised alongside H.264"
    );
}

#[test]
fn decoder_follows_v4l2_vulkan_vaapi_cpu_preference_order() {
    // Without hardware backends, H.265 falls back to CPU instead of returning NoDecoder.
    let h265_cpu = select_decoder(
        nal::Codec::H265,
        false,
        false,
        false,
        || Err(DecodeError::NoDecoder),
        || Err(DecodeError::NoDecoder),
        || Err(DecodeError::NoDecoder),
        || Ok("cpu-h265"),
    );
    assert_eq!(h265_cpu.expect("H.265 must fall back to CPU"), "cpu-h265");

    // V4L2 comes before Vulkan Video and VA-API when available.
    let h264_v4l2 = select_decoder(
        nal::Codec::H264,
        true,
        true,
        true,
        || Ok("v4l2-h264"),
        || Ok("vk-h264"),
        || Ok("vaapi-h264"),
        || Ok("cpu-h264"),
    );
    assert_eq!(h264_v4l2.expect("V4L2 must be tried first"), "v4l2-h264");

    // Vulkan Video comes before VA-API when V4L2 fails or is disallowed.
    let h264_vk = select_decoder(
        nal::Codec::H264,
        true,
        true,
        true,
        || Err(DecodeError::NoDecoder),
        || Ok("vk-h264"),
        || Ok("vaapi-h264"),
        || Ok("cpu-h264"),
    );
    assert_eq!(
        h264_vk.expect("Vulkan Video must come before VA-API"),
        "vk-h264"
    );

    // VA-API comes before CPU when V4L2 and Vulkan Video are unavailable.
    let h265_vaapi = select_decoder(
        nal::Codec::H265,
        false,
        false,
        true,
        || Err(DecodeError::NoDecoder),
        || Err(DecodeError::NoDecoder),
        || Ok("vaapi-h265"),
        || Ok("cpu-h265"),
    );
    assert_eq!(
        h265_vaapi.expect("VA-API must be selected before CPU"),
        "vaapi-h265"
    );
}
