use ash::vk::{
    self,
    native::{
        StdVideoDecodeH264PictureInfo, StdVideoDecodeH264ReferenceInfo,
        StdVideoDecodeH265PictureInfo, StdVideoDecodeH265ReferenceInfo,
    },
};

use crate::{
    gpu::GpuError,
    h264,
    h265::{self, PictureReferences, SliceHeader},
    video::zeroed,
};

use super::{VideoDecoder, session::CodecState};

const NO_REFERENCE: u8 = 0xff;

impl VideoDecoder {
    pub(super) fn record_decoding_h265(
        &mut self,
        header: &SliceHeader,
        references: &PictureReferences,
        offsets: &[u32],
        bytes: usize,
    ) -> Result<(), GpuError> {
        let slot = usize::from(references.slot);
        let CodecState::H265 { told, .. } = &self.codec else {
            unreachable!();
        };
        let (pps, sps) = told
            .of_picture(u32::from(header.pps_id))
            .ok_or(h265::H265Error::NoParameterSet(u32::from(header.pps_id)))?;

        let mut info: StdVideoDecodeH265PictureInfo = zeroed();
        info.flags.set_IrapPicFlag(u32::from(header.is_irap()));
        info.flags.set_IdrPicFlag(u32::from(header.is_idr()));
        info.flags.set_IsReference(u32::from(header.is_reference()));
        info.flags
            .set_short_term_ref_pic_set_sps_flag(u32::from(header.set_index.is_some()));
        info.sps_video_parameter_set_id = sps.vps_id;
        info.pps_seq_parameter_set_id = sps.id;
        info.pps_pic_parameter_set_id = pps.id;
        if header.set_index.is_none() {
            info.NumDeltaPocsOfRefRpsIdx = header.set.reference_count;
        }
        info.PicOrderCntVal = references.poc;
        info.NumBitsForSTRefPicSetInSlice = header.set_bits as u16;
        let listed = |slots: &[Option<u8>]| {
            let mut list = [NO_REFERENCE; 8];
            for (into, slot) in list.iter_mut().zip(slots) {
                *into = slot.unwrap_or(NO_REFERENCE);
            }
            list
        };
        info.RefPicSetStCurrBefore = listed(&references.before);
        info.RefPicSetStCurrAfter = listed(&references.after);
        info.RefPicSetLtCurr = listed(&references.long_term);
        let mut picture = vk::VideoDecodeH265PictureInfoKHR::default()
            .std_picture_info(&info)
            .slice_segment_offsets(offsets);

        let resources: Vec<_> = (0..self.slots.views.len())
            .map(|s| self.slot_picture(s))
            .collect();
        // List every kept reference, including those retained for later frames:
        // omitting a reference lets the driver discard it and output gray.
        let read_infos: Vec<StdVideoDecodeH265ReferenceInfo> = references
            .kept
            .iter()
            .map(|kept| {
                let mut ref_info: StdVideoDecodeH265ReferenceInfo = zeroed();
                ref_info
                    .flags
                    .set_used_for_long_term_reference(u32::from(kept.long_term));
                ref_info.PicOrderCntVal = kept.poc;
                ref_info
            })
            .collect();
        let mut read_dpb: Vec<_> = read_infos
            .iter()
            .map(|ref_info| {
                vk::VideoDecodeH265DpbSlotInfoKHR::default().std_reference_info(ref_info)
            })
            .collect();
        let read_slots: Vec<_> = references
            .kept
            .iter()
            .zip(&mut read_dpb)
            .map(|(kept, dpb)| {
                vk::VideoReferenceSlotInfoKHR::default()
                    .slot_index(i32::from(kept.slot))
                    .picture_resource(&resources[usize::from(kept.slot)])
                    .push_next(dpb)
            })
            .collect();
        let mut own_info: StdVideoDecodeH265ReferenceInfo = zeroed();
        own_info.PicOrderCntVal = references.poc;
        let mut own_dpb =
            vk::VideoDecodeH265DpbSlotInfoKHR::default().std_reference_info(&own_info);
        let setup = vk::VideoReferenceSlotInfoKHR::default()
            .slot_index(i32::from(references.slot))
            .picture_resource(&resources[slot])
            .push_next(&mut own_dpb);
        let kept_slots: Vec<u8> = references.kept.iter().map(|kept| kept.slot).collect();
        self.submit_decode(
            slot,
            &kept_slots,
            &resources,
            &read_slots,
            &setup,
            bytes,
            &mut picture,
        )
    }

    pub(super) fn record_decoding_h264(
        &mut self,
        header: &h264::SliceHeader,
        sps_id: u8,
        references: &h264::PictureReferences,
        offsets: &[u32],
        bytes: usize,
    ) -> Result<(), GpuError> {
        let slot = usize::from(references.slot);

        let mut info: StdVideoDecodeH264PictureInfo = zeroed();
        info.flags.set_is_intra(u32::from(references.is_intra));
        info.flags.set_IdrPicFlag(u32::from(references.is_idr));
        info.flags
            .set_is_reference(u32::from(references.is_reference));
        info.seq_parameter_set_id = sps_id;
        info.pic_parameter_set_id = header.pps_id;
        info.frame_num = references.frame_num;
        info.idr_pic_id = header.idr_pic_id;
        info.PicOrderCnt = [references.poc, references.poc];

        let mut picture = vk::VideoDecodeH264PictureInfoKHR::default()
            .std_picture_info(&info)
            .slice_offsets(offsets);

        let resources: Vec<_> = (0..self.slots.views.len())
            .map(|s| self.slot_picture(s))
            .collect();

        // Progressive frames leave top_field_flag and bottom_field_flag zeroed.
        let read_infos: Vec<StdVideoDecodeH264ReferenceInfo> = references
            .kept
            .iter()
            .map(|kept| {
                let mut ref_info: StdVideoDecodeH264ReferenceInfo = zeroed();
                ref_info
                    .flags
                    .set_used_for_long_term_reference(u32::from(kept.long_term));
                ref_info.FrameNum = if kept.long_term {
                    kept.long_term_frame_idx
                } else {
                    kept.frame_num
                };
                ref_info.PicOrderCnt = [kept.poc, kept.poc];
                ref_info
            })
            .collect();
        let mut read_dpb: Vec<_> = read_infos
            .iter()
            .map(|ref_info| {
                vk::VideoDecodeH264DpbSlotInfoKHR::default().std_reference_info(ref_info)
            })
            .collect();
        let read_slots: Vec<_> = references
            .kept
            .iter()
            .zip(&mut read_dpb)
            .map(|(kept, dpb)| {
                vk::VideoReferenceSlotInfoKHR::default()
                    .slot_index(i32::from(kept.slot))
                    .picture_resource(&resources[usize::from(kept.slot)])
                    .push_next(dpb)
            })
            .collect();

        let mut own_info: StdVideoDecodeH264ReferenceInfo = zeroed();
        own_info
            .flags
            .set_used_for_long_term_reference(u32::from(references.long_term));
        own_info.FrameNum = if references.long_term {
            references.long_term_frame_idx
        } else {
            references.frame_num
        };
        own_info.PicOrderCnt = [references.poc, references.poc];
        let mut own_dpb =
            vk::VideoDecodeH264DpbSlotInfoKHR::default().std_reference_info(&own_info);
        let setup = vk::VideoReferenceSlotInfoKHR::default()
            .slot_index(i32::from(references.slot))
            .picture_resource(&resources[slot])
            .push_next(&mut own_dpb);
        let kept_slots: Vec<u8> = references.kept.iter().map(|kept| kept.slot).collect();
        self.submit_decode(
            slot,
            &kept_slots,
            &resources,
            &read_slots,
            &setup,
            bytes,
            &mut picture,
        )
    }
}
