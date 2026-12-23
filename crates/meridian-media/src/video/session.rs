use std::{ptr, rc::Rc};

use ash::vk::{self, native};

use super::{
    Flight, Maps, Rate, Settings, VideoEncoder,
    capabilities::{
        Capabilities, aligned_extent, capabilities, delta_maps, format, h265_profile, level,
        with_profile, zeroed,
    },
    rate::{effective_rate_and_floor, initial_qp, select_rate_mode},
};
use crate::{
    gpu::{Called, Commands, Gpu, GpuError, Image, Readable},
    nal::{Codec, ParameterSets},
    place::{Depth, Range},
    quantization,
};

impl VideoEncoder {
    pub(super) fn with_codec(
        gpu: &Rc<Gpu>,
        codec: Codec,
        depth: Depth,
        picture: (u32, u32),
        settings: Settings,
    ) -> Result<Self, GpuError> {
        let Settings {
            quality,
            pictures,
            matrix,
            range,
            rate,
            kept,
            quality_level,
            ..
        } = settings;
        let capabilities = capabilities(gpu, codec, depth)?;
        // Past the first one, kept pictures are only ever referred to in
        // H.265, where a picture says which it keeps.
        let wanted = match codec {
            Codec::H265 => kept.max(1) + 1,
            Codec::H264 => 2,
        };
        let slots = wanted.min(capabilities.dpb_slots as usize).max(2);
        let rate_mode = select_rate_mode(&capabilities, rate)?;
        let extent = aligned_extent(picture, &capabilities)?;
        let qp = initial_qp(codec, quality, &capabilities);
        let (effective_rate, finest_qp) =
            effective_rate_and_floor(rate, rate_mode, qp, &capabilities);
        let maps = delta_maps(gpu, codec, depth, extent, &capabilities);
        let source_format = format(
            gpu,
            codec,
            depth,
            vk::ImageUsageFlags::VIDEO_ENCODE_SRC_KHR | vk::ImageUsageFlags::TRANSFER_DST,
        )?;
        let reference_format =
            format(gpu, codec, depth, vk::ImageUsageFlags::VIDEO_ENCODE_DPB_KHR)?;
        let references = video_image(
            gpu,
            (codec, depth),
            &reference_format,
            extent,
            slots as u32,
            false,
        )?;
        let slot_views = make_slot_views(gpu, references.image, reference_format.format, slots)?;
        let profile = (codec, depth);
        let flights = [
            make_flight(gpu, profile, &source_format, extent, &capabilities, maps)?,
            make_flight(gpu, profile, &source_format, extent, &capabilities, maps)?,
        ];
        let session = create_encode_session(
            gpu,
            profile,
            (source_format.format, reference_format.format),
            extent,
            slots as u32,
            &capabilities,
            maps.is_some(),
        )?;
        let mut encoder = Self {
            matrix,
            range,
            gpu: Rc::clone(gpu),
            codec,
            depth,
            session,
            memory: Vec::new(),
            parameters: vk::VideoSessionParametersKHR::null(),
            references,
            slot_views: slot_views.into_vec(),
            flights,
            next: 0,
            feedback: vk::QueryPool::null(),
            sets: ParameterSets::default(),
            coded: extent,
            qp,
            kept: Vec::new(),
            order: 0,
            keys: 0,
            started: false,
            pictures,
            rate: effective_rate,
            told_rate: Rate::Constant,
            rate_mode,
            max_bitrate: capabilities.max_bitrate,
            maps,
            quality_level: quality_level.min(capabilities.quality_levels.saturating_sub(1)),
            quality_levels: capabilities.quality_levels.max(1),
            finest_qp,
            adaptive_offsets: codec == Codec::H265
                && capabilities.h265_syntax.contains(
                    vk::VideoEncodeH265StdFlagsKHR::SAMPLE_ADAPTIVE_OFFSET_ENABLED_FLAG_SET,
                ),
        };
        encoder.bind_memory()?;
        encoder.feedback = create_feedback_pool(gpu, codec, depth)?;
        let level = level(codec, picture, pictures, capabilities.level);
        encoder.parameters = match codec {
            Codec::H265 => encoder.h265_parameters(picture, &capabilities, level)?,
            Codec::H264 => encoder.h264_parameters(picture, &capabilities, level)?,
        };
        encoder.read_headers()?;
        Ok(encoder)
    }

    fn bind_memory(&mut self) -> Result<(), GpuError> {
        let encoding = self.gpu.encoding.as_ref().ok_or(GpuError::NoEncoder)?;
        let device = self.gpu.device.handle();
        let requirements = encoding
            .video
            .fp()
            .get_video_session_memory_requirements_khr;
        let mut count = 0;
        // SAFETY: the first call asks the count, the second fills room for
        // it.
        unsafe { requirements(device, self.session, &raw mut count, ptr::null_mut()) }
            .result()
            .called("asking the encoder's memory")?;
        let mut needed = vec![vk::VideoSessionMemoryRequirementsKHR::default(); count as usize];
        // SAFETY: as above.
        unsafe { requirements(device, self.session, &raw mut count, needed.as_mut_ptr()) }
            .result()
            .called("asking the encoder's memory")?;
        let mut binds = Vec::new();
        for need in &needed {
            let memory = self
                .gpu
                .allocate(
                    need.memory_requirements,
                    vk::MemoryPropertyFlags::DEVICE_LOCAL,
                    "the encoder",
                )
                .or_else(|_| {
                    self.gpu.allocate(
                        need.memory_requirements,
                        vk::MemoryPropertyFlags::empty(),
                        "the encoder",
                    )
                })?;
            self.memory.push(memory);
            binds.push(
                vk::BindVideoSessionMemoryInfoKHR::default()
                    .memory_bind_index(need.memory_bind_index)
                    .memory(memory)
                    .memory_size(need.memory_requirements.size),
            );
        }
        // SAFETY: each memory was allocated for its requirement.
        unsafe {
            (encoding.video.fp().bind_video_session_memory_khr)(
                device,
                self.session,
                u32::try_from(binds.len()).unwrap_or(0),
                binds.as_ptr(),
            )
        }
        .result()
        .called("giving the encoder its memory")
    }

    fn create_parameters(
        &self,
        next: &mut dyn vk::ExtendsVideoSessionParametersCreateInfoKHR,
    ) -> Result<vk::VideoSessionParametersKHR, GpuError> {
        let encoding = self.gpu.encoding.as_ref().ok_or(GpuError::NoEncoder)?;
        let mut maps = self
            .maps
            .map(|maps| quantization::SessionParameters::new(maps.texel));
        // Parameters are only used at the level they were made for.
        let mut level =
            vk::VideoEncodeQualityLevelInfoKHR::default().quality_level(self.quality_level);
        let mut info = vk::VideoSessionParametersCreateInfoKHR::default()
            .video_session(self.session)
            .push_next(next)
            .push_next(&mut level);
        if let Some(maps) = &mut maps {
            info = info.flags(quantization::MAP_COMPATIBLE).push_next(maps);
        }
        let mut parameters = vk::VideoSessionParametersKHR::null();
        // SAFETY: the info and its chain are valid for the call.
        unsafe {
            (encoding.video.fp().create_video_session_parameters_khr)(
                self.gpu.device.handle(),
                &raw const info,
                ptr::null(),
                &raw mut parameters,
            )
        }
        .result()
        .called("setting the encoder's parameters")?;
        Ok(parameters)
    }

    fn h265_parameters(
        &self,
        picture: (u32, u32),
        capabilities: &Capabilities,
        level: u32,
    ) -> Result<vk::VideoSessionParametersKHR, GpuError> {
        let mut tier_level: native::StdVideoH265ProfileTierLevel = zeroed();
        tier_level.flags.set_general_progressive_source_flag(1);
        tier_level.flags.set_general_frame_only_constraint_flag(1);
        tier_level.general_profile_idc = h265_profile(self.depth);
        tier_level.general_level_idc = level;
        let mut buffering: native::StdVideoH265DecPicBufMgr = zeroed();
        buffering.max_dec_pic_buffering_minus1[0] = (self.slot_views.len() - 1) as u8;

        let mut vps: native::StdVideoH265VideoParameterSet = zeroed();
        vps.flags.set_vps_temporal_id_nesting_flag(1);
        vps.flags.set_vps_sub_layer_ordering_info_present_flag(1);
        vps.pDecPicBufMgr = &raw const buffering;
        vps.pProfileTierLevel = &raw const tier_level;

        let mut vui: native::StdVideoH265SequenceParameterSetVui = zeroed();
        vui.flags.set_video_signal_type_present_flag(1);
        vui.flags.set_colour_description_present_flag(1);
        vui.video_format = 5;
        vui.colour_primaries = 1;
        vui.transfer_characteristics = 1;
        vui.matrix_coeffs = self.matrix.h273();
        vui.flags
            .set_video_full_range_flag(u32::from(self.range == Range::Full));

        let (width, height) = self.coded;
        let mut sps: native::StdVideoH265SequenceParameterSet = zeroed();
        sps.flags.set_sps_temporal_id_nesting_flag(1);
        sps.flags.set_sps_sub_layer_ordering_info_present_flag(1);
        sps.flags.set_amp_enabled_flag(1);
        sps.flags
            .set_sample_adaptive_offset_enabled_flag(u32::from(self.adaptive_offsets));
        sps.flags.set_vui_parameters_present_flag(1);
        if (width, height) != picture {
            sps.flags.set_conformance_window_flag(1);
            // In chroma samples, half the luma ones each way.
            sps.conf_win_right_offset = (width - picture.0) / 2;
            sps.conf_win_bottom_offset = (height - picture.1) / 2;
        }
        sps.chroma_format_idc =
            native::StdVideoH265ChromaFormatIdc_STD_VIDEO_H265_CHROMA_FORMAT_IDC_420;
        let extra_bits = match self.depth {
            Depth::Eight => 0,
            Depth::Ten => 2,
        };
        sps.bit_depth_luma_minus8 = extra_bits;
        sps.bit_depth_chroma_minus8 = extra_bits;
        sps.pic_width_in_luma_samples = width;
        sps.pic_height_in_luma_samples = height;
        sps.log2_max_pic_order_cnt_lsb_minus4 = 4;
        sps.log2_min_luma_coding_block_size_minus3 = 0;
        sps.log2_diff_max_min_luma_coding_block_size = capabilities.ctb - 3;
        sps.log2_min_luma_transform_block_size_minus2 = capabilities.transform.0 - 2;
        sps.log2_diff_max_min_luma_transform_block_size =
            capabilities.transform.1 - capabilities.transform.0;
        let depth = capabilities.ctb - capabilities.transform.0;
        sps.max_transform_hierarchy_depth_inter = depth;
        sps.max_transform_hierarchy_depth_intra = depth;
        sps.pProfileTierLevel = &raw const tier_level;
        sps.pDecPicBufMgr = &raw const buffering;
        sps.pSequenceParameterSetVui = &raw const vui;

        let mut pps: native::StdVideoH265PictureParameterSet = zeroed();
        pps.flags.set_pps_loop_filter_across_slices_enabled_flag(1);
        // Each block's quantizer may differ from the slice's by a map.
        pps.flags
            .set_cu_qp_delta_enabled_flag(u32::from(self.maps.is_some()));

        let (vpss, spss, ppss) = ([vps], [sps], [pps]);
        let add = vk::VideoEncodeH265SessionParametersAddInfoKHR::default()
            .std_vp_ss(&vpss)
            .std_sp_ss(&spss)
            .std_pp_ss(&ppss);
        let mut info = vk::VideoEncodeH265SessionParametersCreateInfoKHR::default()
            .max_std_vps_count(1)
            .max_std_sps_count(1)
            .max_std_pps_count(1)
            .parameters_add_info(&add);
        self.create_parameters(&mut info)
    }

    fn h264_parameters(
        &self,
        picture: (u32, u32),
        capabilities: &Capabilities,
        level: u32,
    ) -> Result<vk::VideoSessionParametersKHR, GpuError> {
        let mut vui: native::StdVideoH264SequenceParameterSetVui = zeroed();
        vui.flags.set_video_signal_type_present_flag(1);
        vui.flags.set_color_description_present_flag(1);
        vui.video_format = 5;
        vui.colour_primaries = 1;
        vui.transfer_characteristics = 1;
        vui.matrix_coefficients = self.matrix.h273();
        vui.flags
            .set_video_full_range_flag(u32::from(self.range == Range::Full));

        let (width, height) = self.coded;
        let mut sps: native::StdVideoH264SequenceParameterSet = zeroed();
        sps.flags.set_direct_8x8_inference_flag(1);
        sps.flags.set_frame_mbs_only_flag(1);
        sps.flags.set_vui_parameters_present_flag(1);
        if (width, height) != picture {
            sps.flags.set_frame_cropping_flag(1);
            sps.frame_crop_right_offset = (width - picture.0) / 2;
            sps.frame_crop_bottom_offset = (height - picture.1) / 2;
        }
        sps.profile_idc = native::StdVideoH264ProfileIdc_STD_VIDEO_H264_PROFILE_IDC_HIGH;
        sps.level_idc = level;
        sps.chroma_format_idc =
            native::StdVideoH264ChromaFormatIdc_STD_VIDEO_H264_CHROMA_FORMAT_IDC_420;
        sps.log2_max_frame_num_minus4 = 5;
        sps.pic_order_cnt_type = native::StdVideoH264PocType_STD_VIDEO_H264_POC_TYPE_2;
        sps.max_num_ref_frames = 1;
        sps.pic_width_in_mbs_minus1 = width / 16 - 1;
        sps.pic_height_in_map_units_minus1 = height / 16 - 1;
        sps.pSequenceParameterSetVui = &raw const vui;

        let mut pps: native::StdVideoH264PictureParameterSet = zeroed();
        pps.flags.set_deblocking_filter_control_present_flag(1);
        if capabilities
            .h264_syntax
            .contains(vk::VideoEncodeH264StdFlagsKHR::ENTROPY_CODING_MODE_FLAG_SET)
        {
            pps.flags.set_entropy_coding_mode_flag(1);
        }
        if capabilities
            .h264_syntax
            .contains(vk::VideoEncodeH264StdFlagsKHR::TRANSFORM_8X8_MODE_FLAG_SET)
        {
            pps.flags.set_transform_8x8_mode_flag(1);
        }

        let (spss, ppss) = ([sps], [pps]);
        let add = vk::VideoEncodeH264SessionParametersAddInfoKHR::default()
            .std_sp_ss(&spss)
            .std_pp_ss(&ppss);
        let mut info = vk::VideoEncodeH264SessionParametersCreateInfoKHR::default()
            .max_std_sps_count(1)
            .max_std_pps_count(1)
            .parameters_add_info(&add);
        self.create_parameters(&mut info)
    }

    fn read_headers(&mut self) -> Result<(), GpuError> {
        let encoding = self.gpu.encoding.as_ref().ok_or(GpuError::NoEncoder)?;
        let mut h265 = vk::VideoEncodeH265SessionParametersGetInfoKHR::default()
            .write_std_vps(true)
            .write_std_sps(true)
            .write_std_pps(true);
        let mut h264 = vk::VideoEncodeH264SessionParametersGetInfoKHR::default()
            .write_std_sps(true)
            .write_std_pps(true);
        let info = vk::VideoEncodeSessionParametersGetInfoKHR::default()
            .video_session_parameters(self.parameters);
        let info = match self.codec {
            Codec::H265 => info.push_next(&mut h265),
            Codec::H264 => info.push_next(&mut h264),
        };
        let read = encoding
            .encode
            .fp()
            .get_encoded_video_session_parameters_khr;
        let device = self.gpu.device.handle();
        let mut size = 0;
        // SAFETY: the first call asks the size, the second fills room for
        // it.
        unsafe {
            read(
                device,
                &raw const info,
                ptr::null_mut(),
                &raw mut size,
                ptr::null_mut(),
            )
        }
        .result()
        .called("reading the parameter sets")?;
        let mut headers = vec![0u8; size];
        // SAFETY: as above.
        unsafe {
            read(
                device,
                &raw const info,
                ptr::null_mut(),
                &raw mut size,
                headers.as_mut_ptr().cast(),
            )
        }
        .result()
        .called("reading the parameter sets")?;
        headers.truncate(size);
        self.sets.hear(self.codec, &headers);
        Ok(())
    }
}

fn make_slot_views(
    gpu: &Rc<Gpu>,
    image: vk::Image,
    format: vk::Format,
    slots: usize,
) -> Result<OwnedImageViews, GpuError> {
    let mut slot_views = OwnedImageViews::new(gpu, slots);
    for layer in 0..slots as u32 {
        let view = vk::ImageViewCreateInfo::default()
            .image(image)
            .view_type(vk::ImageViewType::TYPE_2D)
            .format(format)
            .subresource_range(crate::gpu::color_range().base_array_layer(layer));
        // SAFETY: the info is valid for the call.
        let view = unsafe { gpu.device.create_image_view(&view, None) }
            .called("making the encoder's references")?;
        slot_views.push(view);
    }
    Ok(slot_views)
}

fn make_flight(
    gpu: &Rc<Gpu>,
    (codec, depth): (Codec, Depth),
    source_format: &vk::VideoFormatPropertiesKHR<'static>,
    extent: (u32, u32),
    capabilities: &Capabilities,
    maps: Option<Maps>,
) -> Result<Flight, GpuError> {
    let encoding = gpu.encoding.as_ref().ok_or(GpuError::NoEncoder)?;
    let bitstream = with_profile(codec, depth, |profile| {
        let profiles = std::slice::from_ref(profile);
        let mut list = vk::VideoProfileListInfoKHR::default().profiles(profiles);
        let size = bitstream_buffer_size(extent, depth, capabilities.alignment);
        // SAFETY: `info` and `list` remain valid for `vkCreateBuffer`.
        unsafe {
            Readable::made(
                gpu,
                &vk::BufferCreateInfo::default()
                    .size(size)
                    .usage(vk::BufferUsageFlags::VIDEO_ENCODE_DST_KHR)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .push_next(&mut list),
            )
        }
    })?;
    Ok(Flight {
        source: video_image(gpu, (codec, depth), source_format, extent, 1, true)?,
        bitstream,
        commands: Commands::new(gpu, encoding.family)?,
        encoding: None,
        deltas: maps
            .map(|maps| map_image(gpu, (codec, depth), &maps).map(|map| (map, false)))
            .transpose()?,
    })
}

fn create_encode_session(
    gpu: &Gpu,
    (codec, depth): (Codec, Depth),
    (source_format, reference_format): (vk::Format, vk::Format),
    extent: (u32, u32),
    slots: u32,
    capabilities: &Capabilities,
    has_maps: bool,
) -> Result<vk::VideoSessionKHR, GpuError> {
    let encoding = gpu.encoding.as_ref().ok_or(GpuError::NoEncoder)?;
    with_profile(codec, depth, |profile| {
        let info = vk::VideoSessionCreateInfoKHR::default()
            .flags(if has_maps {
                quantization::ALLOW_DELTA_MAP
            } else {
                vk::VideoSessionCreateFlagsKHR::empty()
            })
            .queue_family_index(encoding.family)
            .video_profile(profile)
            .picture_format(source_format)
            .max_coded_extent(vk::Extent2D {
                width: extent.0,
                height: extent.1,
            })
            .reference_picture_format(reference_format)
            .max_dpb_slots(slots)
            .max_active_reference_pictures(1)
            .std_header_version(&capabilities.header_version);
        let mut session = vk::VideoSessionKHR::null();
        // SAFETY: the info is valid for the call.
        unsafe {
            (encoding.video.fp().create_video_session_khr)(
                gpu.device.handle(),
                &raw const info,
                ptr::null(),
                &raw mut session,
            )
        }
        .result()
        .called("starting the encoder")
        .map(|()| session)
    })
}

fn create_feedback_pool(gpu: &Gpu, codec: Codec, depth: Depth) -> Result<vk::QueryPool, GpuError> {
    with_profile(codec, depth, |profile| {
        let mut feedback = vk::QueryPoolVideoEncodeFeedbackCreateInfoKHR::default()
            .encode_feedback_flags(
                vk::VideoEncodeFeedbackFlagsKHR::BITSTREAM_BUFFER_OFFSET
                    | vk::VideoEncodeFeedbackFlagsKHR::BITSTREAM_BYTES_WRITTEN,
            );
        // Push `profile` first while `info.p_next` is null so `profile`'s tail
        // stays null and never points into `feedback`; then prepend `feedback`.
        let info = vk::QueryPoolCreateInfo::default()
            .query_type(vk::QueryType::VIDEO_ENCODE_FEEDBACK_KHR)
            .query_count(2)
            .push_next(profile)
            .push_next(&mut feedback);
        // SAFETY: the chain is valid for the call and `profile`'s tail stays null.
        unsafe { gpu.device.create_query_pool(&info, None) }.called("making the encoder's feedback")
    })
}

fn map_image(
    gpu: &Rc<Gpu>,
    (codec, depth): (Codec, Depth),
    maps: &Maps,
) -> Result<Image, GpuError> {
    with_profile(codec, depth, |profile| {
        let profiles = std::slice::from_ref(profile);
        let mut list = vk::VideoProfileListInfoKHR::default().profiles(profiles);
        let encoding = gpu.encoding.as_ref().ok_or(GpuError::NoEncoder)?;
        let families = [gpu.family, encoding.family];
        let mut info = vk::ImageCreateInfo::default()
            .flags(maps.flags)
            .image_type(vk::ImageType::TYPE_2D)
            .format(maps.format)
            .extent(vk::Extent3D {
                width: maps.extent.width,
                height: maps.extent.height,
                depth: 1,
            })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(maps.tiling)
            .usage(quantization::DELTA_MAP_USAGE | vk::ImageUsageFlags::TRANSFER_DST)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut list);
        info = if gpu.family == encoding.family {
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
                maps.format,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
                "the encoder's quantizer map",
            )
        }
    })
}

fn video_image(
    gpu: &Rc<Gpu>,
    (codec, depth): (Codec, Depth),
    format: &vk::VideoFormatPropertiesKHR<'_>,
    (width, height): (u32, u32),
    layers: u32,
    source: bool,
) -> Result<Image, GpuError> {
    with_profile(codec, depth, |profile| {
        let profiles = std::slice::from_ref(profile);
        let mut list = vk::VideoProfileListInfoKHR::default().profiles(profiles);
        let encoding = gpu.encoding.as_ref().ok_or(GpuError::NoEncoder)?;
        let families = [gpu.family, encoding.family];
        let (usage, sharing) = if source {
            (
                vk::ImageUsageFlags::VIDEO_ENCODE_SRC_KHR | vk::ImageUsageFlags::TRANSFER_DST,
                gpu.family != encoding.family,
            )
        } else {
            (vk::ImageUsageFlags::VIDEO_ENCODE_DPB_KHR, false)
        };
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
        info = if sharing {
            info.sharing_mode(vk::SharingMode::CONCURRENT)
                .queue_family_indices(&families)
        } else {
            info.sharing_mode(vk::SharingMode::EXCLUSIVE)
        };
        // SAFETY: `info` and `list` remain valid for `vkCreateImage`.
        unsafe {
            Image::made(
                gpu,
                &info,
                format.format,
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
                if source {
                    "the encoder's source"
                } else {
                    "the encoder's references"
                },
            )
        }
    })
}

struct OwnedImageViews {
    gpu: Rc<Gpu>,
    views: Vec<vk::ImageView>,
}

impl OwnedImageViews {
    fn new(gpu: &Rc<Gpu>, capacity: usize) -> Self {
        Self {
            gpu: Rc::clone(gpu),
            views: Vec::with_capacity(capacity),
        }
    }

    fn push(&mut self, view: vk::ImageView) {
        self.views.push(view);
    }

    fn into_vec(mut self) -> Vec<vk::ImageView> {
        std::mem::take(&mut self.views)
    }
}

impl Drop for OwnedImageViews {
    fn drop(&mut self) {
        for view in self.views.drain(..) {
            // SAFETY: views were created on `self.gpu` before ownership moved to `VideoEncoder`.
            unsafe { self.gpu.device.destroy_image_view(view, None) };
        }
    }
}

impl Drop for VideoEncoder {
    fn drop(&mut self) {
        let Some(encoding) = self.gpu.encoding.as_ref() else {
            return;
        };
        let device = &self.gpu.device;
        for flight in &self.flights {
            let _ = flight.commands.wait();
        }
        // SAFETY: every run was waited for.
        unsafe {
            for view in self.slot_views.drain(..) {
                device.destroy_image_view(view, None);
            }
            if self.feedback != vk::QueryPool::null() {
                device.destroy_query_pool(self.feedback, None);
            }
            if self.parameters != vk::VideoSessionParametersKHR::null() {
                (encoding.video.fp().destroy_video_session_parameters_khr)(
                    device.handle(),
                    self.parameters,
                    ptr::null(),
                );
            }
            (encoding.video.fp().destroy_video_session_khr)(
                device.handle(),
                self.session,
                ptr::null(),
            );
            for memory in self.memory.drain(..) {
                device.free_memory(memory, None);
            }
        }
    }
}

/// Minimum bitstream allocation (256 KiB) so small coded extents down to 16x16
/// still fit IDR parameter headers and dense screen text without hitting
/// `VK_QUERY_RESULT_STATUS_INSUFFICIENT_BITSTREAM_BUFFER_RANGE_KHR`.
const MIN_BITSTREAM_BYTES: u64 = 256 * 1024;

fn bitstream_buffer_size(extent: (u32, u32), depth: Depth, alignment: u64) -> u64 {
    let raw = u64::from(extent.0)
        .saturating_mul(u64::from(extent.1))
        .saturating_mul(3)
        / 2;
    raw.saturating_mul(u64::from(depth.bytes()))
        .max(MIN_BITSTREAM_BYTES)
        .next_multiple_of(alignment.max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitstream_buffer_size_enforces_256_kib_floor_for_small_extents() {
        assert!(bitstream_buffer_size((16, 16), Depth::Eight, 4096) >= 256 * 1024);
        assert!(bitstream_buffer_size((64, 64), Depth::Eight, 4096) >= 256 * 1024);
        assert_eq!(
            bitstream_buffer_size((1920, 1088), Depth::Eight, 4096),
            3_133_440
        );
    }
}
