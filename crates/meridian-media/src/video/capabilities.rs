use std::ptr;

use ash::vk::{
    self,
    native::{
        self, StdVideoH264LevelIdc_STD_VIDEO_H264_LEVEL_IDC_4_1,
        StdVideoH264LevelIdc_STD_VIDEO_H264_LEVEL_IDC_5_1,
        StdVideoH264LevelIdc_STD_VIDEO_H264_LEVEL_IDC_5_2,
        StdVideoH264LevelIdc_STD_VIDEO_H264_LEVEL_IDC_6_1,
        StdVideoH264LevelIdc_STD_VIDEO_H264_LEVEL_IDC_6_2,
        StdVideoH265LevelIdc_STD_VIDEO_H265_LEVEL_IDC_4_1,
        StdVideoH265LevelIdc_STD_VIDEO_H265_LEVEL_IDC_5_1,
        StdVideoH265LevelIdc_STD_VIDEO_H265_LEVEL_IDC_5_2,
        StdVideoH265LevelIdc_STD_VIDEO_H265_LEVEL_IDC_6_1,
        StdVideoH265LevelIdc_STD_VIDEO_H265_LEVEL_IDC_6_2,
    },
};

use super::Maps;
use crate::{
    gpu::{Called, Gpu, GpuError},
    nal::Codec,
    place::Depth,
    quantization,
};

pub(crate) fn zeroed<T: Copy>() -> T {
    // SAFETY: only ever called for the bindgen structs of the std-video
    // headers: integers, bitfields and pointers, for which zero is valid.
    unsafe { std::mem::zeroed() }
}

pub(super) struct Capabilities {
    pub(super) alignment: u64,
    pub(super) granularity: vk::Extent2D,
    pub(super) smallest: vk::Extent2D,
    pub(super) largest: vk::Extent2D,
    pub(super) header_version: vk::ExtensionProperties,
    pub(super) rate_control: vk::VideoEncodeRateControlModeFlagsKHR,
    pub(super) quality_levels: u32,
    pub(super) delta_maps: Option<(vk::Extent2D, (i32, i32))>,
    pub(super) max_bitrate: u64,
    pub(super) dpb_slots: u32,
    pub(super) qp: (i32, i32),
    pub(super) ctb: u8,
    pub(super) transform: (u8, u8),
    pub(super) h264_syntax: vk::VideoEncodeH264StdFlagsKHR,
    pub(super) h265_syntax: vk::VideoEncodeH265StdFlagsKHR,
    pub(super) level: u32,
}

pub(crate) fn picture_format(depth: Depth) -> vk::Format {
    match depth {
        Depth::Eight => vk::Format::G8_B8R8_2PLANE_420_UNORM,
        Depth::Ten => vk::Format::G10X6_B10X6R10X6_2PLANE_420_UNORM_3PACK16,
    }
}

pub(crate) fn component_bits(depth: Depth) -> vk::VideoComponentBitDepthFlagsKHR {
    match depth {
        Depth::Eight => vk::VideoComponentBitDepthFlagsKHR::TYPE_8,
        Depth::Ten => vk::VideoComponentBitDepthFlagsKHR::TYPE_10,
    }
}

pub(crate) fn h265_profile(depth: Depth) -> native::StdVideoH265ProfileIdc {
    match depth {
        Depth::Eight => native::StdVideoH265ProfileIdc_STD_VIDEO_H265_PROFILE_IDC_MAIN,
        Depth::Ten => native::StdVideoH265ProfileIdc_STD_VIDEO_H265_PROFILE_IDC_MAIN_10,
    }
}

pub(super) fn with_profile<R>(
    codec: Codec,
    depth: Depth,
    then: impl FnOnce(&mut vk::VideoProfileInfoKHR<'_>) -> R,
) -> R {
    let mut h265 =
        vk::VideoEncodeH265ProfileInfoKHR::default().std_profile_idc(h265_profile(depth));
    let mut h264 = vk::VideoEncodeH264ProfileInfoKHR::default()
        .std_profile_idc(native::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_HIGH);
    let mut usage = vk::VideoEncodeUsageInfoKHR::default()
        .video_usage_hints(vk::VideoEncodeUsageFlagsKHR::RECORDING)
        .video_content_hints(vk::VideoEncodeContentFlagsKHR::DESKTOP)
        .tuning_mode(vk::VideoEncodeTuningModeKHR::LOW_LATENCY);
    let profile = vk::VideoProfileInfoKHR::default()
        .chroma_subsampling(vk::VideoChromaSubsamplingFlagsKHR::TYPE_420)
        .luma_bit_depth(component_bits(depth))
        .chroma_bit_depth(component_bits(depth));
    let mut profile = match codec {
        Codec::H265 => profile
            .video_codec_operation(vk::VideoCodecOperationFlagsKHR::ENCODE_H265)
            .push_next(&mut h265),
        Codec::H264 => profile
            .video_codec_operation(vk::VideoCodecOperationFlagsKHR::ENCODE_H264)
            .push_next(&mut h264),
    }
    .push_next(&mut usage);
    then(&mut profile)
}

pub(super) fn capabilities(
    gpu: &Gpu,
    codec: Codec,
    depth: Depth,
) -> Result<Capabilities, GpuError> {
    let encoding = gpu.encoding.as_ref().ok_or(GpuError::NoEncoder)?;
    with_profile(codec, depth, |profile| {
        let mut h265 = vk::VideoEncodeH265CapabilitiesKHR::default();
        let mut h264 = vk::VideoEncodeH264CapabilitiesKHR::default();
        let mut encode = vk::VideoEncodeCapabilitiesKHR::default();
        let mut maps = quantization::Capabilities::default();
        let mut deltas = match codec {
            Codec::H265 => quantization::DeltaRange::h265(),
            Codec::H264 => quantization::DeltaRange::h264(),
        };
        let mut video = vk::VideoCapabilitiesKHR::default().push_next(&mut encode);
        video = match codec {
            Codec::H265 => video.push_next(&mut h265),
            Codec::H264 => video.push_next(&mut h264),
        };
        if encoding.delta_maps {
            video = video.push_next(&mut maps).push_next(&mut deltas);
        }
        // SAFETY: the profile and the chain are valid for the call.
        unsafe {
            (encoding
                .video_instance
                .fp()
                .get_physical_device_video_capabilities_khr)(
                gpu.physical,
                &raw const *profile,
                &raw mut video,
            )
        }
        .result()
        .called("asking what the GPU encodes")?;
        let alignment = video.min_bitstream_buffer_size_alignment;
        let smallest = video.min_coded_extent;
        let largest = vk::Extent2D {
            width: video.max_coded_extent.width,
            height: video
                .max_coded_extent
                .height
                .min(tallest_encoded(gpu).unwrap_or(u32::MAX)),
        };
        let header_version = video.std_header_version;
        let dpb_slots = video.max_dpb_slots;
        let (ctb, transform, qp, level) = match codec {
            Codec::H265 => {
                let ctb = [
                    (vk::VideoEncodeH265CtbSizeFlagsKHR::TYPE_64, 6),
                    (vk::VideoEncodeH265CtbSizeFlagsKHR::TYPE_32, 5),
                    (vk::VideoEncodeH265CtbSizeFlagsKHR::TYPE_16, 4),
                ]
                .into_iter()
                .find(|(size, _)| h265.ctb_sizes.contains(*size))
                .map_or(4, |(_, log2)| log2);
                let sizes = [
                    (vk::VideoEncodeH265TransformBlockSizeFlagsKHR::TYPE_4, 2),
                    (vk::VideoEncodeH265TransformBlockSizeFlagsKHR::TYPE_8, 3),
                    (vk::VideoEncodeH265TransformBlockSizeFlagsKHR::TYPE_16, 4),
                    (vk::VideoEncodeH265TransformBlockSizeFlagsKHR::TYPE_32, 5),
                ];
                let supported: Vec<u8> = sizes
                    .into_iter()
                    .filter(|(size, _)| h265.transform_block_sizes.contains(*size))
                    .map(|(_, log2)| log2)
                    .collect();
                let transform = (
                    supported.first().copied().unwrap_or(2),
                    supported.last().copied().unwrap_or(5),
                );
                (
                    ctb,
                    transform,
                    (h265.min_qp, h265.max_qp),
                    h265.max_level_idc,
                )
            }
            Codec::H264 => (4, (2, 3), (h264.min_qp, h264.max_qp), h264.max_level_idc),
        };
        Ok(Capabilities {
            alignment,
            granularity: encode.encode_input_picture_granularity,
            smallest,
            largest,
            header_version,
            rate_control: encode.rate_control_modes,
            quality_levels: encode.max_quality_levels,
            delta_maps: (encoding.delta_maps
                && encode.flags.contains(quantization::DELTA_MAP_CAPABILITY))
            .then_some((maps.largest, (deltas.min, deltas.max))),
            max_bitrate: encode.max_bitrate,
            dpb_slots,
            qp,
            ctb,
            transform,
            h264_syntax: h264.std_syntax_flags,
            h265_syntax: h265.std_syntax_flags,
            level,
        })
    })
}

/// The most rows a GPU encodes where its driver says more than it takes.
/// AMD's VCN 1 and 2 encoders code no more than 2176 rows, 34 rows of 64-pixel
/// blocks, while their kernel driver says 4096; a taller picture hangs the
/// encoder until the device is lost.
fn tallest_encoded(gpu: &Gpu) -> Option<u32> {
    const AMD: u32 = 0x1002;
    // SAFETY: the device comes from this instance.
    let properties = unsafe { gpu.instance.get_physical_device_properties(gpu.physical) };
    let vcn_1_or_2 = matches!(
        properties.device_id,
        // Raven, Picasso and Raven2.
        0x15d8 | 0x15dd
        // Renoir, Cezanne, Lucienne and Barcelo.
        | 0x1636 | 0x1638 | 0x164c | 0x15e7
        // Navi 10, 14 and 12.
        | 0x7310..=0x731f | 0x7340..=0x734f | 0x7360..=0x736f
    );
    (properties.vendor_id == AMD && vcn_1_or_2).then_some(2176)
}

pub(super) fn format(
    gpu: &Gpu,
    codec: Codec,
    depth: Depth,
    usage: vk::ImageUsageFlags,
) -> Result<vk::VideoFormatPropertiesKHR<'static>, GpuError> {
    let encoding = gpu.encoding.as_ref().ok_or(GpuError::NoEncoder)?;
    with_profile(codec, depth, |profile| {
        let profiles = std::slice::from_ref(profile);
        let mut list = vk::VideoProfileListInfoKHR::default().profiles(profiles);
        let info = vk::PhysicalDeviceVideoFormatInfoKHR::default()
            .image_usage(usage)
            .push_next(&mut list);
        let query = encoding
            .video_instance
            .fp()
            .get_physical_device_video_format_properties_khr;
        let mut count = 0;
        // SAFETY: the info is valid; the first call asks the count, the
        // second fills room for it.
        unsafe {
            query(
                gpu.physical,
                &raw const info,
                &raw mut count,
                ptr::null_mut(),
            )
        }
        .result()
        .called("asking for the encoder's formats")?;
        let mut formats = vec![vk::VideoFormatPropertiesKHR::default(); count as usize];
        // SAFETY: as above.
        unsafe {
            query(
                gpu.physical,
                &raw const info,
                &raw mut count,
                formats.as_mut_ptr(),
            )
        }
        .result()
        .called("asking for the encoder's formats")?;
        formats
            .into_iter()
            .find(|format| format.format == picture_format(depth))
            .map(|format| {
                vk::VideoFormatPropertiesKHR::default()
                    .format(format.format)
                    .image_create_flags(format.image_create_flags)
                    .image_type(format.image_type)
                    .image_tiling(format.image_tiling)
                    .image_usage_flags(format.image_usage_flags)
            })
            .ok_or(GpuError::NoEncoder)
    })
}

fn delta_map_format(
    gpu: &Gpu,
    codec: Codec,
    depth: Depth,
    ctb: u8,
) -> Option<(vk::VideoFormatPropertiesKHR<'static>, vk::Extent2D, u32)> {
    let encoding = gpu.encoding.as_ref()?;
    with_profile(codec, depth, |profile| {
        let profiles = std::slice::from_ref(profile);
        let mut list = vk::VideoProfileListInfoKHR::default().profiles(profiles);
        let info = vk::PhysicalDeviceVideoFormatInfoKHR::default()
            .image_usage(quantization::DELTA_MAP_USAGE)
            .push_next(&mut list);
        let query = encoding
            .video_instance
            .fp()
            .get_physical_device_video_format_properties_khr;
        let mut count = 0;
        // SAFETY: the info is valid; the first call asks the count, the
        // second fills room for it.
        unsafe {
            query(
                gpu.physical,
                &raw const info,
                &raw mut count,
                ptr::null_mut(),
            )
        }
        .result()
        .ok()?;
        let mut ctbs: Vec<_> = (0..count)
            .map(|_| quantization::H265FormatProperties::default())
            .collect();
        let mut texels: Vec<_> = ctbs
            .iter_mut()
            .map(|ctbs| {
                let mut texel = quantization::FormatProperties::default();
                if codec == Codec::H265 {
                    texel.p_next = (&raw mut *ctbs).cast();
                }
                texel
            })
            .collect();
        let mut formats: Vec<_> = texels
            .iter_mut()
            .map(|texel| vk::VideoFormatPropertiesKHR {
                p_next: (&raw mut *texel).cast(),
                ..Default::default()
            })
            .collect();
        // SAFETY: as above, each with room for its texel size chained.
        unsafe {
            query(
                gpu.physical,
                &raw const info,
                &raw mut count,
                formats.as_mut_ptr(),
            )
        }
        .result()
        .ok()?;
        let ctb = match ctb {
            6 => vk::VideoEncodeH265CtbSizeFlagsKHR::TYPE_64,
            5 => vk::VideoEncodeH265CtbSizeFlagsKHR::TYPE_32,
            _ => vk::VideoEncodeH265CtbSizeFlagsKHR::TYPE_16,
        };
        formats
            .iter()
            .zip(&texels)
            .zip(&ctbs)
            .filter(|((_, texel), ctbs)| {
                texel.texel.width > 0 && (codec == Codec::H264 || ctbs.ctbs.contains(ctb))
            })
            .filter_map(|((format, texel), _)| {
                let bytes = match format.format {
                    vk::Format::R8_SINT => 1,
                    vk::Format::R32_SINT => 4,
                    _ => return None,
                };
                Some((format, texel.texel, bytes))
            })
            .min_by_key(|(format, ..)| format.image_tiling != vk::ImageTiling::OPTIMAL)
            .map(|(format, texel, bytes)| {
                (
                    vk::VideoFormatPropertiesKHR::default()
                        .format(format.format)
                        .image_create_flags(format.image_create_flags)
                        .image_type(format.image_type)
                        .image_tiling(format.image_tiling)
                        .image_usage_flags(format.image_usage_flags),
                    texel,
                    bytes,
                )
            })
    })
}

pub(super) fn level(codec: Codec, (width, height): (u32, u32), rate: u32, largest: u32) -> u32 {
    let samples = u64::from(width) * u64::from(height);
    let per_second = samples * u64::from(rate);
    let level = match codec {
        Codec::H265 => [
            (
                2_228_224,
                133_693_440,
                StdVideoH265LevelIdc_STD_VIDEO_H265_LEVEL_IDC_4_1,
            ),
            (
                8_912_896,
                534_773_760,
                StdVideoH265LevelIdc_STD_VIDEO_H265_LEVEL_IDC_5_1,
            ),
            (
                8_912_896,
                1_069_547_520,
                StdVideoH265LevelIdc_STD_VIDEO_H265_LEVEL_IDC_5_2,
            ),
            (
                35_651_584,
                2_139_095_040,
                StdVideoH265LevelIdc_STD_VIDEO_H265_LEVEL_IDC_6_1,
            ),
        ]
        .into_iter()
        .find(|&(max_samples, max_per_second, _)| {
            samples <= max_samples && per_second <= max_per_second
        })
        .map_or(
            StdVideoH265LevelIdc_STD_VIDEO_H265_LEVEL_IDC_6_2,
            |(_, _, level)| level,
        ),
        Codec::H264 => {
            let blocks = samples / 256;
            [
                (
                    8_192,
                    245_760,
                    StdVideoH264LevelIdc_STD_VIDEO_H264_LEVEL_IDC_4_1,
                ),
                (
                    36_864,
                    983_040,
                    StdVideoH264LevelIdc_STD_VIDEO_H264_LEVEL_IDC_5_1,
                ),
                (
                    36_864,
                    2_073_600,
                    StdVideoH264LevelIdc_STD_VIDEO_H264_LEVEL_IDC_5_2,
                ),
                (
                    139_264,
                    8_355_840,
                    StdVideoH264LevelIdc_STD_VIDEO_H264_LEVEL_IDC_6_1,
                ),
            ]
            .into_iter()
            .find(|&(most, most_per_second, _)| {
                blocks <= most && blocks * u64::from(rate) <= most_per_second
            })
            .map_or(
                StdVideoH264LevelIdc_STD_VIDEO_H264_LEVEL_IDC_6_2,
                |(_, _, level)| level,
            )
        }
    };
    level.min(largest)
}

/// The largest picture the GPU encodes in the codec it would pick.
pub fn largest(gpu: &Gpu) -> Option<(u32, u32)> {
    let encoding = gpu.encoding.as_ref()?;
    let codec = if encoding.h265 {
        Codec::H265
    } else {
        Codec::H264
    };
    let capabilities = capabilities(gpu, codec, Depth::Eight).ok()?;
    Some((capabilities.largest.width, capabilities.largest.height))
}

pub(super) fn aligned_extent(
    picture: (u32, u32),
    capabilities: &Capabilities,
) -> Result<(u32, u32), GpuError> {
    let align = |length: u32, granularity: u32, smallest: u32| {
        length.max(smallest).next_multiple_of(granularity.max(16))
    };
    let extent = (
        align(
            picture.0,
            capabilities.granularity.width,
            capabilities.smallest.width,
        ),
        align(
            picture.1,
            capabilities.granularity.height,
            capabilities.smallest.height,
        ),
    );
    if extent.0 > capabilities.largest.width || extent.1 > capabilities.largest.height {
        return Err(GpuError::TooLarge(extent));
    }
    Ok(extent)
}

pub(super) fn delta_maps(
    gpu: &Gpu,
    codec: Codec,
    depth: Depth,
    extent: (u32, u32),
    capabilities: &Capabilities,
) -> Option<Maps> {
    capabilities.delta_maps.and_then(|(largest, range)| {
        let (format, texel, bytes) = delta_map_format(gpu, codec, depth, capabilities.ctb)?;
        let blocks = vk::Extent2D {
            width: extent.0.div_ceil(texel.width),
            height: extent.1.div_ceil(texel.height),
        };
        (blocks.width <= largest.width && blocks.height <= largest.height).then_some(Maps {
            format: format.format,
            tiling: format.image_tiling,
            flags: format.image_create_flags,
            texel,
            extent: blocks,
            bytes,
            range,
        })
    })
}
