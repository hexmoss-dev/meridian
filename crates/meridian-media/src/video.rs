//! H.265 or H.264 encoded on the GPU through Vulkan Video: a picture
//! decoded on its own, then each picture from the one before, at a constant
//! quantizer, with no rate control.

#![expect(
    unsafe_code,
    reason = "Vulkan Video is called through raw function pointers"
)]

mod capabilities;
mod rate;
mod session;

use std::{rc::Rc, time::Duration};

use ash::vk::{
    self,
    native::{
        StdVideoEncodeH264PictureInfo, StdVideoEncodeH264ReferenceInfo,
        StdVideoEncodeH264ReferenceListsInfo, StdVideoEncodeH264SliceHeader,
        StdVideoEncodeH265PictureInfo, StdVideoEncodeH265ReferenceInfo,
        StdVideoEncodeH265ReferenceListsInfo, StdVideoEncodeH265SliceSegmentHeader,
        StdVideoH264PictureType_STD_VIDEO_H264_PICTURE_TYPE_IDR,
        StdVideoH264PictureType_STD_VIDEO_H264_PICTURE_TYPE_P,
        StdVideoH264SliceType_STD_VIDEO_H264_SLICE_TYPE_I,
        StdVideoH264SliceType_STD_VIDEO_H264_SLICE_TYPE_P,
        StdVideoH265PictureType_STD_VIDEO_H265_PICTURE_TYPE_IDR,
        StdVideoH265PictureType_STD_VIDEO_H265_PICTURE_TYPE_P, StdVideoH265ShortTermRefPicSet,
        StdVideoH265SliceType_STD_VIDEO_H265_SLICE_TYPE_I,
        StdVideoH265SliceType_STD_VIDEO_H265_SLICE_TYPE_P,
    },
};

pub use self::capabilities::largest;
pub(crate) use self::capabilities::{component_bits, h265_profile, picture_format, zeroed};
pub use self::rate::Rate;

use self::rate::rate_control;
use crate::{
    Encoded, Quality,
    gpu::{Called, Commands, Gpu, GpuError, Image, Readable},
    nal::{self, Codec, ParameterSets},
    place::{Depth, Matrix, Range},
    quantization,
};

const NO_REFERENCE: u8 = 0xff;

fn slot_index(slot: usize) -> i32 {
    i32::try_from(slot).unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reference {
    slot: usize,
    /// Its order since the last picture decoded on its own.
    order: u32,
}

/// How a stream is encoded.
#[derive(Debug, Clone, Copy)]
pub struct Settings {
    pub quality: Quality,
    /// Most pictures a second.
    pub pictures: u32,
    pub matrix: Matrix,
    pub range: Range,
    /// Ten bits a sample where the GPU encodes them, eight otherwise.
    pub depth: Depth,
    pub rate: Rate,
    /// Pictures that can be kept to predict from at once, past the one being
    /// encoded. More than one lets a picture lost on the way be gone around.
    pub kept: usize,
    /// The encoder's quality level, held to those the GPU has: higher ones
    /// generally code a picture better in the same bits and take longer.
    pub quality_level: u32,
}

struct Flight {
    source: Image,
    bitstream: Readable,
    commands: Commands,
    encoding: Option<(Duration, bool)>,
    deltas: Option<(Image, bool)>,
}

#[derive(Clone, Copy)]
struct Maps {
    format: vk::Format,
    tiling: vk::ImageTiling,
    flags: vk::ImageCreateFlags,
    texel: vk::Extent2D,
    extent: vk::Extent2D,
    bytes: u32,
    range: (i32, i32),
}

/// How the encoder takes a change of quantizer for each block of a picture,
/// on top of what rate control chose: signed integers, row by row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeltaMap {
    /// How many blocks across and down.
    pub blocks: (u32, u32),
    /// The pixels a block stands for, across and down.
    pub block: (u32, u32),
    /// 1 or 4.
    pub bytes: u32,
    /// The furthest a change may go down and up.
    pub range: (i32, i32),
}

/// Encodes on the GPU a picture behind: a picture's bits are read once the
/// one after it is handed over, so that the GPU encodes one while the next
/// is copied.
pub struct VideoEncoder {
    gpu: Rc<Gpu>,
    pub codec: Codec,
    pub depth: Depth,
    matrix: Matrix,
    range: Range,
    session: vk::VideoSessionKHR,
    memory: Vec<vk::DeviceMemory>,
    parameters: vk::VideoSessionParametersKHR,
    references: Image,
    slot_views: Vec<vk::ImageView>,
    flights: [Flight; 2],
    next: usize,
    feedback: vk::QueryPool,
    sets: ParameterSets,
    /// The size encoded, past the picture where the encoder needs it.
    pub coded: (u32, u32),
    qp: i32,
    /// The pictures in slots, newest first; the newest is what the next is
    /// predicted from unless told otherwise.
    kept: Vec<Reference>,
    order: u32,
    keys: u32,
    started: bool,
    pictures: u32,
    rate: Rate,
    told_rate: Rate,
    rate_mode: vk::VideoEncodeRateControlModeFlagsKHR,
    max_bitrate: u64,
    maps: Option<Maps>,
    quality_level: u32,
    quality_levels: u32,
    finest_qp: i32,
    adaptive_offsets: bool,
}

impl VideoEncoder {
    /// An encoder of pictures `picture` large, in the best codec the GPU
    /// encodes.
    ///
    /// # Errors
    /// When the GPU encodes neither codec at this size.
    pub fn new(gpu: &Rc<Gpu>, picture: (u32, u32), settings: Settings) -> Result<Self, GpuError> {
        let encoding = gpu.encoding.as_ref().ok_or(GpuError::NoEncoder)?;
        let mut failed = GpuError::NoEncoder;
        let tried = [
            (
                Codec::H265,
                Depth::Ten,
                encoding.h265 && settings.depth == Depth::Ten,
            ),
            (Codec::H265, Depth::Eight, encoding.h265),
            (Codec::H264, Depth::Eight, encoding.h264),
        ];
        for (codec, depth, offered) in tried {
            if !offered {
                continue;
            }
            match Self::with_codec(gpu, codec, depth, picture, settings) {
                Ok(encoder) => return Ok(encoder),
                Err(error) => {
                    tracing::warn!("cannot encode {codec:?} at {depth:?} bits on the GPU: {error}");
                    failed = error;
                }
            }
        }
        Err(failed)
    }

    /// An encoder of pictures `picture` large in `codec`.
    ///
    /// # Errors
    /// When the GPU does not encode `codec` at this size.
    pub fn new_codec(
        gpu: &Rc<Gpu>,
        codec: Codec,
        picture: (u32, u32),
        settings: Settings,
    ) -> Result<Self, GpuError> {
        let encoding = gpu.encoding.as_ref().ok_or(GpuError::NoEncoder)?;
        let offered = match codec {
            Codec::H265 => encoding.h265,
            Codec::H264 => encoding.h264,
        };
        if !offered {
            return Err(GpuError::NoEncoder);
        }
        Self::with_codec(gpu, codec, Depth::Eight, picture, settings)
    }

    /// The image to copy the next picture into, once `make_room` has made
    /// it free.
    pub fn source(&self) -> vk::Image {
        self.flights[self.next].source.image
    }

    /// The parameter sets, as an Annex B stream starts with them.
    pub fn parameter_sets(&self) -> Vec<u8> {
        self.sets.annex_b()
    }

    /// The `avcC` or `hvcC` record.
    pub fn config(&self) -> Option<Vec<u8>> {
        self.sets.config(self.codec)
    }

    /// Waits for the picture encoded two before the next, which the next
    /// takes the place of; its bits and when it was shown.
    ///
    /// # Errors
    /// When the GPU fails.
    pub fn make_room(&mut self) -> Result<Option<(Duration, Encoded)>, GpuError> {
        self.collect(self.next)
    }

    /// Encodes the picture copied into the source image, shown `at`, once
    /// `ready` is signaled, on its own when `key`, without waiting for it.
    /// Predicted otherwise from the picture before it.
    ///
    /// # Safety
    /// `ready.semaphore` must be a valid semaphore handle on `self.gpu.device`
    /// that will be signaled once the source image (and any delta map) for the
    /// next flight is ready, and any previous flight in this slot must have
    /// been collected with [`Self::make_room`].
    ///
    /// # Errors
    /// When the GPU fails.
    pub unsafe fn encode(
        &mut self,
        ready: vk::SemaphoreSubmitInfo<'_>,
        key: bool,
        at: Duration,
    ) -> Result<(), GpuError> {
        let from = self.kept.first().map(|picture| picture.order);
        let keep = from.as_slice().to_vec();
        // SAFETY: caller upholds `encode_from`'s semaphore and flight invariants.
        unsafe { self.encode_from(ready, if key { None } else { from }, &keep, at) }.map(|_| ())
    }

    /// As `encode`, on its own only when there is nothing before it: its order.
    ///
    /// # Safety
    /// Same requirements as [`Self::encode`].
    ///
    /// # Errors
    /// When the GPU fails.
    pub unsafe fn encode_from_last(
        &mut self,
        ready: vk::SemaphoreSubmitInfo<'_>,
        at: Duration,
    ) -> Result<u32, GpuError> {
        let from = self.kept.first().map(|picture| picture.order);
        let keep = from.as_slice().to_vec();
        // SAFETY: caller upholds `encode_from`'s semaphore and flight invariants.
        unsafe { self.encode_from(ready, from, &keep, at) }
    }

    /// As `encode`, predicted from the kept picture numbered `from`, on its
    /// own when none or when that is not kept any more, and keeping only those
    /// in `keep`: its order since the last picture on its own.
    ///
    /// # Safety
    /// Same requirements as [`Self::encode`].
    ///
    /// # Errors
    /// When the GPU fails.
    pub unsafe fn encode_from(
        &mut self,
        ready: vk::SemaphoreSubmitInfo<'_>,
        from: Option<u32>,
        keep: &[u32],
        at: Duration,
    ) -> Result<u32, GpuError> {
        let reference = from
            .and_then(|from| self.kept.iter().find(|kept| kept.order == from))
            .copied();
        let candidate_order = if reference.is_some() {
            self.order + 1
        } else {
            0
        };
        // What fits beside the picture being encoded, the one predicted from
        // above all.
        let room = self.slot_views.len() - 1;
        let (reference, mut next_kept) = plan_kept_references(
            self.codec,
            &self.kept,
            reference,
            keep,
            candidate_order,
            room,
        );
        let order = if reference.is_some() {
            candidate_order
        } else {
            0
        };
        let slot = (0..self.slot_views.len())
            .find(|slot| !next_kept.iter().any(|kept| kept.slot == *slot))
            .unwrap_or(0);
        match self.codec {
            Codec::H265 => self.encode_h265(&next_kept, reference, slot, order)?,
            Codec::H264 => self.encode_h264(&next_kept, reference, slot, order)?,
        }
        let queue = self.queue();
        let flight = &mut self.flights[self.next];
        // SAFETY: `flight.commands` was recorded for this encode queue and
        // `ready` is guaranteed valid by `encode_from`'s caller.
        unsafe {
            flight
                .commands
                .run(queue, std::slice::from_ref(&ready), &[])?;
        }
        self.started = true;
        self.told_rate = self.rate;
        if let Some((_, written)) = &mut flight.deltas {
            *written = false;
        }
        flight.encoding = Some((at, reference.is_none()));
        if reference.is_none() {
            self.keys += 1;
        }
        next_kept.insert(0, Reference { slot, order });
        self.kept = next_kept;
        self.order = order;
        self.next = 1 - self.next;
        Ok(order)
    }

    /// Waits for every picture still being encoded; their bits, in order.
    ///
    /// # Errors
    /// When the GPU fails.
    pub fn finish(&mut self) -> Result<Vec<(Duration, Encoded)>, GpuError> {
        // The flight next to take a picture holds the older one.
        let older = self.collect(self.next)?;
        let newer = self.collect(1 - self.next)?;
        Ok(older.into_iter().chain(newer).collect())
    }

    fn collect(&mut self, index: usize) -> Result<Option<(Duration, Encoded)>, GpuError> {
        let flight = &mut self.flights[index];
        let Some((at, key)) = flight.encoding.take() else {
            return Ok(None);
        };
        flight.commands.wait()?;
        let mut feedback = [[0u32; 3]];
        // SAFETY: the query was ended in the run just waited for.
        unsafe {
            self.gpu.device.get_query_pool_results(
                self.feedback,
                u32::try_from(index).unwrap_or(0),
                &mut feedback,
                vk::QueryResultFlags::WAIT | vk::QueryResultFlags::WITH_STATUS_KHR,
            )
        }
        .called("reading what was encoded")?;
        let [offset, written, status] = feedback[0];
        if status.cast_signed() < 0 {
            return Err(GpuError::Encode(status.cast_signed()));
        }
        // SAFETY: `flight.commands.wait()` completed above, so the GPU is done
        // writing to `flight.bitstream`.
        let bytes = unsafe { flight.bitstream.bytes() };
        let start = (offset as usize).min(bytes.len());
        let range = encoded_slice_range(start, written as usize, bytes.len());
        Ok(Some((
            at,
            Encoded {
                sample: nal::sample(self.codec, &bytes[range]),
                key,
            },
        )))
    }

    fn queue(&self) -> vk::Queue {
        self.gpu
            .encoding
            .as_ref()
            .map_or(self.gpu.queue, |encoding| encoding.queue)
    }

    fn picture(&self, slot: usize) -> vk::VideoPictureResourceInfoKHR<'static> {
        vk::VideoPictureResourceInfoKHR::default()
            .coded_extent(vk::Extent2D {
                width: self.coded.0,
                height: self.coded.1,
            })
            .image_view_binding(self.slot_views[slot])
    }

    fn encode_h265(
        &mut self,
        kept_refs: &[Reference],
        reference: Option<Reference>,
        slot: usize,
        order: u32,
    ) -> Result<(), GpuError> {
        let order = order.cast_signed();
        let picture_type = if reference.is_some() {
            StdVideoH265PictureType_STD_VIDEO_H265_PICTURE_TYPE_P
        } else {
            StdVideoH265PictureType_STD_VIDEO_H265_PICTURE_TYPE_IDR
        };
        let mut lists: StdVideoEncodeH265ReferenceListsInfo = zeroed();
        lists.RefPicList0 = [NO_REFERENCE; 15];
        lists.RefPicList1 = [NO_REFERENCE; 15];
        let mut rps: StdVideoH265ShortTermRefPicSet = zeroed();
        if let Some(reference) = reference {
            lists.RefPicList0[0] = reference.slot as u8;
        }
        // Every picture kept is said, or the decoder lets it go; only the one
        // predicted from is said to be used.
        let mut before = order.cast_unsigned();
        for (at, kept) in kept_refs.iter().enumerate() {
            let delta = before
                .checked_sub(kept.order)
                .and_then(|diff| diff.checked_sub(1))
                .and_then(|diff| u16::try_from(diff).ok())
                .unwrap_or(u16::MAX);
            rps.delta_poc_s0_minus1[at] = delta;
            before = kept.order;
            if reference.is_some_and(|reference| reference.order == kept.order) {
                rps.used_by_curr_pic_s0_flag |= 1 << at;
            }
        }
        rps.num_negative_pics = kept_refs.len() as u8;
        let mut info: StdVideoEncodeH265PictureInfo = zeroed();
        info.flags.set_is_reference(1);
        info.flags.set_pic_output_flag(1);
        if reference.is_none() {
            info.flags.set_IrapPicFlag(1);
        }
        info.pic_type = picture_type;
        info.PicOrderCntVal = order;
        info.pRefLists = &raw const lists;
        info.pShortTermRefPicSet = &raw const rps;

        let mut header: StdVideoEncodeH265SliceSegmentHeader = zeroed();
        header.flags.set_first_slice_segment_in_pic_flag(1);
        header
            .flags
            .set_slice_loop_filter_across_slices_enabled_flag(1);
        header.slice_type = if reference.is_some() {
            StdVideoH265SliceType_STD_VIDEO_H265_SLICE_TYPE_P
        } else {
            StdVideoH265SliceType_STD_VIDEO_H265_SLICE_TYPE_I
        };
        header.MaxNumMergeCand = 5;
        header
            .flags
            .set_slice_sao_luma_flag(u32::from(self.adaptive_offsets));
        header
            .flags
            .set_slice_sao_chroma_flag(u32::from(self.adaptive_offsets));
        let slices = [vk::VideoEncodeH265NaluSliceSegmentInfoKHR::default()
            .constant_qp(if self.spends_bits() { 0 } else { self.qp })
            .std_slice_segment_header(&header)];
        let mut picture = vk::VideoEncodeH265PictureInfoKHR::default()
            .nalu_slice_segment_entries(&slices)
            .std_picture_info(&info);

        let mut own: StdVideoEncodeH265ReferenceInfo = zeroed();
        own.pic_type = picture_type;
        own.PicOrderCntVal = order;
        let mut own = vk::VideoEncodeH265DpbSlotInfoKHR::default().std_reference_info(&own);
        let mut theirs: StdVideoEncodeH265ReferenceInfo = zeroed();
        let mut theirs_slot = vk::VideoEncodeH265DpbSlotInfoKHR::default();
        if let Some(reference) = reference {
            theirs.pic_type = if reference.order == 0 {
                StdVideoH265PictureType_STD_VIDEO_H265_PICTURE_TYPE_IDR
            } else {
                StdVideoH265PictureType_STD_VIDEO_H265_PICTURE_TYPE_P
            };
            theirs.PicOrderCntVal = reference.order.cast_signed();
            theirs_slot = theirs_slot.std_reference_info(&theirs);
        }
        self.record(
            kept_refs,
            reference,
            slot,
            &mut picture,
            &mut own,
            &mut theirs_slot,
        )
    }

    fn encode_h264(
        &mut self,
        kept_refs: &[Reference],
        reference: Option<Reference>,
        slot: usize,
        order: u32,
    ) -> Result<(), GpuError> {
        let picture_type = if reference.is_some() {
            StdVideoH264PictureType_STD_VIDEO_H264_PICTURE_TYPE_P
        } else {
            StdVideoH264PictureType_STD_VIDEO_H264_PICTURE_TYPE_IDR
        };
        let mut lists: StdVideoEncodeH264ReferenceListsInfo = zeroed();
        lists.RefPicList0 = [NO_REFERENCE; 32];
        lists.RefPicList1 = [NO_REFERENCE; 32];
        if let Some(reference) = reference {
            lists.RefPicList0[0] = reference.slot as u8;
        }
        // Frame numbers count up from each picture decoded on its own and
        // wrap at 512, as the sequence says.
        let frame_num = order % 512;
        let mut info: StdVideoEncodeH264PictureInfo = zeroed();
        info.flags.set_is_reference(1);
        if reference.is_none() {
            info.flags.set_IdrPicFlag(1);
        }
        info.idr_pic_id = (self.keys % 65536) as u16;
        info.primary_pic_type = picture_type;
        info.frame_num = frame_num;
        info.PicOrderCnt = (2 * order).cast_signed();
        info.pRefLists = &raw const lists;

        let mut header: StdVideoEncodeH264SliceHeader = zeroed();
        header.slice_type = if reference.is_some() {
            StdVideoH264SliceType_STD_VIDEO_H264_SLICE_TYPE_P
        } else {
            StdVideoH264SliceType_STD_VIDEO_H264_SLICE_TYPE_I
        };
        let slices = [vk::VideoEncodeH264NaluSliceInfoKHR::default()
            .constant_qp(if self.spends_bits() { 0 } else { self.qp })
            .std_slice_header(&header)];
        let mut picture = vk::VideoEncodeH264PictureInfoKHR::default()
            .nalu_slice_entries(&slices)
            .std_picture_info(&info);

        let mut own: StdVideoEncodeH264ReferenceInfo = zeroed();
        own.primary_pic_type = picture_type;
        own.FrameNum = frame_num;
        own.PicOrderCnt = (2 * order).cast_signed();
        let mut own = vk::VideoEncodeH264DpbSlotInfoKHR::default().std_reference_info(&own);
        let mut theirs: StdVideoEncodeH264ReferenceInfo = zeroed();
        let mut theirs_slot = vk::VideoEncodeH264DpbSlotInfoKHR::default();
        if let Some(reference) = reference {
            theirs.primary_pic_type = if reference.order == 0 {
                StdVideoH264PictureType_STD_VIDEO_H264_PICTURE_TYPE_IDR
            } else {
                StdVideoH264PictureType_STD_VIDEO_H264_PICTURE_TYPE_P
            };
            theirs.FrameNum = reference.order % 512;
            theirs.PicOrderCnt = (2 * reference.order).cast_signed();
            theirs_slot = theirs_slot.std_reference_info(&theirs);
        }
        self.record(
            kept_refs,
            reference,
            slot,
            &mut picture,
            &mut own,
            &mut theirs_slot,
        )
    }

    fn record<P, S>(
        &mut self,
        kept_refs: &[Reference],
        reference: Option<Reference>,
        slot: usize,
        picture: &mut P,
        own: &mut S,
        theirs: &mut S,
    ) -> Result<(), GpuError>
    where
        P: vk::ExtendsVideoEncodeInfoKHR,
        S: vk::ExtendsVideoReferenceSlotInfoKHR,
    {
        let encoding = self.gpu.encoding.as_ref().ok_or(GpuError::NoEncoder)?;
        let device = &self.gpu.device;
        let flight = &self.flights[self.next];
        let query = u32::try_from(self.next).unwrap_or(0);
        // SAFETY: previous run on this flight was awaited in `make_room`.
        let commands = unsafe { flight.commands.begin()? };
        let own_picture = self.picture(slot);
        let source = vk::VideoPictureResourceInfoKHR::default()
            .coded_extent(vk::Extent2D {
                width: self.coded.0,
                height: self.coded.1,
            })
            .image_view_binding(flight.source.view);
        let theirs_picture = reference.map(|reference| self.picture(reference.slot));
        let setup = vk::VideoReferenceSlotInfoKHR::default()
            .slot_index(slot_index(slot))
            .picture_resource(&own_picture)
            .push_next(own);
        let mut read: Vec<vk::VideoReferenceSlotInfoKHR<'_>> = Vec::new();
        if let (Some(reference), Some(picture)) = (reference, theirs_picture.as_ref()) {
            read.push(
                vk::VideoReferenceSlotInfoKHR::default()
                    .slot_index(slot_index(reference.slot))
                    .picture_resource(picture)
                    .push_next(theirs),
            );
        }
        let kept_pictures: Vec<_> = kept_refs
            .iter()
            .map(|kept| self.picture(kept.slot))
            .collect();
        let bound = bound_slots(kept_refs, &kept_pictures, &own_picture);
        let (mut h265_told, mut h265_asked) = (self.h265_floor(), self.h265_floor());
        let (mut h264_told, mut h264_asked) = (self.h264_floor(), self.h264_floor());
        let told_layers = self.layers(self.told_rate, &mut h265_told, &mut h264_told);
        let asked_layers = self.layers(self.rate, &mut h265_asked, &mut h264_asked);
        // Enough headroom for keyframes and sudden motion without building a
        // multi-frame queue on the link.
        let buffer_ms = (4000 / self.pictures.max(1)).clamp(33, 60);
        let mut told_control = rate_control(self.rate_mode, &told_layers, buffer_ms);
        let mut asked_control = rate_control(self.rate_mode, &asked_layers, buffer_ms);
        let mut begin = vk::VideoBeginCodingInfoKHR::default()
            .video_session(self.session)
            .video_session_parameters(self.parameters)
            .reference_slots(&bound);
        if self.started {
            begin = begin.push_next(&mut told_control);
        }
        let mut map = self.delta_map_info(flight);
        let mut encode_info = vk::VideoEncodeInfoKHR::default()
            .dst_buffer(flight.bitstream.buffer)
            .dst_buffer_range(flight.bitstream.size as u64)
            .src_picture_resource(source)
            .setup_reference_slot(&setup)
            .reference_slots(&read)
            .push_next(picture);
        if let Some(map) = &mut map {
            encode_info = encode_info
                .flags(quantization::WITH_DELTA_MAP)
                .push_next(map);
        }
        let video = &encoding.video;
        let into_slots = self.dpb_barrier();
        // SAFETY: the command buffer is recording on the encode family,
        // and everything referred to lives through the run, which is waited
        // for before the flight is used again or let go of.
        unsafe {
            device.cmd_reset_query_pool(commands, self.feedback, query, 1);
            device.cmd_pipeline_barrier2(
                commands,
                &vk::DependencyInfo::default()
                    .image_memory_barriers(std::slice::from_ref(&into_slots)),
            );
            (video.fp().cmd_begin_video_coding_khr)(commands, &raw const begin);
            if !self.started || self.rate != self.told_rate {
                self.record_coding_control(video, commands, &mut asked_control);
            }
            device.cmd_begin_query(
                commands,
                self.feedback,
                query,
                vk::QueryControlFlags::empty(),
            );
            (encoding.encode.fp().cmd_encode_video_khr)(commands, &raw const encode_info);
            device.cmd_end_query(commands, self.feedback, query);
            (video.fp().cmd_end_video_coding_khr)(commands, &vk::VideoEndCodingInfoKHR::default());
        }
        Ok(())
    }

    fn dpb_barrier(&self) -> vk::ImageMemoryBarrier2<'static> {
        // The picture before, which this one may predict from, is written
        // into its slot first: it may still be encoding, a run earlier on
        // the same queue.
        if self.started {
            vk::ImageMemoryBarrier2::default()
                .src_stage_mask(vk::PipelineStageFlags2::VIDEO_ENCODE_KHR)
                .src_access_mask(vk::AccessFlags2::VIDEO_ENCODE_WRITE_KHR)
                .old_layout(vk::ImageLayout::VIDEO_ENCODE_DPB_KHR)
        } else {
            vk::ImageMemoryBarrier2::default().old_layout(vk::ImageLayout::UNDEFINED)
        }
        .dst_stage_mask(vk::PipelineStageFlags2::VIDEO_ENCODE_KHR)
        .dst_access_mask(
            vk::AccessFlags2::VIDEO_ENCODE_READ_KHR | vk::AccessFlags2::VIDEO_ENCODE_WRITE_KHR,
        )
        .new_layout(vk::ImageLayout::VIDEO_ENCODE_DPB_KHR)
        .image(self.references.image)
        .subresource_range(crate::gpu::color_range().layer_count(self.slot_views.len() as u32))
    }
}

fn bound_slots<'a>(
    kept_refs: &[Reference],
    kept_pictures: &'a [vk::VideoPictureResourceInfoKHR<'a>],
    own_picture: &'a vk::VideoPictureResourceInfoKHR<'a>,
) -> Vec<vk::VideoReferenceSlotInfoKHR<'a>> {
    // Every picture kept stays bound, then the slot written, which is not
    // yet active while coding.
    let mut bound: Vec<_> = kept_refs
        .iter()
        .zip(kept_pictures)
        .map(|(kept, picture)| {
            vk::VideoReferenceSlotInfoKHR::default()
                .slot_index(slot_index(kept.slot))
                .picture_resource(picture)
        })
        .collect();
    bound.push(
        vk::VideoReferenceSlotInfoKHR::default()
            .slot_index(-1)
            .picture_resource(own_picture),
    );
    bound
}

fn encoded_slice_range(start: usize, written: usize, len: usize) -> std::ops::Range<usize> {
    let start = start.min(len);
    let end = start.saturating_add(written).min(len);
    start..end
}

fn plan_kept_references(
    codec: Codec,
    current: &[Reference],
    reference: Option<Reference>,
    keep: &[u32],
    order: u32,
    room: usize,
) -> (Option<Reference>, Vec<Reference>) {
    let Some(picked) = reference else {
        return (None, Vec::new());
    };
    let wanted: Vec<_> = current
        .iter()
        .filter(|kept| keep.contains(&kept.order) || picked.order == kept.order)
        .copied()
        .collect();
    let mut kept = Vec::with_capacity(room);
    kept.push(picked);
    for picture in wanted {
        if kept.len() < room && !kept.iter().any(|at: &Reference| at.order == picture.order) {
            kept.push(picture);
        }
    }
    kept.sort_by_key(|picture| std::cmp::Reverse(picture.order));
    if codec == Codec::H265 {
        let mut filtered = Vec::with_capacity(kept.len());
        let mut before = order;
        for entry in kept {
            let valid_delta = before
                .checked_sub(entry.order)
                .and_then(|diff| diff.checked_sub(1))
                .is_some_and(|diff| u16::try_from(diff).is_ok());
            if !valid_delta {
                break;
            }
            filtered.push(entry);
            before = entry.order;
        }
        if !filtered.iter().any(|entry| entry.order == picked.order) {
            return (None, Vec::new());
        }
        kept = filtered;
    }
    (Some(picked), kept)
}

#[cfg(test)]
mod tests;
