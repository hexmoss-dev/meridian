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
fn decoder_falls_back_to_cpu_for_h265_and_tries_vulkan_for_h264() {
    // H.265 without Vulkan or V4L2 must fall back to CPU decoder instead of returning NoDecoder.
    let h265_cpu = select_decoder(
        nal::Codec::H265,
        false,
        false,
        || Err(DecodeError::NoDecoder),
        || Err(DecodeError::NoDecoder),
        || Ok("cpu-h265"),
    );
    assert_eq!(h265_cpu.expect("H.265 must fall back to CPU"), "cpu-h265");

    // H.264 with Vulkan Video available must try Vulkan before V4L2/CPU.
    let h264_vk = select_decoder(
        nal::Codec::H264,
        true,
        true,
        || Ok("vk-h264"),
        || Ok("v4l2-h264"),
        || Ok("cpu-h264"),
    );
    assert_eq!(
        h264_vk.expect("H.264 must prefer Vulkan when available"),
        "vk-h264"
    );
}
