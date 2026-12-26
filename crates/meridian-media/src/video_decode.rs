//! H.265 and H.264 decoded on the GPU through Vulkan Video, each picture copied
//! into a buffer the compositor takes: a decoder's own images are rarely ones a
//! display or another process can use.

#![expect(
    unsafe_code,
    reason = "Vulkan Video is called through raw function pointers"
)]

mod buffers;
mod codec;
mod h264_sets;
mod session;
mod sets;
mod to_rgb;

use std::{collections::VecDeque, ptr, rc::Rc};

use ash::vk;

use crate::{
    gpu::{Called, Commands, Decoding, Gpu, GpuError, Planes, Timeline, color_range},
    h264, h265,
    nal::{self, Codec},
    place::Depth,
};

#[cfg(test)]
use crate::h265::References;
#[cfg(test)]
use sets::ParameterSets;

use self::{
    buffers::{Bitstream, Exported, Layout, Slots, make_outputs, make_slots},
    session::{
        CodecState, OwnedDecodeSession, StreamSetup, coded_in_bounds, create_session_parameters,
        create_video_session, prepare_h264, prepare_h265,
    },
    to_rgb::ToRgb,
};

const OUTPUTS: usize = 4;

/// What a picture is handed to the compositor as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// Luma and chroma as decoded: NV12, or P010 for ten bits a sample.
    Yuv,
    /// For a compositor that does not take NV12.
    Rgb,
}

/// What happened when a picture was fed to [`VideoDecoder::decode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeStatus {
    /// Decoded and ready to take with its picture number.
    Accepted,
    /// Skipped without producing output (e.g. awaiting an IRAP after loss).
    Skipped,
    /// Every output buffer is currently out; retry after [`VideoDecoder::give_back`].
    Full,
}

fn with_free_slot<T>(
    state: &mut T,
    free: impl Fn(&mut T) -> &mut Vec<usize>,
    run: impl FnOnce(&mut T, usize) -> Result<DecodeStatus, GpuError>,
) -> Result<DecodeStatus, GpuError> {
    let Some(output) = free(state).pop() else {
        return Ok(DecodeStatus::Full);
    };
    let result = run(state, output);
    if result.is_err() {
        free(state).push(output);
    }
    result
}

/// Decodes a stream's pictures one at a time, each waited for.
pub struct VideoDecoder {
    gpu: Rc<Gpu>,
    session: vk::VideoSessionKHR,
    memory: Vec<vk::DeviceMemory>,
    parameters: vk::VideoSessionParametersKHR,
    codec: CodecState,
    coded: (u32, u32),
    depth: Depth,
    layout: Layout,
    slots: Slots,
    bitstream: Bitstream,
    alignment: u64,
    decoding: Commands,
    copying: Commands,
    timeline: Timeline,
    value: u64,
    outputs: Vec<Exported>,
    planes: Vec<Planes>,
    free: Vec<usize>,
    done: VecDeque<(usize, u64)>,
    reorder: ReorderQueue,
    converting: Option<(Exported, ToRgb)>,
    started: bool,
    lost: bool,
}

fn split_nal_units<E>(
    picture: &[u8],
    is_slice: impl Fn(&[u8]) -> bool,
    mut hear: impl FnMut(&[u8]) -> Result<bool, E>,
) -> Result<(Vec<&[u8]>, bool), E> {
    let mut changed = false;
    let mut slices = Vec::new();
    for unit in nal::units(picture) {
        if is_slice(unit) {
            slices.push(unit);
        } else {
            changed |= hear(unit)?;
        }
    }
    Ok((slices, changed))
}

impl VideoDecoder {
    /// An H.265 decoder for the stream starting with `first`, whose pictures come to
    /// `largest` bytes at most, into buffers of `output`.
    ///
    /// # Errors
    /// When the GPU does not decode it, or `first` has no sequence.
    pub fn new(
        gpu: &Rc<Gpu>,
        first: &[u8],
        largest: usize,
        output: Output,
    ) -> Result<Self, GpuError> {
        Self::new_for(Codec::H265, gpu, first, largest, output)
    }

    /// A Vulkan Video decoder for `codec` (H.265 or H.264) starting with `first`,
    /// whose pictures come to `largest` bytes at most, into buffers of `output`.
    ///
    /// # Errors
    /// When the GPU does not decode `codec`, or `first` has no sequence.
    pub fn new_for(
        stream_codec: Codec,
        gpu: &Rc<Gpu>,
        first: &[u8],
        largest: usize,
        output: Output,
    ) -> Result<Self, GpuError> {
        let decoding = gpu.decoding.as_ref().ok_or(GpuError::NoDecoder)?;
        let setup = match stream_codec {
            Codec::H265 => prepare_h265(gpu, decoding, first, output)?,
            Codec::H264 => prepare_h264(gpu, decoding, first)?,
        };
        if !coded_in_bounds(setup.coded, &setup.capabilities) {
            return Err(GpuError::TooLarge(setup.coded));
        }
        let mut decoder = Self::build_from_setup(gpu, decoding, setup, largest, output)?;
        decoder.bind_memory()?;
        decoder.make_parameters()?;
        Ok(decoder)
    }

    fn build_from_setup(
        gpu: &Rc<Gpu>,
        decoding: &Decoding,
        setup: StreamSetup,
        largest: usize,
        output: Output,
    ) -> Result<Self, GpuError> {
        let slots = make_slots(
            gpu,
            (decoding, setup.profile),
            &setup.capabilities,
            setup.coded,
            setup.slot_count,
        )?;
        let session = OwnedDecodeSession {
            gpu: Rc::clone(gpu),
            handle: create_video_session(
                gpu,
                decoding,
                setup.profile,
                setup.depth,
                setup.coded,
                setup.slot_count,
                &setup.capabilities,
            )?,
        };
        let (outputs, planes, converting) = make_outputs(
            gpu,
            setup.layout,
            output,
            setup.signal,
            OUTPUTS + setup.reorder_depth,
        )?;
        let bitstream_size = checked_bitstream_size(largest, setup.capabilities.alignment)
            .ok_or(GpuError::NoMemory("the bitstream buffer"))?;
        let bitstream = Bitstream::new(gpu, bitstream_size, setup.profile)?;
        let decoding_commands = Commands::new(gpu, decoding.family)?;
        let copying_commands = Commands::new(gpu, gpu.family)?;
        let timeline = Timeline::new(gpu)?;
        Ok(Self {
            gpu: Rc::clone(gpu),
            session: session.into_raw(),
            memory: Vec::new(),
            parameters: vk::VideoSessionParametersKHR::null(),
            codec: setup.codec,
            coded: setup.coded,
            depth: setup.depth,
            layout: setup.layout,
            slots,
            bitstream,
            alignment: setup.capabilities.alignment,
            decoding: decoding_commands,
            copying: copying_commands,
            timeline,
            value: 0,
            free: (0..outputs.len()).collect(),
            outputs,
            planes,
            done: VecDeque::new(),
            reorder: ReorderQueue::new(setup.reorder_depth),
            converting,
            started: false,
            lost: false,
        })
    }

    fn bind_memory(&mut self) -> Result<(), GpuError> {
        let decoding = self.gpu.decoding.as_ref().ok_or(GpuError::NoDecoder)?;
        let device = self.gpu.device.handle();
        let requirements = decoding
            .video
            .fp()
            .get_video_session_memory_requirements_khr;
        let mut count = 0;
        // SAFETY: the first call asks the count, the second fills room for it.
        unsafe { requirements(device, self.session, &raw mut count, ptr::null_mut()) }
            .result()
            .called("asking the decoder's memory")?;
        let mut needed = vec![vk::VideoSessionMemoryRequirementsKHR::default(); count as usize];
        // SAFETY: as above.
        unsafe { requirements(device, self.session, &raw mut count, needed.as_mut_ptr()) }
            .result()
            .called("asking the decoder's memory")?;
        let mut binds = Vec::new();
        for need in &needed {
            let memory = self
                .gpu
                .allocate(
                    need.memory_requirements,
                    vk::MemoryPropertyFlags::DEVICE_LOCAL,
                    "the decoder",
                )
                .or_else(|_| {
                    self.gpu.allocate(
                        need.memory_requirements,
                        vk::MemoryPropertyFlags::empty(),
                        "the decoder",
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
            (decoding.video.fp().bind_video_session_memory_khr)(
                device,
                self.session,
                binds.len() as u32,
                binds.as_ptr(),
            )
        }
        .result()
        .called("giving the decoder its memory")
    }

    fn make_parameters(&mut self) -> Result<(), GpuError> {
        let decoding = self.gpu.decoding.as_ref().ok_or(GpuError::NoDecoder)?;
        let device = self.gpu.device.handle();
        let session = self.session;
        let made = match &self.codec {
            CodecState::H265 { told, .. } => {
                let counts = (
                    told.vps.len() as u32,
                    told.sps.len() as u32,
                    told.pps.len() as u32,
                );
                sets::with_add_info(told, |add| {
                    let mut h265 = vk::VideoDecodeH265SessionParametersCreateInfoKHR::default()
                        .max_std_vps_count(counts.0)
                        .max_std_sps_count(counts.1)
                        .max_std_pps_count(counts.2)
                        .parameters_add_info(add);
                    let info = vk::VideoSessionParametersCreateInfoKHR::default()
                        .video_session(session)
                        .push_next(&mut h265);
                    create_session_parameters(decoding, device, &info)
                })?
            }
            CodecState::H264 { told, .. } => {
                let sps_count = told.sps.len().max(1) as u32;
                let pps_count = told.pps.len().max(1) as u32;
                h264_sets::with_add_info(told, |add| {
                    let mut h264 = vk::VideoDecodeH264SessionParametersCreateInfoKHR::default()
                        .max_std_sps_count(sps_count)
                        .max_std_pps_count(pps_count)
                        .parameters_add_info(add);
                    let info = vk::VideoSessionParametersCreateInfoKHR::default()
                        .video_session(session)
                        .push_next(&mut h264);
                    create_session_parameters(decoding, device, &info)
                })?
            }
        };
        if self.parameters != vk::VideoSessionParametersKHR::null() {
            // SAFETY: no run uses them: each is waited for.
            unsafe {
                (decoding.video.fp().destroy_video_session_parameters_khr)(
                    device,
                    self.parameters,
                    ptr::null(),
                );
            }
        }
        self.parameters = made;
        Ok(())
    }

    /// The buffers pictures come in.
    pub fn buffers(&self) -> &[Planes] {
        &self.planes
    }

    /// The next buffer holding a decoded picture and its picture number.
    pub fn take(&mut self) -> Option<(usize, u64)> {
        self.done.pop_front()
    }

    /// Lets a buffer taken be decoded into again.
    pub fn give_back(&mut self, buffer: usize) {
        let _ = return_output_slot(
            buffer,
            self.outputs.len(),
            &mut self.free,
            &self.done,
            &self.reorder,
        );
    }

    /// Drains any buffered B-frames into the output queue in POC order.
    pub fn flush(&mut self) {
        self.reorder.drain_into(&mut self.done);
    }

    /// Decodes picture `number` with the parameter sets before it, if any, and
    /// waits for it.
    ///
    /// # Errors
    /// When the stream cannot be read or the GPU fails.
    pub fn decode(&mut self, number: u64, picture: &[u8]) -> Result<DecodeStatus, GpuError> {
        match &self.codec {
            CodecState::H265 { .. } => self.decode_h265(number, picture),
            CodecState::H264 { .. } => self.decode_h264(number, picture),
        }
    }

    fn collect_slices<'a>(&mut self, picture: &'a [u8]) -> Result<(Vec<&'a [u8]>, bool), GpuError> {
        match &mut self.codec {
            CodecState::H265 { told, .. } => split_nal_units(
                picture,
                |unit| h265::nal_type(unit).is_some_and(h265::is_slice),
                |unit| told.hear(unit).map_err(GpuError::from),
            ),
            CodecState::H264 { told, .. } => split_nal_units(
                picture,
                |unit| h264::nal_type(unit).is_some_and(h264::is_slice),
                |unit| told.hear(unit).map_err(GpuError::from),
            ),
        }
    }

    fn apply_parameter_changes(&mut self) -> Result<(), GpuError> {
        self.codec
            .apply_sps_changes(self.coded, self.depth, self.layout)?;
        self.make_parameters()
    }

    fn decode_h265(&mut self, number: u64, picture: &[u8]) -> Result<DecodeStatus, GpuError> {
        if self.free.is_empty() {
            return Ok(DecodeStatus::Full);
        }
        let (slices, changed) = self.collect_slices(picture)?;
        let Some(first) = slices.first().copied() else {
            return Ok(DecodeStatus::Skipped);
        };
        if changed {
            self.apply_parameter_changes()?;
        }
        let slot_count = self.slots.views.len();
        let (header, references) = {
            let CodecState::H265 {
                told,
                references,
                log2_max_poc_lsb,
            } = &mut self.codec
            else {
                unreachable!();
            };
            let header = h265::parse_slice(first, |id| told.of_picture(id))?;
            let active_log2_max_poc_lsb = told
                .of_picture(u32::from(header.pps_id))
                .map_or(*log2_max_poc_lsb, |(_, sps)| {
                    u32::from(sps.log2_max_poc_lsb_minus4) + 4
                });
            let refs = references
                .picture(&header, active_log2_max_poc_lsb, slot_count)
                .ok_or(h265::H265Error::Unsupported("more references than it said"))?;
            (header, refs)
        };
        if should_skip_after_loss(
            &mut self.lost,
            references.missing,
            header.is_irap(),
            references.poc,
        ) {
            return Ok(DecodeStatus::Skipped);
        }
        let (offsets, bytes) = self
            .bitstream
            .fill(&slices)
            .ok_or(h265::H265Error::Unsupported(
                "a picture larger than it said",
            ))?;
        with_free_slot(
            self,
            |decoder| &mut decoder.free,
            |decoder, output| {
                decoder.record_decoding_h265(&header, &references, &offsets, bytes)?;
                decoder.finish_picture(
                    usize::from(references.slot),
                    output,
                    number,
                    header.is_irap(),
                    references.poc,
                )
            },
        )
    }

    fn decode_h264(&mut self, number: u64, picture: &[u8]) -> Result<DecodeStatus, GpuError> {
        if self.free.is_empty() {
            return Ok(DecodeStatus::Full);
        }
        let (slices, changed) = self.collect_slices(picture)?;
        let Some(first) = slices.first().copied() else {
            return Ok(DecodeStatus::Skipped);
        };
        if changed {
            self.apply_parameter_changes()?;
        }
        let slot_count = self.slots.views.len();
        let (header, sps_id, references) = {
            let CodecState::H264 { told, references } = &mut self.codec else {
                unreachable!();
            };
            let header = h264::parse_slice(first, |id| told.of_picture(id))?;
            let (_, sps) = told
                .of_picture(u32::from(header.pps_id))
                .ok_or(h264::H264Error::NoParameterSet(u32::from(header.pps_id)))?;
            let refs = references
                .picture(&header, &sps, slot_count)
                .ok_or(h264::H264Error::Unsupported("more references than it said"))?;
            (header, sps.id, refs)
        };
        if should_skip_after_loss(
            &mut self.lost,
            references.missing,
            header.is_idr,
            references.poc,
        ) {
            return Ok(DecodeStatus::Skipped);
        }
        let (offsets, bytes) = self
            .bitstream
            .fill(&slices)
            .ok_or(h264::H264Error::Unsupported(
                "a picture larger than it said",
            ))?;
        let reorder_poc = if header.has_mmco5() {
            0
        } else {
            references.poc
        };
        with_free_slot(
            self,
            |decoder| &mut decoder.free,
            |decoder, output| {
                decoder.record_decoding_h264(&header, sps_id, &references, &offsets, bytes)?;
                decoder.finish_picture(
                    usize::from(references.slot),
                    output,
                    number,
                    header.is_idr || header.has_mmco5(),
                    reorder_poc,
                )
            },
        )
    }

    fn finish_picture(
        &mut self,
        slot: usize,
        output: usize,
        number: u64,
        flush_reorder: bool,
        reorder_poc: i32,
    ) -> Result<DecodeStatus, GpuError> {
        finish_after_decode(
            self,
            |decoder| {
                decoder.record_copying(slot, output)?;
                decoder.copying.wait()
            },
            |decoder| decoder.decoding.wait(),
        )?;
        if flush_reorder {
            self.reorder.drain_into(&mut self.done);
        }
        self.reorder
            .push(output, number, reorder_poc, &mut self.done);
        Ok(DecodeStatus::Accepted)
    }

    fn slot_picture(&self, slot: usize) -> vk::VideoPictureResourceInfoKHR<'static> {
        vk::VideoPictureResourceInfoKHR::default()
            .coded_extent(vk::Extent2D {
                width: self.coded.0,
                height: self.coded.1,
            })
            .image_view_binding(self.slots.views[slot])
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "shared Vulkan Video command submission borrowing codec-specific decode structs"
    )]
    fn submit_decode<P: vk::ExtendsVideoDecodeInfoKHR>(
        &mut self,
        slot: usize,
        kept_slots: &[u8],
        resources: &[vk::VideoPictureResourceInfoKHR<'static>],
        read_slots: &[vk::VideoReferenceSlotInfoKHR<'_>],
        setup: &vk::VideoReferenceSlotInfoKHR<'_>,
        bytes: usize,
        picture: &mut P,
    ) -> Result<(), GpuError> {
        let decoding = self.gpu.decoding.as_ref().ok_or(GpuError::NoDecoder)?;
        let device = &self.gpu.device;

        // Every picture kept stays bound, those not read now too, then the slot
        // written, which is not active yet.
        let mut bound: Vec<_> = kept_slots
            .iter()
            .map(|&kept_slot| {
                vk::VideoReferenceSlotInfoKHR::default()
                    .slot_index(i32::from(kept_slot))
                    .picture_resource(&resources[usize::from(kept_slot)])
            })
            .collect();
        bound.push(
            vk::VideoReferenceSlotInfoKHR::default()
                .slot_index(-1)
                .picture_resource(&resources[slot]),
        );
        let begin = vk::VideoBeginCodingInfoKHR::default()
            .video_session(self.session)
            .video_session_parameters(self.parameters)
            .reference_slots(&bound);
        let extent = vk::Extent2D {
            width: self.coded.0,
            height: self.coded.1,
        };
        let destination = match &self.slots.apart {
            Some(apart) => vk::VideoPictureResourceInfoKHR::default()
                .coded_extent(extent)
                .image_view_binding(apart.view),
            None => resources[slot],
        };
        let src_buffer_range = (bytes as u64)
            .checked_next_multiple_of(self.alignment)
            .filter(|&range| range <= self.bitstream.size as u64)
            .ok_or(GpuError::NoMemory("the bitstream range"))?;
        let decode = vk::VideoDecodeInfoKHR::default()
            .src_buffer(self.bitstream.buffer)
            .src_buffer_range(src_buffer_range)
            .dst_picture_resource(destination)
            .setup_reference_slot(setup)
            .reference_slots(read_slots)
            .push_next(picture);

        let stage = vk::PipelineStageFlags2::VIDEO_DECODE_KHR;
        let barriers = self.decode_barriers(stage);
        // SAFETY: previous decode run was awaited before recording again.
        let commands = unsafe { self.decoding.begin()? };
        // SAFETY: the commands are recording on the decode family, and all they
        // refer to lives through the run, waited for before anything changes.
        unsafe {
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default().image_memory_barriers(&barriers),
            );
            (decoding.video.fp().cmd_begin_video_coding_khr)(commands, &raw const begin);
            if !self.started {
                let control = vk::VideoCodingControlInfoKHR::default()
                    .flags(vk::VideoCodingControlFlagsKHR::RESET);
                (decoding.video.fp().cmd_control_video_coding_khr)(commands, &raw const control);
            }
            (decoding.decode.fp().cmd_decode_video_khr)(commands, &raw const decode);
            (decoding.video.fp().cmd_end_video_coding_khr)(
                commands,
                &vk::VideoEndCodingInfoKHR::default(),
            );
        }
        self.started = true;
        // What the last copy left in the slots is waited for, as a queue of
        // another family it is no earlier run on this one.
        let wait: Vec<_> = (self.value > 0)
            .then(|| self.timeline.at(self.value, stage))
            .into_iter()
            .collect();
        self.value += 1;
        // SAFETY: `commands` was recorded for `decoding.queue` with valid timeline semaphores.
        unsafe {
            self.decoding.run(
                decoding.queue,
                &wait,
                &[self.timeline.at(self.value, stage)],
            )
        }
    }

    fn decode_barriers(
        &self,
        stage: vk::PipelineStageFlags2,
    ) -> Vec<vk::ImageMemoryBarrier2<'static>> {
        let mut barriers = Vec::new();
        if !self.started {
            let layers = if self.slots.images.len() == 1 {
                self.slots.views.len() as u32
            } else {
                1
            };
            for image in &self.slots.images {
                barriers.push(
                    vk::ImageMemoryBarrier2::default()
                        .dst_stage_mask(stage)
                        .dst_access_mask(
                            vk::AccessFlags2::VIDEO_DECODE_READ_KHR
                                | vk::AccessFlags2::VIDEO_DECODE_WRITE_KHR,
                        )
                        .old_layout(vk::ImageLayout::UNDEFINED)
                        .new_layout(vk::ImageLayout::VIDEO_DECODE_DPB_KHR)
                        .image(image.image)
                        .subresource_range(color_range().layer_count(layers)),
                );
            }
        }
        if let Some(apart) = &self.slots.apart {
            barriers.push(
                vk::ImageMemoryBarrier2::default()
                    .dst_stage_mask(stage)
                    .dst_access_mask(vk::AccessFlags2::VIDEO_DECODE_WRITE_KHR)
                    .old_layout(vk::ImageLayout::UNDEFINED)
                    .new_layout(vk::ImageLayout::VIDEO_DECODE_DST_KHR)
                    .image(apart.image)
                    .subresource_range(color_range()),
            );
        }
        barriers
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        let Some(decoding) = self.gpu.decoding.as_ref() else {
            return;
        };
        let device = &self.gpu.device;
        let _ = self.copying.wait();
        let _ = self.decoding.wait();
        // SAFETY: every run was waited for.
        unsafe {
            for view in self.slots.views.drain(..) {
                device.destroy_image_view(view, None);
            }
            if self.parameters != vk::VideoSessionParametersKHR::null() {
                (decoding.video.fp().destroy_video_session_parameters_khr)(
                    device.handle(),
                    self.parameters,
                    ptr::null(),
                );
            }
            (decoding.video.fp().destroy_video_session_khr)(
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

fn should_skip_after_loss(lost: &mut bool, missing: bool, is_recovery: bool, poc: i32) -> bool {
    if missing {
        tracing::warn!(poc, "a picture's reference was lost");
        *lost = true;
    }
    if *lost && !is_recovery {
        return true;
    }
    *lost = false;
    false
}

fn return_output_slot(
    buffer: usize,
    output_count: usize,
    free: &mut Vec<usize>,
    done: &VecDeque<(usize, u64)>,
    reorder: &ReorderQueue,
) -> bool {
    if buffer >= output_count
        || free.contains(&buffer)
        || done.iter().any(|&(queued, _)| queued == buffer)
        || reorder.contains(buffer)
    {
        return false;
    }
    free.push(buffer);
    true
}

struct ReorderQueue {
    depth: usize,
    pending: Vec<(usize, u64, i32)>,
}

impl ReorderQueue {
    fn new(depth: usize) -> Self {
        Self {
            depth,
            pending: Vec::with_capacity(depth + 1),
        }
    }

    fn contains(&self, slot: usize) -> bool {
        self.pending.iter().any(|&(queued, _, _)| queued == slot)
    }

    fn push(&mut self, slot: usize, number: u64, poc: i32, out: &mut VecDeque<(usize, u64)>) {
        if self.depth == 0 {
            out.push_back((slot, number));
            return;
        }
        self.pending.push((slot, number, poc));
        while self.pending.len() > self.depth {
            if let Some((min_idx, _)) = self
                .pending
                .iter()
                .enumerate()
                .min_by_key(|&(_, &(_, _, p))| p)
            {
                let (slot, number, _) = self.pending.swap_remove(min_idx);
                out.push_back((slot, number));
            }
        }
    }

    fn drain_into(&mut self, out: &mut VecDeque<(usize, u64)>) {
        self.pending.sort_by_key(|&(_, _, poc)| poc);
        for (slot, number, _) in self.pending.drain(..) {
            out.push_back((slot, number));
        }
    }
}

fn checked_bitstream_size(largest: usize, alignment: u64) -> Option<usize> {
    let align = usize::try_from(alignment).ok()?.max(4096);
    largest.checked_next_multiple_of(align)?.checked_add(align)
}

fn finish_after_decode<T, E>(
    state: &mut T,
    copy_and_wait: impl FnOnce(&mut T) -> Result<(), E>,
    decode_wait: impl FnOnce(&mut T) -> Result<(), E>,
) -> Result<(), E> {
    let copy = copy_and_wait(state);
    let decode = decode_wait(state);
    copy.and(decode)
}

#[cfg(test)]
mod tests;
