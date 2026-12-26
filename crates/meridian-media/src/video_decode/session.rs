use std::{ptr, rc::Rc};

use ash::vk::{self, native};

use crate::{
    gpu::{Called, Decoding, Gpu, GpuError, Image},
    h264,
    h265::{self, References},
    nal,
    place::Depth,
    video::{component_bits, h265_profile, picture_format},
};

use super::{
    Output,
    buffers::{Layout, h265_crop_offset},
    h264_sets,
    sets::ParameterSets,
};

#[derive(Clone, Copy)]
pub(super) enum Profile {
    H265(Depth),
    H264(native::StdVideoH264ProfileIdc),
}

impl Profile {
    pub(super) fn depth(self) -> Depth {
        match self {
            Self::H265(depth) => depth,
            Self::H264(_) => Depth::Eight,
        }
    }
}

pub(super) fn with_profile<R>(
    profile_kind: Profile,
    then: impl FnOnce(&vk::VideoProfileInfoKHR<'_>) -> R,
) -> R {
    let depth = profile_kind.depth();
    let mut h265 =
        vk::VideoDecodeH265ProfileInfoKHR::default().std_profile_idc(h265_profile(depth));
    let mut h264 = vk::VideoDecodeH264ProfileInfoKHR::default()
        .std_profile_idc(match profile_kind {
            Profile::H264(idc) => idc,
            Profile::H265(_) => native::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_HIGH,
        })
        .picture_layout(vk::VideoDecodeH264PictureLayoutFlagsKHR::PROGRESSIVE);
    let mut usage = vk::VideoDecodeUsageInfoKHR::default()
        .video_usage_hints(vk::VideoDecodeUsageFlagsKHR::STREAMING);
    let profile = vk::VideoProfileInfoKHR::default()
        .chroma_subsampling(vk::VideoChromaSubsamplingFlagsKHR::TYPE_420)
        .luma_bit_depth(component_bits(depth))
        .chroma_bit_depth(component_bits(depth));
    let profile = match profile_kind {
        Profile::H265(_) => profile
            .video_codec_operation(vk::VideoCodecOperationFlagsKHR::DECODE_H265)
            .push_next(&mut h265),
        Profile::H264(_) => profile
            .video_codec_operation(vk::VideoCodecOperationFlagsKHR::DECODE_H264)
            .push_next(&mut h264),
    }
    .push_next(&mut usage);
    then(&profile)
}

pub(super) struct Capabilities {
    pub(super) smallest: vk::Extent2D,
    pub(super) largest: vk::Extent2D,
    pub(super) dpb_slots: u32,
    pub(super) active_references: u32,
    pub(super) header_version: vk::ExtensionProperties,
    pub(super) alignment: u64,
    pub(super) separate_references: bool,
    pub(super) coincide: bool,
}

fn capabilities(
    gpu: &Gpu,
    decoding: &Decoding,
    profile_kind: Profile,
) -> Result<Capabilities, GpuError> {
    with_profile(profile_kind, |profile| {
        let mut h265 = vk::VideoDecodeH265CapabilitiesKHR::default();
        let mut h264 = vk::VideoDecodeH264CapabilitiesKHR::default();
        let mut decode = vk::VideoDecodeCapabilitiesKHR::default();
        let mut video = vk::VideoCapabilitiesKHR::default().push_next(&mut decode);
        video = match profile_kind {
            Profile::H265(_) => video.push_next(&mut h265),
            Profile::H264(_) => video.push_next(&mut h264),
        };
        // SAFETY: the profile and the chain are valid for the call.
        let asked = unsafe {
            (decoding
                .video_instance
                .fp()
                .get_physical_device_video_capabilities_khr)(
                gpu.physical, profile, &raw mut video
            )
        };
        if asked != vk::Result::SUCCESS {
            return Err(GpuError::NoDecoder);
        }
        let smallest = video.min_coded_extent;
        let largest = video.max_coded_extent;
        let dpb_slots = video.max_dpb_slots;
        let active_references = video.max_active_reference_pictures;
        let header_version = video.std_header_version;
        let alignment = video.min_bitstream_buffer_size_alignment.max(1);
        let separate_references = video
            .flags
            .contains(vk::VideoCapabilityFlagsKHR::SEPARATE_REFERENCE_IMAGES);
        Ok(Capabilities {
            smallest,
            largest,
            dpb_slots,
            active_references,
            header_version,
            alignment,
            separate_references,
            coincide: decode
                .flags
                .contains(vk::VideoDecodeCapabilityFlagsKHR::DPB_AND_OUTPUT_COINCIDE),
        })
    })
}

pub(super) fn format(
    gpu: &Gpu,
    decoding: &Decoding,
    profile_kind: Profile,
    usage: vk::ImageUsageFlags,
) -> Result<vk::VideoFormatPropertiesKHR<'static>, GpuError> {
    with_profile(profile_kind, |profile| {
        let profiles = std::slice::from_ref(profile);
        let mut list = vk::VideoProfileListInfoKHR::default().profiles(profiles);
        let info = vk::PhysicalDeviceVideoFormatInfoKHR::default()
            .image_usage(usage)
            .push_next(&mut list);
        let query = decoding
            .video_instance
            .fp()
            .get_physical_device_video_format_properties_khr;
        let mut count = 0;
        // SAFETY: the info is valid; the first call asks the count, the second
        // fills room for it.
        unsafe {
            query(
                gpu.physical,
                &raw const info,
                &raw mut count,
                ptr::null_mut(),
            )
        }
        .result()
        .called("asking for the decoder's formats")?;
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
        .called("asking for the decoder's formats")?;
        let wanted = picture_format(profile_kind.depth());
        formats
            .into_iter()
            .find(|format| format.format == wanted)
            .map(|format| {
                vk::VideoFormatPropertiesKHR::default()
                    .format(format.format)
                    .image_create_flags(format.image_create_flags)
                    .image_type(format.image_type)
                    .image_tiling(format.image_tiling)
                    .image_usage_flags(format.image_usage_flags)
            })
            .ok_or(GpuError::NoDecoder)
    })
}

pub(super) fn video_image(
    gpu: &Rc<Gpu>,
    (decoding, profile_kind): (&Decoding, Profile),
    format: &vk::VideoFormatPropertiesKHR<'_>,
    usage: vk::ImageUsageFlags,
    (width, height): (u32, u32),
    layers: u32,
) -> Result<Image, GpuError> {
    with_profile(profile_kind, |profile| {
        let profiles = std::slice::from_ref(profile);
        let mut list = vk::VideoProfileListInfoKHR::default().profiles(profiles);
        let families = [gpu.family, decoding.family];
        let mut info = vk::ImageCreateInfo::default()
            .flags(format.image_create_flags)
            .image_type(format.image_type)
            .format(format.format)
            .extent(vk::Extent3D {
                width,
                height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(layers)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(format.image_tiling)
            .usage(usage)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut list);
        info = if gpu.family == decoding.family {
            info.sharing_mode(vk::SharingMode::EXCLUSIVE)
        } else {
            info.sharing_mode(vk::SharingMode::CONCURRENT)
                .queue_family_indices(&families)
        };
        // SAFETY: `info` and `list` remain valid for `vkCreateImage`.
        unsafe {
            Image::made(
                gpu,
                &info,
                format.format,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
                "the decoder's images",
            )
        }
    })
}

pub(super) struct OwnedDecodeSession {
    pub(super) gpu: Rc<Gpu>,
    pub(super) handle: vk::VideoSessionKHR,
}

impl OwnedDecodeSession {
    pub(super) fn into_raw(mut self) -> vk::VideoSessionKHR {
        std::mem::replace(&mut self.handle, vk::VideoSessionKHR::null())
    }
}

impl Drop for OwnedDecodeSession {
    fn drop(&mut self) {
        if self.handle != vk::VideoSessionKHR::null()
            && let Some(decoding) = self.gpu.decoding.as_ref()
        {
            // SAFETY: session was created on `self.gpu` before ownership moved to `VideoDecoder`.
            unsafe {
                (decoding.video.fp().destroy_video_session_khr)(
                    self.gpu.device.handle(),
                    self.handle,
                    ptr::null(),
                );
            }
        }
    }
}

pub(super) enum CodecState {
    H265 {
        told: ParameterSets,
        references: References,
        log2_max_poc_lsb: u32,
    },
    H264 {
        told: h264_sets::ParameterSets,
        references: h264::References,
    },
}

impl CodecState {
    pub(super) fn apply_sps_changes(
        &mut self,
        coded: (u32, u32),
        depth: Depth,
        layout: Layout,
    ) -> Result<(), GpuError> {
        match self {
            Self::H265 {
                told,
                log2_max_poc_lsb,
                ..
            } => {
                let size_changed = told.sps.values().any(|sps| {
                    (sps.width, sps.height) != coded
                        || sps.depth() != depth
                        || sps.shown_size() != layout.shown
                        || h265_crop_offset(sps) != layout.offset
                });
                if size_changed {
                    return Err(GpuError::SizeChanged);
                }
                if let Some(sps) = told.sps.values().next() {
                    *log2_max_poc_lsb = u32::from(sps.log2_max_poc_lsb_minus4) + 4;
                }
            }
            Self::H264 { told, .. } => {
                let size_changed = told.sps.values().any(|sps| {
                    sps.coded_size() != coded
                        || sps.shown_size() != layout.shown
                        || sps.crop_offset() != layout.offset
                });
                if size_changed {
                    return Err(GpuError::SizeChanged);
                }
            }
        }
        Ok(())
    }
}

pub(super) struct StreamSetup {
    pub(super) codec: CodecState,
    pub(super) profile: Profile,
    pub(super) capabilities: Capabilities,
    pub(super) coded: (u32, u32),
    pub(super) depth: Depth,
    pub(super) layout: Layout,
    pub(super) slot_count: usize,
    pub(super) reorder_depth: usize,
    pub(super) signal: h265::Signal,
}

pub(super) fn prepare_h265(
    gpu: &Gpu,
    decoding: &Decoding,
    first: &[u8],
    output: Output,
) -> Result<StreamSetup, GpuError> {
    if !decoding.h265 {
        return Err(GpuError::NoDecoder);
    }
    let mut told = ParameterSets::default();
    for unit in nal::units(first) {
        told.hear(unit)?;
    }
    let sps = told
        .sps
        .values()
        .next()
        .cloned()
        .ok_or(h265::H265Error::Short("stream's start"))?;
    let depth = sps.depth();
    if depth == Depth::Ten && output == Output::Rgb {
        return Err(h265::H265Error::Unsupported("ten bits a sample turned into RGB").into());
    }
    let profile = Profile::H265(depth);
    let capabilities = capabilities(gpu, decoding, profile)?;
    let coded = (sps.width, sps.height);
    if !coded_in_bounds(coded, &capabilities) {
        return Err(GpuError::TooLarge(coded));
    }
    let slot_count = sps.references().min(capabilities.dpb_slots as usize);
    let layout = Layout::of(&sps).ok_or(GpuError::TooLarge(coded))?;
    let reorder_depth =
        usize::from(sps.buffering.max_reorder[usize::from(sps.sub_layers_minus1)]).min(16);
    let signal = sps.signal;
    let log2_max_poc_lsb = u32::from(sps.log2_max_poc_lsb_minus4) + 4;
    Ok(StreamSetup {
        codec: CodecState::H265 {
            told,
            references: References::default(),
            log2_max_poc_lsb,
        },
        profile,
        capabilities,
        coded,
        depth,
        layout,
        slot_count,
        reorder_depth,
        signal,
    })
}

fn h264_profile_candidates(
    requested: native::StdVideoH264ProfileIdc,
) -> &'static [native::StdVideoH264ProfileIdc] {
    // Only widen upward (Baseline -> Main -> High) when a driver omits
    // a narrower profile; never downgrade High to Main.
    match requested {
        native::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_BASELINE => &[
            native::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_BASELINE,
            native::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_MAIN,
            native::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_HIGH,
        ],
        native::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_MAIN => &[
            native::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_MAIN,
            native::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_HIGH,
        ],
        _ => &[native::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_HIGH],
    }
}

pub(super) fn prepare_h264(
    gpu: &Gpu,
    decoding: &Decoding,
    first: &[u8],
) -> Result<StreamSetup, GpuError> {
    if !decoding.h264 {
        return Err(GpuError::NoDecoder);
    }
    let mut told = h264_sets::ParameterSets::default();
    for unit in nal::units(first) {
        told.hear(unit)?;
    }
    let sps = told
        .sps
        .values()
        .next()
        .cloned()
        .ok_or(h264::H264Error::Short("stream's start"))?;
    let candidates = h264_profile_candidates(h264_sets::profile_idc(sps.profile_idc));
    let (profile, capabilities) = candidates
        .iter()
        .copied()
        .find_map(|idc| {
            let kind = Profile::H264(idc);
            capabilities(gpu, decoding, kind)
                .ok()
                .map(|cap| (kind, cap))
        })
        .ok_or(GpuError::NoDecoder)?;
    let coded = sps.coded_size();
    if !coded_in_bounds(coded, &capabilities) {
        return Err(GpuError::TooLarge(coded));
    }
    let slot_count = sps.dpb_slots().min(capabilities.dpb_slots as usize);
    let layout = Layout::of_h264(&sps).ok_or(GpuError::TooLarge(coded))?;
    Ok(StreamSetup {
        codec: CodecState::H264 {
            told,
            references: h264::References::default(),
        },
        profile,
        capabilities,
        coded,
        depth: Depth::Eight,
        layout,
        slot_count,
        reorder_depth: sps.reorder_depth(),
        signal: sps.signal,
    })
}

pub(super) fn coded_in_bounds(coded: (u32, u32), capabilities: &Capabilities) -> bool {
    coded.0 <= capabilities.largest.width
        && coded.1 <= capabilities.largest.height
        && coded.0 >= capabilities.smallest.width
        && coded.1 >= capabilities.smallest.height
}

pub(super) fn create_video_session(
    gpu: &Gpu,
    decoding: &Decoding,
    profile_kind: Profile,
    depth: Depth,
    coded: (u32, u32),
    slot_count: usize,
    capabilities: &Capabilities,
) -> Result<vk::VideoSessionKHR, GpuError> {
    with_profile(profile_kind, |profile| {
        let info = vk::VideoSessionCreateInfoKHR::default()
            .queue_family_index(decoding.family)
            .video_profile(profile)
            .picture_format(picture_format(depth))
            .max_coded_extent(vk::Extent2D {
                width: coded.0,
                height: coded.1,
            })
            .reference_picture_format(picture_format(depth))
            .max_dpb_slots(slot_count as u32)
            .max_active_reference_pictures((slot_count as u32).min(capabilities.active_references))
            .std_header_version(&capabilities.header_version);
        let mut session = vk::VideoSessionKHR::null();
        // SAFETY: the info is valid for the call.
        unsafe {
            (decoding.video.fp().create_video_session_khr)(
                gpu.device.handle(),
                &raw const info,
                ptr::null(),
                &raw mut session,
            )
        }
        .result()
        .called("starting the decoder")
        .map(|()| session)
    })
}

pub(super) fn create_session_parameters(
    decoding: &Decoding,
    device: vk::Device,
    info: &vk::VideoSessionParametersCreateInfoKHR<'_>,
) -> Result<vk::VideoSessionParametersKHR, GpuError> {
    let mut parameters = vk::VideoSessionParametersKHR::null();
    // SAFETY: the info and its chain are valid for the call.
    unsafe {
        (decoding.video.fp().create_video_session_parameters_khr)(
            device,
            info,
            ptr::null(),
            &raw mut parameters,
        )
    }
    .result()
    .called("telling the decoder a stream's parameters")
    .map(|()| parameters)
}
